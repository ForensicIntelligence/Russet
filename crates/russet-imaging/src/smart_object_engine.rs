//! Full non-destructive Smart Object & Smart Filter evaluation engine.
//!
//! Renders embedded multi-layer documents, pristine raster sources, or linked files, applies
//! lossless bicubic `AffineTransform` mapping from the original source, and runs every enabled
//! `SmartFilterEntry` sequentially with its blend mode, opacity, and optional `filter_mask`.

use rayon::prelude::*;
use russet_core::{
    AffineTransform, BlendMode, ColorEncoding, Pixel, PixelDepth, SmartFilterEntry,
    SmartObjectData, SmartObjectSource, Surface,
};

use crate::adjustments::{
    brightness_contrast, desaturate, exposure, hue_saturation, vibrance, HueSaturationParams,
};
use crate::blend::{blend_integer_pixel, blend_linear_hdr_pixel};
use crate::compositor::composite_document;
use crate::distort::{
    pinch, radial_blur_zoom, ripple, spherize, twirl, zigzag, RippleSize, SphereMode, ZigZagStyle,
};
use crate::filters::{
    box_blur, dust_and_scratches, emboss, find_edges, gaussian_blur, high_pass, median, mosaic,
    motion_blur, solarize, surface_blur, unsharp_mask,
};
use crate::filters_detail::{smart_blur, SmartBlurMode, SmartBlurQuality};
use crate::filters_pixelate::{color_halftone, crystallize};
use crate::filters_stylize::{oil_paint, OilPaintParams};
use crate::invert_rgba8;

/// Bicubic Catmull-Rom kernel weight.
#[inline]
fn catmull_rom(x: f64) -> f64 {
    let a = x.abs();
    if a < 1.0 {
        1.5 * a * a * a - 2.5 * a * a + 1.0
    } else if a < 2.0 {
        -0.5 * a * a * a + 2.5 * a * a - 4.0 * a + 2.0
    } else {
        0.0
    }
}

/// Samples a `Surface` with Catmull-Rom bicubic interpolation at floating-point `(sx, sy)`.
fn sample_bicubic(src: &Surface, sx: f64, sy: f64) -> Pixel {
    let sw = src.width() as i32;
    let sh = src.height() as i32;
    if sx < -0.5 || sy < -0.5 || sx >= sw as f64 + 0.5 || sy >= sh as f64 + 0.5 {
        return Pixel::CLEAR;
    }
    let ix = sx.floor() as i32;
    let iy = sy.floor() as i32;
    let fx = sx - ix as f64;
    let fy = sy - iy as f64;

    let mut r = 0.0f64;
    let mut g = 0.0f64;
    let mut b = 0.0f64;
    let mut a = 0.0f64;
    let mut w_sum = 0.0f64;

    for dy in -1..=2 {
        let wy = catmull_rom(fy - dy as f64);
        let py = (iy + dy).clamp(0, sh - 1) as u32;
        for dx in -1..=2 {
            let wx = catmull_rom(fx - dx as f64);
            let w = wx * wy;
            let px = (ix + dx).clamp(0, sw - 1) as u32;
            let p = src.get_pixel_f32(px, py);
            let pa = p.a as f64;
            r += p.r as f64 * pa * w;
            g += p.g as f64 * pa * w;
            b += p.b as f64 * pa * w;
            a += pa * w;
            w_sum += w;
        }
    }
    if w_sum.abs() < 1e-9 || a <= 1e-6 {
        return Pixel::CLEAR;
    }
    let out_a = (a / w_sum).clamp(0.0, 1.0);
    if out_a <= 1e-6 {
        return Pixel::CLEAR;
    }
    let out_r = (r / a).clamp(0.0, 1.0);
    let out_g = (g / a).clamp(0.0, 1.0);
    let out_b = (b / a).clamp(0.0, 1.0);
    Pixel::new(out_r as f32, out_g as f32, out_b as f32, out_a as f32)
}

#[inline]
fn keys_cubic_ps(t: f64, a: f64) -> f64 {
    let x = t.abs();
    if x < 1.0 {
        ((a + 2.0) * x - (a + 3.0)) * x * x + 1.0
    } else if x < 2.0 {
        ((a * x - 5.0 * a) * x + 8.0 * a) * x - 4.0 * a
    } else {
        0.0
    }
}

#[inline]
fn quant256(v: f64) -> f64 {
    (v * 256.0).round() / 256.0
}

/// Resamples `src` through `transform` onto a `dst_w × dst_h` surface using Photoshop 2026
/// (`27.2.0`)-calibrated 2-pass separable 14-bit fixed-point Keys (`a = -0.75`, 128-phase) bicubic.
pub fn resample_affine(
    src: &Surface,
    transform: AffineTransform,
    dst_w: u32,
    dst_h: u32,
    depth: PixelDepth,
    encoding: ColorEncoding,
) -> Surface {
    if transform.is_identity() && src.width() == dst_w && src.height() == dst_h {
        return if src.depth() == depth && src.color_encoding() == encoding {
            src.clone()
        } else {
            src.converted(depth, encoding)
        };
    }

    let Some(inv) = transform.invert() else {
        return Surface::new_with_depth(dst_w, dst_h, depth, encoding);
    };

    if matches!(src.depth(), PixelDepth::U8 | PixelDepth::U16)
        && matches!(depth, PixelDepth::U8 | PixelDepth::U16)
    {
        let src_w = src.width() as usize;
        let src_h = src.height() as usize;
        let dw = dst_w as usize;
        let dh = dst_h as usize;
        if src_w == 0 || src_h == 0 || dw == 0 || dh == 0 {
            return Surface::new_with_depth(dst_w, dst_h, depth, encoding);
        }

        // Fast path 1: pure axis-aligned positive scale matching full dst bounds -> exact separable resize
        if transform.b.abs() < 1e-12
            && transform.c.abs() < 1e-12
            && transform.a > 0.0
            && transform.d > 0.0
            && transform.tx.abs() < 1e-9
            && transform.ty.abs() < 1e-9
            && (transform.a * src_w as f64 - dw as f64).abs() < 1e-6
            && (transform.d * src_h as f64 - dh as f64).abs() < 1e-6
        {
            let resized = crate::resample::resize(
                src,
                dst_w,
                dst_h,
                crate::resample::ResamplingMethod::Bicubic,
            )
            .unwrap_or_else(|_| Surface::new_with_depth(dst_w, dst_h, depth, encoding));
            return if resized.depth() == depth && resized.color_encoding() == encoding {
                resized
            } else {
                resized.converted(depth, encoding)
            };
        }

        // Fast path 2: Photoshop RGB8 committed layer Free Transform scale (BicubicLayerScale)
        if depth == PixelDepth::U8
            && src.depth() == PixelDepth::U8
            && encoding == ColorEncoding::SRgb
            && transform.b.abs() < 1e-12
            && transform.c.abs() < 1e-12
            && transform.a > 0.0
            && transform.d > 0.0
            && ((transform.a - 1.0).abs() > 1e-9 || (transform.d - 1.0).abs() > 1e-9)
            && (transform.tx - transform.tx.round()).abs() < 1e-9
            && (transform.ty - transform.ty.round()).abs() < 1e-9
        {
            let bx = transform.tx.round() as isize;
            let by = transform.ty.round() as isize;
            let bw = ((src_w as f64 * transform.a + 0.5).floor() as usize).max(1);
            let bh = ((src_h as f64 * transform.d + 0.5).floor() as usize).max(1);
            return bicubic_layer_scale_u8(src, bw, bh, bx, by, dst_w, dst_h);
        }

        let is16 = depth == PixelDepth::U16;
        let max_val: i32 = if is16 { 32_768 } else { 255 };
        let max_val_d = max_val as f64;

        let work_src = if src.depth() == depth {
            src.clone()
        } else {
            src.converted(depth, encoding)
        };

        let mut src_buf = vec![0.0f64; src_w * src_h * 4];
        let mut has_internal_trans = false;
        if !is16 {
            let b = work_src.bytes();
            for i in 0..(src_w * src_h) {
                let o = i * 4;
                let a = b[o + 3];
                if a < 255 {
                    has_internal_trans = true;
                }
                src_buf[o] = b[o] as f64;
                src_buf[o + 1] = b[o + 1] as f64;
                src_buf[o + 2] = b[o + 2] as f64;
                src_buf[o + 3] = a as f64;
            }
        } else {
            let u = work_src.u16_slice().unwrap();
            for i in 0..(src_w * src_h) {
                let o = i * 4;
                let r = ((u[o] as i32) * 32_768 + 32_767) / 65_535;
                let g = ((u[o + 1] as i32) * 32_768 + 32_767) / 65_535;
                let b = ((u[o + 2] as i32) * 32_768 + 32_767) / 65_535;
                let a = ((u[o + 3] as i32) * 32_768 + 32_767) / 65_535;
                if a < 32_768 {
                    has_internal_trans = true;
                }
                src_buf[o] = r as f64;
                src_buf[o + 1] = g as f64;
                src_buf[o + 2] = b as f64;
                src_buf[o + 3] = a as f64;
            }
        }
        if has_internal_trans {
            for px in src_buf.chunks_exact_mut(4) {
                let af = px[3] / max_val_d;
                px[0] *= af;
                px[1] *= af;
                px[2] *= af;
            }
        }

        // Exact 14-bit (16,384) signed fixed-point 128-phase truncated Keys a = -0.75 LUT
        let mut lut_int = [0i32; 128 * 4];
        let mut lut_f = [0.0f64; 128 * 4];
        for ph in 0..128usize {
            let f = ph as f64 / 128.0;
            let w0 = (keys_cubic_ps(f + 1.0, -0.75) * 16_384.0) as i32;
            let mut w1 = (keys_cubic_ps(f, -0.75) * 16_384.0) as i32;
            let mut w2 = (keys_cubic_ps(1.0 - f, -0.75) * 16_384.0) as i32;
            let w3 = (keys_cubic_ps(2.0 - f, -0.75) * 16_384.0) as i32;
            let rem = 16_384 - (w0 + w1 + w2 + w3);
            if ph < 64 {
                w1 += rem;
            } else {
                w2 += rem;
            }
            let base = ph * 4;
            lut_int[base] = w0;
            lut_int[base + 1] = w1;
            lut_int[base + 2] = w2;
            lut_int[base + 3] = w3;
            lut_f[base] = w0 as f64 / 16_384.0;
            lut_f[base + 1] = w1 as f64 / 16_384.0;
            lut_f[base + 2] = w2 as f64 / 16_384.0;
            lut_f[base + 3] = w3 as f64 / 16_384.0;
        }

        let sample_1d = |buf: &[f64],
                         stride: usize,
                         offset: usize,
                         len: usize,
                         coord: f64,
                         kscale: f64,
                         separate_alpha: bool|
         -> (i32, i32, i32, i32) {
            let len_i = len as isize;
            if kscale <= 1.0001 && separate_alpha {
                let i0 = coord.floor() as isize;
                let frac = coord - i0 as f64;
                let ph = ((frac * 128.0).floor() as isize).clamp(0, 127) as usize;
                let base_w = ph * 4;
                let (mut ri, mut gi, mut bi, mut ai) = (0i64, 0i64, 0i64, 0i64);
                for k in 0..4usize {
                    let idx = i0 + k as isize - 1;
                    let w = lut_int[base_w + k] as i64;
                    let cidx = idx.clamp(0, len_i - 1) as usize;
                    let p_idx = offset + cidx * stride;
                    ri += (buf[p_idx] as i64) * w;
                    gi += (buf[p_idx + 1] as i64) * w;
                    bi += (buf[p_idx + 2] as i64) * w;
                    if idx >= 0 && idx < len_i {
                        ai += (buf[p_idx + 3] as i64) * w;
                    }
                }
                return (
                    (((ri + 8192) >> 14) as i32).clamp(0, max_val),
                    (((gi + 8192) >> 14) as i32).clamp(0, max_val),
                    (((bi + 8192) >> 14) as i32).clamp(0, max_val),
                    (((ai + 8192) >> 14) as i32).clamp(0, max_val),
                );
            }
            let (mut r, mut g, mut b, mut a) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            if kscale <= 1.0001 {
                let i0 = coord.floor() as isize;
                let frac = coord - i0 as f64;
                let ph = ((frac * 128.0).floor() as isize).clamp(0, 127) as usize;
                let base_w = ph * 4;
                for k in 0..4usize {
                    let idx = i0 + k as isize - 1;
                    let w = lut_f[base_w + k];
                    if idx < 0 || idx >= len_i {
                        continue;
                    }
                    let p_idx = offset + (idx as usize) * stride;
                    r += buf[p_idx] * w;
                    g += buf[p_idx + 1] * w;
                    b += buf[p_idx + 2] * w;
                    a += buf[p_idx + 3] * w;
                }
            } else {
                let radius = 2.0 * kscale;
                let lo = (coord - radius).floor() as isize;
                let hi = (coord + radius).ceil() as isize;
                let mut wsum = 0.0f64;
                for idx in lo..=hi {
                    let w = keys_cubic_ps((idx as f64 - coord).abs() / kscale, -0.75);
                    if w == 0.0 {
                        continue;
                    }
                    wsum += w;
                    if separate_alpha {
                        let cidx = idx.clamp(0, len_i - 1) as usize;
                        let p_idx = offset + cidx * stride;
                        r += buf[p_idx] * w;
                        g += buf[p_idx + 1] * w;
                        b += buf[p_idx + 2] * w;
                        if idx >= 0 && idx < len_i {
                            a += buf[p_idx + 3] * w;
                        }
                    } else {
                        if idx < 0 || idx >= len_i {
                            continue;
                        }
                        let p_idx = offset + (idx as usize) * stride;
                        r += buf[p_idx] * w;
                        g += buf[p_idx + 1] * w;
                        b += buf[p_idx + 2] * w;
                        a += buf[p_idx + 3] * w;
                    }
                }
                if wsum != 0.0 {
                    let inv_w = 1.0 / wsum;
                    r *= inv_w;
                    g *= inv_w;
                    b *= inv_w;
                    a *= inv_w;
                }
            }
            let ai = ((a + 0.5).floor() as i32).clamp(0, max_val);
            if separate_alpha {
                return (
                    ((r + 0.5).floor() as i32).clamp(0, max_val),
                    ((g + 0.5).floor() as i32).clamp(0, max_val),
                    ((b + 0.5).floor() as i32).clamp(0, max_val),
                    ai,
                );
            }
            if ai == 0 || a <= 1e-6 {
                return (0, 0, 0, 0);
            }
            let inv_a = max_val_d / a;
            (
                ((r * inv_a + 0.5).floor() as i32).clamp(0, max_val),
                ((g * inv_a + 0.5).floor() as i32).clamp(0, max_val),
                ((b * inv_a + 0.5).floor() as i32).clamp(0, max_val),
                ai,
            )
        };

        let ia = inv.a;
        let ib = inv.b;
        let ic = inv.c;
        let id = inv.d;
        let itx = inv.tx;
        let ity = inv.ty;
        let det_inv = ia * id - ib * ic;
        let sep_alpha = !has_internal_trans;

        let pack_out = |pixels_i: &[(i32, i32, i32, i32)]| -> Surface {
            if !is16 {
                let mut bytes = vec![0u8; dw * dh * 4];
                for (i, &(r, g, b, a)) in pixels_i.iter().enumerate() {
                    let o = i * 4;
                    bytes[o] = r as u8;
                    bytes[o + 1] = g as u8;
                    bytes[o + 2] = b as u8;
                    bytes[o + 3] = a as u8;
                }
                Surface::from_rgba8(dst_w, dst_h, bytes)
                    .unwrap_or_else(|_| Surface::new_with_depth(dst_w, dst_h, depth, encoding))
            } else {
                let mut out = Surface::new_with_depth(dst_w, dst_h, PixelDepth::U16, encoding);
                let dst = out.u16_slice_mut().unwrap();
                for (i, &(r, g, b, a)) in pixels_i.iter().enumerate() {
                    let o = i * 4;
                    dst[o] = ((r * 65_535 + 16_384) / 32_768) as u16;
                    dst[o + 1] = ((g * 65_535 + 16_384) / 32_768) as u16;
                    dst[o + 2] = ((b * 65_535 + 16_384) / 32_768) as u16;
                    dst[o + 3] = ((a * 65_535 + 16_384) / 32_768) as u16;
                }
                out
            }
        };

        // Special case: pure 1D horizontal skew / scale+H-skew
        if ib.abs() < 1e-12 && (id - 1.0).abs() < 1e-12 && (ity - ity.round()).abs() < 1e-9 {
            let y_shift = ity.round() as isize;
            let kscale_x = ia.abs().max(1.0);
            let span_x = quant256(src_w as f64 / ia);
            let use_span_q = span_x.abs() > 1e-6;
            let mut out_px = vec![(0i32, 0i32, 0i32, 0i32); dw * dh];
            out_px
                .par_chunks_exact_mut(dw)
                .enumerate()
                .for_each(|(dy, row)| {
                    let sy_int = dy as isize + y_shift;
                    if sy_int < 0 || sy_int >= src_h as isize {
                        return;
                    }
                    let row_off = (sy_int as usize) * src_w * 4;
                    let base_x = ic * (dy as f64 + 0.5) + itx + 0.5 * (ia - 1.0);
                    let x0q = quant256(-base_x / ia);
                    for (dx, slot) in row.iter_mut().enumerate().take(dw) {
                        let xd = dx as f64;
                        let sx = if use_span_q {
                            src_w as f64 * (xd - x0q) / span_x
                        } else {
                            ia * xd + base_x
                        };
                        if sx < -2.0 * kscale_x || sx > (src_w as f64 - 1.0) + 2.0 * kscale_x {
                            continue;
                        }
                        let rgba = sample_1d(&src_buf, 4, row_off, src_w, sx, kscale_x, sep_alpha);
                        if rgba.3 > 0 {
                            *slot = rgba;
                        }
                    }
                });
            return pack_out(&out_px);
        }

        // General 2-pass decomposition (Pass 1 H + Pass 2 V)
        if id.abs() >= ib.abs() {
            let a1 = det_inv / id;
            let c1 = ic / id;
            let t1 = itx - (ic * ity) / id;
            let kscale1 = if a1.abs() > 1.35 { a1.abs() } else { 1.0 };
            let kscale2 = if id.abs() > 1.35 { id.abs() } else { 1.0 };
            let span_h = quant256(src_w as f64 / a1);
            let use_span_h = span_h.abs() > 1e-6;
            let span_v = quant256(src_h as f64 / id);
            let use_span_v = span_v.abs() > 1e-6;

            let mut mid_buf = vec![0.0f64; dw * src_h * 4];
            mid_buf
                .par_chunks_exact_mut(dw * 4)
                .enumerate()
                .for_each(|(sy, mid_row)| {
                    let src_row_off = sy * src_w * 4;
                    let base_h = c1 * (sy as f64 + 0.5) + t1;
                    let x0q = quant256(-base_h / a1);
                    for dx in 0..dw {
                        let xd = dx as f64;
                        let sx = if use_span_h {
                            src_w as f64 * (xd - x0q) / span_h
                        } else {
                            a1 * xd + base_h
                        };
                        let rgba =
                            sample_1d(&src_buf, 4, src_row_off, src_w, sx, kscale1, sep_alpha);
                        let m_idx = dx * 4;
                        if sep_alpha {
                            mid_row[m_idx] = rgba.0 as f64;
                            mid_row[m_idx + 1] = rgba.1 as f64;
                            mid_row[m_idx + 2] = rgba.2 as f64;
                            mid_row[m_idx + 3] = rgba.3 as f64;
                        } else if rgba.3 > 0 {
                            let af = rgba.3 as f64 / max_val_d;
                            mid_row[m_idx] = rgba.0 as f64 * af;
                            mid_row[m_idx + 1] = rgba.1 as f64 * af;
                            mid_row[m_idx + 2] = rgba.2 as f64 * af;
                            mid_row[m_idx + 3] = rgba.3 as f64;
                        }
                    }
                });

            let col_stride = dw * 4;
            let mut out_px = vec![(0i32, 0i32, 0i32, 0i32); dw * dh];
            // Compute per column then scatter, or per row (64x64 is tiny; parallelize by row!)
            let y0q_per_x: Vec<(f64, f64)> = (0..dw)
                .map(|dx| {
                    let base_v = ib * (dx as f64 + 0.5) + ity;
                    (base_v, quant256(-base_v / id))
                })
                .collect();
            out_px
                .par_chunks_exact_mut(dw)
                .enumerate()
                .for_each(|(dy, row)| {
                    let yd = dy as f64;
                    for dx in 0..dw {
                        let (base_v, y0q) = y0q_per_x[dx];
                        let sy = if use_span_v {
                            src_h as f64 * (yd - y0q) / span_v
                        } else {
                            id * yd + base_v
                        };
                        if sy < -2.0 * kscale2 || sy > (src_h as f64 - 1.0) + 2.0 * kscale2 {
                            continue;
                        }
                        let rgba =
                            sample_1d(&mid_buf, col_stride, dx * 4, src_h, sy, kscale2, sep_alpha);
                        if rgba.3 > 0 {
                            row[dx] = rgba;
                        }
                    }
                });
            return pack_out(&out_px);
        } else {
            // Rotate 90 CW first so |id| >= |ib|
            let mut trans = Surface::new_with_depth(src_h as u32, src_w as u32, depth, encoding);
            for y in 0..src_h {
                for x in 0..src_w {
                    let nx = (src_h - 1 - y) as u32;
                    let ny = x as u32;
                    trans.set_pixel_f32(nx, ny, work_src.get_pixel_f32(x as u32, y as u32));
                }
            }
            let t90 = AffineTransform {
                a: 0.0,
                b: 1.0,
                c: -1.0,
                d: 0.0,
                tx: src_h as f64,
                ty: 0.0,
            };
            if let Some(t90_inv) = t90.invert() {
                let adjusted = transform.concat(t90_inv);
                return resample_affine(&trans, adjusted, dst_w, dst_h, depth, encoding);
            }
        }
    }

    let mut out = Surface::new_with_depth(dst_w, dst_h, depth, encoding);
    let w_usize = dst_w as usize;
    let pixels: Vec<Pixel> = (0..(dst_w as usize * dst_h as usize))
        .into_par_iter()
        .map(|idx| {
            let x = (idx % w_usize) as f64 + 0.5;
            let y = (idx / w_usize) as f64 + 0.5;
            let (sx, sy) = inv.apply(x, y);
            sample_bicubic(src, sx - 0.5, sy - 0.5)
        })
        .collect();

    for y in 0..dst_h {
        let row = (y as usize) * w_usize;
        for x in 0..dst_w {
            out.set_pixel_f32(x, y, pixels[row + x as usize]);
        }
    }
    out
}

/// Resolves the raw untransformed source surface of a `SmartObjectData`.
pub fn resolve_smart_object_source(
    so: &SmartObjectData,
    depth: PixelDepth,
    encoding: ColorEncoding,
) -> Surface {
    let raw = match &so.source {
        SmartObjectSource::EmbeddedDocument(child_doc) => {
            let mut eval_doc = (**child_doc).clone();
            if let Some(comp_name) = &so.active_layer_comp {
                eval_doc.apply_layer_comp_by_name(comp_name);
            }
            composite_document(&eval_doc).unwrap_or_else(|_| {
                Surface::new_with_depth(
                    so.original_width.max(1),
                    so.original_height.max(1),
                    depth,
                    encoding,
                )
            })
        }
        SmartObjectSource::RasterSource(s) => (**s).clone(),
        SmartObjectSource::EmbeddedBytes {
            fallback_surface, ..
        } => fallback_surface
            .as_ref()
            .or(so.raster_cache.as_ref())
            .map(|s| (**s).clone())
            .unwrap_or_else(|| {
                Surface::new_with_depth(
                    so.original_width.max(1),
                    so.original_height.max(1),
                    depth,
                    encoding,
                )
            }),
        SmartObjectSource::LinkedFile { cached_surface, .. } => cached_surface
            .as_ref()
            .or(so.raster_cache.as_ref())
            .map(|s| (**s).clone())
            .unwrap_or_else(|| {
                Surface::new_with_depth(
                    so.original_width.max(1),
                    so.original_height.max(1),
                    depth,
                    encoding,
                )
            }),
    };
    if raw.depth() == depth && raw.color_encoding() == encoding {
        raw
    } else {
        raw.converted(depth, encoding)
    }
}

/// Evaluates a single `SmartFilterEntry` onto `input` using its JSON parameters.
pub fn execute_smart_filter(input: &Surface, entry: &SmartFilterEntry) -> Surface {
    let v: serde_json::Value =
        serde_json::from_str(&entry.params_json).unwrap_or(serde_json::Value::Null);
    let f = |key: &str, def: f64| v.get(key).and_then(|x| x.as_f64()).unwrap_or(def);
    let b = |key: &str, def: bool| v.get(key).and_then(|x| x.as_bool()).unwrap_or(def);

    match entry.command.as_str() {
        "gaussian_blur" => gaussian_blur(input, f("radius", 3.0)),
        "box_blur" => box_blur(input, f("radius", 3.0).round().max(1.0) as usize),
        "motion_blur" => motion_blur(input, f("angle", 0.0), f("distance", 10.0).max(1.0)),
        "surface_blur" => surface_blur(
            input,
            f("radius", 5.0).round().max(1.0) as usize,
            f("threshold", 15.0).round().clamp(1.0, 255.0) as u8,
        ),
        "smart_blur" => smart_blur(
            input,
            f("radius", 3.0),
            f("threshold", 25.0),
            SmartBlurQuality::High,
            SmartBlurMode::Normal,
        ),
        "unsharp_mask" => unsharp_mask(
            input,
            f("amount", 100.0),
            f("radius", 1.5),
            f("threshold", 0.0).round().clamp(0.0, 255.0) as i32,
        ),
        "high_pass" => high_pass(input, f("radius", 4.0)),
        "median" => median(input, f("radius", 2.0).round().max(1.0) as usize),
        "dust_and_scratches" => dust_and_scratches(
            input,
            f("radius", 2.0).round().max(1.0) as usize,
            f("threshold", 0.0).round().clamp(0.0, 255.0) as u8,
        ),
        "emboss" => emboss(
            input,
            f("angle", 135.0),
            f("height", 3.0).round().clamp(1.0, 100.0) as i32,
            f("amount", 100.0).round() as i32,
        ),
        "find_edges" => find_edges(input),
        "solarize" => solarize(input),
        "oil_paint" => oil_paint(
            input,
            OilPaintParams {
                stylization: f("stylization", 4.0),
                cleanliness: f("cleanliness", 2.0),
                scale: f("scale", 0.1),
                bristle_detail: f("bristle", 0.0),
                lighting: b("lighting", false),
                angle: f("angle", -60.0),
                shine: f("shine", 0.0),
            },
        ),
        "color_halftone" => color_halftone(
            input,
            f("radius", 4.0).clamp(4.0, 127.0),
            [f("angle0", 108.0), f("angle1", 162.0), f("angle2", 90.0)],
        ),
        "crystallize" => crystallize(
            input,
            f("cell_size", 10.0).max(3.0) as f32,
            f("seed", 42.0) as u32,
        ),
        "mosaic" => mosaic(input, f("cell_size", 8.0).round().max(2.0) as usize),
        "twirl" => twirl(input, f("angle", 50.0)),
        "spherize" => spherize(input, f("amount", 50.0), SphereMode::Normal),
        "pinch" => pinch(input, f("amount", 50.0)),
        "ripple" => ripple(input, f("amount", 100.0), RippleSize::Medium),
        "zigzag" => zigzag(
            input,
            f("amount", 20.0),
            f("ridges", 5.0).max(1.0),
            ZigZagStyle::PondRipples,
        ),
        "radial_blur" => radial_blur_zoom(input, f("amount", 10.0), f("cx", 0.5), f("cy", 0.5)),
        "invert" => {
            let mut s = input.clone();
            if s.depth() == PixelDepth::U8 {
                invert_rgba8(&mut s);
            }
            s
        }
        "desaturate" => desaturate(input),
        "brightness_contrast" => brightness_contrast(
            input,
            f("brightness", 0.0).round() as i32,
            f("contrast", 0.0).round() as i32,
            b("legacy", false),
        ),
        "exposure" => exposure(
            input,
            f("exposure", 0.0) as f32,
            f("offset", 0.0) as f32,
            f("gamma", 1.0) as f32,
        ),
        "vibrance" => vibrance(input, f("vibrance", 0.0), f("saturation", 0.0)),
        "hue_saturation" => {
            let mut p = HueSaturationParams::default();
            p.master.hue = f("hue", 0.0).round() as i32;
            p.master.saturation = f("saturation", 0.0).round() as i32;
            p.master.lightness = f("lightness", 0.0).round() as i32;
            p.colorize = b("colorize", false);
            hue_saturation(input, &p)
        }
        _ => input.clone(),
    }
}

/// Blends `filtered` over `base` according to the Smart Filter's blend mode, opacity, and optional mask.
fn blend_smart_filter_result(
    base: &Surface,
    filtered: &Surface,
    entry: &SmartFilterEntry,
    filter_mask: Option<&Surface>,
) -> Surface {
    if entry.blend_mode == BlendMode::Normal && entry.opacity >= 1.0 && filter_mask.is_none() {
        return filtered.clone();
    }
    let w = base.width().min(filtered.width());
    let h = base.height().min(filtered.height());
    let depth = base.depth();
    let op_work = russet_core::ps_opacity_working(entry.opacity, depth);
    let mut out = base.clone();

    for y in 0..h {
        for x in 0..w {
            let mcov = filter_mask
                .filter(|m| x < m.width() && y < m.height())
                .map_or(1.0, |m| m.get_pixel_f32(x, y).r.clamp(0.0, 1.0));
            if mcov <= 0.0 {
                continue;
            }
            let bp = base.get_pixel_f32(x, y);
            let fp = filtered.get_pixel_f32(x, y);
            let blended = if depth == PixelDepth::F32 {
                let q_op = (entry.opacity.clamp(0.0, 1.0) * 255.0).round() / 255.0;
                blend_linear_hdr_pixel(
                    bp,
                    Pixel::new(fp.r, fp.g, fp.b, fp.a * mcov),
                    q_op,
                    entry.blend_mode,
                )
            } else {
                blend_integer_pixel(
                    bp,
                    Pixel::new(fp.r, fp.g, fp.b, fp.a * mcov),
                    entry.blend_mode,
                    op_work,
                    depth,
                )
            };
            out.set_pixel_f32(x, y, blended);
        }
    }
    out
}

/// Full non-destructive Smart Object rendering pipeline:
/// 1. Resolve pristine source (recursively compositing nested `EmbeddedDocument` if present)
/// 2. Apply `AffineTransform` via lossless bicubic resampling onto canvas `(width × height)`
/// 3. Execute every enabled `SmartFilterEntry` sequentially with its blend mode, opacity, and `filter_mask`
pub fn render_smart_object(
    so: &SmartObjectData,
    canvas_w: u32,
    canvas_h: u32,
    depth: PixelDepth,
    encoding: ColorEncoding,
) -> Surface {
    let raw = resolve_smart_object_source(so, depth, encoding);
    let mut current = resample_affine(&raw, so.transform, canvas_w, canvas_h, depth, encoding);

    if so.smart_filters_enabled && !so.smart_filters.is_empty() {
        let mask_ref = if so.filter_mask_enabled {
            so.filter_mask.as_deref()
        } else {
            None
        };
        for entry in &so.smart_filters {
            if !entry.enabled {
                continue;
            }
            let filtered = execute_smart_filter(&current, entry);
            current = blend_smart_filter_result(&current, &filtered, entry, mask_ref);
        }
    }

    current
}

#[derive(Clone, Copy)]
struct BicubicScaleTap {
    index: usize,
    weight: i32,
    alpha_weight: i32,
}

fn bicubic_layer_scale_kernel(x: f64) -> f64 {
    if x < 1.0 {
        1.25 * x * x * x - 2.25 * x * x + 1.0
    } else if x < 2.0 {
        -0.75 * x * x * x + 3.75 * x * x - 6.0 * x + 3.0
    } else {
        0.0
    }
}

fn bicubic_layer_scale_footprints(input: usize, output: usize) -> Vec<Vec<BicubicScaleTap>> {
    const PRECISION: i32 = 1 << 14;
    let dilation = (output as f64 / input as f64).min(1.0);
    let radius = 2.0 / dilation;
    let mut out = Vec::with_capacity(output);
    for index in 0..output {
        let center = (index as f64 + 0.5) * input as f64 / output as f64 - 0.5;
        if center < 0.0 || center > (input - 1) as f64 {
            let nearest = if center < 0.0 { 0 } else { input - 1 };
            out.push(vec![BicubicScaleTap {
                index: nearest,
                weight: PRECISION,
                alpha_weight: PRECISION,
            }]);
            continue;
        }
        let origin = center.floor();
        let phase = ((center - origin) * 128.0).round_ties_even() / 128.0;
        let location = origin + phase;
        let first = (location - radius).ceil() as isize;
        let last = (location + radius).floor() as isize;
        let count = (last - first + 1).max(0) as usize;
        let mut weights = Vec::with_capacity(count);
        let mut sum = 0.0f64;
        for i in first..=last {
            let w = bicubic_layer_scale_kernel((location - i as f64).abs() * dilation);
            weights.push(w);
            sum += w;
        }
        let mut codes: Vec<i32> = weights
            .iter()
            .map(|&w| (w / sum * PRECISION as f64) as i32)
            .collect();
        let closest = location.round() as isize;
        let peak = if (location - location.floor() - 0.5).abs() < 1e-12 {
            closest - 1
        } else {
            closest
        };
        let peak_idx = (peak - first).clamp(0, codes.len() as isize - 1) as usize;
        let code_sum: i32 = codes.iter().sum();
        codes[peak_idx] += PRECISION - code_sum;

        let mut taps = Vec::with_capacity(codes.len());
        for (offset, &weight) in codes.iter().enumerate() {
            if weight == 0 {
                continue;
            }
            let i = first + offset as isize;
            let inside = i >= 0 && i < input as isize;
            taps.push(BicubicScaleTap {
                index: i.clamp(0, input as isize - 1) as usize,
                weight,
                alpha_weight: if inside { weight } else { 0 },
            });
        }
        out.push(taps);
    }
    out
}

fn extend_hidden_color_u8(pixels: &mut [[u8; 4]], width: usize, height: usize) -> bool {
    let mut has_transparent = false;
    let mut has_visible = false;
    for p in pixels.iter() {
        if p[3] == 0 {
            has_transparent = true;
        } else {
            has_visible = true;
        }
        if has_transparent && has_visible {
            break;
        }
    }
    if !has_visible {
        return false;
    }
    if !has_transparent {
        return true;
    }
    let count = pixels.len();
    let mut distances = vec![(width + height) as i32; count];
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            if pixels[i][3] != 0 {
                distances[i] = 0;
                continue;
            }
            if x > 0 {
                distances[i] = distances[i].min(distances[i - 1] + 1);
            }
            if y > 0 {
                distances[i] = distances[i].min(distances[i - width] + 1);
            }
        }
    }
    for y in (0..height).rev() {
        for x in (0..width).rev() {
            let i = y * width + x;
            if x + 1 < width {
                distances[i] = distances[i].min(distances[i + 1] + 1);
            }
            if y + 1 < height {
                distances[i] = distances[i].min(distances[i + width] + 1);
            }
        }
    }
    let filled = i32::MIN;
    let dist_bits = i32::MAX;
    let mut route = Vec::new();
    for start in 0..count {
        if distances[start] <= 0 {
            continue;
        }
        let mut i = start;
        route.clear();
        while distances[i] > 0 {
            route.push(i);
            let wanted = distances[i] - 1;
            let x = i % width;
            if i + width < count && (distances[i + width] & dist_bits) == wanted {
                i += width;
            } else if i >= width && (distances[i - width] & dist_bits) == wanted {
                i -= width;
            } else if x + 1 < width && (distances[i + 1] & dist_bits) == wanted {
                i += 1;
            } else {
                i -= 1;
            }
        }
        let mut color = pixels[i];
        color[3] = 0;
        for &r in &route {
            pixels[r] = color;
            distances[r] |= filled;
        }
    }
    true
}

#[inline]
fn q14_round_u8(v: i32) -> u8 {
    ((v + (1 << 13)) >> 14).clamp(0, 255) as u8
}

/// Photoshop RGB8 committed layer separable Q14 bicubic scale (matching Photato `BicubicLayerScale`).
fn bicubic_layer_scale_u8(
    src: &Surface,
    bw: usize,
    bh: usize,
    bx: isize,
    by: isize,
    dst_w: u32,
    dst_h: u32,
) -> Surface {
    let sw = src.width() as usize;
    let sh = src.height() as usize;
    let raw = src.bytes();
    let mut src_px: Vec<[u8; 4]> = raw
        .chunks_exact(4)
        .take(sw * sh)
        .map(|c| [c[0], c[1], c[2], c[3]])
        .collect();
    if !extend_hidden_color_u8(&mut src_px, sw, sh) {
        return Surface::new(dst_w, dst_h);
    }

    let horiz = bicubic_layer_scale_footprints(sw, bw);
    let vert = bicubic_layer_scale_footprints(sh, bh);

    // Horizontal pass: sh x bw
    let mut mid = vec![[0u8; 4]; sh * bw];
    mid.par_chunks_exact_mut(bw)
        .enumerate()
        .for_each(|(sy, row)| {
            let srow = &src_px[sy * sw..(sy + 1) * sw];
            for dx in 0..bw {
                let mut sr = 0i32;
                let mut sg = 0i32;
                let mut sb = 0i32;
                let mut sa = 0i32;
                for t in &horiz[dx] {
                    let p = srow[t.index];
                    sr += (p[0] as i32) * t.weight;
                    sg += (p[1] as i32) * t.weight;
                    sb += (p[2] as i32) * t.weight;
                    sa += (p[3] as i32) * t.alpha_weight;
                }
                row[dx] = [
                    q14_round_u8(sr),
                    q14_round_u8(sg),
                    q14_round_u8(sb),
                    q14_round_u8(sa),
                ];
            }
        });

    // Vertical pass directly into destination canvas (clipped to dst_w x dst_h)
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let mut out_bytes = vec![0u8; dw * dh * 4];
    out_bytes
        .par_chunks_exact_mut(dw * 4)
        .enumerate()
        .for_each(|(cy, out_row)| {
            let dy_i = cy as isize - by;
            if dy_i < 0 || dy_i >= bh as isize {
                return;
            }
            let vtaps = &vert[dy_i as usize];
            for cx in 0..dw {
                let dx_i = cx as isize - bx;
                if dx_i < 0 || dx_i >= bw as isize {
                    continue;
                }
                let dx = dx_i as usize;
                let mut sr = 0i32;
                let mut sg = 0i32;
                let mut sb = 0i32;
                let mut sa = 0i32;
                for t in vtaps {
                    let p = mid[t.index * bw + dx];
                    sr += (p[0] as i32) * t.weight;
                    sg += (p[1] as i32) * t.weight;
                    sb += (p[2] as i32) * t.weight;
                    sa += (p[3] as i32) * t.alpha_weight;
                }
                let o = cx * 4;
                out_row[o] = q14_round_u8(sr);
                out_row[o + 1] = q14_round_u8(sg);
                out_row[o + 2] = q14_round_u8(sb);
                out_row[o + 3] = q14_round_u8(sa);
            }
        });

    Surface::from_rgba8(dst_w, dst_h, out_bytes).unwrap_or_else(|_| Surface::new(dst_w, dst_h))
}
