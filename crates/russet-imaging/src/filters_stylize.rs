//! Stylize filters ported from Photato Build 1089 (`StylizeEngine`, `PhotoshopCalibratedEngine`, `PhotoshopCalibratedWave8`).
//!
//! Includes:
//! - `diffuse` (Normal / Darken Only / Lighten Only / Anisotropic)
//! - `extrude` (Blocks & Pyramids, Random / Level-Based depth, Solid Front Faces)
//! - `oil_paint` (exact PS 27.2.0 Wave 8 Sobel structure tensor + Gaussian LIC + 1/256 GPU quantization + Phong relief)
//! - `tiles` (random cell offsets + Background/Foreground/Inverse/Unaltered fill)
//! - `trace_contour` (exact PS 27.2.0 4-neighbor contour crossing Lower/Upper)
//! - `wind` (Wind / Blast / Stagger, From Left / From Right)

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};
use std::f64::consts::PI;

#[inline]
fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

#[inline]
fn hash_u32(x: i32, y: i32, channel: u32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ channel.wrapping_mul(0xcb1a_b31f)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    ((h >> 8) as f32) / 16_777_216.0
}

#[inline]
fn floor_div(x: i32, d: i32) -> i32 {
    let q = x / d;
    let r = x % d;
    if r != 0 && ((r < 0) != (d < 0)) {
        q - 1
    } else {
        q
    }
}

#[inline]
fn luma_u8(src: &[u8], i: usize) -> f32 {
    (0.299 * src[i] as f32 + 0.587 * src[i + 1] as f32 + 0.114 * src[i + 2] as f32) / 255.0
}

// ---------------------------------------------------------------------------
// 1. Diffuse
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffuseMode {
    Normal,
    DarkenOnly,
    LightenOnly,
    Anisotropic,
}

pub fn diffuse(surface: &Surface, mode: DiffuseMode, seed: u32) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return diffuse(&u8_in, mode, seed).converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let ring: [(i32, i32); 8] = [
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
        (0, -1),
        (1, -1),
    ];
    let mut dst = src.to_vec();
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            for x in 0..w {
                let ic = (y * w + x) * 4;
                let o = x * 4;
                let get_idx = |xx: i32, yy: i32| {
                    let cx = xx.clamp(0, w as i32 - 1) as usize;
                    let cy = yy.clamp(0, h as i32 - 1) as usize;
                    (cy * w + cx) * 4
                };
                if mode == DiffuseMode::Anisotropic {
                    let me = luma_u8(src, ic);
                    let start = (hash_u32(x as i32, y as i32, 3, seed) * 8.0) as usize;
                    let mut best = f32::MAX;
                    let mut chosen = ic;
                    for k in 0..8 {
                        let (dx, dy) = ring[(start + k) % 8];
                        let vi = get_idx(x as i32 + dx, y as i32 + dy);
                        let dist = (luma_u8(src, vi) - me).abs();
                        if dist < best {
                            best = dist;
                            chosen = vi;
                        }
                    }
                    for c in 0..4 {
                        out_row[o + c] =
                            (src[ic + c] as u16 + src[chosen + c] as u16).div_ceil(2) as u8;
                    }
                } else {
                    let dx = (hash_u32(x as i32, y as i32, 1, seed) * 3.0) as i32 - 1;
                    let dy = (hash_u32(x as i32, y as i32, 2, seed) * 3.0) as i32 - 1;
                    let vi = get_idx(x as i32 + dx, y as i32 + dy);
                    if src[vi + 3] == 0 && src[ic + 3] > 0 && mode != DiffuseMode::Normal {
                        continue;
                    }
                    let take = match mode {
                        DiffuseMode::Normal => true,
                        DiffuseMode::DarkenOnly => luma_u8(src, vi) < luma_u8(src, ic),
                        DiffuseMode::LightenOnly => luma_u8(src, vi) > luma_u8(src, ic),
                        DiffuseMode::Anisotropic => false,
                    };
                    if take {
                        out_row[o..o + 4].copy_from_slice(&src[vi..vi + 4]);
                    }
                }
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 2. Trace Contour (exact PS 27.2.0 4-neighbor contour crossing)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContourEdge {
    Lower,
    Upper,
}

pub fn trace_contour(surface: &Surface, level: i32, edge: ContourEdge) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return trace_contour(&u8_in, level, edge)
            .converted(surface.depth(), surface.color_encoding());
    }
    let lv = level.clamp(0, 255) as u8;
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            for x in 0..w {
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(w - 1);
                let ic = (y * w + x) * 4;
                let il = (y * w + xm) * 4;
                let ir = (y * w + xp) * 4;
                let iu = (ym * w + x) * 4;
                let id = (yp * w + x) * 4;
                let o = x * 4;
                for c in 0..3 {
                    let v = src[ic + c];
                    let (n0, n1, n2, n3) = (src[il + c], src[ir + c], src[iu + c], src[id + c]);
                    let hit = match edge {
                        ContourEdge::Lower => v >= lv && (n0 < lv || n1 < lv || n2 < lv || n3 < lv),
                        ContourEdge::Upper => {
                            (v <= lv && (n0 > lv || n1 > lv || n2 > lv || n3 > lv))
                                || (v == 255 && (n0 < 255 || n1 < 255 || n2 < 255 || n3 < 255))
                        }
                    };
                    out_row[o + c] = if hit { 0 } else { 255 };
                }
                out_row[o + 3] = src[ic + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 3. Tiles
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TilesFill {
    Background,
    Foreground,
    Inverse,
    Unaltered,
}

pub fn tiles(
    surface: &Surface,
    count: usize,
    max_offset_pct: f32,
    fill: TilesFill,
    foreground: [u8; 4],
    background: [u8; 4],
    seed: u32,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return tiles(
            &u8_in,
            count,
            max_offset_pct,
            fill,
            foreground,
            background,
            seed,
        )
        .converted(surface.depth(), surface.color_encoding());
    }
    let cnt = count.clamp(1, 99) as f32;
    let tile_size = ((w.min(h) as f32) / cnt).max(1.0);
    let offset = (max_offset_pct / 100.0) * tile_size;
    let src = surface.bytes();
    let mut dst = src.to_vec();
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let fy = y as f32 + 0.5;
            let gy = (fy / tile_size).floor() as i32;
            for x in 0..w {
                let fx = x as f32 + 0.5;
                let gx = (fx / tile_size).floor() as i32;
                let mut hit: Option<(i32, i32, f32, f32)> = None;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let cx = gx + dx;
                        let cy = gy + dy;
                        if cx < 0 || cy < 0 {
                            continue;
                        }
                        if (cx as f32) * tile_size >= w as f32
                            || (cy as f32) * tile_size >= h as f32
                        {
                            continue;
                        }
                        let ox = (hash_u32(cx, cy, 31, seed) * 2.0 - 1.0) * offset;
                        let oy = (hash_u32(cx, cy, 32, seed) * 2.0 - 1.0) * offset;
                        let u = fx - ox - (cx as f32) * tile_size;
                        let v = fy - oy - (cy as f32) * tile_size;
                        if u >= 0.0 && v >= 0.0 && u < tile_size && v < tile_size {
                            let replace = match hit {
                                None => true,
                                Some((hx, hy, _, _)) => cy > hy || (cy == hy && cx > hx),
                            };
                            if replace {
                                hit = Some((cx, cy, ox, oy));
                            }
                        }
                    }
                }
                let o = x * 4;
                if let Some((_, _, ox, oy)) = hit {
                    let sx = (fx - ox).floor().clamp(0.0, (w - 1) as f32) as usize;
                    let sy = (fy - oy).floor().clamp(0.0, (h - 1) as f32) as usize;
                    let si = (sy * w + sx) * 4;
                    out_row[o..o + 4].copy_from_slice(&src[si..si + 4]);
                } else {
                    let ic = (y * w + x) * 4;
                    match fill {
                        TilesFill::Background => out_row[o..o + 4].copy_from_slice(&background),
                        TilesFill::Foreground => out_row[o..o + 4].copy_from_slice(&foreground),
                        TilesFill::Inverse => {
                            out_row[o] = 255 - src[ic];
                            out_row[o + 1] = 255 - src[ic + 1];
                            out_row[o + 2] = 255 - src[ic + 2];
                            out_row[o + 3] = src[ic + 3];
                        }
                        TilesFill::Unaltered => {}
                    }
                }
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 4. Wind
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindMethod {
    Wind,
    Blast,
    Stagger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindDirection {
    FromRight,
    FromLeft,
}

pub fn wind(surface: &Surface, method: WindMethod, direction: WindDirection, seed: u32) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return wind(&u8_in, method, direction, seed)
            .converted(surface.depth(), surface.color_encoding());
    }
    let length: i32 = match method {
        WindMethod::Wind => 16,
        WindMethod::Blast => 40,
        WindMethod::Stagger => 12,
    };
    let d: i32 = if direction == WindDirection::FromRight {
        -1
    } else {
        1
    };
    let src = surface.bytes();
    let mut dst = src.to_vec();
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let get_idx = |xx: i32| (y * w + xx.clamp(0, w as i32 - 1) as usize) * 4;
            for x in 0..w {
                let o = x * 4;
                if method == WindMethod::Stagger {
                    let seg_len = 8 + (hash_u32(0, y as i32, 41, seed) * 32.0) as i32;
                    let phase = (hash_u32(1, y as i32, 42, seed) * seg_len as f32) as i32;
                    let seg = floor_div((x as i32) * d + phase, seg_len);
                    let r = hash_u32(seg, y as i32, 43, seed);
                    let shift = (r * r * (length as f32)) as i32;
                    let si = get_idx(x as i32 - d * shift);
                    out_row[o..o + 4].copy_from_slice(&src[si..si + 4]);
                } else {
                    let strength = if method == WindMethod::Blast {
                        8.0f32
                    } else {
                        4.0f32
                    };
                    let mut best = 0.0f32;
                    let mut src_x = x as i32;
                    for k in 1..=length {
                        let sx = x as i32 - d * k;
                        let r = hash_u32(sx, y as i32, 44, seed);
                        let len = (r * r * (length as f32)).max(1.0);
                        if (k as f32) > len {
                            continue;
                        }
                        let edge = ((luma_u8(src, get_idx(sx)) - luma_u8(src, get_idx(sx - d)))
                            .abs()
                            * strength)
                            .min(1.0);
                        let wt = edge * (1.0 - (k as f32) / (len + 1.0));
                        if wt > best {
                            best = wt;
                            src_x = sx;
                        }
                    }
                    if best > 0.0 {
                        let ic = (y * w + x) * 4;
                        let si = get_idx(src_x);
                        for c in 0..4 {
                            let p = src[ic + c] as f32;
                            let q = src[si + c] as f32;
                            out_row[o + c] = clamp_u8((p + (q - p) * best + 0.5).floor() as i32);
                        }
                    }
                }
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 5. Extrude (Blocks & Pyramids)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtrudeType {
    Blocks,
    Pyramids,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtrudeDepthMode {
    Random,
    LevelBased,
}

#[allow(clippy::too_many_arguments)]
pub fn extrude(
    surface: &Surface,
    kind: ExtrudeType,
    size: usize,
    depth: f32,
    depth_mode: ExtrudeDepthMode,
    solid_front_faces: bool,
    mask_incomplete: bool,
    seed: u32,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let cs = size.clamp(2, 255);
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return extrude(
            &u8_in,
            kind,
            cs,
            depth,
            depth_mode,
            solid_front_faces,
            mask_incomplete,
            seed,
        )
        .converted(surface.depth(), surface.color_encoding());
    }
    let gw = w.div_ceil(cs);
    let gh = h.div_ceil(cs);
    let half = (cs as f32) * 0.5;
    let bcx = (w as f32) * 0.5;
    let bcy = (h as f32) * 0.5;
    let half_diag = ((w as f32).hypot(h as f32) * 0.5).max(1.0);
    let reach = depth * 0.25;
    let src = surface.bytes();

    let mut colors = vec![[0.0f32; 4]; gw * gh];
    let mut heights = vec![0.0f32; gw * gh];
    let step = (cs / 8).max(1);
    for gy in 0..gh {
        for gx in 0..gw {
            let mut sum = [0.0f32; 4];
            let mut cnt = 0.0f32;
            let mut y = gy * cs;
            while y < (gy + 1) * cs && y < h {
                let mut x = gx * cs;
                while x < (gx + 1) * cs && x < w {
                    let i = (y * w + x) * 4;
                    let a = src[i + 3] as f32 / 255.0;
                    sum[0] += (src[i] as f32 / 255.0) * a;
                    sum[1] += (src[i + 1] as f32 / 255.0) * a;
                    sum[2] += (src[i + 2] as f32 / 255.0) * a;
                    sum[3] += a;
                    cnt += 1.0;
                    x += step;
                }
                y += step;
            }
            if cnt > 0.0 {
                for v in &mut sum {
                    *v /= cnt;
                }
            }
            if sum[3] > 1e-7 {
                sum[0] /= sum[3];
                sum[1] /= sum[3];
                sum[2] /= sum[3];
            } else {
                sum[0] = 0.0;
                sum[1] = 0.0;
                sum[2] = 0.0;
            }
            colors[gy * gw + gx] = sum;
            heights[gy * gw + gx] = if depth_mode == ExtrudeDepthMode::LevelBased {
                (0.299 * sum[0] + 0.587 * sum[1] + 0.114 * sum[2]).clamp(0.0, 1.0)
            } else {
                hash_u32(gx as i32, gy as i32, 21, seed)
            };
        }
    }

    let included = |gx: i32, gy: i32| -> bool {
        gx >= 0
            && gy >= 0
            && (gx as usize) < gw
            && (gy as usize) < gh
            && (!mask_incomplete || ((gx as usize + 1) * cs <= w && (gy as usize + 1) * cs <= h))
    };
    let interval = |p: f32, m: f32, o: f32| -> Option<(f32, f32)> {
        if o.abs() < 1e-6 {
            return if (p - m).abs() <= half {
                Some((0.0, 1.0))
            } else {
                None
            };
        }
        let a = (p - m - half) / o;
        let b = (p - m + half) / o;
        let lo = a.min(b).max(0.0);
        let hi = a.max(b).min(1.0);
        if lo <= hi {
            Some((lo, hi))
        } else {
            None
        }
    };
    let radius = (reach / (cs as f32)).ceil() as i32 + 1;
    let inv_sqrt2 = 1.0 / 2.0f32.sqrt();
    let mut dst = src.to_vec();
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let fy = y as f32 + 0.5;
            let gy = (y / cs) as i32;
            for x in 0..w {
                let fx = x as f32 + 0.5;
                let gx = (x / cs) as i32;
                let o = x * 4;
                if kind == ExtrudeType::Pyramids {
                    if !included(gx, gy) {
                        continue;
                    }
                    let ci = (gy as usize) * gw + (gx as usize);
                    let u = fx - ((gx as usize * cs) as f32 + half);
                    let v = fy - ((gy as usize * cs) as f32 + half);
                    let hh = heights[ci] * depth / 255.0 * (cs as f32);
                    let (nx, ny) = if u.abs() >= v.abs() {
                        (if u < 0.0 { -hh } else { hh }, 0.0)
                    } else {
                        (0.0, if v < 0.0 { -hh } else { hh })
                    };
                    let nrm = (nx * nx + ny * ny + half * half).sqrt();
                    let lamb = ((nx * -0.5 + ny * -0.5 + half * inv_sqrt2) / nrm).max(0.0);
                    let k = 0.35 + 0.9 * lamb;
                    let col = colors[ci];
                    out_row[o] =
                        clamp_u8(((col[0] * k).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
                    out_row[o + 1] =
                        clamp_u8(((col[1] * k).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
                    out_row[o + 2] =
                        clamp_u8(((col[2] * k).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
                    out_row[o + 3] =
                        clamp_u8((col[3].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
                    continue;
                }
                let mut best: Option<(f32, usize, usize, i32)> = None;
                let cy0 = (gy - radius).max(0);
                let cy1 = (gy + radius).min(gh as i32 - 1);
                let cx0 = (gx - radius).max(0);
                let cx1 = (gx + radius).min(gw as i32 - 1);
                for cy in cy0..=cy1 {
                    for cx in cx0..=cx1 {
                        if !included(cx, cy) {
                            continue;
                        }
                        let hh = heights[cy as usize * gw + cx as usize];
                        if let Some((bh, _, _, _)) = best {
                            if bh >= hh {
                                continue;
                            }
                        }
                        let mx = (cx as usize * cs) as f32 + half;
                        let my = (cy as usize * cs) as f32 + half;
                        let off = reach * hh / half_diag;
                        let ox = (mx - bcx) * off;
                        let oy = (my - bcy) * off;
                        if let (Some(ix), Some(iy)) = (interval(fx, mx, ox), interval(fy, my, oy)) {
                            if ix.0.max(iy.0) <= ix.1.min(iy.1) {
                                let face = if ix.1.min(iy.1) >= 1.0 {
                                    0
                                } else if ix.1 < iy.1 {
                                    if ox > 0.0 {
                                        1
                                    } else {
                                        2
                                    }
                                } else if oy > 0.0 {
                                    3
                                } else {
                                    4
                                };
                                best = Some((hh, cx as usize, cy as usize, face));
                            }
                        }
                    }
                }
                if let Some((bh, bx, by, face)) = best {
                    let col = colors[by * gw + bx];
                    if face == 0 && !solid_front_faces {
                        let mx = (bx * cs) as f32 + half;
                        let my = (by * cs) as f32 + half;
                        let off = reach * bh / half_diag;
                        let sx = ((fx - (mx - bcx) * off).floor() as i32)
                            .clamp((bx * cs) as i32, (((bx + 1) * cs).min(w) - 1) as i32)
                            as usize;
                        let sy = ((fy - (my - bcy) * off).floor() as i32)
                            .clamp((by * cs) as i32, (((by + 1) * cs).min(h) - 1) as i32)
                            as usize;
                        let si = (sy * w + sx) * 4;
                        out_row[o..o + 4].copy_from_slice(&src[si..si + 4]);
                    } else {
                        let strn = match face {
                            0 => 1.0,
                            1 => 0.85,
                            2 => 0.55,
                            3 => 0.95,
                            _ => 0.45,
                        };
                        out_row[o] = clamp_u8(
                            ((col[0] * strn).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32,
                        );
                        out_row[o + 1] = clamp_u8(
                            ((col[1] * strn).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32,
                        );
                        out_row[o + 2] = clamp_u8(
                            ((col[2] * strn).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32,
                        );
                        out_row[o + 3] =
                            clamp_u8((col[3].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
                    }
                }
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 6. Oil Paint (exact PS 27.2.0 Wave 8 Sobel tensor + Gaussian LIC + Phong impasto)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct OilPaintParams {
    pub stylization: f64,
    pub cleanliness: f64,
    pub scale: f64,
    pub bristle_detail: f64,
    pub lighting: bool,
    pub angle: f64,
    pub shine: f64,
}

impl Default for OilPaintParams {
    fn default() -> Self {
        Self {
            stylization: 4.0,
            cleanliness: 3.0,
            scale: 1.0,
            bristle_detail: 0.0,
            lighting: false,
            angle: -60.0,
            shine: 0.0,
        }
    }
}

pub fn oil_paint(surface: &Surface, s: OilPaintParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return oil_paint(&u8_in, s).converted(surface.depth(), surface.color_encoding());
    }
    let n = w * h;
    let src = surface.bytes();
    // 1. 3x3 RGB Sobel structure tensor directly on packed RGBA8 (eliminates 6MB f64 unpack)
    let stride = w * 4;
    let mut t_e = vec![0.0f64; n];
    let mut t_f = vec![0.0f64; n];
    let mut t_g = vec![0.0f64; n];
    t_e.par_chunks_exact_mut(w)
        .zip(t_f.par_chunks_exact_mut(w))
        .zip(t_g.par_chunks_exact_mut(w))
        .enumerate()
        .for_each(|(y, ((re, rf), rg))| {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            let r0 = &src[ym * stride..(ym + 1) * stride];
            let r1 = &src[y * stride..(y + 1) * stride];
            let r2 = &src[yp * stride..(yp + 1) * stride];
            for x in 0..w {
                let xm = x.saturating_sub(1) * 4;
                let xc = x * 4;
                let xp = (x + 1).min(w - 1) * 4;

                let gx_r = (r0[xp] as i32 + 2 * r1[xp] as i32 + r2[xp] as i32
                    - r0[xm] as i32
                    - 2 * r1[xm] as i32
                    - r2[xm] as i32) as f64;
                let gy_r = (r2[xm] as i32 + 2 * r2[xc] as i32 + r2[xp] as i32
                    - r0[xm] as i32
                    - 2 * r0[xc] as i32
                    - r0[xp] as i32) as f64;
                let gx_g = (r0[xp + 1] as i32 + 2 * r1[xp + 1] as i32 + r2[xp + 1] as i32
                    - r0[xm + 1] as i32
                    - 2 * r1[xm + 1] as i32
                    - r2[xm + 1] as i32) as f64;
                let gy_g = (r2[xm + 1] as i32 + 2 * r2[xc + 1] as i32 + r2[xp + 1] as i32
                    - r0[xm + 1] as i32
                    - 2 * r0[xc + 1] as i32
                    - r0[xp + 1] as i32) as f64;
                let gx_b = (r0[xp + 2] as i32 + 2 * r1[xp + 2] as i32 + r2[xp + 2] as i32
                    - r0[xm + 2] as i32
                    - 2 * r1[xm + 2] as i32
                    - r2[xm + 2] as i32) as f64;
                let gy_b = (r2[xm + 2] as i32 + 2 * r2[xc + 2] as i32 + r2[xp + 2] as i32
                    - r0[xm + 2] as i32
                    - 2 * r0[xc + 2] as i32
                    - r0[xp + 2] as i32) as f64;

                re[x] = gx_r * gx_r + gx_g * gx_g + gx_b * gx_b;
                rf[x] = gx_r * gy_r + gx_g * gy_g + gx_b * gy_b;
                rg[x] = gy_r * gy_r + gy_g * gy_g + gy_b * gy_b;
            }
        });

    // 2. Separable finite-radius Gaussian tensor smoothing
    let styl = s.stylization.max(0.0);
    let rt = (2.0 * styl).round() as i32;
    if rt > 0 && styl > 0.0 {
        let kw: Vec<f64> = (-rt..=rt)
            .map(|k| (-((k * k) as f64) * (0.5 / (styl * styl))).exp())
            .collect();
        let full_w: f64 = kw.iter().sum();
        let inv_full_w = if full_w > 1e-12 { 1.0 / full_w } else { 1.0 };
        let rtu = rt as usize;
        let blur_tensor = |arr: &mut Vec<f64>| {
            let mut tmp = vec![0.0f64; n];
            tmp.par_chunks_exact_mut(w)
                .enumerate()
                .for_each(|(y, row)| {
                    let srow = &arr[y * w..(y + 1) * w];
                    let left_end = rtu.min(w);
                    for x in 0..left_end {
                        let k_lo = (-rt).max(-(x as i32));
                        let k_hi = rt.min((w - 1 - x) as i32);
                        let mut acc = 0.0;
                        let mut ws = 0.0;
                        for k in k_lo..=k_hi {
                            let wt = kw[(k + rt) as usize];
                            acc += wt * srow[(x as i32 + k) as usize];
                            ws += wt;
                        }
                        row[x] = if ws > 1e-12 { acc / ws } else { srow[x] };
                    }
                    let mid_end = w.saturating_sub(rtu);
                    if left_end < mid_end {
                        for (x, slot) in row.iter_mut().enumerate().take(mid_end).skip(left_end) {
                            let mut acc = 0.0;
                            let base_x = x - rtu;
                            for (ki, &wt) in kw.iter().enumerate() {
                                acc += wt * srow[base_x + ki];
                            }
                            *slot = acc * inv_full_w;
                        }
                    }
                    let right_start = mid_end.max(left_end);
                    for x in right_start..w {
                        let k_lo = (-rt).max(-(x as i32));
                        let k_hi = rt.min((w - 1 - x) as i32);
                        let mut acc = 0.0;
                        let mut ws = 0.0;
                        for k in k_lo..=k_hi {
                            let wt = kw[(k + rt) as usize];
                            acc += wt * srow[(x as i32 + k) as usize];
                            ws += wt;
                        }
                        row[x] = if ws > 1e-12 { acc / ws } else { srow[x] };
                    }
                });
            arr.par_chunks_exact_mut(w)
                .enumerate()
                .for_each(|(y, row)| {
                    let k_lo = (-rt).max(-(y as i32));
                    let k_hi = rt.min((h - 1 - y) as i32);
                    let mut ws = 0.0;
                    for k in k_lo..=k_hi {
                        ws += kw[(k + rt) as usize];
                    }
                    let inv_w = if ws > 1e-12 { 1.0 / ws } else { 1.0 };
                    row.fill(0.0);
                    for k in k_lo..=k_hi {
                        let wt = kw[(k + rt) as usize];
                        let srow =
                            &tmp[(y as i32 + k) as usize * w..((y as i32 + k) as usize + 1) * w];
                        for x in 0..w {
                            row[x] += wt * srow[x];
                        }
                    }
                    for v in row.iter_mut() {
                        *v *= inv_w;
                    }
                });
        };
        blur_tensor(&mut t_e);
        blur_tensor(&mut t_f);
        blur_tensor(&mut t_g);
    }

    // 3. Interleaved tangent vector field (single cache line per pixel for vx & vy!)
    let mut v_field = vec![[0.0f64, 1.0f64]; n];
    v_field.par_iter_mut().enumerate().for_each(|(i, slot)| {
        let (e, f, g) = (t_e[i], t_f[i], t_g[i]);
        let l1 = 0.5 * (e + g + (e - g).hypot(2.0 * f));
        let ux = e - l1;
        let uy = f;
        let nrm = ux.hypot(uy);
        if nrm > 1e-12 {
            *slot = [ux / nrm, uy / nrm];
        } else {
            *slot = [0.0, 1.0];
        }
    });

    // 4. Non-renormalized bilinear Euler Gaussian LIC (1/256 fixed subpixel quantization)
    let clean = s.cleanliness.max(0.0);
    let sigma_lic = 2.0 + 1.3 * clean;
    let max_d = ((2.0 * sigma_lic).ceil() as usize).max(1);
    let inv2_lic2 = 0.5 / (sigma_lic * sigma_lic);
    let lic_w: Vec<f64> = (0..=max_d)
        .map(|k| (-((k * k) as f64) * inv2_lic2).exp())
        .collect();
    let max_xf = (w - 1) as f64;
    let max_yf = (h - 1) as f64;
    let lighting = s.lighting;

    let mut out_rgb = vec![[0.0f64; 3]; n];
    let mut bristle = if lighting {
        vec![0.0f64; n]
    } else {
        vec![0.0f64; 0]
    };

    // Fused single-pass Euler Gaussian LIC directly reading packed RGBA8 (1MB L2-resident!)
    // + interleaved tangent field (2 arrays instead of 5!).
    if lighting {
        out_rgb
            .par_chunks_exact_mut(w)
            .zip(bristle.par_chunks_exact_mut(w))
            .enumerate()
            .for_each(|(y0, (orow, brow))| {
                let row = y0 * w;
                for x0 in 0..w {
                    let i0 = row + x0;
                    let p0 = i0 * 4;
                    let mut ar = src[p0] as f64;
                    let mut ag = src[p0 + 1] as f64;
                    let mut ab = src[p0 + 2] as f64;
                    let mut b_acc = hash_u32(x0 as i32, y0 as i32, 71, 0) as f64;
                    let mut wsum = 1.0;
                    let [v0x, v0y] = v_field[i0];
                    for sgn in [1.0f64, -1.0] {
                        let mut px = x0 as f64;
                        let mut py = y0 as f64;
                        let mut pvx = v0x * sgn;
                        let mut pvy = v0y * sgn;
                        for &wt in lic_w.iter().skip(1) {
                            px += pvx;
                            py += pvy;
                            if px < 0.0 || px > max_xf || py < 0.0 || py > max_yf {
                                break;
                            }
                            let qx = (px * 256.0 + 0.5).floor() / 256.0;
                            let qy = (py * 256.0 + 0.5).floor() / 256.0;
                            let cx = qx.clamp(0.0, max_xf);
                            let cy = qy.clamp(0.0, max_yf);
                            let bx0 = cx.floor() as usize;
                            let by0 = cy.floor() as usize;
                            let bx1 = (bx0 + 1).min(w - 1);
                            let by1 = (by0 + 1).min(h - 1);
                            let fx = cx - bx0 as f64;
                            let fy = cy - by0 as f64;
                            let r0 = by0 * w;
                            let r1 = by1 * w;
                            let i00 = r0 + bx0;
                            let i10 = r0 + bx1;
                            let i01 = r1 + bx0;
                            let i11 = r1 + bx1;
                            let s00 = i00 * 4;
                            let s10 = i10 * 4;
                            let s01 = i01 * 4;
                            let s11 = i11 * 4;
                            let omx = 1.0 - fx;
                            let omy = 1.0 - fy;
                            let w00 = omx * omy;
                            let w10 = fx * omy;
                            let w01 = omx * fy;
                            let w11 = fx * fy;
                            ar += wt
                                * (src[s00] as f64 * w00
                                    + src[s10] as f64 * w10
                                    + src[s01] as f64 * w01
                                    + src[s11] as f64 * w11);
                            ag += wt
                                * (src[s00 + 1] as f64 * w00
                                    + src[s10 + 1] as f64 * w10
                                    + src[s01 + 1] as f64 * w01
                                    + src[s11 + 1] as f64 * w11);
                            ab += wt
                                * (src[s00 + 2] as f64 * w00
                                    + src[s10 + 2] as f64 * w10
                                    + src[s01 + 2] as f64 * w01
                                    + src[s11 + 2] as f64 * w11);
                            b_acc +=
                                wt * hash_u32(px.round() as i32, py.round() as i32, 71, 0) as f64;
                            wsum += wt;
                            let v00 = v_field[i00];
                            let v10 = v_field[i10];
                            let v01 = v_field[i01];
                            let v11 = v_field[i11];
                            let mut nvx = v00[0] * w00 + v10[0] * w10 + v01[0] * w01 + v11[0] * w11;
                            let mut nvy = v00[1] * w00 + v10[1] * w10 + v01[1] * w01 + v11[1] * w11;
                            if nvx * pvx + nvy * pvy < 0.0 {
                                nvx = -nvx;
                                nvy = -nvy;
                            }
                            pvx = nvx;
                            pvy = nvy;
                        }
                    }
                    orow[x0] = [ar / wsum, ag / wsum, ab / wsum];
                    brow[x0] = b_acc / wsum - 0.5;
                }
            });

        let ang = s.angle * (PI / 180.0);
        let elev = 45.0 * (PI / 180.0);
        let lx = ang.cos() * elev.cos();
        let ly = -ang.sin() * elev.cos();
        let lz = elev.sin();
        let hm = (lx * lx + ly * ly + (lz + 1.0) * (lz + 1.0)).sqrt();
        let (hx_l, hy_l, hz_l) = (lx / hm, ly / hm, (lz + 1.0) / hm);
        let amp = s.bristle_detail / 10.0;
        let shine = s.shine / 10.0;
        let flat_spec = hz_l.powf(40.0);
        let mut heights = vec![0.0f64; n];
        heights
            .par_chunks_exact_mut(w)
            .enumerate()
            .for_each(|(y, hrow)| {
                let row = y * w;
                for (x, h_slot) in hrow.iter_mut().enumerate() {
                    let i = row + x;
                    let c = out_rgb[i];
                    *h_slot = ((c[0] + c[1] + c[2]) / (255.0 * 3.0)) * 2.0 + bristle[i] * amp * 6.0;
                }
            });
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(stride)
            .zip(src.par_chunks_exact(stride))
            .enumerate()
            .for_each(|(y, (drow, srow))| {
                let ym = y.saturating_sub(1);
                let yp = (y + 1).min(h - 1);
                let r_up = &heights[ym * w..(ym + 1) * w];
                let r_mid = &heights[y * w..(y + 1) * w];
                let r_dn = &heights[yp * w..(yp + 1) * w];
                let orow = &out_rgb[y * w..(y + 1) * w];
                for x in 0..w {
                    let xm = x.saturating_sub(1);
                    let xp = (x + 1).min(w - 1);
                    let dhx = r_mid[xp] - r_mid[xm];
                    let dhy = r_dn[x] - r_up[x];
                    let nx = -dhx * 0.5;
                    let ny = -dhy * 0.5;
                    let nm = (nx * nx + ny * ny + 1.0).sqrt();
                    let ndl = (nx * lx + ny * ly + lz) / nm;
                    let ndh = ((nx * hx_l + ny * hy_l + hz_l) / nm).max(0.0);
                    let shade = 1.0 + (ndl - lz) * 1.2;
                    let spec = shine * (ndh.powf(40.0) - flat_spec).max(0.0) * 0.8 * 255.0;
                    let c = orow[x];
                    let o = x * 4;
                    drow[o] = clamp_u8((c[0] * shade + spec + 0.5).floor() as i32);
                    drow[o + 1] = clamp_u8((c[1] * shade + spec + 0.5).floor() as i32);
                    drow[o + 2] = clamp_u8((c[2] * shade + spec + 0.5).floor() as i32);
                    drow[o + 3] = srow[o + 3];
                }
            });
        Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone())
    } else {
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(stride)
            .zip(src.par_chunks_exact(stride))
            .enumerate()
            .for_each(|(y0, (drow, srow))| {
                let row = y0 * w;
                for x0 in 0..w {
                    let i0 = row + x0;
                    let o = x0 * 4;
                    let mut ar = srow[o] as f64;
                    let mut ag = srow[o + 1] as f64;
                    let mut ab = srow[o + 2] as f64;
                    let mut wsum = 1.0;
                    let [v0x, v0y] = v_field[i0];
                    for sgn in [1.0f64, -1.0] {
                        let mut px = x0 as f64;
                        let mut py = y0 as f64;
                        let mut pvx = v0x * sgn;
                        let mut pvy = v0y * sgn;
                        for &wt in lic_w.iter().skip(1) {
                            px += pvx;
                            py += pvy;
                            if px < 0.0 || px > max_xf || py < 0.0 || py > max_yf {
                                break;
                            }
                            let qx = (px * 256.0 + 0.5).floor() / 256.0;
                            let qy = (py * 256.0 + 0.5).floor() / 256.0;
                            let cx = qx.clamp(0.0, max_xf);
                            let cy = qy.clamp(0.0, max_yf);
                            let bx0 = cx.floor() as usize;
                            let by0 = cy.floor() as usize;
                            let bx1 = (bx0 + 1).min(w - 1);
                            let by1 = (by0 + 1).min(h - 1);
                            let fx = cx - bx0 as f64;
                            let fy = cy - by0 as f64;
                            let r0 = by0 * w;
                            let r1 = by1 * w;
                            let i00 = r0 + bx0;
                            let i10 = r0 + bx1;
                            let i01 = r1 + bx0;
                            let i11 = r1 + bx1;
                            let s00 = i00 * 4;
                            let s10 = i10 * 4;
                            let s01 = i01 * 4;
                            let s11 = i11 * 4;
                            let omx = 1.0 - fx;
                            let omy = 1.0 - fy;
                            let w00 = omx * omy;
                            let w10 = fx * omy;
                            let w01 = omx * fy;
                            let w11 = fx * fy;
                            ar += wt
                                * (src[s00] as f64 * w00
                                    + src[s10] as f64 * w10
                                    + src[s01] as f64 * w01
                                    + src[s11] as f64 * w11);
                            ag += wt
                                * (src[s00 + 1] as f64 * w00
                                    + src[s10 + 1] as f64 * w10
                                    + src[s01 + 1] as f64 * w01
                                    + src[s11 + 1] as f64 * w11);
                            ab += wt
                                * (src[s00 + 2] as f64 * w00
                                    + src[s10 + 2] as f64 * w10
                                    + src[s01 + 2] as f64 * w01
                                    + src[s11 + 2] as f64 * w11);
                            wsum += wt;
                            let v00 = v_field[i00];
                            let v10 = v_field[i10];
                            let v01 = v_field[i01];
                            let v11 = v_field[i11];
                            let mut nvx = v00[0] * w00 + v10[0] * w10 + v01[0] * w01 + v11[0] * w11;
                            let mut nvy = v00[1] * w00 + v10[1] * w10 + v01[1] * w01 + v11[1] * w11;
                            if nvx * pvx + nvy * pvy < 0.0 {
                                nvx = -nvx;
                                nvy = -nvy;
                            }
                            pvx = nvx;
                            pvy = nvy;
                        }
                    }
                    drow[o] = clamp_u8((ar / wsum + 0.5).floor() as i32);
                    drow[o + 1] = clamp_u8((ag / wsum + 0.5).floor() as i32);
                    drow[o + 2] = clamp_u8((ab / wsum + 0.5).floor() as i32);
                    drow[o + 3] = srow[o + 3];
                }
            });
        Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone())
    }
}
