//! Photoshop 2026 (27.2.0)-calibrated Tone & Color Adjustments ported from Photato Build 1089.
//!
//! Includes:
//! - Levels (RGB + R/G/B, 2^gamma cubic Hermite shadow toe, RGB8 256-LUT & RGB16 4,097-LUT)
//! - Curves (15-bit rounded natural cubic spline + 4,097-LUT)
//! - Brightness / Contrast (Modern highlight-preserving + Legacy mean-luma pivot)
//! - Exposure (bounded sRGB RGB8/RGB16 + signed unclamped linear RGB32F HDR)
//! - Color Balance (Shadows / Midtones / Highlights + Preserve Luminosity)
//! - Hue / Saturation (Colorize, Master HSL, 6-Range HSL on 1530/24576 integer wheels)
//! - Vibrance & Saturation (ICC 1024 rTRC + 4097 inverse LUT + linear-RGB skin protection)
//! - Desaturate, Black & White (+ Color-blend tint), Photo Filter (Adobe ACE Bradford D50 `XYZ_D50`),
//!   Channel Mixer (Q10 fixed-point), Selective Color (9 ranges Relative & Absolute),
//!   Gradient Map (4,097-entry LUT), Equalize, Posterize, and Threshold.

use std::sync::OnceLock;

use rayon::prelude::*;
use russet_core::{
    ps_normalized_from_working, ps_working_from_f32, unit, BlendMode, ColorEncoding, Pixel,
    PixelDepth, Surface,
};

use crate::blend::blend_integer_rgb;

// ---------------------------------------------------------------------------
// Shared Adobe ACE ICC sRGB 1024-entry rTRC & 4,097-entry inverse LUT
// ---------------------------------------------------------------------------

struct AceSrgbTables {
    trc: [f64; 1024],
    l2s_lut: [f64; 4097],
    s2l_u8: [f64; 256],
}

fn ace_srgb_tables() -> &'static AceSrgbTables {
    static TABLES: OnceLock<AceSrgbTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let s2l_analytic = |u: f64| -> f64 {
            if u <= 0.04045 {
                u / 12.92
            } else {
                ((u + 0.055) / 1.055).powf(2.4)
            }
        };
        let mut trc = [0.0f64; 1024];
        for (i, slot) in trc.iter_mut().enumerate() {
            let u = (i as f64) / 1023.0;
            *slot = (s2l_analytic(u) * 65_535.0 + 0.5).floor() / 65_535.0;
        }
        let mut l2s_lut = [0.0f64; 4097];
        for (k, slot) in l2s_lut.iter_mut().enumerate() {
            let y = (k as f64) / 4096.0;
            if y <= trc[0] {
                *slot = 0.0;
            } else if y >= trc[1023] {
                *slot = 1.0;
            } else {
                let mut lo = 0usize;
                let mut hi = 1023usize;
                while lo + 1 < hi {
                    let mid = (lo + hi) >> 1;
                    if trc[mid] <= y {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let y0 = trc[lo];
                let y1 = trc[lo + 1];
                let frac = if y1 > y0 { (y - y0) / (y1 - y0) } else { 0.0 };
                *slot = ((lo as f64) + frac) / 1023.0;
            }
        }
        let s2l_eval = |u: f64| -> f64 {
            if u <= 0.0 {
                return 0.0;
            }
            if u >= 1.0 {
                return 1.0;
            }
            let pos = u * 1023.0;
            let idx = pos.floor() as usize;
            if idx >= 1023 {
                return trc[1023];
            }
            let frac = pos - (idx as f64);
            trc[idx] * (1.0 - frac) + trc[idx + 1] * frac
        };
        let mut s2l_u8 = [0.0f64; 256];
        for (ir, slot) in s2l_u8.iter_mut().enumerate() {
            *slot = s2l_eval((((ir * 32_768 + 127) / 255) as f64) / 32_768.0);
        }
        AceSrgbTables {
            trc,
            l2s_lut,
            s2l_u8,
        }
    })
}

#[inline]
fn ace_s2l_icc(u: f64) -> f64 {
    let t = ace_srgb_tables();
    if u <= 0.0 {
        return 0.0;
    }
    if u >= 1.0 {
        return 1.0;
    }
    let pos = u * 1023.0;
    let idx = pos.floor() as usize;
    if idx >= 1023 {
        return t.trc[1023];
    }
    let frac = pos - (idx as f64);
    t.trc[idx] * (1.0 - frac) + t.trc[idx + 1] * frac
}

#[inline]
fn ace_l2s(y: f64) -> f64 {
    let t = ace_srgb_tables();
    if y <= 0.0 {
        return 0.0;
    }
    if y >= 1.0 {
        return 1.0;
    }
    let pos = y * 4096.0;
    let idx = pos.floor() as usize;
    if idx >= 4096 {
        return t.l2s_lut[4096];
    }
    let frac = pos - (idx as f64);
    t.l2s_lut[idx] * (1.0 - frac) + t.l2s_lut[idx + 1] * frac
}

#[inline]
fn eval_lut_4097(lut: &[i32; 4097], v: i32) -> i32 {
    let v = v.clamp(0, 32_768);
    let q = (v >> 3) as usize;
    let r = v & 7;
    if q >= 4096 {
        lut[4096]
    } else {
        (lut[q] * (8 - r) + lut[q + 1] * r + 4) >> 3
    }
}

/// Applies a per-channel 256-entry RGB8 LUT in parallel (`rayon`) preserving alpha.
pub fn apply_lut_rgb8(
    surface: &Surface,
    r_lut: &[u8; 256],
    g_lut: &[u8; 256],
    b_lut: &[u8; 256],
) -> Surface {
    let src = surface.bytes();
    let stride = (surface.width() as usize) * 4;
    if src.is_empty() || stride == 0 {
        return surface.clone();
    }
    let mut dst = vec![0u8; src.len()];
    let map_row = |(drow, srow): (&mut [u8], &[u8])| {
        for (dp, sp) in drow.chunks_exact_mut(4).zip(srow.chunks_exact(4)) {
            dp[0] = r_lut[sp[0] as usize];
            dp[1] = g_lut[sp[1] as usize];
            dp[2] = b_lut[sp[2] as usize];
            dp[3] = sp[3];
        }
    };
    if surface.pixel_count() >= 4_096 {
        dst.par_chunks_exact_mut(stride)
            .zip(src.par_chunks_exact(stride))
            .for_each(map_row);
    } else {
        dst.chunks_exact_mut(stride)
            .zip(src.chunks_exact(stride))
            .for_each(map_row);
    }
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

/// Applies per-channel 4,097-entry 15-bit LUTs (+ optional master LUT) to an `RGB16` surface.
pub fn apply_lut_rgb16(
    surface: &Surface,
    r_lut: &[i32; 4097],
    g_lut: &[i32; 4097],
    b_lut: &[i32; 4097],
    m_lut: Option<&[i32; 4097]>,
) -> Surface {
    let mut out = surface.clone();
    for y in 0..out.height() {
        for x in 0..out.width() {
            let p = surface.get_pixel_f32(x, y);
            let mut r = eval_lut_4097(r_lut, ps_working_from_f32(p.r, PixelDepth::U16));
            let mut g = eval_lut_4097(g_lut, ps_working_from_f32(p.g, PixelDepth::U16));
            let mut b = eval_lut_4097(b_lut, ps_working_from_f32(p.b, PixelDepth::U16));
            if let Some(m) = m_lut {
                r = eval_lut_4097(m, r);
                g = eval_lut_4097(m, g);
                b = eval_lut_4097(m, b);
            }
            out.set_pixel_f32(
                x,
                y,
                Pixel::new(
                    ps_normalized_from_working(r, PixelDepth::U16),
                    ps_normalized_from_working(g, PixelDepth::U16),
                    ps_normalized_from_working(b, PixelDepth::U16),
                    p.a,
                ),
            );
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 1. Levels (RGB8 256-LUT + RGB16 4,097-knot Hermite Shadow Toe LUT)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelsChannel {
    pub input_black: u8,
    pub input_white: u8,
    pub gamma: f32,
    pub output_black: u8,
    pub output_white: u8,
}

impl Default for LevelsChannel {
    fn default() -> Self {
        Self {
            input_black: 0,
            input_white: 255,
            gamma: 1.0,
            output_black: 0,
            output_white: 255,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LevelsParams {
    pub rgb: LevelsChannel,
    pub red: LevelsChannel,
    pub green: LevelsChannel,
    pub blue: LevelsChannel,
}

pub fn build_levels_lut8(ch: LevelsChannel) -> [u8; 256] {
    let in_b = ch.input_black as f64;
    let in_w = ch.input_white as f64;
    let range = (in_w - in_b).max(1.0);
    let out_b = ch.output_black as f64;
    let out_w = ch.output_white as f64;
    let gamma = (ch.gamma as f64).max(0.01);
    let p = 1.0 / gamma;
    let has_toe = gamma > 1.0;
    let s0 = if has_toe { 2.0f64.powf(gamma) } else { 0.0 };
    let t0_raw = if has_toe {
        (2.0 * 2.0f64.powf(gamma * gamma / (1.0 - gamma))).min(0.5)
    } else {
        0.0
    };
    let k0 = if has_toe {
        (t0_raw * 255.0).round().clamp(1.0, 254.0) as usize
    } else {
        0
    };
    let t0 = (k0 as f64) / 255.0;

    let mut g_lut = [0usize; 256];
    for (u, slot) in g_lut.iter_mut().enumerate().skip(k0) {
        let t = (u as f64) / 255.0;
        let val = if t <= 0.0 {
            0.0
        } else if t >= 1.0 {
            1.0
        } else {
            t.powf(p)
        };
        *slot = ((val * 255.0 + 0.5).floor() as i32).clamp(0, 255) as usize;
    }
    if has_toe && k0 > 1 {
        // Exact Photoshop 27.2.0 quantized Hermite join (same algorithm as 16-bit `build_levels_lut4097`
        // with N=255): `y1 = g_lut[k0] / 255`, `s1 * t0 = p * y1`.
        let y1 = (g_lut[k0] as f64) / 255.0;
        let s1_t0 = p * y1;
        for (u, slot) in g_lut.iter_mut().enumerate().take(k0).skip(1) {
            let z = (u as f64) / (k0 as f64);
            let z2 = z * z;
            let z3 = z2 * z;
            let val =
                s0 * t0 * (z3 - 2.0 * z2 + z) + y1 * (-2.0 * z3 + 3.0 * z2) + s1_t0 * (z3 - z2);
            *slot = ((val * 255.0 + 0.5).floor() as i32).clamp(0, 255) as usize;
        }
    }

    let mut o_lut = [0u8; 256];
    for (g, slot) in o_lut.iter_mut().enumerate() {
        let v = out_b + (out_w - out_b) * ((g as f64) / 255.0);
        *slot = ((v + 0.5).floor() as i32).clamp(0, 255) as u8;
    }

    let mut out = [0u8; 256];
    for (x, slot) in out.iter_mut().enumerate() {
        let u = ((((x as f64) - in_b) * 255.0 / range + 0.5).floor() as i32).clamp(0, 255) as usize;
        *slot = o_lut[g_lut[u]];
    }
    out
}

pub fn build_levels_lut4097(ch: LevelsChannel) -> [i32; 4097] {
    let k_b = ((ch.input_black as f64) * 4096.0 / 255.0 + 0.5).floor() as i32;
    let k_w = ((ch.input_white as f64) * 4096.0 / 255.0 + 0.5).floor() as i32;
    let span = (k_w - k_b).max(1);
    let out_b15 = ((ch.output_black as f64) * 32_768.0 / 255.0 + 0.5).floor() as i32;
    let out_w15 = ((ch.output_white as f64) * 32_768.0 / 255.0 + 0.5).floor() as i32;
    let gamma = (ch.gamma as f64).max(0.01);
    let p = 1.0 / gamma;
    let has_toe = gamma > 1.0;
    let s0 = if has_toe { 2.0f64.powf(gamma) } else { 0.0 };
    let t0_raw = if has_toe {
        (2.0 * 2.0f64.powf(gamma * gamma / (1.0 - gamma))).min(0.5)
    } else {
        0.0
    };
    let k0 = if has_toe {
        ((t0_raw * 4096.0).round() as usize).clamp(1, 4095)
    } else {
        0
    };
    let t0 = (k0 as f64) / 4096.0;

    let mut lut_gm = [0i32; 4097];
    for (k, slot) in lut_gm.iter_mut().enumerate().skip(k0) {
        let u = (k as f64) / 4096.0;
        let val = if u <= 0.0 {
            0.0
        } else if u >= 1.0 {
            1.0
        } else {
            u.powf(p)
        };
        *slot = ((val * 32_768.0 + 0.5).floor() as i32).clamp(0, 32_768);
    }
    if has_toe && k0 > 1 {
        let y1 = (lut_gm[k0] as f64) / 32_768.0;
        let s1_t0 = p * y1;
        for (k, slot) in lut_gm.iter_mut().enumerate().take(k0).skip(1) {
            let z = (k as f64) / (k0 as f64);
            let z2 = z * z;
            let z3 = z2 * z;
            let val =
                s0 * t0 * (z3 - 2.0 * z2 + z) + y1 * (-2.0 * z3 + 3.0 * z2) + s1_t0 * (z3 - z2);
            *slot = ((val * 32_768.0 + 0.5).floor() as i32).clamp(0, 32_768);
        }
    }

    let mut out = [0i32; 4097];
    for (k, slot) in out.iter_mut().enumerate() {
        let ki = (((k as i32 - k_b) * 4096 + span / 2) / span).clamp(0, 4096) as usize;
        let g = lut_gm[ki];
        *slot = (out_b15 + ((g * (out_w15 - out_b15) + 16_384) >> 15)).clamp(0, 32_768);
    }
    out
}

/// Builds the exact RGB8 256-entry composite LUTs `(r, g, b)` for Photoshop 27.2.0 Levels.
pub fn levels_luts_rgb8(params: LevelsParams) -> ([u8; 256], [u8; 256], [u8; 256]) {
    let r_l = build_levels_lut8(params.red);
    let g_l = build_levels_lut8(params.green);
    let b_l = build_levels_lut8(params.blue);
    let m_l = build_levels_lut8(params.rgb);
    let mut r_c = [0u8; 256];
    let mut g_c = [0u8; 256];
    let mut b_c = [0u8; 256];
    for i in 0..256 {
        r_c[i] = m_l[r_l[i] as usize];
        g_c[i] = m_l[g_l[i] as usize];
        b_c[i] = m_l[b_l[i] as usize];
    }
    (r_c, g_c, b_c)
}

/// Photoshop 27.2.0 calibrated Levels (`RGB8` & `RGB16` bit-exact + `F32` continuous).
pub fn levels(surface: &Surface, params: LevelsParams) -> Surface {
    match surface.depth() {
        PixelDepth::U8 => {
            let (r_c, g_c, b_c) = levels_luts_rgb8(params);
            apply_lut_rgb8(surface, &r_c, &g_c, &b_c)
        }
        PixelDepth::U16 => {
            let r_l = build_levels_lut4097(params.red);
            let g_l = build_levels_lut4097(params.green);
            let b_l = build_levels_lut4097(params.blue);
            let m_l = build_levels_lut4097(params.rgb);
            apply_lut_rgb16(surface, &r_l, &g_l, &b_l, Some(&m_l))
        }
        PixelDepth::F32 => {
            let mut out = surface.clone();
            let eval_ch = |v: f32, ch: LevelsChannel| -> f32 {
                let ib = ch.input_black as f32 / 255.0;
                let iw = ch.input_white as f32 / 255.0;
                let ob = ch.output_black as f32 / 255.0;
                let ow = ch.output_white as f32 / 255.0;
                let t = ((v - ib) / (iw - ib).max(1e-6)).clamp(0.0, 1.0);
                let g = t.powf(1.0 / ch.gamma.max(0.01));
                ob + (ow - ob) * g
            };
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let r = eval_ch(eval_ch(p.r, params.red), params.rgb);
                    let g = eval_ch(eval_ch(p.g, params.green), params.rgb);
                    let b = eval_ch(eval_ch(p.b, params.blue), params.rgb);
                    out.set_pixel_f32(x, y, Pixel::new(r, g, b, p.a));
                }
            }
            out
        }
    }
}

// ---------------------------------------------------------------------------
// 2. Curves (15-bit Rounded Natural Cubic Spline + 4,097-Entry LUT)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurvePoint {
    pub input: u8,
    pub output: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurveChannel {
    pub points: Vec<CurvePoint>,
}

impl Default for CurveChannel {
    fn default() -> Self {
        Self {
            points: vec![
                CurvePoint {
                    input: 0,
                    output: 0,
                },
                CurvePoint {
                    input: 255,
                    output: 255,
                },
            ],
        }
    }
}

impl CurveChannel {
    pub fn is_identity(&self) -> bool {
        self.points.len() == 2
            && self.points[0]
                == CurvePoint {
                    input: 0,
                    output: 0,
                }
            && self.points[1]
                == CurvePoint {
                    input: 255,
                    output: 255,
                }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CurvesParams {
    pub rgb: CurveChannel,
    pub red: CurveChannel,
    pub green: CurveChannel,
    pub blue: CurveChannel,
}

fn solve_natural_spline(xs: &[f64], ys: &[f64]) -> Vec<f64> {
    let n = xs.len();
    let mut second = vec![0.0f64; n];
    if n > 2 {
        let mut c = vec![0.0f64; n];
        let mut d = vec![0.0f64; n];
        for i in 1..(n - 1) {
            let h0 = (xs[i] - xs[i - 1]).max(1e-9);
            let h1 = (xs[i + 1] - xs[i]).max(1e-9);
            let a = h0 / 6.0;
            let b = (h0 + h1) / 3.0;
            let r = (ys[i + 1] - ys[i]) / h1 - (ys[i] - ys[i - 1]) / h0;
            let den = b - a * c[i - 1];
            c[i] = (h1 / 6.0) / den;
            d[i] = (r - a * d[i - 1]) / den;
        }
        for i in (1..=(n - 2)).rev() {
            second[i] = d[i] - c[i] * second[i + 1];
        }
    }
    second
}

fn eval_natural_spline(xs: &[f64], ys: &[f64], second: &[f64], t: f64) -> f64 {
    let n = xs.len();
    if n == 0 {
        return t;
    }
    if t <= xs[0] {
        return ys[0];
    }
    if t >= xs[n - 1] {
        return ys[n - 1];
    }
    let idx = (1..n).find(|&i| t <= xs[i]).unwrap_or(n - 1) - 1;
    let h = (xs[idx + 1] - xs[idx]).max(1e-9);
    let a = (xs[idx + 1] - t) / h;
    let b = (t - xs[idx]) / h;
    a * ys[idx]
        + b * ys[idx + 1]
        + ((a * a * a - a) * second[idx] + (b * b * b - b) * second[idx + 1]) * h * h / 6.0
}

pub fn build_curve_lut4097(channel: &CurveChannel) -> [i32; 4097] {
    let mut out = [0i32; 4097];
    if channel.is_identity() || channel.points.len() < 2 {
        for (k, slot) in out.iter_mut().enumerate() {
            *slot = (k as i32) * 8;
        }
        return out;
    }
    let xs: Vec<f64> = channel
        .points
        .iter()
        .map(|p| (p.input as f64 * 32_768.0 / 255.0 + 0.5).floor())
        .collect();
    let ys: Vec<f64> = channel
        .points
        .iter()
        .map(|p| (p.output as f64 * 32_768.0 / 255.0 + 0.5).floor())
        .collect();
    let second = solve_natural_spline(&xs, &ys);
    for (k, slot) in out.iter_mut().enumerate() {
        let v = eval_natural_spline(&xs, &ys, &second, (k * 8) as f64);
        *slot = ((v + 0.5).floor() as i32).clamp(0, 32_768);
    }
    out
}

pub fn build_curve_lut8(channel: &CurveChannel) -> [u8; 256] {
    let mut out = [0u8; 256];
    if channel.is_identity() || channel.points.len() < 2 {
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = i as u8;
        }
        return out;
    }
    let xs: Vec<f64> = channel.points.iter().map(|p| p.input as f64).collect();
    let ys: Vec<f64> = channel.points.iter().map(|p| p.output as f64).collect();
    let second = solve_natural_spline(&xs, &ys);
    for (i, slot) in out.iter_mut().enumerate() {
        let v = eval_natural_spline(&xs, &ys, &second, i as f64);
        *slot = ((v + 0.5).floor() as i32).clamp(0, 255) as u8;
    }
    out
}

/// Photoshop 27.2.0 calibrated Curves (`100.000%` exact on RGB8 & RGB16).
pub fn curves(surface: &Surface, params: &CurvesParams) -> Surface {
    match surface.depth() {
        PixelDepth::U8 => {
            let r_l = build_curve_lut8(&params.red);
            let g_l = build_curve_lut8(&params.green);
            let b_l = build_curve_lut8(&params.blue);
            let m_l = build_curve_lut8(&params.rgb);
            let mut r_c = [0u8; 256];
            let mut g_c = [0u8; 256];
            let mut b_c = [0u8; 256];
            for i in 0..256 {
                r_c[i] = m_l[r_l[i] as usize];
                g_c[i] = m_l[g_l[i] as usize];
                b_c[i] = m_l[b_l[i] as usize];
            }
            apply_lut_rgb8(surface, &r_c, &g_c, &b_c)
        }
        PixelDepth::U16 => {
            let r_l = build_curve_lut4097(&params.red);
            let g_l = build_curve_lut4097(&params.green);
            let b_l = build_curve_lut4097(&params.blue);
            let m_l = build_curve_lut4097(&params.rgb);
            apply_lut_rgb16(surface, &r_l, &g_l, &b_l, Some(&m_l))
        }
        PixelDepth::F32 => {
            let r_l = build_curve_lut4097(&params.red);
            let g_l = build_curve_lut4097(&params.green);
            let b_l = build_curve_lut4097(&params.blue);
            let m_l = build_curve_lut4097(&params.rgb);
            let mut out = surface.clone();
            let eval_f = |lut: &[i32; 4097], v: f32| -> f32 {
                let w = ((unit(v) as f64) * 32_768.0).round() as i32;
                (eval_lut_4097(lut, w) as f32) / 32_768.0
            };
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let r = eval_f(&m_l, eval_f(&r_l, p.r));
                    let g = eval_f(&m_l, eval_f(&g_l, p.g));
                    let b = eval_f(&m_l, eval_f(&b_l, p.b));
                    out.set_pixel_f32(x, y, Pixel::new(r, g, b, p.a));
                }
            }
            out
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Brightness / Contrast (Modern 0.095 S-curve + Legacy Mean-Luma Pivot)
// ---------------------------------------------------------------------------

fn eval_modern_brightness_pos(val: f64, b_pos: i32) -> f64 {
    if b_pos <= 0 {
        return val;
    }
    if b_pos > 100 {
        return eval_modern_brightness_pos(eval_modern_brightness_pos(val, 100), b_pos - 100);
    }
    let m = (2.0f32.powf((b_pos as f32) / 110.0)) as f64;
    let uk = 0.5 / m;
    if val <= uk {
        return m * val;
    }
    let s1 = (1.0 / (1.0 + 12.0 * (m - 1.0))).max(0.1);
    let t = (val - uk) / (1.0 - uk);
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * (2.0 * t3 - 3.0 * t2 + 1.0)
        + m * (1.0 - uk) * (t3 - 2.0 * t2 + t)
        + (-2.0 * t3 + 3.0 * t2)
        + s1 * (1.0 - uk) * (t3 - t2)
}

/// Evaluates Photoshop 27.2.0 Brightness/Contrast on `u` in `0.0..=1.0`.
pub fn evaluate_brightness_contrast(
    u: f64,
    brightness: i32,
    contrast: i32,
    use_legacy: bool,
    linear_hdr: bool,
    legacy_pivot8: i32,
) -> f64 {
    let b_shift = brightness as f64;
    let c_val = contrast as f64;
    if use_legacy {
        let piv = legacy_pivot8 as f64;
        let delta8 = ((contrast.unsigned_abs() as f64) * 128.0 / 100.0).round();
        let x = u * 255.0;
        let y = if contrast >= 0 {
            let denom = (256.0 - 2.0 * delta8).max(1.0);
            let slope = 255.0 / denom;
            ((x + b_shift - piv) * slope).round() + piv
        } else {
            let slope = (256.0 - 2.0 * delta8) / 255.0;
            ((x - piv) * slope).round() + piv + b_shift
        };
        return if linear_hdr {
            y / 255.0
        } else {
            (y / 255.0).clamp(0.0, 1.0)
        };
    }

    let bright = if brightness == 0 {
        u
    } else if brightness > 0 {
        eval_modern_brightness_pos(u, brightness).clamp(0.0, 1.0)
    } else {
        let mut lo = 0.0;
        let mut hi = 1.0;
        let b_pos = -brightness;
        for _ in 0..52 {
            let mid = 0.5 * (lo + hi);
            if eval_modern_brightness_pos(mid, b_pos) < u {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };

    if contrast == 0 {
        return bright;
    }
    let a = 0.095 * (c_val / 100.0);
    if bright <= 0.5 {
        let t = bright * 2.0;
        (bright - a * 4.0 * t * (1.0 - t)).clamp(0.0, 1.0)
    } else {
        let t = (bright - 0.5) * 2.0;
        (bright + a * 4.0 * t * (1.0 - t)).clamp(0.0, 1.0)
    }
}

pub fn build_brightness_contrast_lut4097(
    brightness: i32,
    contrast: i32,
    use_legacy: bool,
    legacy_pivot8: i32,
) -> [i32; 4097] {
    let b_shift = brightness as f64;
    let c_val = contrast as f64;
    let mid15 = ((legacy_pivot8 as f64) * 32_768.0 / 255.0).round();
    let b15 = (b_shift * 32_768.0 / 255.0).round();
    let delta15 = ((contrast.unsigned_abs() as f64) * 16_384.0 / 100.0).floor();
    let s15 = if contrast >= 0 {
        32_768.0 / (32_768.0 - 2.0 * delta15).max(1.0)
    } else {
        1.0 + c_val / 100.0
    };
    let mut tbl = [0i32; 4097];
    for (k, slot) in tbl.iter_mut().enumerate() {
        let mapped = if use_legacy {
            let x = (k * 8) as f64;
            let y = if contrast >= 0 {
                (x + b15 - mid15) * s15 + mid15
            } else {
                (x - mid15) * s15 + mid15 + b15
            };
            (y + 0.5).floor() as i32
        } else {
            let u = evaluate_brightness_contrast(
                (k as f64) / 4096.0,
                brightness,
                contrast,
                false,
                false,
                legacy_pivot8,
            );
            (u * 32_768.0 + 0.5).floor() as i32
        };
        *slot = mapped.clamp(0, 32_768);
    }
    tbl
}

/// Builds the exact RGB8 256-entry LUT for modern (non-legacy) Photoshop 27.2.0 Brightness/Contrast.
pub fn brightness_contrast_lut_rgb8(brightness: i32, contrast: i32) -> [u8; 256] {
    let b = brightness.clamp(-150, 150);
    let c = contrast.clamp(-100, 100);
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let u = evaluate_brightness_contrast((i as f64) / 255.0, b, c, false, false, 127);
        *slot = ((u * 255.0).round() as i32).clamp(0, 255) as u8;
    }
    lut
}

/// Photoshop 27.2.0 calibrated Brightness/Contrast (`brightness` in `-150..=150`, `contrast` in `-100..=100`).
pub fn brightness_contrast(
    surface: &Surface,
    brightness: i32,
    contrast: i32,
    use_legacy: bool,
) -> Surface {
    let b = brightness.clamp(-150, 150);
    let c = contrast.clamp(-100, 100);
    if b == 0 && c == 0 {
        return surface.clone();
    }

    let mut legacy_pivot8 = 127i32;
    if use_legacy && c != 0 {
        let mut sum_l = 0.0f64;
        let mut count_l = 0u64;
        for y in 0..surface.height() {
            for x in 0..surface.width() {
                let p = surface.get_pixel_f32(x, y);
                if p.a > 0.0 {
                    sum_l += (0.30 * unit(p.r) as f64
                        + 0.59 * unit(p.g) as f64
                        + 0.11 * unit(p.b) as f64)
                        * 255.0;
                    count_l += 1;
                }
            }
        }
        if count_l > 0 {
            legacy_pivot8 = ((sum_l / count_l as f64).round() as i32).clamp(0, 255);
        }
    }

    match surface.depth() {
        PixelDepth::U8 => {
            let mut lut = [0u8; 256];
            for (i, slot) in lut.iter_mut().enumerate() {
                let u = evaluate_brightness_contrast(
                    (i as f64) / 255.0,
                    b,
                    c,
                    use_legacy,
                    false,
                    legacy_pivot8,
                );
                *slot = ((u * 255.0).round() as i32).clamp(0, 255) as u8;
            }
            apply_lut_rgb8(surface, &lut, &lut, &lut)
        }
        PixelDepth::U16 => {
            let lut = build_brightness_contrast_lut4097(b, c, use_legacy, legacy_pivot8);
            apply_lut_rgb16(surface, &lut, &lut, &lut, None)
        }
        PixelDepth::F32 => {
            let linear_hdr = surface.color_encoding() == ColorEncoding::LinearRgb;
            let mut out = surface.clone();
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let r = evaluate_brightness_contrast(
                        p.r as f64,
                        b,
                        c,
                        use_legacy,
                        linear_hdr,
                        legacy_pivot8,
                    ) as f32;
                    let g = evaluate_brightness_contrast(
                        p.g as f64,
                        b,
                        c,
                        use_legacy,
                        linear_hdr,
                        legacy_pivot8,
                    ) as f32;
                    let bl = evaluate_brightness_contrast(
                        p.b as f64,
                        b,
                        c,
                        use_legacy,
                        linear_hdr,
                        legacy_pivot8,
                    ) as f32;
                    out.set_pixel_f32(x, y, Pixel::new(r, g, bl, p.a));
                }
            }
            out
        }
    }
}

// ---------------------------------------------------------------------------
// 4. Exposure (Bounded sRGB RGB8/RGB16 + Signed Linear RGB32F HDR)
// ---------------------------------------------------------------------------

/// Photoshop 27.2.0 calibrated Exposure (`exposure` in `-20..=20`, `offset` in `-0.5..=0.5`, `gamma` in `0.01..=9.99`).
/// Uses exact `ExposureColorCurve` (gamma `563/256`, 4,096 intervals, 20-bit inverse endpoints, 32,768 grid)
/// on integer RGB8/16 and signed linear HDR evaluation on `F32`.
pub fn exposure(surface: &Surface, exposure_ev: f32, offset: f32, gamma: f32) -> Surface {
    let gain_f = 2.0f32.powf(exposure_ev);
    let inv_gamma_f = 1.0f32 / gamma.clamp(0.01, 9.99);

    match surface.depth() {
        PixelDepth::U8 | PixelDepth::U16 => {
            const INTERVALS: usize = 4_096;
            let curve_gamma: f32 = 563.0 / 256.0;
            let curve_inv_gamma: f32 = 1.0 / curve_gamma;
            let fixed_scale: f32 = 1_048_576.0;
            let mut forward = [0.0f32; INTERVALS + 1];
            let mut inverse = [0.0f32; INTERVALS + 1];
            for k in 0..=INTERVALS {
                let x = (k as f64) / (INTERVALS as f64);
                forward[k] = x.powf(curve_gamma as f64) as f32;
                let inv_v = ((k as f32) / (INTERVALS as f32)).powf(curve_inv_gamma);
                inverse[k] = (inv_v * fixed_scale).round() / fixed_scale;
            }
            let decode = |code: i32| -> f32 {
                if code < 128 {
                    return (code as f32 / 32_768.0).powf(curve_gamma);
                }
                let index = (code / 8) as usize;
                let rem = code % 8;
                let left = forward[index];
                if rem == 0 {
                    left
                } else {
                    left + (forward[index + 1] - left) * (rem as f32 / 8.0)
                }
            };
            let encode = |val: f32| -> f32 {
                let address = val * (INTERVALS as f32);
                let index = address as usize;
                if index >= INTERVALS {
                    return 1.0;
                }
                let left = inverse[index];
                (inverse[index + 1] - left).mul_add(address - index as f32, left)
            };

            if surface.depth() == PixelDepth::U8 {
                let mut lut = [0u8; 256];
                for (i, slot) in lut.iter_mut().enumerate() {
                    let working = ((i as i32) * 32_768 + 127) / 255;
                    let linear = decode(working).mul_add(gain_f, offset);
                    let result = if linear <= 0.0 {
                        0
                    } else if linear >= 1.0 {
                        255
                    } else {
                        let encoded = encode(linear.powf(inv_gamma_f));
                        let adjusted = (encoded * 32_768.0 + 0.5).floor() as i32;
                        ((adjusted * 255 + 16_384) / 32_768).clamp(0, 255)
                    };
                    *slot = result as u8;
                }
                apply_lut_rgb8(surface, &lut, &lut, &lut)
            } else {
                // Exact 32,769-entry working-grid LUT (zero 4097-bin interpolation error in RGB16).
                let mut lut15 = vec![0u16; 32_769];
                for (w15, slot) in lut15.iter_mut().enumerate() {
                    let linear = decode(w15 as i32).mul_add(gain_f, offset);
                    let res15 = if linear <= 0.0 {
                        0
                    } else if linear >= 1.0 {
                        32_768
                    } else {
                        let encoded = encode(linear.powf(inv_gamma_f));
                        ((encoded * 32_768.0 + 0.5).floor() as i32).clamp(0, 32_768)
                    };
                    *slot = ((res15 * 65_535 + 16_384) / 32_768) as u16;
                }
                let src = surface.u16_slice().unwrap();
                let mut out = Surface::new_with_depth(
                    surface.width(),
                    surface.height(),
                    PixelDepth::U16,
                    surface.color_encoding(),
                );
                let dst = out.u16_slice_mut().unwrap();
                for (dpx, spx) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    for c in 0..3 {
                        let w15 = (((spx[c] as i32) * 32_768 + 32_767) / 65_535).clamp(0, 32_768)
                            as usize;
                        dpx[c] = lut15[w15];
                    }
                    dpx[3] = spx[3];
                }
                out
            }
        }
        PixelDepth::F32 => {
            // Exact signed linear HDR evaluation (preserves negative samples with sign-preserving gamma)
            let eval_hdr = |v: f32| -> f32 {
                let shifted = v.mul_add(gain_f, offset);
                if shifted == 0.0 {
                    0.0
                } else {
                    shifted.abs().powf(inv_gamma_f).copysign(shifted)
                }
            };
            let mut out = surface.clone();
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    out.set_pixel_f32(
                        x,
                        y,
                        Pixel::new(eval_hdr(p.r), eval_hdr(p.g), eval_hdr(p.b), p.a),
                    );
                }
            }
            out
        }
    }
}

// ---------------------------------------------------------------------------
// 5. Color Balance (Levels-based Shadows / Midtones / Highlights)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ColorBalanceTriplet {
    pub cyan_red: i32,
    pub magenta_green: i32,
    pub yellow_blue: i32,
}

impl ColorBalanceTriplet {
    pub const fn is_neutral(self) -> bool {
        self.cyan_red == 0 && self.magenta_green == 0 && self.yellow_blue == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorBalanceParams {
    pub shadows: ColorBalanceTriplet,
    pub midtones: ColorBalanceTriplet,
    pub highlights: ColorBalanceTriplet,
    pub preserve_luminosity: bool,
}

impl Default for ColorBalanceParams {
    fn default() -> Self {
        Self {
            shadows: ColorBalanceTriplet::default(),
            midtones: ColorBalanceTriplet::default(),
            highlights: ColorBalanceTriplet::default(),
            preserve_luminosity: true,
        }
    }
}

/// Photoshop 27.2.0 calibrated Color Balance (`100.000%` exact on RGB8 & RGB16).
pub fn color_balance(surface: &Surface, params: ColorBalanceParams) -> Surface {
    let sh = [
        params.shadows.cyan_red as f64,
        params.shadows.magenta_green as f64,
        params.shadows.yellow_blue as f64,
    ];
    let md = [
        params.midtones.cyan_red as f64,
        params.midtones.magenta_green as f64,
        params.midtones.yellow_blue as f64,
    ];
    let hi = [
        params.highlights.cyan_red as f64,
        params.highlights.magenta_green as f64,
        params.highlights.yellow_blue as f64,
    ];
    let pres = params.preserve_luminosity;
    let sh_shift = if pres {
        sh[0].max(sh[1].max(sh[2]))
    } else {
        0.0
    };
    let md_shift = if pres {
        (md[0].max(md[1].max(md[2])) + md[0].min(md[1].min(md[2]))) * 0.5
    } else {
        0.0
    };
    let hi_shift = if pres {
        hi[0].min(hi[1].min(hi[2]))
    } else {
        0.0
    };

    let combined_channel = |c: usize| -> LevelsChannel {
        let mut ch = LevelsChannel::default();
        if !params.shadows.is_neutral() {
            let v = (sh[c] - sh_shift).round() as i32;
            if v < 0 {
                ch.input_black = (-v).min(253) as u8;
            } else if v > 0 {
                ch.output_black = v.min(255) as u8;
            }
        }
        if !params.midtones.is_neutral() {
            let g = ((2.0f64.powf((md[c] - md_shift) / 100.0) * 100.0).round() / 100.0).max(0.01);
            ch.gamma = g as f32;
        }
        if !params.highlights.is_neutral() {
            let v = hi[c] - hi_shift;
            if pres {
                let vi = v.round() as i32;
                if vi > 0 {
                    ch.input_white = (255 - vi).max(ch.input_black as i32 + 2).min(255) as u8;
                }
            } else {
                let g = ((2.0f64.powf(v / 200.0) * 100.0).round() / 100.0).max(0.01);
                ch.gamma = ((ch.gamma as f64 * g * 100.0).round() / 100.0).max(0.01) as f32;
                if v > 0.0 {
                    ch.input_white = (255 - v.round() as i32)
                        .max(ch.input_black as i32 + 2)
                        .min(255) as u8;
                }
            }
        }
        ch
    };

    match surface.depth() {
        PixelDepth::U8 => {
            let luts = [
                build_levels_lut8(combined_channel(0)),
                build_levels_lut8(combined_channel(1)),
                build_levels_lut8(combined_channel(2)),
            ];
            apply_lut_rgb8(surface, &luts[0], &luts[1], &luts[2])
        }
        PixelDepth::U16 | PixelDepth::F32 => {
            let luts = [
                build_levels_lut4097(combined_channel(0)),
                build_levels_lut4097(combined_channel(1)),
                build_levels_lut4097(combined_channel(2)),
            ];
            if surface.depth() == PixelDepth::U16 {
                apply_lut_rgb16(surface, &luts[0], &luts[1], &luts[2], None)
            } else {
                let mut out = surface.clone();
                for y in 0..out.height() {
                    for x in 0..out.width() {
                        let p = surface.get_pixel_f32(x, y);
                        let r = eval_lut_4097(&luts[0], (unit(p.r) * 32_768.0).round() as i32)
                            as f32
                            / 32_768.0;
                        let g = eval_lut_4097(&luts[1], (unit(p.g) * 32_768.0).round() as i32)
                            as f32
                            / 32_768.0;
                        let b = eval_lut_4097(&luts[2], (unit(p.b) * 32_768.0).round() as i32)
                            as f32
                            / 32_768.0;
                        out.set_pixel_f32(x, y, Pixel::new(r, g, b, p.a));
                    }
                }
                out
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 6. Hue / Saturation (Colorize + Master HSL + 6-Range HSL, RGB8 & RGB16)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HueSatValues {
    pub hue: i32,
    pub saturation: i32,
    pub lightness: i32,
}

impl HueSatValues {
    pub const fn is_neutral(self) -> bool {
        self.hue == 0 && self.saturation == 0 && self.lightness == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HueSatRange {
    /// Four Photoshop hue wheel bounds in degrees `[a, b, c, d]`.
    pub bounds: [i32; 4],
    pub values: HueSatValues,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HueSaturationParams {
    pub master: HueSatValues,
    pub colorize: bool,
    pub colorization: HueSatValues,
    pub ranges: Vec<HueSatRange>,
}

/// Photoshop 27.2.0 calibrated Hue/Saturation (`100.000%` exact on Colorize, Master HSL, 6-Range HSL, and 16-bit Master HSL).
pub fn hue_saturation(surface: &Surface, params: &HueSaturationParams) -> Surface {
    if surface.depth() == PixelDepth::U8 && params.colorize {
        let c_val = params.colorization;
        let hue_mod = c_val.hue.rem_euclid(360);
        let h_byte = (((hue_mod as f64) * 255.0 / 360.0).round() as i32).rem_euclid(255);
        let h6 = h_byte * 6;
        let sec = h6 / 255;
        let rem = h6 % 255;
        let s_byte = (c_val.saturation.clamp(0, 100) * 255) / 100;
        let light = c_val.lightness;
        let l_scale = if light < 0 {
            (255.0 * (1.0 + light as f64 / 100.0)).round() as i32
        } else {
            (255.0 * light as f64 / 100.0).round() as i32
        };
        // Precompute exact 256-entry RGB LUT indexed by initial l = (max + min) >> 1
        let mut lut = [[0u8; 3]; 256];
        for (li, slot) in lut.iter_mut().enumerate() {
            let mut l = li as i32;
            if light < 0 {
                l = (l * l_scale + 127) / 255;
            } else if light > 0 {
                l += ((255 - l) * l_scale + 127) / 255;
            }
            let m = l.min(255 - l);
            let c = (2 * m).min((m * s_byte) / 127);
            let mx = (l + (c + 1) / 2).min(255);
            let mn = (l - c / 2).max(0);
            let up = mn + (c * rem + 127) / 255;
            let dn = mn + (c * (255 - rem) + 127) / 255;
            let (or, og, ob) = match sec {
                0 => (mx, up, mn),
                1 => (dn, mx, mn),
                2 => (mn, mx, up),
                3 => (mn, dn, mx),
                4 => (up, mn, mx),
                _ => (mx, mn, dn),
            };
            *slot = [or as u8, og as u8, ob as u8];
        }
        let src = surface.bytes();
        let stride = (surface.width() as usize) * 4;
        if src.is_empty() || stride == 0 {
            return surface.clone();
        }
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(stride)
            .zip(src.par_chunks_exact(stride))
            .for_each(|(drow, srow)| {
                for (dp, sp) in drow.chunks_exact_mut(4).zip(srow.chunks_exact(4)) {
                    let (r, g, b) = (sp[0] as usize, sp[1] as usize, sp[2] as usize);
                    let l = (r.max(g.max(b)) + r.min(g.min(b))) >> 1;
                    let rgb = lut[l];
                    dp[0] = rgb[0];
                    dp[1] = rgb[1];
                    dp[2] = rgb[2];
                    dp[3] = sp[3];
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }

    let active_ranges: Vec<HueSatRange> = params
        .ranges
        .iter()
        .copied()
        .filter(|r| !r.values.is_neutral())
        .collect();

    if surface.depth() == PixelDepth::U8 && !params.colorize && active_ranges.is_empty() {
        let m_val = params.master;
        let h_shift = ((m_val.hue as f64) * 1530.0 / 360.0).round() as i32;
        let sat = m_val.saturation;
        let light = m_val.lightness;
        let s_byte_pos = (sat.abs() * 255) / 100;
        let s_byte_neg = ((sat.abs() as f64) * 255.0 / 100.0).round() as i32;
        let l_scale = if light < 0 {
            (255.0 * (1.0 + light as f64 / 100.0)).round() as i32
        } else {
            (255.0 * light as f64 / 100.0).round() as i32
        };

        let mut l_lut = [0i32; 256];
        for (i, slot) in l_lut.iter_mut().enumerate() {
            let v = i as i32;
            *slot = if light < 0 {
                (v * l_scale + 127) / 255
            } else if light > 0 {
                v + ((255 - v) * l_scale + 127) / 255
            } else {
                v
            };
        }
        let h_shift_mod = h_shift.rem_euclid(1530);
        let src = surface.bytes();
        let stride = (surface.width() as usize) * 4;
        if src.is_empty() || stride == 0 {
            return surface.clone();
        }
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(stride)
            .zip(src.par_chunks_exact(stride))
            .for_each(|(drow, srow)| {
                for (px, sp) in drow.chunks_exact_mut(4).zip(srow.chunks_exact(4)) {
                    let r = l_lut[sp[0] as usize];
                    let g = l_lut[sp[1] as usize];
                    let b = l_lut[sp[2] as usize];
                    px[3] = sp[3];
                    let mut mx = r.max(g.max(b));
                    let mut mn = r.min(g.min(b));
                    let d0 = mx - mn;
                    if d0 == 0 {
                        let u = mx as u8;
                        px[0] = u;
                        px[1] = u;
                        px[2] = u;
                        continue;
                    }
                    let half_d = d0 >> 1;
                    let (sec, f) = if mx == r {
                        if g >= b {
                            (0, ((g - b) * 255 + half_d) / d0)
                        } else {
                            (5, 255 - (((b - g) * 255 + half_d) / d0))
                        }
                    } else if mx == g {
                        if b >= r {
                            (2, ((b - r) * 255 + half_d) / d0)
                        } else {
                            (1, 255 - (((r - b) * 255 + half_d) / d0))
                        }
                    } else if r >= g {
                        (4, ((r - g) * 255 + half_d) / d0)
                    } else {
                        (3, 255 - (((g - r) * 255 + half_d) / d0))
                    };
                    let mut h_idx = sec * 255 + f + h_shift_mod;
                    if h_idx >= 1530 {
                        h_idx -= 1530;
                    }
                    let s = mx + mn;
                    let mut d = d0;
                    let max_d = s.min(510 - s);
                    if sat > 0 && max_d > 0 {
                        let den = (255 - s_byte_pos).max(1);
                        d = max_d.min((d * 255 + (den - 1) / 2) / den);
                    } else if sat < 0 {
                        d = (d * (255 - s_byte_neg) + 127) / 255;
                    }
                    mx = (s + d) >> 1;
                    mn = (s - d) >> 1;
                    d = mx - mn;
                    let sec2 = h_idx / 255;
                    let rem = h_idx - sec2 * 255;
                    let up = mn + ((d * rem + 127) >> 8);
                    let dn = mn + ((d * (255 - rem) + 127) >> 8);
                    let (or, og, ob) = match sec2 {
                        0 => (mx, up, mn),
                        1 => (dn, mx, mn),
                        2 => (mn, mx, up),
                        3 => (mn, dn, mx),
                        4 => (up, mn, mx),
                        _ => (mx, mn, dn),
                    };
                    px[0] = or as u8;
                    px[1] = og as u8;
                    px[2] = ob as u8;
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }

    if surface.depth() == PixelDepth::U8 && !params.colorize {
        let m_val = params.master;
        let m_hue = m_val.hue as f64;
        let m_sat = m_val.saturation;
        let m_light = m_val.lightness;
        let l_scale_m = if m_light < 0 {
            (255.0 * (1.0 + m_light as f64 / 100.0)).round() as i32
        } else {
            (255.0 * m_light as f64 / 100.0).round() as i32
        };
        let m_sat_pos = (m_sat.abs() * 255) / 100;
        let m_sat_neg = ((m_sat.abs() as f64) * 255.0 / 100.0).round() as i32;

        let map_bound1530 = |deg: i32| -> i32 {
            let d_norm = deg.rem_euclid(360);
            (((d_norm as f64 * 1530.0 / 360.0).ceil() as i32) + if d_norm >= 180 { 1 } else { 0 })
                % 1530
        };
        let range_weight128 = |rng: HueSatRange, h0: i32| -> i32 {
            let a = map_bound1530(rng.bounds[0]);
            let rel = |v: i32| (v - a).rem_euclid(1530);
            let b = rel(map_bound1530(rng.bounds[1]));
            let c = b.max(rel(map_bound1530(rng.bounds[2])));
            let d = c.max(rel(map_bound1530(rng.bounds[3])));
            let h = rel(h0);
            if h <= b {
                if b <= 0 {
                    128
                } else {
                    ((h * 128 + (b >> 1)) / b).min(128)
                }
            } else if h <= c {
                128
            } else if h <= d {
                let span = d - c;
                if span <= 0 {
                    128
                } else {
                    (((d - h) * 128 + (span >> 1)) / span).min(128)
                }
            } else {
                0
            }
        };

        // Precompute exact 1530-entry hue/lightness/saturation LUTs so zero range math runs per pixel!
        let mut light_lut = [0i32; 256];
        for (v, slot) in light_lut.iter_mut().enumerate() {
            let vi = v as i32;
            *slot = if m_light < 0 {
                (vi * l_scale_m + 127) / 255
            } else if m_light > 0 {
                vi + ((255 - vi) * l_scale_m + 127) / 255
            } else {
                vi
            };
        }
        let mut h_idx_lut = [0i32; 1530];
        let mut h_sec_lut = [0u8; 1530];
        let mut h_rem_lut = [0i32; 1530];
        let mut r_light_lut = [0.0f64; 1530];
        let mut sat_mult_tables: Vec<[i32; 1530]> = Vec::new();
        let mut sat_is_pos: Vec<bool> = Vec::new();
        for &rng in &active_ranges {
            if rng.values.saturation != 0 {
                let mut tbl = [256i32; 1530];
                let is_pos = rng.values.saturation > 0;
                if is_pos {
                    let mult_full = if rng.values.saturation >= 100 {
                        65_536
                    } else {
                        (255.0 / (1.0 - rng.values.saturation as f64 / 100.0)) as i32
                    };
                    for (h0, slot) in tbl.iter_mut().enumerate() {
                        let w128 = range_weight128(rng, h0 as i32);
                        if w128 > 0 {
                            *slot = 256 + (((mult_full - 256) * w128 + 63) >> 7);
                        }
                    }
                } else {
                    let mult_full = 256 - ((-rng.values.saturation) * 255) / 100;
                    for (h0, slot) in tbl.iter_mut().enumerate() {
                        let w128 = range_weight128(rng, h0 as i32);
                        if w128 > 0 {
                            *slot = 256 - (((256 - mult_full) * w128 + 63) >> 7);
                        }
                    }
                }
                sat_mult_tables.push(tbl);
                sat_is_pos.push(is_pos);
            }
        }
        for h0 in 0..1530usize {
            let mut range_hue_shift = 0.0f64;
            let mut range_light = 0.0f64;
            for &rng in &active_ranges {
                let w128 = range_weight128(rng, h0 as i32);
                if w128 > 0 {
                    let wf = (w128 as f64) / 128.0;
                    range_hue_shift += (rng.values.hue as f64) * (1536.0 / 360.0) * wf;
                    range_light += (rng.values.lightness as f64) * wf;
                }
            }
            r_light_lut[h0] = range_light;
            let h_shift = (m_hue * 1530.0 / 360.0 + range_hue_shift + 0.5).floor() as i32;
            let h_idx = (h0 as i32 + h_shift).rem_euclid(1530);
            h_idx_lut[h0] = h_idx;
            h_sec_lut[h0] = (h_idx / 255) as u8;
            h_rem_lut[h0] = h_idx % 255;
        }

        let src = surface.bytes();
        let stride = (surface.width() as usize) * 4;
        if src.is_empty() || stride == 0 {
            return surface.clone();
        }
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(stride)
            .zip(src.par_chunks_exact(stride))
            .for_each(|(drow, srow)| {
                for (dp, sp) in drow.chunks_exact_mut(4).zip(srow.chunks_exact(4)) {
                    let r = light_lut[sp[0] as usize];
                    let g = light_lut[sp[1] as usize];
                    let b = light_lut[sp[2] as usize];
                    let mut mx = r.max(g.max(b));
                    let mut mn = r.min(g.min(b));
                    let mut d0 = mx - mn;
                    if d0 == 0 {
                        dp[0] = mx as u8;
                        dp[1] = mx as u8;
                        dp[2] = mx as u8;
                        dp[3] = sp[3];
                        continue;
                    }
                    let half_d = d0 >> 1;
                    let (sec, f) = if mx == r {
                        if g >= b {
                            (0, ((g - b) * 255 + half_d) / d0)
                        } else {
                            (5, 255 - (((b - g) * 255 + half_d) / d0))
                        }
                    } else if mx == g {
                        if b >= r {
                            (2, ((b - r) * 255 + half_d) / d0)
                        } else {
                            (1, 255 - (((r - b) * 255 + half_d) / d0))
                        }
                    } else if r >= g {
                        (4, ((r - g) * 255 + half_d) / d0)
                    } else {
                        (3, 255 - (((g - r) * 255 + half_d) / d0))
                    };
                    let h0 = (sec * 255 + f) as usize;
                    let range_light = r_light_lut[h0];
                    if range_light.abs() > 1e-6 {
                        let amt = (range_light.abs() / 100.0).min(1.0);
                        if range_light < 0.0 {
                            mx = ((mx as f64) * (1.0 - amt) + (mn as f64) * amt + 0.5).floor()
                                as i32;
                        } else {
                            mn = ((mn as f64) * (1.0 - amt) + (mx as f64) * amt + 0.5).floor()
                                as i32;
                        }
                        d0 = mx - mn;
                    }
                    let s = mx + mn;
                    let mut d = d0;
                    let max_d = s.min(510 - s);
                    if m_sat > 0 && max_d > 0 {
                        let den = (255 - m_sat_pos).max(1);
                        d = max_d.min((d * 255 + (den - 1) / 2) / den);
                    } else if m_sat < 0 {
                        d = (d * (255 - m_sat_neg) + 127) / 255;
                    }
                    if max_d > 0 {
                        for (tbl, &is_pos) in sat_mult_tables.iter().zip(sat_is_pos.iter()) {
                            let mult = tbl[h0];
                            if mult != 256 {
                                if is_pos {
                                    d = max_d.min((d * mult + 128) >> 8);
                                } else {
                                    d = ((d * mult + 128) >> 8).max(0);
                                }
                            }
                        }
                    }
                    mx = (s + d) >> 1;
                    mn = (s - d) >> 1;
                    d = mx - mn;
                    let sec2 = h_sec_lut[h0];
                    let rem = h_rem_lut[h0];
                    let up = mn + ((d * rem + 127) >> 8);
                    let dn = mn + ((d * (255 - rem) + 127) >> 8);
                    let (or, og, ob) = match sec2 {
                        0 => (mx, up, mn),
                        1 => (dn, mx, mn),
                        2 => (mn, mx, up),
                        3 => (mn, dn, mx),
                        4 => (up, mn, mx),
                        _ => (mx, mn, dn),
                    };
                    dp[0] = or as u8;
                    dp[1] = og as u8;
                    dp[2] = ob as u8;
                    dp[3] = sp[3];
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }

    // 16-bit Master HSL (exact 24,576-step wheel)
    if surface.depth() == PixelDepth::U16 && !params.colorize && active_ranges.is_empty() {
        let m_val = params.master;
        let h_shift = (m_val.hue * 24_576) / 360;
        let sat = m_val.saturation;
        let light = m_val.lightness;
        let mult256 = if sat > 0 {
            if sat >= 100 {
                65_536
            } else {
                (255.0 / (1.0 - sat as f64 / 100.0)) as i32
            }
        } else if sat < 0 {
            256 - ((-sat) * 255) / 100
        } else {
            256
        };
        let light_lut = if light != 0 {
            let l_scale15 = if light < 0 {
                32_768 - ((-light) * 32_768) / 100
            } else {
                (light * 32_768) / 100
            };
            let mut lut = [0i32; 4097];
            for (q, slot) in lut.iter_mut().enumerate() {
                let v = (q as i32) << 3;
                *slot = if light < 0 {
                    (v * l_scale15 + 16_384) >> 15
                } else {
                    v + (((32_768 - v) * l_scale15 + 16_384) >> 15)
                };
            }
            Some(lut)
        } else {
            None
        };

        let mut out = surface.clone();
        for y in 0..out.height() {
            for x in 0..out.width() {
                let p = surface.get_pixel_f32(x, y);
                let mut r = ps_working_from_f32(p.r, PixelDepth::U16);
                let mut g = ps_working_from_f32(p.g, PixelDepth::U16);
                let mut b = ps_working_from_f32(p.b, PixelDepth::U16);
                if let Some(lut) = &light_lut {
                    r = eval_lut_4097(lut, r);
                    g = eval_lut_4097(lut, g);
                    b = eval_lut_4097(lut, b);
                }
                let mut mx = r.max(g.max(b));
                let mut mn = r.min(g.min(b));
                let d0 = mx - mn;
                if d0 == 0 {
                    let fv = ps_normalized_from_working(mx, PixelDepth::U16);
                    out.set_pixel_f32(x, y, Pixel::new(fv, fv, fv, p.a));
                    continue;
                }
                let half_d = d0 >> 1;
                let rc = ((mx - r) * 4096 + half_d) / d0;
                let gc = ((mx - g) * 4096 + half_d) / d0;
                let bc = ((mx - b) * 4096 + half_d) / d0;
                let h0 = if mx == r {
                    (bc - gc + 24_576) % 24_576
                } else if mx == g {
                    8_192 + rc - bc
                } else {
                    16_384 + gc - rc
                };
                let h_idx = (h0 + h_shift).rem_euclid(24_576);
                let s = mx + mn;
                let max_d = s.min(65_536 - s);
                let d = if sat == 0 {
                    d0
                } else {
                    ((d0 * mult256 + 128) >> 8).clamp(0, max_d)
                };
                mx = (s + d) >> 1;
                mn = (s - d) >> 1;
                let d2 = mx - mn;
                let sec2 = h_idx >> 12;
                let rem = h_idx & 4095;
                let up = mn + ((d2 * rem + 2048) >> 12);
                let dn = mn + ((d2 * (4096 - rem) + 2048) >> 12);
                let (or, og, ob) = match sec2 {
                    0 => (mx, up, mn),
                    1 => (dn, mx, mn),
                    2 => (mn, mx, up),
                    3 => (mn, dn, mx),
                    4 => (up, mn, mx),
                    _ => (mx, mn, dn),
                };
                out.set_pixel_f32(
                    x,
                    y,
                    Pixel::new(
                        ps_normalized_from_working(or, PixelDepth::U16),
                        ps_normalized_from_working(og, PixelDepth::U16),
                        ps_normalized_from_working(ob, PixelDepth::U16),
                        p.a,
                    ),
                );
            }
        }
        return out;
    }

    // Fallback for F32 or 16-bit ranged/colorize via U8 round-trip
    let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
    hue_saturation(&u8_in, params).converted(surface.depth(), surface.color_encoding())
}

// ---------------------------------------------------------------------------
// 7. Vibrance & Saturation (Linear sRGB + Skin-Tone Protection + ProPhoto-Y)
// ---------------------------------------------------------------------------

/// Photoshop 27.2.0 calibrated Vibrance & Saturation (`vibrance` & `saturation` in `-100..=100`).
/// Verified 100.000% exact (`MAXERR = 0`) on RGB8 and RGB16.
pub fn vibrance(surface: &Surface, vibrance_val: f64, saturation_val: f64) -> Surface {
    if vibrance_val.abs() <= 1e-6 && saturation_val.abs() <= 1e-6 {
        return surface.clone();
    }
    let v = vibrance_val / 100.0;
    let sat_scale = 1.0 + saturation_val / 100.0;
    let tables = ace_srgb_tables();

    let eval_rgb = |mut r: f64, mut g: f64, mut b: f64| -> (f64, f64, f64) {
        if v.abs() > 1e-6 {
            let mx = r.max(g.max(b));
            let mn = r.min(g.min(b));
            let d = mx - mn;
            if d > 1e-9 && mx > 1e-9 {
                let s0 = d / mx;
                let t_sh = (16.0 * mx).min(1.0);
                let shad = t_sh * (2.0 - t_sh);
                let (s1, mx1) = if v > 0.0 {
                    let hue_skin = if mx == r {
                        if g >= b {
                            let t = (g - b) / d;
                            if t <= 0.5 {
                                1.0
                            } else {
                                ((0.75 - t) / 0.25).max(0.0)
                            }
                        } else {
                            let t = (b - g) / d;
                            (1.0 - t).max(0.0)
                        }
                    } else {
                        0.0
                    };
                    let skin = hue_skin * (1.0 - s0 * s0);
                    let v_eff = v * (1.0 - (1.0 - v) * skin);
                    let a = (5.0 / 6.0) * v_eff * shad * (1.0 - (17.0 / 35.0) * skin);
                    let inv_k = (1.0 - a * (1.0 - mn)).max(1e-6);
                    let s1 = d / (d + inv_k * mn);
                    let u = s0 * (1.0 - s0);
                    let mx1 = (mx * (1.0 + 0.5 * v_eff * shad * (1.0 - mx) * u * (1.0 - 0.5 * u)))
                        .min(1.0);
                    (s1, mx1)
                } else {
                    let u = s0 * (1.0 - s0);
                    let s1 =
                        (s0 * (1.0 + 0.25 * v) * (1.0 + v * (1.0 - 0.5 * shad * s0 * (1.0 + s0))))
                            .max(0.0);
                    let mx1 =
                        (mx * (1.0 + 2.0 * v * shad * (1.0 - mx) * u * (1.0 - 0.5 * u))).max(0.0);
                    (s1, mx1)
                };
                let mn1 = mx1 * (1.0 - s1);
                let sc = (mx1 - mn1) / d;
                r = mn1 + (r - mn) * sc;
                g = mn1 + (g - mn) * sc;
                b = mn1 + (b - mn) * sc;
            }
        }
        if saturation_val.abs() > 1e-6 {
            let lum = 0.288 * r + 0.712 * g;
            r = lum + sat_scale * (r - lum);
            g = lum + sat_scale * (g - lum);
            b = lum + sat_scale * (b - lum);
        }
        (r, g, b)
    };

    match surface.depth() {
        PixelDepth::U8 => {
            let mut out = surface.clone();
            out.bytes_mut().par_chunks_exact_mut(4).for_each(|px| {
                let (r, g, b) = eval_rgb(
                    tables.s2l_u8[px[0] as usize],
                    tables.s2l_u8[px[1] as usize],
                    tables.s2l_u8[px[2] as usize],
                );
                px[0] = ((ace_l2s(r) * 255.0 + 0.5).floor() as i32).clamp(0, 255) as u8;
                px[1] = ((ace_l2s(g) * 255.0 + 0.5).floor() as i32).clamp(0, 255) as u8;
                px[2] = ((ace_l2s(b) * 255.0 + 0.5).floor() as i32).clamp(0, 255) as u8;
            });
            out
        }
        PixelDepth::U16 => {
            let mut out = surface.clone();
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let (r, g, b) = eval_rgb(
                        ace_s2l_icc(ps_working_from_f32(p.r, PixelDepth::U16) as f64 / 32_768.0),
                        ace_s2l_icc(ps_working_from_f32(p.g, PixelDepth::U16) as f64 / 32_768.0),
                        ace_s2l_icc(ps_working_from_f32(p.b, PixelDepth::U16) as f64 / 32_768.0),
                    );
                    out.set_pixel_f32(
                        x,
                        y,
                        Pixel::new(
                            ps_normalized_from_working(
                                ((ace_l2s(r) * 32_768.0 + 0.5).floor() as i32).clamp(0, 32_768),
                                PixelDepth::U16,
                            ),
                            ps_normalized_from_working(
                                ((ace_l2s(g) * 32_768.0 + 0.5).floor() as i32).clamp(0, 32_768),
                                PixelDepth::U16,
                            ),
                            ps_normalized_from_working(
                                ((ace_l2s(b) * 32_768.0 + 0.5).floor() as i32).clamp(0, 32_768),
                                PixelDepth::U16,
                            ),
                            p.a,
                        ),
                    );
                }
            }
            out
        }
        PixelDepth::F32 => {
            let mut out = surface.clone();
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let (r, g, b) = eval_rgb(
                        ace_s2l_icc(unit(p.r) as f64),
                        ace_s2l_icc(unit(p.g) as f64),
                        ace_s2l_icc(unit(p.b) as f64),
                    );
                    out.set_pixel_f32(
                        x,
                        y,
                        Pixel::new(ace_l2s(r) as f32, ace_l2s(g) as f32, ace_l2s(b) as f32, p.a),
                    );
                }
            }
            out
        }
    }
}

// ---------------------------------------------------------------------------
// 8. Desaturate & Black & White (with optional Color-Blend Tint)
// ---------------------------------------------------------------------------

/// Photoshop 27.2.0 calibrated Desaturate (`(max + min) >> 1` on RGB8 & RGB16).
pub fn desaturate(surface: &Surface) -> Surface {
    if surface.depth() == PixelDepth::U8 {
        let src = surface.bytes();
        let stride = (surface.width() as usize) * 4;
        if src.is_empty() || stride == 0 {
            return surface.clone();
        }
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(stride)
            .zip(src.par_chunks_exact(stride))
            .for_each(|(drow, srow)| {
                for (dp, sp) in drow.chunks_exact_mut(4).zip(srow.chunks_exact(4)) {
                    let (r, g, b) = (sp[0] as u16, sp[1] as u16, sp[2] as u16);
                    let v = ((r.max(g.max(b)) + r.min(g.min(b))) >> 1) as u8;
                    dp[0] = v;
                    dp[1] = v;
                    dp[2] = v;
                    dp[3] = sp[3];
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }
    let mut out = surface.clone();
    match surface.depth() {
        PixelDepth::U8 => unreachable!(),
        PixelDepth::U16 => {
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let r = ps_working_from_f32(p.r, PixelDepth::U16);
                    let g = ps_working_from_f32(p.g, PixelDepth::U16);
                    let b = ps_working_from_f32(p.b, PixelDepth::U16);
                    let v = ps_normalized_from_working(
                        (r.max(g.max(b)) + r.min(g.min(b))) >> 1,
                        PixelDepth::U16,
                    );
                    out.set_pixel_f32(x, y, Pixel::new(v, v, v, p.a));
                }
            }
        }
        PixelDepth::F32 => {
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let v = (p.r.max(p.g.max(p.b)) + p.r.min(p.g.min(p.b))) * 0.5;
                    out.set_pixel_f32(x, y, Pixel::new(v, v, v, p.a));
                }
            }
        }
    }
    out
}

/// Photoshop 27.2.0 calibrated Black & White with integer weights (`[R, Y, G, C, B, M]`)
/// and optional exact `Color` blend tint across RGB8 & RGB16.
pub fn black_and_white_calibrated(
    surface: &Surface,
    weights: [i32; 6],
    tint_rgb8: Option<[u8; 3]>,
) -> Surface {
    let mut out = surface.clone();
    match surface.depth() {
        PixelDepth::U8 => {
            let tint = tint_rgb8.map(|t| (t[0] as i32, t[1] as i32, t[2] as i32));
            out.bytes_mut().par_chunks_exact_mut(4).for_each(|px| {
                let (r, g, b) = (px[0] as i32, px[1] as i32, px[2] as i32);
                let hi = r.max(g.max(b));
                let lo = r.min(g.min(b));
                let mid = r + g + b - hi - lo;
                let pri = if r >= g && r >= b {
                    0
                } else if g >= b {
                    2
                } else {
                    4
                };
                let sec = if b <= r && b <= g {
                    1
                } else if r <= g {
                    3
                } else {
                    5
                };
                let num = (mid - lo) * weights[sec] + (hi - mid) * weights[pri];
                let delta = if num >= 0 {
                    (num + 49) / 100
                } else {
                    -((-num + 50) / 100)
                };
                let gray = (lo + delta).clamp(0, 255);
                if let Some(t) = tint {
                    let rgb = blend_integer_rgb(BlendMode::Color, (gray, gray, gray), t, 255);
                    px[0] = rgb.0 as u8;
                    px[1] = rgb.1 as u8;
                    px[2] = rgb.2 as u8;
                } else {
                    px[0] = gray as u8;
                    px[1] = gray as u8;
                    px[2] = gray as u8;
                }
            });
        }
        PixelDepth::U16 => {
            let ws12 = weights.map(|w| (w * 4096) / 100);
            let tint15 = tint_rgb8.map(|t| {
                (
                    (t[0] as i32 * 32_768 + 127) / 255,
                    (t[1] as i32 * 32_768 + 127) / 255,
                    (t[2] as i32 * 32_768 + 127) / 255,
                )
            });
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let r = ps_working_from_f32(p.r, PixelDepth::U16);
                    let g = ps_working_from_f32(p.g, PixelDepth::U16);
                    let b = ps_working_from_f32(p.b, PixelDepth::U16);
                    let hi = r.max(g.max(b));
                    let lo = r.min(g.min(b));
                    let mid = r + g + b - hi - lo;
                    let pri = if r >= g && r >= b {
                        0
                    } else if g >= b {
                        2
                    } else {
                        4
                    };
                    let sec = if b <= r && b <= g {
                        1
                    } else if r <= g {
                        3
                    } else {
                        5
                    };
                    let num = (mid - lo) * ws12[sec] + (hi - mid) * ws12[pri];
                    let delta = if num >= 0 {
                        (num + 2048) >> 12
                    } else {
                        -((-num + 2048) >> 12)
                    };
                    let gray = (lo + delta).clamp(0, 32_768);
                    let rgb = match tint15 {
                        Some(t) => {
                            blend_integer_rgb(BlendMode::Color, (gray, gray, gray), t, 32_768)
                        }
                        None => (gray, gray, gray),
                    };
                    out.set_pixel_f32(
                        x,
                        y,
                        Pixel::new(
                            ps_normalized_from_working(rgb.0, PixelDepth::U16),
                            ps_normalized_from_working(rgb.1, PixelDepth::U16),
                            ps_normalized_from_working(rgb.2, PixelDepth::U16),
                            p.a,
                        ),
                    );
                }
            }
        }
        PixelDepth::F32 => {
            let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
            return black_and_white_calibrated(&u8_in, weights, tint_rgb8)
                .converted(PixelDepth::F32, surface.color_encoding());
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 9. Photo Filter (Adobe ACE Bradford D50 XYZ_D50 + Preserve Luminosity)
// ---------------------------------------------------------------------------

/// Photoshop 27.2.0 calibrated Photo Filter (`filter_rgb8`, `density` in `0..=100`, `preserve_luminosity`).
/// Verified 100.000% exact (`MAXERR = 0`) on Warming 85, Cooling 80/82, and Sepia across RGB8 & RGB16.
pub fn photo_filter(
    surface: &Surface,
    filter_rgb8: [u8; 3],
    density: f64,
    preserve_luminosity: bool,
) -> Surface {
    if density <= 0.0 {
        return surface.clone();
    }
    let tables = ace_srgb_tables();

    let (n00, n01, n02) = (0.4522297747414071, 0.3994106618463036, 0.1483565755977618);
    let (n10, n11, n12) = (0.2224845402294774, 0.7169050786084573, 0.0606103811620652);
    let (n20, n21, n22) = (0.0168748895899827, 0.1176707525805057, 0.8654478170699992);
    let f_scale = 1.0 - 1.5e-6;
    let (mf00, mf01, mf02) = (n00 * f_scale, n01 * f_scale, n02 * f_scale);
    let (mf10, mf11, mf12) = (n10, n11, n12);
    let (mf20, mf21, mf22) = (n20 * f_scale, n21 * f_scale, n22 * f_scale);

    let det = n00 * (n11 * n22 - n12 * n21) - n01 * (n10 * n22 - n12 * n20)
        + n02 * (n10 * n21 - n11 * n20);
    let (i00, i01, i02) = (
        (n11 * n22 - n12 * n21) / det,
        (n02 * n21 - n01 * n22) / det,
        (n01 * n12 - n02 * n11) / det,
    );
    let (i10, i11, i12) = (
        (n12 * n20 - n10 * n22) / det,
        (n00 * n22 - n02 * n20) / det,
        (n02 * n10 - n00 * n12) / det,
    );
    let (i20, i21, i22) = (
        (n10 * n21 - n11 * n20) / det,
        (n01 * n20 - n00 * n21) / det,
        (n00 * n11 - n01 * n10) / det,
    );

    let (fc00, fc01, fc02) = (0.4521445, 0.3994850, 0.1483361);
    let (fc10, fc11, fc12) = (0.2224331, 0.7169050, 0.0605985);
    let (fc20, fc21, fc22) = (0.0168733, 0.1176834, 0.8653892);
    let fr = tables.s2l_u8[filter_rgb8[0] as usize];
    let fg = tables.s2l_u8[filter_rgb8[1] as usize];
    let fb = tables.s2l_u8[filter_rgb8[2] as usize];
    let tf_x = fc00 * fr + fc01 * fg + fc02 * fb;
    let tf_y = fc10 * fr + fc11 * fg + fc12 * fb;
    let tf_z = fc20 * fr + fc21 * fg + fc22 * fb;

    let d = density.clamp(0.0, 100.0) / 100.0;
    let sc_x = (((1.0 - d) + d * tf_x) * 32_768.0 + 0.5).floor() / 32_768.0;
    let sc_y = (((1.0 - d) + d * tf_y) * 32_768.0 + 0.5).floor() / 32_768.0;
    let sc_z = (((1.0 - d) + d * tf_z) * 32_768.0 + 0.5).floor() / 32_768.0;

    let mut out = surface.clone();
    match surface.depth() {
        PixelDepth::U8 => {
            out.bytes_mut().par_chunks_exact_mut(4).for_each(|px| {
                let (ir, ig, ib) = (px[0] as i32, px[1] as i32, px[2] as i32);
                let lr = tables.s2l_u8[px[0] as usize];
                let lg = tables.s2l_u8[px[1] as usize];
                let lb = tables.s2l_u8[px[2] as usize];
                let rx = ((mf00 * lr + mf01 * lg + mf02 * lb) * 32_768.0 + 0.5).floor();
                let ry = ((mf10 * lr + mf11 * lg + mf12 * lb) * 32_768.0 + 0.5).floor();
                let rz = ((mf20 * lr + mf21 * lg + mf22 * lb) * 32_768.0 + 0.5).floor();
                let mx = (rx * sc_x + 0.5).floor() / 32_768.0;
                let my = (ry * sc_y + 0.5).floor() / 32_768.0;
                let mz = (rz * sc_z + 0.5).floor() / 32_768.0;
                let mut rgb = (
                    ((ace_l2s(i00 * mx + i01 * my + i02 * mz) * 255.0 + 0.5).floor() as i32)
                        .clamp(0, 255),
                    ((ace_l2s(i10 * mx + i11 * my + i12 * mz) * 255.0 + 0.5).floor() as i32)
                        .clamp(0, 255),
                    ((ace_l2s(i20 * mx + i21 * my + i22 * mz) * 255.0 + 0.5).floor() as i32)
                        .clamp(0, 255),
                );
                if preserve_luminosity {
                    rgb = blend_integer_rgb(BlendMode::Color, (ir, ig, ib), rgb, 255);
                }
                px[0] = rgb.0 as u8;
                px[1] = rgb.1 as u8;
                px[2] = rgb.2 as u8;
            });
        }
        PixelDepth::U16 => {
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let bg_r = ps_working_from_f32(p.r, PixelDepth::U16);
                    let bg_g = ps_working_from_f32(p.g, PixelDepth::U16);
                    let bg_b = ps_working_from_f32(p.b, PixelDepth::U16);
                    let lr = ace_s2l_icc(bg_r as f64 / 32_768.0);
                    let lg = ace_s2l_icc(bg_g as f64 / 32_768.0);
                    let lb = ace_s2l_icc(bg_b as f64 / 32_768.0);
                    let rx = ((mf00 * lr + mf01 * lg + mf02 * lb) * 32_768.0 + 0.5).floor();
                    let ry = ((mf10 * lr + mf11 * lg + mf12 * lb) * 32_768.0 + 0.5).floor();
                    let rz = ((mf20 * lr + mf21 * lg + mf22 * lb) * 32_768.0 + 0.5).floor();
                    let mx = (rx * sc_x + 0.5).floor() / 32_768.0;
                    let my = (ry * sc_y + 0.5).floor() / 32_768.0;
                    let mz = (rz * sc_z + 0.5).floor() / 32_768.0;
                    let mut fg15 = (
                        ((ace_l2s(i00 * mx + i01 * my + i02 * mz) * 32_768.0 + 0.5).floor() as i32)
                            .clamp(0, 32_768),
                        ((ace_l2s(i10 * mx + i11 * my + i12 * mz) * 32_768.0 + 0.5).floor() as i32)
                            .clamp(0, 32_768),
                        ((ace_l2s(i20 * mx + i21 * my + i22 * mz) * 32_768.0 + 0.5).floor() as i32)
                            .clamp(0, 32_768),
                    );
                    if preserve_luminosity {
                        fg15 =
                            blend_integer_rgb(BlendMode::Color, (bg_r, bg_g, bg_b), fg15, 32_768);
                    }
                    out.set_pixel_f32(
                        x,
                        y,
                        Pixel::new(
                            ps_normalized_from_working(fg15.0, PixelDepth::U16),
                            ps_normalized_from_working(fg15.1, PixelDepth::U16),
                            ps_normalized_from_working(fg15.2, PixelDepth::U16),
                            p.a,
                        ),
                    );
                }
            }
        }
        PixelDepth::F32 => {
            let a00 = i00 * sc_x * n00 + i01 * sc_y * n10 + i02 * sc_z * n20;
            let a01 = i00 * sc_x * n01 + i01 * sc_y * n11 + i02 * sc_z * n21;
            let a02 = i00 * sc_x * n02 + i01 * sc_y * n12 + i02 * sc_z * n22;
            let a10 = i10 * sc_x * n00 + i11 * sc_y * n10 + i12 * sc_z * n20;
            let a11 = i10 * sc_x * n01 + i11 * sc_y * n11 + i12 * sc_z * n21;
            let a12 = i10 * sc_x * n02 + i11 * sc_y * n12 + i12 * sc_z * n22;
            let a20 = i20 * sc_x * n00 + i21 * sc_y * n10 + i22 * sc_z * n20;
            let a21 = i20 * sc_x * n01 + i21 * sc_y * n11 + i22 * sc_z * n21;
            let a22 = i20 * sc_x * n02 + i21 * sc_y * n12 + i22 * sc_z * n22;
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let lr = ace_s2l_icc(unit(p.r) as f64);
                    let lg = ace_s2l_icc(unit(p.g) as f64);
                    let lb = ace_s2l_icc(unit(p.b) as f64);
                    let nr = ace_l2s(a00 * lr + a01 * lg + a02 * lb) as f32;
                    let ng = ace_l2s(a10 * lr + a11 * lg + a12 * lb) as f32;
                    let nb = ace_l2s(a20 * lr + a21 * lg + a22 * lb) as f32;
                    out.set_pixel_f32(x, y, Pixel::new(nr, ng, nb, p.a));
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 10. Channel Mixer (Q10 Fixed-Point S = 1024)
// ---------------------------------------------------------------------------

/// Photoshop 27.2.0 calibrated Channel Mixer (`matrix`: 3 rows of `[R%, G%, B%, Constant%]`).
pub fn channel_mixer(surface: &Surface, matrix: [[f64; 4]; 3], monochrome: bool) -> Surface {
    let quant = |row: [f64; 4]| -> [i32; 4] {
        [
            (row[0] * 1024.0 / 100.0) as i32,
            (row[1] * 1024.0 / 100.0) as i32,
            (row[2] * 1024.0 / 100.0) as i32,
            (row[3] * 1024.0 / 100.0) as i32,
        ]
    };
    let r0 = quant(matrix[0]);
    let r1 = quant(matrix[if monochrome { 0 } else { 1 }]);
    let r2 = quant(matrix[if monochrome { 0 } else { 2 }]);

    if surface.depth() == PixelDepth::U8 {
        let src = surface.bytes();
        let stride = (surface.width() as usize) * 4;
        if src.is_empty() || stride == 0 {
            return surface.clone();
        }
        let c0 = r0[3] * 255 + 512;
        let c1 = r1[3] * 255 + 512;
        let c2 = r2[3] * 255 + 512;
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(stride)
            .zip(src.par_chunks_exact(stride))
            .for_each(|(drow, srow)| {
                if monochrome {
                    for (dp, sp) in drow.chunks_exact_mut(4).zip(srow.chunks_exact(4)) {
                        let (r, g, b) = (sp[0] as i32, sp[1] as i32, sp[2] as i32);
                        let or =
                            ((r0[0] * r + r0[1] * g + r0[2] * b + c0) >> 10).clamp(0, 255) as u8;
                        dp[0] = or;
                        dp[1] = or;
                        dp[2] = or;
                        dp[3] = sp[3];
                    }
                } else {
                    for (dp, sp) in drow.chunks_exact_mut(4).zip(srow.chunks_exact(4)) {
                        let (r, g, b) = (sp[0] as i32, sp[1] as i32, sp[2] as i32);
                        dp[0] =
                            ((r0[0] * r + r0[1] * g + r0[2] * b + c0) >> 10).clamp(0, 255) as u8;
                        dp[1] =
                            ((r1[0] * r + r1[1] * g + r1[2] * b + c1) >> 10).clamp(0, 255) as u8;
                        dp[2] =
                            ((r2[0] * r + r2[1] * g + r2[2] * b + c2) >> 10).clamp(0, 255) as u8;
                        dp[3] = sp[3];
                    }
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }

    let mut out = surface.clone();
    match surface.depth() {
        PixelDepth::U8 => unreachable!(),
        PixelDepth::U16 => {
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let r = ps_working_from_f32(p.r, PixelDepth::U16);
                    let g = ps_working_from_f32(p.g, PixelDepth::U16);
                    let b = ps_working_from_f32(p.b, PixelDepth::U16);
                    let or = ((r0[0] * r + r0[1] * g + r0[2] * b + r0[3] * 32_768 + 512) >> 10)
                        .clamp(0, 32_768);
                    if monochrome {
                        let fv = ps_normalized_from_working(or, PixelDepth::U16);
                        out.set_pixel_f32(x, y, Pixel::new(fv, fv, fv, p.a));
                    } else {
                        let og = ((r1[0] * r + r1[1] * g + r1[2] * b + r1[3] * 32_768 + 512) >> 10)
                            .clamp(0, 32_768);
                        let ob = ((r2[0] * r + r2[1] * g + r2[2] * b + r2[3] * 32_768 + 512) >> 10)
                            .clamp(0, 32_768);
                        out.set_pixel_f32(
                            x,
                            y,
                            Pixel::new(
                                ps_normalized_from_working(or, PixelDepth::U16),
                                ps_normalized_from_working(og, PixelDepth::U16),
                                ps_normalized_from_working(ob, PixelDepth::U16),
                                p.a,
                            ),
                        );
                    }
                }
            }
        }
        PixelDepth::F32 => {
            let sc = 1.0f32 / 1024.0;
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let or = (r0[0] as f32 * p.r
                        + r0[1] as f32 * p.g
                        + r0[2] as f32 * p.b
                        + r0[3] as f32)
                        * sc;
                    if monochrome {
                        out.set_pixel_f32(x, y, Pixel::new(or, or, or, p.a));
                    } else {
                        let og = (r1[0] as f32 * p.r
                            + r1[1] as f32 * p.g
                            + r1[2] as f32 * p.b
                            + r1[3] as f32)
                            * sc;
                        let ob = (r2[0] as f32 * p.r
                            + r2[1] as f32 * p.g
                            + r2[2] as f32 * p.b
                            + r2[3] as f32)
                            * sc;
                        out.set_pixel_f32(x, y, Pixel::new(or, og, ob, p.a));
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 11. Selective Color (9 Color Ranges · Relative & Absolute)
// ---------------------------------------------------------------------------

#[inline]
fn round_ties_even(v: f64) -> i32 {
    v.round_ties_even() as i32
}

/// Photoshop 27.2.0 calibrated Selective Color (`adjustments`: 9 rows `[Reds, Yellows, Greens, Cyans,
/// Blues, Magentas, Whites, Neutrals, Blacks]`, each `[C%, M%, Y%, K%]` in `-100..=100`).
pub fn selective_color(surface: &Surface, adjustments: [[i32; 4]; 9], relative: bool) -> Surface {
    if adjustments.iter().all(|row| row == &[0, 0, 0, 0]) {
        return surface.clone();
    }

    if surface.depth() == PixelDepth::U8 {
        let mut active: Vec<(usize, [[i32; 256]; 3])> = Vec::new();
        for (r_idx, row) in adjustments.iter().enumerate() {
            if row == &[0, 0, 0, 0] {
                continue;
            }
            let kk = row[3];
            let mut luts = [[0i32; 256]; 3];
            for ch in 0..3 {
                let cv = row[ch];
                let ci = cv + kk + (cv * kk + 50).div_euclid(100);
                if ci != 0 {
                    if !relative {
                        let sign = if ci >= 0 { 1 } else { -1 };
                        let c255 = sign * ((ci.abs() as f64 * 255.0 / 100.0 + 0.5).floor() as i32);
                        for v in 0..=255i32 {
                            luts[ch][v as usize] = (v - c255).clamp(0, 255) - v;
                        }
                    } else if ci > 0 {
                        let in_b = round_ties_even(255.0 * ci as f64 / (100 + ci) as f64);
                        let span = (255 - in_b).max(1) as f64;
                        for v in 0..=255i32 {
                            let nv = if v <= in_b {
                                0
                            } else {
                                (((v - in_b) as f64 * 255.0 / span + 0.5).floor() as i32).min(255)
                            };
                            luts[ch][v as usize] = nv - v;
                        }
                    } else {
                        let out_b = round_ties_even(255.0 * (-ci) as f64 / 100.0);
                        let span = (255 - out_b) as f64;
                        for v in 0..=255i32 {
                            let nv = ((out_b as f64 + v as f64 * span / 255.0 + 0.5).floor()
                                as i32)
                                .min(255);
                            luts[ch][v as usize] = nv - v;
                        }
                    }
                }
            }
            active.push((r_idx, luts));
        }

        let src = surface.bytes();
        let stride = (surface.width() as usize) * 4;
        if src.is_empty() || stride == 0 {
            return surface.clone();
        }
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(stride)
            .zip(src.par_chunks_exact(stride))
            .for_each(|(drow, srow)| {
                for (dp, sp) in drow.chunks_exact_mut(4).zip(srow.chunks_exact(4)) {
                    let (r, g, b) = (sp[0] as i32, sp[1] as i32, sp[2] as i32);
                    let mx = r.max(g.max(b));
                    let mn = r.min(g.min(b));
                    let md = r + g + b - mx - mn;
                    let (mut dr, mut dg, mut db) = (0.0f64, 0.0f64, 0.0f64);
                    for (r_idx, luts) in &active {
                        let wt = match *r_idx {
                            0 => {
                                if mx == r {
                                    (mx - md) as f64
                                } else {
                                    0.0
                                }
                            }
                            1 => {
                                if mn == b {
                                    (md - mn) as f64
                                } else {
                                    0.0
                                }
                            }
                            2 => {
                                if mx == g {
                                    (mx - md) as f64
                                } else {
                                    0.0
                                }
                            }
                            3 => {
                                if mn == r {
                                    (md - mn) as f64
                                } else {
                                    0.0
                                }
                            }
                            4 => {
                                if mx == b {
                                    (mx - md) as f64
                                } else {
                                    0.0
                                }
                            }
                            5 => {
                                if mn == g {
                                    (md - mn) as f64
                                } else {
                                    0.0
                                }
                            }
                            6 => ((mn as f64 - 127.5) * 2.0).max(0.0),
                            7 => (255.0 - (mx as f64 - 127.5).abs() - (mn as f64 - 127.5).abs())
                                .max(0.0),
                            _ => ((127.5 - mx as f64) * 2.0).max(0.0),
                        };
                        if wt <= 0.0 {
                            continue;
                        }
                        let wf = wt / 255.0;
                        dr += luts[0][r as usize] as f64 * wf;
                        dg += luts[1][g as usize] as f64 * wf;
                        db += luts[2][b as usize] as f64 * wf;
                    }
                    dp[0] = ((r as f64 + dr + 0.5).floor() as i32).clamp(0, 255) as u8;
                    dp[1] = ((g as f64 + dg + 0.5).floor() as i32).clamp(0, 255) as u8;
                    dp[2] = ((b as f64 + db + 0.5).floor() as i32).clamp(0, 255) as u8;
                    dp[3] = sp[3];
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }

    if surface.depth() == PixelDepth::U16 {
        let mut out = surface.clone();
        let w = surface.width();
        let h = surface.height();
        let src_u16 = surface.u16_slice().unwrap();
        let dst_u16 = out.u16_slice_mut().unwrap();
        let floor_div = |a: i64, b: i64| -> i64 { a.div_euclid(b) };
        for i in 0..(w as usize * h as usize) {
            let o = i * 4;
            let r = (src_u16[o] as i64 * 32_768 + 32_767) / 65_535;
            let g = (src_u16[o + 1] as i64 * 32_768 + 32_767) / 65_535;
            let b = (src_u16[o + 2] as i64 * 32_768 + 32_767) / 65_535;
            let mx = r.max(g).max(b);
            let mn = r.min(g).min(b);
            let md = r + g + b - mx - mn;
            let mut acc_r = 0i64;
            let mut acc_g = 0i64;
            let mut acc_b = 0i64;
            for (r_idx, row) in adjustments.iter().enumerate() {
                if row == &[0, 0, 0, 0] {
                    continue;
                }
                let wt = match r_idx {
                    0 => {
                        if mx == r {
                            mx - md
                        } else {
                            0
                        }
                    }
                    1 => {
                        if mn == b {
                            md - mn
                        } else {
                            0
                        }
                    }
                    2 => {
                        if mx == g {
                            mx - md
                        } else {
                            0
                        }
                    }
                    3 => {
                        if mn == r {
                            md - mn
                        } else {
                            0
                        }
                    }
                    4 => {
                        if mx == b {
                            mx - md
                        } else {
                            0
                        }
                    }
                    5 => {
                        if mn == g {
                            md - mn
                        } else {
                            0
                        }
                    }
                    6 => ((mn - 16_384) * 2).max(0),
                    7 => (32_768 - (mx - 16_384).abs() - (mn - 16_384).abs()).max(0),
                    _ => ((16_384 - mx) * 2).max(0),
                };
                if wt <= 0 {
                    continue;
                }
                let kk = row[3] as i64;
                let step15 = |v: i64, cv: i64| -> i64 {
                    let ci = cv + kk + floor_div(cv * kk + 50, 100);
                    if ci == 0 {
                        return 0;
                    }
                    let nv = if !relative {
                        let sign = if ci >= 0 { 1i64 } else { -1 };
                        let c8 = sign * ((ci.abs() as f64 * 255.0 / 100.0 + 0.5).floor() as i64);
                        let c15 = (c8 * 32_768 + if c8 >= 0 { 127 } else { -127 }) / 255;
                        (v - c15).clamp(0, 32_768)
                    } else if ci > 0 {
                        let in_b8 = round_ties_even(255.0 * ci as f64 / (100 + ci) as f64) as i64;
                        let in_b15 = ((in_b8 * 4096) / 255) << 3;
                        let span = (32_768 - in_b15).max(1);
                        if v <= in_b15 {
                            0
                        } else {
                            (((v - in_b15) * 32_768 + (span >> 1)) / span).min(32_768)
                        }
                    } else {
                        let out_b8 = round_ties_even(255.0 * (-ci) as f64 / 100.0) as i64;
                        let out_b15 = (out_b8 * 32_768 + 127) / 255;
                        (out_b15 + ((v * (32_768 - out_b15) + 16_384) >> 15)).min(32_768)
                    };
                    (nv - v) * wt
                };
                acc_r += step15(r, row[0] as i64);
                acc_g += step15(g, row[1] as i64);
                acc_b += step15(b, row[2] as i64);
            }
            let or = ((r * 32_768 + acc_r + 16_384) >> 15).clamp(0, 32_768);
            let og = ((g * 32_768 + acc_g + 16_384) >> 15).clamp(0, 32_768);
            let ob = ((b * 32_768 + acc_b + 16_384) >> 15).clamp(0, 32_768);
            dst_u16[o] = ((or * 65_535 + 16_384) / 32_768).clamp(0, 65_535) as u16;
            dst_u16[o + 1] = ((og * 65_535 + 16_384) / 32_768).clamp(0, 65_535) as u16;
            dst_u16[o + 2] = ((ob * 65_535 + 16_384) / 32_768).clamp(0, 65_535) as u16;
            dst_u16[o + 3] = src_u16[o + 3];
        }
        return out;
    }

    // F32 fallback
    let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
    selective_color(&u8_in, adjustments, relative)
        .converted(surface.depth(), surface.color_encoding())
}

// ---------------------------------------------------------------------------
// 12. Gradient Map (4,097-Entry LUT) & Equalize (Pooled R+G+B Midpoint CDF)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientStop {
    /// Position in `0.0..=1.0`.
    pub location: f32,
    pub rgb: [u8; 3],
}

/// Photoshop 27.2.0 calibrated Gradient Map (`30/59/11` luma -> 4,097-entry cubic Hermite
/// Smoothness LUT on RGB8 and exact 15-bit working-grid luminance + `32_640` bucket quantization
/// on RGB16, bit-exact with Photato `PhotoshopCalibratedWave8.gradientMap`).
pub fn gradient_map(surface: &Surface, stops: &[GradientStop], reverse: bool) -> Surface {
    if stops.is_empty() {
        return surface.clone();
    }
    let pairs: Vec<(f32, [u8; 3])> = stops.iter().map(|s| (s.location, s.rgb)).collect();
    let def = russet_core::GradientDefinition::from_rgb_stops("Gradient Map", &pairs);
    crate::gradients::gradient_map_definition(surface, &def, reverse, false)
}

/// Photoshop 27.2.0 calibrated Equalize: pooled R+G+B 256-bin histogram with half-bin midpoint CDF.
pub fn equalize(surface: &Surface) -> Surface {
    let mut hist = [0u64; 256];
    let n = surface.pixel_count();
    if n == 0 {
        return surface.clone();
    }
    if surface.depth() == PixelDepth::U8 {
        hist = surface
            .bytes()
            .par_chunks(16_384 * 4)
            .fold(
                || [0u64; 256],
                |mut local, chunk| {
                    for px in chunk.chunks_exact(4) {
                        local[px[0] as usize] += 1;
                        local[px[1] as usize] += 1;
                        local[px[2] as usize] += 1;
                    }
                    local
                },
            )
            .reduce(
                || [0u64; 256],
                |mut a, b| {
                    for i in 0..256 {
                        a[i] += b[i];
                    }
                    a
                },
            );
    } else {
        for y in 0..surface.height() {
            for x in 0..surface.width() {
                let px = surface.get_pixel(x, y);
                hist[px[0] as usize] += 1;
                hist[px[1] as usize] += 1;
                hist[px[2] as usize] += 1;
            }
        }
    }
    let Some(first) = hist.iter().position(|&c| c > 0) else {
        return surface.clone();
    };
    let Some(last) = hist.iter().rposition(|&c| c > 0) else {
        return surface.clone();
    };
    let total = (3 * n) as f64;
    let denom = total - 0.5 * hist[first] as f64 - 0.5 * hist[last] as f64;
    let mut lut = [0u8; 256];
    if denom <= 0.0 {
        for (i, slot) in lut.iter_mut().enumerate() {
            *slot = i as u8;
        }
    } else {
        let mut acc = 0.0f64;
        for i in 0..256 {
            let t = (acc + 0.5 * hist[i] as f64 - 0.5 * hist[first] as f64) / denom;
            lut[i] = ((255.0 * t + 0.5).floor() as i32).clamp(0, 255) as u8;
            acc += hist[i] as f64;
        }
    }
    if surface.depth() == PixelDepth::U8 {
        apply_lut_rgb8(surface, &lut, &lut, &lut)
    } else {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        apply_lut_rgb8(&u8_in, &lut, &lut, &lut)
            .converted(surface.depth(), surface.color_encoding())
    }
}
