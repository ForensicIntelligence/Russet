//! Deep Photoshop Brush Dynamics engine:
//! - Dual Brush (secondary tip multiply modulation)
//! - Scattering (per-dab jitter, dual-axis scatter, count & count jitter)
//! - Texture tip modulation (procedural paper/canvas grain)
//! - Wet Edges (pigment pooling along stroke perimeter)
//! - Mixer Brush (stateful wet paint reservoir picking up and mixing canvas pigment)
//! - Paint Symmetry (Vertical, Horizontal, Dual Axis, Diagonal, Radial N, Mandala N)
//! - Sampled `.abr` brush tip stamping

use russet_core::{BrushDynamicsSpec, BrushSymmetryMode, Pixel, Surface};

/// Stateful paint reservoir for the Photoshop Mixer Brush tool.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixerReservoir {
    pub color: Pixel,
    pub remaining_load: f32,
}

impl MixerReservoir {
    pub fn loaded(color: Pixel, load: f32) -> Self {
        Self {
            color,
            remaining_load: load.clamp(0.0, 1.0),
        }
    }
}

/// Optional sampled grayscale tip bitmap (e.g., decoded from an `.abr` preset).
#[derive(Debug, Clone, PartialEq)]
pub struct SampledBrushTip {
    pub width: u32,
    pub height: u32,
    /// `0..=255` alpha coverage per pixel (`width * height`).
    pub alpha: Vec<u8>,
}

impl SampledBrushTip {
    /// Samples tip alpha bilinearly at normalized `u, v ∈ [0, 1]`.
    #[inline]
    pub fn sample(&self, u: f32, v: f32) -> f32 {
        if self.width == 0 || self.height == 0 || self.alpha.is_empty() {
            return 1.0;
        }
        let fx = (u * (self.width.saturating_sub(1)) as f32).clamp(0.0, (self.width - 1) as f32);
        let fy = (v * (self.height.saturating_sub(1)) as f32).clamp(0.0, (self.height - 1) as f32);
        let x0 = fx.floor() as u32;
        let y0 = fy.floor() as u32;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let at = |x: u32, y: u32| -> f32 {
            self.alpha[(y as usize) * (self.width as usize) + (x as usize)] as f32 / 255.0
        };
        let top = at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx;
        let bot = at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx;
        top * (1.0 - ty) + bot * ty
    }
}

/// Deterministic fast PRNG for scatter & jitter without external RNG crates.
#[inline]
fn hash_f32(seed: u64) -> f32 {
    let mut x = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    ((x >> 40) as f32) / ((1u32 << 24) as f32)
}

/// Computes all symmetry-mirrored canvas coordinates for a brush dab at `(x, y)`.
pub fn expand_symmetry_points(
    x: f32,
    y: f32,
    canvas_w: u32,
    canvas_h: u32,
    mode: BrushSymmetryMode,
    center_norm: [f32; 2],
) -> Vec<[f32; 2]> {
    let cx = center_norm[0] * canvas_w as f32;
    let cy = center_norm[1] * canvas_h as f32;
    let dx = x - cx;
    let dy = y - cy;

    match mode {
        BrushSymmetryMode::Off => vec![[x, y]],
        BrushSymmetryMode::Vertical => vec![[x, y], [cx - dx, y]],
        BrushSymmetryMode::Horizontal => vec![[x, y], [x, cy - dy]],
        BrushSymmetryMode::DualAxis => {
            vec![[x, y], [cx - dx, y], [x, cy - dy], [cx - dx, cy - dy]]
        }
        BrushSymmetryMode::Diagonal => vec![[x, y], [cx + dy, cy + dx]],
        BrushSymmetryMode::Radial(n) => {
            let count = n.clamp(2, 16);
            let mut pts = Vec::with_capacity(count as usize);
            for i in 0..count {
                let a = (i as f32) * std::f32::consts::TAU / (count as f32);
                let (s, c) = a.sin_cos();
                pts.push([cx + dx * c - dy * s, cy + dx * s + dy * c]);
            }
            pts
        }
        BrushSymmetryMode::Mandala(n) => {
            let count = n.clamp(2, 12);
            let mut pts = Vec::with_capacity((count * 2) as usize);
            for i in 0..count {
                let a = (i as f32) * std::f32::consts::TAU / (count as f32);
                let (s, c) = a.sin_cos();
                pts.push([cx + dx * c - dy * s, cy + dx * s + dy * c]);
                pts.push([cx - dx * c - dy * s, cy - dx * s + dy * c]);
            }
            pts
        }
    }
}

/// Procedural value-noise texture modulation (`0.0..=1.0`) for Brush Texture dynamics.
#[inline]
fn brush_texture_sample(x: f32, y: f32, scale: f32) -> f32 {
    let s = scale.max(0.1) * 0.12;
    let fx = x * s;
    let fy = y * s;
    let v = ((fx.sin() * fy.cos()) * 0.5 + 0.5) * 0.65
        + (((fx * 2.3 + 1.7).cos() * (fy * 2.1 - 0.9).sin()) * 0.5 + 0.5) * 0.35;
    v.clamp(0.0, 1.0)
}

/// Paints a single full-dynamics brush dab onto `surface` (supporting Symmetry, Scattering,
/// Dual Brush, Texture, Wet Edges, Mixer Brush, and optional `.abr` sampled tip).
#[allow(clippy::too_many_arguments)]
pub fn stamp_dynamic_brush_dab(
    surface: &mut Surface,
    x: f32,
    y: f32,
    radius: f32,
    hardness: f32,
    opacity: f32,
    color: Pixel,
    dynamics: &BrushDynamicsSpec,
    sampled_tip: Option<&SampledBrushTip>,
    mixer: Option<&mut MixerReservoir>,
    dab_index: u64,
) {
    let w = surface.width();
    let h = surface.height();
    let base_r = radius.max(0.5);
    let sym_points =
        expand_symmetry_points(x, y, w, h, dynamics.symmetry, dynamics.symmetry_center);

    let count_base = dynamics.scatter_count.clamp(1, 16);
    let jitter_mul =
        1.0 - dynamics.scatter_count_jitter.clamp(0.0, 1.0) * hash_f32(dab_index ^ 0xA5A5);
    let scatter_n = ((count_base as f32 * jitter_mul).round() as u32).max(1);

    // Mixer brush: pick up average canvas color under the primary center into the reservoir.
    let mut active_color = color;
    if dynamics.mixer_enabled {
        if let Some(res) = mixer {
            let ix = (x.round() as i32).clamp(0, w.saturating_sub(1) as i32) as u32;
            let iy = (y.round() as i32).clamp(0, h.saturating_sub(1) as i32) as u32;
            let under = surface.get_pixel_f32(ix, iy);
            let wet = dynamics.mixer_wet.clamp(0.0, 1.0);
            let mix = dynamics.mixer_mix.clamp(0.0, 1.0);
            if under.a > 0.01 {
                let pick = wet * 0.45;
                res.color = Pixel::new(
                    res.color.r * (1.0 - pick) + under.r * pick,
                    res.color.g * (1.0 - pick) + under.g * pick,
                    res.color.b * (1.0 - pick) + under.b * pick,
                    1.0,
                );
            }
            active_color = Pixel::new(
                res.color.r * mix + color.r * (1.0 - mix),
                res.color.g * mix + color.g * (1.0 - mix),
                res.color.b * mix + color.b * (1.0 - mix),
                color.a * dynamics.mixer_flow.clamp(0.05, 1.0),
            );
            res.remaining_load = (res.remaining_load
                - 0.015 * (1.0 - dynamics.mixer_load.clamp(0.0, 1.0)))
            .max(0.05);
        }
    }

    for (sym_i, sp) in sym_points.iter().enumerate() {
        for sc_i in 0..scatter_n {
            let seed = dab_index
                .wrapping_mul(131)
                .wrapping_add((sym_i as u64) * 31)
                .wrapping_add(sc_i as u64);
            let spread = dynamics.scatter_amount.clamp(0.0, 10.0) * base_r;
            let ox = if spread > 0.0 {
                (hash_f32(seed) * 2.0 - 1.0) * spread
            } else {
                0.0
            };
            let oy = if spread > 0.0 && dynamics.scatter_both_axes {
                (hash_f32(seed ^ 0x55AA) * 2.0 - 1.0) * spread
            } else {
                0.0
            };
            let cx = sp[0] + ox;
            let cy = sp[1] + oy;

            let x0 = ((cx - base_r - 1.0).floor() as i32).clamp(0, w as i32) as u32;
            let x1 = ((cx + base_r + 1.0).ceil() as i32).clamp(0, w as i32) as u32;
            let y0 = ((cy - base_r - 1.0).floor() as i32).clamp(0, h as i32) as u32;
            let y1 = ((cy + base_r + 1.0).ceil() as i32).clamp(0, h as i32) as u32;

            for py in y0..y1 {
                for px in x0..x1 {
                    let dx = px as f32 + 0.5 - cx;
                    let dy = py as f32 + 0.5 - cy;
                    let dist = dx.hypot(dy) / base_r;
                    if dist >= 1.0 {
                        continue;
                    }

                    let mut mask = if let Some(tip) = sampled_tip {
                        let u = (dx / (2.0 * base_r) + 0.5).clamp(0.0, 1.0);
                        let v = (dy / (2.0 * base_r) + 0.5).clamp(0.0, 1.0);
                        tip.sample(u, v)
                    } else {
                        let h_cut = hardness.clamp(0.0, 0.99);
                        if dist <= h_cut {
                            1.0
                        } else {
                            let t = ((dist - h_cut) / (1.0 - h_cut)).clamp(0.0, 1.0);
                            0.5 + 0.5 * (t * std::f32::consts::PI).cos()
                        }
                    };

                    // Dual Brush: multiply by offset secondary tip pattern.
                    if dynamics.dual_brush_enabled {
                        let dr = (base_r * dynamics.dual_size_ratio.clamp(0.15, 1.5)).max(1.0);
                        let step = (dr * 2.0 * dynamics.dual_spacing.clamp(0.1, 2.0)).max(2.0);
                        let lx = (px as f32).rem_euclid(step) - step * 0.5;
                        let ly = (py as f32).rem_euclid(step) - step * 0.5;
                        let d2 = (lx.hypot(ly) / dr).clamp(0.0, 1.0);
                        mask *= 1.0 - d2 * d2;
                    }

                    // Texture modulation.
                    if dynamics.texture_enabled {
                        let tex =
                            brush_texture_sample(px as f32, py as f32, dynamics.texture_scale);
                        let depth = dynamics.texture_depth.clamp(0.0, 1.0);
                        mask *= 1.0 - depth * (1.0 - tex);
                    }

                    // Wet Edges: hollow out center slightly and pool pigment along outer rim.
                    if dynamics.wet_edges {
                        let rim = ((dist - 0.65).max(0.0) / 0.35).clamp(0.0, 1.0);
                        mask *= 0.45 + 0.85 * rim;
                    }

                    let alpha = (mask * opacity.clamp(0.0, 1.0) * active_color.a).clamp(0.0, 1.0);
                    if alpha <= 1e-4 {
                        continue;
                    }

                    let dst = surface.get_pixel_f32(px, py);
                    let out_a = alpha + dst.a * (1.0 - alpha);
                    if out_a > 1e-6 {
                        let out_r =
                            (active_color.r * alpha + dst.r * dst.a * (1.0 - alpha)) / out_a;
                        let out_g =
                            (active_color.g * alpha + dst.g * dst.a * (1.0 - alpha)) / out_a;
                        let out_b =
                            (active_color.b * alpha + dst.b * dst.a * (1.0 - alpha)) / out_a;
                        surface.set_pixel_f32(px, py, Pixel::new(out_r, out_g, out_b, out_a));
                    }
                }
            }
        }
    }
}
