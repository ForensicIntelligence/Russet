//! Render & Lighting filters ported from Photato Build 1089 (`RenderFilterEngine`, `LightingEngine`, `RelightEngine`).
//!
//! Includes:
//! - `clouds`, `difference_clouds` (8-octave FBM noise)
//! - `fibers` (4-octave anisotropic streak FBM + fine grain)
//! - `lens_flare` (50-300mm Zoom, 35mm Prime, 105mm Prime, Movie Prime)
//! - `lighting_effects` (multi-light Infinite / Point / Spot Blinn-Phong + bump texture)
//! - `relight` (Retinex shading recovery + directional Lambertian warmth/elevation)

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};
use std::f32::consts::PI;

#[inline]
fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

#[inline]
fn clamp_f32(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if e1 <= e0 {
        return if x >= e1 { 1.0 } else { 0.0 };
    }
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn cloud_hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    ((h & 0x00ff_ffff) as f32) / (0x00ff_ffff as f32)
}

#[inline]
fn fiber_hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    ((h >> 8) as f32) / 16_777_216.0
}

#[inline]
fn value_noise(x: f32, y: f32, seed: u32, cloud: bool) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let tx = x - (ix as f32);
    let ty = y - (iy as f32);
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);
    let h = |a: i32, b: i32| {
        if cloud {
            cloud_hash(a, b, seed)
        } else {
            fiber_hash(a, b, seed)
        }
    };
    let h00 = h(ix, iy);
    let h10 = h(ix + 1, iy);
    let h01 = h(ix, iy + 1);
    let h11 = h(ix + 1, iy + 1);
    let top = h00 + (h10 - h00) * sx;
    let bot = h01 + (h11 - h01) * sx;
    top + (bot - top) * sy
}

fn clouds_val(x: f32, y: f32, base: f32, seed: u32) -> f32 {
    let mut sum = 0.0f32;
    let mut amp = 1.0f32;
    let mut freq = 1.0 / base;
    let mut norm = 0.0f32;
    for o in 0..8u32 {
        sum += value_noise(x * freq, y * freq, seed.wrapping_add(o * 7919), true) * amp;
        norm += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    clamp_f32((sum / norm - 0.5) * 2.2 + 0.5)
}

// ---------------------------------------------------------------------------
// 1. Clouds & Difference Clouds
// ---------------------------------------------------------------------------

pub fn clouds(
    surface: &Surface,
    foreground: [u8; 3],
    background: [u8; 3],
    seed: u32,
    difference: bool,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return clouds(&u8_in, foreground, background, seed, difference)
            .converted(surface.depth(), surface.color_encoding());
    }
    let base = ((w.max(h) as f32) / 4.0).clamp(16.0, 512.0);
    let fg = [
        foreground[0] as f32 / 255.0,
        foreground[1] as f32 / 255.0,
        foreground[2] as f32 / 255.0,
    ];
    let bg = [
        background[0] as f32 / 255.0,
        background[1] as f32 / 255.0,
        background[2] as f32 / 255.0,
    ];
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let yf = y as f32;
            for x in 0..w {
                let t = clouds_val(x as f32, yf, base, seed);
                let cr = fg[0] + (bg[0] - fg[0]) * t;
                let cg = fg[1] + (bg[1] - fg[1]) * t;
                let cb = fg[2] + (bg[2] - fg[2]) * t;
                let o = x * 4;
                if difference {
                    let si = (y * w + x) * 4;
                    let br = src[si] as f32 / 255.0;
                    let bg0 = src[si + 1] as f32 / 255.0;
                    let bb = src[si + 2] as f32 / 255.0;
                    out_row[o] = clamp_u8(((br - cr).abs() * 255.0 + 0.5).floor() as i32);
                    out_row[o + 1] = clamp_u8(((bg0 - cg).abs() * 255.0 + 0.5).floor() as i32);
                    out_row[o + 2] = clamp_u8(((bb - cb).abs() * 255.0 + 0.5).floor() as i32);
                    out_row[o + 3] = src[si + 3];
                } else {
                    out_row[o] = clamp_u8((cr * 255.0 + 0.5).floor() as i32);
                    out_row[o + 1] = clamp_u8((cg * 255.0 + 0.5).floor() as i32);
                    out_row[o + 2] = clamp_u8((cb * 255.0 + 0.5).floor() as i32);
                    out_row[o + 3] = 255;
                }
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 2. Fibers
// ---------------------------------------------------------------------------

pub fn fibers(
    surface: &Surface,
    variance: f32,
    strength: f32,
    foreground: [u8; 3],
    background: [u8; 3],
    seed: u32,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return fibers(&u8_in, variance, strength, foreground, background, seed)
            .converted(surface.depth(), surface.color_encoding());
    }
    let var = variance.clamp(1.0, 64.0);
    let strn = strength.clamp(1.0, 64.0);
    let fx = 0.08 + var / 64.0 * 0.6;
    let fy = fx / (2.0 + strn * 1.5) * (0.5 + var / 32.0);
    let fg = [
        foreground[0] as f32 / 255.0,
        foreground[1] as f32 / 255.0,
        foreground[2] as f32 / 255.0,
    ];
    let bg = [
        background[0] as f32 / 255.0,
        background[1] as f32 / 255.0,
        background[2] as f32 / 255.0,
    ];
    let mut dst = vec![0u8; w * h * 4];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let yf = y as f32;
            for x in 0..w {
                let xf = x as f32;
                let mut sum = 0.0f32;
                let mut amp = 1.0f32;
                let mut norm = 0.0f32;
                let mut ax = fx;
                let mut ay = fy;
                for o in 0..4u32 {
                    sum += value_noise(xf * ax, yf * ay, seed.wrapping_add(o * 977), false) * amp;
                    norm += amp;
                    amp *= 0.55;
                    ax *= 2.0;
                    ay *= 2.0;
                }
                let grain = value_noise(xf * 0.9, yf * fy * 0.25, seed ^ 0x5bd1, false) - 0.5;
                let t = clamp_f32((sum / norm - 0.5) * (1.6 + var / 40.0) + 0.5 + grain * 0.25);
                let o = x * 4;
                out_row[o] = clamp_u8(((fg[0] + (bg[0] - fg[0]) * t) * 255.0 + 0.5).floor() as i32);
                out_row[o + 1] =
                    clamp_u8(((fg[1] + (bg[1] - fg[1]) * t) * 255.0 + 0.5).floor() as i32);
                out_row[o + 2] =
                    clamp_u8(((fg[2] + (bg[2] - fg[2]) * t) * 255.0 + 0.5).floor() as i32);
                out_row[o + 3] = 255;
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 3. Lens Flare
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LensFlareType {
    Zoom,
    Prime35,
    Prime105,
    MoviePrime,
}

pub fn lens_flare(
    surface: &Surface,
    center_x: f32,
    center_y: f32,
    brightness: f32,
    lens: LensFlareType,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return lens_flare(&u8_in, center_x, center_y, brightness, lens)
            .converted(surface.depth(), surface.color_encoding());
    }
    let wf = w as f32;
    let hf = h as f32;
    let cx = center_x * wf;
    let cy = center_y * hf;
    let mx = wf * 0.5;
    let my = hf * 0.5;
    let scale = wf.hypot(hf).max(1.0) / 1000.0;
    let bright = brightness / 100.0;
    type GhostSpec = (f32, f32, [f32; 3], f32);
    type FlarePreset = (f32, f32, f32, f32, f32, f32, &'static [GhostSpec]);
    let (core, glow, ring, ring_w, rays, streak, ghosts): FlarePreset = match lens {
        LensFlareType::Zoom => (
            14.0,
            90.0,
            0.0,
            0.0,
            0.5,
            0.0,
            &[
                (0.35, 10.0, [0.6, 0.8, 1.0], 0.18),
                (0.60, 26.0, [0.5, 1.0, 0.6], 0.10),
                (0.85, 6.0, [1.0, 0.7, 0.4], 0.25),
                (1.25, 40.0, [0.7, 0.5, 1.0], 0.08),
                (1.50, 16.0, [0.7, 0.7, 1.0], 0.15),
                (1.90, 70.0, [0.5, 0.7, 1.0], 0.06),
            ],
        ),
        LensFlareType::Prime35 => (
            12.0,
            70.0,
            90.0,
            6.0,
            0.3,
            0.0,
            &[
                (0.70, 18.0, [0.6, 1.0, 0.7], 0.12),
                (1.40, 30.0, [1.0, 0.7, 0.5], 0.09),
            ],
        ),
        LensFlareType::Prime105 => (
            22.0,
            130.0,
            0.0,
            0.0,
            0.8,
            0.0,
            &[
                (0.50, 14.0, [1.0, 0.8, 0.5], 0.12),
                (1.60, 50.0, [0.6, 0.7, 1.0], 0.07),
            ],
        ),
        LensFlareType::MoviePrime => (
            10.0,
            60.0,
            0.0,
            0.0,
            0.2,
            1.0,
            &[
                (0.40, 8.0, [0.5, 0.7, 1.0], 0.20),
                (1.00, 20.0, [0.4, 0.6, 1.0], 0.12),
                (1.60, 12.0, [0.5, 0.7, 1.0], 0.16),
            ],
        ),
    };
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let yf = y as f32 + 0.5;
            for x in 0..w {
                let xf = x as f32 + 0.5;
                let dx = xf - cx;
                let dy = yf - cy;
                let d = (dx * dx + dy * dy).sqrt();
                let q = d / (core * scale);
                let g = (-q * q).exp() + 0.35 * (-d / (glow * scale)).exp();
                let mut f = [g, g * 0.95, g * 0.85];
                if rays > 0.0 {
                    let th = dy.atan2(dx);
                    let a = (th * 12.0).sin() * 0.5 + 0.5;
                    let b = (th * 7.0 + 1.3).sin() * 0.5 + 0.5;
                    let a4 = a * a * a * a;
                    let b4 = b * b * b * b;
                    let m = a4 * a4 + b4 * b4 * b4 * 0.6;
                    let rr = rays * m * (-d / (glow * 1.6 * scale)).exp() * 0.6;
                    f[0] += rr;
                    f[1] += rr;
                    f[2] += rr;
                }
                if streak > 0.0 {
                    let st =
                        (-dy.abs() / (2.5 * scale)).exp() * (-dx.abs() / (450.0 * scale)).exp();
                    f[0] += st * 0.5;
                    f[1] += st * 0.7;
                    f[2] += st;
                }
                if ring > 0.0 {
                    for (k, &off) in [1.04f32, 1.0, 0.96].iter().enumerate() {
                        let rd = (d - ring * scale * off) / (ring_w * scale);
                        f[k] += 0.18 * (-rd * rd).exp();
                    }
                }
                for &(t, r, tint, k) in ghosts {
                    let gx = cx + (mx - cx) * t * 2.0;
                    let gy = cy + (my - cy) * t * 2.0;
                    let gdx = xf - gx;
                    let gdy = yf - gy;
                    let gd = (gdx * gdx + gdy * gdy).sqrt() / (r * scale);
                    if gd < 1.2 {
                        let e = smoothstep(1.0, 0.85, gd) * (0.6 + 0.4 * gd);
                        for c in 0..3 {
                            f[c] += e * k * tint[c];
                        }
                    }
                }
                let si = (y * w + x) * 4;
                let o = x * 4;
                for c in 0..3 {
                    let p = src[si + c] as f32 / 255.0;
                    let v = 1.0 - (1.0 - p) * (1.0 - (f[c] * bright).clamp(0.0, 1.0));
                    out_row[o + c] = clamp_u8((v.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
                }
                out_row[o + 3] = src[si + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 4. Lighting Effects (Blinn-Phong multi-light + bump texture)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightKind {
    Spot,
    Point,
    Infinite,
}

#[derive(Debug, Clone, Copy)]
pub struct LightSource {
    pub kind: LightKind,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub target_x: f32,
    pub target_y: f32,
    pub angle: f32,
    pub elevation: f32,
    pub intensity: f32,
    pub radius: f32,
    pub cone: f32,
    pub hotspot: f32,
    pub color: [f32; 3],
}

impl Default for LightSource {
    fn default() -> Self {
        Self {
            kind: LightKind::Spot,
            x: 0.3,
            y: 0.25,
            z: 0.5,
            target_x: 0.55,
            target_y: 0.55,
            angle: 135.0,
            elevation: 45.0,
            intensity: 45.0,
            radius: 0.8,
            cone: 55.0,
            hotspot: 50.0,
            color: [1.0, 0.98, 0.92],
        }
    }
}

#[derive(Debug, Clone)]
pub struct LightingParams {
    pub lights: Vec<LightSource>,
    pub gloss: f32,
    pub metallic: f32,
    pub exposure: f32,
    pub ambience: f32,
    pub bump_height: f32,
    pub use_luma_bump: bool,
}

impl Default for LightingParams {
    fn default() -> Self {
        Self {
            lights: vec![LightSource::default()],
            gloss: 20.0,
            metallic: 0.0,
            exposure: 0.0,
            ambience: 15.0,
            bump_height: 0.0,
            use_luma_bump: false,
        }
    }
}

#[inline]
fn norm3(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-9);
    [v[0] / l, v[1] / l, v[2] / l]
}

#[inline]
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn lighting_effects(surface: &Surface, params: &LightingParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return lighting_effects(&u8_in, params)
            .converted(surface.depth(), surface.color_encoding());
    }
    let bw = w as f32;
    let bh = h as f32;
    let short = bw.min(bh).max(1.0);
    let height = params.bump_height / 100.0 * 0.06 * short;
    let shininess = 2.0f32.powf(1.0 + (params.gloss + 100.0) / 200.0 * 7.0);
    let specular = (params.gloss + 100.0) / 200.0 * 0.7;
    let metal = (params.metallic + 100.0) / 200.0;
    let exposure = 2.0f32.powf(params.exposure / 50.0);
    let ambient = params.ambience / 100.0 * 0.5;
    let rad = PI / 180.0;
    let src = surface.bytes();
    let bump = |xx: i32, yy: i32| -> f32 {
        let cx = xx.clamp(0, w as i32 - 1) as usize;
        let cy = yy.clamp(0, h as i32 - 1) as usize;
        let i = (cy * w + cx) * 4;
        (0.299 * src[i] as f32 + 0.587 * src[i + 1] as f32 + 0.114 * src[i + 2] as f32) / 255.0
    };
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let fy = y as f32 + 0.5;
            for x in 0..w {
                let fx = x as f32 + 0.5;
                let si = (y * w + x) * 4;
                let base = [
                    src[si] as f32 / 255.0,
                    src[si + 1] as f32 / 255.0,
                    src[si + 2] as f32 / 255.0,
                ];
                let n = if params.use_luma_bump && height > 0.0 {
                    let hx = (bump(x as i32 + 1, y as i32) - bump(x as i32 - 1, y as i32))
                        * 0.5
                        * height;
                    let hy = (bump(x as i32, y as i32 + 1) - bump(x as i32, y as i32 - 1))
                        * 0.5
                        * height;
                    norm3([-hx, -hy, 1.0])
                } else {
                    [0.0, 0.0, 1.0]
                };
                let mut lit = [ambient; 3];
                let mut hi = [0.0f32; 3];
                for l in &params.lights {
                    let pos = [l.x * bw, l.y * bh, l.z * short];
                    let v = [pos[0] - fx, pos[1] - fy, pos[2]];
                    let (dir, att) = match l.kind {
                        LightKind::Infinite => {
                            let a = l.angle * rad;
                            let e = l.elevation * rad;
                            (
                                norm3([a.cos() * e.cos(), -a.sin() * e.cos(), e.sin()]),
                                1.0f32,
                            )
                        }
                        LightKind::Point => {
                            let reach = (l.radius * short).max(1.0);
                            let dist = (v[0] * v[0] + v[1] * v[1]).sqrt();
                            let f = (1.0 - dist / reach).clamp(0.0, 1.0);
                            (norm3(v), f * f)
                        }
                        LightKind::Spot => {
                            let d = norm3(v);
                            let tgt = [l.target_x * bw, l.target_y * bh, 0.0];
                            let axis = norm3([tgt[0] - pos[0], tgt[1] - pos[1], tgt[2] - pos[2]]);
                            let cosine = -dot3(d, axis);
                            let outer = (l.cone * rad).cos();
                            let inner = ((l.cone * (l.hotspot / 100.0)) * rad)
                                .cos()
                                .max(outer + 1e-4);
                            let t = ((cosine - outer) / (inner - outer)).clamp(0.0, 1.0);
                            (d, t * t * (3.0 - 2.0 * t))
                        }
                    };
                    if att <= 0.0 {
                        continue;
                    }
                    let intensity = l.intensity / 50.0 * att;
                    let ndl = dot3(n, dir).max(0.0);
                    let half = norm3([dir[0], dir[1], dir[2] + 1.0]);
                    let shine = dot3(n, half).max(0.0).powf(shininess) * specular;
                    for k in 0..3 {
                        lit[k] += ndl * intensity * l.color[k];
                        let col = l.color[k] * (1.0 - metal) + base[k] * metal;
                        hi[k] += shine * intensity.max(0.0) * col;
                    }
                }
                let o = x * 4;
                for k in 0..3 {
                    let c = ((base[k] * lit[k] + hi[k]) * exposure).clamp(0.0, 1.0);
                    out_row[o + k] = clamp_u8((c * 255.0 + 0.5).floor() as i32);
                }
                out_row[o + 3] = src[si + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 5. Relight (Retinex shading recovery + directional Lambertian light)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct RelightParams {
    pub angle: f32,
    pub elevation: f32,
    pub intensity: f32,
    pub ambient: f32,
    pub softness: f32,
    pub warmth: f32,
}

impl Default for RelightParams {
    fn default() -> Self {
        Self {
            angle: 135.0,
            elevation: 45.0,
            intensity: 60.0,
            ambient: 50.0,
            softness: 40.0,
            warmth: 10.0,
        }
    }
}

pub fn relight(surface: &Surface, params: RelightParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return relight(&u8_in, params).converted(surface.depth(), surface.color_encoding());
    }
    let sig = ((params.softness / 100.0) * 0.08 * (w.min(h) as f32)).clamp(2.0, 96.0);
    let step = (sig.round() as i32).clamp(1, 32);
    let r = (sig * 3.0).ceil() as i32;
    let mut kw: Vec<f32> = (-r..=r)
        .map(|k| (-((k * k) as f32) / (2.0 * sig * sig)).exp())
        .collect();
    let sum: f32 = kw.iter().sum();
    for v in &mut kw {
        *v /= sum;
    }

    let src = surface.bytes();
    let n = w * h;
    let mut luma = vec![0.0f32; n];
    for i in 0..n {
        luma[i] = (0.2126 * src[i * 4] as f32
            + 0.7152 * src[i * 4 + 1] as f32
            + 0.0722 * src[i * 4 + 2] as f32)
            / 255.0;
    }
    let mut tmp = vec![0.0f32; n];
    tmp.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, slot) in row.iter_mut().enumerate() {
                let mut acc = 0.0f32;
                for (ki, &wt) in kw.iter().enumerate() {
                    let xx = (x as i32 + ki as i32 - r).clamp(0, w as i32 - 1) as usize;
                    acc += luma[y * w + xx] * wt;
                }
                *slot = acc;
            }
        });
    let mut shading = vec![0.0f32; n];
    shading
        .par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            for x in 0..w {
                let mut acc = 0.0f32;
                for (ki, &wt) in kw.iter().enumerate() {
                    let yy = (y as i32 + ki as i32 - r).clamp(0, h as i32 - 1) as usize;
                    acc += tmp[yy * w + x] * wt;
                }
                row[x] = acc;
            }
        });

    let rad = PI / 180.0;
    let a = params.angle * rad;
    let e = params.elevation * rad;
    let dir = norm3([a.cos() * e.cos(), -a.sin() * e.cos(), e.sin()]);
    let warm = params.warmth / 100.0;
    let color = if warm >= 0.0 {
        [1.0 + 0.15 * warm, 1.0 - 0.05 * warm, 1.0 - 0.25 * warm]
    } else {
        [1.0 + 0.20 * warm, 1.0 + 0.10 * warm, 1.0 - 0.15 * warm]
    };
    let ambient = params.ambient / 100.0;
    let intensity = params.intensity / 100.0;
    let sample = |xx: i32, yy: i32| {
        shading[yy.clamp(0, h as i32 - 1) as usize * w + xx.clamp(0, w as i32 - 1) as usize]
    };

    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            for x in 0..w {
                let si = (y * w + x) * 4;
                let o = x * 4;
                if src[si + 3] == 0 {
                    out_row[o..o + 4].copy_from_slice(&src[si..si + 4]);
                    continue;
                }
                let s = sample(x as i32, y as i32).max(0.04);
                let nx =
                    (sample(x as i32 - step, y as i32) - sample(x as i32 + step, y as i32)) * 2.0;
                let ny =
                    (sample(x as i32, y as i32 - step) - sample(x as i32, y as i32 + step)) * 2.0;
                let nvec = norm3([nx, ny, 1.0]);
                let light = ambient + intensity * dot3(nvec, dir).max(0.0);
                for c in 0..3 {
                    let v = ((src[si + c] as f32 / 255.0) / s * light * color[c]).clamp(0.0, 1.0);
                    out_row[o + c] = clamp_u8((v * 255.0 + 0.5).floor() as i32);
                }
                out_row[o + 3] = src[si + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}
