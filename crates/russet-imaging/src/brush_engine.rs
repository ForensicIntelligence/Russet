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

/// Photoshop-compatible Pulled-String & Catch-Up stroke smoother.
///
/// When `pulled_string` is true, the brush stays stationary inside a virtual taut string of
/// radius `radius_px` around the cursor and smoothly glides once the string pulls taut — matching
/// Photoshop's Brush Smoothing "Pulled String Mode" & "Catch-up on Stroke End".
#[derive(Debug, Clone)]
pub struct PulledStringSmoother {
    pub enabled: bool,
    pub amount: f32, // 0.0..=1.0
    pub pulled_string: bool,
    pub catch_up: bool,
    pub adjust_for_zoom: bool,
    current: Option<[f32; 2]>,
}

impl Default for PulledStringSmoother {
    fn default() -> Self {
        Self {
            enabled: false,
            amount: 0.0,
            pulled_string: false,
            catch_up: true,
            adjust_for_zoom: true,
            current: None,
        }
    }
}

impl PulledStringSmoother {
    pub fn reset(&mut self) {
        self.current = None;
    }

    /// Feeds a new raw pointer position and returns `Some([x, y])` if the brush should emit a dab.
    pub fn step(&mut self, raw: [f32; 2], zoom: f32) -> Option<[f32; 2]> {
        if !self.enabled || self.amount <= 1e-4 {
            self.current = Some(raw);
            return Some(raw);
        }
        let Some(cur) = self.current else {
            self.current = Some(raw);
            return Some(raw);
        };
        let z = if self.adjust_for_zoom {
            zoom.max(0.05)
        } else {
            1.0
        };
        if self.pulled_string {
            let string_len = (self.amount.clamp(0.0, 1.0) * 64.0) / z;
            let dx = raw[0] - cur[0];
            let dy = raw[1] - cur[1];
            let dist = dx.hypot(dy);
            if dist <= string_len {
                return None; // inside taut string dead-zone
            }
            let move_dist = dist - string_len;
            let nx = cur[0] + dx * (move_dist / dist);
            let ny = cur[1] + dy * (move_dist / dist);
            self.current = Some([nx, ny]);
            Some([nx, ny])
        } else {
            // Exponential catch-up smoothing
            let alpha = (1.0 - self.amount.clamp(0.0, 0.96)).clamp(0.04, 1.0);
            let nx = cur[0] + (raw[0] - cur[0]) * alpha;
            let ny = cur[1] + (raw[1] - cur[1]) * alpha;
            self.current = Some([nx, ny]);
            Some([nx, ny])
        }
    }

    /// Flushes remaining catch-up points when the user lifts the pen / mouse button.
    pub fn finish(&mut self, final_raw: [f32; 2]) -> Vec<[f32; 2]> {
        let mut pts = Vec::new();
        if self.enabled && self.catch_up {
            if let Some(cur) = self.current {
                let dx = final_raw[0] - cur[0];
                let dy = final_raw[1] - cur[1];
                let dist = dx.hypot(dy);
                let steps = (dist / 2.0).ceil().clamp(0.0, 32.0) as usize;
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    pts.push([cur[0] + dx * t, cur[1] + dy * t]);
                }
            }
        }
        self.current = None;
        pts
    }
}

/// Real-time tablet / Apple Pencil stylus sample (`NSEvent.pressure`, `tilt`, `rotation`).
#[derive(Debug, Clone, Copy)]
pub struct StylusDynamicsInput {
    pub pressure: f32, // 0.0..=1.0 (default 1.0 for mouse)
    pub tilt_x: f32,   // -1.0..=1.0
    pub tilt_y: f32,   // -1.0..=1.0
    pub rotation_deg: f32,
}

impl Default for StylusDynamicsInput {
    fn default() -> Self {
        Self {
            pressure: 1.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            rotation_deg: 0.0,
        }
    }
}

/// Per-dab Color Dynamics jitter (Foreground/Background mix + Hue/Saturation/Brightness jitter).
#[derive(Debug, Clone, Copy)]
pub struct ColorDynamicsJitter {
    pub enabled: bool,
    pub fg_bg_jitter: f32,      // 0.0..=1.0
    pub hue_jitter: f32,        // 0.0..=1.0 (fraction of 360°)
    pub saturation_jitter: f32, // 0.0..=1.0
    pub brightness_jitter: f32, // 0.0..=1.0
    pub background_color: Pixel,
}

impl Default for ColorDynamicsJitter {
    fn default() -> Self {
        Self {
            enabled: false,
            fg_bg_jitter: 0.0,
            hue_jitter: 0.0,
            saturation_jitter: 0.0,
            brightness_jitter: 0.0,
            background_color: Pixel::new(1.0, 1.0, 1.0, 1.0),
        }
    }
}

fn apply_color_dynamics(fg: Pixel, cd: &ColorDynamicsJitter, seed: u64) -> Pixel {
    if !cd.enabled {
        return fg;
    }
    let mut r = fg.r;
    let mut g = fg.g;
    let mut b = fg.b;
    if cd.fg_bg_jitter > 0.0 {
        let t = hash_f32(seed ^ 0x1111) * cd.fg_bg_jitter.clamp(0.0, 1.0);
        r = r * (1.0 - t) + cd.background_color.r * t;
        g = g * (1.0 - t) + cd.background_color.g * t;
        b = b * (1.0 - t) + cd.background_color.b * t;
    }
    if cd.hue_jitter > 0.0 || cd.saturation_jitter > 0.0 || cd.brightness_jitter > 0.0 {
        let mx = r.max(g).max(b);
        let mn = r.min(g).min(b);
        let d = mx - mn;
        let mut h = if d < 1e-6 {
            0.0
        } else if mx == r {
            60.0 * (((g - b) / d) % 6.0)
        } else if mx == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        if h < 0.0 {
            h += 360.0;
        }
        let mut s = if mx > 1e-6 { d / mx } else { 0.0 };
        let mut v = mx;
        h = (h + (hash_f32(seed ^ 0x2222) * 2.0 - 1.0) * 180.0 * cd.hue_jitter.clamp(0.0, 1.0))
            .rem_euclid(360.0);
        s = (s + (hash_f32(seed ^ 0x3333) * 2.0 - 1.0) * cd.saturation_jitter.clamp(0.0, 1.0))
            .clamp(0.0, 1.0);
        v = (v + (hash_f32(seed ^ 0x4444) * 2.0 - 1.0) * cd.brightness_jitter.clamp(0.0, 1.0))
            .clamp(0.0, 1.0);
        let c = v * s;
        let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
        let m = v - c;
        let (rr, gg, bb) = match (h as i32) / 60 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        r = rr + m;
        g = gg + m;
        b = bb + m;
    }
    Pixel::new(
        r.clamp(0.0, 1.0),
        g.clamp(0.0, 1.0),
        b.clamp(0.0, 1.0),
        fg.a,
    )
}

/// Full-dynamics brush dab with stylus pressure/tilt/rotation + Color Dynamics jitter.
#[allow(clippy::too_many_arguments)]
pub fn stamp_dynamic_brush_dab_ex(
    surface: &mut Surface,
    x: f32,
    y: f32,
    radius: f32,
    hardness: f32,
    opacity: f32,
    color: Pixel,
    dynamics: &BrushDynamicsSpec,
    stylus: StylusDynamicsInput,
    color_dynamics: &ColorDynamicsJitter,
    sampled_tip: Option<&SampledBrushTip>,
    mixer: Option<&mut MixerReservoir>,
    dab_index: u64,
) {
    let p = stylus.pressure.clamp(0.05, 1.0);
    let tilt_mag = stylus.tilt_x.hypot(stylus.tilt_y).clamp(0.0, 1.0);
    let eff_radius = (radius * (0.25 + 0.75 * p) * (1.0 + 0.35 * tilt_mag)).max(0.5);
    let eff_opacity = (opacity * (0.20 + 0.80 * p)).clamp(0.01, 1.0);
    let eff_color = apply_color_dynamics(color, color_dynamics, dab_index);
    stamp_dynamic_brush_dab(
        surface,
        x,
        y,
        eff_radius,
        hardness,
        eff_opacity,
        eff_color,
        dynamics,
        sampled_tip,
        mixer,
        dab_index,
    );
}

#[cfg(test)]
mod wave3_brush_tests {
    use super::*;

    #[test]
    fn pulled_string_smoother_and_stylus_color_dynamics() {
        let mut sm = PulledStringSmoother {
            enabled: true,
            amount: 0.5,
            pulled_string: true,
            catch_up: true,
            adjust_for_zoom: false,
            ..Default::default()
        };
        assert_eq!(sm.step([0.0, 0.0], 1.0), Some([0.0, 0.0]));
        // Inside 32px string dead-zone -> held stationary
        assert_eq!(sm.step([20.0, 0.0], 1.0), None);
        // Past 32px -> glides smoothly
        let moved = sm.step([50.0, 0.0], 1.0).expect("string pulled taut");
        assert!((moved[0] - 18.0).abs() < 0.01);
        let tail = sm.finish([50.0, 0.0]);
        assert!(!tail.is_empty());

        let mut surf = Surface::filled(64, 64, [255, 255, 255, 255]);
        let dyn_spec = BrushDynamicsSpec {
            wet_edges: true,
            dual_brush_enabled: true,
            texture_enabled: true,
            scatter_amount: 0.4,
            scatter_count: 2,
            ..Default::default()
        };
        let cd = ColorDynamicsJitter {
            enabled: true,
            fg_bg_jitter: 0.5,
            hue_jitter: 0.25,
            saturation_jitter: 0.2,
            brightness_jitter: 0.2,
            background_color: Pixel::new(0.1, 0.3, 0.9, 1.0),
        };
        let stylus = StylusDynamicsInput {
            pressure: 0.65,
            tilt_x: 0.3,
            tilt_y: -0.2,
            rotation_deg: 25.0,
        };
        stamp_dynamic_brush_dab_ex(
            &mut surf,
            32.0,
            32.0,
            10.0,
            0.7,
            0.9,
            Pixel::new(0.9, 0.1, 0.1, 1.0),
            &dyn_spec,
            stylus,
            &cd,
            None,
            None,
            1,
        );
        // Verify painted pixels changed from pure white
        assert!(surf
            .bytes()
            .chunks_exact(4)
            .any(|p| p[0] < 250 || p[1] < 250));
    }
}
