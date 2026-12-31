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
#[allow(dead_code)]
fn srgb_to_lin(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
#[allow(dead_code)]
fn lin_to_srgb(c: f32) -> f32 {
    let v = c.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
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
    // 1. Optional Dehaze & Clarity via modern_clarity_dehaze
    let mut work = if s.clarity != 0.0 || s.dehaze != 0.0 {
        crate::modern_adjustments::modern_clarity_dehaze(surface, s.clarity, s.dehaze)
    } else {
        surface.clone()
    };
    // 2. Optional Texture micro-contrast
    if s.texture != 0.0 {
        let blr = crate::filters::gaussian_blur(&work, 2.5);
        let bb = blr.bytes();
        let amt = s.texture / 100.0 * 0.65;
        let wb = work.bytes_mut();
        wb.par_chunks_exact_mut(4)
            .zip(bb.par_chunks_exact(4))
            .for_each(|(p, b)| {
                for c in 0..3 {
                    let v = p[c] as f32 + (p[c] as f32 - b[c] as f32) * amt;
                    p[c] = v.round().clamp(0.0, 255.0) as u8;
                }
            });
    }

    // 3. White balance, Exposure, Light tone, Parametric Curve, 8-band HSL Mixer, 4-wheel Grading, Vignette
    // Calibrated in ProPhoto / linear RGB with smooth filmic highlight shoulder matching live PS 27.2.0 ACR.
    let temp_n = s.temperature / 100.0;
    let tint_n = s.tint / 100.0;
    let mut wb_gains = if temp_n >= 0.0 {
        [1.0 + 3.45 * temp_n, 1.0 + 1.85 * temp_n, (1.0 - 0.25 * temp_n).max(0.2)]
    } else {
        [(1.0 + 0.35 * temp_n).max(0.2), 1.0 - 0.90 * temp_n, 1.0 - 3.20 * temp_n]
    };
    if tint_n >= 0.0 {
        wb_gains[0] *= 1.0 + 0.55 * tint_n;
        wb_gains[1] *= (1.0 - 0.06 * tint_n).max(0.2);
        wb_gains[2] *= 1.0 + 0.90 * tint_n;
    } else {
        wb_gains[0] *= (1.0 + 0.30 * tint_n).max(0.2);
        wb_gains[1] *= 1.0 - 0.85 * tint_n;
        wb_gains[2] *= (1.0 + 0.40 * tint_n).max(0.2);
    }
    let has_light_gains = s.temperature != 0.0 || s.tint != 0.0 || s.exposure != 0.0;
    let has_tone = s.contrast != 0.0
        || s.highlights != 0.0
        || s.shadows != 0.0
        || s.whites != 0.0
        || s.blacks != 0.0;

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
    let has_grading = wheels.iter().any(|w| w.sat != 0.0 || w.lum != 0.0);
    let tints: [[f32; 3]; 4] = wheels.map(|wh| {
        let c = hsv_to_rgb(wh.hue, 1.0, 1.0);
        let l = luma(c);
        let k = wh.sat / 100.0 * 0.3;
        [(c[0] - l) * k, (c[1] - l) * k, (c[2] - l) * k]
    });
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let vig_start = (s.vignette_midpoint / 100.0) * 0.85;

    let wb = work.bytes_mut();
    wb.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let ey = (y as f32 + 0.5 - cy) / cy.max(1.0);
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
                if has_light_gains {
                    // Calibrated Adobe Camera Raw PV5/PV6 ProPhoto-linear Exposure & White Balance
                    // with smooth filmic highlight shoulder & chromatic desaturation roll-off.
                    let sr = srgb_to_lin(c[0].clamp(0.0, 1.0));
                    let sg = srgb_to_lin(c[1].clamp(0.0, 1.0));
                    let sb = srgb_to_lin(c[2].clamp(0.0, 1.0));

                    // Apply calibrated WB gains in sRGB linear first
                    let mut lr = sr * wb_gains[0];
                    let mut lg = sg * wb_gains[1];
                    let mut lb = sb * wb_gains[2];

                    // Transform to ProPhoto linear for Exposure & filmic shoulder
                    let mut pro = [
                        0.529_317 * lr + 0.330_092 * lg + 0.140_588 * lb,
                        0.098_368 * lr + 0.873_465 * lg + 0.028_169 * lb,
                        0.016_879 * lr + 0.117_663 * lg + 0.865_457 * lb,
                    ];
                    if s.exposure != 0.0 {
                        if s.exposure > 0.0 {
                            let ev_gain = 2.0f32.powf(s.exposure * 1.10);
                            for ch in &mut pro {
                                let v = *ch * ev_gain;
                                *ch = if v <= 0.48 {
                                    v
                                } else {
                                    0.48 + 0.52 * (1.0 - (-(v - 0.48) / 0.66).exp())
                                };
                            }
                        } else {
                            let ev_gain = 2.0f32.powf(s.exposure * 1.18);
                            let toe = 1.0 + (-s.exposure).min(2.0) * 0.06;
                            for ch in &mut pro {
                                *ch = (*ch * ev_gain).max(0.0).powf(toe);
                            }
                        }
                    } else {
                        for ch in &mut pro {
                            if *ch > 0.48 {
                                *ch = 0.48 + 0.52 * (1.0 - (-(*ch - 0.48) / 0.62).exp());
                            }
                        }
                    }

                    // ProPhoto linear back to sRGB linear + symmetric highlight desaturation lift
                    lr = 2.034_193 * pro[0] - 0.727_420 * pro[1] - 0.306_766 * pro[2];
                    lg = -0.228_827 * pro[0] + 1.231_729 * pro[1] - 0.002_922 * pro[2];
                    lb = -0.008_565 * pro[0] - 0.153_273 * pro[1] + 1.161_839 * pro[2];
                    let ex_sum = (lr - 1.0).max(0.0) + (lg - 1.0).max(0.0) + (lb - 1.0).max(0.0);
                    let lift = ex_sum * 0.085;
                    let lin = [lr, lg, lb];
                    for k in 0..3 {
                        let base = lin[k].clamp(0.0, 1.0);
                        c[k] = lin_to_srgb((base + lift * (1.0 - base)).clamp(0.0, 1.0));
                    }
                }
                if has_tone {
                    // 1. Whites: linear highlight gain + symmetric roll-off
                    if s.whites != 0.0 {
                        let k = (1.0 + (s.whites / 100.0) * 0.55).max(0.05);
                        let mut lin = [
                            (c[0].max(0.0) * c[0].max(0.0)) * k,
                            (c[1].max(0.0) * c[1].max(0.0)) * k,
                            (c[2].max(0.0) * c[2].max(0.0)) * k,
                        ];
                        let ex_sum = (lin[0] - 1.0).max(0.0)
                            + (lin[1] - 1.0).max(0.0)
                            + (lin[2] - 1.0).max(0.0);
                        let lift = ex_sum * 0.07;
                        for ch in 0..3 {
                            let base = lin[ch].clamp(0.0, 1.0);
                            lin[ch] = (base + lift * (1.0 - base)).clamp(0.0, 1.0);
                            c[ch] = lin[ch].sqrt();
                        }
                    }
                    // 2. Blacks: per-channel black-point toe shift
                    if s.blacks != 0.0 {
                        let b = (s.blacks / 100.0) * 0.14;
                        for ch in &mut c {
                            *ch = if b < 0.0 {
                                ((*ch + b) / (1.0 + b)).clamp(0.0, 1.0)
                            } else {
                                let inv = 1.0 - *ch;
                                (*ch + b * inv * inv).clamp(0.0, 1.0)
                            };
                        }
                    }
                    // 3. Highlights: soft tone-weighted highlight recovery / boost
                    if s.highlights != 0.0 {
                        let l = (0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]).clamp(0.0, 1.0);
                        let w_hi = ((l - 0.30) / 0.70).clamp(0.0, 1.0).powf(1.2);
                        let delta = (s.highlights / 100.0) * 0.14 * w_hi;
                        for ch in &mut c {
                            *ch = (*ch + delta * (0.3 + 0.7 * *ch)).clamp(0.0, 1.0);
                        }
                    }
                    // 4. Shadows: soft tone-weighted shadow lift / deepen
                    if s.shadows != 0.0 {
                        let l = (0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]).clamp(0.0, 1.0);
                        let w_sh = (1.0 - (l / 0.75).clamp(0.0, 1.0)).powf(1.3);
                        let delta = (s.shadows / 100.0) * 0.14 * w_sh;
                        for ch in &mut c {
                            *ch = (*ch + delta * (1.0 - 0.5 * *ch)).clamp(0.0, 1.0);
                        }
                    }
                    // 5. Contrast: per-channel S-curve pivoted around ACR 0.54 sRGB pivot
                    if s.contrast != 0.0 {
                        let a = (s.contrast / 100.0) * 0.58;
                        for ch in &mut c {
                            let t = *ch;
                            *ch = (t + a * (t - 0.54) * (1.0 - (2.0 * t - 1.0).abs() * 0.55))
                                .clamp(0.0, 1.0);
                        }
                    }
                }
                if s.vibrance != 0.0 || s.saturation != 0.0 {
                    let hsv = rgb_to_hsv(c);
                    let l = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
                    let skin = (1.0 - (hsv[0] - 25.0).abs() / 25.0).max(0.0) * 0.35;
                    let k = (1.0
                        + (s.saturation / 100.0) * 0.65
                        + (s.vibrance / 100.0) * 0.65 * (1.0 - hsv[1] * 0.7) * (1.0 - skin))
                        .max(0.0);
                    for ch in &mut c {
                        *ch = (l + (*ch - l) * k).clamp(0.0, 1.0);
                    }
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
                if s.vignette_amount != 0.0 {
                    let ex = (x as f32 + 0.5 - cx) / cx.max(1.0);
                    let r = ex.hypot(ey) * 0.707_106_77;
                    let ramp = smooth(vig_start, 1.0, r);
                    let gain = 2.0f32.powf(s.vignette_amount / 100.0 * 1.60 * ramp);
                    for ch in &mut c {
                        *ch = (*ch * gain).clamp(0.0, 1.0);
                    }
                }
                row[o] = (c[0].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                row[o + 1] = (c[1].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                row[o + 2] = (c[2].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
            }
        });

    // 4. Detail Noise Reduction & Sharpening + Film Grain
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
