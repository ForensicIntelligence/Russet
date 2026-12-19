//! Procedural Render Suite (`Flame`, `Tree`, `Picture Frame`), `Vanishing Point` perspective
//! homography projection, `Image > Trap...` choke/spread trapping, `Image > Calculations...`
//! channel math, and live CMYK Soft Proofing / Gamut Warning / TAC ink-limit engine.
//!
//! Brings Russet to full functional parity with Photato's `ProceduralFlame`, `ProceduralTree`,
//! `ProceduralPictureFrame`, `VanishingEngine`, `Trap`, `Calculations`, and `SoftProof`.

use rayon::prelude::*;
use russet_core::{BlendMode, ColorEncoding, PixelDepth, Surface};

use crate::blend::blend_integer_channel;

// ---------------------------------------------------------------------------
// Deterministic Hash & Value Noise Helpers
// ---------------------------------------------------------------------------

#[inline]
fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

#[inline]
fn hash_f32(x: i32, y: i32, seed: u32) -> f32 {
    let h = hash_u32(
        (x as u32)
            .wrapping_mul(374_761_393)
            .wrapping_add((y as u32).wrapping_mul(668_265_263))
            .wrapping_add(seed.wrapping_mul(1_442_695_041)),
    );
    (h as f32) / (u32::MAX as f32)
}

fn value_noise_2d(x: f32, y: f32, seed: u32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash_f32(ix, iy, seed);
    let b = hash_f32(ix + 1, iy, seed);
    let c = hash_f32(ix, iy + 1, seed);
    let d = hash_f32(ix + 1, iy + 1, seed);
    let ab = a + (b - a) * ux;
    let cd = c + (d - c) * ux;
    ab + (cd - ab) * uy
}

fn fbm_2d(mut x: f32, mut y: f32, seed: u32, octaves: usize) -> f32 {
    let mut sum = 0.0f32;
    let mut amp = 0.5f32;
    let mut norm = 0.0f32;
    for o in 0..octaves {
        sum += amp * value_noise_2d(x, y, seed.wrapping_add(o as u32 * 97));
        norm += amp;
        x *= 2.03;
        y *= 2.03;
        amp *= 0.5;
    }
    if norm > 0.0 {
        sum / norm
    } else {
        0.5
    }
}

#[inline]
fn screen_blend_channel(dst: u8, src: f32) -> u8 {
    let d = dst as f32 / 255.0;
    let s = src.clamp(0.0, 1.0);
    let out = 1.0 - (1.0 - d) * (1.0 - s);
    (out * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8
}

#[inline]
fn alpha_over_rgba8(dst: &mut [u8], r: f32, g: f32, b: f32, a: f32) {
    let sa = a.clamp(0.0, 1.0);
    if sa <= 1e-4 {
        return;
    }
    let da = dst[3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-4 {
        return;
    }
    let inv = 1.0 / out_a;
    dst[0] = (((r * sa + dst[0] as f32 * da * (1.0 - sa)) * inv) + 0.5)
        .floor()
        .clamp(0.0, 255.0) as u8;
    dst[1] = (((g * sa + dst[1] as f32 * da * (1.0 - sa)) * inv) + 0.5)
        .floor()
        .clamp(0.0, 255.0) as u8;
    dst[2] = (((b * sa + dst[2] as f32 * da * (1.0 - sa)) * inv) + 0.5)
        .floor()
        .clamp(0.0, 255.0) as u8;
    dst[3] = (out_a * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
}

// ---------------------------------------------------------------------------
// 1. Filter > Render > Flame…
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlameParams {
    /// `0=One Flame`, `1=Multiple Flames`, `2=Candle Light`, `3=Violet Plasma`.
    pub flame_type: usize,
    pub length: f32,
    pub width: f32,
    pub angle_deg: f32,
    pub turbulence: f32,
    pub jagged: f32,
    pub opacity: f32,
    pub seed: u32,
}

impl Default for FlameParams {
    fn default() -> Self {
        Self {
            flame_type: 0,
            length: 0.72,
            width: 0.24,
            angle_deg: 0.0,
            turbulence: 0.55,
            jagged: 0.35,
            opacity: 0.92,
            seed: 42,
        }
    }
}

/// Renders procedural Photoshop-style fire (`Filter > Render > Flame…`) composited onto `surface`.
pub fn render_flame(surface: &Surface, p: FlameParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let s8 = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return render_flame(&s8, p).converted(surface.depth(), surface.color_encoding());
    }
    let mut dst = surface.bytes().to_vec();
    let rad = p.angle_deg.to_radians();
    let (ca, sa) = (rad.cos(), rad.sin());
    let len_px = (p.length.clamp(0.1, 1.5) * h as f32).max(16.0);
    let wid_px = (p.width.clamp(0.05, 1.0) * w as f32).max(10.0);
    let tongues: usize = match p.flame_type {
        1 => 4,
        2 => 1,
        _ => 2,
    };
    let turb = p.turbulence.clamp(0.0, 1.0);
    let jag = p.jagged.clamp(0.0, 1.0);
    let opacity = p.opacity.clamp(0.0, 1.0);

    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..w {
                let mut heat = 0.0f32;
                for t_idx in 0..tongues {
                    let frac = if tongues == 1 {
                        0.5
                    } else {
                        0.22 + 0.56 * (t_idx as f32 / (tongues - 1) as f32)
                    };
                    let ox = w as f32 * frac;
                    let oy = h as f32 * 0.88;
                    let dx0 = x as f32 - ox;
                    let dy0 = oy - y as f32;
                    // Rotate flame axis
                    let lx = dx0 * ca + dy0 * sa;
                    let ly = -dx0 * sa + dy0 * ca;
                    if ly < -wid_px * 0.6 || ly > len_px * 1.15 {
                        continue;
                    }
                    let v = (ly / len_px).clamp(0.0, 1.15);
                    let freq = 3.2 + 4.5 * jag;
                    let n1 = fbm_2d(
                        lx / (wid_px * 0.45) + t_idx as f32 * 3.7,
                        v * freq - t_idx as f32 * 1.3,
                        p.seed.wrapping_add(t_idx as u32 * 31),
                        4,
                    );
                    let sway = (n1 - 0.5) * wid_px * (0.45 + 1.15 * turb) * (0.25 + v);
                    let taper = (1.0 - v * 0.86).max(0.06)
                        * (0.55 + 0.45 * (v * std::f32::consts::PI).sin().max(0.0));
                    let local_w = (wid_px * 0.5 * taper).max(2.0);
                    let dist = ((lx + sway) / local_w).abs();
                    let v_fade = if ly < 0.0 {
                        (1.0 + ly / (wid_px * 0.45)).clamp(0.0, 1.0)
                    } else {
                        (1.0 - v).clamp(0.0, 1.0).powf(0.75)
                    };
                    let ribbon = (1.0 - dist * dist).clamp(0.0, 1.0);
                    let streak = 0.55
                        + 0.65
                            * fbm_2d(
                                (lx + sway) / (wid_px * 0.18),
                                v * (5.0 + 4.0 * jag),
                                p.seed.wrapping_add(113 + t_idx as u32 * 17),
                                3,
                            );
                    heat = (heat + ribbon * v_fade * streak * 1.35).min(1.4);
                }
                let hval = (heat * opacity).clamp(0.0, 1.25);
                if hval > 0.01 {
                    let (fr, fg, fb) = if p.flame_type == 3 {
                        // Violet / Blue plasma palette
                        let r = (hval * 0.72).clamp(0.0, 1.0);
                        let g = ((hval - 0.35) * 0.85).clamp(0.0, 1.0);
                        let b = (hval * 1.35).clamp(0.0, 1.0);
                        (r, g, b)
                    } else {
                        // Blackbody fire ramp: deep red -> orange -> golden yellow -> white-hot core
                        let r = (hval * 1.65).clamp(0.0, 1.0);
                        let g = ((hval - 0.18) * 1.35).clamp(0.0, 1.0);
                        let b = ((hval - 0.62) * 2.1).clamp(0.0, 1.0);
                        (r, g, b)
                    };
                    let o = x * 4;
                    row[o] = screen_blend_channel(row[o], fr);
                    row[o + 1] = screen_blend_channel(row[o + 1], fg);
                    row[o + 2] = screen_blend_channel(row[o + 2], fb);
                    row[o + 3] = row[o + 3].max((hval.min(1.0) * 255.0) as u8);
                }
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 2. Filter > Render > Tree…
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreeParams {
    /// `0=Oak`, `1=Pine`, `2=Maple (Autumn)`, `3=Birch`, `4=Sakura (Cherry Blossom)`, `5=Palm`.
    pub tree_type: usize,
    pub light_direction_deg: f32,
    pub leaves_amount: f32,
    pub leaves_size: f32,
    pub branches_height: f32,
    pub branches_thickness: f32,
    pub seed: u32,
}

impl Default for TreeParams {
    fn default() -> Self {
        Self {
            tree_type: 0,
            light_direction_deg: 45.0,
            leaves_amount: 0.75,
            leaves_size: 0.55,
            branches_height: 0.72,
            branches_thickness: 0.5,
            seed: 7,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_tapered_segment(
    buf: &mut [u8],
    w: usize,
    h: usize,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    r0: f32,
    r1: f32,
    bark: [f32; 3],
    light_dir: [f32; 2],
) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let seg_len = dx.hypot(dy).max(1.0);
    let rmax = r0.max(r1) + 1.5;
    let min_x = (x0.min(x1) - rmax).floor().max(0.0) as usize;
    let max_x = ((x0.max(x1) + rmax).ceil() as usize).min(w.saturating_sub(1));
    let min_y = (y0.min(y1) - rmax).floor().max(0.0) as usize;
    let max_y = ((y0.max(y1) + rmax).ceil() as usize).min(h.saturating_sub(1));
    let nx = -dy / seg_len;
    let ny = dx / seg_len;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x as f32 - x0;
            let py = y as f32 - y0;
            let t = ((px * dx + py * dy) / (seg_len * seg_len)).clamp(0.0, 1.0);
            let cx = x0 + dx * t;
            let cy = y0 + dy * t;
            let dist = (x as f32 - cx).hypot(y as f32 - cy);
            let rad = r0 + (r1 - r0) * t;
            if dist <= rad + 1.0 {
                let cov = (rad + 0.5 - dist).clamp(0.0, 1.0);
                let side = ((x as f32 - cx) * nx + (y as f32 - cy) * ny) / rad.max(1.0);
                let shade =
                    0.72 + 0.35 * (side * (light_dir[0] * nx + light_dir[1] * ny)).clamp(-0.6, 0.8);
                let o = (y * w + x) * 4;
                alpha_over_rgba8(
                    &mut buf[o..o + 4],
                    bark[0] * shade,
                    bark[1] * shade,
                    bark[2] * shade,
                    cov,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_leaf_cluster(
    buf: &mut [u8],
    w: usize,
    h: usize,
    cx: f32,
    cy: f32,
    radius: f32,
    base_col: [f32; 3],
    light_dir: [f32; 2],
    seed: u32,
) {
    let r_int = (radius + 1.5).ceil() as i32;
    let x0 = (cx as i32 - r_int).max(0) as usize;
    let x1 = ((cx as i32 + r_int) as usize).min(w.saturating_sub(1));
    let y0 = (cy as i32 - r_int).max(0) as usize;
    let y1 = ((cy as i32 + r_int) as usize).min(h.saturating_sub(1));
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let d = dx.hypot(dy);
            let n = hash_f32(x as i32, y as i32, seed);
            let eff_r = radius * (0.78 + 0.35 * n);
            if d <= eff_r {
                let cov = ((eff_r - d) * 1.4).clamp(0.0, 1.0);
                let dot =
                    ((dx * light_dir[0] + dy * light_dir[1]) / radius.max(1.0)).clamp(-1.0, 1.0);
                let shade = 0.68 + 0.42 * (0.5 + 0.5 * dot) + 0.12 * (n - 0.5);
                let o = (y * w + x) * 4;
                alpha_over_rgba8(
                    &mut buf[o..o + 4],
                    base_col[0] * shade,
                    base_col[1] * shade,
                    base_col[2] * shade,
                    cov * 0.92,
                );
            }
        }
    }
}

/// Renders a procedural botanical tree (`Filter > Render > Tree…`) with recursive L-system limbs and lit foliage.
pub fn render_tree(surface: &Surface, p: TreeParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let s8 = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return render_tree(&s8, p).converted(surface.depth(), surface.color_encoding());
    }
    let mut dst = surface.bytes().to_vec();
    let light_rad = p.light_direction_deg.to_radians();
    let light_dir = [light_rad.cos(), -light_rad.sin()];

    let (bark, leaf_col) = match p.tree_type {
        1 => ([82.0, 62.0, 48.0], [34.0, 92.0, 52.0]),  // Pine
        2 => ([92.0, 64.0, 46.0], [204.0, 86.0, 34.0]), // Autumn Maple
        3 => ([218.0, 214.0, 206.0], [110.0, 168.0, 64.0]), // Birch
        4 => ([98.0, 72.0, 64.0], [244.0, 174.0, 198.0]), // Sakura
        5 => ([132.0, 98.0, 68.0], [56.0, 134.0, 58.0]), // Palm
        _ => ([94.0, 68.0, 46.0], [52.0, 128.0, 48.0]), // Oak
    };

    let trunk_h = (p.branches_height.clamp(0.25, 0.95) * h as f32 * 0.42).max(18.0);
    let trunk_r = (p.branches_thickness.clamp(0.15, 1.5) * (w.min(h) as f32) * 0.032).max(2.5);
    let base_x = w as f32 * 0.5;
    let base_y = h as f32 * 0.94;

    let mut leaf_tips: Vec<(f32, f32, u32)> = Vec::new();
    let mut stack: Vec<(f32, f32, f32, f32, f32, usize, u32)> = vec![(
        base_x,
        base_y,
        -std::f32::consts::FRAC_PI_2,
        trunk_h,
        trunk_r,
        0,
        p.seed,
    )];

    let max_depth = if p.tree_type == 5 { 2 } else { 5 };
    while let Some((x0, y0, ang, len, rad, depth, seed)) = stack.pop() {
        let x1 = x0 + ang.cos() * len;
        let y1 = y0 + ang.sin() * len;
        let next_rad = (rad * 0.68).max(1.0);
        draw_tapered_segment(
            &mut dst, w, h, x0, y0, x1, y1, rad, next_rad, bark, light_dir,
        );
        if depth >= max_depth || len < 4.0 {
            leaf_tips.push((x1, y1, seed));
            continue;
        }
        if depth >= max_depth - 2 {
            leaf_tips.push((x1, y1, seed.wrapping_add(13)));
        }
        let branches = if p.tree_type == 5 && depth == 1 {
            7
        } else if depth == 0 {
            3
        } else {
            2
        };
        for b in 0..branches {
            let s_child = hash_u32(
                seed.wrapping_mul(31)
                    .wrapping_add(b as u32 * 97 + depth as u32),
            );
            let jitter = ((s_child & 0xFFFF) as f32 / 65535.0) - 0.5;
            let spread = if p.tree_type == 5 && depth == 1 {
                -1.35 + 2.7 * (b as f32 / (branches - 1) as f32)
            } else if p.tree_type == 1 {
                if b == 0 {
                    0.0
                } else if b % 2 == 1 {
                    -0.58
                } else {
                    0.58
                }
            } else {
                let frac = if branches == 1 {
                    0.0
                } else {
                    (b as f32 / (branches - 1) as f32) - 0.5
                };
                frac * 1.05 + jitter * 0.35
            };
            let len_scale = if p.tree_type == 5 {
                0.78
            } else {
                0.68 + 0.14 * jitter
            };
            stack.push((
                x1,
                y1,
                ang + spread,
                len * len_scale,
                next_rad,
                depth + 1,
                s_child,
            ));
        }
    }

    let leaf_amt = p.leaves_amount.clamp(0.0, 1.0);
    let leaf_rad = (p.leaves_size.clamp(0.15, 1.5) * (w.min(h) as f32) * 0.055).max(3.5);
    if leaf_amt > 0.01 {
        let clusters_per_tip = (1.0 + leaf_amt * 5.0).round() as usize;
        for (tx, ty, seed) in leaf_tips {
            for c in 0..clusters_per_tip {
                let cs = hash_u32(seed.wrapping_add(c as u32 * 53));
                let ang = ((cs & 0xFFFF) as f32 / 65535.0) * std::f32::consts::TAU;
                let dist = (((cs >> 16) & 0xFFFF) as f32 / 65535.0) * leaf_rad * 1.4;
                let r = leaf_rad * (0.65 + 0.55 * (((cs >> 8) & 0xFF) as f32 / 255.0));
                draw_leaf_cluster(
                    &mut dst,
                    w,
                    h,
                    tx + ang.cos() * dist,
                    ty + ang.sin() * dist,
                    r,
                    leaf_col,
                    light_dir,
                    cs,
                );
            }
        }
    }

    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 3. Filter > Render > Picture Frame…
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PictureFrameParams {
    /// `0=Classic Molded`, `1=Baroque Gold`, `2=Art Deco`, `3=Beveled Wood`, `4=Floral Vine`, `5=Minimal Gallery`.
    pub frame_style: usize,
    pub margin_px: f32,
    pub size_px: f32,
    pub thickness: f32,
    pub color: [u8; 3],
}

impl Default for PictureFrameParams {
    fn default() -> Self {
        Self {
            frame_style: 0,
            margin_px: 12.0,
            size_px: 32.0,
            thickness: 0.7,
            color: [176, 138, 72],
        }
    }
}

/// Renders an ornate mitered procedural border frame (`Filter > Render > Picture Frame…`).
pub fn render_picture_frame(surface: &Surface, p: PictureFrameParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let s8 = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return render_picture_frame(&s8, p).converted(surface.depth(), surface.color_encoding());
    }
    let mut dst = surface.bytes().to_vec();
    let margin = p.margin_px.clamp(0.0, (w.min(h) as f32) * 0.25);
    let band = p.size_px.clamp(4.0, (w.min(h) as f32) * 0.4);
    let relief = p.thickness.clamp(0.1, 1.5);
    let base = [p.color[0] as f32, p.color[1] as f32, p.color[2] as f32];

    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let yf = y as f32;
            let dy_top = yf - margin;
            let dy_bot = (h as f32 - 1.0 - margin) - yf;
            let dy = dy_top.min(dy_bot);
            for x in 0..w {
                let xf = x as f32;
                let dx_left = xf - margin;
                let dx_right = (w as f32 - 1.0 - margin) - xf;
                let dx = dx_left.min(dx_right);
                let d = dx.min(dy);
                if d < 0.0 || d > band {
                    continue;
                }
                let u = (d / band).clamp(0.0, 1.0); // 0=outer edge, 1=inner edge
                let along = if dx < dy { yf } else { xf };
                // Mitered directional bevel light (top-left bright, bottom-right shaded)
                let miter_light = if dx < dy {
                    if dx_left < dx_right {
                        0.16
                    } else {
                        -0.18
                    }
                } else if dy_top < dy_bot {
                    0.22
                } else {
                    -0.22
                };
                let profile = match p.frame_style {
                    1 => {
                        // Baroque Gold: double ogee molding + sinusoidal rosette emboss
                        let ogee = (u * std::f32::consts::PI * 3.0).sin() * 0.22;
                        let scroll =
                            ((along * 0.28).sin() * (u * std::f32::consts::PI).sin()) * 0.18;
                        1.0 + (ogee + scroll) * relief + miter_light
                    }
                    2 => {
                        // Art Deco: stepped geometric flutes
                        let step = ((u * 5.0).floor() / 5.0 - 0.5) * 0.35;
                        let chev = (((along * 0.18).sin()).abs() - 0.5) * 0.14;
                        1.0 + (step + chev) * relief + miter_light
                    }
                    3 => {
                        // Beveled Wood: wood grain streaks + smooth crown
                        let crown = (u * std::f32::consts::PI).sin() * 0.24;
                        let grain = (value_noise_2d(along * 0.05, u * 18.0, 99) - 0.5) * 0.28;
                        1.0 + (crown + grain) * relief + miter_light
                    }
                    4 => {
                        // Floral Vine: undulating botanical relief along frame perimeter
                        let vine = ((along * 0.22).sin() * 0.5 + 0.5 - u).abs();
                        let leaf_bump = (1.0 - (vine * 4.5).clamp(0.0, 1.0)) * 0.32;
                        0.92 + leaf_bump * relief + miter_light
                    }
                    5 => {
                        // Minimal Gallery: crisp mat + thin inner accent rule
                        let rule = if (u - 0.88).abs() < 0.06 { -0.25 } else { 0.04 };
                        1.0 + rule + miter_light * 0.35
                    }
                    _ => {
                        // Classic Molded: raised outer bead + recessed cove + inner lip
                        let mold = (u * std::f32::consts::TAU).sin() * 0.20
                            + (u * std::f32::consts::PI).sin() * 0.15;
                        1.0 + mold * relief + miter_light
                    }
                };
                let edge_aa = (d.min(band - d)).clamp(0.0, 1.0);
                let o = x * 4;
                alpha_over_rgba8(
                    &mut row[o..o + 4],
                    base[0] * profile,
                    base[1] * profile,
                    base[2] * profile,
                    edge_aa,
                );
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 4. Filter > Vanishing Point… (3D Perspective Plane Homography)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VanishingPointParams {
    /// Mode: `0=Perspective Grid Overlay`, `1=Clone Along Plane`, `2=Fill Plane`.
    pub mode: usize,
    /// Top-edge perspective pinch (`0.0..=0.45`, simulates receding vanishing point).
    pub perspective_pinch: f32,
    /// Plane vertical horizon offset (`0.0..=0.5`).
    pub top_offset: f32,
    /// Clone shift in normalized plane U/V coordinates (`-0.5..=0.5`).
    pub clone_shift_u: f32,
    pub clone_shift_v: f32,
    pub grid_spacing: usize,
    pub paint_color: [u8; 3],
    pub opacity: f32,
}

impl Default for VanishingPointParams {
    fn default() -> Self {
        Self {
            mode: 0,
            perspective_pinch: 0.22,
            top_offset: 0.18,
            clone_shift_u: 0.15,
            clone_shift_v: 0.0,
            grid_spacing: 12,
            paint_color: [38, 128, 235],
            opacity: 0.85,
        }
    }
}

/// Applies perspective-plane homography rendering, cloning, or grid overlay (`Filter > Vanishing Point…`).
pub fn apply_vanishing_point_plane(surface: &Surface, p: VanishingPointParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w < 4 || h < 4 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let s8 = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return apply_vanishing_point_plane(&s8, p)
            .converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let mut dst = src.to_vec();
    let wf = w as f32;
    let hf = h as f32;
    let pinch = p.perspective_pinch.clamp(0.0, 0.45);
    let y_top = p.top_offset.clamp(0.0, 0.55) * hf;
    let y_bot = hf * 0.94;
    let x_tl = wf * (0.08 + pinch);
    let x_tr = wf * (0.92 - pinch);
    let x_bl = wf * 0.06;
    let x_br = wf * 0.94;
    let top_w = (x_tr - x_tl).max(4.0);
    let bot_w = (x_br - x_bl).max(4.0);
    // Perspective depth foreshortening ratio z_top / z_bot = bot_w / top_w
    let z_ratio = (bot_w / top_w).clamp(1.0, 8.0);
    let grid_n = p.grid_spacing.clamp(4, 64) as f32;
    let opacity = p.opacity.clamp(0.0, 1.0);

    // Inverse-map screen (x, y) inside the trapezoid into perspective-correct plane (u, v) in [0, 1]^2.
    let plane_to_screen = |u: f32, v: f32| -> (f32, f32) {
        // Projective interpolation in v (1/z linear in screen y)
        let denom = (1.0 - v) * z_ratio + v;
        let t_screen = if denom > 1e-5 { v / denom } else { v };
        let sy = y_top + t_screen * (y_bot - y_top);
        let xl = x_tl + t_screen * (x_bl - x_tl);
        let xr = x_tr + t_screen * (x_br - x_tr);
        (xl + u * (xr - xl), sy)
    };

    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let yf = y as f32;
            if yf < y_top || yf > y_bot {
                return;
            }
            let t_screen = ((yf - y_top) / (y_bot - y_top).max(1.0)).clamp(0.0, 1.0);
            let xl = x_tl + t_screen * (x_bl - x_tl);
            let xr = x_tr + t_screen * (x_br - x_tr);
            let span = (xr - xl).max(1.0);
            // Projective v from screen t_screen
            let v = (t_screen * z_ratio) / (1.0 + t_screen * (z_ratio - 1.0));
            for x in 0..w {
                let xf = x as f32;
                if xf < xl || xf > xr {
                    continue;
                }
                let u = ((xf - xl) / span).clamp(0.0, 1.0);
                let o = x * 4;
                match p.mode {
                    1 => {
                        // Perspective-correct clone stamp along the plane
                        let su = (u - p.clone_shift_u).clamp(0.0, 1.0);
                        let sv = (v - p.clone_shift_v).clamp(0.0, 1.0);
                        let (sx, sy) = plane_to_screen(su, sv);
                        let ix = sx.round().clamp(0.0, (w - 1) as f32) as usize;
                        let iy = sy.round().clamp(0.0, (h - 1) as f32) as usize;
                        let so = (iy * w + ix) * 4;
                        // Soft feathered interior blend
                        let edge = u.min(1.0 - u).min(v).min(1.0 - v);
                        let feather = (edge * 12.0).clamp(0.0, 1.0) * opacity;
                        alpha_over_rgba8(
                            &mut row[o..o + 4],
                            src[so] as f32,
                            src[so + 1] as f32,
                            src[so + 2] as f32,
                            feather,
                        );
                    }
                    2 => {
                        // Perspective-foreshortened tinted plane fill
                        let shade = 0.72 + 0.28 * v;
                        alpha_over_rgba8(
                            &mut row[o..o + 4],
                            p.paint_color[0] as f32 * shade,
                            p.paint_color[1] as f32 * shade,
                            p.paint_color[2] as f32 * shade,
                            opacity * 0.65,
                        );
                    }
                    _ => {
                        // Blueprint Perspective Plane Grid Overlay (matches PS Vanishing Point cyan grid)
                        let gu = (u * grid_n).fract();
                        let gv = (v * grid_n).fract();
                        let border = !(0.012..=0.988).contains(&u) || !(0.012..=0.988).contains(&v);
                        let on_line =
                            border || !(0.06..=0.94).contains(&gu) || !(0.06..=0.94).contains(&gv);
                        if on_line {
                            alpha_over_rgba8(
                                &mut row[o..o + 4],
                                p.paint_color[0] as f32,
                                p.paint_color[1] as f32,
                                p.paint_color[2] as f32,
                                if border { opacity } else { opacity * 0.72 },
                            );
                        }
                    }
                }
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 5. Image > Trap… (CMYK / Color Prepress Choke & Spread Trapping)
// ---------------------------------------------------------------------------

/// Applies prepress color trapping (`Image > Trap…`), expanding lighter colors under darker
/// adjacent plates by `width_px` pixels to prevent white registration gaps on press.
pub fn apply_trap(surface: &Surface, width_px: u32) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let rad = width_px.clamp(1, 32) as i32;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let s8 = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return apply_trap(&s8, width_px).converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let mut dst = src.to_vec();
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let yi = y as i32;
            for x in 0..w {
                let xi = x as i32;
                let o = (y * w + x) * 4;
                let (r0, g0, b0) = (src[o], src[o + 1], src[o + 2]);
                let lum0 = 77 * r0 as i32 + 150 * g0 as i32 + 29 * b0 as i32;
                // Find the lightest neighboring color within `rad` whose luminance exceeds ours
                // and spread its ink (min channel = higher CMYK ink coverage) under our darker plate.
                let mut best_r = r0;
                let mut best_g = g0;
                let mut best_b = b0;
                let mut max_lum = lum0;
                let y_lo = (yi - rad).max(0);
                let y_hi = (yi + rad).min(h as i32 - 1);
                let x_lo = (xi - rad).max(0);
                let x_hi = (xi + rad).min(w as i32 - 1);
                for ny in y_lo..=y_hi {
                    let nrow = ny as usize * w;
                    for nx in x_lo..=x_hi {
                        if (nx - xi).abs() + (ny - yi).abs() > rad {
                            continue;
                        }
                        let no = (nrow + nx as usize) * 4;
                        let nl = 77 * src[no] as i32
                            + 150 * src[no + 1] as i32
                            + 29 * src[no + 2] as i32;
                        if nl > max_lum + 30 * 256 {
                            max_lum = nl;
                            best_r = best_r.min(src[no]);
                            best_g = best_g.min(src[no + 1]);
                            best_b = best_b.min(src[no + 2]);
                        }
                    }
                }
                let ro = x * 4;
                row[ro] = best_r;
                row[ro + 1] = best_g;
                row[ro + 2] = best_b;
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 6. Image > Calculations… (Channel-to-Channel Math Blending)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalcChannel {
    Gray,
    Red,
    Green,
    Blue,
    Alpha,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalculationsParams {
    pub source1_channel: CalcChannel,
    pub invert1: bool,
    pub source2_channel: CalcChannel,
    pub invert2: bool,
    pub blend_mode: BlendMode,
    pub opacity: f32,
}

impl Default for CalculationsParams {
    fn default() -> Self {
        Self {
            source1_channel: CalcChannel::Red,
            invert1: false,
            source2_channel: CalcChannel::Green,
            invert2: false,
            blend_mode: BlendMode::Multiply,
            opacity: 1.0,
        }
    }
}

#[inline]
fn extract_channel(px: &[u8], ch: CalcChannel, invert: bool) -> i32 {
    let v = match ch {
        CalcChannel::Red => px[0] as i32,
        CalcChannel::Green => px[1] as i32,
        CalcChannel::Blue => px[2] as i32,
        CalcChannel::Alpha => px[3] as i32,
        CalcChannel::Gray => {
            (77 * px[0] as i32 + 150 * px[1] as i32 + 29 * px[2] as i32 + 128) >> 8
        }
    };
    if invert {
        255 - v
    } else {
        v
    }
}

/// Evaluates `Image > Calculations…`, returning both a single-channel grayscale byte mask and an RGBA8 `Surface`.
pub fn apply_calculations(surface: &Surface, p: CalculationsParams) -> (Vec<u8>, Surface) {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return (Vec::new(), surface.clone());
    }
    let s8 = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let src = s8.bytes();
    let op_i = ((p.opacity.clamp(0.0, 1.0) * 255.0) + 0.5).floor() as i32;
    let mut mask = vec![0u8; w * h];
    let mut rgba = vec![255u8; w * h * 4];
    mask.par_iter_mut().enumerate().for_each(|(i, m)| {
        let o = i * 4;
        let c1 = extract_channel(&src[o..o + 4], p.source1_channel, p.invert1);
        let c2 = extract_channel(&src[o..o + 4], p.source2_channel, p.invert2);
        let blended = blend_integer_channel(p.blend_mode, c2, c1, 255);
        *m = ((c2 * (255 - op_i) + blended * op_i + 127) / 255).clamp(0, 255) as u8;
    });
    for (i, &v) in mask.iter().enumerate() {
        let o = i * 4;
        rgba[o] = v;
        rgba[o + 1] = v;
        rgba[o + 2] = v;
        rgba[o + 3] = src[o + 3];
    }
    let out_surf = Surface::from_rgba8(surface.width(), surface.height(), rgba).unwrap_or(s8);
    (mask, out_surf)
}

// ---------------------------------------------------------------------------
// 7. Live CMYK Soft Proofing, TAC 300% Ink-Limit & Gamut Warning Overlay
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProofSetupMode {
    #[default]
    WorkingCmyk,
    WorkingCyanPlate,
    WorkingMagentaPlate,
    WorkingYellowPlate,
    WorkingBlackPlate,
    WorkingCmyPlates,
    LegacyMacGamma18,
    InternetSrgb,
    MonitorRgb,
    Protanopia,
    Deuteranopia,
}

/// Applies live Soft Proofing (US Web Coated SWOP v2 CMYK simulation with 300% TAC ink limit,
/// single CMYK plates, Gamma 1.8, Protanopia/Deuteranopia) and/or Photoshop Gamut Warning overlay
/// onto an RGBA8 display buffer in-place.
pub fn apply_soft_proof_and_gamut_warning(
    rgba: &mut [u8],
    proof_enabled: bool,
    mode: ProofSetupMode,
    gamut_warning: bool,
    warning_color: [u8; 3],
) {
    if !proof_enabled && !gamut_warning {
        return;
    }
    rgba.par_chunks_exact_mut(4).for_each(|px| {
        if px[3] == 0 {
            return;
        }
        let r = px[0] as f32 / 255.0;
        let g = px[1] as f32 / 255.0;
        let b = px[2] as f32 / 255.0;

        // Detect out-of-SWOP-CMYK gamut (vivid saturated neon RGB blues, greens, magentas).
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let sat = if max_c > 1e-4 {
            (max_c - min_c) / max_c
        } else {
            0.0
        };
        let out_of_gamut = (sat > 0.78 && max_c > 0.62)
            || (b > 0.72 && r < 0.35 && g < 0.45)
            || (g > 0.72 && r < 0.38 && b < 0.42);
        if gamut_warning && out_of_gamut {
            px[0] = warning_color[0];
            px[1] = warning_color[1];
            px[2] = warning_color[2];
            return;
        }
        if !proof_enabled {
            return;
        }
        // Convert to CMYK with 300% TAC (Total Area Coverage) ink limit & UCR/GCR black generation
        let mut c = 1.0 - r;
        let mut m = 1.0 - g;
        let mut y = 1.0 - b;
        let k_raw = c.min(m).min(y);
        let k = (k_raw * 0.85).clamp(0.0, 0.95);
        c = (c - k * 0.82).clamp(0.0, 1.0);
        m = (m - k * 0.82).clamp(0.0, 1.0);
        y = (y - k * 0.82).clamp(0.0, 1.0);
        // Enforce 300% TAC ink limit
        let tac = c + m + y + k;
        if tac > 3.0 {
            let scale = (3.0 - k).max(0.0) / (c + m + y).max(1e-4);
            c *= scale;
            m *= scale;
            y *= scale;
        }
        let (or, og, ob) = match mode {
            ProofSetupMode::WorkingCmyk => {
                // SWOP v2 paper white (~0.96, 0.95, 0.92) & compressed vibrant primaries
                let pr = (1.0 - c * 0.90 - m * 0.05 - k * 0.92).clamp(0.04, 0.96);
                let pg = (1.0 - c * 0.08 - m * 0.86 - y * 0.06 - k * 0.92).clamp(0.04, 0.95);
                let pb = (1.0 - m * 0.14 - y * 0.84 - k * 0.91).clamp(0.05, 0.92);
                (pr, pg, pb)
            }
            ProofSetupMode::WorkingCyanPlate => (1.0 - c * 0.92, 1.0 - c * 0.18, 1.0 - c * 0.05),
            ProofSetupMode::WorkingMagentaPlate => (1.0 - m * 0.08, 1.0 - m * 0.90, 1.0 - m * 0.25),
            ProofSetupMode::WorkingYellowPlate => (1.0 - y * 0.02, 1.0 - y * 0.08, 1.0 - y * 0.92),
            ProofSetupMode::WorkingBlackPlate => {
                let v = 1.0 - k * 0.94;
                (v, v, v)
            }
            ProofSetupMode::WorkingCmyPlates => (
                (1.0 - c * 0.90).clamp(0.05, 0.96),
                (1.0 - m * 0.86).clamp(0.05, 0.95),
                (1.0 - y * 0.84).clamp(0.05, 0.92),
            ),
            ProofSetupMode::LegacyMacGamma18 => {
                let gpow = 1.8 / 2.2;
                (r.powf(gpow), g.powf(gpow), b.powf(gpow))
            }
            ProofSetupMode::Protanopia => (
                0.56667 * r + 0.43333 * g,
                0.55833 * r + 0.44167 * g,
                0.24167 * g + 0.75833 * b,
            ),
            ProofSetupMode::Deuteranopia => (
                0.625 * r + 0.375 * g,
                0.70 * r + 0.30 * g,
                0.30 * g + 0.70 * b,
            ),
            ProofSetupMode::InternetSrgb | ProofSetupMode::MonitorRgb => (r, g, b),
        };
        px[0] = (or * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
        px[1] = (og * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
        px[2] = (ob * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
    });
}
