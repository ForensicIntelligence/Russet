//! Other & Video filters ported from Photato Build 1089 (`OtherVideoEngine` & `PhotoshopCalibratedEngine`).
//!
//! Includes:
//! - `custom_filter` (5×5 convolution matrix + scale + offset)
//! - `hsb_hsl` (RGB / HSB / HSL bidirectional channel encoding)
//! - `maximum`, `minimum` (van Herk/Gil-Werman O(1) squareness + exact circular roundness)
//! - `offset` (Wrap Around / Repeat Edge / Transparent)
//! - `de_interlace` (exact PS 27.2.0 4-tap `[-1, 6, 6, -1]/10` interpolation & duplication)
//! - `ntsc_colors` (exact PS 27.2.0 `1/2.2` gamma Rec.601 `C <= 0.541` gamut limiter)

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};

#[inline]
fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

#[inline]
fn positive_mod(n: i32, d: i32) -> usize {
    let r = n % d;
    (if r < 0 { r + d } else { r }) as usize
}

// ---------------------------------------------------------------------------
// 1. Custom 5x5 Convolution Filter
// ---------------------------------------------------------------------------

pub fn custom_filter(surface: &Surface, kernel: &[i32; 25], scale: i32, offset: i32) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || scale == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return custom_filter(&u8_in, kernel, scale, offset)
            .converted(surface.depth(), surface.color_encoding());
    }
    let coeffs: Vec<(i32, i32, f32)> = kernel
        .iter()
        .enumerate()
        .filter(|&(_, &v)| v != 0)
        .map(|(i, &v)| ((i % 5) as i32 - 2, (i / 5) as i32 - 2, v as f32))
        .collect();
    if coeffs.is_empty() {
        return surface.clone();
    }
    let inv_scale = 1.0 / (scale as f32);
    let off = offset as f32;
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            for x in 0..w {
                let mut sum = [0.0f32; 3];
                for &(dx, dy, val) in &coeffs {
                    let sx = (x as i32 + dx).clamp(0, w as i32 - 1) as usize;
                    let sy = (y as i32 + dy).clamp(0, h as i32 - 1) as usize;
                    let si = (sy * w + sx) * 4;
                    sum[0] += src[si] as f32 * val;
                    sum[1] += src[si + 1] as f32 * val;
                    sum[2] += src[si + 2] as f32 * val;
                }
                let o = x * 4;
                for c in 0..3 {
                    let v = (sum[c] * inv_scale + off + 0.5).floor() as i32;
                    out_row[o + c] = clamp_u8(v);
                }
                out_row[o + 3] = src[(y * w + x) * 4 + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 2. HSB / HSL Channel Encoding
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HsbHslModel {
    Rgb,
    Hsb,
    Hsl,
}

fn model_to_rgb(p: [f32; 3], model: HsbHslModel) -> [f32; 3] {
    if model == HsbHslModel::Rgb {
        return p;
    }
    let c = if model == HsbHslModel::Hsb {
        p[2] * p[1]
    } else {
        (1.0 - (2.0 * p[2] - 1.0).abs()) * p[1]
    };
    let m = if model == HsbHslModel::Hsb {
        p[2] - c
    } else {
        p[2] - c * 0.5
    };
    let hp = p[0].rem_euclid(1.0) * 6.0;
    let x = c * (1.0 - (hp.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}

fn rgb_to_model(p: [f32; 3], model: HsbHslModel) -> [f32; 3] {
    if model == HsbHslModel::Rgb {
        return p;
    }
    let mx = p[0].max(p[1]).max(p[2]);
    let mn = p[0].min(p[1]).min(p[2]);
    let d = mx - mn;
    let h = if d <= 0.0 {
        0.0
    } else if (mx - p[0]).abs() < 1e-7 {
        ((p[1] - p[2]) / d).rem_euclid(6.0) / 6.0
    } else if (mx - p[1]).abs() < 1e-7 {
        ((p[2] - p[0]) / d + 2.0) / 6.0
    } else {
        ((p[0] - p[1]) / d + 4.0) / 6.0
    };
    if model == HsbHslModel::Hsb {
        [h, if mx > 0.0 { d / mx } else { 0.0 }, mx]
    } else {
        let l = (mx + mn) * 0.5;
        let s = if d <= 0.0 {
            0.0
        } else {
            (d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-7)).clamp(0.0, 1.0)
        };
        [h, s, l]
    }
}

pub fn hsb_hsl(surface: &Surface, input_mode: HsbHslModel, output_mode: HsbHslModel) -> Surface {
    if input_mode == output_mode || surface.width() == 0 || surface.height() == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return hsb_hsl(&u8_in, input_mode, output_mode)
            .converted(surface.depth(), surface.color_encoding());
    }
    let mut dst = surface.bytes().to_vec();
    dst.par_chunks_exact_mut(4).for_each(|px| {
        let p = [
            px[0] as f32 / 255.0,
            px[1] as f32 / 255.0,
            px[2] as f32 / 255.0,
        ];
        let q = rgb_to_model(model_to_rgb(p, input_mode), output_mode);
        px[0] = clamp_u8((q[0].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
        px[1] = clamp_u8((q[1].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
        px[2] = clamp_u8((q[2].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
    });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 3. Maximum / Minimum (van Herk/Gil-Werman O(1) squareness + roundness)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreserveShape {
    Squareness,
    Roundness,
}

#[inline]
fn pick4(a: [u8; 4], b: [u8; 4], max_mode: bool) -> [u8; 4] {
    if max_mode {
        [
            a[0].max(b[0]),
            a[1].max(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    } else {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].min(b[2]),
            a[3].min(b[3]),
        ]
    }
}

fn running_extrema(input: &[[u8; 4]], k: usize, max_mode: bool) -> Vec<[u8; 4]> {
    if k <= 1 {
        return input.to_vec();
    }
    let n = input.len();
    if n < k {
        return Vec::new();
    }
    let mut pre = input.to_vec();
    let mut suf = input.to_vec();
    for i in 1..n {
        if i % k != 0 {
            pre[i] = pick4(pre[i - 1], input[i], max_mode);
        }
    }
    for i in (0..n.saturating_sub(1)).rev() {
        if (i + 1) % k != 0 {
            suf[i] = pick4(suf[i + 1], input[i], max_mode);
        }
    }
    (0..=(n - k))
        .map(|i| pick4(suf[i], pre[i + k - 1], max_mode))
        .collect()
}

fn extrema_filter(
    surface: &Surface,
    radius: f64,
    preserve: PreserveShape,
    max_mode: bool,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let r = radius.floor().clamp(0.0, 200.0) as usize;
    if w == 0 || h == 0 || r == 0 {
        return surface.clone();
    }
    if surface.depth() == PixelDepth::U16 {
        let src = surface.u16_slice().unwrap();
        let pix: Vec<[u16; 4]> = src
            .chunks_exact(4)
            .map(|c| [c[0], c[1], c[2], c[3]])
            .collect();
        let pick4_u16 = |a: [u16; 4], b: [u16; 4]| -> [u16; 4] {
            if max_mode {
                [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2]), a[3]]
            } else {
                [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2]), a[3]]
            }
        };
        let running_u16 = |input: &[[u16; 4]], k: usize| -> Vec<[u16; 4]> {
            let n = input.len();
            if n < k {
                return Vec::new();
            }
            let mut pre = input.to_vec();
            let mut suf = input.to_vec();
            for i in 1..n {
                if i % k != 0 {
                    pre[i] = pick4_u16(pre[i - 1], input[i]);
                }
            }
            for i in (0..n.saturating_sub(1)).rev() {
                if (i + 1) % k != 0 {
                    suf[i] = pick4_u16(suf[i + 1], input[i]);
                }
            }
            (0..=(n - k))
                .map(|i| pick4_u16(suf[i], pre[i + k - 1]))
                .collect()
        };
        let out_pix = if preserve == PreserveShape::Squareness {
            let win = 2 * r + 1;
            let mut tmp = vec![[0u16; 4]; w * h];
            tmp.par_chunks_exact_mut(w)
                .enumerate()
                .for_each(|(y, row_out)| {
                    let mut line = Vec::with_capacity(w + 2 * r);
                    for dx in -(r as i32)..(w as i32 + r as i32) {
                        line.push(pix[y * w + dx.clamp(0, w as i32 - 1) as usize]);
                    }
                    let res = running_u16(&line, win);
                    row_out.copy_from_slice(&res);
                });
            let mut out = vec![[0u16; 4]; w * h];
            for x in 0..w {
                let mut col = Vec::with_capacity(h + 2 * r);
                for dy in -(r as i32)..(h as i32 + r as i32) {
                    col.push(tmp[dy.clamp(0, h as i32 - 1) as usize * w + x]);
                }
                let res = running_u16(&col, win);
                for y in 0..h {
                    out[y * w + x] = res[y];
                    out[y * w + x][3] = pix[y * w + x][3];
                }
            }
            out
        } else {
            let r_f = (radius + 0.5) * (radius + 0.5);
            let ri = r as i32;
            let mut offs = Vec::new();
            for dy in -ri..=ri {
                for dx in -ri..=ri {
                    if ((dx * dx + dy * dy) as f64) <= r_f {
                        offs.push((dx, dy));
                    }
                }
            }
            let mut out = vec![[0u16; 4]; w * h];
            out.par_chunks_exact_mut(w)
                .enumerate()
                .for_each(|(y, row_out)| {
                    for x in 0..w {
                        let mut best = pix[y * w + x];
                        for &(dx, dy) in &offs {
                            let sx = (x as i32 + dx).clamp(0, w as i32 - 1) as usize;
                            let sy = (y as i32 + dy).clamp(0, h as i32 - 1) as usize;
                            best = pick4_u16(best, pix[sy * w + sx]);
                        }
                        best[3] = pix[y * w + x][3];
                        row_out[x] = best;
                    }
                });
            out
        };
        let mut out_s = Surface::new_with_depth(
            surface.width(),
            surface.height(),
            PixelDepth::U16,
            surface.color_encoding(),
        );
        let dst = out_s.u16_slice_mut().unwrap();
        for (i, p) in out_pix.iter().enumerate() {
            dst[i * 4..i * 4 + 4].copy_from_slice(p);
        }
        return out_s;
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return extrema_filter(&u8_in, radius, preserve, max_mode)
            .converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let pix: Vec<[u8; 4]> = src
        .chunks_exact(4)
        .map(|c| [c[0], c[1], c[2], c[3]])
        .collect();
    let out_pix = if preserve == PreserveShape::Squareness {
        let win = 2 * r + 1;
        let mut tmp = vec![[0u8; 4]; w * h];
        tmp.par_chunks_exact_mut(w)
            .enumerate()
            .for_each(|(y, row_out)| {
                let mut line = Vec::with_capacity(w + 2 * r);
                for dx in -(r as i32)..(w as i32 + r as i32) {
                    line.push(pix[y * w + dx.clamp(0, w as i32 - 1) as usize]);
                }
                let res = running_extrema(&line, win, max_mode);
                row_out.copy_from_slice(&res);
            });
        let mut out = vec![[0u8; 4]; w * h];
        for x in 0..w {
            let mut col = Vec::with_capacity(h + 2 * r);
            for dy in -(r as i32)..(h as i32 + r as i32) {
                col.push(tmp[dy.clamp(0, h as i32 - 1) as usize * w + x]);
            }
            let res = running_extrema(&col, win, max_mode);
            for y in 0..h {
                out[y * w + x] = res[y];
            }
        }
        out
    } else {
        let init = if max_mode { [0u8; 4] } else { [255u8; 4] };
        let mut out = vec![init; w * h];
        let rf = radius as f32;
        for dy in -(r as i32)..=(r as i32) {
            let hw = ((rf * rf - (dy * dy) as f32).max(0.0).sqrt() + 0.0001).floor() as usize;
            let win = 2 * hw + 1;
            out.par_chunks_exact_mut(w)
                .enumerate()
                .for_each(|(y, row_out)| {
                    let sy = (y as i32 + dy).clamp(0, h as i32 - 1) as usize;
                    let mut line = Vec::with_capacity(w + 2 * hw);
                    for dx in -(hw as i32)..(w as i32 + hw as i32) {
                        line.push(pix[sy * w + dx.clamp(0, w as i32 - 1) as usize]);
                    }
                    let res = running_extrema(&line, win, max_mode);
                    for x in 0..w {
                        row_out[x] = pick4(row_out[x], res[x], max_mode);
                    }
                });
        }
        out
    };
    let mut dst = Vec::with_capacity(src.len());
    for (i, p) in out_pix.iter().enumerate() {
        dst.extend_from_slice(&[p[0], p[1], p[2], src[i * 4 + 3]]);
    }
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

pub fn maximum(surface: &Surface, radius: f64, preserve: PreserveShape) -> Surface {
    extrema_filter(surface, radius, preserve, true)
}

pub fn minimum(surface: &Surface, radius: f64, preserve: PreserveShape) -> Surface {
    extrema_filter(surface, radius, preserve, false)
}

// ---------------------------------------------------------------------------
// 4. Offset
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OffsetUndefined {
    WrapAround,
    RepeatEdge,
    Transparent,
}

pub fn offset(surface: &Surface, horizontal: i32, vertical: i32, edge: OffsetUndefined) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || (horizontal == 0 && vertical == 0) {
        return surface.clone();
    }
    if surface.depth() == PixelDepth::U16 {
        let src = surface.u16_slice().unwrap();
        let mut out_s = Surface::new_with_depth(
            surface.width(),
            surface.height(),
            PixelDepth::U16,
            surface.color_encoding(),
        );
        let dst = out_s.u16_slice_mut().unwrap();
        dst.par_chunks_exact_mut(w * 4)
            .enumerate()
            .for_each(|(y, out_row)| {
                for x in 0..w {
                    let sx = x as i32 - horizontal;
                    let sy = y as i32 - vertical;
                    let o = x * 4;
                    if sx < 0 || sy < 0 || sx >= w as i32 || sy >= h as i32 {
                        match edge {
                            OffsetUndefined::Transparent => out_row[o..o + 4].fill(0),
                            OffsetUndefined::WrapAround => {
                                let wx = positive_mod(sx, w as i32);
                                let wy = positive_mod(sy, h as i32);
                                let si = (wy * w + wx) * 4;
                                out_row[o..o + 4].copy_from_slice(&src[si..si + 4]);
                            }
                            OffsetUndefined::RepeatEdge => {
                                let rx = sx.clamp(0, w as i32 - 1) as usize;
                                let ry = sy.clamp(0, h as i32 - 1) as usize;
                                let si = (ry * w + rx) * 4;
                                out_row[o..o + 4].copy_from_slice(&src[si..si + 4]);
                            }
                        }
                    } else {
                        let si = (sy as usize * w + sx as usize) * 4;
                        out_row[o..o + 4].copy_from_slice(&src[si..si + 4]);
                    }
                }
            });
        return out_s;
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return offset(&u8_in, horizontal, vertical, edge)
            .converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            for x in 0..w {
                let sx = x as i32 - horizontal;
                let sy = y as i32 - vertical;
                let o = x * 4;
                if sx < 0 || sy < 0 || sx >= w as i32 || sy >= h as i32 {
                    match edge {
                        OffsetUndefined::Transparent => out_row[o..o + 4].fill(0),
                        OffsetUndefined::WrapAround => {
                            let wx = positive_mod(sx, w as i32);
                            let wy = positive_mod(sy, h as i32);
                            let si = (wy * w + wx) * 4;
                            out_row[o..o + 4].copy_from_slice(&src[si..si + 4]);
                        }
                        OffsetUndefined::RepeatEdge => {
                            let rx = sx.clamp(0, w as i32 - 1) as usize;
                            let ry = sy.clamp(0, h as i32 - 1) as usize;
                            let si = (ry * w + rx) * 4;
                            out_row[o..o + 4].copy_from_slice(&src[si..si + 4]);
                        }
                    }
                } else {
                    let si = (sy as usize * w + sx as usize) * 4;
                    out_row[o..o + 4].copy_from_slice(&src[si..si + 4]);
                }
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 5. De-Interlace (exact PS 27.2.0 4-tap [-1, 6, 6, -1]/10 & duplication)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeInterlaceField {
    Odd,
    Even,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeInterlaceCreation {
    Interpolation,
    Duplication,
}

pub fn de_interlace(
    surface: &Surface,
    eliminate: DeInterlaceField,
    create_by: DeInterlaceCreation,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h <= 1 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return de_interlace(&u8_in, eliminate, create_by)
            .converted(surface.depth(), surface.color_encoding());
    }
    let elim_parity = if eliminate == DeInterlaceField::Odd {
        0
    } else {
        1
    };
    let first_kept = if elim_parity == 0 { 1i32 } else { 0i32 };
    let last_kept = if (h - 1) % 2 == elim_parity {
        (h - 2) as i32
    } else {
        (h - 1) as i32
    };
    if first_kept > last_kept {
        return surface.clone();
    }
    let clamp_kept = |y: i32| y.clamp(first_kept, last_kept) as usize;
    let src = surface.bytes();
    let mut dst = src.to_vec();
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            if y % 2 != elim_parity {
                return;
            }
            if create_by == DeInterlaceCreation::Duplication {
                let ky = clamp_kept(y as i32 - 1);
                let s_off = ky * w * 4;
                out_row.copy_from_slice(&src[s_off..s_off + w * 4]);
            } else {
                let y0 = clamp_kept(y as i32 - 3);
                let y1 = clamp_kept(y as i32 - 1);
                let y2 = clamp_kept(y as i32 + 1);
                let y3 = clamp_kept(y as i32 + 3);
                for x in 0..w {
                    let i0 = (y0 * w + x) * 4;
                    let i1 = (y1 * w + x) * 4;
                    let i2 = (y2 * w + x) * 4;
                    let i3 = (y3 * w + x) * 4;
                    let o = x * 4;
                    for c in 0..3 {
                        let num =
                            -(src[i0 + c] as i32) + 6 * src[i1 + c] as i32 + 6 * src[i2 + c] as i32
                                - src[i3 + c] as i32
                                + 5;
                        let q = if num >= 0 {
                            num / 10
                        } else {
                            -((-num + 9) / 10)
                        };
                        out_row[o + c] = clamp_u8(q);
                    }
                    out_row[o + 3] = src[(y * w + x) * 4 + 3];
                }
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 6. NTSC Colors (exact PS 27.2.0 1/2.2 gamma Rec.601 C <= 0.541 limiter)
// ---------------------------------------------------------------------------

pub fn ntsc_colors(surface: &Surface) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return ntsc_colors(&u8_in).converted(surface.depth(), surface.color_encoding());
    }
    let gamma = 2.2f64;
    let inv_gamma = 1.0 / gamma;
    let c_max = 0.541f64;
    let mut dst = surface.bytes().to_vec();
    dst.par_chunks_exact_mut(4).for_each(|px| {
        let r = (px[0] as f64) / 255.0;
        let g = (px[1] as f64) / 255.0;
        let b = (px[2] as f64) / 255.0;
        let rg = r.powf(inv_gamma);
        let gg = g.powf(inv_gamma);
        let bg = b.powf(inv_gamma);
        let yv = 0.299 * rg + 0.587 * gg + 0.114 * bg;
        let uv = 0.492_111 * (bg - yv);
        let vv = 0.877_283 * (rg - yv);
        let c = uv.hypot(vv);
        if c > c_max {
            let s = c_max / c;
            let nr = (rg * s).powf(gamma);
            let ng = (gg * s).powf(gamma);
            let nb = (bg * s).powf(gamma);
            px[0] = clamp_u8((nr * 255.0 + 0.5).floor() as i32);
            px[1] = clamp_u8((ng * 255.0 + 0.5).floor() as i32);
            px[2] = clamp_u8((nb * 255.0 + 0.5).floor() as i32);
        }
    });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}
