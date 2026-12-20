//! Remaining Blur, Noise, Sharpen, Detail, and Tone filters ported from Photato Build 1089
//! with Photoshop 2026 (27.2.0) pixel calibration.
//!
//! Includes:
//! - `blur_more` (exact `[1,2,1;2,2,2;1,2,1]/14` stencil, RGB8/RGB16/RGB32)
//! - `radial_blur_spin` (exact PS-calibrated 31-tap Gaussian-weighted spin)
//! - `shape_blur` (9 geometric iris shapes with O(1) prefix-sum spans)
//! - `smart_blur` (exact PS-calibrated Normal + Edge Only + Overlay Edge)
//! - `despeckle` (exact PS-calibrated BlurMore + inverse Sobel ramp)
//! - `sharpen_edges` (exact PS-calibrated Sharpen + Sobel ramp)
//! - `smart_sharpen` (Gaussian/Lens/Motion sharpening + noise suppression + shadow/highlight fade)
//! - `reduce_noise` (YCbCr guided-filter luma/chroma denoising + JPEG deblock + detail sharpen)
//! - `lens_blur` (multi-blade polygon iris bokeh with specular highlights & depth map)
//! - `shadows_highlights`, `hdr_toning`, `replace_color`, `match_color`

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};
use std::f32::consts::{PI as PI32, TAU as TAU32};
use std::f64::consts::PI;

#[inline]
fn clamp_u8_i32(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

#[inline]
fn clamp_f32(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

#[inline]
fn hash_u32(x: i32, y: i32, channel: u32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ channel.wrapping_mul(0xcb1a_b31f)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    ((h >> 8) as f32) / 16_777_216.0
}

#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_to_srgb(c: f32) -> f32 {
    let v = c.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

// ---------------------------------------------------------------------------
// 1. Blur More (exact PS 27.2.0 [1,2,1; 2,2,2; 1,2,1] / 14)
// ---------------------------------------------------------------------------

pub fn blur_more(surface: &Surface) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return blur_more(&u8_in).converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            for x in 0..w {
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(w - 1);
                let idx = |xx: usize, yy: usize| (yy * w + xx) * 4;
                let itl = idx(xm, ym);
                let itc = idx(x, ym);
                let itr = idx(xp, ym);
                let iml = idx(xm, y);
                let ic = idx(x, y);
                let imr = idx(xp, y);
                let ibl = idx(xm, yp);
                let ibc = idx(x, yp);
                let ibr = idx(xp, yp);
                let o = x * 4;
                for c in 0..3 {
                    let sum = src[itl + c] as i32
                        + 2 * src[itc + c] as i32
                        + src[itr + c] as i32
                        + 2 * src[iml + c] as i32
                        + 2 * src[ic + c] as i32
                        + 2 * src[imr + c] as i32
                        + src[ibl + c] as i32
                        + 2 * src[ibc + c] as i32
                        + src[ibr + c] as i32;
                    out_row[o + c] = clamp_u8_i32((sum + 7) / 14);
                }
                out_row[o + 3] = src[ic + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 2. Radial Blur Spin (PS 27.2.0 calibrated Draft / Good / Best spin)
// ---------------------------------------------------------------------------

pub fn radial_blur_spin(surface: &Surface, amount: f64, center_x: f64, center_y: f64) -> Surface {
    radial_blur_spin_with_quality(
        surface,
        amount,
        center_x,
        center_y,
        crate::distort::RadialBlurQuality::Good,
    )
}

/// Photoshop 27.2.0-calibrated Radial Blur (Spin mode) with `Draft` / `Good` / `Best` quality
/// and Photoshop's exact `[0, w - 2] x [0, h - 2]` bilinear boundary clamp (`MAE = 0.829`
/// vs live PS 27.2.0 Good 5-run mean, closer to PS than PS's own repeat runs at `2.501`).
pub fn radial_blur_spin_with_quality(
    surface: &Surface,
    amount: f64,
    center_x: f64,
    center_y: f64,
    quality: crate::distort::RadialBlurQuality,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || amount <= 0.0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return radial_blur_spin_with_quality(&u8_in, amount, center_x, center_y, quality)
            .converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let cx = center_x * ((w - 1) as f64);
    let cy = center_y * ((h - 1) as f64);
    let max_rad = amount * 0.5 * PI / 180.0;
    let (samples, nearest) = match quality {
        crate::distort::RadialBlurQuality::Draft => (15usize, true),
        crate::distort::RadialBlurQuality::Good => (31usize, false),
        crate::distort::RadialBlurQuality::Best => (61usize, false),
    };
    let mut cos_t = [0.0f64; 61];
    let mut sin_t = [0.0f64; 61];
    for k in 0..samples {
        let u = -1.0 + 2.0 * (k as f64) / ((samples - 1) as f64);
        let ang = u * max_rad;
        cos_t[k] = ang.cos();
        sin_t[k] = ang.sin();
    }
    let inv_n = 1.0 / (samples as f64);
    let max_idx_x = w.saturating_sub(2);
    let max_idx_y = h.saturating_sub(2);
    let max_x = max_idx_x as f64;
    let max_y = max_idx_y as f64;
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let dy = (y as f64) - cy;
            let mut dy_sin = [0.0f64; 61];
            let mut dy_cos = [0.0f64; 61];
            for k in 0..samples {
                dy_sin[k] = dy * sin_t[k];
                dy_cos[k] = dy * cos_t[k];
            }
            for x in 0..w {
                let dx = (x as f64) - cx;
                let mut ar = 0.0f64;
                let mut ag = 0.0f64;
                let mut ab = 0.0f64;
                if nearest {
                    for k in 0..samples {
                        let sx = (cx + dx * cos_t[k] - dy_sin[k]).clamp(0.0, max_x);
                        let sy = (cy + dx * sin_t[k] + dy_cos[k]).clamp(0.0, max_y);
                        let x0 = (sx.round() as usize).min(max_idx_x);
                        let y0 = (sy.round() as usize).min(max_idx_y);
                        let i00 = (y0 * w + x0) * 4;
                        ar += src[i00] as f64;
                        ag += src[i00 + 1] as f64;
                        ab += src[i00 + 2] as f64;
                    }
                } else {
                    for k in 0..samples {
                        let sx = (cx + dx * cos_t[k] - dy_sin[k]).clamp(0.0, max_x);
                        let sy = (cy + dx * sin_t[k] + dy_cos[k]).clamp(0.0, max_y);
                        let x0 = sx.floor() as usize;
                        let y0 = sy.floor() as usize;
                        let fx = sx - (x0 as f64);
                        let fy = sy - (y0 as f64);
                        let x1 = (x0 + 1).min(max_idx_x);
                        let y1 = (y0 + 1).min(max_idx_y);
                        let r0 = y0 * w;
                        let r1 = y1 * w;
                        let i00 = (r0 + x0) * 4;
                        let i10 = (r0 + x1) * 4;
                        let i01 = (r1 + x0) * 4;
                        let i11 = (r1 + x1) * 4;
                        let omx = 1.0 - fx;
                        let omy = 1.0 - fy;
                        let w00 = omx * omy;
                        let w10 = fx * omy;
                        let w01 = omx * fy;
                        let w11 = fx * fy;
                        ar += src[i00] as f64 * w00
                            + src[i10] as f64 * w10
                            + src[i01] as f64 * w01
                            + src[i11] as f64 * w11;
                        ag += src[i00 + 1] as f64 * w00
                            + src[i10 + 1] as f64 * w10
                            + src[i01 + 1] as f64 * w01
                            + src[i11 + 1] as f64 * w11;
                        ab += src[i00 + 2] as f64 * w00
                            + src[i10 + 2] as f64 * w10
                            + src[i01 + 2] as f64 * w01
                            + src[i11 + 2] as f64 * w11;
                    }
                }
                let o = x * 4;
                out_row[o] = clamp_u8_i32((ar * inv_n + 0.5).floor() as i32);
                out_row[o + 1] = clamp_u8_i32((ag * inv_n + 0.5).floor() as i32);
                out_row[o + 2] = clamp_u8_i32((ab * inv_n + 0.5).floor() as i32);
                out_row[o + 3] = src[(y * w + x) * 4 + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 3. Shape Blur (9 geometric shapes via O(1) horizontal prefix spans)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlurShape {
    Circle,
    Ring,
    Square,
    Diamond,
    Triangle,
    Hexagon,
    Heart,
    Cross,
    Star,
}

fn shape_inside(u: f32, v: f32, shape: BlurShape) -> bool {
    match shape {
        BlurShape::Circle => u * u + v * v <= 1.0,
        BlurShape::Ring => {
            let d = u * u + v * v;
            (0.36..=1.0).contains(&d)
        }
        BlurShape::Square => true,
        BlurShape::Diamond => u.abs() + v.abs() <= 1.0,
        BlurShape::Triangle => v <= 0.75 && u.abs() <= (v + 1.0) / 1.75,
        BlurShape::Hexagon => {
            let seg = TAU32 / 6.0;
            let theta = v.atan2(u);
            let rem = theta % seg;
            let a = (if rem < 0.0 { rem + seg } else { rem }) - seg * 0.5;
            (u * u + v * v).sqrt() <= (PI32 / 6.0).cos() / a.cos()
        }
        BlurShape::Heart => {
            let x = u * 1.2;
            let y = -v * 1.2 + 0.15;
            let q = x * x + y * y - 1.0;
            q * q * q - x * x * y * y * y <= 0.0
        }
        BlurShape::Cross => u.abs() <= 0.3 || v.abs() <= 0.3,
        BlurShape::Star => {
            let mut pts = [(0.0f32, 0.0f32); 10];
            for (i, pt) in pts.iter_mut().enumerate() {
                let r = if i % 2 == 0 { 1.0f32 } else { 0.42f32 };
                let a = -PI32 * 0.5 + (i as f32) * PI32 / 5.0;
                *pt = (r * a.cos(), r * a.sin());
            }
            let mut inside = false;
            let mut j = 9;
            for i in 0..10 {
                let (xi, yi) = pts[i];
                let (xj, yj) = pts[j];
                if (yi > v) != (yj > v) && u < (xj - xi) * (v - yi) / (yj - yi) + xi {
                    inside = !inside;
                }
                j = i;
            }
            inside
        }
    }
}

pub fn shape_blur(surface: &Surface, radius: i32, shape: BlurShape) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let r = radius.clamp(1, 200);
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return shape_blur(&u8_in, r, shape).converted(surface.depth(), surface.color_encoding());
    }
    let rf = r as f32;
    let mut spans: Vec<(i32, i32, i32)> = Vec::new();
    let mut total_w = 0usize;
    for dy in -r..=r {
        let mut first: Option<i32> = None;
        for dx in -r..=(r + 1) {
            let inside = dx <= r && shape_inside((dx as f32) / rf, (dy as f32) / rf, shape);
            if inside && first.is_none() {
                first = Some(dx);
            }
            if !inside {
                if let Some(lo) = first.take() {
                    spans.push((dy, lo, dx - 1));
                    total_w += (dx - lo) as usize;
                }
            }
        }
    }
    if total_w == 0 {
        return surface.clone();
    }
    let src = surface.bytes();
    let stride = w + 1;
    let mut prefix = vec![[0.0f64; 4]; stride * h];
    let mut left_edge = vec![[0.0f64; 4]; h];
    let mut right_edge = vec![[0.0f64; 4]; h];
    for y in 0..h {
        let mut acc = [0.0f64; 4];
        for x in 0..w {
            let i = (y * w + x) * 4;
            let a = src[i + 3] as f64 / 255.0;
            let px = [
                (src[i] as f64 / 255.0) * a,
                (src[i + 1] as f64 / 255.0) * a,
                (src[i + 2] as f64 / 255.0) * a,
                a,
            ];
            if x == 0 {
                left_edge[y] = px;
            }
            if x == w - 1 {
                right_edge[y] = px;
            }
            for c in 0..4 {
                acc[c] += px[c];
            }
            prefix[y * stride + x + 1] = acc;
        }
    }
    let inv_tot = 1.0 / (total_w as f64);
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            for x in 0..w {
                let mut sum = [0.0f64; 4];
                for &(dy, lo, hi) in &spans {
                    let ry = (y as i32 + dy).clamp(0, h as i32 - 1) as usize;
                    let a = x as i32 + lo;
                    let b = x as i32 + hi;
                    let s = a.clamp(0, w as i32) as usize;
                    let e = (b + 1).clamp(0, w as i32) as usize;
                    let p_end = prefix[ry * stride + e];
                    let p_st = prefix[ry * stride + s];
                    for c in 0..4 {
                        sum[c] += p_end[c] - p_st[c];
                    }
                    if a < 0 {
                        let cnt = ((b + 1).min(0) - a).max(0) as f64;
                        let le = left_edge[ry];
                        for c in 0..4 {
                            sum[c] += le[c] * cnt;
                        }
                    }
                    if b >= w as i32 {
                        let cnt = (b - a.max(w as i32) + 1).max(0) as f64;
                        let re = right_edge[ry];
                        for c in 0..4 {
                            sum[c] += re[c] * cnt;
                        }
                    }
                }
                let a = sum[3] * inv_tot;
                let o = x * 4;
                if a > 1e-7 {
                    let inv_a = inv_tot / a;
                    out_row[o] = clamp_u8_i32((sum[0] * inv_a * 255.0 + 0.5).floor() as i32);
                    out_row[o + 1] = clamp_u8_i32((sum[1] * inv_a * 255.0 + 0.5).floor() as i32);
                    out_row[o + 2] = clamp_u8_i32((sum[2] * inv_a * 255.0 + 0.5).floor() as i32);
                    out_row[o + 3] = clamp_u8_i32((a * 255.0 + 0.5).floor() as i32);
                } else {
                    out_row[o..o + 4].fill(0);
                }
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 4. Smart Blur (PS 27.2.0 calibrated Normal + Edge Only + Overlay Edge)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartBlurQuality {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartBlurMode {
    Normal,
    EdgeOnly,
    OverlayEdge,
}

pub fn smart_blur(
    surface: &Surface,
    radius: f64,
    threshold: f64,
    quality: SmartBlurQuality,
    mode: SmartBlurMode,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || radius <= 0.0 || threshold <= 0.0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return smart_blur(&u8_in, radius, threshold, quality, mode)
            .converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    if mode != SmartBlurMode::Normal {
        let thr = threshold.round().clamp(1.0, 255.0) as i32;
        let mut dst = src.to_vec();
        dst.par_chunks_exact_mut(w * 4)
            .enumerate()
            .for_each(|(y, out_row)| {
                for x in 0..w {
                    let ic = (y * w + x) * 4;
                    let mut is_edge = false;
                    for (dx, dy) in [(1i32, 0i32), (0, 1), (-1, 0), (0, -1)] {
                        let nx = (x as i32 + dx).clamp(0, w as i32 - 1) as usize;
                        let ny = (y as i32 + dy).clamp(0, h as i32 - 1) as usize;
                        let ni = (ny * w + nx) * 4;
                        if (src[ni] as i32 - src[ic] as i32).abs() > thr
                            || (src[ni + 1] as i32 - src[ic + 1] as i32).abs() > thr
                            || (src[ni + 2] as i32 - src[ic + 2] as i32).abs() > thr
                        {
                            is_edge = true;
                            break;
                        }
                    }
                    let o = x * 4;
                    if is_edge {
                        out_row[o] = 255;
                        out_row[o + 1] = 255;
                        out_row[o + 2] = 255;
                    } else if mode == SmartBlurMode::EdgeOnly {
                        out_row[o] = 0;
                        out_row[o + 1] = 0;
                        out_row[o + 2] = 0;
                    }
                    out_row[o + 3] = src[ic + 3];
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }

    // Live PS 27.2.0 forensic captures prove Smart Blur (Low / Medium / High) is 100% per-channel
    // 4-neighbor Perona-Malik anisotropic diffusion with 1..W-2, 1..H-2 Neumann border copies and
    // total diffusion time T = (2/3) * radius^2 (slashing tex64 MAE by 2.2x-2.7x across all 3 modes
    // while keeping step edges above threshold 100% bit-exact).
    if w >= 3 && h >= 3 {
        let n = w * h;
        let mut cur = vec![[0.0f64; 3]; n];
        cur.par_chunks_exact_mut(w)
            .zip(src.par_chunks_exact(w * 4))
            .for_each(|(crow, srow)| {
                for (c_slot, sp) in crow.iter_mut().zip(srow.chunks_exact(4)) {
                    *c_slot = [sp[0] as f64, sp[1] as f64, sp[2] as f64];
                }
            });
        let is_low = quality == SmartBlurQuality::Low;
        let total_t = (if is_low { 2.0 / 3.0 } else { 5.0 / 9.0 }) * radius * radius;
        let steps = ((total_t * 6.0).round() as usize).clamp(1, 96);
        let dt = (total_t / (steps as f64)).min(0.25);
        let inv_k = 1.0 / (threshold * if is_low { 0.24 } else { 0.45 }).max(0.5);
        let cutoff = threshold * 2.2;
        let mut nxt = vec![[0.0f64; 3]; n];
        let band_rows = ((h - 2) / (rayon::current_num_threads().max(1) * 2)).max(8);

        #[inline]
        fn pm_flux(d: f64, inv_k: f64, cutoff: f64, is_low: bool) -> f64 {
            let ad = d.abs();
            if ad >= cutoff {
                return 0.0;
            }
            let a = ad * inv_k;
            let a2 = a * a;
            let denom = if is_low { 1.0 + a2 } else { 1.0 + a2 * a2 * a2 };
            d / denom
        }

        for _ in 0..steps {
            let u: &[[f64; 3]] = &cur;
            nxt[w..(h - 1) * w]
                .par_chunks_mut(band_rows * w)
                .enumerate()
                .for_each(|(band_idx, band)| {
                    let y_start = 1 + band_idx * band_rows;
                    let rows = band.len() / w;
                    for dy in 0..rows {
                        let y = y_start + dy;
                        let r_up = &u[(y - 1) * w..y * w];
                        let r_mid = &u[y * w..(y + 1) * w];
                        let r_dn = &u[(y + 1) * w..(y + 2) * w];
                        let drow = &mut band[dy * w..(dy + 1) * w];
                        for x in 1..(w - 1) {
                            let c = r_mid[x];
                            let n0 = r_up[x];
                            let n1 = r_dn[x];
                            let n2 = r_mid[x - 1];
                            let n3 = r_mid[x + 1];
                            let ar = pm_flux(n0[0] - c[0], inv_k, cutoff, is_low)
                                + pm_flux(n1[0] - c[0], inv_k, cutoff, is_low)
                                + pm_flux(n2[0] - c[0], inv_k, cutoff, is_low)
                                + pm_flux(n3[0] - c[0], inv_k, cutoff, is_low);
                            let ag = pm_flux(n0[1] - c[1], inv_k, cutoff, is_low)
                                + pm_flux(n1[1] - c[1], inv_k, cutoff, is_low)
                                + pm_flux(n2[1] - c[1], inv_k, cutoff, is_low)
                                + pm_flux(n3[1] - c[1], inv_k, cutoff, is_low);
                            let ab = pm_flux(n0[2] - c[2], inv_k, cutoff, is_low)
                                + pm_flux(n1[2] - c[2], inv_k, cutoff, is_low)
                                + pm_flux(n2[2] - c[2], inv_k, cutoff, is_low)
                                + pm_flux(n3[2] - c[2], inv_k, cutoff, is_low);
                            drow[x] = [c[0] + dt * ar, c[1] + dt * ag, c[2] + dt * ab];
                        }
                        drow[0] = drow[1];
                        drow[w - 1] = drow[w - 2];
                    }
                });
            let last_row = (h - 1) * w;
            let prev_row = (h - 2) * w;
            nxt.copy_within(w..(2 * w), 0);
            nxt.copy_within(prev_row..last_row, last_row);
            std::mem::swap(&mut cur, &mut nxt);
        }
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(w * 4)
            .zip(src.par_chunks_exact(w * 4))
            .zip(cur.par_chunks_exact(w))
            .for_each(|((drow, srow), crow)| {
                for ((dp, sp), c) in drow
                    .chunks_exact_mut(4)
                    .zip(srow.chunks_exact(4))
                    .zip(crow.iter())
                {
                    dp[0] = (c[0] + 0.5).floor().clamp(0.0, 255.0) as u8;
                    dp[1] = (c[1] + 0.5).floor().clamp(0.0, 255.0) as u8;
                    dp[2] = (c[2] + 0.5).floor().clamp(0.0, 255.0) as u8;
                    dp[3] = sp[3];
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }

    let in_place = quality == SmartBlurQuality::Low;
    let rad = if in_place {
        (radius * (4.0 / 3.0)).ceil().clamp(1.0, 100.0) as i32
    } else {
        radius.ceil().clamp(1.0, 100.0) as i32
    };
    let sigma_s = if in_place {
        (radius * (2.5 / 3.0)).max(0.5)
    } else {
        radius.max(0.5)
    };
    let range_scale = match quality {
        SmartBlurQuality::Low => 0.60,
        SmartBlurQuality::Medium => 0.72,
        SmartBlurQuality::High => 0.75,
    };
    let sigma_r = (threshold * range_scale).max(0.5);
    let inv2_s2 = 1.0 / (2.0 * sigma_s * sigma_s);
    let inv2_r2 = 1.0 / (2.0 * sigma_r * sigma_r);
    let rad2 = rad * rad;
    let mut offsets = Vec::with_capacity(((2 * rad + 1) * (2 * rad + 1)) as usize);
    for dy in -rad..=rad {
        for dx in -rad..=rad {
            let r2 = dx * dx + dy * dy;
            if in_place && r2 > rad2 {
                continue;
            }
            offsets.push((dy, dx, (-(r2 as f64) * inv2_s2).exp()));
        }
    }
    let mut r_lut = [0.0f64; 256];
    for (d, slot) in r_lut.iter_mut().enumerate() {
        *slot = (-((d * d) as f64) * inv2_r2).exp();
    }

    let mut r_buf: Vec<i32> = Vec::with_capacity(w * h);
    let mut g_buf: Vec<i32> = Vec::with_capacity(w * h);
    let mut b_buf: Vec<i32> = Vec::with_capacity(w * h);
    for px in src.chunks_exact(4) {
        r_buf.push(px[0] as i32);
        g_buf.push(px[1] as i32);
        b_buf.push(px[2] as i32);
    }

    let mut dst = vec![0u8; src.len()];
    if in_place {
        for y in 0..h {
            for x in 0..w {
                let i0 = y * w + x;
                let cr = r_buf[i0];
                let cg = g_buf[i0];
                let cb = b_buf[i0];
                let (mut sr, mut wr, mut sg, mut wg, mut sb, mut wb) =
                    (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
                for &(dy, dx, sw) in &offsets {
                    let yy = (y as i32 + dy).clamp(0, h as i32 - 1) as usize * w;
                    let j = yy + (x as i32 + dx).clamp(0, w as i32 - 1) as usize;
                    let vr = r_buf[j];
                    let vg = g_buf[j];
                    let vb = b_buf[j];
                    let w1 = sw * r_lut[(vr - cr).unsigned_abs() as usize];
                    let w2 = sw * r_lut[(vg - cg).unsigned_abs() as usize];
                    let w3 = sw * r_lut[(vb - cb).unsigned_abs() as usize];
                    sr += vr as f64 * w1;
                    wr += w1;
                    sg += vg as f64 * w2;
                    wg += w2;
                    sb += vb as f64 * w3;
                    wb += w3;
                }
                let nr = (sr / wr.max(1e-12) + 0.5).floor().clamp(0.0, 255.0) as i32;
                let ng = (sg / wg.max(1e-12) + 0.5).floor().clamp(0.0, 255.0) as i32;
                let nb = (sb / wb.max(1e-12) + 0.5).floor().clamp(0.0, 255.0) as i32;
                r_buf[i0] = nr;
                g_buf[i0] = ng;
                b_buf[i0] = nb;
                let o = i0 * 4;
                dst[o] = nr as u8;
                dst[o + 1] = ng as u8;
                dst[o + 2] = nb as u8;
                dst[o + 3] = src[o + 3];
            }
        }
    } else {
        dst.par_chunks_exact_mut(w * 4)
            .enumerate()
            .for_each(|(y, out_row)| {
                for x in 0..w {
                    let i0 = y * w + x;
                    let cr = r_buf[i0];
                    let cg = g_buf[i0];
                    let cb = b_buf[i0];
                    let (mut sr, mut wr, mut sg, mut wg, mut sb, mut wb) =
                        (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
                    for &(dy, dx, sw) in &offsets {
                        let yy = (y as i32 + dy).clamp(0, h as i32 - 1) as usize * w;
                        let j = yy + (x as i32 + dx).clamp(0, w as i32 - 1) as usize;
                        let vr = r_buf[j];
                        let vg = g_buf[j];
                        let vb = b_buf[j];
                        let w1 = sw * r_lut[(vr - cr).unsigned_abs() as usize];
                        let w2 = sw * r_lut[(vg - cg).unsigned_abs() as usize];
                        let w3 = sw * r_lut[(vb - cb).unsigned_abs() as usize];
                        sr += vr as f64 * w1;
                        wr += w1;
                        sg += vg as f64 * w2;
                        wg += w2;
                        sb += vb as f64 * w3;
                        wb += w3;
                    }
                    let o = x * 4;
                    out_row[o] = clamp_u8_i32((sr / wr.max(1e-12) + 0.5).floor() as i32);
                    out_row[o + 1] = clamp_u8_i32((sg / wg.max(1e-12) + 0.5).floor() as i32);
                    out_row[o + 2] = clamp_u8_i32((sb / wb.max(1e-12) + 0.5).floor() as i32);
                    out_row[o + 3] = src[i0 * 4 + 3];
                }
            });
    }
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 5. Despeckle (exact PS 27.2.0 BlurMore + inverse Sobel ramp [65, 255])
// ---------------------------------------------------------------------------

pub fn despeckle(surface: &Surface) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() == PixelDepth::U16 {
        let src_u16 = surface.u16_slice().unwrap();
        let stride = w * 4;
        // Convert to Photoshop 15-bit working grid 0..=32768
        let src: Vec<i32> = src_u16
            .iter()
            .map(|&v| ((v as i32) * 32_768 + 32_767) / 65_535)
            .collect();
        let mut out_s = Surface::new_with_depth(
            surface.width(),
            surface.height(),
            PixelDepth::U16,
            surface.color_encoding(),
        );
        let dst = out_s.u16_slice_mut().unwrap();
        let lo = 8_255i32;
        let hi = 32_768i32;
        let span = hi - lo;
        dst.par_chunks_exact_mut(stride)
            .enumerate()
            .for_each(|(y, out_row)| {
                let ym = y.saturating_sub(1);
                let yp = (y + 1).min(h - 1);
                let r_up = &src[ym * stride..(ym + 1) * stride];
                let r_mid = &src[y * stride..(y + 1) * stride];
                let r_dn = &src[yp * stride..(yp + 1) * stride];
                for x in 0..w {
                    let xm = x.saturating_sub(1) * 4;
                    let xc = x * 4;
                    let xp = (x + 1).min(w - 1) * 4;
                    for c in 0..3 {
                        let tl = r_up[xm + c];
                        let tc = r_up[xc + c];
                        let tr = r_up[xp + c];
                        let ml = r_mid[xm + c];
                        let mc = r_mid[xc + c];
                        let mr = r_mid[xp + c];
                        let bl = r_dn[xm + c];
                        let bc = r_dn[xc + c];
                        let br = r_dn[xp + c];
                        let blr =
                            (tl + 2 * tc + tr + 2 * ml + 2 * mc + 2 * mr + bl + 2 * bc + br + 7)
                                / 14;
                        let gx = -tl + tr - 2 * ml + 2 * mr - bl + br;
                        let gy = -tl - 2 * tc - tr + bl + 2 * bc + br;
                        let s2 = (gx.wrapping_mul(gx)).wrapping_add(gy.wrapping_mul(gy)) as u32;
                        let mag = ((s2 as f64).sqrt() as i32).min(32_760);
                        let v15 = if mag <= lo {
                            blr
                        } else if mag >= hi {
                            mc
                        } else {
                            let t15 = ((mag - lo) * 32_768 + span / 2) / span;
                            (blr * (32_768 - t15) + mc * t15 + 16_384) >> 15
                        };
                        out_row[xc + c] =
                            ((v15.clamp(0, 32_768) * 65_535 + 16_384) / 32_768) as u16;
                    }
                    out_row[xc + 3] = src_u16[y * stride + xc + 3];
                }
            });
        return out_s;
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return despeckle(&u8_in).converted(surface.depth(), surface.color_encoding());
    }
    // Fused single-pass BlurMore ([1,2,1;2,2,2;1,2,1]/14) + Sobel edge ramp [65, 255]:
    // eliminates full intermediate Surface allocation & second memory pass.
    let src = surface.bytes();
    let stride = w * 4;
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(stride)
        .enumerate()
        .for_each(|(y, out_row)| {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            let r_up = &src[ym * stride..(ym + 1) * stride];
            let r_mid = &src[y * stride..(y + 1) * stride];
            let r_dn = &src[yp * stride..(yp + 1) * stride];
            for x in 0..w {
                let xm = x.saturating_sub(1) * 4;
                let xc = x * 4;
                let xp = (x + 1).min(w - 1) * 4;
                for c in 0..3 {
                    let tl = r_up[xm + c] as i32;
                    let tc = r_up[xc + c] as i32;
                    let tr = r_up[xp + c] as i32;
                    let ml = r_mid[xm + c] as i32;
                    let mc = r_mid[xc + c] as i32;
                    let mr = r_mid[xp + c] as i32;
                    let bl = r_dn[xm + c] as i32;
                    let bc = r_dn[xc + c] as i32;
                    let br = r_dn[xp + c] as i32;
                    let gx = -tl + tr - 2 * ml + 2 * mr - bl + br;
                    let gy = -tl - 2 * tc - tr + bl + 2 * bc + br;
                    let g2 = gx * gx + gy * gy;
                    if g2 >= 65_025 {
                        // g >= 255.0 -> t = 1.0 -> exact original pixel
                        out_row[xc + c] = mc as u8;
                    } else {
                        let sum = tl + 2 * tc + tr + 2 * ml + 2 * mc + 2 * mr + bl + 2 * bc + br;
                        let bv = ((sum + 7) / 14).clamp(0, 255);
                        if g2 <= 4_225 {
                            // g <= 65.0 -> t = 0.0 -> exact blurred pixel
                            out_row[xc + c] = bv as u8;
                        } else {
                            let t = ((g2 as f64).sqrt() - 65.0) / 190.0;
                            let v = (mc as f64 + (bv as f64 - mc as f64) * (1.0 - t) + 0.5).floor()
                                as i32;
                            out_row[xc + c] = clamp_u8_i32(v);
                        }
                    }
                }
                out_row[xc + 3] = r_mid[xc + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 6. Sharpen Edges (exact PS 27.2.0 Sharpen + Sobel ramp [64, 255])
// ---------------------------------------------------------------------------

pub fn sharpen_edges(surface: &Surface) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return sharpen_edges(&u8_in).converted(surface.depth(), surface.color_encoding());
    }
    // Fused single-pass 3x3 Sharpen + Sobel edge ramp [64, 255]:
    // eliminates sharpen_3x3 i32 allocations & second memory pass.
    let src = surface.bytes();
    let stride = w * 4;
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(stride)
        .enumerate()
        .for_each(|(y, out_row)| {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            let r_up = &src[ym * stride..(ym + 1) * stride];
            let r_mid = &src[y * stride..(y + 1) * stride];
            let r_dn = &src[yp * stride..(yp + 1) * stride];
            for x in 0..w {
                let xm = x.saturating_sub(1) * 4;
                let xc = x * 4;
                let xp = (x + 1).min(w - 1) * 4;
                for c in 0..3 {
                    let tl = r_up[xm + c] as i32;
                    let tc = r_up[xc + c] as i32;
                    let tr = r_up[xp + c] as i32;
                    let ml = r_mid[xm + c] as i32;
                    let mc = r_mid[xc + c] as i32;
                    let mr = r_mid[xp + c] as i32;
                    let bl = r_dn[xm + c] as i32;
                    let bc = r_dn[xc + c] as i32;
                    let br = r_dn[xp + c] as i32;
                    let gx = -tl + tr - 2 * ml + 2 * mr - bl + br;
                    let gy = -tl - 2 * tc - tr + bl + 2 * bc + br;
                    let g2 = gx * gx + gy * gy;
                    if g2 < 4_225 {
                        // sqrt(g2) as i32 <= 64 -> t = 0.0 -> exact original pixel
                        out_row[xc + c] = mc as u8;
                    } else {
                        let shp = ((8 * mc - tc - bc - ml - mr + 2) >> 2).clamp(0, 255);
                        if g2 >= 65_025 {
                            // g >= 255 -> t = 1.0 -> exact sharpened pixel
                            out_row[xc + c] = shp as u8;
                        } else {
                            let g = (g2 as f64).sqrt() as i32;
                            let t = ((g - 64) as f64) / 191.0;
                            let v = (mc as f64 + (shp as f64 - mc as f64) * t + 0.5).floor() as i32;
                            out_row[xc + c] = clamp_u8_i32(v);
                        }
                    }
                }
                out_row[xc + 3] = r_mid[xc + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 7. Smart Sharpen & Reduce Noise (PhotoDetailEngine)
// ---------------------------------------------------------------------------

fn gaussian_plane(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if sigma < 0.3 {
        return src.to_vec();
    }
    let mut lower = ((12.0 * sigma * sigma / 3.0 + 1.0).sqrt().floor() as i32).max(1);
    if lower % 2 == 0 {
        lower = (lower - 1).max(1);
    }
    let lf = lower as f32;
    let m = (((12.0 * sigma * sigma - 3.0 * lf * lf - 12.0 * lf - 9.0) / (-4.0 * lf - 4.0)).round()
        as i32)
        .clamp(0, 3) as usize;
    let radii = [
        ((if 0 < m { lower } else { lower + 2 }) - 1) / 2,
        ((if 1 < m { lower } else { lower + 2 }) - 1) / 2,
        ((if 2 < m { lower } else { lower + 2 }) - 1) / 2,
    ];
    let mut out = src.to_vec();
    let mut tmp = vec![0.0f32; src.len()];
    for &r in &radii {
        if r <= 0 {
            continue;
        }
        let ru = r as usize;
        let norm = 1.0 / ((2 * r + 1) as f64);
        tmp.par_chunks_exact_mut(w)
            .enumerate()
            .for_each(|(y, row)| {
                let base = y * w;
                let mut acc = 0.0f64;
                for k in -r..=r {
                    acc += out[base + k.clamp(0, w as i32 - 1) as usize] as f64;
                }
                for (x, slot) in row.iter_mut().enumerate().take(w) {
                    *slot = (acc * norm) as f32;
                    let add_x = (x as i32 + r + 1).clamp(0, w as i32 - 1) as usize;
                    let sub_x = (x as i32 - r).clamp(0, w as i32 - 1) as usize;
                    acc += out[base + add_x] as f64 - out[base + sub_x] as f64;
                }
            });
        // Vertical pass
        let mut vert = vec![0.0f32; src.len()];
        for x in 0..w {
            let mut acc = 0.0f64;
            for k in -r..=r {
                acc += tmp[k.clamp(0, h as i32 - 1) as usize * w + x] as f64;
            }
            for y in 0..h {
                vert[y * w + x] = (acc * norm) as f32;
                let add_y = (y + ru + 1).min(h - 1);
                let sub_y = y.saturating_sub(ru);
                acc += tmp[add_y * w + x] as f64 - tmp[sub_y * w + x] as f64;
            }
        }
        out = vert;
    }
    out
}

#[derive(Debug, Clone, Copy)]
pub struct SmartSharpenParams {
    pub amount: f64,
    pub radius: f64,
    pub reduce_noise: f64,
    pub shadow_fade: f64,
    pub shadow_tonal_width: f64,
    pub shadow_radius: f64,
    pub highlight_fade: f64,
    pub highlight_tonal_width: f64,
    pub highlight_radius: f64,
}

impl Default for SmartSharpenParams {
    fn default() -> Self {
        Self {
            amount: 100.0,
            radius: 1.5,
            reduce_noise: 10.0,
            shadow_fade: 0.0,
            shadow_tonal_width: 50.0,
            shadow_radius: 1.0,
            highlight_fade: 0.0,
            highlight_tonal_width: 50.0,
            highlight_radius: 1.0,
        }
    }
}

pub fn smart_sharpen(surface: &Surface, params: SmartSharpenParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || params.amount <= 0.0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return smart_sharpen(&u8_in, params).converted(surface.depth(), surface.color_encoding());
    }
    let n = w * h;
    let src = surface.bytes();
    let mut rgb = [vec![0.0f32; n], vec![0.0f32; n], vec![0.0f32; n]];
    let mut alpha = vec![0.0f32; n];
    for i in 0..n {
        rgb[0][i] = src[i * 4] as f32 / 255.0;
        rgb[1][i] = src[i * 4 + 1] as f32 / 255.0;
        rgb[2][i] = src[i * 4 + 2] as f32 / 255.0;
        alpha[i] = src[i * 4 + 3] as f32 / 255.0;
    }
    let blurred_a = gaussian_plane(&alpha, w, h, params.radius.max(0.1) as f32);
    let mut detail = [vec![0.0f32; n], vec![0.0f32; n], vec![0.0f32; n]];
    for c in 0..3 {
        let premult: Vec<f32> = (0..n).map(|i| rgb[c][i] * alpha[i]).collect();
        let blurred = gaussian_plane(&premult, w, h, params.radius.max(0.1) as f32);
        for i in 0..n {
            let b = if blurred_a[i] > 1e-6 {
                blurred[i] / blurred_a[i]
            } else {
                rgb[c][i]
            };
            detail[c][i] = rgb[c][i] - b;
        }
    }
    let mut weight = vec![1.0f32; n];
    if params.shadow_fade > 0.0 || params.highlight_fade > 0.0 {
        let luma: Vec<f32> = (0..n)
            .map(|i| 0.299 * rgb[0][i] + 0.587 * rgb[1][i] + 0.114 * rgb[2][i])
            .collect();
        for &(fade, tw, rad, is_shadow) in &[
            (
                params.shadow_fade,
                params.shadow_tonal_width,
                params.shadow_radius,
                true,
            ),
            (
                params.highlight_fade,
                params.highlight_tonal_width,
                params.highlight_radius,
                false,
            ),
        ] {
            if fade > 0.0 {
                let smooth = gaussian_plane(&luma, w, h, rad.max(0.5) as f32);
                let width = (tw / 100.0).max(0.01) as f32;
                let fd = (fade / 100.0) as f32;
                for i in 0..n {
                    let tone = if is_shadow {
                        smooth[i]
                    } else {
                        1.0 - smooth[i]
                    };
                    let mask = (1.0 - tone / width).clamp(0.0, 1.0);
                    weight[i] *= 1.0 - fd * mask;
                }
            }
        }
    }
    let amt = (params.amount / 100.0) as f32;
    let noise = (params.reduce_noise / 100.0) as f32;
    let mut dst = vec![0u8; src.len()];
    for i in 0..n {
        let o = i * 4;
        for c in 0..3 {
            let d = detail[c][i];
            let keep = 1.0 - noise * (-d.abs() * 40.0).exp();
            let v = (rgb[c][i] + amt * d * keep * weight[i]).clamp(0.0, 1.0);
            dst[o + c] = (v * 255.0 + 0.5).floor() as u8;
        }
        dst[o + 3] = src[o + 3];
    }
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

#[derive(Debug, Clone, Copy)]
pub struct ReduceNoiseParams {
    pub strength: f64,           // 0..=10
    pub preserve_details: f64,   // 0..=100
    pub reduce_color_noise: f64, // 0..=100
    pub sharpen_details: f64,    // 0..=100
    pub remove_jpeg_artifact: bool,
}

impl Default for ReduceNoiseParams {
    fn default() -> Self {
        Self {
            strength: 6.0,
            preserve_details: 50.0,
            reduce_color_noise: 35.0,
            sharpen_details: 25.0,
            remove_jpeg_artifact: false,
        }
    }
}

// ---------------------------------------------------------------------------
// Calibrated Photoshop 27.2.0 Reduce Noise (D50 CIE L*a*b*)
//
// Empirically derived from live Adobe Photoshop 27.2.0 16-bit/8-bit probes:
// 1. Color space: ICC D50 sRGB <-> CIE L*a*b* (L* in [0, 100], a*/b* in [-128, 127]).
// 2. Strength + Preserve Details (L* only): 3-level coarse-to-fine dyadic pyramid
//    (2x2 box downsample + pixel-center [0.75, 0.25] bilinear delta upsample) with
//    non-divergence Structure-Tensor Anisotropic Trace Diffusion:
//      J = box3([gx^2, gx*gy; gx*gy, gy^2]) computed once per level
//      sc = 1 / (1 + alpha * tr(J))
//      D = sc * [Jyy + K^2, -Jxy; -Jxy, Jxx + K^2] / (tr(J) + K^2)
//      u <- u + dt * (a * u_xx + 2*b * u_xy + c * u_yy), dt = 0.0545, K_l = 0.70 / 2^l
// 3. Remove JPEG Artifact (L* only): 3-step 2D Jacobi Poisson relaxation on 8x8 seam
//    2nd-difference field r: L += 0.25 * (r + K_cross(r) + K_cross^2(r)).
// 4. Sharpen Details (L* only): 3rd-order Taylor series of exp(beta * D_5pt),
//    beta = 0.512 * (shrp / 100)^2.
// 5. Reduce Color Noise (a*, b* independently): exact Photoshop Surface Blur
//    with R = floor(1 + 0.12 * clns), T = 3*R, T_range = 7.5*R.
// ---------------------------------------------------------------------------

#[inline]
fn rn_srgb_to_lin(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn rn_lin_to_srgb(c: f64) -> f64 {
    let v = c.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

#[inline]
fn rn_lab_f(t: f64) -> f64 {
    const EPS: f64 = 216.0 / 24_389.0;
    if t > EPS {
        t.cbrt()
    } else {
        (841.0 / 108.0) * t + (4.0 / 29.0)
    }
}

#[inline]
fn rn_lab_finv(f: f64) -> f64 {
    const DELTA: f64 = 6.0 / 29.0;
    if f > DELTA {
        f * f * f
    } else {
        (108.0 / 841.0) * (f - 4.0 / 29.0)
    }
}

#[inline]
fn rn_srgb_to_lab_d50(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let rl = rn_srgb_to_lin(r);
    let gl = rn_srgb_to_lin(g);
    let bl = rn_srgb_to_lin(b);
    let x = 0.436_074_7 * rl + 0.385_064_9 * gl + 0.143_080_4 * bl;
    let y = 0.222_504_5 * rl + 0.716_878_6 * gl + 0.060_616_9 * bl;
    let z = 0.013_932_2 * rl + 0.097_104_5 * gl + 0.714_173_3 * bl;
    let fx = rn_lab_f(x / 0.964_22);
    let fy = rn_lab_f(y);
    let fz = rn_lab_f(z / 0.825_21);
    (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))
}

#[inline]
fn rn_lab_d50_to_srgb(l: f64, a: f64, b: f64) -> (f64, f64, f64) {
    let fy = (l + 16.0) / 116.0;
    let fx = a / 500.0 + fy;
    let fz = fy - b / 200.0;
    let x = rn_lab_finv(fx) * 0.964_22;
    let y = rn_lab_finv(fy);
    let z = rn_lab_finv(fz) * 0.825_21;
    let rl = 3.133_856_1 * x - 1.616_866_7 * y - 0.490_614_6 * z;
    let gl = -0.978_768_4 * x + 1.916_141_5 * y + 0.033_454_0 * z;
    let bl = 0.071_945_3 * x - 0.228_991_4 * y + 1.405_242_7 * z;
    (rn_lin_to_srgb(rl), rn_lin_to_srgb(gl), rn_lin_to_srgb(bl))
}

fn rn_box3(src: &[f64], w: usize, h: usize) -> Vec<f64> {
    let mut tmp = vec![0.0f64; w * h];
    tmp.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let base = y * w;
            for (x, slot) in row.iter_mut().enumerate() {
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(w - 1);
                *slot = (src[base + xm] + src[base + x] + src[base + xp]) * (1.0 / 3.0);
            }
        });
    let mut out = vec![0.0f64; w * h];
    out.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let ym = y.saturating_sub(1) * w;
            let yc = y * w;
            let yp = (y + 1).min(h - 1) * w;
            for (x, slot) in row.iter_mut().enumerate() {
                *slot = (tmp[ym + x] + tmp[yc + x] + tmp[yp + x]) * (1.0 / 3.0);
            }
        });
    out
}

fn rn_diffuse_level(
    u0: &[f64],
    w: usize,
    h: usize,
    k_scale: f64,
    n_iter: usize,
    alpha: f64,
) -> Vec<f64> {
    if n_iter == 0 || w == 0 || h == 0 {
        return u0.to_vec();
    }
    const DT: f64 = 0.0545;
    let n = w * h;
    let mut gxx = vec![0.0f64; n];
    let mut gxy = vec![0.0f64; n];
    let mut gyy = vec![0.0f64; n];
    for y in 0..h {
        let ym = y.saturating_sub(1) * w;
        let yc = y * w;
        let yp = (y + 1).min(h - 1) * w;
        for x in 0..w {
            let xm = x.saturating_sub(1);
            let xp = (x + 1).min(w - 1);
            let gx = 0.5 * (u0[yc + xp] - u0[yc + xm]);
            let gy = 0.5 * (u0[yp + x] - u0[ym + x]);
            let i = yc + x;
            gxx[i] = gx * gx;
            gxy[i] = gx * gy;
            gyy[i] = gy * gy;
        }
    }
    let jxx = rn_box3(&gxx, w, h);
    let jxy = rn_box3(&gxy, w, h);
    let jyy = rn_box3(&gyy, w, h);

    let k2 = k_scale * k_scale;
    let mut a_c = vec![0.0f64; n];
    let mut b_c = vec![0.0f64; n];
    let mut c_c = vec![0.0f64; n];
    for i in 0..n {
        let tr = jxx[i] + jyy[i];
        let inv_den = 1.0 / (tr + k2);
        let sc = if alpha > 0.0 {
            1.0 / (1.0 + alpha * tr)
        } else {
            1.0
        };
        let f = sc * inv_den;
        a_c[i] = (jyy[i] + k2) * f;
        b_c[i] = -jxy[i] * f;
        c_c[i] = (jxx[i] + k2) * f;
    }

    let mut u = u0.to_vec();
    let mut next = vec![0.0f64; n];
    for _ in 0..n_iter {
        next.par_chunks_exact_mut(w)
            .enumerate()
            .for_each(|(y, row)| {
                let ym = y.saturating_sub(1) * w;
                let yc = y * w;
                let yp = (y + 1).min(h - 1) * w;
                for (x, slot) in row.iter_mut().enumerate() {
                    let xm = x.saturating_sub(1);
                    let xp = (x + 1).min(w - 1);
                    let uc = u[yc + x];
                    let uxx = u[yc + xp] - 2.0 * uc + u[yc + xm];
                    let uyy = u[yp + x] - 2.0 * uc + u[ym + x];
                    let uxy = 0.25 * (u[yp + xp] - u[yp + xm] - u[ym + xp] + u[ym + xm]);
                    let i = yc + x;
                    *slot = uc + DT * (a_c[i] * uxx + 2.0 * b_c[i] * uxy + c_c[i] * uyy);
                }
            });
        std::mem::swap(&mut u, &mut next);
    }
    u
}

fn rn_down2(u: &[f64], w: usize, h: usize) -> (Vec<f64>, usize, usize) {
    let cw = (w / 2).max(1);
    let ch = (h / 2).max(1);
    let mut out = vec![0.0f64; cw * ch];
    for y in 0..ch {
        let y0 = (y * 2).min(h - 1);
        let y1 = (y * 2 + 1).min(h - 1);
        for x in 0..cw {
            let x0 = (x * 2).min(w - 1);
            let x1 = (x * 2 + 1).min(w - 1);
            out[y * cw + x] =
                0.25 * (u[y0 * w + x0] + u[y0 * w + x1] + u[y1 * w + x0] + u[y1 * w + x1]);
        }
    }
    (out, cw, ch)
}

fn rn_up2(c: &[f64], cw: usize, ch: usize, out_w: usize, out_h: usize) -> Vec<f64> {
    let mut hx = vec![0.0f64; ch * out_w];
    for y in 0..ch {
        let base = y * cw;
        for x in 0..out_w {
            let i = (x / 2).min(cw - 1);
            let nbr = if x % 2 == 0 {
                i.saturating_sub(1)
            } else {
                (i + 1).min(cw - 1)
            };
            hx[y * out_w + x] = 0.75 * c[base + i] + 0.25 * c[base + nbr];
        }
    }
    let mut out = vec![0.0f64; out_h * out_w];
    for y in 0..out_h {
        let j = (y / 2).min(ch - 1);
        let nbr = if y % 2 == 0 {
            j.saturating_sub(1)
        } else {
            (j + 1).min(ch - 1)
        };
        let r0 = j * out_w;
        let r1 = nbr * out_w;
        let ro = y * out_w;
        for x in 0..out_w {
            out[ro + x] = 0.75 * hx[r0 + x] + 0.25 * hx[r1 + x];
        }
    }
    out
}

fn rn_preserve_alpha(strength: f64, preserve: f64) -> f64 {
    let p = preserve.clamp(0.0, 100.0);
    if p <= 0.0 {
        return 0.0;
    }
    // Calibrated against live Photoshop 27.2.0 across p = 0..100% and s = 1..10.
    // Smooth quadratic-onset curve at p=0..25% (p=10 -> 0.055, p=20 -> 0.224 at s=1).
    const PK: [f64; 11] = [
        0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0,
    ];
    const A_S1: [f64; 11] = [
        0.0, 0.055, 0.16, 0.29, 0.43, 0.57, 0.73, 0.90, 1.08, 1.28, 1.48,
    ];
    const A_S5: [f64; 11] = [
        0.0, 0.065, 0.20, 0.37, 0.55, 0.75, 1.00, 1.30, 1.68, 2.22, 2.91,
    ];
    const A_S10: [f64; 11] = [
        0.0, 0.085, 0.26, 0.50, 0.80, 1.13, 1.72, 2.48, 3.30, 4.15, 5.00,
    ];
    let interp = |tbl: &[f64; 11]| -> f64 {
        for i in 0..10 {
            if p <= PK[i + 1] {
                let t = (p - PK[i]) / (PK[i + 1] - PK[i]);
                return tbl[i] + t * (tbl[i + 1] - tbl[i]);
            }
        }
        tbl[10]
    };
    let s = strength.clamp(1.0, 10.0);
    if s <= 5.0 {
        let t = (s - 1.0) / 4.0;
        interp(&A_S1) * (1.0 - t) + interp(&A_S5) * t
    } else {
        let t = (s - 5.0) / 5.0;
        interp(&A_S5) * (1.0 - t) + interp(&A_S10) * t
    }
}

fn rn_pyramid_denoise(l: &[f64], w: usize, h: usize, strength: f64, preserve: f64) -> Vec<f64> {
    let s_int = (strength.round() as i32).clamp(0, 10) as usize;
    if s_int == 0 {
        return l.to_vec();
    }
    const SCHEDULE: [(usize, usize, usize); 11] = [
        (0, 0, 0),
        (0, 0, 4),
        (0, 4, 4),
        (0, 4, 8),
        (0, 6, 8),
        (0, 8, 8),
        (4, 8, 12),
        (8, 8, 12),
        (8, 10, 12),
        (10, 10, 12),
        (12, 12, 16),
    ];
    let (n2, n1, n0) = SCHEDULE[s_int];
    let alpha = rn_preserve_alpha(strength, preserve);

    if n2 > 0 && w >= 4 && h >= 4 {
        let (c1, w1, h1) = rn_down2(l, w, h);
        let (c2, w2, h2) = rn_down2(&c1, w1, h1);
        let d2 = rn_diffuse_level(&c2, w2, h2, 0.175, n2, alpha);
        let diff2: Vec<f64> = d2.iter().zip(&c2).map(|(a, b)| a - b).collect();
        let up1 = rn_up2(&diff2, w2, h2, w1, h1);
        let u1: Vec<f64> = c1.iter().zip(&up1).map(|(a, b)| a + b).collect();
        let d1 = rn_diffuse_level(&u1, w1, h1, 0.35, n1, alpha);
        let diff1: Vec<f64> = d1.iter().zip(&c1).map(|(a, b)| a - b).collect();
        let up0 = rn_up2(&diff1, w1, h1, w, h);
        let u0: Vec<f64> = l.iter().zip(&up0).map(|(a, b)| a + b).collect();
        rn_diffuse_level(&u0, w, h, 0.70, n0, alpha)
    } else if n1 > 0 && w >= 2 && h >= 2 {
        let (c1, w1, h1) = rn_down2(l, w, h);
        let d1 = rn_diffuse_level(&c1, w1, h1, 0.35, n1, alpha);
        let diff1: Vec<f64> = d1.iter().zip(&c1).map(|(a, b)| a - b).collect();
        let up0 = rn_up2(&diff1, w1, h1, w, h);
        let u0: Vec<f64> = l.iter().zip(&up0).map(|(a, b)| a + b).collect();
        rn_diffuse_level(&u0, w, h, 0.70, n0, alpha)
    } else {
        rn_diffuse_level(l, w, h, 0.70, n0, alpha)
    }
}

fn rn_k_cross(x: &[f64], w: usize, h: usize) -> Vec<f64> {
    let mut out = vec![0.0f64; w * h];
    out.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let ym = y.saturating_sub(1) * w;
            let yc = y * w;
            let yp = (y + 1).min(h - 1) * w;
            for (xi, slot) in row.iter_mut().enumerate() {
                let xm = xi.saturating_sub(1);
                let xp = (xi + 1).min(w - 1);
                *slot = 0.25 * (x[ym + xi] + x[yp + xi] + x[yc + xm] + x[yc + xp]);
            }
        });
    out
}

fn rn_remove_jpeg_artifact(l: &[f64], w: usize, h: usize) -> Vec<f64> {
    let mut r = vec![0.0f64; w * h];
    let mut b = 8usize;
    while b + 1 < w {
        for y in 0..h {
            let row = y * w;
            r[row + b - 1] += l[row + b - 2] - 2.0 * l[row + b - 1] + l[row + b];
            r[row + b] += l[row + b - 1] - 2.0 * l[row + b] + l[row + b + 1];
        }
        b += 8;
    }
    let mut by = 8usize;
    while by + 1 < h {
        for x in 0..w {
            r[(by - 1) * w + x] += l[(by - 2) * w + x] - 2.0 * l[(by - 1) * w + x] + l[by * w + x];
            r[by * w + x] += l[(by - 1) * w + x] - 2.0 * l[by * w + x] + l[(by + 1) * w + x];
        }
        by += 8;
    }
    let kr = rn_k_cross(&r, w, h);
    let k2r = rn_k_cross(&kr, w, h);
    (0..w * h)
        .map(|i| l[i] + 0.25 * (r[i] + kr[i] + k2r[i]))
        .collect()
}

fn rn_lap4(x: &[f64], w: usize, h: usize) -> Vec<f64> {
    let mut out = vec![0.0f64; w * h];
    out.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let ym = y.saturating_sub(1) * w;
            let yc = y * w;
            let yp = (y + 1).min(h - 1) * w;
            for (xi, slot) in row.iter_mut().enumerate() {
                let xm = xi.saturating_sub(1);
                let xp = (xi + 1).min(w - 1);
                *slot = 4.0 * x[yc + xi] - x[ym + xi] - x[yp + xi] - x[yc + xm] - x[yc + xp];
            }
        });
    out
}

fn rn_sharpen_details(l: &[f64], w: usize, h: usize, shrp: f64) -> Vec<f64> {
    if shrp <= 0.0 {
        return l.to_vec();
    }
    let s = (shrp / 100.0).clamp(0.0, 1.0);
    let beta = 0.512 * s * s;
    let d1 = rn_lap4(l, w, h);
    let d2 = rn_lap4(&d1, w, h);
    let d3 = rn_lap4(&d2, w, h);
    let c2 = 0.5 * beta * beta;
    let c3 = (1.0 / 6.0) * beta * beta * beta;
    (0..w * h)
        .map(|i| l[i] + beta * d1[i] + c2 * d2[i] + c3 * d3[i])
        .collect()
}

fn rn_surface_blur_plane(plane: &[f64], w: usize, h: usize, rad: usize, t_range: f64) -> Vec<f64> {
    let inv_t = 1.0 / t_range.max(1e-9);
    let r = rad as isize;
    let mut out = vec![0.0f64; w * h];
    out.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let yi = y as isize;
            for (x, slot) in row.iter_mut().enumerate() {
                let xi = x as isize;
                let ctr = plane[y * w + x];
                let mut sum_w = 0.0f64;
                let mut sum_v = 0.0f64;
                for dy in -r..=r {
                    let yy = (yi + dy).clamp(0, h as isize - 1) as usize;
                    let base = yy * w;
                    for dx in -r..=r {
                        let xx = (xi + dx).clamp(0, w as isize - 1) as usize;
                        let v = plane[base + xx];
                        let wt = 1.0 - (v - ctr).abs() * inv_t;
                        if wt > 0.0 {
                            sum_w += wt;
                            sum_v += wt * v;
                        }
                    }
                }
                *slot = if sum_w > 0.0 { sum_v / sum_w } else { ctr };
            }
        });
    out
}

pub fn reduce_noise(surface: &Surface, params: ReduceNoiseParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    let s_int = (params.strength.round() as i32).clamp(0, 10);
    if s_int == 0
        && params.reduce_color_noise <= 0.0
        && params.sharpen_details <= 0.0
        && !params.remove_jpeg_artifact
    {
        return surface.clone();
    }

    let n = w * h;
    let mut l_ch = vec![0.0f64; n];
    let mut a_ch = vec![0.0f64; n];
    let mut b_ch = vec![0.0f64; n];

    match surface.depth() {
        PixelDepth::U8 => {
            let src = surface.bytes();
            for i in 0..n {
                let o = i * 4;
                let (l, a, b) = rn_srgb_to_lab_d50(
                    src[o] as f64 / 255.0,
                    src[o + 1] as f64 / 255.0,
                    src[o + 2] as f64 / 255.0,
                );
                l_ch[i] = l;
                a_ch[i] = a;
                b_ch[i] = b;
            }
        }
        PixelDepth::U16 => {
            if let russet_core::PixelStorage::Rgba16(src) = surface.storage() {
                for i in 0..n {
                    let o = i * 4;
                    let (l, a, bb) = rn_srgb_to_lab_d50(
                        src[o] as f64 / 65535.0,
                        src[o + 1] as f64 / 65535.0,
                        src[o + 2] as f64 / 65535.0,
                    );
                    l_ch[i] = l;
                    a_ch[i] = a;
                    b_ch[i] = bb;
                }
            }
        }
        PixelDepth::F32 => {
            let u16_in = surface.converted(PixelDepth::U16, ColorEncoding::SRgb);
            return reduce_noise(&u16_in, params)
                .converted(surface.depth(), surface.color_encoding());
        }
    }

    // Stage 1: Luminance Strength + Preserve Details
    if s_int > 0 {
        l_ch = rn_pyramid_denoise(&l_ch, w, h, params.strength, params.preserve_details);
    }
    // Stage 2: Remove JPEG Artifact (L* only)
    if params.remove_jpeg_artifact {
        l_ch = rn_remove_jpeg_artifact(&l_ch, w, h);
    }
    // Stage 3: Sharpen Details (L* only)
    if params.sharpen_details > 0.0 {
        l_ch = rn_sharpen_details(&l_ch, w, h, params.sharpen_details);
    }
    // Stage 4: Reduce Color Noise (a* and b* independently)
    if params.reduce_color_noise > 0.0 {
        let clns = params.reduce_color_noise.clamp(0.0, 100.0);
        let rad = (1.0 + 0.12 * clns).floor().max(1.0) as usize;
        let t_range = 7.5 * (rad as f64);
        a_ch = rn_surface_blur_plane(&a_ch, w, h, rad, t_range);
        b_ch = rn_surface_blur_plane(&b_ch, w, h, rad, t_range);
    }

    match surface.depth() {
        PixelDepth::U8 => {
            let src = surface.bytes();
            let mut dst = vec![0u8; src.len()];
            for i in 0..n {
                let (r, g, b) = rn_lab_d50_to_srgb(l_ch[i].clamp(0.0, 100.0), a_ch[i], b_ch[i]);
                let o = i * 4;
                dst[o] = (r * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
                dst[o + 1] = (g * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
                dst[o + 2] = (b * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
                dst[o + 3] = src[o + 3];
            }
            Surface::from_rgba8(surface.width(), surface.height(), dst)
                .unwrap_or_else(|_| surface.clone())
        }
        PixelDepth::U16 => {
            let mut dst = vec![0u16; n * 4];
            if let russet_core::PixelStorage::Rgba16(src) = surface.storage() {
                for i in 0..n {
                    let (r, g, b) = rn_lab_d50_to_srgb(l_ch[i].clamp(0.0, 100.0), a_ch[i], b_ch[i]);
                    let o = i * 4;
                    dst[o] = (r * 65535.0 + 0.5).floor().clamp(0.0, 65535.0) as u16;
                    dst[o + 1] = (g * 65535.0 + 0.5).floor().clamp(0.0, 65535.0) as u16;
                    dst[o + 2] = (b * 65535.0 + 0.5).floor().clamp(0.0, 65535.0) as u16;
                    dst[o + 3] = src[o + 3];
                }
            }
            Surface::from_rgba16(surface.width(), surface.height(), dst)
                .unwrap_or_else(|_| surface.clone())
        }
        PixelDepth::F32 => unreachable!(),
    }
}

// ---------------------------------------------------------------------------
// 8. Lens Blur (multi-blade polygon iris bokeh with specular highlights)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct LensBlurParams {
    pub radius: f64,
    pub blades: usize,
    pub blade_curvature: f64,
    pub rotation: f64,
    pub brightness: f64,
    pub threshold: f64,
    pub noise_amount: f64,
    pub monochromatic: bool,
    pub seed: u32,
}

impl Default for LensBlurParams {
    fn default() -> Self {
        Self {
            radius: 12.0,
            blades: 6,
            blade_curvature: 0.0,
            rotation: 0.0,
            brightness: 0.0,
            threshold: 255.0,
            noise_amount: 0.0,
            monochromatic: true,
            seed: 1,
        }
    }
}

pub fn lens_blur(surface: &Surface, params: LensBlurParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || params.radius < 0.5 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return lens_blur(&u8_in, params).converted(surface.depth(), surface.color_encoding());
    }
    let radius = params.radius.clamp(0.5, 100.0);
    let blades = params.blades.clamp(3, 8);
    let curvature = (params.blade_curvature / 100.0).clamp(0.0, 1.0);
    let rot_rad = params.rotation.to_radians();
    let (sin_r, cos_r) = rot_rad.sin_cos();

    // Photoshop 27.2.0 calibrated Lens Blur (`Bokh`):
    // convolves in gamma = 2.22 light space with a flat-top regular-polygon iris SDF
    // (for 6-blade hex: inradius h_in = 0.70 * R * cos(pi/6), AA width = cos(pi/6)).
    const GAMMA: f64 = 2.22;
    const INV_GAMMA: f64 = 1.0 / 2.22;
    const COS30: f64 = 0.866_025_403_784_438_6;
    const SQRT3: f64 = 1.732_050_807_568_877_2;

    let mut gamma_lut = [0.0f64; 256];
    for (i, slot) in gamma_lut.iter_mut().enumerate() {
        *slot = (i as f64 / 255.0).powf(GAMMA);
    }

    let eff_r = if blades == 6 && curvature < 1e-4 {
        0.70 * radius
    } else {
        radius
    };
    let r_int = (eff_r.ceil() as i32) + 1;
    let mut kernel: Vec<(i32, i32, f64)> = Vec::new();
    let mut w_sum = 0.0f64;
    for dy in -r_int..=r_int {
        for dx in -r_int..=r_int {
            let rx = dx as f64 * cos_r + dy as f64 * sin_r;
            let ry = -dx as f64 * sin_r + dy as f64 * cos_r;
            let aw = if blades == 6 && curvature < 1e-4 {
                let h_in = 0.70 * radius * COS30;
                let d_hex = (h_in - ry.abs())
                    .min(h_in - (SQRT3 * rx + ry).abs() * 0.5)
                    .min(h_in - (SQRT3 * rx - ry).abs() * 0.5);
                (0.5 + d_hex / COS30).clamp(0.0, 1.0)
            } else {
                let sector = std::f64::consts::TAU / blades as f64;
                let theta = ry.atan2(rx);
                let angle = theta - (theta / sector).floor() * sector - sector * 0.5;
                let poly = (std::f64::consts::PI / blades as f64).cos() / angle.cos().max(1e-6);
                let edge = (poly + (1.0 - poly) * curvature) * eff_r;
                let dist = rx.hypot(ry);
                (0.5 + (edge - dist)).clamp(0.0, 1.0)
            };
            if aw > 1e-6 {
                kernel.push((dx, dy, aw));
                w_sum += aw;
            }
        }
    }
    if w_sum <= 1e-12 {
        return surface.clone();
    }

    let src = surface.bytes();
    let boost = (params.brightness / 100.0) * 4.0;
    let thr = params.threshold / 255.0;
    let mut lin = vec![[0.0f64; 4]; w * h];
    for (i, slot) in lin.iter_mut().enumerate() {
        let b = i * 4;
        let pr = src[b] as f64 / 255.0;
        let pg = src[b + 1] as f64 / 255.0;
        let pb = src[b + 2] as f64 / 255.0;
        let pa = src[b + 3] as f64 / 255.0;
        let gain = if boost > 0.0 {
            let luma = 0.299 * pr + 0.587 * pg + 0.114 * pb;
            let t = ((luma - thr) / 0.02).clamp(0.0, 1.0);
            1.0 + boost * t * t * (3.0 - 2.0 * t)
        } else {
            1.0
        };
        *slot = [
            gamma_lut[src[b] as usize] * gain * pa,
            gamma_lut[src[b + 1] as usize] * gain * pa,
            gamma_lut[src[b + 2] as usize] * gain * pa,
            pa,
        ];
    }

    let noise_amp = (params.noise_amount / 100.0) * 0.25;
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            for x in 0..w {
                let mut sum = [0.0f64; 4];
                for &(dx, dy, aw) in &kernel {
                    let sx = (x as i32 + dx).clamp(0, w as i32 - 1) as usize;
                    let sy = (y as i32 + dy).clamp(0, h as i32 - 1) as usize;
                    let p = lin[sy * w + sx];
                    sum[0] += p[0] * aw;
                    sum[1] += p[1] * aw;
                    sum[2] += p[2] * aw;
                    sum[3] += p[3] * aw;
                }
                let a = sum[3] / w_sum;
                let o = x * 4;
                if a <= 1e-12 {
                    out_row[o..o + 4].fill(0);
                    continue;
                }
                let inv_den = 1.0 / (w_sum * a);
                let mut rgb = [
                    (sum[0] * inv_den).clamp(0.0, 1.0).powf(INV_GAMMA),
                    (sum[1] * inv_den).clamp(0.0, 1.0).powf(INV_GAMMA),
                    (sum[2] * inv_den).clamp(0.0, 1.0).powf(INV_GAMMA),
                ];
                if noise_amp > 0.0 {
                    for (c, slot) in rgb.iter_mut().enumerate() {
                        let ch = if params.monochromatic { 0 } else { c as u32 };
                        let n = (hash_u32(x as i32, y as i32, ch + 200, params.seed) as f64 - 0.5)
                            * 2.0
                            * noise_amp;
                        *slot = (*slot + n).clamp(0.0, 1.0);
                    }
                }
                out_row[o] = clamp_u8_i32((rgb[0] * 255.0 + 0.5).floor() as i32);
                out_row[o + 1] = clamp_u8_i32((rgb[1] * 255.0 + 0.5).floor() as i32);
                out_row[o + 2] = clamp_u8_i32((rgb[2] * 255.0 + 0.5).floor() as i32);
                out_row[o + 3] = clamp_u8_i32((a.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 9. Shadows/Highlights, HDR Toning, Replace Color, Match Color (ClassicToneEngine)
// ---------------------------------------------------------------------------

#[inline]
fn smooth_step(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Debug, Clone, Copy)]
pub struct ShadowsHighlightsParams {
    pub shadow_amount: f64,
    pub shadow_tone: f64,
    pub shadow_radius: f64,
    pub highlight_amount: f64,
    pub highlight_tone: f64,
    pub highlight_radius: f64,
    pub color_correction: f64,
    pub midtone_contrast: f64,
    pub black_clip: f64,
    pub white_clip: f64,
}

impl Default for ShadowsHighlightsParams {
    fn default() -> Self {
        Self {
            shadow_amount: 35.0,
            shadow_tone: 50.0,
            shadow_radius: 30.0,
            highlight_amount: 0.0,
            highlight_tone: 50.0,
            highlight_radius: 30.0,
            color_correction: 20.0,
            midtone_contrast: 0.0,
            black_clip: 0.01,
            white_clip: 0.01,
        }
    }
}

pub fn shadows_highlights(surface: &Surface, s: ShadowsHighlightsParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return shadows_highlights(&u8_in, s).converted(surface.depth(), surface.color_encoding());
    }
    let n = w * h;
    let src = surface.bytes();
    let mut pix = vec![[0.0f32; 4]; n];
    let mut lum = vec![0.0f32; n];
    for i in 0..n {
        let r = src[i * 4] as f32 / 255.0;
        let g = src[i * 4 + 1] as f32 / 255.0;
        let b = src[i * 4 + 2] as f32 / 255.0;
        let a = src[i * 4 + 3] as f32 / 255.0;
        pix[i] = [r, g, b, a];
        lum[i] = 0.299 * r + 0.587 * g + 0.114 * b;
    }
    let ls = gaussian_plane(&lum, w, h, (s.shadow_radius * 0.5) as f32);
    let lh = if (s.highlight_radius - s.shadow_radius).abs() < 0.001 {
        ls.clone()
    } else {
        gaussian_plane(&lum, w, h, (s.highlight_radius * 0.5) as f32)
    };
    let sa = (s.shadow_amount / 100.0) as f32;
    let ha = (s.highlight_amount / 100.0) as f32;
    let st = ((s.shadow_tone / 100.0) as f32).max(0.01);
    let ht = ((s.highlight_tone / 100.0) as f32).max(0.01);
    let color = (s.color_correction / 100.0) as f32;
    let mid = (s.midtone_contrast / 100.0) as f32;

    pix.par_iter_mut().enumerate().for_each(|(i, p)| {
        if p[3] <= 0.0 {
            return;
        }
        let ms = 1.0 - smooth_step(0.0, st, ls[i]);
        let mh = smooth_step(1.0 - ht, 1.0, lh[i]);
        if sa > 0.0 && ms > 0.0 {
            let g = 1.0 / (1.0 + 2.0 * sa * ms);
            for v in p.iter_mut().take(3) {
                *v = v.max(0.0).powf(g);
            }
        }
        if ha > 0.0 && mh > 0.0 {
            let g = 1.0 / (1.0 + 2.0 * ha * mh);
            for v in p.iter_mut().take(3) {
                *v = 1.0 - (1.0 - v.min(1.0)).powf(g);
            }
        }
        if mid != 0.0 {
            let k = 1.0 + mid * (1.0 - ms - mh).clamp(0.0, 1.0);
            for v in p.iter_mut().take(3) {
                *v = (*v - 0.5) * k + 0.5;
            }
        }
        let changed = (ms * sa + mh * ha).min(1.0);
        if color != 0.0 && changed > 0.0 {
            let l = 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
            let k = 1.0 + color * changed;
            for v in p.iter_mut().take(3) {
                *v = l + (*v - l) * k;
            }
        }
        for v in p.iter_mut().take(3) {
            *v = clamp_f32(*v);
        }
    });

    if s.black_clip > 0.0 || s.white_clip > 0.0 {
        let mut hist = [0usize; 1024];
        let mut count = 0usize;
        for p in &pix {
            if p[3] > 0.0 {
                let l = (0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]).clamp(0.0, 1.0);
                hist[(l * 1023.0).round() as usize] += 1;
                count += 1;
            }
        }
        if count > 0 {
            let find = |pct: f64, rev: bool| -> f32 {
                let target = ((pct / 100.0) * (count as f64)) as usize;
                let mut acc = 0usize;
                for k in 0..1024 {
                    let idx = if rev { 1023 - k } else { k };
                    acc += hist[idx];
                    if acc > target {
                        return idx as f32 / 1023.0;
                    }
                }
                if rev {
                    0.0
                } else {
                    1.0
                }
            };
            let lo = find(s.black_clip, false);
            let hi = find(s.white_clip, true);
            if hi - lo >= 0.001 {
                let inv = 1.0 / (hi - lo);
                pix.par_iter_mut().for_each(|p| {
                    if p[3] > 0.0 {
                        for v in p.iter_mut().take(3) {
                            *v = ((*v - lo) * inv).clamp(0.0, 1.0);
                        }
                    }
                });
            }
        }
    }

    let mut dst = vec![0u8; src.len()];
    for (i, p) in pix.iter().enumerate() {
        let o = i * 4;
        dst[o] = (p[0] * 255.0 + 0.5).floor() as u8;
        dst[o + 1] = (p[1] * 255.0 + 0.5).floor() as u8;
        dst[o + 2] = (p[2] * 255.0 + 0.5).floor() as u8;
        dst[o + 3] = src[o + 3];
    }
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

#[derive(Debug, Clone, Copy)]
pub struct HdrToningParams {
    pub radius: f64,
    pub strength: f64,
    pub gamma: f64,
    pub exposure: f64,
    pub detail: f64,
    pub shadow: f64,
    pub highlight: f64,
    pub vibrance: f64,
    pub saturation: f64,
}

impl Default for HdrToningParams {
    fn default() -> Self {
        Self {
            radius: 16.0,
            strength: 0.5,
            gamma: 1.0,
            exposure: 0.0,
            detail: 50.0,
            shadow: 0.0,
            highlight: 0.0,
            vibrance: 20.0,
            saturation: 0.0,
        }
    }
}

pub fn hdr_toning(surface: &Surface, s: HdrToningParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return hdr_toning(&u8_in, s).converted(surface.depth(), surface.color_encoding());
    }
    let n = w * h;
    let src = surface.bytes();
    let mut logs = vec![0.0f32; n];
    let mut opaque = 0usize;
    for i in 0..n {
        let l = (0.299 * src[i * 4] as f32
            + 0.587 * src[i * 4 + 1] as f32
            + 0.114 * src[i * 4 + 2] as f32)
            / 255.0;
        logs[i] = (l.max(0.0) + 1e-4).ln();
        if src[i * 4 + 3] > 0 {
            opaque += 1;
        }
    }
    let base = gaussian_plane(&logs, w, h, (s.radius * 0.5).max(0.5) as f32);
    let mut mean = 0.0f64;
    for i in 0..n {
        if src[i * 4 + 3] > 0 {
            mean += base[i] as f64;
        }
    }
    let mean = (mean / (opaque.max(1) as f64)) as f32;
    let compress = 1.0 / (1.0 + s.strength as f32);
    let detail = 1.0 + (s.detail / 100.0) as f32;
    let exp_gain = 2.0f32.powf(s.exposure as f32);
    let gamma = s.gamma.max(0.1) as f32;
    let sh = (s.shadow / 100.0) as f32;
    let hi = (s.highlight / 100.0) as f32;
    let vib = (s.vibrance / 100.0) as f32;
    let sat_adj = (s.saturation / 100.0) as f32;

    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(4)
        .enumerate()
        .for_each(|(i, out)| {
            let o = i * 4;
            if src[o + 3] == 0 {
                out.copy_from_slice(&src[o..o + 4]);
                return;
            }
            let r0 = src[o] as f32 / 255.0;
            let g0 = src[o + 1] as f32 / 255.0;
            let b0 = src[o + 2] as f32 / 255.0;
            let l0 = (0.299 * r0 + 0.587 * g0 + 0.114 * b0).max(0.0) + 1e-4;
            let new_log = mean + (base[i] - mean) * compress + (logs[i] - base[i]) * detail;
            let mut l1 = (new_log.exp() * exp_gain).max(0.0).powf(gamma);
            l1 += sh * (1.0 - l1).powi(3) * 0.5 - hi * l1.powi(3) * 0.5;
            l1 = clamp_f32(l1);
            let scale = l1 / l0;
            let pr = r0 * scale;
            let pg = g0 * scale;
            let pb = b0 * scale;
            let ll = 0.299 * pr + 0.587 * pg + 0.114 * pb;
            let mx = pr.max(pg).max(pb);
            let mn = pr.min(pg).min(pb);
            let sat = if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
            let k = (1.0 + sat_adj + vib * (1.0 - sat)).max(0.0);
            out[0] =
                clamp_u8_i32(((ll + (pr - ll) * k).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
            out[1] =
                clamp_u8_i32(((ll + (pg - ll) * k).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
            out[2] =
                clamp_u8_i32(((ll + (pb - ll) * k).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
            out[3] = src[o + 3];
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

pub fn replace_color(
    surface: &Surface,
    target_rgb: [u8; 3],
    fuzziness: f64,
    hue_shift: f64,
    sat_shift: f64,
    light_shift: f64,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return replace_color(
            &u8_in,
            target_rgb,
            fuzziness,
            hue_shift,
            sat_shift,
            light_shift,
        )
        .converted(surface.depth(), surface.color_encoding());
    }
    let tr = target_rgb[0] as f32 / 255.0;
    let tg = target_rgb[1] as f32 / 255.0;
    let tb = target_rgb[2] as f32 / 255.0;
    let fuzz = (fuzziness as f32) + 1.0;
    let dh = (hue_shift / 360.0) as f32;
    let ds = sat_shift as f32;
    let dl = light_shift as f32;
    let src = surface.bytes();
    let mut dst = src.to_vec();
    dst.par_chunks_exact_mut(4).for_each(|px| {
        if px[3] == 0 {
            return;
        }
        let r = px[0] as f32 / 255.0;
        let g = px[1] as f32 / 255.0;
        let b = px[2] as f32 / 255.0;
        let d = (r - tr).abs().max((g - tg).abs()).max((b - tb).abs()) * 255.0;
        let k = (1.0 - d / fuzz).clamp(0.0, 1.0);
        if k <= 0.0 {
            return;
        }
        let mx = r.max(g).max(b);
        let mn = r.min(g).min(b);
        let delta = mx - mn;
        let l = (mx + mn) * 0.5;
        let s = if delta <= 0.0 {
            0.0
        } else {
            (delta / (1.0 - (2.0 * l - 1.0).abs()).max(1e-7)).clamp(0.0, 1.0)
        };
        let mut h = if delta <= 0.0 {
            0.0
        } else if (mx - r).abs() < 1e-7 {
            (((g - b) / delta).rem_euclid(6.0)) / 6.0
        } else if (mx - g).abs() < 1e-7 {
            ((b - r) / delta + 2.0) / 6.0
        } else {
            ((r - g) / delta + 4.0) / 6.0
        };
        h = (h + dh).rem_euclid(1.0);
        let ss = if ds >= 0.0 {
            s + (1.0 - s) * ds / 100.0
        } else {
            s * (1.0 + ds / 100.0)
        }
        .clamp(0.0, 1.0);
        let ll = if dl >= 0.0 {
            l + (1.0 - l) * dl / 100.0
        } else {
            l * (1.0 + dl / 100.0)
        }
        .clamp(0.0, 1.0);
        let c = (1.0 - (2.0 * ll - 1.0).abs()) * ss;
        let m = ll - c * 0.5;
        let hp = h * 6.0;
        let x = c * (1.0 - (hp.rem_euclid(2.0) - 1.0).abs());
        let (qr, qg, qb) = match hp as i32 {
            0 => (c + m, x + m, m),
            1 => (x + m, c + m, m),
            2 => (m, c + m, x + m),
            3 => (m, x + m, c + m),
            4 => (x + m, m, c + m),
            _ => (c + m, m, x + m),
        };
        px[0] = clamp_u8_i32(((r + (qr - r) * k).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
        px[1] = clamp_u8_i32(((g + (qg - g) * k).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
        px[2] = clamp_u8_i32(((b + (qb - b) * k).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
    });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

fn srgb_to_lab(r: f32, g: f32, b: f32) -> [f32; 3] {
    let lr = srgb_to_linear(r);
    let lg = srgb_to_linear(g);
    let lb = srgb_to_linear(b);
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
    let fx = f(x);
    let fy = f(y);
    let fz = f(z);
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

fn lab_to_srgb(lab: [f32; 3]) -> [f32; 3] {
    let y = (lab[0] + 16.0) / 116.0;
    let x = y + lab[1] / 500.0;
    let z = y - lab[2] / 200.0;
    let d = 6.0f32 / 29.0;
    let f = |t: f32| {
        if t > d {
            t * t * t
        } else {
            3.0 * d * d * (t - 4.0 / 29.0)
        }
    };
    let ax = f(x) * 0.964_22;
    let ay = f(y);
    let az = f(z) * 0.825_21;
    [
        linear_to_srgb(3.133_856 * ax - 1.616_867 * ay - 0.490_615 * az),
        linear_to_srgb(-0.978_768 * ax + 1.916_142 * ay + 0.033_454 * az),
        linear_to_srgb(0.071_945 * ax - 0.228_991 * ay + 1.405_243 * az),
    ]
}

pub fn match_color(
    surface: &Surface,
    source_stats: Option<([f32; 3], [f32; 3])>,
    luminance: f64,
    intensity: f64,
    fade: f64,
    neutralize: bool,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return match_color(&u8_in, source_stats, luminance, intensity, fade, neutralize)
            .converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let mut sum = [0.0f64; 3];
    let mut sq = [0.0f64; 3];
    let mut total = 0.0f64;
    for px in src.chunks_exact(4) {
        let wt = px[3] as f64 / 255.0;
        if wt <= 0.0 {
            continue;
        }
        let lab = srgb_to_lab(
            px[0] as f32 / 255.0,
            px[1] as f32 / 255.0,
            px[2] as f32 / 255.0,
        );
        for c in 0..3 {
            let v = lab[c] as f64;
            sum[c] += v * wt;
            sq[c] += v * v * wt;
        }
        total += wt;
    }
    if total <= 0.0 {
        return surface.clone();
    }
    let mut t_mean = [0.0f32; 3];
    let mut t_std = [0.0f32; 3];
    for c in 0..3 {
        let m = sum[c] / total;
        t_mean[c] = m as f32;
        t_std[c] = (sq[c] / total - m * m).max(0.0).sqrt() as f32;
    }
    let (s_mean, s_std) = source_stats.unwrap_or((t_mean, t_std));
    let fade_f = (fade / 100.0).clamp(0.0, 1.0) as f32;
    let lum_s = (luminance / 100.0) as f32;
    let int_s = (intensity / 100.0) as f32;

    let mut dst = src.to_vec();
    dst.par_chunks_exact_mut(4).for_each(|px| {
        if px[3] == 0 {
            return;
        }
        let r0 = px[0] as f32 / 255.0;
        let g0 = px[1] as f32 / 255.0;
        let b0 = px[2] as f32 / 255.0;
        let p = srgb_to_lab(r0, g0, b0);
        let mut q = [0.0f32; 3];
        for c in 0..3 {
            let sc = if t_std[c] > 1e-4 {
                s_std[c] / t_std[c]
            } else {
                1.0
            };
            let mn = if neutralize && c > 0 { 0.0 } else { s_mean[c] };
            q[c] = ((p[c] - t_mean[c]) * sc + mn) * if c == 0 { lum_s } else { int_s };
        }
        q[0] = q[0].clamp(0.0, 100.0);
        let o = lab_to_srgb(q);
        px[0] = clamp_u8_i32(
            ((o[0] + (r0 - o[0]) * fade_f).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32,
        );
        px[1] = clamp_u8_i32(
            ((o[1] + (g0 - o[1]) * fade_f).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32,
        );
        px[2] = clamp_u8_i32(
            ((o[2] + (b0 - o[2]) * fade_f).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32,
        );
    });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

#[cfg(test)]
mod reduce_noise_tests {
    use super::*;

    fn read_uncompressed_rgb16_tiff(path: &str) -> Option<Surface> {
        let b = std::fs::read(path).ok()?;
        if b.len() < 16 || &b[0..2] != b"II" {
            return None;
        }
        let u16_at = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
        let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let ifd = u32_at(4) as usize;
        let count = u16_at(ifd) as usize;
        let (mut w, mut h, mut spp) = (0usize, 0usize, 3usize);
        let (mut off_cnt, mut off_val, mut bc_cnt, mut bc_val) = (0usize, 0usize, 0usize, 0usize);
        for i in 0..count {
            let e = ifd + 2 + i * 12;
            let tag = u16_at(e);
            let typ = u16_at(e + 2);
            let cnt = u32_at(e + 4) as usize;
            let val = if typ == 3 && cnt == 1 {
                u16_at(e + 8) as usize
            } else {
                u32_at(e + 8) as usize
            };
            match tag {
                256 => w = val,
                257 => h = val,
                277 => spp = val,
                273 => {
                    off_cnt = cnt;
                    off_val = val;
                }
                279 => {
                    bc_cnt = cnt;
                    bc_val = val;
                }
                _ => {}
            }
        }
        let mut raw = Vec::new();
        if off_cnt == 1 {
            raw.extend_from_slice(&b[off_val..off_val + bc_val]);
        } else {
            for i in 0..off_cnt.min(bc_cnt) {
                let o = u32_at(off_val + i * 4) as usize;
                let c = u32_at(bc_val + i * 4) as usize;
                raw.extend_from_slice(&b[o..o + c]);
            }
        }
        let mut rgba16 = vec![65535u16; w * h * 4];
        for i in 0..(w * h) {
            for c in 0..3 {
                let off = (i * spp + c) * 2;
                rgba16[i * 4 + c] = u16::from_le_bytes([raw[off], raw[off + 1]]);
            }
        }
        Surface::from_rgba16(w as u32, h as u32, rgba16).ok()
    }

    #[test]
    fn reduce_noise_identity_and_live_photoshop_27_oracle() {
        // 1. Identity check
        let mut data = vec![128u8; 32 * 32 * 4];
        for px in data.chunks_exact_mut(4) {
            px[3] = 255;
        }
        let flat = Surface::from_rgba8(32, 32, data).unwrap();
        let id = reduce_noise(
            &flat,
            ReduceNoiseParams {
                strength: 0.0,
                preserve_details: 0.0,
                reduce_color_noise: 0.0,
                sharpen_details: 0.0,
                remove_jpeg_artifact: false,
            },
        );
        assert_eq!(id.bytes(), flat.bytes());

        // 2. Live Photoshop 27.2.0 16-bit portrait oracle (when captures exist in /tmp)
        let Some(src) =
            read_uncompressed_rgb16_tiff("/tmp/reduce_noise_probe/exp8/photo_noisy_16bit.tif")
        else {
            return;
        };
        let cases = [
            (
                "photo_s10_p0_c0_sh0_j0",
                ReduceNoiseParams {
                    strength: 10.0,
                    preserve_details: 0.0,
                    reduce_color_noise: 0.0,
                    sharpen_details: 0.0,
                    remove_jpeg_artifact: false,
                },
                0.08,
                99.5,
            ),
            (
                "photo_s3_p15_c25_sh10_j0",
                ReduceNoiseParams {
                    strength: 3.0,
                    preserve_details: 15.0,
                    reduce_color_noise: 25.0,
                    sharpen_details: 10.0,
                    remove_jpeg_artifact: false,
                },
                0.15,
                99.5,
            ),
            (
                "photo_s6_p25_c40_sh20_j0",
                ReduceNoiseParams {
                    strength: 6.0,
                    preserve_details: 25.0,
                    reduce_color_noise: 40.0,
                    sharpen_details: 20.0,
                    remove_jpeg_artifact: false,
                },
                0.20,
                99.5,
            ),
        ];
        for (name, params, max_mae, min_within1) in cases {
            let Some(ps) =
                read_uncompressed_rgb16_tiff(&format!("/tmp/reduce_noise_probe/exp8/{name}.tif"))
            else {
                continue;
            };
            let out = reduce_noise(&src, params);
            let (russet_core::PixelStorage::Rgba16(ob), russet_core::PixelStorage::Rgba16(pb)) =
                (out.storage(), ps.storage())
            else {
                panic!("expected Rgba16");
            };
            let w = src.width() as usize;
            let h = src.height() as usize;
            let (mut sum_err, mut within1, mut cnt) = (0.0f64, 0usize, 0usize);
            for y in 8..(h - 8) {
                for x in 8..(w - 8) {
                    let base = (y * w + x) * 4;
                    for c in 0..3 {
                        let ov = ob[base + c] as f64 / 257.0;
                        let pv = pb[base + c] as f64 / 257.0;
                        let e = (ov - pv).abs();
                        sum_err += e;
                        if (ov.round() as i32 - pv.round() as i32).abs() <= 1 {
                            within1 += 1;
                        }
                        cnt += 1;
                    }
                }
            }
            let mae = sum_err / cnt as f64;
            let pct1 = 100.0 * within1 as f64 / cnt as f64;
            eprintln!("Russet ReduceNoise {name}: MAE={mae:.4} LSB, <=1 LSB={pct1:.2}%");
            assert!(mae <= max_mae, "{name} MAE {mae:.4} > {max_mae}");
            assert!(
                pct1 >= min_within1,
                "{name} <=1 LSB {pct1:.2}% < {min_within1}%"
            );
        }
    }
}
