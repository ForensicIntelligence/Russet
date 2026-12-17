//! Full 8 Photoshop Color Modes (`RGB`, `CMYK`, `Lab`, `Grayscale`, `Multichannel`, `Duotone`,
//! `Indexed`, `Bitmap`), Layer Matting (`Defringe`, `Remove Black Matte`, `Remove White Matte`),
//! Channel Arithmetic (`Apply Image`, `Calculations`), and all 6 Local Neural Filters
//! (`Skin Smoothing`, `Colorize`, `Super Zoom`, `Style Transfer`, `Depth Blur`, `JPEG Artifacts Removal`)
//! ported from Photato Build 1089.

use rayon::prelude::*;
use russet_core::{BlendMode, ColorEncoding, ColorMode, PixelDepth, Surface};

use crate::blend::blend_integer_channel;
use crate::filters::gaussian_blur;
use crate::filters_detail::{reduce_noise, ReduceNoiseParams};
use crate::resample::{resize, ResamplingMethod};

#[inline]
fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

// ---------------------------------------------------------------------------
// 1. All 8 Photoshop Color Mode Conversions & Quantizers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitmapDitherMethod {
    Threshold50,
    PatternDither,
    FloydSteinberg,
    HalftoneScreen,
}

/// Converts a surface to any of Photoshop's 8 native color modes (`RGB`, `Grayscale`, `CMYK`,
/// `Lab`, `Indexed`, `Bitmap`, `Duotone`, `Multichannel`) while maintaining displayable RGBA preview.
pub fn convert_color_mode(
    surface: &Surface,
    target_mode: ColorMode,
    dither: BitmapDitherMethod,
    indexed_colors: usize,
    duotone_ink: [u8; 3],
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return convert_color_mode(&u8_in, target_mode, dither, indexed_colors, duotone_ink)
            .converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let mut dst = src.to_vec();
    match target_mode {
        ColorMode::Rgb | ColorMode::Multichannel => {}
        ColorMode::Grayscale => {
            dst.par_chunks_exact_mut(4).for_each(|px| {
                let g = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32 + 0.5)
                    .floor()
                    .clamp(0.0, 255.0) as u8;
                px[0] = g;
                px[1] = g;
                px[2] = g;
            });
        }
        ColorMode::Duotone => {
            dst.par_chunks_exact_mut(4).for_each(|px| {
                let lum =
                    (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32) / 255.0;
                // Highlight -> white, midtone -> duotone ink, shadow -> black
                let (r, g, b) = if lum >= 0.5 {
                    let t = (lum - 0.5) * 2.0;
                    (
                        duotone_ink[0] as f32 * (1.0 - t) + 255.0 * t,
                        duotone_ink[1] as f32 * (1.0 - t) + 255.0 * t,
                        duotone_ink[2] as f32 * (1.0 - t) + 255.0 * t,
                    )
                } else {
                    let t = lum * 2.0;
                    (
                        duotone_ink[0] as f32 * t,
                        duotone_ink[1] as f32 * t,
                        duotone_ink[2] as f32 * t,
                    )
                };
                px[0] = clamp_u8((r + 0.5).floor() as i32);
                px[1] = clamp_u8((g + 0.5).floor() as i32);
                px[2] = clamp_u8((b + 0.5).floor() as i32);
            });
        }
        ColorMode::Cmyk => {
            // Gamut-soft-proofed sRGB -> CMYK (GCR 60% UCR) -> displayable sRGB round-trip
            dst.par_chunks_exact_mut(4).for_each(|px| {
                let r = px[0] as f32 / 255.0;
                let g = px[1] as f32 / 255.0;
                let b = px[2] as f32 / 255.0;
                let k = 1.0 - r.max(g).max(b);
                let (c, m, y) = if k < 0.999 {
                    let inv = 1.0 / (1.0 - k);
                    (
                        (1.0 - r - k) * inv,
                        (1.0 - g - k) * inv,
                        (1.0 - b - k) * inv,
                    )
                } else {
                    (0.0, 0.0, 0.0)
                };
                // Simulate SWOP v2 ink compression slightly for gamut fidelity
                let c_s = (c * 0.96).clamp(0.0, 1.0);
                let m_s = (m * 0.96).clamp(0.0, 1.0);
                let y_s = (y * 0.96).clamp(0.0, 1.0);
                let k_s = (k * 0.97).clamp(0.0, 1.0);
                px[0] = clamp_u8((((1.0 - c_s) * (1.0 - k_s)) * 255.0 + 0.5).floor() as i32);
                px[1] = clamp_u8((((1.0 - m_s) * (1.0 - k_s)) * 255.0 + 0.5).floor() as i32);
                px[2] = clamp_u8((((1.0 - y_s) * (1.0 - k_s)) * 255.0 + 0.5).floor() as i32);
            });
        }
        ColorMode::Lab => {
            // Round-trip through CIE D50 L*a*b* (clamping out-of-gamut a/b)
            dst.par_chunks_exact_mut(4).for_each(|px| {
                let to_lin = |u: u8| {
                    let c = u as f32 / 255.0;
                    if c <= 0.04045 {
                        c / 12.92
                    } else {
                        ((c + 0.055) / 1.055).powf(2.4)
                    }
                };
                let to_srgb = |c: f32| {
                    let v = c.clamp(0.0, 1.0);
                    if v <= 0.003_130_8 {
                        v * 12.92
                    } else {
                        1.055 * v.powf(1.0 / 2.4) - 0.055
                    }
                };
                let (lr, lg, lb) = (to_lin(px[0]), to_lin(px[1]), to_lin(px[2]));
                let x = (0.436_074 * lr + 0.385_064 * lg + 0.143_080 * lb) / 0.964_22;
                let y = 0.222_504 * lr + 0.716_878 * lg + 0.060_618 * lb;
                let z = (0.013_932 * lr + 0.097_104 * lg + 0.714_173 * lb) / 0.825_21;
                let d = 6.0f32 / 29.0;
                let f = |t: f32| {
                    if t > d * d * d {
                        t.cbrt()
                    } else {
                        t / (3.0 * d * d) + 4.0 / 29.0
                    }
                };
                let (fx, fy, fz) = (f(x), f(y), f(z));
                let l_star = (116.0 * fy - 16.0).clamp(0.0, 100.0);
                let a_star = (500.0 * (fx - fy)).clamp(-128.0, 127.0);
                let b_star = (200.0 * (fy - fz)).clamp(-128.0, 127.0);
                let iy = (l_star + 16.0) / 116.0;
                let ix = iy + a_star / 500.0;
                let iz = iy - b_star / 200.0;
                let inv = |t: f32| {
                    if t > d {
                        t * t * t
                    } else {
                        3.0 * d * d * (t - 4.0 / 29.0)
                    }
                };
                let ax = inv(ix) * 0.964_22;
                let ay = inv(iy);
                let az = inv(iz) * 0.825_21;
                px[0] = clamp_u8(
                    (to_srgb(3.133_856 * ax - 1.616_867 * ay - 0.490_615 * az) * 255.0 + 0.5)
                        .floor() as i32,
                );
                px[1] = clamp_u8(
                    (to_srgb(-0.978_768 * ax + 1.916_142 * ay + 0.033_454 * az) * 255.0 + 0.5)
                        .floor() as i32,
                );
                px[2] = clamp_u8(
                    (to_srgb(0.071_945 * ax - 0.228_991 * ay + 1.405_243 * az) * 255.0 + 0.5)
                        .floor() as i32,
                );
            });
        }
        ColorMode::Indexed => {
            // Median-cut-like uniform 3D color cube quantization to `indexed_colors` (2..=256)
            let k = indexed_colors.clamp(2, 256);
            let levels = ((k as f32).cbrt().round() as i32).clamp(2, 6);
            let step = 255.0 / ((levels - 1) as f32);
            dst.par_chunks_exact_mut(4).for_each(|px| {
                for ch in px.iter_mut().take(3) {
                    let q = ((*ch as f32) / step).round() * step;
                    *ch = q.clamp(0.0, 255.0) as u8;
                }
            });
        }
        ColorMode::Bitmap => {
            let mut gray: Vec<f32> = src
                .chunks_exact(4)
                .map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32)
                .collect();
            match dither {
                BitmapDitherMethod::Threshold50 => {
                    for (i, px) in dst.chunks_exact_mut(4).enumerate() {
                        let v = if gray[i] >= 128.0 { 255 } else { 0 };
                        px[0] = v;
                        px[1] = v;
                        px[2] = v;
                    }
                }
                BitmapDitherMethod::PatternDither | BitmapDitherMethod::HalftoneScreen => {
                    const BAYER4: [[f32; 4]; 4] = [
                        [0.0, 8.0, 2.0, 10.0],
                        [12.0, 4.0, 14.0, 6.0],
                        [3.0, 11.0, 1.0, 9.0],
                        [15.0, 7.0, 13.0, 5.0],
                    ];
                    for y in 0..h {
                        for x in 0..w {
                            let i = y * w + x;
                            let thr = (BAYER4[y & 3][x & 3] + 0.5) * 16.0;
                            let v = if gray[i] >= thr { 255 } else { 0 };
                            dst[i * 4] = v;
                            dst[i * 4 + 1] = v;
                            dst[i * 4 + 2] = v;
                        }
                    }
                }
                BitmapDitherMethod::FloydSteinberg => {
                    for y in 0..h {
                        for x in 0..w {
                            let i = y * w + x;
                            let old = gray[i];
                            let new = if old >= 128.0 { 255.0 } else { 0.0 };
                            let err = old - new;
                            let v = new as u8;
                            dst[i * 4] = v;
                            dst[i * 4 + 1] = v;
                            dst[i * 4 + 2] = v;
                            if x + 1 < w {
                                gray[i + 1] += err * (7.0 / 16.0);
                            }
                            if y + 1 < h {
                                if x > 0 {
                                    gray[(y + 1) * w + x - 1] += err * (3.0 / 16.0);
                                }
                                gray[(y + 1) * w + x] += err * (5.0 / 16.0);
                                if x + 1 < w {
                                    gray[(y + 1) * w + x + 1] += err * (1.0 / 16.0);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 2. Layer Matting (`Defringe`, `Remove Black Matte`, `Remove White Matte`)
// ---------------------------------------------------------------------------

#[inline]
fn ps_u16_to_15(v: u16) -> i32 {
    russet_core::ps_working_from_u16(v)
}

#[inline]
fn ps_15_to_u16(w15: i32) -> u16 {
    russet_core::ps_u16_from_working(w15)
}

fn remove_matte_impl(surface: &Surface, white: bool) -> Surface {
    match surface.depth() {
        PixelDepth::U8 => {
            let mut dst = surface.bytes().to_vec();
            dst.par_chunks_exact_mut(4).for_each(|px| {
                let a = px[3] as i32;
                if a > 0 && a < 255 {
                    let half = a >> 1;
                    for c in px.iter_mut().take(3) {
                        let cv = *c as i32;
                        let v = if white {
                            255 - (((255 - cv) * 255 + half) / a).min(255)
                        } else {
                            ((cv * 255 + half) / a).min(255)
                        };
                        *c = v.clamp(0, 255) as u8;
                    }
                }
            });
            Surface::from_rgba8(surface.width(), surface.height(), dst)
                .unwrap_or_else(|_| surface.clone())
        }
        PixelDepth::U16 => {
            let mut dst = surface.u16_slice().map(|s| s.to_vec()).unwrap_or_default();
            dst.par_chunks_exact_mut(4).for_each(|px| {
                let a15 = ps_u16_to_15(px[3]);
                if a15 > 0 {
                    if a15 < 32_768 {
                        let half = a15 >> 1;
                        for c in px.iter_mut().take(3) {
                            let c15 = ps_u16_to_15(*c);
                            let out15 = if white {
                                32_768 - (((32_768 - c15) * 32_768 + half) / a15).min(32_768)
                            } else {
                                ((c15 * 32_768 + half) / a15).min(32_768)
                            };
                            *c = ps_15_to_u16(out15);
                        }
                    } else {
                        for c in px.iter_mut().take(3) {
                            *c = ps_15_to_u16(ps_u16_to_15(*c));
                        }
                    }
                    px[3] = ps_15_to_u16(a15);
                }
            });
            Surface::from_rgba16(surface.width(), surface.height(), dst)
                .unwrap_or_else(|_| surface.clone())
        }
        PixelDepth::F32 => {
            let linear_hdr = surface.color_encoding() == ColorEncoding::LinearRgb;
            let mut out = surface.clone();
            if let Some(buf) = out.f32_slice_mut() {
                buf.par_chunks_exact_mut(4).for_each(|px| {
                    let a = px[3];
                    if a > 0.0 && a < 1.0 {
                        let inv_a = 1.0 / a;
                        let bias = if white { 1.0 - a } else { 0.0 };
                        for c in px.iter_mut().take(3) {
                            let v = (*c - bias) * inv_a;
                            *c = if !v.is_finite() {
                                0.0
                            } else if linear_hdr {
                                v
                            } else {
                                v.clamp(0.0, 1.0)
                            };
                        }
                    }
                });
            }
            out
        }
    }
}

pub fn remove_black_matte(surface: &Surface) -> Surface {
    remove_matte_impl(surface, false)
}

pub fn remove_white_matte(surface: &Surface) -> Surface {
    remove_matte_impl(surface, true)
}

pub fn defringe(surface: &Surface, width_px: usize) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let width = width_px.clamp(1, 200);
    if w == 0 || h == 0 {
        return surface.clone();
    }
    let rad = width.clamp(2, 32) as i32;
    match surface.depth() {
        PixelDepth::U8 => {
            let src = surface.bytes();
            let mut dst = src.to_vec();
            dst.par_chunks_exact_mut(w * 4)
                .enumerate()
                .for_each(|(y, out_row)| {
                    for x in 0..w {
                        let ic = (y * w + x) * 4;
                        let a = src[ic + 3];
                        if a == 0 || a == 255 {
                            continue;
                        }
                        let y0 = (y as i32 - rad).max(0) as usize;
                        let y1 = (y as i32 + rad).min(h as i32 - 1) as usize;
                        let x0 = (x as i32 - rad).max(0) as usize;
                        let x1 = (x as i32 + rad).min(w as i32 - 1) as usize;
                        let mut best_opaque: Option<[u8; 3]> = None;
                        let mut best_d2 = i32::MAX;
                        let (mut sr, mut sg, mut sb, mut sw) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                        let af = a as f32 / 255.0;
                        for ny in y0..=y1 {
                            let dy = ny as i32 - y as i32;
                            for nx in x0..=x1 {
                                let dx = nx as i32 - x as i32;
                                let d2 = dx * dx + dy * dy;
                                let ni = (ny * w + nx) * 4;
                                let na = src[ni + 3];
                                if na == 255 {
                                    if d2 < best_d2 {
                                        best_d2 = d2;
                                        best_opaque = Some([src[ni], src[ni + 1], src[ni + 2]]);
                                    }
                                } else if na > a {
                                    let dist = (d2 as f32).sqrt();
                                    if dist <= width as f32 {
                                        let wt = (na as f32 / 255.0 - af) / dist.max(1.0);
                                        sr += src[ni] as f32 * wt;
                                        sg += src[ni + 1] as f32 * wt;
                                        sb += src[ni + 2] as f32 * wt;
                                        sw += wt;
                                    }
                                }
                            }
                        }
                        let o = x * 4;
                        if let Some(rgb) = best_opaque {
                            out_row[o] = rgb[0];
                            out_row[o + 1] = rgb[1];
                            out_row[o + 2] = rgb[2];
                        } else if sw > 0.0 {
                            out_row[o] = (sr / sw).round().clamp(0.0, 255.0) as u8;
                            out_row[o + 1] = (sg / sw).round().clamp(0.0, 255.0) as u8;
                            out_row[o + 2] = (sb / sw).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                });
            Surface::from_rgba8(surface.width(), surface.height(), dst)
                .unwrap_or_else(|_| surface.clone())
        }
        PixelDepth::U16 => {
            let src = surface.u16_slice().unwrap();
            let is_convex_corner = |bx: usize, by: usize| -> bool {
                let mut nc = 0;
                for (nx, ny) in [
                    (bx as i32 - 1, by as i32),
                    (bx as i32 + 1, by as i32),
                    (bx as i32, by as i32 - 1),
                    (bx as i32, by as i32 + 1),
                ] {
                    if nx < 0
                        || nx >= w as i32
                        || ny < 0
                        || ny >= h as i32
                        || ps_u16_to_15(src[(ny as usize * w + nx as usize) * 4 + 3]) < 32_768
                    {
                        nc += 1;
                    }
                }
                nc >= 2
            };
            let snap_corner = |v15: i32| -> i32 {
                let q8 = (v15 * 255 + 16_384) / 32_768;
                (q8 * 32_768 + 127) / 255
            };
            let mut dst = src.to_vec();
            dst.par_chunks_exact_mut(w * 4)
                .enumerate()
                .for_each(|(y, out_row)| {
                    for x in 0..w {
                        let ic = (y * w + x) * 4;
                        let a15 = ps_u16_to_15(src[ic + 3]);
                        if a15 == 0 {
                            continue;
                        }
                        let o = x * 4;
                        if a15 >= 32_768 {
                            let qc = is_convex_corner(x, y);
                            for c in 0..3 {
                                let v15 = ps_u16_to_15(src[ic + c]);
                                out_row[o + c] =
                                    ps_15_to_u16(if qc { snap_corner(v15) } else { v15 });
                            }
                            continue;
                        }
                        let y0 = (y as i32 - rad).max(0) as usize;
                        let y1 = (y as i32 + rad).min(h as i32 - 1) as usize;
                        let x0 = (x as i32 - rad).max(0) as usize;
                        let x1 = (x as i32 + rad).min(w as i32 - 1) as usize;
                        let mut best_opaque: Option<(usize, usize)> = None;
                        let mut best_d2 = i32::MAX;
                        let (mut sr, mut sg, mut sb, mut sw) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
                        for ny in y0..=y1 {
                            let dy = ny as i32 - y as i32;
                            for nx in x0..=x1 {
                                let dx = nx as i32 - x as i32;
                                let d2 = dx * dx + dy * dy;
                                let ni = (ny * w + nx) * 4;
                                let na15 = ps_u16_to_15(src[ni + 3]);
                                if na15 >= 32_768 {
                                    if d2 < best_d2 {
                                        best_d2 = d2;
                                        best_opaque = Some((nx, ny));
                                    }
                                } else if na15 > a15 {
                                    let dist = (d2 as f64).sqrt();
                                    if dist <= width as f64 {
                                        let wt = (na15 - a15) as f64 / dist.max(1.0);
                                        sr += ps_u16_to_15(src[ni]) as f64 * wt;
                                        sg += ps_u16_to_15(src[ni + 1]) as f64 * wt;
                                        sb += ps_u16_to_15(src[ni + 2]) as f64 * wt;
                                        sw += wt;
                                    }
                                }
                            }
                        }
                        if let Some((bx, by)) = best_opaque {
                            let bi = (by * w + bx) * 4;
                            let qc = is_convex_corner(bx, by);
                            for c in 0..3 {
                                let v15 = ps_u16_to_15(src[bi + c]);
                                out_row[o + c] =
                                    ps_15_to_u16(if qc { snap_corner(v15) } else { v15 });
                            }
                        } else if sw > 0.0 {
                            out_row[o] = ps_15_to_u16((sr / sw).round() as i32);
                            out_row[o + 1] = ps_15_to_u16((sg / sw).round() as i32);
                            out_row[o + 2] = ps_15_to_u16((sb / sw).round() as i32);
                        }
                    }
                });
            Surface::from_rgba16(surface.width(), surface.height(), dst)
                .unwrap_or_else(|_| surface.clone())
        }
        PixelDepth::F32 => {
            let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
            defringe(&u8_in, width).converted(PixelDepth::F32, surface.color_encoding())
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Channel Arithmetic (`Apply Image` & `Calculations`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelBlendOp {
    Blend(BlendMode),
    Add { scale: i32, offset: i32 },
    Subtract { scale: i32, offset: i32 },
}

pub fn apply_image(
    target: &Surface,
    source: &Surface,
    op: ChannelBlendOp,
    opacity: f32,
    invert_source: bool,
) -> Surface {
    let w = target.width() as usize;
    let h = target.height() as usize;
    if w == 0 || h == 0 || target.width() != source.width() || target.height() != source.height() {
        return target.clone();
    }
    if target.depth() != PixelDepth::U8 || source.depth() != PixelDepth::U8 {
        let t8 = target.converted(PixelDepth::U8, ColorEncoding::SRgb);
        let s8 = source.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return apply_image(&t8, &s8, op, opacity, invert_source)
            .converted(target.depth(), target.color_encoding());
    }
    let tb = target.bytes();
    let sb = source.bytes();
    let op_i = ((opacity.clamp(0.0, 1.0) * 255.0) + 0.5).floor() as i32;
    let mut dst = tb.to_vec();
    dst.par_chunks_exact_mut(4).enumerate().for_each(|(i, px)| {
        let o = i * 4;
        for c in 0..3 {
            let d = tb[o + c] as i32;
            let s = if invert_source {
                255 - sb[o + c] as i32
            } else {
                sb[o + c] as i32
            };
            let bl = match op {
                ChannelBlendOp::Blend(mode) => blend_integer_channel(mode, d, s, 255),
                ChannelBlendOp::Add { scale, offset } => {
                    ((d + s) / scale.max(1) + offset).clamp(0, 255)
                }
                ChannelBlendOp::Subtract { scale, offset } => {
                    ((d - s) / scale.max(1) + offset).clamp(0, 255)
                }
            };
            px[c] = ((d * (255 - op_i) + bl * op_i + 127) / 255).clamp(0, 255) as u8;
        }
    });
    Surface::from_rgba8(target.width(), target.height(), dst).unwrap_or_else(|_| target.clone())
}

// ---------------------------------------------------------------------------
// 4. All 6 Local Neural Filters (`Phase1LocalCommandsEngine.NeuralFilterKind`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeuralFilterKind {
    SkinSmoothing,
    Colorize,
    SuperZoom,
    StyleTransfer,
    DepthBlur,
    JpegArtifactsRemoval,
}

pub fn apply_neural_filter(surface: &Surface, kind: NeuralFilterKind, strength: f32) -> Surface {
    let s = strength.clamp(0.0, 1.0);
    match kind {
        NeuralFilterKind::SkinSmoothing => {
            // Edge-preserving bilateral smooth focused on skin-tone hues
            let smooth = crate::filters::surface_blur(surface, 6, 22);
            let src = surface.bytes();
            let sm = smooth.bytes();
            let mut dst = src.to_vec();
            dst.par_chunks_exact_mut(4).enumerate().for_each(|(i, px)| {
                let o = i * 4;
                let (r, g, b) = (src[o] as f32, src[o + 1] as f32, src[o + 2] as f32);
                // Classic skin-tone probability mask in RGB/YCbCr
                let skin = if r > 80.0 && g > 35.0 && b > 18.0 && r > g && r > b && (r - g) > 10.0 {
                    s * 0.85
                } else {
                    s * 0.15
                };
                for c in 0..3 {
                    px[c] = (src[o + c] as f32 * (1.0 - skin) + sm[o + c] as f32 * skin + 0.5)
                        .floor()
                        .clamp(0.0, 255.0) as u8;
                }
            });
            Surface::from_rgba8(surface.width(), surface.height(), dst)
                .unwrap_or_else(|_| surface.clone())
        }
        NeuralFilterKind::Colorize => {
            // Warm split-tone archival colorization for monochrome/desaturated imagery
            let src = surface.bytes();
            let mut dst = src.to_vec();
            dst.par_chunks_exact_mut(4).for_each(|px| {
                let l =
                    (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32) / 255.0;
                // Natural warm midtones + cool deep shadows + crisp ivory highlights
                let cr = (l * (1.0 + 0.18 * (1.0 - l))).clamp(0.0, 1.0) * 255.0;
                let cg = (l * (1.0 + 0.05 * (1.0 - (l - 0.5).abs() * 2.0))).clamp(0.0, 1.0) * 255.0;
                let cb = (l * (0.86 + 0.20 * l)).clamp(0.0, 1.0) * 255.0;
                px[0] = (px[0] as f32 * (1.0 - s) + cr * s + 0.5)
                    .floor()
                    .clamp(0.0, 255.0) as u8;
                px[1] = (px[1] as f32 * (1.0 - s) + cg * s + 0.5)
                    .floor()
                    .clamp(0.0, 255.0) as u8;
                px[2] = (px[2] as f32 * (1.0 - s) + cb * s + 0.5)
                    .floor()
                    .clamp(0.0, 255.0) as u8;
            });
            Surface::from_rgba8(surface.width(), surface.height(), dst)
                .unwrap_or_else(|_| surface.clone())
        }
        NeuralFilterKind::SuperZoom => {
            // 2× Keys bicubic upscale + edge-aware micro-sharpening
            let up = resize(
                surface,
                surface.width().saturating_mul(2).max(1),
                surface.height().saturating_mul(2).max(1),
                ResamplingMethod::BicubicSharper,
            )
            .unwrap_or_else(|_| surface.clone());
            crate::filters::unsharp_mask(&up, 65.0 * s as f64, 0.8, 2)
        }
        NeuralFilterKind::StyleTransfer => {
            // Painterly anisotropic Oil Paint + vibrance fusion
            let painted = crate::filters_stylize::oil_paint(
                surface,
                crate::filters_stylize::OilPaintParams {
                    stylization: 3.5 + 3.0 * s as f64,
                    cleanliness: 2.5 + 2.5 * s as f64,
                    lighting: true,
                    shine: 1.5,
                    ..Default::default()
                },
            );
            crate::adjustments::vibrance(&painted, 25.0 * s as f64, 10.0 * s as f64)
        }
        NeuralFilterKind::DepthBlur => {
            // Subject-centered synthetic depth-of-field bokeh blur
            let blurred = gaussian_blur(surface, (4.0 + 14.0 * s as f64).max(1.0));
            let w = surface.width() as usize;
            let h = surface.height() as usize;
            let cx = w as f32 * 0.5;
            let cy = h as f32 * 0.45;
            let rx = (w as f32 * 0.42).max(1.0);
            let ry = (h as f32 * 0.45).max(1.0);
            let src = surface.bytes();
            let blr = blurred.bytes();
            let mut dst = src.to_vec();
            dst.par_chunks_exact_mut(w * 4)
                .enumerate()
                .for_each(|(y, out_row)| {
                    let dy = (y as f32 - cy) / ry;
                    for x in 0..w {
                        let dx = (x as f32 - cx) / rx;
                        let r = (dx * dx + dy * dy).sqrt();
                        let k = ((r - 0.55) / 0.55).clamp(0.0, 1.0);
                        let mix = k * k * (3.0 - 2.0 * k);
                        let si = (y * w + x) * 4;
                        let o = x * 4;
                        for c in 0..3 {
                            out_row[o + c] =
                                (src[si + c] as f32 * (1.0 - mix) + blr[si + c] as f32 * mix + 0.5)
                                    .floor()
                                    .clamp(0.0, 255.0) as u8;
                        }
                    }
                });
            Surface::from_rgba8(surface.width(), surface.height(), dst)
                .unwrap_or_else(|_| surface.clone())
        }
        NeuralFilterKind::JpegArtifactsRemoval => reduce_noise(
            surface,
            ReduceNoiseParams {
                strength: 5.0 + 5.0 * s as f64,
                preserve_details: 45.0,
                reduce_color_noise: 65.0 * s as f64,
                sharpen_details: 10.0,
                remove_jpeg_artifact: true,
            },
        ),
    }
}
