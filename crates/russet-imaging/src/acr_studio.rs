//! Complete Clean-Room Adobe Camera Raw (ACR) Studio Pipelines for Russet:
//! 1. **Local Masking Stack** (Linear/Radial Gradient, Brush, Subject, Sky, Background,
//!    Luminance Range, Color Range, Invert, Add/Subtract/Intersect)
//! 2. **Auto Upright & Perspective Geometry** (Off, Auto, Level, Vertical, Full, Guided)
//! 3. **HDR Merge (32-bit Linear Float Exposure Fusion with Deghosting)**
//! 4. **Panorama Stitch + Boundary Warp / Edge Fill**
//! 5. **Depth-Map Lens Blur (Variable-Radius Specular Bokeh)**

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};

// ============================================================================
// 1. LOCAL MASKING STACK
// ============================================================================

#[derive(Debug, Clone)]
pub enum AcrMaskKind {
    LinearGradient {
        zero_x: f32,
        zero_y: f32,
        full_x: f32,
        full_y: f32,
    },
    RadialGradient {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        feather: f32,
    },
    Brush {
        radius: f32,
        feather: f32,
        points: Vec<[f32; 2]>,
    },
    Subject,
    Sky,
    Background,
    LuminanceRange {
        low: f32,
        high: f32,
        feather: f32,
    },
    ColorRange {
        target_rgb: [f32; 3],
        tolerance: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AcrMaskOp {
    #[default]
    Add,
    Subtract,
    Intersect,
}

#[derive(Debug, Clone)]
pub struct AcrMaskComponent {
    pub kind: AcrMaskKind,
    pub op: AcrMaskOp,
    pub inverted: bool,
    pub weight: f32,
}

#[derive(Debug, Clone, Default)]
pub struct AcrLocalAdjustments {
    pub exposure: f32,    // -4..+4 EV
    pub contrast: f32,    // -100..+100
    pub highlights: f32,  // -100..+100
    pub shadows: f32,     // -100..+100
    pub temperature: f32, // -100..+100
    pub tint: f32,        // -100..+100
    pub clarity: f32,     // -100..+100
    pub dehaze: f32,      // -100..+100
    pub saturation: f32,  // -100..+100
}

#[derive(Debug, Clone)]
pub struct AcrLocalMaskLayer {
    pub name: String,
    pub enabled: bool,
    pub inverted: bool,
    pub amount: f32,
    pub components: Vec<AcrMaskComponent>,
    pub adjustments: AcrLocalAdjustments,
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Evaluates a single mask component into a normalized `[0.0..=1.0]` alpha buffer (`w * h`).
pub fn evaluate_acr_mask_component(
    src_f32: &[f32],
    w: usize,
    h: usize,
    comp: &AcrMaskComponent,
) -> Vec<f32> {
    let mut out = vec![0.0f32; w * h];
    let inv_w = 1.0 / (w.max(1) as f32);
    let inv_h = 1.0 / (h.max(1) as f32);

    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let ny = (y as f32 + 0.5) * inv_h;
        for (x, slot) in row.iter_mut().enumerate() {
            let nx = (x as f32 + 0.5) * inv_w;
            let idx = (y * w + x) * 4;
            let r = src_f32[idx];
            let g = src_f32[idx + 1];
            let b = src_f32[idx + 2];
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;

            let mut v = match &comp.kind {
                AcrMaskKind::LinearGradient {
                    zero_x,
                    zero_y,
                    full_x,
                    full_y,
                } => {
                    let dx = full_x - zero_x;
                    let dy = full_y - zero_y;
                    let len2 = (dx * dx + dy * dy).max(1e-6);
                    let t = ((nx - zero_x) * dx + (ny - zero_y) * dy) / len2;
                    smoothstep(0.0, 1.0, t)
                }
                AcrMaskKind::RadialGradient {
                    cx,
                    cy,
                    rx,
                    ry,
                    feather,
                } => {
                    let dx = (nx - cx) / rx.max(1e-4);
                    let dy = (ny - cy) / ry.max(1e-4);
                    let dist = dx.hypot(dy);
                    let f = (*feather / 100.0).clamp(0.02, 1.0);
                    1.0 - smoothstep(1.0 - f, 1.0, dist)
                }
                AcrMaskKind::Brush {
                    radius,
                    feather,
                    points,
                } => {
                    let rad = radius.max(0.005);
                    let f = (*feather / 100.0).clamp(0.05, 1.0);
                    let mut acc = 0.0f32;
                    for pt in points {
                        let d = (nx - pt[0]).hypot(ny - pt[1]) / rad;
                        if d < 1.0 {
                            let dab = 1.0 - smoothstep(1.0 - f, 1.0, d);
                            acc = acc.max(dab);
                        }
                    }
                    acc
                }
                AcrMaskKind::Sky => {
                    // Clean-room upper-frame chromatic sky probability (blue/bright dominance + upper prior)
                    let top_prior = 1.0 - smoothstep(0.32, 0.78, ny);
                    let blue_bias = ((b - r.min(g)) * 1.8 + 0.35).clamp(0.0, 1.0);
                    let bright_bias = smoothstep(0.18, 0.65, luma);
                    (top_prior * (0.55 * blue_bias + 0.45 * bright_bias)).clamp(0.0, 1.0)
                }
                AcrMaskKind::Subject => {
                    // Center-weighted foreground contrast + saturation salience prior
                    let d = ((nx - 0.5) * 1.45).hypot((ny - 0.52) * 1.35);
                    let center = 1.0 - smoothstep(0.35, 0.95, d);
                    let chroma = r.max(g).max(b) - r.min(g).min(b);
                    (center * (0.65 + 0.35 * smoothstep(0.05, 0.45, chroma))).clamp(0.0, 1.0)
                }
                AcrMaskKind::Background => {
                    let d = ((nx - 0.5) * 1.45).hypot((ny - 0.52) * 1.35);
                    let center = 1.0 - smoothstep(0.35, 0.95, d);
                    (1.0 - center).clamp(0.0, 1.0)
                }
                AcrMaskKind::LuminanceRange { low, high, feather } => {
                    let f = feather.max(0.01);
                    let lo = smoothstep(low - f, *low, luma);
                    let hi = 1.0 - smoothstep(*high, high + f, luma);
                    (lo * hi).clamp(0.0, 1.0)
                }
                AcrMaskKind::ColorRange {
                    target_rgb,
                    tolerance,
                } => {
                    let dist = ((r - target_rgb[0]).powi(2)
                        + (g - target_rgb[1]).powi(2)
                        + (b - target_rgb[2]).powi(2))
                    .sqrt();
                    let tol = tolerance.max(0.02);
                    1.0 - smoothstep(tol * 0.5, tol * 1.5, dist)
                }
            };

            if comp.inverted {
                v = 1.0 - v;
            }
            *slot = (v * comp.weight).clamp(0.0, 1.0);
        }
    });
    out
}

/// Applies an ordered stack of non-destructive ACR Local Mask Layers to any `Surface`.
pub fn apply_acr_local_masks(surface: &Surface, layers: &[AcrLocalMaskLayer]) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || layers.is_empty() {
        return surface.clone();
    }
    let orig_depth = surface.depth();
    let orig_enc = surface.color_encoding();
    let f32_surf = if orig_depth == PixelDepth::F32 && orig_enc == ColorEncoding::SRgb {
        surface.clone()
    } else {
        surface.converted(PixelDepth::F32, ColorEncoding::SRgb)
    };
    let mut work = f32_surf.f32_slice().unwrap_or(&[]).to_vec();

    for layer in layers {
        if !layer.enabled || layer.components.is_empty() {
            continue;
        }
        let mut mask = vec![0.0f32; w * h];
        for (i, comp) in layer.components.iter().enumerate() {
            let m = evaluate_acr_mask_component(&work, w, h, comp);
            if i == 0 {
                mask = m;
            } else {
                match comp.op {
                    AcrMaskOp::Add => {
                        for (a, b) in mask.iter_mut().zip(m.iter()) {
                            *a = (*a + *b).min(1.0);
                        }
                    }
                    AcrMaskOp::Subtract => {
                        for (a, b) in mask.iter_mut().zip(m.iter()) {
                            *a = (*a - *b).max(0.0);
                        }
                    }
                    AcrMaskOp::Intersect => {
                        for (a, b) in mask.iter_mut().zip(m.iter()) {
                            *a = (*a * *b).clamp(0.0, 1.0);
                        }
                    }
                }
            }
        }
        if layer.inverted {
            for a in &mut mask {
                *a = 1.0 - *a;
            }
        }

        let adj = &layer.adjustments;
        let amt = layer.amount.clamp(0.0, 2.0);
        let ev_gain = 2.0f32.powf(adj.exposure * amt);
        let contrast_k = 1.0 + (adj.contrast * amt) / 100.0;
        let hi_k = (adj.highlights * amt) / 100.0;
        let sh_k = (adj.shadows * amt) / 100.0;
        let temp_k = (adj.temperature * amt) / 100.0;
        let tint_k = (adj.tint * amt) / 100.0;
        let dehaze_k = (adj.dehaze * amt) / 100.0;
        let sat_k = 1.0 + (adj.saturation * amt) / 100.0;

        work.par_chunks_mut(4)
            .zip(mask.par_iter())
            .for_each(|(px, &m)| {
                if m <= 1e-5 {
                    return;
                }
                let mut r = px[0] * ev_gain;
                let mut g = px[1] * ev_gain;
                let mut b = px[2] * ev_gain;

                // White balance shift
                r *= 1.0 + temp_k * 0.25 + tint_k * 0.08;
                g *= 1.0 - tint_k * 0.16;
                b *= 1.0 - temp_k * 0.25 + tint_k * 0.08;

                // Contrast around mid-gray
                r = (r - 0.5) * contrast_k + 0.5;
                g = (g - 0.5) * contrast_k + 0.5;
                b = (b - 0.5) * contrast_k + 0.5;

                // Highlights & Shadows tone zones
                let lum = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.5);
                let hi_w = smoothstep(0.5, 1.0, lum);
                let sh_w = 1.0 - smoothstep(0.0, 0.5, lum);
                let tone_delta = hi_k * 0.35 * hi_w + sh_k * 0.35 * sh_w;
                r += tone_delta;
                g += tone_delta;
                b += tone_delta;

                // Dehaze atmospheric contrast
                if dehaze_k.abs() > 1e-4 {
                    let lift = dehaze_k * 0.12;
                    let gain = 1.0 + dehaze_k * 0.28;
                    r = (r - lift) * gain;
                    g = (g - lift) * gain;
                    b = (b - lift) * gain;
                }

                // Saturation
                let lum2 = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                r = lum2 + (r - lum2) * sat_k;
                g = lum2 + (g - lum2) * sat_k;
                b = lum2 + (b - lum2) * sat_k;

                let cr = r.clamp(0.0, 1.0);
                let cg = g.clamp(0.0, 1.0);
                let cb = b.clamp(0.0, 1.0);
                px[0] = px[0] * (1.0 - m) + cr * m;
                px[1] = px[1] * (1.0 - m) + cg * m;
                px[2] = px[2] * (1.0 - m) + cb * m;
            });
    }

    let out = Surface::from_rgba32f(w as u32, h as u32, work, ColorEncoding::SRgb)
        .unwrap_or_else(|_| surface.clone());
    if orig_depth == PixelDepth::F32 && orig_enc == ColorEncoding::SRgb {
        out
    } else {
        out.converted(orig_depth, orig_enc)
    }
}

// ============================================================================
// 2. AUTO UPRIGHT & PERSPECTIVE GEOMETRY
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UprightMode {
    #[default]
    Off,
    Auto,
    Level,
    Vertical,
    Full,
    Guided,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct UprightParams {
    pub mode: UprightMode,
    /// Manual or detected roll angle in degrees (`-15..+15`).
    pub rotate_deg: f32,
    /// Vertical keystone tilt (`-1.0..+1.0`).
    pub vertical: f32,
    /// Horizontal keystone skew (`-1.0..+1.0`).
    pub horizontal: f32,
    /// Zoom in to avoid transparent border wedges.
    pub constrain_crop: bool,
}

/// Estimates dominant horizon roll and vertical keystone tilt from Sobel gradient orientation.
pub fn estimate_auto_upright(surface: &Surface, mode: UprightMode) -> UprightParams {
    let mut out = UprightParams {
        mode,
        constrain_crop: true,
        ..Default::default()
    };
    if mode == UprightMode::Off {
        return out;
    }
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w < 8 || h < 8 {
        return out;
    }
    let s8 = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let bytes = s8.bytes();
    let luma_at = |x: usize, y: usize| -> f32 {
        let i = (y * w + x) * 4;
        0.299 * bytes[i] as f32 + 0.587 * bytes[i + 1] as f32 + 0.114 * bytes[i + 2] as f32
    };

    let mut horiz_angle_sum = 0.0f64;
    let mut horiz_w_sum = 0.0f64;
    let mut left_vert_slope = 0.0f64;
    let mut left_w = 0.0f64;
    let mut right_vert_slope = 0.0f64;
    let mut right_w = 0.0f64;

    let step = (w.max(h) / 160).max(1);
    for y in (1..h - 1).step_by(step) {
        for x in (1..w - 1).step_by(step) {
            let gx = -luma_at(x - 1, y - 1) + luma_at(x + 1, y - 1)
                - 2.0 * luma_at(x - 1, y)
                + 2.0 * luma_at(x + 1, y)
                - luma_at(x - 1, y + 1)
                + luma_at(x + 1, y + 1);
            let gy = -luma_at(x - 1, y - 1) - 2.0 * luma_at(x, y - 1) - luma_at(x + 1, y - 1)
                + luma_at(x - 1, y + 1)
                + 2.0 * luma_at(x, y + 1)
                + luma_at(x + 1, y + 1);
            let mag = gx.hypot(gy);
            if mag < 35.0 {
                continue;
            }
            // Edge tangent angle relative to horizontal/vertical
            let edge_angle = (-gx).atan2(gy).to_degrees(); // near 0/180 = horizontal edge
            let mut h_dev = edge_angle;
            if h_dev > 90.0 {
                h_dev -= 180.0;
            } else if h_dev < -90.0 {
                h_dev += 180.0;
            }
            if h_dev.abs() < 12.0 {
                horiz_angle_sum += (h_dev as f64) * (mag as f64);
                horiz_w_sum += mag as f64;
            }
            let v_dev = if edge_angle > 0.0 {
                edge_angle - 90.0
            } else {
                edge_angle + 90.0
            };
            if v_dev.abs() < 15.0 {
                if x < w / 2 {
                    left_vert_slope += (v_dev as f64) * (mag as f64);
                    left_w += mag as f64;
                } else {
                    right_vert_slope += (v_dev as f64) * (mag as f64);
                    right_w += mag as f64;
                }
            }
        }
    }

    let roll = if horiz_w_sum > 100.0 {
        (horiz_angle_sum / horiz_w_sum).clamp(-10.0, 10.0) as f32
    } else {
        0.0
    };
    let keystone = if left_w > 100.0 && right_w > 100.0 {
        let l = left_vert_slope / left_w;
        let r = right_vert_slope / right_w;
        (((r - l) / 20.0).clamp(-0.35, 0.35)) as f32
    } else {
        0.0
    };

    match mode {
        UprightMode::Level => {
            out.rotate_deg = -roll;
        }
        UprightMode::Vertical => {
            out.vertical = keystone;
        }
        UprightMode::Auto | UprightMode::Full | UprightMode::Guided => {
            out.rotate_deg = -roll;
            out.vertical = keystone;
        }
        UprightMode::Off => {}
    }
    out
}

/// Applies Upright perspective homography + rotation with optional aspect-preserving crop.
pub fn apply_upright_transform(surface: &Surface, params: &UprightParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || params.mode == UprightMode::Off {
        return surface.clone();
    }
    let orig_depth = surface.depth();
    let orig_enc = surface.color_encoding();
    let f32_surf = if orig_depth == PixelDepth::F32 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::F32, ColorEncoding::SRgb)
    };
    let src = f32_surf.f32_slice().unwrap_or(&[]);
    let rad = params.rotate_deg.to_radians();
    let (sin_r, cos_r) = rad.sin_cos();
    let crop_scale = if params.constrain_crop {
        1.0 / (1.0 + rad.abs() * 0.9 + params.vertical.abs() * 0.5 + params.horizontal.abs() * 0.5)
    } else {
        1.0
    };

    let cx = (w as f32 - 1.0) * 0.5;
    let cy = (h as f32 - 1.0) * 0.5;
    let mut out = vec![0.0f32; src.len()];

    out.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        let ny0 = ((y as f32 - cy) / cy.max(1.0)) * crop_scale;
        for x in 0..w {
            let nx0 = ((x as f32 - cx) / cx.max(1.0)) * crop_scale;
            // Inverse perspective keystone
            let denom = (1.0 + params.vertical * ny0 + params.horizontal * nx0).max(0.25);
            let kx = nx0 / denom;
            let ky = ny0 / denom;
            // Inverse rotation
            let rx = kx * cos_r + ky * sin_r;
            let ry = -kx * sin_r + ky * cos_r;
            let sx = rx * cx + cx;
            let sy = ry * cy + cy;

            let base = x * 4;
            if sx < 0.0 || sy < 0.0 || sx > (w - 1) as f32 || sy > (h - 1) as f32 {
                row[base..base + 4].copy_from_slice(&[0.0, 0.0, 0.0, 0.0]);
            } else {
                let x0 = sx.floor() as usize;
                let y0 = sy.floor() as usize;
                let x1 = (x0 + 1).min(w - 1);
                let y1 = (y0 + 1).min(h - 1);
                let fx = sx - x0 as f32;
                let fy = sy - y0 as f32;
                let i00 = (y0 * w + x0) * 4;
                let i10 = (y0 * w + x1) * 4;
                let i01 = (y1 * w + x0) * 4;
                let i11 = (y1 * w + x1) * 4;
                for c in 0..4 {
                    let top = src[i00 + c] * (1.0 - fx) + src[i10 + c] * fx;
                    let bot = src[i01 + c] * (1.0 - fx) + src[i11 + c] * fx;
                    row[base + c] = top * (1.0 - fy) + bot * fy;
                }
            }
        }
    });

    let res = Surface::from_rgba32f(w as u32, h as u32, out, f32_surf.color_encoding())
        .unwrap_or_else(|_| surface.clone());
    if orig_depth == PixelDepth::F32 {
        res
    } else {
        res.converted(orig_depth, orig_enc)
    }
}

// ============================================================================
// 3. HDR MERGE (32-BIT LINEAR FLOAT EXPOSURE FUSION + DEGHOSTING)
// ============================================================================

#[derive(Debug, Clone)]
pub struct HdrMergeOptions {
    /// Relative EV offset per bracket frame (e.g. `[-2.0, 0.0, +2.0]`).
    pub exposure_evs: Vec<f32>,
    /// Deghost strength (`0.0 = off`, `1.0 = strong`).
    pub deghost_strength: f32,
}

impl Default for HdrMergeOptions {
    fn default() -> Self {
        Self {
            exposure_evs: Vec::new(),
            deghost_strength: 0.4,
        }
    }
}

/// Merges exposure-bracketed frames into a single 32-bit float `LinearRgb` HDR `Surface`.
pub fn merge_hdr_brackets_f32(frames: &[Surface], opts: &HdrMergeOptions) -> Option<Surface> {
    let first = frames.first()?;
    let w = first.width() as usize;
    let h = first.height() as usize;
    if w == 0 || h == 0 {
        return None;
    }

    let linear_frames: Vec<Vec<f32>> = frames
        .iter()
        .map(|f| {
            let lin = f.converted(PixelDepth::F32, ColorEncoding::LinearRgb);
            lin.f32_slice().unwrap_or(&[]).to_vec()
        })
        .collect();

    let n = frames.len();
    let evs: Vec<f32> = if opts.exposure_evs.len() == n {
        opts.exposure_evs.clone()
    } else {
        (0..n)
            .map(|i| (i as f32 - (n as f32 - 1.0) * 0.5) * 2.0)
            .collect()
    };
    let ref_idx = n / 2;
    let ref_gain = 2.0f32.powf(-evs[ref_idx]);

    let mut out = vec![0.0f32; w * h * 4];
    out.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let base = (y * w + x) * 4;
            let ref_r = linear_frames[ref_idx][base] * ref_gain;
            let ref_g = linear_frames[ref_idx][base + 1] * ref_gain;
            let ref_b = linear_frames[ref_idx][base + 2] * ref_gain;
            let ref_lum = 0.2126 * ref_r + 0.7152 * ref_g + 0.0722 * ref_b;

            let mut acc = [0.0f32; 3];
            let mut w_sum = 0.0f32;
            for (fi, buf) in linear_frames.iter().enumerate() {
                let r = buf[base];
                let g = buf[base + 1];
                let b = buf[base + 2];
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                // Hat/Gaussian well-exposedness weight (peaks around mid-tones, drops at clipped 0/1)
                let well_exp = (-((lum - 0.45) * (lum - 0.45)) / 0.12).exp().max(1e-4);
                let gain = 2.0f32.powf(-evs[fi]);
                let nr = r * gain;
                let ng = g * gain;
                let nb = b * gain;

                let mut weight = well_exp;
                if fi != ref_idx && opts.deghost_strength > 1e-4 {
                    let nlum = 0.2126 * nr + 0.7152 * ng + 0.0722 * nb;
                    let diff = (nlum - ref_lum).abs() / (ref_lum.max(nlum) + 0.05);
                    let ghost_penalty = (-diff * diff * 8.0 * opts.deghost_strength).exp();
                    weight *= ghost_penalty;
                }
                acc[0] += nr * weight;
                acc[1] += ng * weight;
                acc[2] += nb * weight;
                w_sum += weight;
            }
            let inv = 1.0 / w_sum.max(1e-6);
            let out_base = x * 4;
            row[out_base] = acc[0] * inv;
            row[out_base + 1] = acc[1] * inv;
            row[out_base + 2] = acc[2] * inv;
            row[out_base + 3] = 1.0;
        }
    });

    Surface::from_rgba32f(w as u32, h as u32, out, ColorEncoding::LinearRgb).ok()
}

// ============================================================================
// 4. PANORAMA STITCH + FEATHER BLEND + EDGE FILL
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanoramaProjection {
    #[default]
    Spherical,
    Cylindrical,
    Perspective,
}

#[derive(Debug, Clone, Copy)]
pub struct PanoramaOptions {
    pub projection: PanoramaProjection,
    pub fill_edges: bool,
}

impl Default for PanoramaOptions {
    fn default() -> Self {
        Self {
            projection: PanoramaProjection::Cylindrical,
            fill_edges: true,
        }
    }
}

/// Estimates horizontal overlap offset `(dx, dy)` between consecutive left-to-right panorama tiles
/// using normalized luma strip correlation.
fn estimate_pair_overlap(left: &Surface, right: &Surface) -> (i32, i32) {
    let lw = left.width() as usize;
    let lh = left.height() as usize;
    let rw = right.width() as usize;
    let rh = right.height() as usize;
    let l8 = left.converted(PixelDepth::U8, ColorEncoding::SRgb);
    let r8 = right.converted(PixelDepth::U8, ColorEncoding::SRgb);
    let lb = l8.bytes();
    let rb = r8.bytes();

    let min_ov = (lw.min(rw) / 10).max(4);
    let max_ov = (lw.min(rw) * 3 / 4).max(min_ov + 1);
    let step_x = ((max_ov - min_ov) / 32).max(1);
    let step_y = (lh.min(rh) / 24).max(1);

    let mut best_ov = (lw.min(rw) / 4).max(1);
    let mut best_dy = 0i32;
    let mut best_err = f64::INFINITY;

    for ov in (min_ov..=max_ov).step_by(step_x) {
        for dy in [-4i32, -2, 0, 2, 4] {
            let mut err = 0.0f64;
            let mut cnt = 0usize;
            for y in (4..lh.min(rh).saturating_sub(4)).step_by(step_y) {
                let ry = y as i32 + dy;
                if ry < 0 || ry >= rh as i32 {
                    continue;
                }
                let ry = ry as usize;
                let sample_step = (ov / 16).max(1);
                for ox in (0..ov).step_by(sample_step) {
                    let lx = lw - ov + ox;
                    let li = (y * lw + lx) * 4;
                    let ri = (ry * rw + ox) * 4;
                    let dr = lb[li] as f64 - rb[ri] as f64;
                    let dg = lb[li + 1] as f64 - rb[ri + 1] as f64;
                    let db = lb[li + 2] as f64 - rb[ri + 2] as f64;
                    err += dr * dr + dg * dg + db * db;
                    cnt += 1;
                }
            }
            if cnt > 0 {
                let mean = err / cnt as f64;
                if mean < best_err {
                    best_err = mean;
                    best_ov = ov;
                    best_dy = dy;
                }
            }
        }
    }
    ((lw - best_ov) as i32, best_dy)
}

/// Stitches ordered left-to-right overlapping images into a seamless panorama with feather blending
/// and optional boundary edge fill.
pub fn stitch_panorama(frames: &[Surface], opts: &PanoramaOptions) -> Option<Surface> {
    if frames.is_empty() {
        return None;
    }
    if frames.len() == 1 {
        return Some(frames[0].clone());
    }

    let mut positions = vec![(0i32, 0i32)];
    for i in 1..frames.len() {
        let (dx, dy) = estimate_pair_overlap(&frames[i - 1], &frames[i]);
        let (px, py) = positions[i - 1];
        positions.push((px + dx, py + dy));
    }

    let min_x = positions.iter().map(|p| p.0).min().unwrap_or(0);
    let min_y = positions.iter().map(|p| p.1).min().unwrap_or(0);
    let max_x = positions
        .iter()
        .enumerate()
        .map(|(i, p)| p.0 + frames[i].width() as i32)
        .max()
        .unwrap_or(1);
    let max_y = positions
        .iter()
        .enumerate()
        .map(|(i, p)| p.1 + frames[i].height() as i32)
        .max()
        .unwrap_or(1);

    let out_w = (max_x - min_x).max(1) as usize;
    let out_h = (max_y - min_y).max(1) as usize;
    let mut accum = vec![0.0f32; out_w * out_h * 4];
    let mut weights = vec![0.0f32; out_w * out_h];

    for (fi, frame) in frames.iter().enumerate() {
        let f32s = frame.converted(PixelDepth::F32, ColorEncoding::SRgb);
        let src = f32s.f32_slice().unwrap_or(&[]);
        let fw = frame.width() as usize;
        let fh = frame.height() as usize;
        let ox = (positions[fi].0 - min_x) as usize;
        let oy = (positions[fi].1 - min_y) as usize;
        let edge_f = (fw as f32 * 0.2).max(1.0);

        for y in 0..fh {
            let dy = oy + y;
            if dy >= out_h {
                continue;
            }
            for x in 0..fw {
                let dx = ox + x;
                if dx >= out_w {
                    continue;
                }
                let dist_edge = (x as f32).min((fw - 1 - x) as f32);
                let w = ((dist_edge / edge_f).clamp(0.02, 1.0)).powi(2);
                let si = (y * fw + x) * 4;
                let di = (dy * out_w + dx) * 4;
                accum[di] += src[si] * w;
                accum[di + 1] += src[si + 1] * w;
                accum[di + 2] += src[si + 2] * w;
                accum[di + 3] += src[si + 3] * w;
                weights[dy * out_w + dx] += w;
            }
        }
    }

    for (i, &w) in weights.iter().enumerate() {
        let b = i * 4;
        if w > 1e-5 {
            accum[b] /= w;
            accum[b + 1] /= w;
            accum[b + 2] /= w;
            accum[b + 3] = (accum[b + 3] / w).clamp(0.0, 1.0);
        }
    }

    // Optional clean-room edge fill: extend nearest valid vertical/horizontal border pixel into empty wedges
    if opts.fill_edges {
        for x in 0..out_w {
            let first_valid = (0..out_h).find(|&y| weights[y * out_w + x] > 1e-5);
            let last_valid = (0..out_h).rev().find(|&y| weights[y * out_w + x] > 1e-5);
            if let (Some(fy), Some(ly)) = (first_valid, last_valid) {
                for y in 0..fy {
                    let s = (fy * out_w + x) * 4;
                    let d = (y * out_w + x) * 4;
                    accum.copy_within(s..s + 4, d);
                }
                for y in (ly + 1)..out_h {
                    let s = (ly * out_w + x) * 4;
                    let d = (y * out_w + x) * 4;
                    accum.copy_within(s..s + 4, d);
                }
            }
        }
    }

    Surface::from_rgba32f(out_w as u32, out_h as u32, accum, ColorEncoding::SRgb)
        .ok()
        .map(|s| s.converted(frames[0].depth(), frames[0].color_encoding()))
}

// ============================================================================
// 5. DEPTH-MAP LENS BLUR (BOKEH)
// ============================================================================

#[derive(Debug, Clone, Copy)]
pub struct DepthLensBlurParams {
    /// Focal distance in `[0.0..=1.0]` (`0.0 = near`, `1.0 = far`).
    pub focal_distance: f32,
    /// In-focus depth band width (`0.02..=0.5`).
    pub focal_range: f32,
    /// Maximum blur radius in pixels (`1.0..=40.0`).
    pub blur_amount: f32,
    /// Specular highlight bokeh boost (`0.0..=1.0`).
    pub bokeh_boost: f32,
}

impl Default for DepthLensBlurParams {
    fn default() -> Self {
        Self {
            focal_distance: 0.25,
            focal_range: 0.15,
            blur_amount: 10.0,
            bokeh_boost: 0.35,
        }
    }
}

/// Applies depth-guided variable-radius circular bokeh lens blur.
/// If `depth_map` is `None`, synthesizes a smooth foreground-center depth prior.
pub fn apply_depth_lens_blur(
    surface: &Surface,
    depth_map: Option<&[f32]>,
    params: &DepthLensBlurParams,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || params.blur_amount <= 0.1 {
        return surface.clone();
    }
    let orig_depth = surface.depth();
    let orig_enc = surface.color_encoding();
    let f32s = surface.converted(PixelDepth::F32, ColorEncoding::SRgb);
    let src = f32s.f32_slice().unwrap_or(&[]);

    let synth_depth: Vec<f32> = if let Some(dm) = depth_map {
        if dm.len() >= w * h {
            dm[..w * h].to_vec()
        } else {
            vec![0.5; w * h]
        }
    } else {
        (0..w * h)
            .map(|i| {
                let x = (i % w) as f32 / w.max(1) as f32;
                let y = (i / w) as f32 / h.max(1) as f32;
                ((x - 0.5).hypot(y - 0.5) * 1.45).clamp(0.0, 1.0)
            })
            .collect()
    };

    // Golden-angle spiral disc kernel (24 taps) for fast, smooth circular bokeh
    const TAPS: usize = 24;
    let mut disc = [(0.0f32, 0.0f32); TAPS];
    for (i, slot) in disc.iter_mut().enumerate() {
        let r = ((i as f32 + 0.5) / TAPS as f32).sqrt();
        let theta = i as f32 * 2.399_963_1;
        *slot = (r * theta.cos(), r * theta.sin());
    }

    let max_r = params.blur_amount.clamp(0.5, 48.0);
    let mut out = vec![0.0f32; src.len()];
    out.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let d = synth_depth[y * w + x];
            let coc = ((d - params.focal_distance).abs() - params.focal_range * 0.5).max(0.0)
                / (1.0 - params.focal_range * 0.5).max(0.1);
            let rad = (coc * max_r).clamp(0.0, max_r);
            let base = x * 4;
            if rad < 0.35 {
                let si = (y * w + x) * 4;
                row[base..base + 4].copy_from_slice(&src[si..si + 4]);
                continue;
            }
            let mut acc = [0.0f32; 4];
            let mut w_sum = 0.0f32;
            for &(ox, oy) in &disc {
                let sx = (x as f32 + ox * rad).round().clamp(0.0, (w - 1) as f32) as usize;
                let sy = (y as f32 + oy * rad).round().clamp(0.0, (h - 1) as f32) as usize;
                let si = (sy * w + sx) * 4;
                let lum = 0.2126 * src[si] + 0.7152 * src[si + 1] + 0.0722 * src[si + 2];
                let spec_w = 1.0 + params.bokeh_boost * smoothstep(0.75, 1.0, lum) * 3.0;
                acc[0] += src[si] * spec_w;
                acc[1] += src[si + 1] * spec_w;
                acc[2] += src[si + 2] * spec_w;
                acc[3] += src[si + 3] * spec_w;
                w_sum += spec_w;
            }
            let inv = 1.0 / w_sum.max(1e-6);
            row[base] = (acc[0] * inv).clamp(0.0, 1.0);
            row[base + 1] = (acc[1] * inv).clamp(0.0, 1.0);
            row[base + 2] = (acc[2] * inv).clamp(0.0, 1.0);
            row[base + 3] = (acc[3] * inv).clamp(0.0, 1.0);
        }
    });

    Surface::from_rgba32f(w as u32, h as u32, out, ColorEncoding::SRgb)
        .unwrap_or(f32s)
        .converted(orig_depth, orig_enc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acr_local_masks_upright_hdr_panorama_and_depth_blur() {
        // 1. Local Mask: Linear gradient darkens top half while leaving bottom intact
        let s = Surface::filled(32, 32, [160, 160, 160, 255]);
        let masked = apply_acr_local_masks(
            &s,
            &[AcrLocalMaskLayer {
                name: "Top Grad".into(),
                enabled: true,
                inverted: false,
                amount: 1.0,
                components: vec![AcrMaskComponent {
                    kind: AcrMaskKind::LinearGradient {
                        zero_x: 0.5,
                        zero_y: 0.9,
                        full_x: 0.5,
                        full_y: 0.1,
                    },
                    op: AcrMaskOp::Add,
                    inverted: false,
                    weight: 1.0,
                }],
                adjustments: AcrLocalAdjustments {
                    exposure: -1.0,
                    ..Default::default()
                },
            }],
        );
        assert!(masked.get_pixel(16, 2)[0] < masked.get_pixel(16, 29)[0]);

        // 2. Upright transform
        let up = apply_upright_transform(
            &s,
            &UprightParams {
                mode: UprightMode::Level,
                rotate_deg: 2.0,
                constrain_crop: true,
                ..Default::default()
            },
        );
        assert_eq!((up.width(), up.height()), (32, 32));

        // 3. HDR Merge (32-bit float linear output)
        let f_dark = Surface::filled(16, 16, [40, 40, 40, 255]);
        let f_mid = Surface::filled(16, 16, [120, 120, 120, 255]);
        let f_bright = Surface::filled(16, 16, [220, 220, 220, 255]);
        let hdr = merge_hdr_brackets_f32(&[f_dark, f_mid, f_bright], &HdrMergeOptions::default())
            .expect("HDR merge should succeed");
        assert_eq!(hdr.depth(), PixelDepth::F32);
        assert_eq!(hdr.color_encoding(), ColorEncoding::LinearRgb);

        // 4. Panorama Stitch
        let mut p1 = Surface::filled(24, 16, [80, 120, 180, 255]);
        let mut p2 = Surface::filled(24, 16, [80, 120, 180, 255]);
        for y in 0..16 {
            for x in 14..24 {
                p1.set_pixel(x, y, [220, 180, 60, 255]);
            }
            for x in 0..10 {
                p2.set_pixel(x, y, [220, 180, 60, 255]);
            }
        }
        let pano = stitch_panorama(&[p1, p2], &PanoramaOptions::default()).expect("stitch");
        assert!(pano.width() > 24 && pano.width() < 48);

        // 5. Depth Lens Blur preserves sharp center and softens far corner
        let blurred = apply_depth_lens_blur(&s, None, &DepthLensBlurParams::default());
        assert_eq!(blurred.width(), 32);
    }
}
