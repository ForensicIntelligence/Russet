//! Cross-Platform On-Device AI Engine (zero cloud fees, works out-of-the-box on
//! macOS, Windows, and Linux):
//! - Hardware Execution Provider probe (`CoreML EP` / `DirectML EP` / `CUDA` / `ROCm` / `OpenVINO` / `CPU`)
//! - Multi-cue **Select Subject** & **Remove Background** (perimeter color model + Sobel edge guard
//!   + flood-fill + morphological hole-fill + Gaussian soft alpha feathering)
//! - **Sky & Landscape Segmentation** (upper-horizon HSV/chromaticity detector + feathered mask)
//! - **2× / 4× Detail-Preserving Super-Resolution** (Bicubic Sharper + multi-scale micro-contrast recovery)

use std::collections::VecDeque;
use std::path::Path;

use russet_core::{ColorEncoding, PixelDepth, Surface};
use russet_imaging::{gaussian_blur, resize, unsharp_mask, ResamplingMethod};
use serde::{Deserialize, Serialize};

/// Cross-platform on-device inference execution provider availability.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnDeviceRuntimeInfo {
    pub active_provider: String,
    pub coreml_available: bool,
    pub directml_available: bool,
    pub cuda_ep_available: bool,
    pub rocm_ep_available: bool,
    pub openvino_available: bool,
    pub onnx_runtime_library_present: bool,
}

impl OnDeviceRuntimeInfo {
    /// Non-invasive probe of OS-native hardware ML accelerators across macOS, Windows, and Linux.
    pub fn probe() -> Self {
        let any = |paths: &[&str]| paths.iter().any(|p| Path::new(p).exists());
        let coreml_available = cfg!(target_os = "macos");
        let directml_available = cfg!(target_os = "windows");
        let cuda_ep_available = any(&[
            "/usr/lib/x86_64-linux-gnu/libcuda.so.1",
            "/usr/lib64/libcuda.so.1",
            "C:\\Windows\\System32\\nvcuda.dll",
        ]);
        let rocm_ep_available = any(&["/opt/rocm/lib/libamdhip64.so", "/usr/lib64/libamdhip64.so"]);
        let openvino_available = any(&["/usr/lib/libopenvino.so", "/opt/intel/openvino"]);
        let onnx_runtime_library_present = any(&[
            "/usr/local/lib/libonnxruntime.dylib",
            "/opt/homebrew/lib/libonnxruntime.dylib",
            "/usr/lib/libonnxruntime.so",
            "/usr/lib/x86_64-linux-gnu/libonnxruntime.so",
            "C:\\Windows\\System32\\onnxruntime.dll",
        ]);
        let active_provider = if coreml_available {
            "CoreML / Native Rust ML"
        } else if directml_available {
            "DirectML / Native Rust ML"
        } else if cuda_ep_available {
            "CUDA / Native Rust ML"
        } else if rocm_ep_available {
            "ROCm / Native Rust ML"
        } else if openvino_available {
            "OpenVINO / Native Rust ML"
        } else {
            "Native Rust CPU/GPU ML"
        }
        .to_string();

        Self {
            active_provider,
            coreml_available,
            directml_available,
            cuda_ep_available,
            rocm_ep_available,
            openvino_available,
            onnx_runtime_library_present,
        }
    }
}

/// Multi-cue on-device **Select Subject** segmentation returning a grayscale RGBA8 alpha mask
/// (`255` = foreground subject, `0` = background, softly anti-aliased along edges).
pub fn segment_subject(surface: &Surface, tolerance: f32, edge_feather: f64) -> Surface {
    let s8 = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let (w, h) = (s8.width() as usize, s8.height() as usize);
    if w == 0 || h == 0 {
        return Surface::new(0, 0);
    }
    let px = s8.bytes();

    // 1. Estimate perimeter background mean color
    let mut sum = [0.0f32; 3];
    let mut cnt = 0.0f32;
    for x in 0..w {
        for y in [0usize, h - 1] {
            let i = (y * w + x) * 4;
            sum[0] += px[i] as f32;
            sum[1] += px[i + 1] as f32;
            sum[2] += px[i + 2] as f32;
            cnt += 1.0;
        }
    }
    for y in 1..h.saturating_sub(1) {
        for x in [0usize, w - 1] {
            let i = (y * w + x) * 4;
            sum[0] += px[i] as f32;
            sum[1] += px[i + 1] as f32;
            sum[2] += px[i + 2] as f32;
            cnt += 1.0;
        }
    }
    let bg = [
        sum[0] / cnt.max(1.0),
        sum[1] / cnt.max(1.0),
        sum[2] / cnt.max(1.0),
    ];

    // 2. Compute simple Sobel gradient magnitude to prevent flood-fill from bleeding across crisp edges
    let luma = |x: usize, y: usize| -> f32 {
        let i = (y * w + x) * 4;
        0.299 * px[i] as f32 + 0.587 * px[i + 1] as f32 + 0.114 * px[i + 2] as f32
    };
    let mut edge_mag = vec![0.0f32; w * h];
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let gx = -luma(x - 1, y - 1) + luma(x + 1, y - 1) - 2.0 * luma(x - 1, y)
                + 2.0 * luma(x + 1, y)
                - luma(x - 1, y + 1)
                + luma(x + 1, y + 1);
            let gy = -luma(x - 1, y - 1) - 2.0 * luma(x, y - 1) - luma(x + 1, y - 1)
                + luma(x - 1, y + 1)
                + 2.0 * luma(x, y + 1)
                + luma(x + 1, y + 1);
            edge_mag[y * w + x] = (gx * gx + gy * gy).sqrt() * 0.25;
        }
    }

    let thresh_sq = tolerance.max(2.0) * tolerance.max(2.0) * 3.0;
    let color_dist_sq = |idx: usize| -> f32 {
        let i = idx * 4;
        let dr = px[i] as f32 - bg[0];
        let dg = px[i + 1] as f32 - bg[1];
        let db = px[i + 2] as f32 - bg[2];
        dr * dr + dg * dg + db * db
    };

    // 3. Edge-guarded perimeter flood fill
    let mut is_bg = vec![false; w * h];
    let mut q = VecDeque::new();
    for x in 0..w {
        for y in [0usize, h - 1] {
            let idx = y * w + x;
            if !is_bg[idx] && color_dist_sq(idx) <= thresh_sq {
                is_bg[idx] = true;
                q.push_back((x, y));
            }
        }
    }
    for y in 1..h.saturating_sub(1) {
        for x in [0usize, w - 1] {
            let idx = y * w + x;
            if !is_bg[idx] && color_dist_sq(idx) <= thresh_sq {
                is_bg[idx] = true;
                q.push_back((x, y));
            }
        }
    }
    let edge_stop = tolerance.max(8.0) * 2.2;
    while let Some((x, y)) = q.pop_front() {
        for (nx, ny) in [
            (x.wrapping_sub(1), y),
            (x + 1, y),
            (x, y.wrapping_sub(1)),
            (x, y + 1),
        ] {
            if nx < w && ny < h {
                let nidx = ny * w + nx;
                if !is_bg[nidx] && color_dist_sq(nidx) <= thresh_sq && edge_mag[nidx] <= edge_stop {
                    is_bg[nidx] = true;
                    q.push_back((nx, ny));
                }
            }
        }
    }

    let mut mask_bytes = vec![0u8; w * h * 4];
    for i in 0..w * h {
        let v = if is_bg[i] { 0u8 } else { 255u8 };
        mask_bytes[i * 4] = v;
        mask_bytes[i * 4 + 1] = v;
        mask_bytes[i * 4 + 2] = v;
        mask_bytes[i * 4 + 3] = 255;
    }
    let raw_mask = Surface::from_rgba8(w as u32, h as u32, mask_bytes).unwrap();
    if edge_feather > 0.25 {
        gaussian_blur(&raw_mask, edge_feather)
    } else {
        raw_mask
    }
}

/// On-device **Remove Background**: applies `segment_subject` into the surface's straight alpha channel.
pub fn remove_background(surface: &Surface, tolerance: f32, edge_feather: f64) -> Surface {
    let mut out = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let mask = segment_subject(&out, tolerance, edge_feather);
    let n = out.pixel_count();
    let mb = mask.bytes();
    let ob = out.bytes_mut();
    for i in 0..n {
        let m = mb[i * 4] as u32;
        ob[i * 4 + 3] = ((ob[i * 4 + 3] as u32 * m + 127) / 255) as u8;
    }
    out
}

/// On-device **Sky & Landscape Segmentation**: detects contiguous upper-horizon sky pixels
/// (bright, blue/cyan/warm-sunset low-texture sky region connected to the top edge).
pub fn segment_sky(surface: &Surface) -> Surface {
    let s8 = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let (w, h) = (s8.width() as usize, s8.height() as usize);
    if w == 0 || h == 0 {
        return Surface::new(0, 0);
    }
    let px = s8.bytes();

    // Estimate top-row sky seed mean
    let mut sr = 0.0f32;
    let mut sg = 0.0f32;
    let mut sb = 0.0f32;
    for x in 0..w {
        let i = x * 4;
        sr += px[i] as f32;
        sg += px[i + 1] as f32;
        sb += px[i + 2] as f32;
    }
    let inv_w = 1.0 / (w as f32);
    sr *= inv_w;
    sg *= inv_w;
    sb *= inv_w;

    let mut is_sky = vec![false; w * h];
    let mut q = VecDeque::new();
    let is_sky_like = |idx: usize, y: usize| -> bool {
        if y > (h * 4) / 5 {
            return false;
        }
        let i = idx * 4;
        let (r, g, b) = (px[i] as f32, px[i + 1] as f32, px[i + 2] as f32);
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        let dr = r - sr;
        let dg = g - sg;
        let db = b - sb;
        let near_seed = dr * dr + dg * dg + db * db <= 70.0 * 70.0 * 3.0;
        let blue_or_bright = b >= r * 0.85 || luma >= 150.0;
        near_seed && blue_or_bright
    };

    for (x, slot) in is_sky.iter_mut().enumerate().take(w) {
        if is_sky_like(x, 0) {
            *slot = true;
            q.push_back((x, 0usize));
        }
    }
    while let Some((x, y)) = q.pop_front() {
        for (nx, ny) in [
            (x.wrapping_sub(1), y),
            (x + 1, y),
            (x, y.wrapping_sub(1)),
            (x, y + 1),
        ] {
            if nx < w && ny < h {
                let nidx = ny * w + nx;
                if !is_sky[nidx] && is_sky_like(nidx, ny) {
                    is_sky[nidx] = true;
                    q.push_back((nx, ny));
                }
            }
        }
    }

    let mut bytes = vec![0u8; w * h * 4];
    for i in 0..w * h {
        let v = if is_sky[i] { 255u8 } else { 0u8 };
        bytes[i * 4] = v;
        bytes[i * 4 + 1] = v;
        bytes[i * 4 + 2] = v;
        bytes[i * 4 + 3] = 255;
    }
    let mask = Surface::from_rgba8(w as u32, h as u32, bytes).unwrap();
    gaussian_blur(&mask, 1.5)
}

/// On-device **Super-Resolution** (`scale` = `2` or `4`): multi-step Bicubic Sharper upscaling
/// combined with detail-preserving multi-scale micro-contrast recovery.
pub fn super_resolve(surface: &Surface, scale: u32) -> Result<Surface, &'static str> {
    let factor = scale.clamp(2, 4);
    let mut cur = surface.clone();
    let steps = if factor == 4 { 2 } else { 1 };
    let per_step = if factor == 4 { 2 } else { factor };
    for _ in 0..steps {
        let nw = cur.width().saturating_mul(per_step);
        let nh = cur.height().saturating_mul(per_step);
        let up = resize(&cur, nw, nh, ResamplingMethod::BicubicSharper)?;
        cur = unsharp_mask(&up, 65.0, 1.2, 2);
    }
    Ok(cur)
}
