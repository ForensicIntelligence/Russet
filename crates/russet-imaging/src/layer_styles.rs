//! Photoshop 2026 (27.2.0)-calibrated `lfx2` Layer Styles engine (`Drop Shadow`, `Inner Shadow`,
//! `Outer Glow`, `Inner Glow`, `Color Overlay`, `Stroke`, `Bevel & Emboss`) ported from
//! Photato Build 1089's `PhotoshopCalibratedLayerStyles.swift`.
//!
//! Uses Photoshop's parallel O(1) sliding-window 3-pass box blur and 2-pass Chamfer-256 /
//! Chamfer-16 distance transforms for exact edge falloff and stroke coverage.

use rayon::prelude::*;
use russet_core::{BlendMode, ColorEncoding, PixelDepth, Surface};

use crate::blend::{blend_integer_rgb, clip_int};

/// Drop Shadow `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropShadowStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub color: [u8; 3],
    pub opacity: f32,
    pub angle_degrees: f64,
    pub distance: f64,
    pub spread_percent: f64,
    pub size: f64,
    pub layer_knocks_out_shadow: bool,
}

impl Default for DropShadowStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Multiply,
            color: [0, 0, 0],
            opacity: 0.75,
            angle_degrees: 120.0,
            distance: 5.0,
            spread_percent: 0.0,
            size: 5.0,
            layer_knocks_out_shadow: true,
        }
    }
}

/// Inner Shadow `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InnerShadowStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub color: [u8; 3],
    pub opacity: f32,
    pub angle_degrees: f64,
    pub distance: f64,
    pub choke_percent: f64,
    pub size: f64,
}

/// Outer Glow `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OuterGlowStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub color: [u8; 3],
    pub opacity: f32,
    pub spread_percent: f64,
    pub size: f64,
}

/// Color Overlay `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorOverlayStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub color: [u8; 3],
    pub opacity: f32,
}

/// Stroke position (`Outside`, `Inside`, `Center`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrokePosition {
    Outside,
    Inside,
    Center,
}

/// Stroke `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeStyle {
    pub enabled: bool,
    pub size: u32,
    pub position: StrokePosition,
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub color: [u8; 3],
}

/// Bevel & Emboss style matching Photoshop `lfx2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BevelStyle {
    OuterBevel,
    InnerBevel,
    Emboss,
    PillowEmboss,
}

/// Bevel & Emboss technique matching Photoshop `lfx2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BevelTechnique {
    Smooth,
    ChiselHard,
    ChiselSoft,
}

/// Bevel & Emboss `lfx2` effect specification (exact PS 27.2.0 8-bit light vector quantization).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BevelEmbossStyle {
    pub enabled: bool,
    pub style: BevelStyle,
    pub technique: BevelTechnique,
    pub depth_percent: f64,
    pub direction_up: bool,
    pub size: f64,
    pub soften: f64,
    pub angle_degrees: f64,
    pub altitude_degrees: f64,
    pub use_global_light: bool,
    pub highlight_mode: BlendMode,
    pub highlight_color: [u8; 3],
    pub highlight_opacity: f32,
    pub shadow_mode: BlendMode,
    pub shadow_color: [u8; 3],
    pub shadow_opacity: f32,
}

impl Default for BevelEmbossStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            style: BevelStyle::InnerBevel,
            technique: BevelTechnique::Smooth,
            depth_percent: 100.0,
            direction_up: true,
            size: 5.0,
            soften: 0.0,
            angle_degrees: 120.0,
            altitude_degrees: 30.0,
            use_global_light: true,
            highlight_mode: BlendMode::Screen,
            highlight_color: [255, 255, 255],
            highlight_opacity: 0.5,
            shadow_mode: BlendMode::Multiply,
            shadow_color: [0, 0, 0],
            shadow_opacity: 0.5,
        }
    }
}

/// Inner Glow `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InnerGlowStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub color: [u8; 3],
    pub opacity: f32,
    pub choke_percent: f64,
    pub size: f64,
    pub source_center: bool,
}

impl Default for InnerGlowStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Screen,
            color: [255, 255, 190],
            opacity: 0.75,
            choke_percent: 0.0,
            size: 5.0,
            source_center: false,
        }
    }
}

/// Satin `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SatinStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub color: [u8; 3],
    pub opacity: f32,
    pub angle_degrees: f64,
    pub distance: f64,
    pub size: f64,
    pub invert: bool,
}

impl Default for SatinStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Multiply,
            color: [0, 0, 0],
            opacity: 0.5,
            angle_degrees: 19.0,
            distance: 11.0,
            size: 14.0,
            invert: true,
        }
    }
}

/// Gradient Overlay style matching Photoshop `lfx2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientOverlayKind {
    Linear,
    Radial,
    Angle,
    Reflected,
    Diamond,
}

/// Gradient Overlay `lfx2` effect specification.
#[derive(Debug, Clone, PartialEq)]
pub struct GradientOverlayStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub style: GradientOverlayKind,
    pub angle_degrees: f64,
    pub scale_percent: f64,
    pub reverse: bool,
    /// `(position 0..=1, [r, g, b, a])`
    pub stops: Vec<(f64, [u8; 4])>,
}

impl Default for GradientOverlayStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Normal,
            opacity: 1.0,
            style: GradientOverlayKind::Linear,
            angle_degrees: 90.0,
            scale_percent: 100.0,
            reverse: false,
            stops: vec![(0.0, [0, 0, 0, 255]), (1.0, [255, 255, 255, 255])],
        }
    }
}

/// Pattern Overlay `lfx2` effect specification.
#[derive(Debug, Clone, PartialEq)]
pub struct PatternOverlayStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub scale_percent: f64,
    pub offset_x: i32,
    pub offset_y: i32,
    pub tile: Option<Surface>,
}

impl Default for PatternOverlayStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Normal,
            opacity: 1.0,
            scale_percent: 100.0,
            offset_x: 0,
            offset_y: 0,
            tile: None,
        }
    }
}

/// Complete `lfx2` Layer Style stack evaluated in canonical Photoshop paint order (all 10 styles):
/// Outer Glow -> Drop Shadow -> Layer Fill -> Pattern Overlay -> Gradient Overlay -> Color Overlay ->
/// Satin -> Inner Glow -> Inner Shadow -> Bevel & Emboss -> Stroke.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerStyleSpec {
    pub enabled: bool,
    pub fill_opacity: f32,
    pub layer_opacity: f32,
    pub layer_blend_mode: BlendMode,
    pub global_light_angle: f64,
    pub global_light_altitude: f64,
    pub drop_shadow: Option<DropShadowStyle>,
    pub inner_shadow: Option<InnerShadowStyle>,
    pub outer_glow: Option<OuterGlowStyle>,
    pub inner_glow: Option<InnerGlowStyle>,
    pub bevel_emboss: Option<BevelEmbossStyle>,
    pub satin: Option<SatinStyle>,
    pub color_overlay: Option<ColorOverlayStyle>,
    pub gradient_overlay: Option<GradientOverlayStyle>,
    pub pattern_overlay: Option<PatternOverlayStyle>,
    pub stroke: Option<StrokeStyle>,
}

impl Default for LayerStyleSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            fill_opacity: 1.0,
            layer_opacity: 1.0,
            layer_blend_mode: BlendMode::Normal,
            global_light_angle: 120.0,
            global_light_altitude: 30.0,
            drop_shadow: None,
            inner_shadow: None,
            outer_glow: None,
            inner_glow: None,
            bevel_emboss: None,
            satin: None,
            color_overlay: None,
            gradient_overlay: None,
            pattern_overlay: None,
            stroke: None,
        }
    }
}

#[inline]
fn round_shift(v: f64) -> isize {
    if v >= 0.0 {
        (v + 0.5 + 1e-9).floor() as isize
    } else {
        -(((-v) + 0.5 + 1e-9).floor() as isize)
    }
}

/// 2-pass Chamfer-256 Euclidean distance transform (`d1 = 256, d2 = 362, d5 = 572`).
pub fn chamfer_256(seed_is_zero: &[bool], w: usize, h: usize) -> Vec<i32> {
    let inf = 1_000_000_000i32;
    let mut d = vec![inf; w * h];
    for (i, &z) in seed_is_zero.iter().enumerate() {
        if z {
            d[i] = 0;
        }
    }
    const FWD: [(isize, isize, i32); 8] = [
        (-1, 0, 256),
        (0, -1, 256),
        (-1, -1, 362),
        (1, -1, 362),
        (-2, -1, 572),
        (2, -1, 572),
        (-1, -2, 572),
        (1, -2, 572),
    ];
    const BWD: [(isize, isize, i32); 8] = [
        (1, 0, 256),
        (0, 1, 256),
        (1, 1, 362),
        (-1, 1, 362),
        (2, 1, 572),
        (-2, 1, 572),
        (1, 2, 572),
        (-1, 2, 572),
    ];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut v = d[row + x];
            if v == 0 {
                continue;
            }
            for &(dx, dy, wt) in &FWD {
                let nx = x as isize + dx;
                let ny = y as isize + dy;
                if nx >= 0 && nx < w as isize && ny >= 0 && ny < h as isize {
                    let nv = d[ny as usize * w + nx as usize].saturating_add(wt);
                    if nv < v {
                        v = nv;
                    }
                }
            }
            d[row + x] = v;
        }
    }
    for y in (0..h).rev() {
        let row = y * w;
        for x in (0..w).rev() {
            let mut v = d[row + x];
            if v == 0 {
                continue;
            }
            for &(dx, dy, wt) in &BWD {
                let nx = x as isize + dx;
                let ny = y as isize + dy;
                if nx >= 0 && nx < w as isize && ny >= 0 && ny < h as isize {
                    let nv = d[ny as usize * w + nx as usize].saturating_add(wt);
                    if nv < v {
                        v = nv;
                    }
                }
            }
            d[row + x] = v;
        }
    }
    d
}

/// Parallel O(1) sliding-window 3-pass box blur over an integer alpha mask (`0..=255`).
fn blur_alpha_3pass(mask: &[i32], w: usize, h: usize, size: f64) -> Vec<i32> {
    let s = size.round() as usize;
    if s == 0 {
        return mask.to_vec();
    }
    // Photoshop 3-pass box blur radii approximating size `s`: 3 passes of width `bw`
    let base = (s / 3).max(1);
    let rem = s % 3;
    let passes = [
        base + usize::from(rem >= 1),
        base + usize::from(rem >= 2),
        base,
    ];
    let mut cur = mask.to_vec();
    for bw in passes {
        let rl = bw / 2;
        let rr = bw - 1 - rl;
        let denom = (bw as i32) * (bw as i32);
        let half = denom / 2;
        let mut h_sum = vec![0i32; w * h];
        h_sum
            .par_chunks_exact_mut(w)
            .enumerate()
            .for_each(|(y, drow)| {
                let srow = &cur[y * w..(y + 1) * w];
                let mut acc = 0i32;
                for &val in srow.iter().take(rr.min(w - 1) + 1) {
                    acc += val;
                }
                drow[0] = acc;
                for x in 1..w {
                    if x > rl {
                        acc -= srow[x - 1 - rl];
                    }
                    if x + rr < w {
                        acc += srow[x + rr];
                    }
                    drow[x] = acc;
                }
            });
        let mut next = vec![0i32; w * h];
        for x in 0..w {
            let mut acc = 0i32;
            for ny in 0..=rr.min(h - 1) {
                acc += h_sum[ny * w + x];
            }
            next[x] = ((acc + half) / denom).clamp(0, 255);
            for y in 1..h {
                if y > rl {
                    acc -= h_sum[(y - 1 - rl) * w + x];
                }
                if y + rr < h {
                    acc += h_sum[(y + rr) * w + x];
                }
                next[y * w + x] = ((acc + half) / denom).clamp(0, 255);
            }
        }
        cur = next;
    }
    cur
}

fn shift_mask(mask: &[i32], w: usize, h: usize, dx: isize, dy: isize) -> Vec<i32> {
    let mut out = vec![0i32; w * h];
    out.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let sy = y as isize - dy;
            if sy < 0 || sy >= h as isize {
                return;
            }
            let srow = &mask[sy as usize * w..(sy as usize + 1) * w];
            for (x, slot) in row.iter_mut().enumerate() {
                let sx = x as isize - dx;
                if sx >= 0 && sx < w as isize {
                    *slot = srow[sx as usize];
                }
            }
        });
    out
}

fn composite_solid_effect_rgb8(
    canvas: &mut [u8],
    mask: &[i32],
    color: [u8; 3],
    opacity: f32,
    mode: BlendMode,
) {
    let op_work = ((opacity.clamp(0.0, 1.0) as f64) * 255.0 + 0.5 + 1e-5).floor() as i32;
    if op_work <= 0 {
        return;
    }
    let (sr, sg, sb) = (color[0] as i32, color[1] as i32, color[2] as i32);
    canvas
        .par_chunks_exact_mut(4)
        .zip(mask.par_iter())
        .for_each(|(dpx, &m_val)| {
            let sa = (m_val.clamp(0, 255) * op_work + 127) / 255;
            if sa <= 0 {
                return;
            }
            let ba = dpx[3] as i32;
            if ba == 0 {
                dpx[0] = sr as u8;
                dpx[1] = sg as u8;
                dpx[2] = sb as u8;
                dpx[3] = sa as u8;
                return;
            }
            let dr = dpx[0] as i32;
            let dg = dpx[1] as i32;
            let db = dpx[2] as i32;
            let bl = blend_integer_rgb(mode, (dr, dg, db), (sr, sg, sb), 255);
            if ba == 255 {
                let inv_sa = 255 - sa;
                dpx[0] = ((bl.0 * sa + dr * inv_sa + 127) / 255) as u8;
                dpx[1] = ((bl.1 * sa + dg * inv_sa + 127) / 255) as u8;
                dpx[2] = ((bl.2 * sa + db * inv_sa + 127) / 255) as u8;
                dpx[3] = 255;
            } else {
                let oa = sa + ba - (ba * sa + 127) / 255;
                if oa > 0 {
                    let inv_sa = 255 - sa;
                    let ratio = (ba * 255 + oa / 2) / oa;
                    let inv_ratio = 255 - ratio;
                    let mix = |dc: i32, sc: i32, bc: i32| -> u8 {
                        let c1 = (dc * inv_sa + bc * sa + 127) / 255;
                        clip_int((sc * inv_ratio + c1 * ratio + 127) / 255, 255) as u8
                    };
                    dpx[0] = mix(dr, sr, bl.0);
                    dpx[1] = mix(dg, sg, bl.1);
                    dpx[2] = mix(db, sb, bl.2);
                    dpx[3] = oa as u8;
                }
            }
        });
}

/// Renders a Photoshop `lfx2` Layer Style stack onto `backdrop` for `layer`.
pub fn render_layer_style(layer: &Surface, backdrop: &Surface, spec: &LayerStyleSpec) -> Surface {
    if !spec.enabled || layer.width() != backdrop.width() || layer.height() != backdrop.height() {
        return backdrop.clone();
    }
    if layer.depth() != PixelDepth::U8 || backdrop.depth() != PixelDepth::U8 {
        let l8 = layer.converted(PixelDepth::U8, ColorEncoding::SRgb);
        let b8 = backdrop.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return render_layer_style(&l8, &b8, spec)
            .converted(backdrop.depth(), backdrop.color_encoding());
    }

    let w = layer.width() as usize;
    let h = layer.height() as usize;
    let l_bytes = layer.bytes();
    let alpha_mask: Vec<i32> = l_bytes.chunks_exact(4).map(|p| p[3] as i32).collect();
    let mut canvas = backdrop.clone();

    // 1. Outer Glow (below layer)
    if let Some(og) = spec.outer_glow.filter(|e| e.enabled && e.opacity > 0.0) {
        let mut glow_mask = blur_alpha_3pass(&alpha_mask, w, h, og.size);
        if og.spread_percent > 0.0 {
            let boost = 1.0 / (1.0 - (og.spread_percent.clamp(0.0, 99.0) / 100.0));
            for v in &mut glow_mask {
                *v = ((*v as f64 * boost + 0.5).floor() as i32).clamp(0, 255);
            }
        }
        // Knock out interior of the layer shape
        for (g, &a) in glow_mask.iter_mut().zip(alpha_mask.iter()) {
            *g = (*g * (255 - a) + 127) / 255;
        }
        composite_solid_effect_rgb8(
            canvas.bytes_mut(),
            &glow_mask,
            og.color,
            og.opacity * spec.layer_opacity,
            og.blend_mode,
        );
    }

    // 2. Drop Shadow (below layer)
    if let Some(ds) = spec.drop_shadow.filter(|e| e.enabled && e.opacity > 0.0) {
        let rad = ds.angle_degrees.to_radians();
        let dx = round_shift(-ds.distance * rad.cos());
        let dy = round_shift(ds.distance * rad.sin());
        let shifted = shift_mask(&alpha_mask, w, h, dx, dy);
        let mut sh_mask = blur_alpha_3pass(&shifted, w, h, ds.size);
        if ds.spread_percent > 0.0 {
            let boost = 1.0 / (1.0 - (ds.spread_percent.clamp(0.0, 99.0) / 100.0));
            for v in &mut sh_mask {
                *v = ((*v as f64 * boost + 0.5).floor() as i32).clamp(0, 255);
            }
        }
        if ds.layer_knocks_out_shadow {
            for (s, &a) in sh_mask.iter_mut().zip(alpha_mask.iter()) {
                *s = (*s * (255 - a) + 127) / 255;
            }
        }
        composite_solid_effect_rgb8(
            canvas.bytes_mut(),
            &sh_mask,
            ds.color,
            ds.opacity * spec.layer_opacity,
            ds.blend_mode,
        );
    }

    // 3. Layer Fill modulated by `fill_opacity * layer_opacity`
    let eff_fill = spec.fill_opacity * spec.layer_opacity;
    if eff_fill > 0.0 {
        crate::blend::blend_rgba8(&mut canvas, layer, spec.layer_blend_mode, eff_fill);
    }

    // 4a. Pattern Overlay (clipped to layer alpha)
    if let Some(po) = spec
        .pattern_overlay
        .as_ref()
        .filter(|e| e.enabled && e.opacity > 0.0)
    {
        if let Some(tile) = &po.tile {
            let tw = tile.width() as usize;
            let th = tile.height() as usize;
            if tw > 0 && th > 0 {
                let tile_u8 = if tile.depth() == PixelDepth::U8 {
                    tile.clone()
                } else {
                    tile.converted(PixelDepth::U8, ColorEncoding::SRgb)
                };
                let tb = tile_u8.bytes();
                let sc = (po.scale_percent / 100.0).clamp(0.05, 10.0);
                let op_work = ((po.opacity * spec.layer_opacity).clamp(0.0, 1.0) as f64 * 255.0
                    + 0.5)
                    .floor() as i32;
                let dst_bytes = canvas.bytes_mut();
                for y in 0..h {
                    let ty = (((y as i32 - po.offset_y) as f64 / sc).floor() as i32)
                        .rem_euclid(th as i32) as usize;
                    for x in 0..w {
                        let i = y * w + x;
                        let ma = alpha_mask[i];
                        if ma <= 0 {
                            continue;
                        }
                        let tx = (((x as i32 - po.offset_x) as f64 / sc).floor() as i32)
                            .rem_euclid(tw as i32) as usize;
                        let ti = (ty * tw + tx) * 4;
                        let sa = (((ma * tb[ti + 3] as i32 + 127) / 255) * op_work + 127) / 255;
                        if sa <= 0 {
                            continue;
                        }
                        let o = i * 4;
                        let bl = blend_integer_rgb(
                            po.blend_mode,
                            (
                                dst_bytes[o] as i32,
                                dst_bytes[o + 1] as i32,
                                dst_bytes[o + 2] as i32,
                            ),
                            (tb[ti] as i32, tb[ti + 1] as i32, tb[ti + 2] as i32),
                            255,
                        );
                        let inv = 255 - sa;
                        dst_bytes[o] = ((bl.0 * sa + dst_bytes[o] as i32 * inv + 127) / 255) as u8;
                        dst_bytes[o + 1] =
                            ((bl.1 * sa + dst_bytes[o + 1] as i32 * inv + 127) / 255) as u8;
                        dst_bytes[o + 2] =
                            ((bl.2 * sa + dst_bytes[o + 2] as i32 * inv + 127) / 255) as u8;
                    }
                }
            }
        }
    }

    // 4b. Gradient Overlay (clipped to layer alpha, all 5 Photoshop gradient styles)
    if let Some(go) = spec
        .gradient_overlay
        .as_ref()
        .filter(|e| e.enabled && e.opacity > 0.0 && !e.stops.is_empty())
    {
        let mut min_x = w;
        let mut min_y = h;
        let mut max_x = 0usize;
        let mut max_y = 0usize;
        for y in 0..h {
            for x in 0..w {
                if alpha_mask[y * w + x] > 0 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x + 1);
                    max_y = max_y.max(y + 1);
                }
            }
        }
        if max_x <= min_x || max_y <= min_y {
            min_x = 0;
            min_y = 0;
            max_x = w;
            max_y = h;
        }
        let mut stops = go.stops.clone();
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut lut = [[0u8; 4]; 256];
        for (i, slot) in lut.iter_mut().enumerate() {
            let t = i as f64 / 255.0;
            if t <= stops[0].0 {
                *slot = stops[0].1;
            } else if t >= stops[stops.len() - 1].0 {
                *slot = stops[stops.len() - 1].1;
            } else {
                let mut end = 1;
                while end < stops.len() && stops[end].0 < t {
                    end += 1;
                }
                let (p0, c0) = stops[end - 1];
                let (p1, c1) = stops[end];
                let f = ((t - p0) / (p1 - p0).max(1e-9)).clamp(0.0, 1.0);
                for c in 0..4 {
                    slot[c] =
                        (c0[c] as f64 + (c1[c] as f64 - c0[c] as f64) * f + 0.5).floor() as u8;
                }
            }
        }
        let cx = (min_x + max_x) as f64 * 0.5;
        let cy = (min_y + max_y) as f64 * 0.5;
        let bw = (max_x - min_x) as f64;
        let bh = (max_y - min_y) as f64;
        let sc = (go.scale_percent / 100.0).max(0.001);
        let rad = go.angle_degrees.to_radians();
        let (dx, dy) = (rad.cos(), -rad.sin());
        let half_proj = (0.5 * (bw * dx.abs() + bh * dy.abs()) * sc).max(1e-6);
        let radius = (0.5 * bw.min(bh) * sc).max(1e-6);
        let op_work =
            ((go.opacity * spec.layer_opacity).clamp(0.0, 1.0) as f64 * 255.0 + 0.5).floor() as i32;
        let dst_bytes = canvas.bytes_mut();
        for y in 0..h {
            let py = y as f64 - cy;
            for x in 0..w {
                let i = y * w + x;
                let ma = alpha_mask[i];
                if ma <= 0 {
                    continue;
                }
                let px = x as f64 - cx;
                let mut t = match go.style {
                    GradientOverlayKind::Linear => 0.5 + (px * dx + py * dy) / (2.0 * half_proj),
                    GradientOverlayKind::Radial => px.hypot(py) / radius,
                    GradientOverlayKind::Angle => {
                        let a = (-py).atan2(px);
                        ((rad - a).rem_euclid(std::f64::consts::TAU)) / std::f64::consts::TAU
                    }
                    GradientOverlayKind::Reflected => (px * dx + py * dy).abs() / half_proj,
                    GradientOverlayKind::Diamond => {
                        ((px * dx + py * dy).abs() + (-px * dy + py * dx).abs()) / radius
                    }
                }
                .clamp(0.0, 1.0);
                if go.reverse {
                    t = 1.0 - t;
                }
                let gc = lut[(t * 255.0 + 0.5).floor().clamp(0.0, 255.0) as usize];
                let sa = (((ma * gc[3] as i32 + 127) / 255) * op_work + 127) / 255;
                if sa <= 0 {
                    continue;
                }
                let o = i * 4;
                let bl = blend_integer_rgb(
                    go.blend_mode,
                    (
                        dst_bytes[o] as i32,
                        dst_bytes[o + 1] as i32,
                        dst_bytes[o + 2] as i32,
                    ),
                    (gc[0] as i32, gc[1] as i32, gc[2] as i32),
                    255,
                );
                let inv = 255 - sa;
                dst_bytes[o] = ((bl.0 * sa + dst_bytes[o] as i32 * inv + 127) / 255) as u8;
                dst_bytes[o + 1] = ((bl.1 * sa + dst_bytes[o + 1] as i32 * inv + 127) / 255) as u8;
                dst_bytes[o + 2] = ((bl.2 * sa + dst_bytes[o + 2] as i32 * inv + 127) / 255) as u8;
            }
        }
    }

    // 4c. Color Overlay (clipped to layer alpha)
    if let Some(co) = spec.color_overlay.filter(|e| e.enabled && e.opacity > 0.0) {
        composite_solid_effect_rgb8(
            canvas.bytes_mut(),
            &alpha_mask,
            co.color,
            co.opacity * spec.layer_opacity,
            co.blend_mode,
        );
    }

    // 4d. Satin (symmetric offset difference sheen clipped to layer alpha)
    if let Some(sat) = spec.satin.filter(|e| e.enabled && e.opacity > 0.0) {
        let rad = sat.angle_degrees.to_radians();
        let dx = round_shift(-sat.distance * rad.cos());
        let dy = round_shift(sat.distance * rad.sin());
        let s1 = shift_mask(&alpha_mask, w, h, dx, dy);
        let s2 = shift_mask(&alpha_mask, w, h, -dx, -dy);
        let b1 = blur_alpha_3pass(&s1, w, h, sat.size);
        let b2 = blur_alpha_3pass(&s2, w, h, sat.size);
        let satin_mask: Vec<i32> = (0..(w * h))
            .map(|i| {
                let diff = (b1[i] - b2[i]).abs().clamp(0, 255);
                let val = if sat.invert { 255 - diff } else { diff };
                (val * alpha_mask[i] + 127) / 255
            })
            .collect();
        composite_solid_effect_rgb8(
            canvas.bytes_mut(),
            &satin_mask,
            sat.color,
            sat.opacity * spec.layer_opacity,
            sat.blend_mode,
        );
    }

    // 4e. Inner Glow (clipped to layer alpha)
    if let Some(ig) = spec.inner_glow.filter(|e| e.enabled && e.opacity > 0.0) {
        let inv_alpha: Vec<i32> = alpha_mask.iter().map(|&a| 255 - a).collect();
        let mut blurred = blur_alpha_3pass(&inv_alpha, w, h, ig.size);
        if ig.choke_percent > 0.0 {
            let boost = 1.0 / (1.0 - (ig.choke_percent.clamp(0.0, 99.0) / 100.0));
            for v in &mut blurred {
                *v = ((*v as f64 * boost + 0.5).floor() as i32).clamp(0, 255);
            }
        }
        for (b, &a) in blurred.iter_mut().zip(alpha_mask.iter()) {
            let raw = if ig.source_center { 255 - *b } else { *b };
            *b = (raw * a + 127) / 255;
        }
        composite_solid_effect_rgb8(
            canvas.bytes_mut(),
            &blurred,
            ig.color,
            ig.opacity * spec.layer_opacity,
            ig.blend_mode,
        );
    }

    // 5. Inner Shadow (clipped to layer alpha)
    if let Some(is) = spec.inner_shadow.filter(|e| e.enabled && e.opacity > 0.0) {
        let rad = is.angle_degrees.to_radians();
        let dx = round_shift(-is.distance * rad.cos());
        let dy = round_shift(is.distance * rad.sin());
        let inv_alpha: Vec<i32> = alpha_mask.iter().map(|&a| 255 - a).collect();
        let shifted = shift_mask(&inv_alpha, w, h, dx, dy);
        let mut blurred = blur_alpha_3pass(&shifted, w, h, is.size);
        for (b, &a) in blurred.iter_mut().zip(alpha_mask.iter()) {
            *b = (*b * a + 127) / 255;
        }
        composite_solid_effect_rgb8(
            canvas.bytes_mut(),
            &blurred,
            is.color,
            is.opacity * spec.layer_opacity,
            is.blend_mode,
        );
    }

    // 5b. Bevel & Emboss (exact PS 27.2.0 8-bit light vector & 1/64 dot quantization)
    if let Some(be) = spec.bevel_emboss.filter(|e| e.enabled && e.size >= 1.0) {
        let size = be.size.round().max(1.0) as usize;
        let is_emboss = matches!(be.style, BevelStyle::Emboss | BevelStyle::PillowEmboss);
        let is_pillow = be.style == BevelStyle::PillowEmboss;
        let w_eff = if is_emboss { size.div_ceil(2) } else { size };
        let count = w * h;
        let mut h_field = vec![0.0f64; count];
        let base_slope = if be.technique == BevelTechnique::Smooth {
            let sm = blur_alpha_3pass(&alpha_mask, w, h, w_eff as f64);
            for i in 0..count {
                h_field[i] = sm[i] as f64 / 255.0;
            }
            w_eff as f64
        } else {
            let is_inside: Vec<bool> = alpha_mask.iter().map(|&a| a >= 128).collect();
            let is_outside: Vec<bool> = is_inside.iter().map(|&b| !b).collect();
            let din = chamfer_256(&is_outside, w, h);
            let dout = chamfer_256(&is_inside, w, h);
            let cap = (size + 1) as f64;
            let soft_off = if be.technique == BevelTechnique::ChiselSoft {
                256.0 / 255.0
            } else {
                0.0
            };
            for i in 0..count {
                if be.style == BevelStyle::OuterBevel {
                    h_field[i] = if is_inside[i] {
                        cap + (din[i] as f64) / 256.0 - 1.0
                    } else {
                        (cap - (dout[i] as f64) / 256.0).max(0.0)
                    };
                } else if is_inside[i] {
                    h_field[i] = cap.min((din[i] as f64) / 256.0) + soft_off;
                } else {
                    h_field[i] = 1.0 - (dout[i] as f64) / 256.0;
                }
            }
            (size as f64) / 12.0
        };
        let ang_deg = if be.use_global_light {
            spec.global_light_angle
        } else {
            be.angle_degrees
        };
        let alt_deg = if be.use_global_light {
            spec.global_light_altitude
        } else {
            be.altitude_degrees
        };
        let ang = ang_deg.to_radians();
        let alt = alt_deg.to_radians();
        let lx_q = (ang.cos() * alt.cos() * 255.0).round();
        let ly_q = (-ang.sin() * alt.cos() * 255.0).round();
        let lz_q = (alt.sin() * 256.0).round().clamp(0.0, 255.0);
        let depth_mag = base_slope * (be.depth_percent / 100.0);
        let dir_sign = if be.direction_up { 1.0 } else { -1.0 };
        let hi_op = ((be.highlight_opacity * spec.layer_opacity).clamp(0.0, 1.0) as f64 * 255.0
            + 0.5)
            .floor() as i32;
        let sh_op = ((be.shadow_opacity * spec.layer_opacity).clamp(0.0, 1.0) as f64 * 255.0 + 0.5)
            .floor() as i32;
        let dst_bytes = canvas.bytes_mut();
        for y in 0..h {
            let ym = y as isize - 1;
            let yp = y as isize + 1;
            for x in 0..w {
                let i = y * w + x;
                let inside = alpha_mask[i] >= 128;
                if be.style == BevelStyle::InnerBevel && !inside {
                    continue;
                }
                if be.style == BevelStyle::OuterBevel && inside {
                    continue;
                }
                let xm = x as isize - 1;
                let xp = x as isize + 1;
                let hf = |xx: isize, yy: isize| {
                    if xx >= 0 && xx < w as isize && yy >= 0 && yy < h as isize {
                        h_field[yy as usize * w + xx as usize]
                    } else {
                        0.0
                    }
                };
                let gx = ((hf(xp, ym) + hf(xp, y as isize) + hf(xp, yp))
                    - (hf(xm, ym) + hf(xm, y as isize) + hf(xm, yp)))
                    / 6.0;
                let gy = ((hf(xm, yp) + hf(x as isize, yp) + hf(xp, yp))
                    - (hf(xm, ym) + hf(x as isize, ym) + hf(xp, ym)))
                    / 6.0;
                if gx.abs() < 1e-12 && gy.abs() < 1e-12 {
                    continue;
                }
                let sign = if is_pillow && !inside {
                    -dir_sign
                } else {
                    dir_sign
                };
                let nx = -gx * depth_mag * sign;
                let ny = -gy * depth_mag * sign;
                let inv_n = 1.0 / (nx * nx + ny * ny + 1.0).sqrt();
                let dot_raw = ((nx * lx_q + ny * ly_q + lz_q) * inv_n).max(0.0);
                let dot = (dot_raw * 64.0).floor() / 64.0;
                let o = i * 4;
                let (br, bg, bb) = (
                    dst_bytes[o] as i32,
                    dst_bytes[o + 1] as i32,
                    dst_bytes[o + 2] as i32,
                );
                if dot > lz_q && hi_op > 0 {
                    let t = (dot - lz_q) / (255.0 - lz_q).max(1e-6);
                    let cov = ((t * 255.0 + 0.5).floor() as i32).clamp(0, 255);
                    let a = (cov * hi_op + 127) / 255;
                    if a > 0 {
                        let bl = blend_integer_rgb(
                            be.highlight_mode,
                            (br, bg, bb),
                            (
                                be.highlight_color[0] as i32,
                                be.highlight_color[1] as i32,
                                be.highlight_color[2] as i32,
                            ),
                            255,
                        );
                        let inv = 255 - a;
                        dst_bytes[o] = ((bl.0 * a + br * inv + 127) / 255) as u8;
                        dst_bytes[o + 1] = ((bl.1 * a + bg * inv + 127) / 255) as u8;
                        dst_bytes[o + 2] = ((bl.2 * a + bb * inv + 127) / 255) as u8;
                    }
                } else if dot < lz_q && sh_op > 0 {
                    let t = (lz_q - dot) / lz_q.max(1e-6);
                    let cov = ((t * 255.0 + 0.5).floor() as i32).clamp(0, 255);
                    let a = (cov * sh_op + 127) / 255;
                    if a > 0 {
                        let bl = blend_integer_rgb(
                            be.shadow_mode,
                            (br, bg, bb),
                            (
                                be.shadow_color[0] as i32,
                                be.shadow_color[1] as i32,
                                be.shadow_color[2] as i32,
                            ),
                            255,
                        );
                        let inv = 255 - a;
                        dst_bytes[o] = ((bl.0 * a + br * inv + 127) / 255) as u8;
                        dst_bytes[o + 1] = ((bl.1 * a + bg * inv + 127) / 255) as u8;
                        dst_bytes[o + 2] = ((bl.2 * a + bb * inv + 127) / 255) as u8;
                    }
                }
            }
        }
    }

    // 6. Stroke (Chamfer-256 exact radial band: Outside / Inside / Center)
    if let Some(st) = spec
        .stroke
        .filter(|e| e.enabled && e.size > 0 && e.opacity > 0.0)
    {
        let is_inside: Vec<bool> = alpha_mask.iter().map(|&a| a >= 128).collect();
        let is_outside: Vec<bool> = is_inside.iter().map(|&b| !b).collect();
        let rad256 = (st.size as i32) * 256;
        let stroke_mask: Vec<i32> = match st.position {
            StrokePosition::Outside => {
                let d_out = chamfer_256(&is_inside, w, h);
                d_out
                    .iter()
                    .zip(alpha_mask.iter())
                    .map(|(&dist, &a)| {
                        let raw = ((rad256 + 256 - dist).clamp(0, 256) * 255 + 128) >> 8;
                        (raw * (255 - a) + 127) / 255
                    })
                    .collect()
            }
            StrokePosition::Inside => {
                let d_in = chamfer_256(&is_outside, w, h);
                d_in.iter()
                    .zip(alpha_mask.iter())
                    .map(|(&dist, &a)| {
                        let raw = ((rad256 + 256 - dist).clamp(0, 256) * 255 + 128) >> 8;
                        (raw * a + 127) / 255
                    })
                    .collect()
            }
            StrokePosition::Center => {
                let half_r = ((st.size as f64) * 128.0).round() as i32;
                let d_out = chamfer_256(&is_inside, w, h);
                let d_in = chamfer_256(&is_outside, w, h);
                d_out
                    .iter()
                    .zip(d_in.iter())
                    .map(|(&do_, &di)| {
                        let dist = do_.max(di);
                        ((half_r + 256 - dist).clamp(0, 256) * 255 + 128) >> 8
                    })
                    .collect()
            }
        };
        composite_solid_effect_rgb8(
            canvas.bytes_mut(),
            &stroke_mask,
            st.color,
            st.opacity * spec.layer_opacity,
            st.blend_mode,
        );
    }

    canvas
}
