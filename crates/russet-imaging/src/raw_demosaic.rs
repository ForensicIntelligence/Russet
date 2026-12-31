//! Clean-room Linear 32-bit Float RAW Sensor Demosaicing (Bayer RCD + Fujifilm X-Trans)
//! with Chromatic Highlight Recovery.
//!
//! Operates directly in linear 32-bit float (`PixelDepth::F32`, `ColorEncoding::LinearSRgb`)
//! so downstream DNG Camera Profiles (`.dcp`), Lens Optics (`.lcp`), and Camera Raw tone stages
//! preserve full 14-to-16-bit sensor headroom identically on macOS, Windows, and Linux.

use std::sync::OnceLock;

use rayon::prelude::*;
use russet_core::{ColorEncoding, Pixel, PixelDepth, Surface};

type GpuDemosaicHook = fn(&RawSensorPlane) -> Option<Surface>;
static GPU_DEMOSAIC_HOOK: OnceLock<GpuDemosaicHook> = OnceLock::new();

/// Registers an optional GPU compute backend (e.g. Apple Silicon Metal via `russet-gpu`) for
/// transparent Bayer RCD demosaicing across all callers (`russet-io`, `russet-ui-core`, CLI).
pub fn register_gpu_demosaic_hook(hook: GpuDemosaicHook) {
    let _ = GPU_DEMOSAIC_HOOK.set(hook);
}

/// Color Filter Array (CFA) layout for a raw sensor mosaic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CfaPattern {
    /// 2x2 Bayer: R G / G B
    Rggb,
    /// 2x2 Bayer: B G / G R
    Bggr,
    /// 2x2 Bayer: G R / B G
    Grbg,
    /// 2x2 Bayer: G B / R G
    Gbrg,
    /// 6x6 Fujifilm X-Trans CFA (`0 = R`, `1 = G`, `2 = B` in row-major 6x6 layout).
    XTrans([u8; 36]),
}

impl CfaPattern {
    /// Standard Fujifilm X-Trans 6x6 mosaic (X-T / X-Pro / X-H series).
    pub const FUJI_XTRANS_DEFAULT: Self = Self::XTrans([
        1, 2, 0, 1, 0, 2, // row 0: G B R G R B
        0, 1, 1, 2, 1, 1, // row 1: R G G B G G
        2, 1, 1, 0, 1, 1, // row 2: B G G R G G
        1, 0, 2, 1, 2, 0, // row 3: G R B G B R
        2, 1, 1, 0, 1, 1, // row 4: B G G R G G
        0, 1, 1, 2, 1, 1, // row 5: R G G B G G
    ]);

    /// Returns channel index (`0 = R`, `1 = G`, `2 = B`) at sensor pixel `(x, y)`.
    #[inline(always)]
    pub fn color_at(&self, x: usize, y: usize) -> usize {
        match self {
            Self::Rggb => match (y & 1, x & 1) {
                (0, 0) => 0,
                (1, 1) => 2,
                _ => 1,
            },
            Self::Bggr => match (y & 1, x & 1) {
                (0, 0) => 2,
                (1, 1) => 0,
                _ => 1,
            },
            Self::Grbg => match (y & 1, x & 1) {
                (0, 1) => 0,
                (1, 0) => 2,
                _ => 1,
            },
            Self::Gbrg => match (y & 1, x & 1) {
                (0, 1) => 2,
                (1, 0) => 0,
                _ => 1,
            },
            Self::XTrans(grid) => grid[(y % 6) * 6 + (x % 6)] as usize,
        }
    }
}

/// Raw linear single-channel mosaic plane prior to demosaicing.
#[derive(Debug, Clone)]
pub struct RawSensorPlane {
    pub width: u32,
    pub height: u32,
    pub cfa: CfaPattern,
    /// Per-CFA-phase black levels `[R, G1, G2, B]` in native sensor units.
    pub black_level: [f32; 4],
    /// Per-CFA-phase white/saturation levels `[R, G1, G2, B]` in native sensor units.
    pub white_level: [f32; 4],
    /// As-shot or user White Balance multipliers `[R, G, B]` (typically normalized with `G = 1.0`).
    pub wb_multipliers: [f32; 3],
    /// Row-major single-channel sensor samples (`width * height`).
    pub data: Vec<f32>,
}

impl RawSensorPlane {
    /// Normalizes raw samples to linear `[0.0..]` with black-level subtraction, white-level scaling,
    /// and WB multipliers, returning `(normalized_cfa, clipped_mask)`.
    fn normalize_and_wb(&self) -> (Vec<f32>, Vec<bool>) {
        let w = self.width as usize;
        let h = self.height as usize;
        let n = w * h;
        let mut norm = vec![0.0f32; n];
        let mut clipped = vec![false; n];
        let wb_norm_min = self.wb_multipliers[0]
            .min(self.wb_multipliers[1])
            .min(self.wb_multipliers[2])
            .max(1e-5);
        let wb = [
            self.wb_multipliers[0] / wb_norm_min,
            self.wb_multipliers[1] / wb_norm_min,
            self.wb_multipliers[2] / wb_norm_min,
        ];

        norm.par_chunks_mut(w)
            .zip(clipped.par_chunks_mut(w))
            .enumerate()
            .for_each(|(y, (row_n, row_c))| {
                let base = y * w;
                for x in 0..w {
                    let ch = self.cfa.color_at(x, y);
                    let phase = match ch {
                        0 => 0,
                        1 => {
                            if (y & 1) == 0 {
                                1
                            } else {
                                2
                            }
                        }
                        _ => 3,
                    };
                    let bl = self.black_level[phase];
                    let wl = self.white_level[phase].max(bl + 1.0);
                    let raw = self.data[base + x];
                    let lin = ((raw - bl) / (wl - bl)).max(0.0);
                    row_c[x] = lin >= 0.985;
                    row_n[x] = lin * wb[ch];
                }
            });
        (norm, clipped)
    }
}

/// Chromatic Highlight Reconstruction: when 1 or 2 channels clip at sensor saturation while
/// another channel remains unclipped, restores neutral highlight headroom instead of magenta cast.
fn reconstruct_highlights(rgb: &mut [[f32; 3]], clipped: &[bool], w: usize, h: usize) {
    let n = w * h;
    for i in 0..n {
        if !clipped[i] {
            continue;
        }
        let px = rgb[i];
        let max_c = px[0].max(px[1]).max(px[2]);
        let min_c = px[0].min(px[1]).min(px[2]);
        if max_c > 0.98 {
            // Smoothly desaturate clipped highlight peaks toward peak luminance (prevents pink highlights)
            let blend = ((max_c - 0.98) / 0.35).clamp(0.0, 1.0);
            let lum = (px[0] * 0.2126 + px[1] * 0.7152 + px[2] * 0.0722).max(min_c);
            let target = lum.max(max_c * 0.96);
            rgb[i] = [
                px[0] * (1.0 - blend) + target * blend,
                px[1] * (1.0 - blend) + target * blend,
                px[2] * (1.0 - blend) + target * blend,
            ];
        }
    }
}

#[inline(always)]
fn sample_clamped(buf: &[f32], w: usize, h: usize, x: isize, y: isize) -> f32 {
    let cx = x.clamp(0, w as isize - 1) as usize;
    let cy = y.clamp(0, h as isize - 1) as usize;
    buf[cy * w + cx]
}

/// Clean-room **RCD (Ratio Corrected Demosaicing)** for 2x2 Bayer mosaics in linear 32-bit float.
///
/// Produces high-acutance, low-zipper linear `F32` RGBA surfaces with chromatic highlight recovery.
pub fn demosaic_rcd_f32(plane: &RawSensorPlane) -> Surface {
    let w = plane.width as usize;
    let h = plane.height as usize;
    if w == 0 || h == 0 || plane.data.len() < w * h {
        return Surface::filled_pixel(
            1,
            1,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
            Pixel::new(0.0, 0.0, 0.0, 1.0),
        );
    }
    if matches!(plane.cfa, CfaPattern::XTrans(_)) {
        return demosaic_xtrans_f32(plane);
    }
    if let Some(hook) = GPU_DEMOSAIC_HOOK.get() {
        if let Some(gpu_surf) = hook(plane) {
            return gpu_surf;
        }
    }
    demosaic_rcd_f32_cpu(plane)
}

/// Pure CPU (`rayon`) reference Bayer RCD demosaicing in linear 32-bit float.
pub fn demosaic_rcd_f32_cpu(plane: &RawSensorPlane) -> Surface {
    let w = plane.width as usize;
    let h = plane.height as usize;
    if w == 0 || h == 0 || plane.data.len() < w * h {
        return Surface::filled_pixel(
            1,
            1,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
            Pixel::new(0.0, 0.0, 0.0, 1.0),
        );
    }

    let (cfa, clipped) = plane.normalize_and_wb();
    let eps = 1e-5f32;

    // Step 1: Directional Ratio-Corrected Green interpolation at R/B sites.
    let mut green = cfa.clone();
    green.par_chunks_mut(w).enumerate().for_each(|(y, row_g)| {
        let yi = y as isize;
        for (x, dst_g) in row_g.iter_mut().enumerate() {
            if plane.cfa.color_at(x, y) == 1 {
                continue;
            }
            let xi = x as isize;
            let c0 = sample_clamped(&cfa, w, h, xi, yi);
            let gn = sample_clamped(&cfa, w, h, xi, yi - 1);
            let gs = sample_clamped(&cfa, w, h, xi, yi + 1);
            let gw = sample_clamped(&cfa, w, h, xi - 1, yi);
            let ge = sample_clamped(&cfa, w, h, xi + 1, yi);

            let cn = sample_clamped(&cfa, w, h, xi, yi - 2);
            let cs = sample_clamped(&cfa, w, h, xi, yi + 2);
            let cw = sample_clamped(&cfa, w, h, xi - 2, yi);
            let ce = sample_clamped(&cfa, w, h, xi + 2, yi);

            // Second-order directional gradients (RCD vertical & horizontal edge energy)
            let v_grad = (gn - gs).abs()
                + (2.0 * c0 - cn - cs).abs()
                + 0.5
                    * ((sample_clamped(&cfa, w, h, xi, yi - 3) - gn).abs()
                        + (sample_clamped(&cfa, w, h, xi, yi + 3) - gs).abs());
            let h_grad = (gw - ge).abs()
                + (2.0 * c0 - cw - ce).abs()
                + 0.5
                    * ((sample_clamped(&cfa, w, h, xi - 3, yi) - gw).abs()
                        + (sample_clamped(&cfa, w, h, xi + 3, yi) - ge).abs());

            // Ratio-corrected directional estimates
            let v_est = 0.5 * (gn + gs) + 0.25 * (2.0 * c0 - cn - cs);
            let h_est = 0.5 * (gw + ge) + 0.25 * (2.0 * c0 - cw - ce);

            let wv = 1.0 / (v_grad * v_grad + eps);
            let wh = 1.0 / (h_grad * h_grad + eps);
            let est = (wv * v_est + wh * h_est) / (wv + wh);
            // Clamp against local green neighborhood to prevent ringing on high-contrast edges
            let g_min = gn.min(gs).min(gw).min(ge);
            let g_max = gn.max(gs).max(gw).max(ge);
            *dst_g = est.clamp(g_min * 0.85, g_max * 1.15).max(0.0);
        }
    });

    // Step 2: Color-difference (R - G) and (B - G) interpolation at all sites.
    let mut rgb = vec![[0.0f32; 3]; w * h];
    rgb.par_chunks_mut(w).enumerate().for_each(|(y, row_rgb)| {
        let yi = y as isize;
        for (x, px) in row_rgb.iter_mut().enumerate() {
            let xi = x as isize;
            let ch = plane.cfa.color_at(x, y);
            let g0 = green[y * w + x];
            let diff = |dx: isize, dy: isize| -> f32 {
                sample_clamped(&cfa, w, h, xi + dx, yi + dy)
                    - sample_clamped(&green, w, h, xi + dx, yi + dy)
            };

            match ch {
                0 => {
                    // Red site: R known, G interpolated, B from 4 diagonal neighbors via (B - G)
                    let r = cfa[y * w + x];
                    let d_nw = diff(-1, -1);
                    let d_ne = diff(1, -1);
                    let d_sw = diff(-1, 1);
                    let d_se = diff(1, 1);
                    let w_p = 1.0 / ((d_nw - d_se).powi(2) + eps);
                    let w_q = 1.0 / ((d_ne - d_sw).powi(2) + eps);
                    let b_diff =
                        (w_p * 0.5 * (d_nw + d_se) + w_q * 0.5 * (d_ne + d_sw)) / (w_p + w_q);
                    *px = [r, g0, (g0 + b_diff).max(0.0)];
                }
                2 => {
                    // Blue site: B known, G interpolated, R from 4 diagonal neighbors via (R - G)
                    let b = cfa[y * w + x];
                    let d_nw = diff(-1, -1);
                    let d_ne = diff(1, -1);
                    let d_sw = diff(-1, 1);
                    let d_se = diff(1, 1);
                    let w_p = 1.0 / ((d_nw - d_se).powi(2) + eps);
                    let w_q = 1.0 / ((d_ne - d_sw).powi(2) + eps);
                    let r_diff =
                        (w_p * 0.5 * (d_nw + d_se) + w_q * 0.5 * (d_ne + d_sw)) / (w_p + w_q);
                    *px = [(g0 + r_diff).max(0.0), g0, b];
                }
                _ => {
                    // Green site: determine whether horizontal neighbors are R or B
                    let horiz_ch = plane.cfa.color_at(x.wrapping_add(1).min(w - 1), y);
                    let h_diff = 0.5 * (diff(-1, 0) + diff(1, 0));
                    let v_diff = 0.5 * (diff(0, -1) + diff(0, 1));
                    let (r, b) = if horiz_ch == 0 {
                        ((g0 + h_diff).max(0.0), (g0 + v_diff).max(0.0))
                    } else {
                        ((g0 + v_diff).max(0.0), (g0 + h_diff).max(0.0))
                    };
                    *px = [r, g0, b];
                }
            }
        }
    });

    reconstruct_highlights(&mut rgb, &clipped, w, h);
    pack_rgb_f32_surface(w as u32, h as u32, &rgb)
}

/// Clean-room directional **Fujifilm X-Trans (6x6)** demosaicing in linear 32-bit float.
pub fn demosaic_xtrans_f32(plane: &RawSensorPlane) -> Surface {
    let w = plane.width as usize;
    let h = plane.height as usize;
    if w == 0 || h == 0 || plane.data.len() < w * h {
        return Surface::filled_pixel(
            1,
            1,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
            Pixel::new(0.0, 0.0, 0.0, 1.0),
        );
    }
    let (cfa, clipped) = plane.normalize_and_wb();
    let eps = 1e-5f32;

    // Step 1: 4-direction gradient-weighted Green interpolation at non-green X-Trans sites.
    let mut green = cfa.clone();
    green.par_chunks_mut(w).enumerate().for_each(|(y, row_g)| {
        let yi = y as isize;
        for (x, dst_g) in row_g.iter_mut().enumerate() {
            if plane.cfa.color_at(x, y) == 1 {
                continue;
            }
            let xi = x as isize;
            let dirs: [(isize, isize); 4] = [(1, 0), (0, 1), (1, 1), (1, -1)];
            let mut sum_w = 0.0f32;
            let mut sum_g = 0.0f32;
            for (dx, dy) in dirs {
                let mut vals = [0.0f32; 2];
                let mut count = 0usize;
                for sign in [-1isize, 1isize] {
                    for dist in 1..=2isize {
                        let nx = (xi + dx * sign * dist).clamp(0, w as isize - 1) as usize;
                        let ny = (yi + dy * sign * dist).clamp(0, h as isize - 1) as usize;
                        if plane.cfa.color_at(nx, ny) == 1 {
                            vals[count] = cfa[ny * w + nx];
                            count += 1;
                            break;
                        }
                    }
                }
                if count == 2 {
                    let grad = (vals[0] - vals[1]).abs();
                    let wt = 1.0 / (grad * grad + eps);
                    sum_w += wt;
                    sum_g += wt * 0.5 * (vals[0] + vals[1]);
                } else if count == 1 {
                    sum_w += 0.25;
                    sum_g += 0.25 * vals[0];
                }
            }
            if sum_w > 0.0 {
                *dst_g = (sum_g / sum_w).max(0.0);
            }
        }
    });

    // Step 2: Color-difference (R - G) and (B - G) inverse-distance interpolation within 5x5 window.
    let mut rgb = vec![[0.0f32; 3]; w * h];
    rgb.par_chunks_mut(w).enumerate().for_each(|(y, row_rgb)| {
        let yi = y as isize;
        for (x, px) in row_rgb.iter_mut().enumerate() {
            let xi = x as isize;
            let g0 = green[y * w + x];
            let ch = plane.cfa.color_at(x, y);
            let (mut r_sum, mut r_w) = (0.0f32, 0.0f32);
            let (mut b_sum, mut b_w) = (0.0f32, 0.0f32);
            for dy in -2..=2isize {
                let ny = (yi + dy).clamp(0, h as isize - 1) as usize;
                for dx in -2..=2isize {
                    let nx = (xi + dx).clamp(0, w as isize - 1) as usize;
                    let nch = plane.cfa.color_at(nx, ny);
                    if nch == 1 {
                        continue;
                    }
                    let d2 = (dx * dx + dy * dy).max(1) as f32;
                    let wt = 1.0 / d2;
                    let cd = cfa[ny * w + nx] - green[ny * w + nx];
                    if nch == 0 {
                        r_sum += wt * cd;
                        r_w += wt;
                    } else {
                        b_sum += wt * cd;
                        b_w += wt;
                    }
                }
            }
            let r = if ch == 0 {
                cfa[y * w + x]
            } else if r_w > 0.0 {
                (g0 + r_sum / r_w).max(0.0)
            } else {
                g0
            };
            let b = if ch == 2 {
                cfa[y * w + x]
            } else if b_w > 0.0 {
                (g0 + b_sum / b_w).max(0.0)
            } else {
                g0
            };
            *px = [r, g0, b];
        }
    });

    reconstruct_highlights(&mut rgb, &clipped, w, h);
    pack_rgb_f32_surface(w as u32, h as u32, &rgb)
}

fn pack_rgb_f32_surface(w: u32, h: u32, rgb: &[[f32; 3]]) -> Surface {
    let mut floats = Vec::with_capacity(rgb.len() * 4);
    for px in rgb {
        floats.push(px[0]);
        floats.push(px[1]);
        floats.push(px[2]);
        floats.push(1.0);
    }
    Surface::from_rgba32f(w, h, floats, ColorEncoding::LinearRgb).unwrap_or_else(|_| {
        Surface::filled_pixel(
            w,
            h,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
            Pixel::new(0.0, 0.0, 0.0, 1.0),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_mosaic(w: u32, h: u32, cfa: CfaPattern, target_rgb: [f32; 3]) -> RawSensorPlane {
        let mut data = vec![0.0f32; (w * h) as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let ch = cfa.color_at(x, y);
                data[y * w as usize + x] = 512.0 + target_rgb[ch] * (16383.0 - 512.0);
            }
        }
        RawSensorPlane {
            width: w,
            height: h,
            cfa,
            black_level: [512.0; 4],
            white_level: [16383.0; 4],
            wb_multipliers: [1.0, 1.0, 1.0],
            data,
        }
    }

    #[test]
    fn rcd_bayer_and_xtrans_recover_exact_linear_color() {
        let target = [0.62f32, 0.41, 0.28];
        for cfa in [
            CfaPattern::Rggb,
            CfaPattern::Bggr,
            CfaPattern::FUJI_XTRANS_DEFAULT,
        ] {
            let plane = synthetic_mosaic(24, 24, cfa, target);
            let surf = demosaic_rcd_f32(&plane);
            assert_eq!(surf.depth(), PixelDepth::F32);
            let px = surf.get_pixel_f32(12, 12);
            assert!(
                (px.r - target[0]).abs() < 1e-3,
                "R mismatch for {cfa:?}: {px:?}"
            );
            assert!(
                (px.g - target[1]).abs() < 1e-3,
                "G mismatch for {cfa:?}: {px:?}"
            );
            assert!(
                (px.b - target[2]).abs() < 1e-3,
                "B mismatch for {cfa:?}: {px:?}"
            );
        }
    }
}
