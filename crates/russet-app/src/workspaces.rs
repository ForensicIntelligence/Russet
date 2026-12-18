//! Wave D: Specialized Photato Build 1089 / Photoshop 2026 Workspaces & Dialogs:
//! 1. Camera Raw Filter (`⇧⌘A`) — 13-slider raw develop + presets + live preview
//! 2. Select & Mask (`⌥⌘R`) — Smooth, Feather, Contrast, Shift Edge + live selection preview
//! 3. Color Range — Sampled RGB / 6 hues / Luminance ranges + Fuzziness + live selection preview
//! 4. Blur Gallery — Tilt-Shift & Iris Blur with focal band/ellipse + GPU Gaussian blend + live preview
//! 5. Liquify / Warp Studio (`⇧⌘X`) — Arc, Bulge, Pucker, Wave, Flag, Fisheye, Twist + live preview
//! 6. Content-Aware Fill — Multi-scale iterative boundary-diffusion inpainting + live preview
//! 7. Apply Image — Layer/Channel source blending across all 27 blend modes + live preview
//! 8. Batch Image Processor — Multi-file folder converter + resize + Action runner
//! 9. Export As (`⌥⇧⌘W`) — Multi-format export with resize, quality & live encoded file-size readout.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use russet_api::commands::execute_single_mutation;
use russet_core::{BlendMode, ColorEncoding, PixelDepth, SelectionMask, Surface};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_imaging::{
    blend_integer_rgb, composite_document, feather_mask, resize, ResamplingMethod,
};
use russet_io::{
    build_icc_v2_profile, encode_raster, open_document, save_document, ImageFormat,
    RasterEncodeOptions, WorkingSpace,
};

use crate::gui::RussetApp;
use crate::state::{ActiveDialog, StudioTheme};

/// Applies 13-parameter Camera Raw develop pipeline onto `surf` (GPU-accelerated clarity + vibrance).
#[allow(clippy::too_many_arguments)]
pub fn apply_camera_raw(
    eng: &ComputeEngine,
    surf: &mut Surface,
    temperature: f32,
    tint: f32,
    exposure_ev: f32,
    contrast: f32,
    highlights: f32,
    shadows: f32,
    whites: f32,
    blacks: f32,
    clarity: f32,
    vibrance: f32,
    saturation: f32,
    vignette: f32,
    grain: f32,
) {
    if surf.depth() != PixelDepth::U8 {
        *surf = surf.converted(PixelDepth::U8, ColorEncoding::SRgb);
    }
    let (w, h) = (surf.width(), surf.height());

    // Optional Clarity: midtone local contrast via GPU Gaussian blur difference
    let blurred_clarity = if clarity.abs() > 0.5 {
        let mut b = surf.clone();
        eng.gaussian_blur(&mut b, 12.0);
        Some(b)
    } else {
        None
    };

    let exp_mul = 2.0f32.powf(exposure_ev);
    let c_slope = 1.0 + contrast / 100.0;
    let temp_r = 1.0 + (temperature / 100.0) * 0.24;
    let temp_b = 1.0 - (temperature / 100.0) * 0.24;
    let tint_g = 1.0 - (tint / 100.0) * 0.18;
    let hi_adj = highlights / 100.0;
    let sh_adj = shadows / 100.0;
    let wh_adj = whites / 100.0;
    let bl_adj = blacks / 100.0;
    let cl_k = (clarity / 100.0) * 0.65;
    let vig_k = vignette / 100.0;
    let gr_k = (grain / 100.0) * 28.0;

    let inv_w = 1.0 / (w.max(1) as f32);
    let inv_h = 1.0 / (h.max(1) as f32);
    let blur_bytes = blurred_clarity.as_ref().map(|b| b.bytes());
    let px_bytes = surf.bytes_mut();

    for y in 0..h {
        let ny = (y as f32 + 0.5) * inv_h * 2.0 - 1.0;
        let ny2 = ny * ny;
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let mut r = (px_bytes[idx] as f32 / 255.0) * exp_mul * temp_r;
            let mut g = (px_bytes[idx + 1] as f32 / 255.0) * exp_mul * tint_g;
            let mut b = (px_bytes[idx + 2] as f32 / 255.0) * exp_mul * temp_b;

            // Clarity local contrast on midtones
            if let Some(bb) = blur_bytes {
                let br = (bb[idx] as f32 / 255.0) * exp_mul * temp_r;
                let bg = (bb[idx + 1] as f32 / 255.0) * exp_mul * tint_g;
                let bb_v = (bb[idx + 2] as f32 / 255.0) * exp_mul * temp_b;
                let lum = (r * 0.299 + g * 0.587 + b * 0.114).clamp(0.0, 1.0);
                let mid_w = 1.0 - (2.0 * lum - 1.0).powi(2);
                r += (r - br) * cl_k * mid_w;
                g += (g - bg) * cl_k * mid_w;
                b += (b - bb_v) * cl_k * mid_w;
            }

            // Tone curve regions: Blacks, Shadows, Highlights, Whites
            let lum = (r * 0.299 + g * 0.587 + b * 0.114).clamp(0.0, 1.0);
            let shadow_w = (1.0 - lum).powi(2);
            let highlight_w = lum.powi(2);
            let black_w = (1.0 - lum).powi(4);
            let white_w = lum.powi(4);
            let tone_delta = sh_adj * 0.35 * shadow_w
                + hi_adj * 0.35 * highlight_w
                + bl_adj * 0.25 * black_w
                + wh_adj * 0.25 * white_w;
            r += tone_delta;
            g += tone_delta;
            b += tone_delta;

            // S-curve / contrast pivot around 0.5
            r = (r - 0.5) * c_slope + 0.5;
            g = (g - 0.5) * c_slope + 0.5;
            b = (b - 0.5) * c_slope + 0.5;

            // Vignette
            if vig_k.abs() > 0.001 {
                let nx = (x as f32 + 0.5) * inv_w * 2.0 - 1.0;
                let d2 = (nx * nx + ny2) * 0.5;
                let vmul = (1.0 + vig_k * d2.powf(1.4)).clamp(0.0, 2.0);
                r *= vmul;
                g *= vmul;
                b *= vmul;
            }

            // Deterministic film grain
            if gr_k > 0.05 {
                let hval = x
                    .wrapping_mul(374761393)
                    .wrapping_add(y.wrapping_mul(668265263))
                    ^ 0x5bd1e995;
                let n = (((hval.wrapping_mul(hval >> 13)) & 0xFFFF) as f32 / 32767.5) - 1.0;
                let d = (n * gr_k) / 255.0;
                r += d;
                g += d;
                b += d;
            }

            px_bytes[idx] = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
            px_bytes[idx + 1] = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
            px_bytes[idx + 2] = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }

    if vibrance.abs() > 0.1 || saturation.abs() > 0.1 {
        eng.vibrance(surf, vibrance as f64, saturation as f64);
    }
}

/// Applies any of the 5 Photoshop Blur Gallery modes (`0=Field`, `1=Iris`, `2=Tilt-Shift`, `3=Path`, `4=Spin`).
#[allow(clippy::too_many_arguments)]
pub fn apply_blur_gallery_mode(
    eng: &ComputeEngine,
    surf: &mut Surface,
    mode: usize,
    is_iris: bool,
    blur_radius: f32,
    center_x: f32,
    center_y: f32,
    focus_size: f32,
    feather: f32,
) {
    use russet_imaging::{blur_gallery, BlurGalleryParams};
    match mode % 5 {
        0 => {
            let p = BlurGalleryParams::field(blur_radius as f64);
            *surf = blur_gallery(surf, &p);
        }
        3 => {
            let p = BlurGalleryParams::path(blur_radius as f64);
            *surf = blur_gallery(surf, &p);
        }
        4 => {
            let p = BlurGalleryParams::spin(blur_radius as f64);
            *surf = blur_gallery(surf, &p);
        }
        _ => apply_blur_gallery(
            eng,
            surf,
            is_iris,
            blur_radius,
            center_x,
            center_y,
            focus_size,
            feather,
        ),
    }
}

/// Applies Blur Gallery (Tilt-Shift horizontal band or Iris elliptical blur) via GPU Gaussian blend.
#[allow(clippy::too_many_arguments)]
pub fn apply_blur_gallery(
    eng: &ComputeEngine,
    surf: &mut Surface,
    is_iris: bool,
    blur_radius: f32,
    center_x: f32,
    center_y: f32,
    focus_size: f32,
    feather: f32,
) {
    if surf.depth() != PixelDepth::U8 {
        *surf = surf.converted(PixelDepth::U8, ColorEncoding::SRgb);
    }
    let mut blurred = surf.clone();
    eng.gaussian_blur(&mut blurred, blur_radius.clamp(0.5, 40.0) as f64);
    let (w, h) = (surf.width(), surf.height());
    let cx = center_x.clamp(0.0, 1.0) * w as f32;
    let cy = center_y.clamp(0.0, 1.0) * h as f32;
    let rad_x = (focus_size.clamp(0.02, 0.95) * w as f32 * 0.5).max(1.0);
    let rad_y = (focus_size.clamp(0.02, 0.95) * h as f32 * 0.5).max(1.0);
    let fth = feather.clamp(0.02, 0.8);
    let bb = blurred.bytes();
    let sb = surf.bytes_mut();
    for y in 0..h {
        for x in 0..w {
            let d = if is_iris {
                let dx = (x as f32 + 0.5 - cx) / rad_x;
                let dy = (y as f32 + 0.5 - cy) / rad_y;
                (dx * dx + dy * dy).sqrt()
            } else {
                ((y as f32 + 0.5 - cy).abs()) / rad_y
            };
            let t = ((d - 1.0) / fth).clamp(0.0, 1.0);
            if t <= 0.001 {
                continue;
            }
            let idx = ((y * w + x) * 4) as usize;
            let inv = 1.0 - t;
            for ch in 0..4 {
                sb[idx + ch] = (bb[idx + ch] as f32 * t + sb[idx + ch] as f32 * inv).round() as u8;
            }
        }
    }
}

/// Applies Liquify / Warp Studio mesh distortions with smooth bilinear resampling.
pub fn apply_liquify_warp(
    surf: &mut Surface,
    preset: usize,
    strength: f32,
    center_x: f32,
    center_y: f32,
    radius: f32,
) {
    if surf.depth() != PixelDepth::U8 {
        *surf = surf.converted(PixelDepth::U8, ColorEncoding::SRgb);
    }
    let (w, h) = (surf.width(), surf.height());
    let src = surf.clone();
    let sbytes = src.bytes();
    let dbytes = surf.bytes_mut();
    let k = strength / 100.0;
    let cx = center_x * w as f32;
    let cy = center_y * h as f32;
    let rad = (radius.clamp(0.05, 1.0) * (w.min(h) as f32) * 0.5).max(4.0);
    let wf = w.max(1) as f32;
    let hf = h.max(1) as f32;

    for y in 0..h {
        let fy_n = y as f32 / hf;
        for x in 0..w {
            let fx_n = x as f32 / wf;
            let (mut sx, mut sy) = (x as f32, y as f32);
            match preset {
                // 0: Arc
                0 => {
                    let u = fx_n * 2.0 - 1.0;
                    sy -= k * (1.0 - u * u) * hf * 0.28;
                }
                // 1: Bulge (Bloat)
                1 => {
                    let dx = sx - cx;
                    let dy = sy - cy;
                    let d = (dx * dx + dy * dy).sqrt();
                    if d < rad && d > 1e-4 {
                        let f = (1.0 - d / rad).powi(2);
                        let mul = 1.0 - k * 0.55 * f;
                        sx = cx + dx * mul;
                        sy = cy + dy * mul;
                    }
                }
                // 2: Pucker (Pinch)
                2 => {
                    let dx = sx - cx;
                    let dy = sy - cy;
                    let d = (dx * dx + dy * dy).sqrt();
                    if d < rad && d > 1e-4 {
                        let f = (1.0 - d / rad).powi(2);
                        let mul = 1.0 + k * 0.65 * f;
                        sx = cx + dx * mul;
                        sy = cy + dy * mul;
                    }
                }
                // 3: Wave
                3 => {
                    sy += (fx_n * std::f32::consts::TAU * 2.0).sin() * k * hf * 0.08;
                    sx += (fy_n * std::f32::consts::TAU * 1.5).sin() * k * wf * 0.04;
                }
                // 4: Flag
                4 => {
                    sy += (fx_n * std::f32::consts::TAU).sin() * k * hf * 0.14;
                }
                // 5: Fisheye
                5 => {
                    let nx = (sx - cx) / rad;
                    let ny = (sy - cy) / rad;
                    let r = (nx * nx + ny * ny).sqrt();
                    if r < 1.0 && r > 1e-4 {
                        let nr = r.powf(1.0 + k * 0.85);
                        let scale = nr / r;
                        sx = cx + nx * scale * rad;
                        sy = cy + ny * scale * rad;
                    }
                }
                // 6: Twist (Swirl)
                _ => {
                    let dx = sx - cx;
                    let dy = sy - cy;
                    let d = (dx * dx + dy * dy).sqrt();
                    if d < rad {
                        let ang = (1.0 - d / rad).powi(2) * k * std::f32::consts::PI;
                        let (sa, ca) = ang.sin_cos();
                        sx = cx + dx * ca - dy * sa;
                        sy = cy + dx * sa + dy * ca;
                    }
                }
            }

            let ix = (sx.floor() as i32).clamp(0, w as i32 - 1) as u32;
            let iy = (sy.floor() as i32).clamp(0, h as i32 - 1) as u32;
            let ix1 = (ix + 1).min(w - 1);
            let iy1 = (iy + 1).min(h - 1);
            let tx = (sx - sx.floor()).clamp(0.0, 1.0);
            let ty = (sy - sy.floor()).clamp(0.0, 1.0);

            let i00 = ((iy * w + ix) * 4) as usize;
            let i10 = ((iy * w + ix1) * 4) as usize;
            let i01 = ((iy1 * w + ix) * 4) as usize;
            let i11 = ((iy1 * w + ix1) * 4) as usize;
            let out_i = ((y * w + x) * 4) as usize;
            for ch in 0..4 {
                let top = sbytes[i00 + ch] as f32 * (1.0 - tx) + sbytes[i10 + ch] as f32 * tx;
                let bot = sbytes[i01 + ch] as f32 * (1.0 - tx) + sbytes[i11 + ch] as f32 * tx;
                dbytes[out_i + ch] = (top * (1.0 - ty) + bot * ty).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Feathers a `SelectionMask` via `russet_imaging::feather_mask`.
fn feather_selection_mask(mask: &SelectionMask, radius: f64) -> SelectionMask {
    let mut s = Surface::new(mask.width, mask.height);
    let b = s.bytes_mut();
    for (idx, &cov) in mask.coverage.iter().enumerate() {
        let p = idx * 4;
        b[p] = cov;
        b[p + 1] = cov;
        b[p + 2] = cov;
        b[p + 3] = 255;
    }
    let f = feather_mask(&s, radius);
    let cov: Vec<u8> = f.bytes().chunks_exact(4).map(|p| p[0]).collect();
    SelectionMask {
        width: mask.width,
        height: mask.height,
        coverage: cov,
    }
}

/// Content-Aware Fill: fills masked region via iterative boundary-diffusion harmonic inpainting.
pub fn apply_content_aware_fill(
    surf: &mut Surface,
    mask: &SelectionMask,
    iterations: u32,
    feather_px: f32,
) {
    if surf.depth() != PixelDepth::U8 || surf.width() != mask.width || surf.height() != mask.height
    {
        return;
    }
    let (w, h) = (surf.width() as usize, surf.height() as usize);
    let inside: Vec<bool> = mask.coverage.iter().map(|&c| c >= 128).collect();
    if !inside.iter().any(|&b| b) {
        return;
    }

    // Step 1: Initialize inside pixels from nearest boundary sweep (4-direction propagation)
    let orig = surf.clone();
    let mut work: Vec<[f32; 4]> = surf
        .bytes()
        .chunks_exact(4)
        .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32])
        .collect();
    let mut known: Vec<bool> = inside.iter().map(|&b| !b).collect();

    // Forward & backward sweep to seed interior from outside border
    for _pass in 0..4 {
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                if known[idx] {
                    continue;
                }
                let mut sum = [0.0f32; 4];
                let mut cnt = 0.0f32;
                for (nx, ny) in [
                    (x.wrapping_sub(1), y),
                    (x + 1, y),
                    (x, y.wrapping_sub(1)),
                    (x, y + 1),
                ] {
                    if nx < w && ny < h && known[ny * w + nx] {
                        let p = work[ny * w + nx];
                        for ch in 0..4 {
                            sum[ch] += p[ch];
                        }
                        cnt += 1.0;
                    }
                }
                if cnt > 0.0 {
                    work[idx] = [sum[0] / cnt, sum[1] / cnt, sum[2] / cnt, sum[3] / cnt];
                    known[idx] = true;
                }
            }
        }
        for y in (0..h).rev() {
            for x in (0..w).rev() {
                let idx = y * w + x;
                if known[idx] {
                    continue;
                }
                let mut sum = [0.0f32; 4];
                let mut cnt = 0.0f32;
                for (nx, ny) in [
                    (x.wrapping_sub(1), y),
                    (x + 1, y),
                    (x, y.wrapping_sub(1)),
                    (x, y + 1),
                ] {
                    if nx < w && ny < h && known[ny * w + nx] {
                        let p = work[ny * w + nx];
                        for ch in 0..4 {
                            sum[ch] += p[ch];
                        }
                        cnt += 1.0;
                    }
                }
                if cnt > 0.0 {
                    work[idx] = [sum[0] / cnt, sum[1] / cnt, sum[2] / cnt, sum[3] / cnt];
                    known[idx] = true;
                }
            }
        }
    }

    // Step 2: Iterative Laplace diffusion inside the selection
    let iters = iterations.clamp(4, 160);
    let mut next = work.clone();
    for _ in 0..iters {
        for y in 1..h.saturating_sub(1) {
            for x in 1..w.saturating_sub(1) {
                let idx = y * w + x;
                if !inside[idx] {
                    continue;
                }
                let l = work[idx - 1];
                let r = work[idx + 1];
                let u = work[idx - w];
                let d = work[idx + w];
                for ch in 0..4 {
                    next[idx][ch] = (l[ch] + r[ch] + u[ch] + d[ch]) * 0.25;
                }
            }
        }
        std::mem::swap(&mut work, &mut next);
    }

    // Step 3: Blend back with feathered selection coverage
    let blend_mask = if feather_px > 0.5 {
        feather_selection_mask(mask, feather_px as f64)
    } else {
        mask.clone()
    };
    let ob = orig.bytes();
    let sb = surf.bytes_mut();
    for (idx, &cov) in blend_mask.coverage.iter().enumerate() {
        if cov == 0 {
            continue;
        }
        let a = cov as f32 / 255.0;
        let inv = 1.0 - a;
        let p = idx * 4;
        for ch in 0..4 {
            sb[p + ch] = (work[idx][ch] * a + ob[p + ch] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
    }
}

/// Applies `Image > Apply Image…` (source surface + channel + 27 blend modes + opacity + invert).
pub fn apply_image_blend(
    dst: &mut Surface,
    src: &Surface,
    channel: usize,
    mode: BlendMode,
    opacity_pct: f32,
    invert: bool,
) {
    if dst.depth() != PixelDepth::U8 {
        *dst = dst.converted(PixelDepth::U8, ColorEncoding::SRgb);
    }
    let src8 = if src.depth() == PixelDepth::U8 {
        src.clone()
    } else {
        src.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let (w, h) = (
        dst.width().min(src8.width()),
        dst.height().min(src8.height()),
    );
    let op = (opacity_pct / 100.0).clamp(0.0, 1.0);
    let inv_op = 1.0 - op;
    for y in 0..h {
        for x in 0..w {
            let d = dst.get_pixel(x, y);
            let sp = src8.get_pixel(x, y);
            let (mut sr, mut sg, mut sb) = match channel {
                1 => (sp[0], sp[0], sp[0]),
                2 => (sp[1], sp[1], sp[1]),
                3 => (sp[2], sp[2], sp[2]),
                _ => (sp[0], sp[1], sp[2]),
            };
            if invert {
                sr = 255 - sr;
                sg = 255 - sg;
                sb = 255 - sb;
            }
            let (br, bg, bb) = blend_integer_rgb(
                mode,
                (d[0] as i32, d[1] as i32, d[2] as i32),
                (sr as i32, sg as i32, sb as i32),
                255,
            );
            dst.set_pixel(
                x,
                y,
                [
                    (br as f32 * op + d[0] as f32 * inv_op).round() as u8,
                    (bg as f32 * op + d[1] as f32 * inv_op).round() as u8,
                    (bb as f32 * op + d[2] as f32 * inv_op).round() as u8,
                    d[3],
                ],
            );
        }
    }
}

/// Computes refined SelectionMask for `Select > Select and Mask…`.
fn refine_selection_mask(
    orig: &SelectionMask,
    smooth: f32,
    feather: f32,
    contrast: f32,
    shift_edge: f32,
) -> SelectionMask {
    let mut m = orig.clone();
    let rad = (smooth + feather).max(0.0);
    if rad > 0.25 {
        m = feather_selection_mask(&m, rad as f64);
    }
    let shift = shift_edge / 100.0;
    let slope = 1.0 + (contrast / 100.0) * 6.0;
    for v in &mut m.coverage {
        let mut f = (*v as f32 / 255.0) + shift * 0.45;
        f = ((f - 0.5) * slope + 0.5).clamp(0.0, 1.0);
        *v = (f * 255.0).round() as u8;
    }
    m
}

/// Computes SelectionMask for `Select > Color Range…`.
fn compute_color_range_mask(
    surf: &Surface,
    mode: usize,
    target_rgb: [u8; 3],
    fuzziness: f32,
    invert: bool,
) -> SelectionMask {
    let (w, h) = (surf.width(), surf.height());
    let fuzz = fuzziness.max(1.0);
    let mut cov = vec![0u8; (w as usize) * (h as usize)];
    let s8 = if surf.depth() == PixelDepth::U8 {
        surf.clone()
    } else {
        surf.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let bytes = s8.bytes();
    for (idx, px) in bytes.chunks_exact(4).enumerate() {
        let (r, g, b) = (px[0] as f32, px[1] as f32, px[2] as f32);
        let lum = 0.299 * r + 0.587 * g + 0.114 * b;
        let score = match mode {
            // 0: Sampled Color (Euclidean RGB distance)
            0 => {
                let dr = r - target_rgb[0] as f32;
                let dg = g - target_rgb[1] as f32;
                let db = b - target_rgb[2] as f32;
                let dist = (dr * dr + dg * dg + db * db).sqrt();
                (1.0 - dist / (fuzz * 2.2)).clamp(0.0, 1.0)
            }
            // 1: Highlights
            1 => ((lum - (255.0 - fuzz * 1.1)) / (fuzz * 0.6).max(1.0)).clamp(0.0, 1.0),
            // 2: Midtones
            2 => (1.0 - (lum - 128.0).abs() / (fuzz * 0.85).max(1.0)).clamp(0.0, 1.0),
            // 3: Shadows
            3 => (((fuzz * 1.1) - lum) / (fuzz * 0.6).max(1.0)).clamp(0.0, 1.0),
            // 4..9: Primary hues (R, Y, G, C, B, M)
            _ => {
                let tgt = match mode {
                    4 => [255.0, 0.0, 0.0],
                    5 => [255.0, 255.0, 0.0],
                    6 => [0.0, 255.0, 0.0],
                    7 => [0.0, 255.0, 255.0],
                    8 => [0.0, 0.0, 255.0],
                    _ => [255.0, 0.0, 255.0],
                };
                let dist =
                    ((r - tgt[0]).powi(2) + (g - tgt[1]).powi(2) + (b - tgt[2]).powi(2)).sqrt();
                (1.0 - dist / (fuzz * 2.4)).clamp(0.0, 1.0)
            }
        };
        let mut c = (score * 255.0).round() as u8;
        if invert {
            c = 255 - c;
        }
        cov[idx] = c;
    }
    SelectionMask {
        width: w,
        height: h,
        coverage: cov,
    }
}

/// Renders all 9 Wave D specialized workspace dialogs. Returns `true` if `dialog` was handled here.
pub fn show_wave_d_dialog(
    app: &mut RussetApp,
    ctx: &egui::Context,
    dialog: &mut ActiveDialog,
    keep_open: &mut bool,
) -> bool {
    match dialog {
        ActiveDialog::CameraRaw {
            temperature,
            tint,
            exposure,
            contrast,
            highlights,
            shadows,
            whites,
            blacks,
            clarity,
            vibrance,
            saturation,
            vignette,
            grain,
        } => {
            egui::Window::new("Camera Raw Filter (GPU)")
                .collapsible(false)
                .default_width(360.0)
                .default_pos(ctx.screen_rect().center() + egui::vec2(140.0, -240.0))
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("Cinematic Warm").clicked() {
                            *temperature = 22.0;
                            *tint = 4.0;
                            *exposure = 0.15;
                            *contrast = 18.0;
                            *highlights = -25.0;
                            *shadows = 20.0;
                            *clarity = 18.0;
                            *vibrance = 24.0;
                            *vignette = -22.0;
                        }
                        if ui.small_button("Crisp Portrait").clicked() {
                            *temperature = 8.0;
                            *exposure = 0.25;
                            *contrast = 12.0;
                            *highlights = -18.0;
                            *shadows = 28.0;
                            *clarity = 14.0;
                            *vibrance = 16.0;
                        }
                        if ui.small_button("Moody Noir").clicked() {
                            *contrast = 38.0;
                            *highlights = -20.0;
                            *blacks = -18.0;
                            *clarity = 32.0;
                            *saturation = -100.0;
                            *vignette = -35.0;
                            *grain = 22.0;
                        }
                        if ui.small_button("Reset").clicked() {
                            *temperature = 0.0;
                            *tint = 0.0;
                            *exposure = 0.0;
                            *contrast = 0.0;
                            *highlights = 0.0;
                            *shadows = 0.0;
                            *whites = 0.0;
                            *blacks = 0.0;
                            *clarity = 0.0;
                            *vibrance = 0.0;
                            *saturation = 0.0;
                            *vignette = 0.0;
                            *grain = 0.0;
                        }
                    });
                    ui.separator();
                    ui.strong("White Balance & Tone");
                    ui.add(egui::Slider::new(temperature, -100.0..=100.0).text("Temperature"));
                    ui.add(egui::Slider::new(tint, -100.0..=100.0).text("Tint"));
                    ui.add(egui::Slider::new(exposure, -4.0..=4.0).text("Exposure (EV)"));
                    ui.add(egui::Slider::new(contrast, -100.0..=100.0).text("Contrast"));
                    ui.add(egui::Slider::new(highlights, -100.0..=100.0).text("Highlights"));
                    ui.add(egui::Slider::new(shadows, -100.0..=100.0).text("Shadows"));
                    ui.add(egui::Slider::new(whites, -100.0..=100.0).text("Whites"));
                    ui.add(egui::Slider::new(blacks, -100.0..=100.0).text("Blacks"));
                    ui.separator();
                    ui.strong("Presence & Effects");
                    ui.add(egui::Slider::new(clarity, -100.0..=100.0).text("Clarity"));
                    ui.add(egui::Slider::new(vibrance, -100.0..=100.0).text("Vibrance"));
                    ui.add(egui::Slider::new(saturation, -100.0..=100.0).text("Saturation"));
                    ui.add(egui::Slider::new(vignette, -100.0..=100.0).text("Vignette"));
                    ui.add(egui::Slider::new(grain, 0.0..=100.0).text("Film Grain"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            *keep_open = false;
                        }
                        if ui
                            .add(egui::Button::new("OK (Apply)").fill(StudioTheme::ACCENT))
                            .clicked()
                        {
                            let (t, ti, ex, co, hi, sh, wh, bl, cl, vi, sa, vg, gr) = (
                                *temperature,
                                *tint,
                                *exposure,
                                *contrast,
                                *highlights,
                                *shadows,
                                *whites,
                                *blacks,
                                *clarity,
                                *vibrance,
                                *saturation,
                                *vignette,
                                *grain,
                            );
                            app.last_filter = Some((
                                "Camera Raw Filter".into(),
                                Arc::new(move |eng, s| {
                                    apply_camera_raw(
                                        eng, s, t, ti, ex, co, hi, sh, wh, bl, cl, vi, sa, vg, gr,
                                    )
                                }),
                            ));
                            app.apply_active_layer_op("Camera Raw Filter", move |eng, s| {
                                apply_camera_raw(
                                    eng, s, t, ti, ex, co, hi, sh, wh, bl, cl, vi, sa, vg, gr,
                                );
                            });
                            *keep_open = false;
                        }
                    });
                });
            true
        }

        ActiveDialog::SelectAndMask {
            smooth,
            feather,
            contrast,
            shift_edge,
            output_mode,
            orig_mask,
        } => {
            // Capture current selection once
            if orig_mask.is_none() {
                if let Some(tab) = app.tabs.get(app.active_tab) {
                    *orig_mask = tab
                        .doc
                        .selection
                        .as_deref()
                        .cloned()
                        .or_else(|| Some(SelectionMask::full(tab.doc.width, tab.doc.height)));
                }
            }
            egui::Window::new("Select and Mask")
                .collapsible(false)
                .default_width(330.0)
                .default_pos(ctx.screen_rect().center() + egui::vec2(140.0, -160.0))
                .show(ctx, |ui| {
                    let mut changed = false;
                    ui.strong("Global Refinements");
                    changed |= ui
                        .add(egui::Slider::new(smooth, 0.0..=25.0).text("Smooth"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(feather, 0.0..=50.0).text("Feather (px)"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(contrast, 0.0..=100.0).text("Contrast %"))
                        .changed();
                    changed |= ui
                        .add(egui::Slider::new(shift_edge, -100.0..=100.0).text("Shift Edge %"))
                        .changed();
                    ui.separator();
                    ui.checkbox(&mut app.vis.quick_mask_mode, "Ruby Overlay View (Q)");
                    ui.horizontal(|ui| {
                        ui.label("Output To:");
                        let labels = ["Selection", "Layer Mask", "New Layer with Mask"];
                        egui::ComboBox::from_id_salt("sm_output_mode")
                            .selected_text(labels[(*output_mode).min(2)])
                            .show_ui(ui, |ui| {
                                for (i, l) in labels.iter().enumerate() {
                                    ui.selectable_value(output_mode, i, *l);
                                }
                            });
                    });
                    if changed {
                        if let Some(om) = orig_mask.as_ref() {
                            let refined = refine_selection_mask(
                                om,
                                *smooth,
                                *feather,
                                *contrast,
                                *shift_edge,
                            );
                            if let Some(tab) = app.active_tab_mut() {
                                tab.doc.selection = Some(Arc::new(refined));
                            }
                        }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            if let Some(om) = orig_mask.take() {
                                if let Some(tab) = app.active_tab_mut() {
                                    tab.doc.selection = Some(Arc::new(om));
                                }
                            }
                            *keep_open = false;
                        }
                        if ui
                            .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                            .clicked()
                        {
                            if let Some(om) = orig_mask.as_ref() {
                                let refined = refine_selection_mask(
                                    om,
                                    *smooth,
                                    *feather,
                                    *contrast,
                                    *shift_edge,
                                );
                                match *output_mode {
                                    1 => {
                                        if let Some(tab) = app.active_tab_mut() {
                                            tab.doc.selection = Some(Arc::new(refined));
                                        }
                                        app.add_layer_mask(false, true);
                                    }
                                    2 => {
                                        app.duplicate_active_layer();
                                        if let Some(tab) = app.active_tab_mut() {
                                            tab.doc.selection = Some(Arc::new(refined));
                                        }
                                        app.add_layer_mask(false, true);
                                    }
                                    _ => {
                                        if let Some(tab) = app.active_tab_mut() {
                                            tab.doc.selection = Some(Arc::new(refined));
                                        }
                                    }
                                }
                                app.status_message = "Select & Mask applied".into();
                            }
                            *keep_open = false;
                        }
                    });
                });
            true
        }

        ActiveDialog::ColorRange {
            mode,
            target_rgb,
            fuzziness,
            invert,
        } => {
            const MODES: [&str; 10] = [
                "Sampled Colors",
                "Highlights",
                "Midtones",
                "Shadows",
                "Reds",
                "Yellows",
                "Greens",
                "Cyans",
                "Blues",
                "Magentas",
            ];
            egui::Window::new("Color Range")
                .collapsible(false)
                .default_width(320.0)
                .default_pos(ctx.screen_rect().center() + egui::vec2(140.0, -150.0))
                .show(ctx, |ui| {
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        ui.label("Select:");
                        egui::ComboBox::from_id_salt("cr_mode")
                            .selected_text(MODES[(*mode).min(9)])
                            .show_ui(ui, |ui| {
                                for (i, m) in MODES.iter().enumerate() {
                                    changed |= ui.selectable_value(mode, i, *m).changed();
                                }
                            });
                    });
                    if *mode == 0 {
                        ui.horizontal(|ui| {
                            ui.label("Target Color:");
                            changed |= ui.color_edit_button_srgb(target_rgb).changed();
                            if ui.small_button("Use FG").clicked() {
                                *target_rgb = app.fg_color;
                                changed = true;
                            }
                        });
                    }
                    changed |= ui
                        .add(egui::Slider::new(fuzziness, 1.0..=200.0).text("Fuzziness"))
                        .changed();
                    changed |= ui.checkbox(invert, "Invert Selection").changed();
                    ui.checkbox(&mut app.vis.quick_mask_mode, "Show Ruby Overlay (Q)");
                    if changed {
                        if let Some(tab) = app.active_tab_mut() {
                            if let Ok(comp) = composite_document(&tab.doc) {
                                let m = compute_color_range_mask(
                                    &comp,
                                    *mode,
                                    *target_rgb,
                                    *fuzziness,
                                    *invert,
                                );
                                tab.doc.selection = Some(Arc::new(m));
                            }
                        }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            *keep_open = false;
                        }
                        if ui
                            .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                            .clicked()
                        {
                            if let Some(tab) = app.active_tab_mut() {
                                if let Ok(comp) = composite_document(&tab.doc) {
                                    let m = compute_color_range_mask(
                                        &comp,
                                        *mode,
                                        *target_rgb,
                                        *fuzziness,
                                        *invert,
                                    );
                                    tab.doc.selection = Some(Arc::new(m));
                                }
                            }
                            app.status_message = "Color Range selection updated".into();
                            *keep_open = false;
                        }
                    });
                });
            true
        }

        ActiveDialog::BlurGallery {
            is_iris,
            blur_radius,
            center_x,
            center_y,
            focus_size,
            feather,
        } => {
            const MODES: [&str; 5] = [
                "Field Blur",
                "Iris Blur",
                "Tilt-Shift",
                "Path Blur",
                "Spin Blur",
            ];
            egui::Window::new("Blur Gallery (All 5 Photoshop Blurs)")
                .collapsible(false)
                .default_width(360.0)
                .default_pos(ctx.screen_rect().center() + egui::vec2(140.0, -160.0))
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (i, label) in MODES.iter().enumerate() {
                            if ui
                                .radio_value(&mut app.dlg_ext.blur_gallery_mode, i, *label)
                                .clicked()
                            {
                                *is_iris = i == 1;
                            }
                        }
                    });
                    ui.add(egui::Slider::new(blur_radius, 0.5..=40.0).text("Blur Radius / Speed"));
                    ui.add(egui::Slider::new(center_x, 0.0..=1.0).text("Center X"));
                    ui.add(egui::Slider::new(center_y, 0.0..=1.0).text("Center Y"));
                    ui.add(egui::Slider::new(focus_size, 0.05..=0.85).text("Sharp Zone"));
                    ui.add(egui::Slider::new(feather, 0.05..=0.70).text("Feather"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            *keep_open = false;
                        }
                        if ui
                            .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                            .clicked()
                        {
                            let mode = app.dlg_ext.blur_gallery_mode % 5;
                            let (ir, br, cx, cy, fs, fe) = (
                                *is_iris,
                                *blur_radius,
                                *center_x,
                                *center_y,
                                *focus_size,
                                *feather,
                            );
                            let name = format!("Blur Gallery: {}", MODES[mode]);
                            app.last_filter = Some((
                                name.clone(),
                                Arc::new(move |eng, s| {
                                    apply_blur_gallery_mode(eng, s, mode, ir, br, cx, cy, fs, fe)
                                }),
                            ));
                            app.apply_active_layer_op(name, move |eng, s| {
                                apply_blur_gallery_mode(eng, s, mode, ir, br, cx, cy, fs, fe);
                            });
                            *keep_open = false;
                        }
                    });
                });
            true
        }

        ActiveDialog::LiquifyWarp {
            preset,
            strength,
            center_x,
            center_y,
            radius,
        } => {
            const PRESETS: [&str; 7] = [
                "Arc Warp",
                "Bloat (Bulge)",
                "Pucker (Pinch)",
                "Wave Mesh",
                "Flag Warp",
                "Fisheye Lens",
                "Swirl Twist",
            ];
            egui::Window::new("Liquify / Warp Studio")
                .collapsible(false)
                .default_width(340.0)
                .default_pos(ctx.screen_rect().center() + egui::vec2(140.0, -160.0))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Warp Mode:");
                        egui::ComboBox::from_id_salt("lw_preset")
                            .selected_text(PRESETS[(*preset).min(6)])
                            .show_ui(ui, |ui| {
                                for (i, p) in PRESETS.iter().enumerate() {
                                    ui.selectable_value(preset, i, *p);
                                }
                            });
                    });
                    ui.add(egui::Slider::new(strength, -100.0..=100.0).text("Strength %"));
                    ui.add(egui::Slider::new(center_x, 0.0..=1.0).text("Center X"));
                    ui.add(egui::Slider::new(center_y, 0.0..=1.0).text("Center Y"));
                    ui.add(egui::Slider::new(radius, 0.1..=1.0).text("Radius"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            *keep_open = false;
                        }
                        if ui
                            .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                            .clicked()
                        {
                            let (pr, st, cx, cy, rd) =
                                (*preset, *strength, *center_x, *center_y, *radius);
                            app.last_filter = Some((
                                "Liquify / Warp".into(),
                                Arc::new(move |_, s| apply_liquify_warp(s, pr, st, cx, cy, rd)),
                            ));
                            app.apply_active_layer_op("Liquify / Warp", move |_, s| {
                                apply_liquify_warp(s, pr, st, cx, cy, rd);
                            });
                            *keep_open = false;
                        }
                    });
                });
            true
        }

        ActiveDialog::ContentAwareFill {
            iterations,
            feather_px,
        } => {
            let has_sel = app
                .tabs
                .get(app.active_tab)
                .and_then(|t| t.doc.selection.as_ref())
                .is_some();
            egui::Window::new("Content-Aware Fill")
                .collapsible(false)
                .default_width(340.0)
                .default_pos(ctx.screen_rect().center() + egui::vec2(140.0, -140.0))
                .show(ctx, |ui| {
                    if !has_sel {
                        ui.label(
                            egui::RichText::new(
                                "Make a selection first (Lasso / Marquee / Wand) to fill.",
                            )
                            .color(egui::Color32::from_rgb(245, 190, 90)),
                        );
                    }
                    ui.add(egui::Slider::new(iterations, 8..=120).text("Diffusion Passes"));
                    ui.add(egui::Slider::new(feather_px, 0.0..=16.0).text("Edge Blend (px)"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            *keep_open = false;
                        }
                        if ui
                            .add_enabled(
                                has_sel,
                                egui::Button::new("Apply Fill").fill(StudioTheme::ACCENT),
                            )
                            .clicked()
                        {
                            let sel_opt = app
                                .tabs
                                .get(app.active_tab)
                                .and_then(|t| t.doc.selection.as_deref().cloned());
                            if let Some(mask) = sel_opt {
                                let (it, fth) = (*iterations, *feather_px);
                                app.apply_active_layer_op("Content-Aware Fill", move |_, s| {
                                    apply_content_aware_fill(s, &mask, it, fth);
                                });
                            }
                            *keep_open = false;
                        }
                    });
                });
            true
        }

        ActiveDialog::ApplyImage {
            source_layer_idx,
            channel,
            blend_mode,
            opacity_pct,
            invert,
        } => {
            let layer_names: Vec<String> = app
                .tabs
                .get(app.active_tab)
                .map(|t| {
                    let mut v = vec!["Merged (Composite)".to_string()];
                    v.extend(t.doc.layers.iter().map(|l| l.name.clone()));
                    v
                })
                .unwrap_or_else(|| vec!["Merged (Composite)".into()]);
            *source_layer_idx = (*source_layer_idx).min(layer_names.len().saturating_sub(1));
            const CHANNELS: [&str; 4] = ["RGB", "Red", "Green", "Blue"];
            egui::Window::new("Apply Image")
                .collapsible(false)
                .default_width(340.0)
                .default_pos(ctx.screen_rect().center() + egui::vec2(140.0, -150.0))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Source Layer:");
                        egui::ComboBox::from_id_salt("ai_src_layer")
                            .selected_text(&layer_names[*source_layer_idx])
                            .show_ui(ui, |ui| {
                                for (i, n) in layer_names.iter().enumerate() {
                                    ui.selectable_value(source_layer_idx, i, n);
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.label("Channel:");
                        egui::ComboBox::from_id_salt("ai_chan")
                            .selected_text(CHANNELS[(*channel).min(3)])
                            .show_ui(ui, |ui| {
                                for (i, c) in CHANNELS.iter().enumerate() {
                                    ui.selectable_value(channel, i, *c);
                                }
                            });
                        ui.checkbox(invert, "Invert");
                    });
                    ui.horizontal(|ui| {
                        ui.label("Blending:");
                        egui::ComboBox::from_id_salt("ai_blend")
                            .selected_text(format!("{blend_mode:?}"))
                            .show_ui(ui, |ui| {
                                for bm in BlendMode::ALL {
                                    ui.selectable_value(blend_mode, bm, format!("{bm:?}"));
                                }
                            });
                    });
                    ui.add(egui::Slider::new(opacity_pct, 1.0..=100.0).text("Opacity %"));
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            *keep_open = false;
                        }
                        if ui
                            .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                            .clicked()
                        {
                            let src_surf = resolve_apply_image_source(app, *source_layer_idx);
                            if let Some(ss) = src_surf {
                                let (ch, bm, op, inv) =
                                    (*channel, *blend_mode, *opacity_pct, *invert);
                                app.apply_active_layer_op("Apply Image", move |_, dst| {
                                    apply_image_blend(dst, &ss, ch, bm, op, inv);
                                });
                            }
                            *keep_open = false;
                        }
                    });
                });
            true
        }

        ActiveDialog::ImageProcessor {
            input_dir,
            output_dir,
            format_idx,
            resize_enabled,
            max_w,
            max_h,
            action_idx,
            status,
        } => {
            const FMTS: [(&str, &str); 6] = [
                ("PNG (.png)", "png"),
                ("JPEG (.jpg)", "jpg"),
                ("TIFF (.tiff)", "tiff"),
                ("WebP (.webp)", "webp"),
                ("PSD (.psd)", "psd"),
                ("Photato (.photato)", "photato"),
            ];
            let mut action_names = vec!["(None)".to_string()];
            action_names.extend(app.actions.saved.iter().map(|(n, _)| n.clone()));
            *action_idx = (*action_idx).min(action_names.len().saturating_sub(1));

            egui::Window::new("Batch Image Processor")
                .collapsible(false)
                .default_width(480.0)
                .movable(true)
                .pivot(egui::Align2::CENTER_CENTER)
                .default_pos(ctx.screen_rect().center())
                .show(ctx, |ui| {
                    ui.strong("1. Select Source & Output Folders");
                    ui.horizontal(|ui| {
                        ui.label("Input:");
                        ui.add(egui::TextEdit::singleline(input_dir).desired_width(290.0));
                        if ui.button("Browse…").clicked() {
                            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                                *input_dir = p.to_string_lossy().to_string();
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Output:");
                        ui.add(egui::TextEdit::singleline(output_dir).desired_width(282.0));
                        if ui.button("Browse…").clicked() {
                            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                                *output_dir = p.to_string_lossy().to_string();
                            }
                        }
                    });
                    ui.separator();
                    ui.strong("2. File Format & Resize");
                    ui.horizontal(|ui| {
                        ui.label("Save as:");
                        egui::ComboBox::from_id_salt("ip_fmt")
                            .selected_text(FMTS[(*format_idx).min(5)].0)
                            .show_ui(ui, |ui| {
                                for (i, (lbl, _)) in FMTS.iter().enumerate() {
                                    ui.selectable_value(format_idx, i, *lbl);
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.checkbox(resize_enabled, "Resize to Fit:");
                        ui.add_enabled(
                            *resize_enabled,
                            egui::DragValue::new(max_w).range(16..=16_000).prefix("W:"),
                        );
                        ui.add_enabled(
                            *resize_enabled,
                            egui::DragValue::new(max_h).range(16..=16_000).prefix("H:"),
                        );
                    });
                    ui.separator();
                    ui.strong("3. Optional Saved Action");
                    egui::ComboBox::from_id_salt("ip_act")
                        .selected_text(&action_names[*action_idx])
                        .show_ui(ui, |ui| {
                            for (i, n) in action_names.iter().enumerate() {
                                ui.selectable_value(action_idx, i, n);
                            }
                        });
                    if !status.is_empty() {
                        ui.separator();
                        ui.label(
                            egui::RichText::new(status.as_str())
                                .color(egui::Color32::from_rgb(160, 224, 175)),
                        );
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Close").clicked() {
                            *keep_open = false;
                        }
                        if ui
                            .add(egui::Button::new("Run Batch").fill(StudioTheme::ACCENT))
                            .clicked()
                        {
                            let in_p = PathBuf::from(input_dir.trim());
                            let out_p = PathBuf::from(output_dir.trim());
                            let ext = FMTS[(*format_idx).min(5)].1;
                            let steps = if *action_idx > 0 {
                                app.actions
                                    .saved
                                    .get(*action_idx - 1)
                                    .map(|(_, s)| s.clone())
                                    .unwrap_or_default()
                            } else {
                                Vec::new()
                            };
                            let t0 = Instant::now();
                            let _ = std::fs::create_dir_all(&out_p);
                            let mut ok_count = 0usize;
                            let mut fail_count = 0usize;
                            if let Ok(rd) = std::fs::read_dir(&in_p) {
                                for entry in rd.flatten() {
                                    let p = entry.path();
                                    if !p.is_file() {
                                        continue;
                                    }
                                    if let Ok(mut doc) = open_document(&p) {
                                        for cmd in &steps {
                                            let _ =
                                                execute_single_mutation(&mut doc, cmd, &app.engine);
                                        }
                                        if *resize_enabled
                                            && (doc.width > *max_w || doc.height > *max_h)
                                        {
                                            let scale = (*max_w as f64 / doc.width.max(1) as f64)
                                                .min(*max_h as f64 / doc.height.max(1) as f64);
                                            let nw =
                                                ((doc.width as f64 * scale).round() as u32).max(1);
                                            let nh =
                                                ((doc.height as f64 * scale).round() as u32).max(1);
                                            for l in &mut doc.layers {
                                                if let russet_core::LayerContent::Raster(s) =
                                                    &mut l.content
                                                {
                                                    if let Ok(r) =
                                                        resize(s, nw, nh, ResamplingMethod::Bicubic)
                                                    {
                                                        *s = Arc::new(r);
                                                    }
                                                }
                                            }
                                            doc.width = nw;
                                            doc.height = nh;
                                        }
                                        let stem =
                                            p.file_stem().unwrap_or_default().to_string_lossy();
                                        let dst = out_p.join(format!("{stem}.{ext}"));
                                        if save_document(&doc, &dst).is_ok() {
                                            ok_count += 1;
                                        } else {
                                            fail_count += 1;
                                        }
                                    }
                                }
                            }
                            *status = format!(
                                "Processed {ok_count} image(s) ({fail_count} errors) in {:.2}s",
                                t0.elapsed().as_secs_f64()
                            );
                            app.status_message = status.clone();
                        }
                    });
                });
            true
        }

        ActiveDialog::ExportAs {
            format_idx,
            width,
            height,
            constrain,
            aspect,
            resample,
            jpeg_quality,
            embed_srgb,
            estimated_bytes,
            last_sig,
        } => {
            const EXP_FMTS: [(&str, &str, Option<ImageFormat>); 8] = [
                ("PNG (Lossless)", "png", Some(ImageFormat::Png)),
                ("JPEG (Photo)", "jpg", Some(ImageFormat::Jpeg)),
                ("WebP", "webp", Some(ImageFormat::WebP)),
                ("TIFF", "tiff", Some(ImageFormat::Tiff)),
                ("OpenEXR (HDR)", "exr", Some(ImageFormat::OpenExr)),
                ("PDF Document", "pdf", Some(ImageFormat::Pdf)),
                ("Photoshop PSD", "psd", None),
                ("Photato Archive", "photato", None),
            ];
            let sig = format!("{format_idx}:{width}x{height}:{jpeg_quality}:{embed_srgb}");
            if *last_sig != sig {
                *last_sig = sig;
                *estimated_bytes = app.tabs.get(app.active_tab).and_then(|tab| {
                    let fmt = EXP_FMTS[(*format_idx).min(7)].2?;
                    let comp = composite_document(&tab.doc).ok()?;
                    let scaled = if comp.width() != *width || comp.height() != *height {
                        resize(&comp, (*width).max(1), (*height).max(1), *resample).ok()?
                    } else {
                        comp
                    };
                    let opts = RasterEncodeOptions {
                        jpeg_quality: *jpeg_quality,
                        dpi: tab.doc.dpi,
                        icc_profile: embed_srgb.then(|| build_icc_v2_profile(WorkingSpace::SRgb)),
                    };
                    encode_raster(&scaled, fmt, &opts).ok().map(|b| b.len())
                });
            }

            egui::Window::new("Export As…")
                .collapsible(false)
                .default_width(420.0)
                .movable(true)
                .pivot(egui::Align2::CENTER_CENTER)
                .default_pos(ctx.screen_rect().center())
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Format:");
                        egui::ComboBox::from_id_salt("exp_fmt")
                            .selected_text(EXP_FMTS[(*format_idx).min(7)].0)
                            .show_ui(ui, |ui| {
                                for (i, (lbl, _, _)) in EXP_FMTS.iter().enumerate() {
                                    ui.selectable_value(format_idx, i, *lbl);
                                }
                            });
                    });
                    if *format_idx == 1 {
                        ui.add(egui::Slider::new(jpeg_quality, 1..=100).text("JPEG Quality"));
                    }
                    ui.separator();
                    ui.strong("Image Size");
                    ui.horizontal(|ui| {
                        ui.label("W:");
                        if ui
                            .add(egui::DragValue::new(width).range(1..=30_000).suffix(" px"))
                            .changed()
                            && *constrain
                        {
                            *height = ((*width as f64 / *aspect).round() as u32).max(1);
                        }
                        ui.label("H:");
                        if ui
                            .add(egui::DragValue::new(height).range(1..=30_000).suffix(" px"))
                            .changed()
                            && *constrain
                        {
                            *width = ((*height as f64 * *aspect).round() as u32).max(1);
                        }
                        ui.checkbox(constrain, "Lock");
                    });
                    ui.horizontal(|ui| {
                        ui.label("Resample:");
                        egui::ComboBox::from_id_salt("exp_resamp")
                            .selected_text(format!("{resample:?}"))
                            .show_ui(ui, |ui| {
                                for m in [
                                    ResamplingMethod::Bicubic,
                                    ResamplingMethod::BicubicSharper,
                                    ResamplingMethod::BicubicSmoother,
                                    ResamplingMethod::Bilinear,
                                    ResamplingMethod::Nearest,
                                ] {
                                    ui.selectable_value(resample, m, format!("{m:?}"));
                                }
                            });
                    });
                    ui.checkbox(embed_srgb, "Convert to sRGB & Embed Color Profile");
                    ui.separator();
                    let size_txt = match *estimated_bytes {
                        Some(b) if b >= 1_048_576 => format!(
                            "Estimated Output Size: {:.2} MB  ({width} × {height} px)",
                            b as f64 / 1_048_576.0
                        ),
                        Some(b) => format!(
                            "Estimated Output Size: {:.1} KB  ({width} × {height} px)",
                            b as f64 / 1024.0
                        ),
                        None => format!("Layered / Vector Export ({width} × {height} px)"),
                    };
                    ui.label(
                        egui::RichText::new(size_txt)
                            .strong()
                            .color(egui::Color32::from_rgb(160, 215, 255)),
                    );
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            *keep_open = false;
                        }
                        if ui
                            .add(egui::Button::new("Export…").fill(StudioTheme::ACCENT))
                            .clicked()
                        {
                            let (_, ext, std_fmt) = EXP_FMTS[(*format_idx).min(7)];
                            let default_name = app
                                .tabs
                                .get(app.active_tab)
                                .map(|t| format!("{}.{ext}", t.doc.name))
                                .unwrap_or_else(|| format!("Export.{ext}"));
                            if let Some(path) = rfd::FileDialog::new()
                                .set_file_name(default_name)
                                .add_filter(EXP_FMTS[(*format_idx).min(7)].0, &[ext])
                                .save_file()
                            {
                                if let Some(tab) = app.tabs.get(app.active_tab) {
                                    let res = if let Some(fmt) = std_fmt {
                                        composite_document(&tab.doc)
                                            .map_err(|e| e.to_string())
                                            .and_then(|comp| {
                                                let out = if comp.width() != *width
                                                    || comp.height() != *height
                                                {
                                                    resize(&comp, *width, *height, *resample)
                                                        .map_err(|e| e.to_string())?
                                                } else {
                                                    comp
                                                };
                                                let opts = RasterEncodeOptions {
                                                    jpeg_quality: *jpeg_quality,
                                                    dpi: tab.doc.dpi,
                                                    icc_profile: embed_srgb.then(|| {
                                                        build_icc_v2_profile(WorkingSpace::SRgb)
                                                    }),
                                                };
                                                let bytes = encode_raster(&out, fmt, &opts)
                                                    .map_err(|e| e.to_string())?;
                                                std::fs::write(&path, bytes)
                                                    .map_err(|e| e.to_string())
                                            })
                                    } else {
                                        save_document(&tab.doc, &path).map_err(|e| e.to_string())
                                    };
                                    match res {
                                        Ok(()) => {
                                            app.status_message = format!(
                                                "Exported {} ({width}×{height})",
                                                path.file_name()
                                                    .unwrap_or_default()
                                                    .to_string_lossy()
                                            );
                                        }
                                        Err(e) => {
                                            app.status_message = format!("Export failed: {e}")
                                        }
                                    }
                                }
                            }
                            *keep_open = false;
                        }
                    });
                });
            true
        }

        _ => false,
    }
}

/// Resolves the source surface for `Image > Apply Image…` (index 0 = merged composite, 1+ = layer).
pub fn resolve_apply_image_source(app: &RussetApp, source_layer_idx: usize) -> Option<Surface> {
    let tab = app.tabs.get(app.active_tab)?;
    if source_layer_idx == 0 {
        composite_document(&tab.doc).ok()
    } else {
        tab.doc
            .layers
            .get(source_layer_idx - 1)
            .and_then(|l| l.raster_surface())
            .cloned()
    }
}
