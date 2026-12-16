//! Photoshop 2026 (27.2.0)-calibrated Image Size resampling (`Nearest`, `Bilinear`, `Bicubic`,
//! `Bicubic Sharper`, `Bicubic Smoother`) ported from Photato Build 1089's `PhotoshopCalibratedWave9`.

use rayon::prelude::*;
use russet_core::{ps_normalized_from_working, ps_working_from_f32, Pixel, PixelDepth, Surface};

/// Resampling kernel matching Adobe Photoshop 2026 (`Image Size` & `Free Transform`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResamplingMethod {
    Nearest,
    Bilinear,
    Bicubic,
    BicubicSharper,
    BicubicSmoother,
}

#[inline]
fn keys_cubic(t: f64, a: f64) -> f64 {
    let x = t.abs();
    if x < 1.0 {
        ((a + 2.0) * x - (a + 3.0)) * x * x + 1.0
    } else if x < 2.0 {
        ((a * x - 5.0 * a) * x + 8.0 * a) * x - 4.0 * a
    } else {
        0.0
    }
}

fn build_separable_taps(
    src_len: usize,
    dst_len: usize,
    method: ResamplingMethod,
) -> Vec<Vec<(usize, f64)>> {
    let scale = (src_len as f64) / (dst_len as f64);
    let base_scale = scale.max(1.0);
    let (kscale, a) = match method {
        ResamplingMethod::Bicubic => (base_scale, -0.75),
        ResamplingMethod::BicubicSharper => {
            (base_scale * 1.05, if scale > 1.0 { -1.80 } else { -1.00 })
        }
        ResamplingMethod::BicubicSmoother => (base_scale * 1.15, -0.625),
        ResamplingMethod::Bilinear => (base_scale, 0.0),
        ResamplingMethod::Nearest => (1.0, 0.0),
    };
    let radius = match method {
        ResamplingMethod::Bilinear => kscale,
        _ => 2.0 * kscale,
    };

    let mut taps = Vec::with_capacity(dst_len);
    for d in 0..dst_len {
        let center = ((d as f64) + 0.5) * scale;
        if method == ResamplingMethod::Nearest {
            let cs = ((center.floor() as isize).clamp(0, src_len as isize - 1)) as usize;
            taps.push(vec![(cs, 1.0)]);
            continue;
        }
        let lo = (center - radius - 0.5).floor() as isize;
        let hi = (center + radius - 0.5).ceil() as isize;
        let mut raw: Vec<(usize, f64)> = Vec::new();
        let mut wsum = 0.0;
        for s in lo..=hi {
            let u = ((s as f64) + 0.5 - center).abs() / kscale;
            let w = if method == ResamplingMethod::Bilinear {
                (1.0 - u).max(0.0)
            } else {
                keys_cubic(u, a)
            };
            if w != 0.0 {
                let cs = s.clamp(0, src_len as isize - 1) as usize;
                raw.push((cs, w));
                wsum += w;
            }
        }
        if wsum != 0.0 {
            for (_, w) in &mut raw {
                *w /= wsum;
            }
        }
        taps.push(raw);
    }
    taps
}

/// Photoshop 27.2.0 calibrated separable H-then-V image resize across `RGB8`, `RGB16`, and `RGB32F`.
pub fn resize(
    surface: &Surface,
    dst_w: u32,
    dst_h: u32,
    method: ResamplingMethod,
) -> Result<Surface, &'static str> {
    if dst_w == 0 || dst_h == 0 {
        return Err("resize dimensions must be positive");
    }
    let src_w = surface.width() as usize;
    let src_h = surface.height() as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    if dw == src_w && dh == src_h {
        return Ok(surface.clone());
    }

    let h_taps = build_separable_taps(src_w, dw, method);
    let v_taps = build_separable_taps(src_h, dh, method);

    if surface.depth() == PixelDepth::U8 || surface.depth() == PixelDepth::U16 {
        let is16 = surface.depth() == PixelDepth::U16;
        let max_val = if is16 { 32_768 } else { 255 };
        let mut src_buf = vec![0i32; src_w * src_h * 4];
        if is16 {
            for y in 0..src_h {
                for x in 0..src_w {
                    let p = surface.get_pixel_f32(x as u32, y as u32);
                    let i = (y * src_w + x) * 4;
                    src_buf[i] = ps_working_from_f32(p.r, PixelDepth::U16);
                    src_buf[i + 1] = ps_working_from_f32(p.g, PixelDepth::U16);
                    src_buf[i + 2] = ps_working_from_f32(p.b, PixelDepth::U16);
                    src_buf[i + 3] = ps_working_from_f32(p.a, PixelDepth::U16);
                }
            }
        } else {
            for (d, &b) in src_buf.iter_mut().zip(surface.bytes().iter()) {
                *d = b as i32;
            }
        }

        // Horizontal pass with Photoshop intermediate clamp & round to working grid
        let mut h_buf = vec![0i32; src_h * dw * 4];
        h_buf
            .par_chunks_exact_mut(dw * 4)
            .enumerate()
            .for_each(|(y, drow)| {
                let srow = &src_buf[y * src_w * 4..(y + 1) * src_w * 4];
                for (dx, taps) in h_taps.iter().enumerate() {
                    let (mut r, mut g, mut b, mut a) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
                    for &(sx, wt) in taps {
                        let si = sx * 4;
                        r += srow[si] as f64 * wt;
                        g += srow[si + 1] as f64 * wt;
                        b += srow[si + 2] as f64 * wt;
                        a += srow[si + 3] as f64 * wt;
                    }
                    let d = dx * 4;
                    drow[d] = ((r + 0.5).floor() as i32).clamp(0, max_val);
                    drow[d + 1] = ((g + 0.5).floor() as i32).clamp(0, max_val);
                    drow[d + 2] = ((b + 0.5).floor() as i32).clamp(0, max_val);
                    drow[d + 3] = ((a + 0.5).floor() as i32).clamp(0, max_val);
                }
            });

        // Vertical pass
        let mut v_buf = vec![0i32; dh * dw * 4];
        v_buf
            .par_chunks_exact_mut(dw * 4)
            .enumerate()
            .for_each(|(dy, drow)| {
                let taps = &v_taps[dy];
                for dx in 0..dw {
                    let (mut r, mut g, mut b, mut a) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
                    for &(sy, wt) in taps {
                        let si = (sy * dw + dx) * 4;
                        r += h_buf[si] as f64 * wt;
                        g += h_buf[si + 1] as f64 * wt;
                        b += h_buf[si + 2] as f64 * wt;
                        a += h_buf[si + 3] as f64 * wt;
                    }
                    let d = dx * 4;
                    drow[d] = ((r + 0.5).floor() as i32).clamp(0, max_val);
                    drow[d + 1] = ((g + 0.5).floor() as i32).clamp(0, max_val);
                    drow[d + 2] = ((b + 0.5).floor() as i32).clamp(0, max_val);
                    drow[d + 3] = ((a + 0.5).floor() as i32).clamp(0, max_val);
                }
            });

        let mut out =
            Surface::new_with_depth(dst_w, dst_h, surface.depth(), surface.color_encoding());
        if is16 {
            for y in 0..dh {
                for x in 0..dw {
                    let i = (y * dw + x) * 4;
                    out.set_pixel_f32(
                        x as u32,
                        y as u32,
                        Pixel::new(
                            ps_normalized_from_working(v_buf[i], PixelDepth::U16),
                            ps_normalized_from_working(v_buf[i + 1], PixelDepth::U16),
                            ps_normalized_from_working(v_buf[i + 2], PixelDepth::U16),
                            ps_normalized_from_working(v_buf[i + 3], PixelDepth::U16),
                        ),
                    );
                }
            }
        } else {
            for (d, &v) in out.bytes_mut().iter_mut().zip(v_buf.iter()) {
                *d = v as u8;
            }
        }
        return Ok(out);
    }

    // Float32 HDR separable pass
    let mut h_buf = vec![Pixel::CLEAR; src_h * dw];
    for y in 0..src_h {
        for (dx, taps) in h_taps.iter().enumerate() {
            let (mut r, mut g, mut b, mut a) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for &(sx, wt) in taps {
                let p = surface.get_pixel_f32(sx as u32, y as u32);
                r += p.r as f64 * wt;
                g += p.g as f64 * wt;
                b += p.b as f64 * wt;
                a += p.a as f64 * wt;
            }
            h_buf[y * dw + dx] = Pixel::new(r as f32, g as f32, b as f32, a as f32);
        }
    }
    let mut out = Surface::new_with_depth(dst_w, dst_h, PixelDepth::F32, surface.color_encoding());
    for (dy, taps) in v_taps.iter().enumerate() {
        for dx in 0..dw {
            let (mut r, mut g, mut b, mut a) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for &(sy, wt) in taps {
                let p = h_buf[sy * dw + dx];
                r += p.r as f64 * wt;
                g += p.g as f64 * wt;
                b += p.b as f64 * wt;
                a += p.a as f64 * wt;
            }
            out.set_pixel_f32(
                dx as u32,
                dy as u32,
                Pixel::new(r as f32, g as f32, b as f32, a as f32),
            );
        }
    }
    Ok(out)
}
