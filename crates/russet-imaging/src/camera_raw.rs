//! Complete Camera Raw Filter / Develop Pipeline ported from Photato Build 1089 (`CameraRawEngine.swift`).
//!
//! Includes all 9 development stages:
//! White Balance (Temperature/Tint), Exposure, Contrast, Highlights, Shadows, Whites, Blacks,
//! Texture, Clarity, Dehaze, Vibrance, Saturation, Parametric 4-zone Tone Curve,
//! 8-band HSL Color Mixer, 4-wheel Color Grading, Detail Sharpening & Noise Reduction,
//! Post-Crop Vignetting, and Film Grain.

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};

#[derive(Debug, Clone, Copy, Default)]
pub struct ColorGradeWheel {
    pub hue: f32, // 0..=360
    pub sat: f32, // 0..=100
    pub lum: f32, // -100..=100
}

#[derive(Debug, Clone)]
pub struct CameraRawParams {
    pub temperature: f32,
    pub tint: f32,
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    pub texture: f32,
    pub clarity: f32,
    pub dehaze: f32,
    pub vibrance: f32,
    pub saturation: f32,
    pub curve_shadows: f32,
    pub curve_darks: f32,
    pub curve_lights: f32,
    pub curve_highlights: f32,
    pub hsl_hue: [f32; 8],
    pub hsl_sat: [f32; 8],
    pub hsl_lum: [f32; 8],
    pub grade_shadows: ColorGradeWheel,
    pub grade_midtones: ColorGradeWheel,
    pub grade_highlights: ColorGradeWheel,
    pub grade_global: ColorGradeWheel,
    pub grade_blending: f32,
    pub grade_balance: f32,
    pub sharpening: f32,
    pub noise_reduction: f32,
    pub vignette_amount: f32,
    pub vignette_midpoint: f32,
    pub grain_amount: f32,
    pub grain_size: f32,
    pub grain_roughness: f32,
    pub seed: u32,
}

impl Default for CameraRawParams {
    fn default() -> Self {
        Self {
            temperature: 0.0,
            tint: 0.0,
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            texture: 0.0,
            clarity: 0.0,
            dehaze: 0.0,
            vibrance: 0.0,
            saturation: 0.0,
            curve_shadows: 0.0,
            curve_darks: 0.0,
            curve_lights: 0.0,
            curve_highlights: 0.0,
            hsl_hue: [0.0; 8],
            hsl_sat: [0.0; 8],
            hsl_lum: [0.0; 8],
            grade_shadows: ColorGradeWheel::default(),
            grade_midtones: ColorGradeWheel::default(),
            grade_highlights: ColorGradeWheel::default(),
            grade_global: ColorGradeWheel::default(),
            grade_blending: 50.0,
            grade_balance: 0.0,
            sharpening: 0.0,
            noise_reduction: 0.0,
            vignette_amount: 0.0,
            vignette_midpoint: 50.0,
            grain_amount: 0.0,
            grain_size: 25.0,
            grain_roughness: 50.0,
            seed: 1,
        }
    }
}

#[inline]
fn srgb_to_lin(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn lin_to_srgb(c: f32) -> f32 {
    let v = c.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// Exact sRGB (D65) linear -> ProPhoto RGB (ROMM RGB D50, Bradford chromatic adaptation).
#[inline]
fn srgb_to_prophoto_lin(c: [f32; 3]) -> [f32; 3] {
    let r = srgb_to_lin(c[0].clamp(0.0, 1.0));
    let g = srgb_to_lin(c[1].clamp(0.0, 1.0));
    let b = srgb_to_lin(c[2].clamp(0.0, 1.0));
    [
        (0.529317 * r + 0.330092 * g + 0.140588 * b).max(0.0),
        (0.098368 * r + 0.873465 * g + 0.028169 * b).max(0.0),
        (0.016879 * r + 0.117663 * g + 0.865457 * b).max(0.0),
    ]
}

/// Exact ProPhoto RGB (ROMM RGB D50) linear -> sRGB (D65) gamma-encoded.
#[inline]
fn prophoto_lin_to_srgb(pp: [f32; 3]) -> [f32; 3] {
    let r = 2.034193 * pp[0] - 0.727420 * pp[1] - 0.306766 * pp[2];
    let g = -0.228811 * pp[0] + 1.231729 * pp[1] - 0.002922 * pp[2];
    let b = -0.008565 * pp[0] - 0.153273 * pp[1] + 1.161839 * pp[2];
    [lin_to_srgb(r), lin_to_srgb(g), lin_to_srgb(b)]
}

/// ProPhoto RGB luminance weights (ROMM RGB D50 Y row).
#[inline]
fn prophoto_luma(pp: [f32; 3]) -> f32 {
    0.288_040_2 * pp[0] + 0.711_874_1 * pp[1] + 0.000_085_7 * pp[2]
}

/// Fast separable Gaussian blur on a single-channel f32 plane (used for Melissa-ProPhoto Dehaze).
fn blur_f32_plane(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if sigma <= 0.05 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let rad = (sigma * 2.5).ceil().max(1.0) as usize;
    let mut k = vec![0.0f32; rad * 2 + 1];
    let inv2s2 = 0.5 / (sigma * sigma);
    let mut sum = 0.0f32;
    for (i, slot) in k.iter_mut().enumerate() {
        let d = i as f32 - rad as f32;
        let v = (-d * d * inv2s2).exp();
        *slot = v;
        sum += v;
    }
    for v in &mut k {
        *v /= sum;
    }
    let mut tmp = vec![0.0f32; w * h];
    tmp.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let base = y * w;
            for (x, dst) in row.iter_mut().enumerate() {
                let mut acc = 0.0f32;
                for (ki, &kv) in k.iter().enumerate() {
                    let sx =
                        (x as isize + ki as isize - rad as isize).clamp(0, w as isize - 1) as usize;
                    acc += src[base + sx] * kv;
                }
                *dst = acc;
            }
        });
    let mut out = vec![0.0f32; w * h];
    out.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, dst) in row.iter_mut().enumerate() {
                let mut acc = 0.0f32;
                for (ki, &kv) in k.iter().enumerate() {
                    let sy =
                        (y as isize + ki as isize - rad as isize).clamp(0, h as isize - 1) as usize;
                    acc += tmp[sy * w + x] * kv;
                }
                *dst = acc;
            }
        });
    out
}

#[inline]
fn luma(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

#[inline]
fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn rgb_to_hsv(c: [f32; 3]) -> [f32; 3] {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    let d = mx - mn;
    let h = if d <= 1e-6 {
        0.0
    } else if (mx - c[0]).abs() < 1e-6 {
        60.0 * (((c[1] - c[2]) / d).rem_euclid(6.0))
    } else if (mx - c[1]).abs() < 1e-6 {
        60.0 * ((c[2] - c[0]) / d + 2.0)
    } else {
        60.0 * ((c[0] - c[1]) / d + 4.0)
    };
    [h, if mx > 1e-6 { d / mx } else { 0.0 }, mx]
}

#[inline]
fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let hh = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (hh.rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match hh as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}

pub fn develop_camera_raw(surface: &Surface, s: &CameraRawParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return develop_camera_raw(&u8_in, s).converted(surface.depth(), surface.color_encoding());
    }

    let mut work = surface.clone();

    // Precompute Melissa-ProPhoto dark-channel blur only when Dehaze != 0
    let dehaze_dc: Option<Vec<f32>> = if s.dehaze != 0.0 {
        let sb = surface.bytes();
        let mut dc = vec![0.0f32; w * h];
        dc.par_chunks_exact_mut(w).enumerate().for_each(|(y, row)| {
            let base = y * w * 4;
            for (x, dst) in row.iter_mut().enumerate() {
                let o = base + x * 4;
                let pp = srgb_to_prophoto_lin([
                    sb[o] as f32 / 255.0,
                    sb[o + 1] as f32 / 255.0,
                    sb[o + 2] as f32 / 255.0,
                ]);
                let mn = pp[0].min(pp[1]).min(pp[2]).max(0.0).powf(0.45);
                *dst = mn;
            }
        });
        let sigma = (w.max(h) as f32 * 0.095).clamp(4.0, 24.0);
        Some(blur_f32_plane(&dc, w, h, sigma))
    } else {
        None
    };

    // ProPhoto RGB White Balance diagonal gains (calibrated to live PS 27.2.0 ACR)
    let has_wb = s.temperature != 0.0 || s.tint != 0.0;
    let temp_n = s.temperature / 100.0;
    let tint_n = s.tint / 100.0;
    let mut wb_gains = if temp_n >= 0.0 {
        [
            1.0 + 2.48 * temp_n,
            1.0 + 1.99 * temp_n,
            (1.0 + 0.17 * temp_n).max(0.2),
        ]
    } else {
        [
            (1.0 + 0.25 * temp_n).max(0.2),
            1.0 - 0.90 * temp_n,
            1.0 - 2.40 * temp_n,
        ]
    };
    if tint_n >= 0.0 {
        wb_gains[0] *= 1.0 + 0.376 * tint_n;
        wb_gains[1] *= (1.0 + 0.009 * tint_n).max(0.2);
        wb_gains[2] *= 1.0 + 0.719 * tint_n;
    } else {
        wb_gains[0] *= (1.0 + 0.30 * tint_n).max(0.2);
        wb_gains[1] *= 1.0 - 0.65 * tint_n;
        wb_gains[2] *= (1.0 + 0.35 * tint_n).max(0.2);
    }

    let has_melissa = s.dehaze != 0.0
        || s.whites != 0.0
        || s.blacks != 0.0
        || s.highlights != 0.0
        || s.shadows != 0.0
        || s.contrast != 0.0;
    let needs_prophoto = has_wb
        || s.exposure != 0.0
        || has_melissa
        || s.saturation != 0.0
        || s.vibrance != 0.0
        || s.vignette_amount != 0.0;

    let splits = [0.0f32, 0.25, 0.5, 0.75, 1.0];
    let amounts = [
        s.curve_shadows,
        s.curve_darks,
        s.curve_lights,
        s.curve_highlights,
    ];
    let has_curve = amounts.iter().any(|&a| a != 0.0);
    let mut curve_lut = [0.0f32; 1024];
    for (i, slot) in curve_lut.iter_mut().enumerate() {
        let x = i as f32 / 1023.0;
        let mut v = x;
        for j in 0..4 {
            let ctr = (splits[j] + splits[j + 1]) * 0.5;
            let wd = (splits[j + 1] - splits[j]).max(0.1);
            let d = (x - ctr) / wd;
            v += amounts[j] / 100.0 * 0.25 * (-d * d * 2.0).exp() * x * (1.0 - x) * 4.0;
        }
        *slot = v.clamp(0.0, 1.0);
    }
    for i in 1..1024 {
        curve_lut[i] = curve_lut[i].max(curve_lut[i - 1]);
    }

    let has_hsl = s.hsl_hue.iter().any(|&v| v != 0.0)
        || s.hsl_sat.iter().any(|&v| v != 0.0)
        || s.hsl_lum.iter().any(|&v| v != 0.0);
    let centers: [f32; 9] = [0.0, 30.0, 60.0, 120.0, 180.0, 240.0, 270.0, 300.0, 360.0];
    let wheels = [
        s.grade_shadows,
        s.grade_midtones,
        s.grade_highlights,
        s.grade_global,
    ];
    let has_grading = wheels.iter().any(|wh| wh.sat != 0.0 || wh.lum != 0.0);
    let tints: [[f32; 3]; 4] = wheels.map(|wh| {
        let c = hsv_to_rgb(wh.hue, 1.0, 1.0);
        let l = luma(c);
        let k = wh.sat / 100.0 * 0.3;
        [(c[0] - l) * k, (c[1] - l) * k, (c[2] - l) * k]
    });
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let vig_r0 = (s.vignette_midpoint / 50.0) * 0.3981;
    let vig_r1 = 1.3763f32;
    let dc_ref = dehaze_dc.as_deref();

    if needs_prophoto || has_curve || has_hsl || has_grading {
        let wb = work.bytes_mut();
        wb.par_chunks_exact_mut(w * 4)
            .enumerate()
            .for_each(|(y, row)| {
                let ey = (y as f32 + 0.5 - cy) / cy.max(1.0);
                let row_idx = y * w;
                for x in 0..w {
                    let o = x * 4;
                    if row[o + 3] == 0 {
                        continue;
                    }
                    let mut c = [
                        row[o] as f32 / 255.0,
                        row[o + 1] as f32 / 255.0,
                        row[o + 2] as f32 / 255.0,
                    ];

                    if needs_prophoto {
                        let mut pp = srgb_to_prophoto_lin(c);

                        // 1. White Balance in linear ProPhoto RGB + smooth highlight shoulder
                        if has_wb {
                            for k in 0..3 {
                                let v = pp[k] * wb_gains[k];
                                pp[k] = if v <= 0.42 {
                                    v
                                } else {
                                    0.42 + 0.58 * (1.0 - (-(v - 0.42) / 0.64).exp())
                                };
                            }
                        }

                        // 2. Exposure in Melissa ProPhoto power space (anchored at 0 & 1 for +EV and -EV)
                        if s.exposure != 0.0 {
                            let g = 0.547f32;
                            let inv_g = 1.0 / g;
                            if s.exposure > 0.0 {
                                let k = 2.0f32.powf(s.exposure * 0.8475);
                                let lin_k = 2.0f32.powf(s.exposure * 0.5085);
                                for ch in &mut pp {
                                    let m = ch.max(0.0).powf(g);
                                    let denom = 1.0 + (k - 1.0) * m.clamp(0.0, 1.0).powf(1.6642);
                                    let rat = ((k * m) / denom).clamp(0.0, 1.0);
                                    let lb = (m * lin_k).min(1.0);
                                    let out_m = (rat * 0.9038 + lb * 0.0962).clamp(0.0, 1.0);
                                    *ch = out_m.powf(inv_g);
                                }
                            } else {
                                let k = 2.0f32.powf(-s.exposure * 0.8340);
                                for ch in &mut pp {
                                    let m = ch.max(0.0).powf(g);
                                    let mb = m.clamp(0.0, 1.0).powf(2.3552);
                                    let out_m = (m / (k - (k - 1.0) * mb)).clamp(0.0, 1.0);
                                    *ch = out_m.powf(inv_g);
                                }
                            }
                        }

                        // 3. Tone controls + Dehaze in Melissa ProPhoto RGB (gamma 0.45)
                        if has_melissa {
                            let mut m = [
                                pp[0].max(0.0).powf(0.45),
                                pp[1].max(0.0).powf(0.45),
                                pp[2].max(0.0).powf(0.45),
                            ];
                            if s.dehaze != 0.0 {
                                let dh = s.dehaze / 45.0;
                                let dcv = dc_ref.map(|v| v[row_idx + x]).unwrap_or(0.0);
                                if dh > 0.0 {
                                    let sc = 1.0 + 0.025 * dh;
                                    let g_d = 1.0 + 0.115 * dh;
                                    for ch in &mut m {
                                        *ch = ((*ch - 0.0132 * dh - 0.0731 * dh * dcv) * sc)
                                            .clamp(0.0, 1.0)
                                            .powf(g_d);
                                    }
                                    let lum = prophoto_luma(m);
                                    let sk = 1.0 + 0.1728 * dh;
                                    for ch in &mut m {
                                        *ch = (lum + (*ch - lum) * sk).clamp(0.0, 1.0);
                                    }
                                } else {
                                    let kh = -dh;
                                    let g_d = (1.0 - 0.10 * kh).max(0.5);
                                    for ch in &mut m {
                                        *ch = (*ch + (0.04 + 0.06 * dcv) * kh)
                                            .clamp(0.0, 1.0)
                                            .powf(g_d);
                                    }
                                    let lum = prophoto_luma(m);
                                    let sk = (1.0 - 0.15 * kh).max(0.2);
                                    for ch in &mut m {
                                        *ch = (lum + (*ch - lum) * sk).clamp(0.0, 1.0);
                                    }
                                }
                            }
                            if s.whites != 0.0 {
                                let wn = s.whites / 40.0;
                                for ch in &mut m {
                                    let w_hi = ((*ch - 0.1642) / (1.0 - 0.1642))
                                        .clamp(0.0, 1.0)
                                        .powf(0.9244);
                                    *ch = (*ch + 0.1038 * wn * w_hi).clamp(0.0, 1.0);
                                }
                            }
                            if s.blacks != 0.0 {
                                let bn = s.blacks / 40.0;
                                for ch in &mut m {
                                    *ch = (*ch
                                        + 0.0489 * bn * (1.0 - *ch).clamp(0.0, 1.0).powf(1.0963))
                                    .clamp(0.0, 1.0);
                                }
                            }
                            if s.highlights != 0.0 {
                                let hn = s.highlights / 60.0;
                                let lum = prophoto_luma(m);
                                let w_hi = ((lum - 0.1879) / (1.0 - 0.1879))
                                    .clamp(0.0, 1.0)
                                    .powf(0.8943);
                                for ch in &mut m {
                                    *ch = (*ch + 0.0988 * hn * w_hi * (0.3 + 0.7 * *ch))
                                        .clamp(0.0, 1.0);
                                }
                            }
                            if s.shadows != 0.0 {
                                let sn = s.shadows / 60.0;
                                let lum = prophoto_luma(m);
                                let w_sh = (1.0 - (lum / 0.9142).clamp(0.0, 1.0)).powf(1.6774);
                                for ch in &mut m {
                                    *ch = (*ch + 0.0917 * sn * w_sh * (1.0 - 0.5 * *ch))
                                        .clamp(0.0, 1.0);
                                }
                            }
                            if s.contrast != 0.0 {
                                let cn = s.contrast / 50.0;
                                for ch in &mut m {
                                    let t = *ch;
                                    *ch = (t + 0.256 * cn * (t - 0.5691) * t * (1.0 - t) * 4.0)
                                        .clamp(0.0, 1.0);
                                }
                            }
                            let inv_m = 1.0 / 0.45;
                            pp = [m[0].powf(inv_m), m[1].powf(inv_m), m[2].powf(inv_m)];
                        }

                        // 4. Saturation & Skin-Protected Vibrance in ProPhoto RGB
                        if s.saturation != 0.0 {
                            let sn = s.saturation / 40.0;
                            let g = 0.666f32;
                            let inv_g = 1.0 / g;
                            let m = [
                                pp[0].max(0.0).powf(g),
                                pp[1].max(0.0).powf(g),
                                pp[2].max(0.0).powf(g),
                            ];
                            let lum = prophoto_luma(m);
                            let k = (1.0 + 0.3764 * sn).max(0.0);
                            for ch in 0..3 {
                                let v = (lum + (m[ch] - lum) * k).max(0.0).powf(inv_g);
                                pp[ch] = if v <= 0.93 {
                                    v
                                } else {
                                    0.93 + 0.07 * (1.0 - (-(v - 0.93) / 0.35).exp())
                                };
                            }
                        }
                        if s.vibrance != 0.0 {
                            let vn = s.vibrance / 60.0;
                            let g = 0.655f32;
                            let inv_g = 1.0 / g;
                            let m = [
                                pp[0].max(0.0).powf(g),
                                pp[1].max(0.0).powf(g),
                                pp[2].max(0.0).powf(g),
                            ];
                            let mx = m[0].max(m[1]).max(m[2]);
                            let mn = m[0].min(m[1]).min(m[2]);
                            let sat = if mx > 1e-6 { (mx - mn) / mx } else { 0.0 };
                            let lum = prophoto_luma(m);
                            let skin = ((m[0] - m[2]) / (mx + 1e-5)).clamp(0.0, 1.0);
                            let cool = ((m[2] - m[0]) / (mx + 1e-5)).clamp(0.0, 1.0);
                            let boost = (1.0
                                + vn * (0.4125 + 0.3995 * cool)
                                    * (1.0 - sat).max(0.0).powf(0.535)
                                    * (1.0 - skin * 0.6438))
                                .max(0.0);
                            let lum_adj = lum * (1.0 - 0.08 * vn * sat);
                            for ch in 0..3 {
                                pp[ch] = (lum_adj + (m[ch] - lum) * boost).max(0.0).powf(inv_g);
                            }
                        }

                        // 5. Post-Crop Vignette in linear ProPhoto RGB
                        if s.vignette_amount != 0.0 {
                            let ex = (x as f32 + 0.5 - cx) / cx.max(1.0);
                            let rad = ex.hypot(ey);
                            let t = ((rad - vig_r0) / (vig_r1 - vig_r0).max(0.05)).clamp(0.0, 1.0);
                            let ramp = (t * t * (3.0 - 2.0 * t)).powf(1.7734);
                            let gain = 2.0f32.powf((s.vignette_amount / 50.0) * 3.0476 * ramp);
                            for ch in &mut pp {
                                *ch *= gain;
                            }
                        }

                        c = prophoto_lin_to_srgb(pp);
                    }

                    if has_curve {
                        for ch in &mut c {
                            let idx = (ch.clamp(0.0, 1.0) * 1023.0).round() as usize;
                            *ch = curve_lut[idx];
                        }
                    }
                    if has_hsl {
                        let hsv = rgb_to_hsv(c);
                        let mut j = 7usize;
                        for band in 0..8 {
                            if hsv[0] < centers[band + 1] {
                                j = band;
                                break;
                            }
                        }
                        let k = (j + 1) % 8;
                        let t = (hsv[0] - centers[j]) / (centers[j + 1] - centers[j]);
                        let dh = s.hsl_hue[j] * (1.0 - t) + s.hsl_hue[k] * t;
                        let ds = s.hsl_sat[j] * (1.0 - t) + s.hsl_sat[k] * t;
                        let dl = s.hsl_lum[j] * (1.0 - t) + s.hsl_lum[k] * t;
                        let mut adj = hsv_to_rgb(
                            hsv[0] + dh / 100.0 * 30.0,
                            (hsv[1] * (1.0 + ds / 100.0)).clamp(0.0, 1.0),
                            hsv[2],
                        );
                        let l_adj = luma(adj);
                        if l_adj > 1e-6 {
                            let ratio = luma(c) / l_adj;
                            for ch in &mut adj {
                                *ch *= ratio;
                            }
                        }
                        let l_gain = 2.0f32.powf(dl / 100.0 * hsv[1]);
                        for i in 0..3 {
                            c[i] = (adj[i] * l_gain).clamp(0.0, 1.0);
                        }
                    }
                    if has_grading {
                        let l = luma(c).clamp(0.0, 1.0);
                        let blend = 0.15 + s.grade_blending / 100.0 * 0.35;
                        let bal = s.grade_balance / 100.0 * 0.25;
                        let sh = 1.0 - smooth(0.0, 0.5 + bal + blend, l);
                        let hi = smooth(0.5 + bal - blend, 1.0, l);
                        let masks = [sh, (1.0 - sh - hi).max(0.0), hi, 1.0];
                        for j in 0..4 {
                            let g_lum = 2.0f32.powf(masks[j] * wheels[j].lum / 100.0 * 0.6);
                            for k in 0..3 {
                                c[k] = ((c[k] + tints[j][k] * masks[j]) * g_lum).clamp(0.0, 1.0);
                            }
                        }
                    }
                    row[o] = (c[0].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                    row[o + 1] = (c[1].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                    row[o + 2] = (c[2].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                }
            });
    }

    // 6. Local Midtone Clarity & Edge-Bounded Texture
    if s.clarity != 0.0 {
        let cn = s.clarity / 50.0;
        let sigma = (w.max(h) as f32 * 0.11).clamp(6.0, 28.0);
        let blr = crate::filters::gaussian_blur(&work, sigma as f64);
        let bb = blr.bytes();
        let wb = work.bytes_mut();
        let g_c = (1.0 + 0.05 * cn).max(0.6);
        let sat_c = (1.0 - 0.10 * cn).max(0.4);
        wb.par_chunks_exact_mut(4)
            .zip(bb.par_chunks_exact(4))
            .for_each(|(p, b)| {
                let mut rgb = [
                    p[0] as f32 / 255.0,
                    p[1] as f32 / 255.0,
                    p[2] as f32 / 255.0,
                ];
                let lb = 0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2];
                let mw = 1.0 - (2.0 * lb - 1.0).abs() * 0.88;
                for c in 0..3 {
                    let bc = b[c] as f32 / 255.0;
                    rgb[c] = (rgb[c] + (rgb[c] - bc) * (0.24 * cn) * mw)
                        .clamp(0.0, 1.0)
                        .powf(g_c);
                }
                let l = 0.299 * rgb[0] + 0.587 * rgb[1] + 0.114 * rgb[2];
                for c in 0..3 {
                    let v = (l + (rgb[c] - l) * sat_c).clamp(0.0, 1.0);
                    p[c] = (v * 255.0 + 0.5).floor() as u8;
                }
            });
    }
    if s.texture != 0.0 {
        let tn = s.texture / 50.0;
        let blr = crate::filters::gaussian_blur(&work, 4.5);
        let bb = blr.bytes();
        let wb = work.bytes_mut();
        wb.par_chunks_exact_mut(4)
            .zip(bb.par_chunks_exact(4))
            .for_each(|(p, b)| {
                for c in 0..3 {
                    let pc = p[c] as f32 / 255.0;
                    let bc = b[c] as f32 / 255.0;
                    let diff = (pc - bc).clamp(-0.18, 0.18);
                    let v = (pc + diff * (0.28 * tn)).clamp(0.0, 1.0);
                    p[c] = (v * 255.0 + 0.5).floor() as u8;
                }
            });
    }

    // 7. Detail Noise Reduction & Sharpening + Film Grain
    if s.noise_reduction > 0.0 {
        work = crate::filters_detail::reduce_noise(
            &work,
            crate::filters_detail::ReduceNoiseParams {
                strength: (s.noise_reduction / 10.0) as f64,
                preserve_details: 50.0,
                reduce_color_noise: (s.noise_reduction * 0.5) as f64,
                sharpen_details: 0.0,
                remove_jpeg_artifact: false,
            },
        );
    }
    if s.sharpening > 0.0 {
        work = crate::filters::unsharp_mask(&work, s.sharpening as f64 * 1.5, 1.0, 0);
    }
    if s.grain_amount > 0.0 {
        work = crate::modern_adjustments::modern_grain(
            &work,
            s.grain_amount,
            s.grain_size,
            s.grain_roughness,
            s.seed,
        );
    }
    work
}
