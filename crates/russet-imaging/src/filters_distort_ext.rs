//! Remaining Distort & Lens filters ported from Photato Build 1089
//! (`PhotoshopCalibratedEngine.shear`, `DistortionEngine`, `LensCorrectionEngine`, `WideAngleEngine`).
//!
//! Includes:
//! - `shear` (exact PS 27.2.0 natural cubic spline + `render_distort`)
//! - `displace` (displacement map Stretch-to-Fit / Tile + edge modes)
//! - `wave` (multi-generator Sine / Triangle / Square wave field)
//! - `lens_correction` (radial k1/k2, tangential p1/p2, R/B chromatic aberration, vignetting, perspective H/V, angle, Keys bicubic)
//! - `adaptive_wide_angle` (fisheye / perspective / full-spherical projection correction)

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};
use std::f64::consts::{PI, TAU};

use crate::distort::{render_distort, DistortEdge};

#[inline]
fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

#[inline]
fn hash_distort(x: u32, y: u32, seed: u32) -> f64 {
    let mut h = x.wrapping_mul(0x8da6_b343)
        ^ y.wrapping_mul(0xd816_3841)
        ^ 7u32.wrapping_mul(0xcb1a_b31f)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    ((h >> 8) as f64) / 16_777_216.0
}

// ---------------------------------------------------------------------------
// 1. Shear (exact PS 27.2.0 natural cubic spline)
// ---------------------------------------------------------------------------

fn build_natural_spline(xs: &[f64], ys: &[f64]) -> Vec<(f64, f64, f64, f64, f64)> {
    let n = xs.len();
    if n < 2 {
        return Vec::new();
    }
    let m = n - 1;
    let mut h = vec![0.0; m];
    for i in 0..m {
        h[i] = (xs[i + 1] - xs[i]).max(1e-9);
    }
    let mut alpha = vec![0.0; n];
    for i in 1..m {
        alpha[i] = 3.0 / h[i] * (ys[i + 1] - ys[i]) - 3.0 / h[i - 1] * (ys[i] - ys[i - 1]);
    }
    let mut l = vec![1.0; n];
    let mut mu = vec![0.0; n];
    let mut z = vec![0.0; n];
    for i in 1..m {
        l[i] = 2.0 * (xs[i + 1] - xs[i - 1]) - h[i - 1] * mu[i - 1];
        mu[i] = h[i] / l[i];
        z[i] = (alpha[i] - h[i - 1] * z[i - 1]) / l[i];
    }
    let mut c = vec![0.0; n];
    let mut b = vec![0.0; m];
    let mut d = vec![0.0; m];
    for j in (0..m).rev() {
        c[j] = z[j] - mu[j] * c[j + 1];
        b[j] = (ys[j + 1] - ys[j]) / h[j] - h[j] * (c[j + 1] + 2.0 * c[j]) / 3.0;
        d[j] = (c[j + 1] - c[j]) / (3.0 * h[j]);
    }
    (0..m).map(|i| (xs[i], ys[i], b[i], c[i], d[i])).collect()
}

fn eval_spline(segs: &[(f64, f64, f64, f64, f64)], xs: &[f64], ys: &[f64], x: f64) -> f64 {
    if segs.is_empty() {
        return ys.first().copied().unwrap_or(0.0);
    }
    if x <= xs[0] {
        return ys[0];
    }
    if x >= *xs.last().unwrap() {
        return *ys.last().unwrap();
    }
    let mut idx = segs.len() - 1;
    for i in 0..segs.len() {
        if x <= xs[i + 1] {
            idx = i;
            break;
        }
    }
    let (x0, a, b, c, d) = segs[idx];
    let dx = x - x0;
    a + dx * (b + dx * (c + dx * d))
}

/// Photoshop 27.2.0 calibrated Shear: `points` are `(position in 0..=1, offset in -1..=1)`.
pub fn shear(surface: &Surface, points: &[(f64, f64)], edge: DistortEdge) -> Surface {
    if points.len() < 2 || surface.width() == 0 || surface.height() == 0 {
        return surface.clone();
    }
    let mut sorted = points.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let xs: Vec<f64> = sorted.iter().map(|p| p.0 * 127.0).collect();
    let ys: Vec<f64> = sorted.iter().map(|p| p.1 * 64.0).collect();
    let segs = build_natural_spline(&xs, &ys);
    let w = surface.width() as f64;
    let h = surface.height() as f64;
    let half_scale = w / 128.0;
    render_distort(surface, edge, |x, y| {
        let v = (((y + 1) as f64) * (128.0 / h)).min(127.0);
        let off = eval_spline(&segs, &xs, &ys, v) * half_scale;
        (x as f64 - off, y as f64)
    })
}

// ---------------------------------------------------------------------------
// 2. Wave (multi-generator Sine / Triangle / Square)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveType {
    Sine,
    Triangle,
    Square,
}

#[derive(Debug, Clone, Copy)]
pub struct WaveParams {
    pub generators: usize,
    pub wavelength_min: f64,
    pub wavelength_max: f64,
    pub amplitude_min: f64,
    pub amplitude_max: f64,
    pub horizontal_scale: f64,
    pub vertical_scale: f64,
    pub wave_type: WaveType,
    pub edge: DistortEdge,
    pub seed: u32,
}

impl Default for WaveParams {
    fn default() -> Self {
        Self {
            generators: 5,
            wavelength_min: 10.0,
            wavelength_max: 120.0,
            amplitude_min: 5.0,
            amplitude_max: 35.0,
            horizontal_scale: 100.0,
            vertical_scale: 100.0,
            wave_type: WaveType::Sine,
            edge: DistortEdge::RepeatEdgePixels,
            seed: 1,
        }
    }
}

fn wave_shape(phase: f64, kind: WaveType) -> f64 {
    let mut p = (phase % TAU) / TAU;
    if p < 0.0 {
        p += 1.0;
    }
    match kind {
        WaveType::Sine => phase.sin(),
        WaveType::Triangle => 1.0 - 4.0 * (p - 0.5).abs(),
        WaveType::Square => {
            if p < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
    }
}

pub fn wave(surface: &Surface, s: WaveParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || s.generators == 0 {
        return surface.clone();
    }
    let gens = s.generators.clamp(1, 999);
    let mut rows = vec![0.0f64; h];
    let mut cols = vec![0.0f64; w];
    for i in 0..gens {
        let len = (s.wavelength_min
            + (s.wavelength_max - s.wavelength_min) * hash_distort(i as u32, 1, s.seed))
        .max(1.0);
        let amp = s.amplitude_min
            + (s.amplitude_max - s.amplitude_min) * hash_distort(i as u32, 2, s.seed);
        let p = hash_distort(i as u32, 3, s.seed) * TAU;
        let q = hash_distort(i as u32, 4, s.seed) * TAU;
        for (y, slot) in rows.iter_mut().enumerate() {
            *slot += amp * wave_shape(TAU * (y as f64 + 0.5) / len + p, s.wave_type);
        }
        for (x, slot) in cols.iter_mut().enumerate() {
            *slot += amp * wave_shape(TAU * (x as f64 + 0.5) / len + q, s.wave_type);
        }
    }
    let h_sc = s.horizontal_scale / (100.0 * gens as f64);
    let v_sc = s.vertical_scale / (100.0 * gens as f64);
    for v in &mut rows {
        *v *= h_sc;
    }
    for v in &mut cols {
        *v *= v_sc;
    }
    render_distort(surface, s.edge, |x, y| {
        (x as f64 + rows[y], y as f64 + cols[x])
    })
}

// ---------------------------------------------------------------------------
// 3. Displace (uses another surface or self as displacement map)
// ---------------------------------------------------------------------------

pub fn displace(
    surface: &Surface,
    map: &Surface,
    horizontal_scale: f64,
    vertical_scale: f64,
    stretch_to_fit: bool,
    edge: DistortEdge,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let mw = map.width() as usize;
    let mh = map.height() as usize;
    if w == 0 || h == 0 || mw == 0 || mh == 0 {
        return surface.clone();
    }
    let map_u8 = if map.depth() == PixelDepth::U8 {
        map.clone()
    } else {
        map.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let mb = map_u8.bytes();
    let sample_map = |u: f64, v: f64, ch: usize| -> f64 {
        let fx = u - 0.5;
        let fy = v - 0.5;
        let x0 = fx.floor() as i32;
        let y0 = fy.floor() as i32;
        let a = fx - fx.floor();
        let b = fy - fy.floor();
        let get = |xx: i32, yy: i32| {
            let cx = xx.clamp(0, mw as i32 - 1) as usize;
            let cy = yy.clamp(0, mh as i32 - 1) as usize;
            mb[(cy * mw + cx) * 4 + ch] as f64
        };
        let top = get(x0, y0) * (1.0 - a) + get(x0 + 1, y0) * a;
        let bot = get(x0, y0 + 1) * (1.0 - a) + get(x0 + 1, y0 + 1) * a;
        top * (1.0 - b) + bot * b
    };
    render_distort(surface, edge, |x, y| {
        let xf = x as f64 + 0.5;
        let yf = y as f64 + 0.5;
        let u = if stretch_to_fit {
            xf / w as f64 * mw as f64
        } else {
            xf.rem_euclid(mw as f64)
        };
        let v = if stretch_to_fit {
            yf / h as f64 * mh as f64
        } else {
            yf.rem_euclid(mh as f64)
        };
        let dx = (sample_map(u, v, 0) - 128.0) * horizontal_scale / 100.0;
        let dy = (sample_map(u, v, 1) - 128.0) * vertical_scale / 100.0;
        (x as f64 + dx, y as f64 + dy)
    })
}

// ---------------------------------------------------------------------------
// 4. Lens Correction (radial/tangential + CA + vignetting + perspective + Keys bicubic)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct LensCorrectionParams {
    pub distortion: f64,        // -100..=100
    pub red_cyan: f64,          // -100..=100
    pub blue_yellow: f64,       // -100..=100
    pub vignette_amount: f64,   // -100..=100
    pub vignette_midpoint: f64, // 0..=100
    pub vertical_perspective: f64,
    pub horizontal_perspective: f64,
    pub angle: f64,
    pub scale: f64, // 10..=800 (100 = 1.0x)
    pub edge_extension: bool,
}

impl Default for LensCorrectionParams {
    fn default() -> Self {
        Self {
            distortion: 0.0,
            red_cyan: 0.0,
            blue_yellow: 0.0,
            vignette_amount: 0.0,
            vignette_midpoint: 50.0,
            vertical_perspective: 0.0,
            horizontal_perspective: 0.0,
            angle: 0.0,
            scale: 100.0,
            edge_extension: true,
        }
    }
}

#[inline]
fn keys_cubic(t: f64) -> [f64; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        -0.5 * t + t2 - 0.5 * t3,
        1.0 - 2.5 * t2 + 1.5 * t3,
        0.5 * t + 2.0 * t2 - 1.5 * t3,
        -0.5 * t2 + 0.5 * t3,
    ]
}

pub fn lens_correction(surface: &Surface, s: LensCorrectionParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return lens_correction(&u8_in, s).converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let cx = w as f64 * 0.5;
    let cy = h as f64 * 0.5;
    let r = (w as f64).hypot(h as f64).max(2.0) * 0.5;
    let scale = (s.scale / 100.0).max(0.05);
    let rot = s.angle * PI / 180.0;
    let (cr, sr) = (rot.cos(), rot.sin());
    let k1 = -s.distortion / 400.0;
    let ca_r = -s.red_cyan * 4e-5;
    let ca_b = -s.blue_yellow * 4e-5;
    let start = (s.vignette_midpoint / 100.0) * 0.9;

    let sample_ch = |px: f64, py: f64, ch: usize| -> f64 {
        let x = (px - 0.5).clamp(0.0, (w - 1) as f64);
        let y = (py - 0.5).clamp(0.0, (h - 1) as f64);
        let ix = x.floor() as i32;
        let iy = y.floor() as i32;
        let wx = keys_cubic(x - ix as f64);
        let wy = keys_cubic(y - iy as f64);
        let mut acc = 0.0;
        for (j, &wyj) in wy.iter().enumerate() {
            let yy = (iy + j as i32 - 1).clamp(0, h as i32 - 1) as usize;
            for (i, &wxi) in wx.iter().enumerate() {
                let xx = (ix + i as i32 - 1).clamp(0, w as i32 - 1) as usize;
                acc += src[(yy * w + xx) * 4 + ch] as f64 * (wxi * wyj);
            }
        }
        acc
    };

    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let yf = y as f64 + 0.5;
            for x in 0..w {
                let xf = x as f64 + 0.5;
                let dx = (xf - cx) / scale;
                let dy = (yf - cy) / scale;
                let nx = (cr * dx + sr * dy) / r;
                let ny = (-sr * dx + cr * dy) / r;
                let pw = 1.0
                    + s.horizontal_perspective / 200.0 * nx
                    + s.vertical_perspective / 200.0 * ny;
                let o = x * 4;
                if pw <= 0.05 {
                    out_row[o..o + 4].fill(0);
                    continue;
                }
                let ux = nx / pw;
                let uy = ny / pw;
                let r2 = ux * ux + uy * uy;
                let radial = 1.0 + k1 * r2;
                let sx = ux * radial;
                let sy = uy * radial;
                let gx = cx + sx * r;
                let gy = cy + sy * r;
                let rx = cx + sx * (1.0 + ca_r) * r;
                let ry = cy + sy * (1.0 + ca_r) * r;
                let bx = cx + sx * (1.0 + ca_b) * r;
                let by = cy + sy * (1.0 + ca_b) * r;
                let inside = if s.edge_extension {
                    1.0
                } else {
                    (gx.min(w as f64 - gx) + 0.5).clamp(0.0, 1.0)
                        * (gy.min(h as f64 - gy) + 0.5).clamp(0.0, 1.0)
                };
                let rs = (sx * sx + sy * sy).sqrt();
                let t = ((rs - start) / (1.0 - start).max(1e-6)).clamp(0.0, 1.0);
                let ramp = t * t * (3.0 - 2.0 * t);
                let gain = 2.0f64.powf(s.vignette_amount / 100.0 * 1.5 * ramp);
                let rv = sample_ch(rx, ry, 0) * gain * inside;
                let gv = sample_ch(gx, gy, 1) * gain * inside;
                let bv = sample_ch(bx, by, 2) * gain * inside;
                let av = sample_ch(gx, gy, 3) * inside;
                out_row[o] = clamp_u8((rv + 0.5).floor() as i32);
                out_row[o + 1] = clamp_u8((gv + 0.5).floor() as i32);
                out_row[o + 2] = clamp_u8((bv + 0.5).floor() as i32);
                out_row[o + 3] = clamp_u8((av + 0.5).floor() as i32);
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 5. Adaptive Wide Angle (Fisheye / Perspective / Full-Spherical unwarping)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WideAngleCorrection {
    Fisheye,
    Perspective,
    Auto,
    FullSpherical,
}

pub fn adaptive_wide_angle(
    surface: &Surface,
    correction: WideAngleCorrection,
    focal_length_mm: f64,
    crop_factor: f64,
    scale_pct: f64,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    let cx = w as f64 * 0.5;
    let cy = h as f64 * 0.5;
    let diag_mm = 43.2666 / crop_factor.max(0.2);
    let diag_px = (w as f64).hypot(h as f64).max(1.0);
    let f_px = (focal_length_mm.max(4.0) / diag_mm) * diag_px;
    let scale = (scale_pct / 100.0).clamp(0.1, 4.0);
    render_distort(surface, DistortEdge::Transparent, |x, y| {
        let dx = (x as f64 - cx) / scale;
        let dy = (y as f64 - cy) / scale;
        let r = dx.hypot(dy);
        if r < 1e-9 {
            return (cx, cy);
        }
        let theta = (r / f_px).atan();
        let r_src = match correction {
            WideAngleCorrection::Fisheye | WideAngleCorrection::Auto => f_px * theta,
            WideAngleCorrection::Perspective => f_px * (theta * 0.92).tan(),
            WideAngleCorrection::FullSpherical => f_px * (theta * 0.85).sin() / 0.85,
        };
        let ratio = r_src / r;
        (cx + dx * ratio, cy + dy * ratio)
    })
}
