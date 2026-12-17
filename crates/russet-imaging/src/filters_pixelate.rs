//! Pixelate filters ported from Photato Build 1089 (`PixelateEngine`, `PhotoshopCalibratedEngine`, `PhotoshopCalibratedWave8`).
//!
//! Includes:
//! - `color_halftone` (exact PS 27.2.0 Wave 8 analytical disk-in-pixel screen dots + prefix-sum cell means)
//! - `crystallize` (Voronoi cell average)
//! - `facet` (4-quadrant minimum-variance Kuwahara)
//! - `fragment` (exact PS 27.2.0 4-diagonal `(±4, ±4)` `(sum + 2) >> 2`)
//! - `mezzotint` (all 10 Photoshop patterns)
//! - `pointillize` (Voronoi painter dots with jitter over background)

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};
use std::collections::HashMap;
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
fn cell_point(x: i32, y: i32, size: f32, seed: u32) -> (f32, f32) {
    (
        (x as f32 + 0.1 + 0.8 * hash_u32(x, y, 11, seed)) * size,
        (y as f32 + 0.1 + 0.8 * hash_u32(x, y, 12, seed)) * size,
    )
}

// ---------------------------------------------------------------------------
// 1. Fragment (exact PS 27.2.0 4-diagonal (±4, ±4) average)
// ---------------------------------------------------------------------------

pub fn fragment(surface: &Surface) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return fragment(&u8_in).converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let ym = y.saturating_sub(4);
            let yp = (y + 4).min(h - 1);
            for x in 0..w {
                let xm = x.saturating_sub(4);
                let xp = (x + 4).min(w - 1);
                let i0 = (ym * w + xm) * 4;
                let i1 = (ym * w + xp) * 4;
                let i2 = (yp * w + xm) * 4;
                let i3 = (yp * w + xp) * 4;
                let ic = (y * w + x) * 4;
                let o = x * 4;
                for c in 0..3 {
                    let v = (src[i0 + c] as i32
                        + src[i1 + c] as i32
                        + src[i2 + c] as i32
                        + src[i3 + c] as i32
                        + 2)
                        >> 2;
                    out_row[o + c] = v as u8;
                }
                out_row[o + 3] = src[ic + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 2. Facet (4-quadrant minimum-variance Kuwahara)
// ---------------------------------------------------------------------------

pub fn facet(surface: &Surface) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return facet(&u8_in).converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            for x in 0..w {
                let mut best_var = f32::MAX;
                let mut best = [0.0f32; 4];
                for &(qx, qy) in &[(-2i32, -2i32), (0, -2), (-2, 0), (0, 0)] {
                    let mut sum = [0.0f32; 4];
                    let mut luma = 0.0f32;
                    let mut sq = 0.0f32;
                    for yy in (y as i32 + qy)..=(y as i32 + qy + 2) {
                        let cy = yy.clamp(0, h as i32 - 1) as usize;
                        for xx in (x as i32 + qx)..=(x as i32 + qx + 2) {
                            let cx = xx.clamp(0, w as i32 - 1) as usize;
                            let i = (cy * w + cx) * 4;
                            let r = src[i] as f32 / 255.0;
                            let g = src[i + 1] as f32 / 255.0;
                            let b = src[i + 2] as f32 / 255.0;
                            let a = src[i + 3] as f32 / 255.0;
                            let l = r * 0.299 + g * 0.587 + b * 0.114;
                            sum[0] += r;
                            sum[1] += g;
                            sum[2] += b;
                            sum[3] += a;
                            luma += l;
                            sq += l * l;
                        }
                    }
                    let mean = luma / 9.0;
                    let var = sq / 9.0 - mean * mean;
                    if var < best_var {
                        best_var = var;
                        best = [sum[0] / 9.0, sum[1] / 9.0, sum[2] / 9.0, sum[3] / 9.0];
                    }
                }
                let o = x * 4;
                out_row[o] = clamp_u8((best[0] * 255.0 + 0.5).floor() as i32);
                out_row[o + 1] = clamp_u8((best[1] * 255.0 + 0.5).floor() as i32);
                out_row[o + 2] = clamp_u8((best[2] * 255.0 + 0.5).floor() as i32);
                out_row[o + 3] = src[(y * w + x) * 4 + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 3. Mezzotint (all 10 Photoshop patterns)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MezzotintPattern {
    FineDots,
    MediumDots,
    GrainyDots,
    CoarseDots,
    ShortLines,
    MediumLines,
    LongLines,
    ShortStrokes,
    MediumStrokes,
    LongStrokes,
}

fn mezzo_threshold(pat: MezzotintPattern, x: i32, y: i32, c: u32, seed: u32) -> f32 {
    let line = |len: i32| {
        let phase = (hash_u32(0, y, c + 40, seed) * len as f32) as i32;
        hash_u32(floor_div(x + phase, len), y, c, seed)
    };
    let stroke = |len: i32| {
        let d = x - y;
        let phase = (hash_u32(d, 0, c + 50, seed) * len as f32) as i32;
        hash_u32(floor_div(x + y + phase, len), d, c + 60, seed)
    };
    match pat {
        MezzotintPattern::FineDots => hash_u32(x, y, c, seed),
        MezzotintPattern::MediumDots => hash_u32(floor_div(x, 2), floor_div(y, 2), c, seed),
        MezzotintPattern::GrainyDots => {
            0.5 * hash_u32(x, y, c, seed)
                + 0.5 * hash_u32(floor_div(x, 3), floor_div(y, 3), c + 7, seed)
        }
        MezzotintPattern::CoarseDots => hash_u32(floor_div(x, 3), floor_div(y, 3), c, seed),
        MezzotintPattern::ShortLines => line(6),
        MezzotintPattern::MediumLines => line(14),
        MezzotintPattern::LongLines => line(32),
        MezzotintPattern::ShortStrokes => stroke(5),
        MezzotintPattern::MediumStrokes => stroke(10),
        MezzotintPattern::LongStrokes => stroke(20),
    }
}

pub fn mezzotint(surface: &Surface, pattern: MezzotintPattern, seed: u32) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return mezzotint(&u8_in, pattern, seed)
            .converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            for x in 0..w {
                let ic = (y * w + x) * 4;
                let o = x * 4;
                for c in 0..3 {
                    let v = src[ic + c] as f32 / 255.0;
                    out_row[o + c] =
                        if v > mezzo_threshold(pattern, x as i32, y as i32, c as u32, seed) {
                            255
                        } else {
                            0
                        };
                }
                out_row[o + 3] = src[ic + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 4. Crystallize (Voronoi cell averages)
// ---------------------------------------------------------------------------

pub fn crystallize(surface: &Surface, cell_size: f32, seed: u32) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let cell = cell_size.clamp(3.0, 300.0);
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return crystallize(&u8_in, cell, seed)
            .converted(surface.depth(), surface.color_encoding());
    }
    let gw = ((w as f32) / cell).ceil() as usize + 2;
    let gh = ((h as f32) / cell).ceil() as usize + 2;
    let mut points = Vec::with_capacity(gw * gh);
    for gy in -1..(gh as i32 - 1) {
        for gx in -1..(gw as i32 - 1) {
            points.push(cell_point(gx, gy, cell, seed));
        }
    }
    let mut owners = vec![0u32; w * h];
    owners
        .par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let py = y as f32 + 0.5;
            let cy = (py / cell).floor() as i32;
            for (x, slot) in row.iter_mut().enumerate() {
                let px = x as f32 + 0.5;
                let cx = (px / cell).floor() as i32;
                let mut best = f32::MAX;
                let mut owner = 0usize;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let i = ((cy + dy + 1) as usize) * gw + ((cx + dx + 1) as usize);
                        let (qx, qy) = points[i];
                        let d = (qx - px) * (qx - px) + (qy - py) * (qy - py);
                        if d < best {
                            best = d;
                            owner = i;
                        }
                    }
                }
                *slot = owner as u32;
            }
        });
    let src = surface.bytes();
    let mut sums = vec![[0.0f64; 4]; gw * gh];
    let mut counts = vec![0u32; gw * gh];
    for (idx, &owner) in owners.iter().enumerate() {
        let oi = owner as usize;
        let si = idx * 4;
        let a = src[si + 3] as f64 / 255.0;
        sums[oi][0] += (src[si] as f64 / 255.0) * a;
        sums[oi][1] += (src[si + 1] as f64 / 255.0) * a;
        sums[oi][2] += (src[si + 2] as f64 / 255.0) * a;
        sums[oi][3] += a;
        counts[oi] += 1;
    }
    let mut avg_u8 = vec![[0u8; 4]; gw * gh];
    for i in 0..(gw * gh) {
        if counts[i] > 0 {
            let inv = 1.0 / (counts[i] as f64);
            let a = sums[i][3] * inv;
            if a > 1e-7 {
                let ia = inv / a;
                avg_u8[i] = [
                    clamp_u8((sums[i][0] * ia * 255.0 + 0.5).floor() as i32),
                    clamp_u8((sums[i][1] * ia * 255.0 + 0.5).floor() as i32),
                    clamp_u8((sums[i][2] * ia * 255.0 + 0.5).floor() as i32),
                    clamp_u8((a * 255.0 + 0.5).floor() as i32),
                ];
            }
        }
    }
    let mut dst = vec![0u8; src.len()];
    for (idx, &owner) in owners.iter().enumerate() {
        dst[idx * 4..idx * 4 + 4].copy_from_slice(&avg_u8[owner as usize]);
    }
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 5. Pointillize
// ---------------------------------------------------------------------------

pub fn pointillize(surface: &Surface, cell_size: f32, background: [u8; 4], seed: u32) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let size = cell_size.clamp(3.0, 300.0);
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return pointillize(&u8_in, size, background, seed)
            .converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let bg = [
        background[0] as f32 / 255.0,
        background[1] as f32 / 255.0,
        background[2] as f32 / 255.0,
        background[3] as f32 / 255.0,
    ];
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let py = y as f32 + 0.5;
            let cy = (py / size).floor() as i32;
            for x in 0..w {
                let px = x as f32 + 0.5;
                let cx = (px / size).floor() as i32;
                let mut best: Option<(f32, i32, i32, f32, f32)> = None;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let gx = cx + dx;
                        let gy = cy + dy;
                        let (qx, qy) = cell_point(gx, gy, size, seed);
                        let rad = size * (0.45 + 0.35 * hash_u32(gx, gy, 13, seed));
                        let dist = ((qx - px) * (qx - px) + (qy - py) * (qy - py)).sqrt();
                        let depth = rad - dist;
                        if depth > -0.5 && best.is_none_or(|b| depth > b.0) {
                            best = Some((depth, gx, gy, qx, qy));
                        }
                    }
                }
                let ic = (y * w + x) * 4;
                let mut canvas = [bg[0], bg[1], bg[2], (src[ic + 3] as f32 / 255.0).max(bg[3])];
                if let Some((depth, gx, gy, qx, qy)) = best {
                    let sx = (qx.floor() as i32).clamp(0, w as i32 - 1) as usize;
                    let sy = (qy.floor() as i32).clamp(0, h as i32 - 1) as usize;
                    let si = (sy * w + sx) * 4;
                    let jitter = (hash_u32(gx, gy, 17, seed) - 0.5) * 0.08;
                    let dot = [
                        (src[si] as f32 / 255.0 + jitter).clamp(0.0, 1.0),
                        (src[si + 1] as f32 / 255.0 + jitter).clamp(0.0, 1.0),
                        (src[si + 2] as f32 / 255.0 + jitter).clamp(0.0, 1.0),
                        src[si + 3] as f32 / 255.0,
                    ];
                    let k = (depth + 0.5).clamp(0.0, 1.0);
                    for c in 0..4 {
                        canvas[c] += (dot[c] - canvas[c]) * k;
                    }
                }
                let o = x * 4;
                for c in 0..4 {
                    out_row[o + c] =
                        clamp_u8((canvas[c].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
                }
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 6. Color Halftone (exact PS 27.2.0 Wave 8 analytical screen dots)
// ---------------------------------------------------------------------------

pub fn color_halftone(surface: &Surface, max_radius: f64, angles: [f64; 3]) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return color_halftone(&u8_in, max_radius, angles)
            .converted(surface.depth(), surface.color_encoding());
    }
    let max_r = (max_radius.round() as i32).clamp(4, 127);
    let s = (max_r as f64) * 2.0f64.sqrt();
    let half = max_r;
    let half_cell = s * 0.5;

    let circle_area_in_square = |r: f64| -> f64 {
        if r <= half_cell {
            return PI * r * r;
        }
        let diag = half_cell * 2.0f64.sqrt();
        if r >= diag {
            return s * s;
        }
        let theta = (half_cell / r).acos();
        PI * r * r - 4.0 * (r * r * theta - half_cell * (r * r - half_cell * half_cell).sqrt())
    };
    let radius_for_val = |v: i32| -> f64 {
        let target = (1.0 - (v as f64) / 255.0) * (s * s);
        if target <= 0.0 {
            return 0.0;
        }
        if target >= s * s {
            return half_cell * 2.0f64.sqrt();
        }
        if target <= PI * half_cell * half_cell {
            return (target / PI).sqrt();
        }
        let mut lo = half_cell;
        let mut hi = half_cell * 2.0f64.sqrt();
        for _ in 0..36 {
            let mid = 0.5 * (lo + hi);
            if circle_area_in_square(mid) < target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };
    let circle_area_unit = |x0: f64, y0: f64, r: f64| -> f64 {
        let x1 = x0 + 1.0;
        let y1 = y0 + 1.0;
        if x0 * x0 + y0 * y0 >= r * r {
            return 0.0;
        }
        if x1 * x1 + y1 * y1 <= r * r {
            return 1.0;
        }
        let xb = x1.min(r);
        if xb <= x0 {
            return 0.0;
        }
        let r2 = r * r;
        let x_top = if r2 > y1 * y1 {
            (r2 - y1 * y1).sqrt()
        } else {
            0.0
        };
        let x_bot = if r2 > y0 * y0 {
            (r2 - y0 * y0).sqrt()
        } else {
            0.0
        };
        let t1 = xb.min(x0.max(x_top));
        let t2 = xb.min(t1.max(x_bot));
        let antideriv = |x: f64| {
            let cl = (x / r).clamp(-1.0, 1.0);
            0.5 * (x * (r2 - x * x).max(0.0).sqrt() + r2 * cl.asin())
        };
        (t1 - x0) + (antideriv(t2) - antideriv(t1)) - y0 * (t2 - t1)
    };

    let src = surface.bytes();
    let cx0 = (w as f64) * 0.5 - 0.5;
    let cy0 = (h as f64) * 0.5 - 0.5;
    let n_cells = ((w as f64).hypot(h as f64) / s).ceil() as i32 + 2;

    let out_planes: Vec<Vec<u8>> = (0..3usize)
        .into_par_iter()
        .map(|ch| {
            let mut dot_cache: HashMap<i32, (usize, Vec<i32>)> = HashMap::new();
            let pw = w + 1;
            let mut sat = vec![0i64; (h + 1) * pw];
            for y in 0..h {
                let mut row_sum = 0i64;
                for x in 0..w {
                    row_sum += src[(y * w + x) * 4 + ch] as i64;
                    sat[(y + 1) * pw + (x + 1)] = sat[y * pw + (x + 1)] + row_sum;
                }
            }
            let ang = angles[ch];
            let is_cardinal = (ang % 45.0).abs() < 1e-9;
            let rad = (if is_cardinal { ang } else { ang + 0.001 }) * PI / 180.0;
            let ca = rad.cos();
            let sa = rad.sin();
            let mut out = vec![255i32; w * h];
            for v in -n_cells..=n_cells {
                for u in -n_cells..=n_cells {
                    let cx = cx0 + ((u as f64 * ca - v as f64 * sa) * s).round();
                    let cy = cy0 + ((u as f64 * sa + v as f64 * ca) * s).round();
                    let dx_box = (-cx).max(cx - (w - 1) as f64).max(0.0);
                    let dy_box = (-cy).max(cy - (h - 1) as f64).max(0.0);
                    if dx_box.max(dy_box) > half as f64 {
                        continue;
                    }
                    let ix0 = ((cx + 0.5) as i32 - half).clamp(0, w as i32) as usize;
                    let ix1 = ((cx + 0.5) as i32 + half).clamp(0, w as i32) as usize;
                    let iy0 = ((cy + 0.5) as i32 - half).clamp(0, h as i32) as usize;
                    let iy1 = ((cy + 0.5) as i32 + half).clamp(0, h as i32) as usize;
                    let cnt = (ix1.saturating_sub(ix0) * iy1.saturating_sub(iy0)) as i64;
                    if cnt <= 0 {
                        continue;
                    }
                    let tot = sat[iy1 * pw + ix1] - sat[iy0 * pw + ix1] - sat[iy1 * pw + ix0]
                        + sat[iy0 * pw + ix0];
                    let mean_v = (tot / cnt) as i32;
                    if mean_v >= 255 {
                        continue;
                    }
                    let (hsz, bm) = dot_cache.entry(mean_v).or_insert_with(|| {
                        let r = radius_for_val(mean_v);
                        let hsz = (r.ceil() as usize) + 1;
                        let sz = 2 * hsz;
                        let mut bm = vec![255i32; sz * sz];
                        for dy in 0..hsz {
                            for dx in dy..hsz {
                                let area = circle_area_unit(dx as f64, dy as f64, r);
                                let val = if area <= 0.004 {
                                    255
                                } else {
                                    (((1.0 - area) * 255.0 + 0.10).floor() as i32).clamp(0, 255)
                                };
                                let (sy_a, sy_b) = (hsz + dy, hsz - 1 - dy);
                                let (sx_a, sx_b) = (hsz + dx, hsz - 1 - dx);
                                bm[sy_a * sz + sx_a] = val;
                                bm[sy_a * sz + sx_b] = val;
                                bm[sy_b * sz + sx_a] = val;
                                bm[sy_b * sz + sx_b] = val;
                                let (ty_a, ty_b) = (hsz + dx, hsz - 1 - dx);
                                let (tx_a, tx_b) = (hsz + dy, hsz - 1 - dy);
                                bm[ty_a * sz + tx_a] = val;
                                bm[ty_a * sz + tx_b] = val;
                                bm[ty_b * sz + tx_a] = val;
                                bm[ty_b * sz + tx_b] = val;
                            }
                        }
                        (hsz, bm)
                    });
                    let sz = 2 * *hsz;
                    let x0 = (cx + 0.5) as i32 - *hsz as i32;
                    let y0 = (cy + 0.5) as i32 - *hsz as i32;
                    let dy_start = (-y0).max(0) as usize;
                    let dy_end = (h as i32 - y0).clamp(0, sz as i32) as usize;
                    let dx_start = (-x0).max(0) as usize;
                    let dx_end = (w as i32 - x0).clamp(0, sz as i32) as usize;
                    for dy in dy_start..dy_end {
                        let out_row = ((y0 + dy as i32) as usize) * w;
                        let bm_row = dy * sz;
                        for dx in dx_start..dx_end {
                            let val = bm[bm_row + dx];
                            if val < 255 {
                                let idx = out_row + (x0 + dx as i32) as usize;
                                out[idx] = (out[idx] * val) / 255;
                            }
                        }
                    }
                }
            }
            out.into_iter().map(|v| v.clamp(0, 255) as u8).collect()
        })
        .collect();

    let mut dst = vec![0u8; src.len()];
    for (i, out_px) in dst.chunks_exact_mut(4).enumerate() {
        out_px[0] = out_planes[0][i];
        out_px[1] = out_planes[1][i];
        out_px[2] = out_planes[2][i];
        out_px[3] = src[i * 4 + 3];
    }
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}
