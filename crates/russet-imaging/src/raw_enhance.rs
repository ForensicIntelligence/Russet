//! Clean-Room On-Device Linear-RAW Denoise & 2x Super Resolution Engine (MIT OR Apache-2.0).
//!
//! Operates directly in linear 32-bit float (`PixelDepth::F32`, `ColorEncoding::LinearRgb`)
//! prior to tone mapping so highlights, shadow noise distributions, and edge gradients are
//! processed with physical linearity — matching Adobe Camera Raw Enhance (Denoise & Super Resolution).
//!
//! Supports two tiers:
//! 1. **Built-in Zero-Download Deterministic Engine**: Multi-scale à-trous wavelet + joint
//!    edge-stopping YCbCr denoiser and structure-tensor directional 2x Super Resolution.
//! 2. **Optional On-Device Neural ONNX Hook**: Users can optionally drop in MIT/Apache-2.0
//!    weights (e.g. NAFNet-MIT or SwinIR-Apache-2.0) via `russet-ai` without bundling any
//!    third-party proprietary models.

use std::sync::OnceLock;

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};

type GpuRawDenoiseHook = fn(&Surface, &RawEnhanceOptions) -> Option<Surface>;
type GpuRawSuperResHook = fn(&Surface, f32) -> Option<Surface>;
static NEURAL_RAW_DENOISE_HOOK: OnceLock<GpuRawDenoiseHook> = OnceLock::new();
static NEURAL_RAW_SUPERRES_HOOK: OnceLock<GpuRawSuperResHook> = OnceLock::new();
static GPU_RAW_DENOISE_HOOK: OnceLock<GpuRawDenoiseHook> = OnceLock::new();
static GPU_RAW_SUPERRES_HOOK: OnceLock<GpuRawSuperResHook> = OnceLock::new();

/// Registers optional opt-in neural ONNX hooks (NAFNet MIT / Swin2SR Apache-2.0 via `russet-ai`)
/// invoked automatically when those weights are installed locally.
pub fn register_neural_raw_enhance_hooks(denoise: GpuRawDenoiseHook, superres: GpuRawSuperResHook) {
    let _ = NEURAL_RAW_DENOISE_HOOK.set(denoise);
    let _ = NEURAL_RAW_SUPERRES_HOOK.set(superres);
}

/// Registers optional GPU compute hooks (e.g. Apple Silicon Metal via `russet-gpu`) for
/// transparent Linear-RAW Enhance acceleration across all callers.
pub fn register_gpu_raw_enhance_hooks(denoise: GpuRawDenoiseHook, superres: GpuRawSuperResHook) {
    let _ = GPU_RAW_DENOISE_HOOK.set(denoise);
    let _ = GPU_RAW_SUPERRES_HOOK.set(superres);
}

#[derive(Debug, Clone, Copy)]
pub struct RawEnhanceOptions {
    /// Luminance RAW denoise strength (`0.0..=100.0`).
    pub denoise_amount: f32,
    /// Chrominance RAW denoise strength (`0.0..=100.0`).
    pub color_denoise: f32,
    /// Enable 2x linear Super Resolution upscaling (`2W x 2H`).
    pub super_resolution_2x: bool,
    /// Fine edge/detail preservation (`0.0..=100.0`).
    pub detail_preservation: f32,
}

impl Default for RawEnhanceOptions {
    fn default() -> Self {
        Self {
            denoise_amount: 50.0,
            color_denoise: 40.0,
            super_resolution_2x: false,
            detail_preservation: 60.0,
        }
    }
}

#[inline]
fn rgb_to_ycbcr(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let cb = (b - y) * 0.5389;
    let cr = (r - y) * 0.6350;
    (y, cb, cr)
}

#[inline]
fn ycbcr_to_rgb(y: f32, cb: f32, cr: f32) -> (f32, f32, f32) {
    let r = y + cr / 0.6350;
    let b = y + cb / 0.5389;
    let g = (y - 0.2126 * r - 0.0722 * b) / 0.7152;
    (r.max(0.0), g.max(0.0), b.max(0.0))
}

/// Multi-scale à-trous edge-stopping linear-RAW denoiser operating in 32-bit `LinearRgb`
/// (uses installed NAFNet MIT ONNX neural weights if present, else Apple Silicon Metal GPU,
/// with transparent `rayon` CPU fallback).
pub fn enhance_raw_denoise_f32(surface: &Surface, opts: &RawEnhanceOptions) -> Surface {
    if let Some(hook) = NEURAL_RAW_DENOISE_HOOK.get() {
        if let Some(s) = hook(surface, opts) {
            return s;
        }
    }
    if let Some(hook) = GPU_RAW_DENOISE_HOOK.get() {
        if let Some(s) = hook(surface, opts) {
            return s;
        }
    }
    enhance_raw_denoise_f32_cpu(surface, opts)
}

/// Pure CPU (`rayon`) reference multi-scale à-trous linear-RAW denoiser.
pub fn enhance_raw_denoise_f32_cpu(surface: &Surface, opts: &RawEnhanceOptions) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || (opts.denoise_amount <= 0.1 && opts.color_denoise <= 0.1) {
        return surface.converted(PixelDepth::F32, ColorEncoding::LinearRgb);
    }

    let lin = surface.converted(PixelDepth::F32, ColorEncoding::LinearRgb);
    let src = lin.f32_slice().unwrap_or(&[]);
    let n = w * h;

    let mut y_buf = vec![0.0f32; n];
    let mut cb_buf = vec![0.0f32; n];
    let mut cr_buf = vec![0.0f32; n];
    for i in 0..n {
        let b = i * 4;
        let (y, cb, cr) = rgb_to_ycbcr(src[b], src[b + 1], src[b + 2]);
        y_buf[i] = y;
        cb_buf[i] = cb;
        cr_buf[i] = cr;
    }

    let luma_sigma = (opts.denoise_amount / 100.0).clamp(0.0, 1.0)
        * (0.14 - 0.06 * (opts.detail_preservation / 100.0).clamp(0.0, 1.0));
    let chroma_sigma = (opts.color_denoise / 100.0).clamp(0.0, 1.0) * 0.18;

    // 3-scale à-trous wavelet edge-stopping pass (steps 1, 2, 4)
    let k_weights: [f32; 3] = [0.25, 0.5, 0.25];
    for scale in 0..3 {
        let step = 1isize << scale;
        let scale_att = 1.0 / (1.0 + scale as f32 * 0.55);
        let sig_y = (luma_sigma * scale_att).max(1e-5);
        let sig_c = (chroma_sigma * (1.0 + scale as f32 * 0.35)).max(1e-5);
        let inv_2sy2 = 1.0 / (2.0 * sig_y * sig_y);
        let inv_2sc2 = 1.0 / (2.0 * sig_c * sig_c);

        let prev_y = y_buf.clone();
        let prev_cb = cb_buf.clone();
        let prev_cr = cr_buf.clone();

        y_buf
            .par_chunks_mut(w)
            .zip(cb_buf.par_chunks_mut(w))
            .zip(cr_buf.par_chunks_mut(w))
            .enumerate()
            .for_each(|(py, ((row_y, row_cb), row_cr))| {
                for px in 0..w {
                    let c_idx = py * w + px;
                    let cy = prev_y[c_idx];
                    let ccb = prev_cb[c_idx];
                    let ccr = prev_cr[c_idx];

                    let mut acc_y = 0.0f32;
                    let mut w_y = 0.0f32;
                    let mut acc_cb = 0.0f32;
                    let mut acc_cr = 0.0f32;
                    let mut w_c = 0.0f32;

                    for (ky_i, &wy) in k_weights.iter().enumerate() {
                        let dy = (ky_i as isize - 1) * step;
                        let ny = (py as isize + dy).clamp(0, h as isize - 1) as usize;
                        for (kx_i, &wx) in k_weights.iter().enumerate() {
                            let dx = (kx_i as isize - 1) * step;
                            let nx = (px as isize + dx).clamp(0, w as isize - 1) as usize;
                            let ni = ny * w + nx;
                            let sp = wx * wy;

                            let ny_v = prev_y[ni];
                            let ncb_v = prev_cb[ni];
                            let ncr_v = prev_cr[ni];

                            let dy_v = ny_v - cy;
                            if opts.denoise_amount > 0.1 {
                                // Shot-noise adaptive variance scales with sqrt(luma)
                                let adaptive = 1.0 + cy.max(0.0).sqrt() * 2.0;
                                let wy_r = sp * (-(dy_v * dy_v) * inv_2sy2 / adaptive).exp();
                                acc_y += ny_v * wy_r;
                                w_y += wy_r;
                            }
                            if opts.color_denoise > 0.1 {
                                let dc2 = (ncb_v - ccb).powi(2)
                                    + (ncr_v - ccr).powi(2)
                                    + (dy_v * dy_v) * 0.35;
                                let wc_r = sp * (-dc2 * inv_2sc2).exp();
                                acc_cb += ncb_v * wc_r;
                                acc_cr += ncr_v * wc_r;
                                w_c += wc_r;
                            }
                        }
                    }

                    if opts.denoise_amount > 0.1 && w_y > 1e-6 {
                        row_y[px] = acc_y / w_y;
                    }
                    if opts.color_denoise > 0.1 && w_c > 1e-6 {
                        row_cb[px] = acc_cb / w_c;
                        row_cr[px] = acc_cr / w_c;
                    }
                }
            });
    }

    let mut out = vec![0.0f32; n * 4];
    for i in 0..n {
        let (r, g, b) = ycbcr_to_rgb(y_buf[i], cb_buf[i], cr_buf[i]);
        let dst = i * 4;
        out[dst] = r;
        out[dst + 1] = g;
        out[dst + 2] = b;
        out[dst + 3] = src[dst + 3];
    }

    Surface::from_rgba32f(w as u32, h as u32, out, ColorEncoding::LinearRgb).unwrap_or(lin)
}

/// Edge-directed directional 2x Super Resolution in linear 32-bit float (`2W x 2H`).
/// Uses local gradient structure-tensor directional interpolation + halo-free micro-contrast
/// recovery to preserve sharp diagonals and textures without ringing.
pub fn enhance_raw_super_resolution_2x_f32(surface: &Surface, detail_preservation: f32) -> Surface {
    if let Some(hook) = NEURAL_RAW_SUPERRES_HOOK.get() {
        if let Some(s) = hook(surface, detail_preservation) {
            return s;
        }
    }
    if let Some(hook) = GPU_RAW_SUPERRES_HOOK.get() {
        if let Some(s) = hook(surface, detail_preservation) {
            return s;
        }
    }
    enhance_raw_super_resolution_2x_f32_cpu(surface, detail_preservation)
}

/// Pure CPU (`rayon`) reference directional 2x linear-RAW Super Resolution.
pub fn enhance_raw_super_resolution_2x_f32_cpu(
    surface: &Surface,
    detail_preservation: f32,
) -> Surface {
    let sw = surface.width() as usize;
    let sh = surface.height() as usize;
    if sw == 0 || sh == 0 {
        return surface.converted(PixelDepth::F32, ColorEncoding::LinearRgb);
    }

    let lin = surface.converted(PixelDepth::F32, ColorEncoding::LinearRgb);
    let src = lin.f32_slice().unwrap_or(&[]);
    let dw = sw * 2;
    let dh = sh * 2;

    let sample_c = |x: isize, y: isize, c: usize| -> f32 {
        let cx = x.clamp(0, sw as isize - 1) as usize;
        let cy = y.clamp(0, sh as isize - 1) as usize;
        src[(cy * sw + cx) * 4 + c]
    };

    let sample_luma = |x: isize, y: isize| -> f32 {
        0.2126 * sample_c(x, y, 0) + 0.7152 * sample_c(x, y, 1) + 0.0722 * sample_c(x, y, 2)
    };

    let catmull = |t: f32, p0: f32, p1: f32, p2: f32, p3: f32| -> f32 {
        let t2 = t * t;
        let t3 = t2 * t;
        0.5 * ((2.0 * p1)
            + (-p0 + p2) * t
            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
            + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
    };

    let detail_boost = (detail_preservation / 100.0).clamp(0.0, 1.0) * 0.28;
    let mut up = vec![0.0f32; dw * dh * 4];

    up.par_chunks_mut(dw * 4).enumerate().for_each(|(dy, row)| {
        let sy_f = (dy as f32 + 0.5) * 0.5 - 0.5;
        let y0 = sy_f.floor() as isize;
        let fy = sy_f - y0 as f32;

        for dx in 0..dw {
            let sx_f = (dx as f32 + 0.5) * 0.5 - 0.5;
            let x0 = sx_f.floor() as isize;
            let fx = sx_f - x0 as f32;

            // Diagonal edge-direction gradients around cell (x0, y0)
            let d_nw_se = (sample_luma(x0, y0) - sample_luma(x0 + 1, y0 + 1)).abs();
            let d_ne_sw = (sample_luma(x0 + 1, y0) - sample_luma(x0, y0 + 1)).abs();
            let eps = 1e-4f32;
            let w_diag_a = 1.0 / (d_nw_se * d_nw_se + eps);
            let w_diag_b = 1.0 / (d_ne_sw * d_ne_sw + eps);
            let aniso = ((d_nw_se - d_ne_sw).abs() / (d_nw_se + d_ne_sw + 0.02)).clamp(0.0, 1.0);

            let base = dx * 4;
            for c in 0..4 {
                // Catmull-Rom bicubic base
                let mut cols = [0.0f32; 4];
                for (j, slot) in cols.iter_mut().enumerate() {
                    let yy = y0 + j as isize - 1;
                    *slot = catmull(
                        fx,
                        sample_c(x0 - 1, yy, c),
                        sample_c(x0, yy, c),
                        sample_c(x0 + 1, yy, c),
                        sample_c(x0 + 2, yy, c),
                    );
                }
                let bicubic = catmull(fy, cols[0], cols[1], cols[2], cols[3]);

                // Anti-ringing clamp to 2x2 neighborhood + directional blend on strong diagonals
                let c00 = sample_c(x0, y0, c);
                let c10 = sample_c(x0 + 1, y0, c);
                let c01 = sample_c(x0, y0 + 1, c);
                let c11 = sample_c(x0 + 1, y0 + 1, c);
                let c_min = c00.min(c10).min(c01).min(c11);
                let c_max = c00.max(c10).max(c01).max(c11);

                let diag_est = (w_diag_a * 0.5 * (c00 + c11) + w_diag_b * 0.5 * (c10 + c01))
                    / (w_diag_a + w_diag_b);
                let blended = bicubic * (1.0 - aniso * 0.45) + diag_est * (aniso * 0.45);
                let val = if c < 3 {
                    let clamped = blended.clamp(c_min * 0.96, c_max * 1.04 + 1e-4);
                    // Subtle halo-free micro-contrast along edges
                    let avg = 0.25 * (c00 + c10 + c01 + c11);
                    (clamped + (clamped - avg) * detail_boost).max(0.0)
                } else {
                    blended.clamp(0.0, 1.0)
                };
                row[base + c] = val;
            }
        }
    });

    Surface::from_rgba32f(dw as u32, dh as u32, up, ColorEncoding::LinearRgb).unwrap_or(lin)
}

/// Runs the complete ACR Enhance pipeline: Linear RAW Denoise followed by optional 2x Super Resolution.
pub fn enhance_raw_pipeline_f32(surface: &Surface, opts: &RawEnhanceOptions) -> Surface {
    let denoised = enhance_raw_denoise_f32(surface, opts);
    if opts.super_resolution_2x {
        enhance_raw_super_resolution_2x_f32(&denoised, opts.detail_preservation)
    } else {
        denoised
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russet_core::Pixel;

    #[test]
    fn linear_raw_denoise_reduces_noise_and_super_res_doubles_resolution() {
        let mut s = Surface::filled_pixel(
            32,
            32,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
            Pixel::new(0.4, 0.4, 0.4, 1.0),
        );
        // Inject high-frequency alternating sensor noise on flat mid-gray field
        let mut sum_var_before = 0.0f32;
        for y in 0..32 {
            for x in 0..32 {
                let n = if (x + y) % 2 == 0 { 0.04 } else { -0.04 };
                s.set_pixel_f32(x, y, Pixel::new(0.4 + n, 0.4 - n * 0.5, 0.4 + n, 1.0));
                sum_var_before += n.abs();
            }
        }
        let opts = RawEnhanceOptions {
            denoise_amount: 80.0,
            color_denoise: 75.0,
            super_resolution_2x: false,
            detail_preservation: 40.0,
        };
        let dn = enhance_raw_denoise_f32(&s, &opts);
        let mut sum_var_after = 0.0f32;
        for y in 2..30 {
            for x in 2..30 {
                let p = dn.get_pixel_f32(x, y);
                sum_var_after += (p.r - 0.4).abs();
            }
        }
        assert!(
            sum_var_after < sum_var_before * 0.45,
            "denoise should substantially reduce variance: before={sum_var_before} after={sum_var_after}"
        );

        let sr = enhance_raw_pipeline_f32(
            &s,
            &RawEnhanceOptions {
                super_resolution_2x: true,
                ..opts
            },
        );
        assert_eq!((sr.width(), sr.height()), (64, 64));
        assert_eq!(sr.depth(), PixelDepth::F32);
        assert_eq!(sr.color_encoding(), ColorEncoding::LinearRgb);
    }
}
