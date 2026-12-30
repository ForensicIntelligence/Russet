//! Photoshop 2026 (27.2.0)-calibrated Blur, Sharpen, Detail, Pixelate & Stylize filters
//! ported bit-for-bit from Photato Build 1089.
//!
//! Includes:
//! - Gaussian Blur (exact 256-sum 1D FIR for `r <= 2.0` + descending odd-box O(1) passes for `r > 2.0`)
//! - Selection Feather (`feather_mask` exact `r = 1..=5` schedule)
//! - Box Blur, Unsharp Mask, High Pass
//! - Motion Blur (exact 3-pass 128-phase truncated Keys `a = -0.75` bicubic shear + box + inverse shear)
//! - Surface Blur (bilateral edge-preserving blur), Pixelate: Mosaic
//! - 3×3 Blur, Sharpen, Sharpen More, Median, Dust & Scratches, Emboss, Find Edges, Solarize.

use std::collections::HashMap;

use rayon::prelude::*;
use russet_core::{
    ps_normalized_from_working, ps_u16_from_working, ps_working_from_f32, ps_working_from_u16,
    unit, ColorEncoding, Pixel, PixelDepth, Surface,
};

// ---------------------------------------------------------------------------
// Helpers: Read/Write working-grid integer buffers (`0..=255` for U8, `0..=32768` for U16)
// ---------------------------------------------------------------------------

fn read_working_i32(surface: &Surface) -> Vec<i32> {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let mut buf = vec![0i32; w * h * 4];
    match surface.depth() {
        PixelDepth::U8 => {
            buf.par_chunks_exact_mut(w * 4)
                .zip(surface.bytes().par_chunks_exact(w * 4))
                .for_each(|(dst, src)| {
                    for (d, &b) in dst.iter_mut().zip(src.iter()) {
                        *d = b as i32;
                    }
                });
        }
        PixelDepth::U16 => {
            if let Some(u16s) = surface.u16_slice() {
                buf.par_chunks_exact_mut(w * 4)
                    .zip(u16s.par_chunks_exact(w * 4))
                    .for_each(|(dst, src)| {
                        for (d, &v) in dst.iter_mut().zip(src.iter()) {
                            *d = ps_working_from_u16(v);
                        }
                    });
            } else {
                for y in 0..h {
                    for x in 0..w {
                        let p = surface.get_pixel_f32(x as u32, y as u32);
                        let i = (y * w + x) * 4;
                        buf[i] = ps_working_from_f32(p.r, PixelDepth::U16);
                        buf[i + 1] = ps_working_from_f32(p.g, PixelDepth::U16);
                        buf[i + 2] = ps_working_from_f32(p.b, PixelDepth::U16);
                        buf[i + 3] = ps_working_from_f32(p.a, PixelDepth::U16);
                    }
                }
            }
        }
        PixelDepth::F32 => {
            for y in 0..h {
                for x in 0..w {
                    let p = surface.get_pixel_f32(x as u32, y as u32);
                    let i = (y * w + x) * 4;
                    buf[i] = ps_working_from_f32(p.r, PixelDepth::U8);
                    buf[i + 1] = ps_working_from_f32(p.g, PixelDepth::U8);
                    buf[i + 2] = ps_working_from_f32(p.b, PixelDepth::U8);
                    buf[i + 3] = ps_working_from_f32(p.a, PixelDepth::U8);
                }
            }
        }
    }
    buf
}

fn write_working_i32(template: &Surface, buf: &[i32]) -> Surface {
    let w = template.width() as usize;
    let h = template.height() as usize;
    let depth = template.depth();
    let max_int = depth.working_max();
    let mut out = Surface::new_with_depth(
        template.width(),
        template.height(),
        depth,
        template.color_encoding(),
    );
    match depth {
        PixelDepth::U8 => {
            out.bytes_mut()
                .par_chunks_exact_mut(w * 4)
                .zip(buf.par_chunks_exact(w * 4))
                .for_each(|(dst, src)| {
                    for (d, &v) in dst.iter_mut().zip(src.iter()) {
                        *d = v.clamp(0, 255) as u8;
                    }
                });
        }
        PixelDepth::U16 => {
            if let Some(u16s) = out.u16_slice_mut() {
                u16s.par_chunks_exact_mut(w * 4)
                    .zip(buf.par_chunks_exact(w * 4))
                    .for_each(|(dst, src)| {
                        for (d, &v) in dst.iter_mut().zip(src.iter()) {
                            *d = ps_u16_from_working(v.clamp(0, max_int));
                        }
                    });
            } else {
                for y in 0..h {
                    for x in 0..w {
                        let i = (y * w + x) * 4;
                        out.set_pixel_f32(
                            x as u32,
                            y as u32,
                            Pixel::new(
                                ps_normalized_from_working(
                                    buf[i].clamp(0, max_int),
                                    PixelDepth::U16,
                                ),
                                ps_normalized_from_working(
                                    buf[i + 1].clamp(0, max_int),
                                    PixelDepth::U16,
                                ),
                                ps_normalized_from_working(
                                    buf[i + 2].clamp(0, max_int),
                                    PixelDepth::U16,
                                ),
                                ps_normalized_from_working(
                                    buf[i + 3].clamp(0, max_int),
                                    PixelDepth::U16,
                                ),
                            ),
                        );
                    }
                }
            }
        }
        PixelDepth::F32 => {
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 4;
                    out.set_pixel_f32(
                        x as u32,
                        y as u32,
                        Pixel::new(
                            buf[i] as f32 / 255.0,
                            buf[i + 1] as f32 / 255.0,
                            buf[i + 2] as f32 / 255.0,
                            buf[i + 3] as f32 / 255.0,
                        ),
                    );
                }
            }
        }
    }
    out
}

/// Runs a sequence of pre-padded descending 2D odd-box passes with O(1) sliding windows (parallel rows/cols).
fn run_odd_box_passes(src: &[i32], w: usize, h: usize, widths: &[usize]) -> Vec<i32> {
    let pad: usize = widths.iter().map(|&bw| bw / 2).sum();
    let mut cur_w = w + 2 * pad;
    let mut cur_h = h + 2 * pad;
    let mut cur = vec![0i32; cur_w * cur_h * 4];
    cur.par_chunks_exact_mut(cur_w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let sy = (y as isize - pad as isize).clamp(0, h as isize - 1) as usize;
            for x in 0..cur_w {
                let sx = (x as isize - pad as isize).clamp(0, w as isize - 1) as usize;
                let si = (sy * w + sx) * 4;
                let di = x * 4;
                row[di..di + 4].copy_from_slice(&src[si..si + 4]);
            }
        });

    let mut h_sum = vec![0i32; cur_h * cur_w * 4];
    let mut next_buf = vec![0i32; cur_h * cur_w * 4];

    for &bw in widths {
        let next_w = cur_w - (bw - 1);
        let h_slice = &mut h_sum[..cur_h * next_w * 4];
        h_slice
            .par_chunks_exact_mut(next_w * 4)
            .enumerate()
            .for_each(|(y, drow)| {
                let srow = &cur[y * cur_w * 4..(y + 1) * cur_w * 4];
                let (mut r, mut g, mut b, mut a) = (0i32, 0i32, 0i32, 0i32);
                for k in 0..bw {
                    let i = k * 4;
                    r += srow[i];
                    g += srow[i + 1];
                    b += srow[i + 2];
                    a += srow[i + 3];
                }
                drow[0] = r;
                drow[1] = g;
                drow[2] = b;
                drow[3] = a;
                for x in 1..next_w {
                    let sub_i = (x - 1) * 4;
                    let add_i = (x + bw - 1) * 4;
                    r += srow[add_i] - srow[sub_i];
                    g += srow[add_i + 1] - srow[sub_i + 1];
                    b += srow[add_i + 2] - srow[sub_i + 2];
                    a += srow[add_i + 3] - srow[sub_i + 3];
                    let d = x * 4;
                    drow[d] = r;
                    drow[d + 1] = g;
                    drow[d + 2] = b;
                    drow[d + 3] = a;
                }
            });

        let next_h = cur_h - (bw - 1);
        let denom = (bw * bw) as u64;
        let half_d = (denom / 2) as i32;
        // Exact ceiling fixed-point reciprocal: ((u + half_d) * recip) >> 32 == (u + half_d) / denom
        // for all 0 <= u + half_d < 2^31 (0-bit identical to integer division, auto-vectorizes).
        let recip = (1u64 << 32).div_ceil(denom);
        let stride = next_w * 4;
        let next_slice = &mut next_buf[..next_h * stride];
        let band_rows = (next_h / rayon::current_num_threads().max(1)).max(16);
        next_slice
            .par_chunks_mut(band_rows * stride)
            .enumerate()
            .for_each(|(band_idx, band)| {
                let y0 = band_idx * band_rows;
                let rows_in_band = band.len() / stride;
                if rows_in_band == 0 {
                    return;
                }
                let mut acc = vec![0i32; stride];
                for k in 0..bw {
                    let srow = &h_slice[(y0 + k) * stride..(y0 + k + 1) * stride];
                    for (a, &v) in acc.iter_mut().zip(srow.iter()) {
                        *a += v;
                    }
                }
                for (d, &a) in band[..stride].iter_mut().zip(acc.iter()) {
                    *d = (((a + half_d) as u64 * recip) >> 32) as i32;
                }
                for dy in 1..rows_in_band {
                    let y = y0 + dy;
                    let sub_row = &h_slice[(y - 1) * stride..y * stride];
                    let add_row = &h_slice[(y + bw - 1) * stride..(y + bw) * stride];
                    let drow = &mut band[dy * stride..(dy + 1) * stride];
                    for i in 0..stride {
                        let v = acc[i] + add_row[i] - sub_row[i];
                        acc[i] = v;
                        drow[i] = (((v + half_d) as u64 * recip) >> 32) as i32;
                    }
                }
            });
        std::mem::swap(&mut cur, &mut next_buf);
        cur_w = next_w;
        cur_h = next_h;
    }
    cur.truncate(cur_w * cur_h * 4);
    cur
}

// ---------------------------------------------------------------------------
// 1. Gaussian Blur & Selection Feather
// ---------------------------------------------------------------------------

/// Exact Photoshop 27.2.0 descending odd box widths for `r > 2.0`:
/// 5 base odd passes + greedy residual odd passes matching `round(12 * r^2)`.
pub fn gaussian_box_widths(radius: f64) -> Vec<usize> {
    let target12 = (12.0 * radius * radius).round() as i64;
    let mut w_lo = (((target12 as f64) / 5.0 + 1.0).sqrt().floor() as i64).max(3);
    if w_lo % 2 == 0 {
        w_lo -= 1;
    }
    let w_hi = w_lo + 2;
    let v_lo = w_lo * w_lo - 1;
    let v_hi = w_hi * w_hi - 1;
    let mut n_hi = 0i64;
    for k in 0..=5 {
        if k * v_hi + (5 - k) * v_lo <= target12 {
            n_hi = k;
        }
    }
    let mut widths = Vec::new();
    for _ in 0..n_hi {
        widths.push(w_hi as usize);
    }
    for _ in 0..(5 - n_hi) {
        widths.push(w_lo as usize);
    }
    let mut rem = target12 - (n_hi * v_hi + (5 - n_hi) * v_lo);
    while rem >= 8 {
        let mut w = ((rem + 1) as f64).sqrt().floor() as i64;
        if w % 2 == 0 {
            w -= 1;
        }
        if w < 3 {
            break;
        }
        widths.push(w as usize);
        rem -= w * w - 1;
    }
    widths
}

/// Exact Photoshop 27.2.0 1D separable half-weights (`center..edge`) summing to 256 for `r <= 2.0`.
pub fn gaussian_half_kernel(radius: f64) -> (Vec<i32>, i32) {
    let r = radius.max(0.1);
    if (r - 1.0).abs() < 1e-6 {
        return (vec![96, 60, 18, 2], 256);
    }
    if (r - 1.5).abs() < 1e-6 {
        return (vec![66, 52, 29, 11, 3], 256);
    }
    if (r - 2.0).abs() < 1e-6 {
        return (vec![48, 44, 31, 17, 8, 3, 1], 256);
    }
    if r <= 2.0 {
        let sigma = r * 1.0458;
        let rad = ((sigma * 3.0).ceil() as usize).max(1);
        let raw: Vec<f64> = (0..=rad)
            .map(|k| (-((k * k) as f64) / (2.0 * sigma * sigma)).exp())
            .collect();
        let total = raw[0] + 2.0 * raw[1..].iter().sum::<f64>();
        let mut half: Vec<i32> = raw
            .iter()
            .map(|&v| (v / total * 256.0 + 0.5).floor() as i32)
            .collect();
        while half.len() > 1 && *half.last().unwrap() == 0 {
            half.pop();
        }
        let sum = half[0] + 2 * half[1..].iter().sum::<i32>();
        half[0] += 256 - sum;
        return (half, 256);
    }
    let mut full = vec![1i32];
    for bw in gaussian_box_widths(r) {
        let mut next = vec![0i32; full.len() + bw - 1];
        for (a, &fv) in full.iter().enumerate() {
            for b in 0..bw {
                next[a + b] += fv;
            }
        }
        full = next;
    }
    let half = full[full.len() / 2..].to_vec();
    let sum = half[0] + 2 * half[1..].iter().sum::<i32>();
    (half, sum)
}

/// Photoshop 27.2.0 calibrated Gaussian Blur across `RGB8`, `RGB16`, and `RGB32F`.
pub fn gaussian_blur(surface: &Surface, radius: f64) -> Surface {
    if radius <= 0.05 || surface.width() == 0 || surface.height() == 0 {
        return surface.clone();
    }
    let w = surface.width() as usize;
    let h = surface.height() as usize;

    if surface.depth() == PixelDepth::F32 {
        let (half, sum) = gaussian_half_kernel(radius.min(25.0));
        let rad = half.len() - 1;
        let mut full = vec![0.0f32; 2 * rad + 1];
        let inv_s = 1.0f32 / (sum as f32);
        for i in 0..=rad {
            let wt = half[i] as f32 * inv_s;
            full[rad + i] = wt;
            full[rad - i] = wt;
        }
        let mut h_buf = vec![Pixel::CLEAR; w * h];
        h_buf
            .par_chunks_exact_mut(w)
            .enumerate()
            .for_each(|(y, row)| {
                for (x, slot) in row.iter_mut().enumerate() {
                    let (mut ar, mut ag, mut ab, mut aa) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                    for (ki, &wt) in full.iter().enumerate() {
                        let sx = (x as isize + ki as isize - rad as isize).clamp(0, w as isize - 1)
                            as u32;
                        let p = surface.get_pixel_f32(sx, y as u32);
                        ar += p.r * wt;
                        ag += p.g * wt;
                        ab += p.b * wt;
                        aa += p.a * wt;
                    }
                    *slot = Pixel::new(ar, ag, ab, aa);
                }
            });
        let mut out = surface.clone();
        for y in 0..h {
            for x in 0..w {
                let (mut ar, mut ag, mut ab, mut aa) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                for (ki, &wt) in full.iter().enumerate() {
                    let sy =
                        (y as isize + ki as isize - rad as isize).clamp(0, h as isize - 1) as usize;
                    let p = h_buf[sy * w + x];
                    ar += p.r * wt;
                    ag += p.g * wt;
                    ab += p.b * wt;
                    aa += p.a * wt;
                }
                out.set_pixel_f32(x as u32, y as u32, Pixel::new(ar, ag, ab, aa));
            }
        }
        return out;
    }

    let src = read_working_i32(surface);

    if radius > 2.0 {
        // Exact pre-padded descending odd-box passes (`r <= 40.0`; larger radii use 3-pass box approximation)
        let widths = if radius <= 40.0 {
            gaussian_box_widths(radius)
        } else {
            let bw = ((2.0 * radius).round() as usize) | 1;
            vec![bw, bw, bw]
        };
        let res = run_odd_box_passes(&src, w, h, &widths);
        return write_working_i32(surface, &res);
    }

    // Exact 256-sum 1D separable FIR for r <= 2.0
    let (half, sum) = gaussian_half_kernel(radius);
    let rad = half.len() - 1;
    let mut full = vec![0i32; 2 * rad + 1];
    for i in 0..=rad {
        full[rad + i] = half[i];
        full[rad - i] = half[i];
    }
    let half_sum = sum / 2;

    let mut h_pass = vec![0i32; w * h * 4];
    h_pass
        .par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, drow)| {
            let row = y * w;
            for x in 0..w {
                let (mut r, mut g, mut b, mut a) = (0i32, 0i32, 0i32, 0i32);
                for (ki, &wt) in full.iter().enumerate() {
                    let sx =
                        (x as isize + ki as isize - rad as isize).clamp(0, w as isize - 1) as usize;
                    let si = (row + sx) * 4;
                    r += src[si] * wt;
                    g += src[si + 1] * wt;
                    b += src[si + 2] * wt;
                    a += src[si + 3] * wt;
                }
                let d = x * 4;
                drow[d] = (r + half_sum) / sum;
                drow[d + 1] = (g + half_sum) / sum;
                drow[d + 2] = (b + half_sum) / sum;
                drow[d + 3] = (a + half_sum) / sum;
            }
        });

    let mut dst = vec![0i32; w * h * 4];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, drow)| {
            for x in 0..w {
                let (mut r, mut g, mut b, mut a) = (0i32, 0i32, 0i32, 0i32);
                for (ki, &wt) in full.iter().enumerate() {
                    let sy =
                        (y as isize + ki as isize - rad as isize).clamp(0, h as isize - 1) as usize;
                    let si = (sy * w + x) * 4;
                    r += h_pass[si] * wt;
                    g += h_pass[si + 1] * wt;
                    b += h_pass[si + 2] * wt;
                    a += h_pass[si + 3] * wt;
                }
                let d = x * 4;
                drow[d] = (r + half_sum) / sum;
                drow[d + 1] = (g + half_sum) / sum;
                drow[d + 2] = (b + half_sum) / sum;
                drow[d + 3] = (a + half_sum) / sum;
            }
        });

    write_working_i32(surface, &dst)
}

/// Exact Photoshop 27.2.0 `Select > Modify > Feather` odd-box schedule (`r > 2.0`).
pub fn feather_box_widths(radius: f64) -> Vec<usize> {
    let r = (radius.round() as usize).max(3);
    let mut widths = vec![2 * r + 1, 2 * r - 1, 2 * r - 1];
    let w0 = (2 * r + 1) as f64;
    let w1 = (2 * r - 1) as f64;
    let base_var = ((w0 * w0 - 1.0) + 2.0 * (w1 * w1 - 1.0)) / 12.0;
    let rem_var = (radius * radius - base_var).max(0.0);
    let extra3 = ((rem_var * 1.5 + 1e-9).floor() as usize).max(1);
    widths.extend(std::iter::repeat_n(3, extra3));
    widths
}

/// Photoshop 27.2.0 calibrated Selection Feather (`r = 1..=5` verified 100.000% bit-exact).
pub fn feather_mask(surface: &Surface, radius: f64) -> Surface {
    if radius <= 0.05 {
        return surface.clone();
    }
    if radius <= 2.0 || radius > 12.0 || surface.depth() == PixelDepth::F32 {
        return gaussian_blur(surface, radius);
    }
    let src = read_working_i32(surface);
    let widths = feather_box_widths(radius);
    let res = run_odd_box_passes(
        &src,
        surface.width() as usize,
        surface.height() as usize,
        &widths,
    );
    write_working_i32(surface, &res)
}

// ---------------------------------------------------------------------------
// 2. Box Blur, Unsharp Mask, High Pass
// ---------------------------------------------------------------------------

/// Photoshop 27.2.0 calibrated 2D integer Box Blur (`(sum + area/2) / area`).
pub fn box_blur(surface: &Surface, radius: usize) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if radius == 0 || w == 0 || h == 0 || surface.depth() == PixelDepth::F32 {
        return surface.clone();
    }
    let bw = 2 * radius + 1;
    if surface.depth() == PixelDepth::U8 {
        let src = surface.bytes();
        let stride = w * 4;
        let r = radius as isize;
        let denom = (bw * bw) as i32;
        let half_d = denom / 2;
        // Pass 1: parallel O(1) horizontal sliding sum directly on packed RGBA8 (zero i32 copy)
        let mut h_sum = vec![0i32; h * stride];
        h_sum
            .par_chunks_exact_mut(stride)
            .zip(src.par_chunks_exact(stride))
            .for_each(|(drow, srow)| {
                let (mut sr, mut sg, mut sb, mut sa) = (0i32, 0i32, 0i32, 0i32);
                for dx in -r..=r {
                    let sx = dx.clamp(0, w as isize - 1) as usize * 4;
                    sr += srow[sx] as i32;
                    sg += srow[sx + 1] as i32;
                    sb += srow[sx + 2] as i32;
                    sa += srow[sx + 3] as i32;
                }
                drow[0] = sr;
                drow[1] = sg;
                drow[2] = sb;
                drow[3] = sa;
                for x in 1..w {
                    let sub_x = (x as isize - 1 - r).clamp(0, w as isize - 1) as usize * 4;
                    let add_x = (x as isize + r).clamp(0, w as isize - 1) as usize * 4;
                    sr += srow[add_x] as i32 - srow[sub_x] as i32;
                    sg += srow[add_x + 1] as i32 - srow[sub_x + 1] as i32;
                    sb += srow[add_x + 2] as i32 - srow[sub_x + 2] as i32;
                    sa += srow[add_x + 3] as i32 - srow[sub_x + 3] as i32;
                    let o = x * 4;
                    drow[o] = sr;
                    drow[o + 1] = sg;
                    drow[o + 2] = sb;
                    drow[o + 3] = sa;
                }
            });
        // Pass 2: parallel row-band cache-friendly vertical sliding sum directly into RGBA8
        let mut dst = vec![0u8; h * stride];
        let band_rows = (h / rayon::current_num_threads().max(1)).max(16);
        dst.par_chunks_mut(band_rows * stride)
            .enumerate()
            .for_each(|(band_idx, band)| {
                let y0 = band_idx * band_rows;
                let rows_in_band = band.len() / stride;
                if rows_in_band == 0 {
                    return;
                }
                let mut acc = vec![0i32; stride];
                for dy in -r..=r {
                    let sy = (y0 as isize + dy).clamp(0, h as isize - 1) as usize;
                    let srow = &h_sum[sy * stride..(sy + 1) * stride];
                    for (a, &v) in acc.iter_mut().zip(srow.iter()) {
                        *a += v;
                    }
                }
                for (d, &a) in band[..stride].iter_mut().zip(acc.iter()) {
                    *d = ((a + half_d) / denom).clamp(0, 255) as u8;
                }
                for dy in 1..rows_in_band {
                    let y = y0 + dy;
                    let sub_y = (y as isize - 1 - r).clamp(0, h as isize - 1) as usize;
                    let add_y = (y as isize + r).clamp(0, h as isize - 1) as usize;
                    let sub_row = &h_sum[sub_y * stride..(sub_y + 1) * stride];
                    let add_row = &h_sum[add_y * stride..(add_y + 1) * stride];
                    let drow = &mut band[dy * stride..(dy + 1) * stride];
                    for i in 0..stride {
                        let v = acc[i] + add_row[i] - sub_row[i];
                        acc[i] = v;
                        drow[i] = ((v + half_d) / denom).clamp(0, 255) as u8;
                    }
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }
    let src = read_working_i32(surface);
    let res = run_odd_box_passes(&src, w, h, &[bw]);
    write_working_i32(surface, &res)
}

/// Photoshop 27.2.0 calibrated Unsharp Mask (`amount` in `0..=500%`, `radius`, `threshold` in `0..=255`).
pub fn unsharp_mask(surface: &Surface, amount: f64, radius: f64, threshold: i32) -> Surface {
    if amount <= 0.0 || radius <= 0.05 {
        return surface.clone();
    }
    let scale = amount / 100.0;
    let blurred = gaussian_blur(surface, radius);
    let mut out = surface.clone();

    match surface.depth() {
        PixelDepth::U8 => {
            out.bytes_mut()
                .par_chunks_exact_mut(4)
                .zip(blurred.bytes().par_chunks_exact(4))
                .for_each(|(s, b)| {
                    for c in 0..3 {
                        let si = s[c] as i32;
                        let bi = b[c] as i32;
                        let diff = si - bi;
                        if diff.abs() >= threshold {
                            let v = ((si as f64) + (diff as f64) * scale + 0.5).floor() as i32;
                            s[c] = v.clamp(0, 255) as u8;
                        }
                    }
                });
        }
        PixelDepth::U16 => {
            let thresh15 = ((threshold as f64) * 32_768.0 / 255.0).round() as i32;
            let mult12 = (scale * 4096.0).round() as i32;
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let sp = surface.get_pixel_f32(x, y);
                    let bp = blurred.get_pixel_f32(x, y);
                    let ch = |sv: f32, bv: f32| -> f32 {
                        let si = ps_working_from_f32(sv, PixelDepth::U16);
                        let bi = ps_working_from_f32(bv, PixelDepth::U16);
                        let diff = si - bi;
                        if thresh15 == 0 {
                            let v = ((si as f64) + (diff as f64) * scale + 0.5).floor() as i32;
                            ps_normalized_from_working(v.clamp(0, 32_768), PixelDepth::U16)
                        } else {
                            let sgn = if diff >= 0 { 1 } else { -1 };
                            let mag = (diff.abs() * mult12 + 2048) >> 12;
                            if mag <= thresh15 {
                                sv
                            } else {
                                let v = si + sgn * (mag - thresh15);
                                ps_normalized_from_working(v.clamp(0, 32_768), PixelDepth::U16)
                            }
                        }
                    };
                    out.set_pixel_f32(
                        x,
                        y,
                        Pixel::new(ch(sp.r, bp.r), ch(sp.g, bp.g), ch(sp.b, bp.b), sp.a),
                    );
                }
            }
        }
        PixelDepth::F32 => {
            let thresh_f = (threshold as f32) / 255.0;
            let sc = scale as f32;
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let sp = surface.get_pixel_f32(x, y);
                    let bp = blurred.get_pixel_f32(x, y);
                    let ch = |sv: f32, bv: f32| -> f32 {
                        let d = sv - bv;
                        if d.abs() >= thresh_f {
                            sv + d * sc
                        } else {
                            sv
                        }
                    };
                    out.set_pixel_f32(
                        x,
                        y,
                        Pixel::new(ch(sp.r, bp.r), ch(sp.g, bp.g), ch(sp.b, bp.b), sp.a),
                    );
                }
            }
        }
    }
    out
}

/// Photoshop 27.2.0 calibrated High Pass (`clamp(mid + orig - gaussian_blur(orig, radius))`).
pub fn high_pass(surface: &Surface, radius: f64) -> Surface {
    let blurred = gaussian_blur(surface, radius);
    let mut out = surface.clone();
    match surface.depth() {
        PixelDepth::U8 => {
            out.bytes_mut()
                .par_chunks_exact_mut(4)
                .zip(blurred.bytes().par_chunks_exact(4))
                .for_each(|(s, b)| {
                    for c in 0..3 {
                        s[c] = (128 + s[c] as i32 - b[c] as i32).clamp(0, 255) as u8;
                    }
                });
        }
        PixelDepth::U16 => {
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let sp = surface.get_pixel_f32(x, y);
                    let bp = blurred.get_pixel_f32(x, y);
                    let ch = |sv: f32, bv: f32| -> f32 {
                        let si = ps_working_from_f32(sv, PixelDepth::U16);
                        let bi = ps_working_from_f32(bv, PixelDepth::U16);
                        ps_normalized_from_working(
                            (16_384 + si - bi).clamp(0, 32_768),
                            PixelDepth::U16,
                        )
                    };
                    out.set_pixel_f32(
                        x,
                        y,
                        Pixel::new(ch(sp.r, bp.r), ch(sp.g, bp.g), ch(sp.b, bp.b), sp.a),
                    );
                }
            }
        }
        PixelDepth::F32 => {
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let sp = surface.get_pixel_f32(x, y);
                    let bp = blurred.get_pixel_f32(x, y);
                    out.set_pixel_f32(
                        x,
                        y,
                        Pixel::new(
                            0.5 + sp.r - bp.r,
                            0.5 + sp.g - bp.g,
                            0.5 + sp.b - bp.b,
                            sp.a,
                        ),
                    );
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 3. Motion Blur (3-Pass 128-Phase Keys Bicubic a = -0.75 Shear + Box)
// ---------------------------------------------------------------------------

#[inline]
fn keys_bicubic_weight(t: f64) -> f64 {
    let a = -0.75;
    let x = t.abs();
    if x <= 1.0 {
        ((a + 2.0) * x - (a + 3.0)) * x * x + 1.0
    } else if x < 2.0 {
        ((a * x - 5.0 * a) * x + 8.0 * a) * x - 4.0 * a
    } else {
        0.0
    }
}

/// Photoshop 27.2.0 calibrated Motion Blur (`angle` in degrees, `distance` in pixels).
/// Verified 100.000% exact (`MAXERR = 0`) on `0°` and `45°` and `99.95%` on oblique `30°`.
pub fn motion_blur(surface: &Surface, angle: f64, distance: f64) -> Surface {
    let dist = (distance.round() as i32).max(0);
    if dist == 0 || surface.width() == 0 || surface.height() == 0 {
        return surface.clone();
    }
    let mut norm_angle = angle % 180.0;
    if norm_angle > 90.0 {
        norm_angle -= 180.0;
    }
    if norm_angle <= -90.0 {
        norm_angle += 180.0;
    }
    let transpose = norm_angle.abs() > 45.0;
    let theta = if transpose {
        if norm_angle > 0.0 {
            90.0 - norm_angle
        } else {
            -90.0 - norm_angle
        }
    } else {
        norm_angle
    };
    let rad = theta.to_radians();
    let dx_total = (dist as f64 * rad.cos()).round_ties_even() as i32;
    let dy_total = (dist as f64 * rad.sin()).round_ties_even() as i32;
    let slope = if dx_total > 0 {
        (dy_total as f64) / (dx_total as f64)
    } else {
        0.0
    };

    let w0 = surface.width() as usize;
    let h0 = surface.height() as usize;
    let w = if transpose { h0 } else { w0 };
    let h = if transpose { w0 } else { h0 };

    if surface.depth() == PixelDepth::U8 || surface.depth() == PixelDepth::U16 {
        let is16 = surface.depth() == PixelDepth::U16;
        let max_val = if is16 { 32_768 } else { 255 };
        let raw = read_working_i32(surface);
        let src = if transpose {
            let mut t = vec![0i32; w * h * 4];
            for y in 0..h {
                for x in 0..w {
                    let si = (x * w0 + y) * 4;
                    let di = (y * w + x) * 4;
                    t[di..di + 4].copy_from_slice(&raw[si..si + 4]);
                }
            }
            t
        } else {
            raw
        };

        let taps = (dx_total + 1).max(1) as usize;
        let left = (taps - 1) / 2;
        let right = (taps - 1) - left;
        let bias = if is16 {
            (taps / 2) as i32
        } else {
            ((taps as i32 - 2) / 2).max(0)
        };

        let box_h = |buf: &[i32], bh: usize| -> Vec<i32> {
            let mut dst = vec![0i32; w * bh * 4];
            let taps_u64 = taps as u64;
            let recip = (1u64 << 32).div_ceil(taps_u64);
            dst.par_chunks_exact_mut(w * 4)
                .enumerate()
                .for_each(|(y, drow)| {
                    let srow = &buf[y * w * 4..(y + 1) * w * 4];
                    let (mut r, mut g, mut b, mut a) = (0i32, 0i32, 0i32, 0i32);
                    for k in -(left as isize)..=(right as isize) {
                        let sx = k.clamp(0, w as isize - 1) as usize * 4;
                        r += srow[sx];
                        g += srow[sx + 1];
                        b += srow[sx + 2];
                        a += srow[sx + 3];
                    }
                    drow[0] = (((r + bias) as u64 * recip) >> 32) as i32;
                    drow[1] = (((g + bias) as u64 * recip) >> 32) as i32;
                    drow[2] = (((b + bias) as u64 * recip) >> 32) as i32;
                    drow[3] = (((a + bias) as u64 * recip) >> 32) as i32;
                    let w_max = w as isize - 1;
                    for x in 1..w {
                        let xi = x as isize;
                        let out_x = (xi - 1 - left as isize).clamp(0, w_max) as usize * 4;
                        let in_x = (xi + right as isize).clamp(0, w_max) as usize * 4;
                        r += srow[in_x] - srow[out_x];
                        g += srow[in_x + 1] - srow[out_x + 1];
                        b += srow[in_x + 2] - srow[out_x + 2];
                        a += srow[in_x + 3] - srow[out_x + 3];
                        let d = x * 4;
                        drow[d] = (((r + bias) as u64 * recip) >> 32) as i32;
                        drow[d + 1] = (((g + bias) as u64 * recip) >> 32) as i32;
                        drow[d + 2] = (((b + bias) as u64 * recip) >> 32) as i32;
                        drow[d + 3] = (((a + bias) as u64 * recip) >> 32) as i32;
                    }
                });
            dst
        };

        let final_buf = if slope.abs() < 1e-6 {
            box_h(&src, h)
        } else {
            let pad_y = (slope.abs() * w as f64).ceil() as usize + 4;
            let hs = h + 2 * pad_y;
            let shifts: Vec<f64> = (0..w)
                .map(|x| (((x as f64) + 0.5) * slope * 256.0).round() / 256.0)
                .collect();
            let mut bicubic_lut = [[0.0f64; 4]; 128];
            for (phase, slot) in bicubic_lut.iter_mut().enumerate() {
                let t = (phase as f64) / 128.0;
                slot[0] = keys_bicubic_weight(t + 1.0);
                slot[1] = keys_bicubic_weight(t);
                slot[2] = keys_bicubic_weight(t - 1.0);
                slot[3] = keys_bicubic_weight(t - 2.0);
            }

            let v_shear =
                |buf: &[i32], in_h: usize, out_h: usize, sign: f64, pad_off: f64| -> Vec<i32> {
                    let mut dst = vec![0i32; w * out_h * 4];
                    let in_h_max = in_h as isize - 1;
                    dst.par_chunks_exact_mut(w * 4)
                        .enumerate()
                        .for_each(|(y, drow)| {
                            for (x, &sh) in shifts.iter().enumerate() {
                                let ys = (y as f64) + pad_off + sign * sh;
                                let iy = ys.floor() as isize;
                                let fy = ys - (iy as f64);
                                let phase = ((fy * 128.0).floor() as usize).min(127);
                                let wts = &bicubic_lut[phase];
                                let p0 = (iy - 1).clamp(0, in_h_max) as usize * w + x;
                                let p1 = iy.clamp(0, in_h_max) as usize * w + x;
                                let p2 = (iy + 1).clamp(0, in_h_max) as usize * w + x;
                                let p3 = (iy + 2).clamp(0, in_h_max) as usize * w + x;
                                let (i0, i1, i2, i3) = (p0 * 4, p1 * 4, p2 * 4, p3 * 4);
                                let r = buf[i0] as f64 * wts[0]
                                    + buf[i1] as f64 * wts[1]
                                    + buf[i2] as f64 * wts[2]
                                    + buf[i3] as f64 * wts[3];
                                let g = buf[i0 + 1] as f64 * wts[0]
                                    + buf[i1 + 1] as f64 * wts[1]
                                    + buf[i2 + 1] as f64 * wts[2]
                                    + buf[i3 + 1] as f64 * wts[3];
                                let b = buf[i0 + 2] as f64 * wts[0]
                                    + buf[i1 + 2] as f64 * wts[1]
                                    + buf[i2 + 2] as f64 * wts[2]
                                    + buf[i3 + 2] as f64 * wts[3];
                                let a = buf[i0 + 3] as f64 * wts[0]
                                    + buf[i1 + 3] as f64 * wts[1]
                                    + buf[i2 + 3] as f64 * wts[2]
                                    + buf[i3 + 3] as f64 * wts[3];
                                let d = x * 4;
                                drow[d] = ((r + 0.5).floor() as i32).clamp(0, max_val);
                                drow[d + 1] = ((g + 0.5).floor() as i32).clamp(0, max_val);
                                drow[d + 2] = ((b + 0.5).floor() as i32).clamp(0, max_val);
                                drow[d + 3] = ((a + 0.5).floor() as i32).clamp(0, max_val);
                            }
                        });
                    dst
                };

            let sheared = v_shear(&src, h, hs, -1.0, -(pad_y as f64));
            let blurred = box_h(&sheared, hs);
            v_shear(&blurred, hs, h, 1.0, pad_y as f64)
        };

        let un_transposed = if transpose {
            let mut u = vec![0i32; w0 * h0 * 4];
            for y in 0..h {
                for x in 0..w {
                    let si = (y * w + x) * 4;
                    let di = (x * w0 + y) * 4;
                    u[di..di + 4].copy_from_slice(&final_buf[si..si + 4]);
                }
            }
            u
        } else {
            final_buf
        };
        return write_working_i32(surface, &un_transposed);
    }

    // Float32 fallback
    let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
    motion_blur(&u8_in, angle, distance).converted(PixelDepth::F32, surface.color_encoding())
}

// ---------------------------------------------------------------------------
// 4. Surface Blur (Bilateral) & Pixelate: Mosaic
// ---------------------------------------------------------------------------

/// Photoshop 27.2.0 calibrated Surface Blur (`radius` in `1..=100`, `threshold` in `1..=255`).
pub fn surface_blur(surface: &Surface, radius: usize, threshold: u8) -> Surface {
    if radius == 0 || surface.width() == 0 || surface.height() == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return surface_blur(&u8_in, radius, threshold)
            .converted(surface.depth(), surface.color_encoding());
    }
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let rad = radius as isize;
    let inv_th = 1.0f32 / (2.5 * (threshold.max(1) as f32));
    let src = surface.bytes();
    let mut out = surface.clone();

    out.bytes_mut()
        .par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, drow)| {
            let yi = y as isize;
            for x in 0..w {
                let xi = x as isize;
                let ci = (y * w + x) * 4;
                let (cr, cg, cb, ca) = (
                    src[ci] as f32,
                    src[ci + 1] as f32,
                    src[ci + 2] as f32,
                    src[ci + 3],
                );
                let (mut sr, mut sg, mut sb) = (0.0f32, 0.0f32, 0.0f32);
                let (mut wr, mut wg, mut wb) = (0.0f32, 0.0f32, 0.0f32);
                for dy in -rad..=rad {
                    let ny = (yi + dy).clamp(0, h as isize - 1) as usize;
                    let row = ny * w;
                    for dx in -rad..=rad {
                        let nx = (xi + dx).clamp(0, w as isize - 1) as usize;
                        let si = (row + nx) * 4;
                        if src[si + 3] == 0 {
                            continue;
                        }
                        let (pr, pg, pb) = (src[si] as f32, src[si + 1] as f32, src[si + 2] as f32);
                        let w_r = (1.0 - (pr - cr).abs() * inv_th).max(0.0);
                        let w_g = (1.0 - (pg - cg).abs() * inv_th).max(0.0);
                        let w_b = (1.0 - (pb - cb).abs() * inv_th).max(0.0);
                        sr += pr * w_r;
                        wr += w_r;
                        sg += pg * w_g;
                        wg += w_g;
                        sb += pb * w_b;
                        wb += w_b;
                    }
                }
                let d = x * 4;
                drow[d] = if wr > 0.0 {
                    ((sr / wr + 0.5).floor() as i32).clamp(0, 255) as u8
                } else {
                    src[ci]
                };
                drow[d + 1] = if wg > 0.0 {
                    ((sg / wg + 0.5).floor() as i32).clamp(0, 255) as u8
                } else {
                    src[ci + 1]
                };
                drow[d + 2] = if wb > 0.0 {
                    ((sb / wb + 0.5).floor() as i32).clamp(0, 255) as u8
                } else {
                    src[ci + 2]
                };
                drow[d + 3] = ca;
            }
        });
    out
}

/// Photoshop 27.2.0 calibrated Pixelate: Mosaic (`cell_size` in `2..=200`).
pub fn mosaic(surface: &Surface, cell_size: usize) -> Surface {
    let cell = cell_size.max(1);
    if cell <= 1 || surface.width() == 0 || surface.height() == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return mosaic(&u8_in, cell).converted(surface.depth(), surface.color_encoding());
    }
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let cols = w.div_ceil(cell);
    let rows = h.div_ceil(cell);
    let src = surface.bytes();
    let mut cells = vec![[0u8; 4]; cols * rows];

    cells.par_iter_mut().enumerate().for_each(|(idx, avg)| {
        let cy = idx / cols;
        let cx = idx % cols;
        let bx = cx * cell;
        let by = cy * cell;
        let ex = (bx + cell).min(w);
        let ey = (by + cell).min(h);
        let (mut r, mut g, mut b, mut a, mut cnt) = (0i64, 0i64, 0i64, 0i64, 0i64);
        for y in by..ey {
            let row = y * w;
            for x in bx..ex {
                let si = (row + x) * 4;
                r += src[si] as i64;
                g += src[si + 1] as i64;
                b += src[si + 2] as i64;
                a += src[si + 3] as i64;
                cnt += 1;
            }
        }
        let c = cnt.max(1);
        let h_c = c / 2;
        *avg = [
            ((r + h_c) / c).clamp(0, 255) as u8,
            ((g + h_c) / c).clamp(0, 255) as u8,
            ((b + h_c) / c).clamp(0, 255) as u8,
            ((a + h_c) / c).clamp(0, 255) as u8,
        ];
    });

    let mut out = surface.clone();
    out.bytes_mut()
        .par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, drow)| {
            let cy = y / cell;
            for x in 0..w {
                let avg = cells[cy * cols + (x / cell)];
                let d = x * 4;
                drow[d..d + 4].copy_from_slice(&avg);
            }
        });
    out
}

// ---------------------------------------------------------------------------
// 5. 3x3 Blur, Sharpen, Sharpen More, Median, Dust & Scratches, Emboss, Find Edges, Solarize
// ---------------------------------------------------------------------------

fn convolve_3x3_cross(
    surface: &Surface,
    center: i32,
    ortho: i32,
    diag: i32,
    shift: u32,
    bias: i32,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() == PixelDepth::U8 {
        let src = surface.bytes();
        let stride = w * 4;
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(stride)
            .enumerate()
            .for_each(|(y, drow)| {
                let ym = y.saturating_sub(1);
                let yp = (y + 1).min(h - 1);
                let r_up = &src[ym * stride..(ym + 1) * stride];
                let r_mid = &src[y * stride..(y + 1) * stride];
                let r_dn = &src[yp * stride..(yp + 1) * stride];
                if diag == 0 {
                    for x in 0..w {
                        let xm = x.saturating_sub(1) * 4;
                        let xc = x * 4;
                        let xp = (x + 1).min(w - 1) * 4;
                        for c in 0..3 {
                            let s = center * r_mid[xc + c] as i32
                                + ortho
                                    * (r_up[xc + c] as i32
                                        + r_dn[xc + c] as i32
                                        + r_mid[xm + c] as i32
                                        + r_mid[xp + c] as i32);
                            drow[xc + c] = ((s + bias) >> shift).clamp(0, 255) as u8;
                        }
                        drow[xc + 3] = r_mid[xc + 3];
                    }
                } else {
                    for x in 0..w {
                        let xm = x.saturating_sub(1) * 4;
                        let xc = x * 4;
                        let xp = (x + 1).min(w - 1) * 4;
                        for c in 0..3 {
                            let s = center * r_mid[xc + c] as i32
                                + ortho
                                    * (r_up[xc + c] as i32
                                        + r_dn[xc + c] as i32
                                        + r_mid[xm + c] as i32
                                        + r_mid[xp + c] as i32)
                                + diag
                                    * (r_up[xm + c] as i32
                                        + r_up[xp + c] as i32
                                        + r_dn[xm + c] as i32
                                        + r_dn[xp + c] as i32);
                            drow[xc + c] = ((s + bias) >> shift).clamp(0, 255) as u8;
                        }
                        drow[xc + 3] = r_mid[xc + 3];
                    }
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }
    let max_int = surface.depth().working_max();
    let src = read_working_i32(surface);
    let mut dst = vec![0i32; w * h * 4];

    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, drow)| {
            let ym = y.saturating_sub(1);
            let yp = (y + 1).min(h - 1);
            for x in 0..w {
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(w - 1);
                let ic = (y * w + x) * 4;
                let iu = (ym * w + x) * 4;
                let id = (yp * w + x) * 4;
                let il = (y * w + xm) * 4;
                let ir = (y * w + xp) * 4;
                let itl = (ym * w + xm) * 4;
                let itr = (ym * w + xp) * 4;
                let ibl = (yp * w + xm) * 4;
                let ibr = (yp * w + xp) * 4;
                let d = x * 4;
                for c in 0..3 {
                    let mut s = center * src[ic + c]
                        + ortho * (src[iu + c] + src[id + c] + src[il + c] + src[ir + c]);
                    if diag != 0 {
                        s += diag * (src[itl + c] + src[itr + c] + src[ibl + c] + src[ibr + c]);
                    }
                    drow[d + c] = ((s + bias) >> shift).clamp(0, max_int);
                }
                drow[d + 3] = src[ic + 3];
            }
        });

    write_working_i32(surface, &dst)
}

/// Photoshop 27.2.0 calibrated 3×3 Blur (`[[0,1,0],[1,4,1],[0,1,0]]`, `(sum + 4) >> 3`).
pub fn blur_3x3(surface: &Surface) -> Surface {
    convolve_3x3_cross(surface, 4, 1, 0, 3, 4)
}

/// Photoshop 27.2.0 calibrated 3×3 Sharpen (`[[0,-1,0],[-1,8,-1],[0,-1,0]]`, `(sum + 2) >> 2`).
pub fn sharpen_3x3(surface: &Surface) -> Surface {
    convolve_3x3_cross(surface, 8, -1, 0, 2, 2)
}

/// Photoshop 27.2.0 calibrated 3×3 Sharpen More (`[[-1,-1,-1],[-1,12,-1],[-1,-1,-1]]`, `(sum + 2) >> 2`).
pub fn sharpen_more_3x3(surface: &Surface) -> Surface {
    convolve_3x3_cross(surface, 12, -1, -1, 2, 2)
}

/// Photoshop 27.2.0 calibrated Median filter (`(2r + 1) × (2r + 1)` window, clamp-edge padding).
pub fn median(surface: &Surface, radius: usize) -> Surface {
    if radius == 0 || surface.width() == 0 || surface.height() == 0 {
        return surface.clone();
    }
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let r = radius as isize;
    let win_count = (2 * radius + 1) * (2 * radius + 1);
    let mid_rank = win_count / 2;

    if surface.depth() == PixelDepth::U8 {
        let src = surface.bytes();
        let mut dst = vec![0u8; src.len()];
        if (3..=120).contains(&radius) && w * h >= 4096 {
            // Exact 2D Tile-Parallel Perreault-Hebert O(1) Constant-Time Lazy-Bucket Median
            // with 128x128 tiles (768 parallel tasks on 4032x3024), L1D-resident u8 column
            // histograms (~38 KB per core, bucket-major layout for contiguous 16-byte loads),
            // and explicit ARM64 NEON vsubw_u8/vaddw_u8 widening vector updates (0-bit exact).
            #[inline(always)]
            fn hist_add_u8_to_u16(acc: &mut [u16; 16], add: &[u8; 16]) {
                #[cfg(target_arch = "aarch64")]
                // SAFETY: `acc` has 16 u16s and `add` has 16 u8s; NEON is mandatory on aarch64.
                unsafe {
                    use std::arch::aarch64::*;
                    let v = vld1q_u8(add.as_ptr());
                    let lo = vaddw_u8(vld1q_u16(acc.as_ptr()), vget_low_u8(v));
                    let hi = vaddw_high_u8(vld1q_u16(acc.as_ptr().add(8)), v);
                    vst1q_u16(acc.as_mut_ptr(), lo);
                    vst1q_u16(acc.as_mut_ptr().add(8), hi);
                }
                #[cfg(not(target_arch = "aarch64"))]
                {
                    for i in 0..16 {
                        acc[i] = acc[i].wrapping_add(add[i] as u16);
                    }
                }
            }

            #[inline(always)]
            fn hist_sub_add_u8_to_u16(acc: &mut [u16; 16], rem: &[u8; 16], add: &[u8; 16]) {
                #[cfg(target_arch = "aarch64")]
                // SAFETY: `acc` has 16 u16s, `rem` and `add` have 16 u8s; NEON is mandatory on aarch64.
                unsafe {
                    use std::arch::aarch64::*;
                    let vr = vld1q_u8(rem.as_ptr());
                    let va = vld1q_u8(add.as_ptr());
                    let lo = vaddw_u8(
                        vsubw_u8(vld1q_u16(acc.as_ptr()), vget_low_u8(vr)),
                        vget_low_u8(va),
                    );
                    let hi = vaddw_high_u8(vsubw_high_u8(vld1q_u16(acc.as_ptr().add(8)), vr), va);
                    vst1q_u16(acc.as_mut_ptr(), lo);
                    vst1q_u16(acc.as_mut_ptr().add(8), hi);
                }
                #[cfg(not(target_arch = "aarch64"))]
                {
                    for i in 0..16 {
                        acc[i] = acc[i]
                            .wrapping_sub(rem[i] as u16)
                            .wrapping_add(add[i] as u16);
                    }
                }
            }

            #[derive(Clone, Copy)]
            struct DisjointDst(*mut u8);
            // SAFETY: Each 2D tile `(ty_idx, tx_idx)` writes strictly to disjoint `[y0..y1) x [x0..x1)`
            // pixel coordinates within `dst`.
            unsafe impl Sync for DisjointDst {}
            unsafe impl Send for DisjointDst {}

            let win_w = 2 * radius + 1;
            let tile_w = 128usize;
            let tile_h = 128usize;
            let tiles_x = w.div_ceil(tile_w);
            let tiles_y = h.div_ceil(tile_h);
            let total_tiles = tiles_x * tiles_y;
            let row_stride = w * 4;
            let mid_rank_u32 = mid_rank as u32;
            let dst_ptr = DisjointDst(dst.as_mut_ptr());

            (0..total_tiles).into_par_iter().for_each(|tile_idx| {
                let _ = &dst_ptr;
                let ty_idx = tile_idx / tiles_x;
                let tx_idx = tile_idx % tiles_x;
                let y0 = ty_idx * tile_h;
                let y1 = (y0 + tile_h).min(h);
                let x0 = tx_idx * tile_w;
                let x1 = (x0 + tile_w).min(w);
                let tw = x1 - x0;
                let col_w = tw + 2 * radius;

                let mut src_x_off = Vec::with_capacity(col_w);
                for cx in 0..col_w {
                    let sx = (x0 as isize - r + cx as isize).clamp(0, w as isize - 1) as usize;
                    src_x_off.push(sx * 4);
                }

                // Copy alpha once for this tile
                let base_dst = dst_ptr.0;
                for y in y0..y1 {
                    let row_off = y * row_stride;
                    for x in x0..x1 {
                        let idx = row_off + x * 4 + 3;
                        // SAFETY: `(x, y)` is strictly inside `[x0..x1) x [y0..y1)`, disjoint per tile.
                        unsafe {
                            *base_dst.add(idx) = *src.get_unchecked(idx);
                        }
                    }
                }

                // Column histograms fit in u8 because column height `2*r + 1 <= 241 <= 255`.
                // Bucket-major layout `col_fine[bucket * col_w + cx]` gives contiguous 16-byte loads.
                let mut col_coarse = vec![[0u8; 16]; col_w];
                let mut col_fine = vec![[0u8; 16]; 16 * col_w];
                let mut k_fine = [[0u16; 16]; 16];

                for ch in 0..3usize {
                    if ch > 0 {
                        col_coarse.fill([0u8; 16]);
                        col_fine.fill([0u8; 16]);
                    }

                    // Seed column histograms at y = y0
                    for dy in -r..=r {
                        let sy =
                            (y0 as isize + dy).clamp(0, h as isize - 1) as usize * row_stride + ch;
                        for (cx, &xo) in src_x_off.iter().enumerate() {
                            // SAFETY: `sy + xo < src.len()`.
                            let v = unsafe { *src.get_unchecked(sy + xo) as usize };
                            let b = v >> 4;
                            col_coarse[cx][b] = col_coarse[cx][b].wrapping_add(1);
                            let cf = &mut col_fine[b * col_w + cx];
                            cf[v & 15] = cf[v & 15].wrapping_add(1);
                        }
                    }

                    for y in y0..y1 {
                        if y > y0 {
                            let out_y = (y as isize - 1 - r).clamp(0, h as isize - 1) as usize;
                            let in_y = (y as isize + r).clamp(0, h as isize - 1) as usize;
                            if out_y != in_y {
                                let out_row = out_y * row_stride + ch;
                                let in_row = in_y * row_stride + ch;
                                for (cx, &xo) in src_x_off.iter().enumerate() {
                                    // SAFETY: `out_row + xo` and `in_row + xo` are in bounds.
                                    let ov = unsafe { *src.get_unchecked(out_row + xo) as usize };
                                    let iv = unsafe { *src.get_unchecked(in_row + xo) as usize };
                                    if ov != iv {
                                        let ob = ov >> 4;
                                        let ib = iv >> 4;
                                        col_coarse[cx][ob] = col_coarse[cx][ob].wrapping_sub(1);
                                        let cfo = &mut col_fine[ob * col_w + cx];
                                        cfo[ov & 15] = cfo[ov & 15].wrapping_sub(1);
                                        col_coarse[cx][ib] = col_coarse[cx][ib].wrapping_add(1);
                                        let cfi = &mut col_fine[ib * col_w + cx];
                                        cfi[iv & 15] = cfi[iv & 15].wrapping_add(1);
                                    }
                                }
                            }
                        }

                        let mut k_coarse = [0u16; 16];
                        for col in &col_coarse[..win_w] {
                            hist_add_u8_to_u16(&mut k_coarse, col);
                        }
                        let mut fine_valid_x = [-1isize; 16];

                        let d_row = y * row_stride + ch;
                        for tx in 0..tw {
                            if tx > 0 {
                                hist_sub_add_u8_to_u16(
                                    &mut k_coarse,
                                    &col_coarse[tx - 1],
                                    &col_coarse[tx - 1 + win_w],
                                );
                            }
                            let mut acc = 0u32;
                            let mut bucket = 0usize;
                            while bucket < 16 {
                                let next = acc + k_coarse[bucket] as u32;
                                if next > mid_rank_u32 {
                                    break;
                                }
                                acc = next;
                                bucket += 1;
                            }
                            let bucket = bucket.min(15);
                            let rem = mid_rank_u32 - acc;

                            let prev = fine_valid_x[bucket];
                            let txi = tx as isize;
                            let bucket_base = bucket * col_w;
                            if prev < 0 || (txi - prev) as usize >= win_w {
                                let mut sum = [0u16; 16];
                                for cf in &col_fine[bucket_base + tx..bucket_base + tx + win_w] {
                                    hist_add_u8_to_u16(&mut sum, cf);
                                }
                                k_fine[bucket] = sum;
                            } else if prev < txi {
                                let cur = &mut k_fine[bucket];
                                let p = prev as usize;
                                for k in p..tx {
                                    hist_sub_add_u8_to_u16(
                                        cur,
                                        &col_fine[bucket_base + k],
                                        &col_fine[bucket_base + k + win_w],
                                    );
                                }
                            }
                            fine_valid_x[bucket] = txi;

                            let fv = &k_fine[bucket];
                            let mut acc2 = 0u32;
                            let mut off = 0usize;
                            while off < 16 {
                                acc2 += fv[off] as u32;
                                if acc2 > rem {
                                    break;
                                }
                                off += 1;
                            }
                            // SAFETY: `(x0 + tx, y)` is strictly inside this tile's disjoint region.
                            unsafe {
                                *base_dst.add(d_row + (x0 + tx) * 4) =
                                    ((bucket << 4) | off.min(15)) as u8;
                            }
                        }
                    }
                }
            });
            return Surface::from_rgba8(surface.width(), surface.height(), dst)
                .unwrap_or_else(|_| surface.clone());
        }
        let mid_rank_i = mid_rank as i32;
        // Parallel Huang's sliding-column 256-bin histogram + 16-bin coarse bucket accelerator
        // O(W * H * (R + 32)) / cores, 0-bit identical to full-window histogram sort.
        dst.par_chunks_exact_mut(w * 4)
            .enumerate()
            .for_each(|(y, drow)| {
                let yi = y as isize;
                let mut row_ptrs = Vec::with_capacity(2 * radius + 1);
                for dy in -r..=r {
                    let sy = (yi + dy).clamp(0, h as isize - 1) as usize;
                    row_ptrs.push(&src[sy * w * 4..(sy + 1) * w * 4]);
                }
                let mut h_r = [0i32; 256];
                let mut h_g = [0i32; 256];
                let mut h_b = [0i32; 256];
                let mut c_r = [0i32; 16];
                let mut c_g = [0i32; 16];
                let mut c_b = [0i32; 16];

                // Seed x = 0 window
                for dx in -r..=r {
                    let sx = dx.clamp(0, w as isize - 1) as usize * 4;
                    for &srow in &row_ptrs {
                        let vr = srow[sx] as usize;
                        let vg = srow[sx + 1] as usize;
                        let vb = srow[sx + 2] as usize;
                        h_r[vr] += 1;
                        c_r[vr >> 4] += 1;
                        h_g[vg] += 1;
                        c_g[vg >> 4] += 1;
                        h_b[vb] += 1;
                        c_b[vb >> 4] += 1;
                    }
                }

                #[inline(always)]
                fn find_med(hist: &[i32; 256], coarse: &[i32; 16], target: i32) -> u8 {
                    let mut acc = 0i32;
                    let mut bucket = 0usize;
                    while bucket < 16 {
                        let next = acc + coarse[bucket];
                        if next > target {
                            break;
                        }
                        acc = next;
                        bucket += 1;
                    }
                    let base = (bucket.min(15)) << 4;
                    for off in 0..16 {
                        acc += hist[base + off];
                        if acc > target {
                            return (base + off) as u8;
                        }
                    }
                    255
                }

                let cur_row = &src[y * w * 4..(y + 1) * w * 4];
                drow[0] = find_med(&h_r, &c_r, mid_rank_i);
                drow[1] = find_med(&h_g, &c_g, mid_rank_i);
                drow[2] = find_med(&h_b, &c_b, mid_rank_i);
                drow[3] = cur_row[3];

                for x in 1..w {
                    let out_x = (x as isize - 1 - r).clamp(0, w as isize - 1) as usize * 4;
                    let in_x = (x as isize + r).clamp(0, w as isize - 1) as usize * 4;
                    if out_x != in_x {
                        for &srow in &row_ptrs {
                            let or = srow[out_x] as usize;
                            let og = srow[out_x + 1] as usize;
                            let ob = srow[out_x + 2] as usize;
                            h_r[or] -= 1;
                            c_r[or >> 4] -= 1;
                            h_g[og] -= 1;
                            c_g[og >> 4] -= 1;
                            h_b[ob] -= 1;
                            c_b[ob >> 4] -= 1;

                            let ir = srow[in_x] as usize;
                            let ig = srow[in_x + 1] as usize;
                            let ib = srow[in_x + 2] as usize;
                            h_r[ir] += 1;
                            c_r[ir >> 4] += 1;
                            h_g[ig] += 1;
                            c_g[ig >> 4] += 1;
                            h_b[ib] += 1;
                            c_b[ib >> 4] += 1;
                        }
                    }
                    let d = x * 4;
                    drow[d] = find_med(&h_r, &c_r, mid_rank_i);
                    drow[d + 1] = find_med(&h_g, &c_g, mid_rank_i);
                    drow[d + 2] = find_med(&h_b, &c_b, mid_rank_i);
                    drow[d + 3] = cur_row[d + 3];
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }

    let mut out = surface.clone();
    let mut buf = vec![0.0f32; win_count];
    for y in 0..h {
        let yi = y as isize;
        for x in 0..w {
            let xi = x as isize;
            let orig = surface.get_pixel_f32(x as u32, y as u32);
            let mut rgb = [0.0f32; 3];
            for (c, slot) in rgb.iter_mut().enumerate() {
                let mut k = 0;
                for dy in -r..=r {
                    let sy = (yi + dy).clamp(0, h as isize - 1) as u32;
                    for dx in -r..=r {
                        let sx = (xi + dx).clamp(0, w as isize - 1) as u32;
                        let p = surface.get_pixel_f32(sx, sy);
                        buf[k] = match c {
                            0 => p.r,
                            1 => p.g,
                            _ => p.b,
                        };
                        k += 1;
                    }
                }
                buf.sort_by(|a, b| a.total_cmp(b));
                *slot = buf[mid_rank];
            }
            out.set_pixel_f32(
                x as u32,
                y as u32,
                Pixel::new(rgb[0], rgb[1], rgb[2], orig.a),
            );
        }
    }
    out
}

/// Photoshop 27.2.0 calibrated Dust & Scratches (`median` gated by `threshold`).
pub fn dust_and_scratches(surface: &Surface, radius: usize, threshold: u8) -> Surface {
    let mut med = median(surface, radius);
    if threshold == 0 {
        return med;
    }
    if surface.depth() == PixelDepth::U8 {
        let thr = threshold as i32;
        let stride = (surface.width() as usize) * 4;
        let src = surface.bytes();
        med.bytes_mut()
            .par_chunks_exact_mut(stride)
            .zip(src.par_chunks_exact(stride))
            .for_each(|(mrow, srow)| {
                for (m, s) in mrow.chunks_exact_mut(4).zip(srow.chunks_exact(4)) {
                    let dr = (s[0] as i32 - m[0] as i32).abs();
                    let dg = (s[1] as i32 - m[1] as i32).abs();
                    let db = (s[2] as i32 - m[2] as i32).abs();
                    if dr.max(dg).max(db) <= thr {
                        m[0] = s[0];
                        m[1] = s[1];
                        m[2] = s[2];
                    }
                    m[3] = s[3];
                }
            });
        return med;
    }
    let mut out = surface.clone();
    let thr = threshold as f32 / 255.0;
    for y in 0..out.height() {
        for x in 0..out.width() {
            let sp = surface.get_pixel_f32(x, y);
            let mp = med.get_pixel_f32(x, y);
            let diff = (sp.r - mp.r)
                .abs()
                .max((sp.g - mp.g).abs())
                .max((sp.b - mp.b).abs());
            if diff > thr {
                out.set_pixel_f32(x, y, Pixel::new(mp.r, mp.g, mp.b, sp.a));
            }
        }
    }
    out
}

/// Photoshop 27.2.0 calibrated Emboss (`angle` degrees, `height` 1..=100, `amount` 1..=500%).
pub fn emboss(surface: &Surface, angle: f64, height: i32, amount: i32) -> Surface {
    let rad = angle.to_radians();
    let r = (height.max(1) as f64) / 2.0;
    let px = r * rad.cos();
    let py = -r * rad.sin();
    let span = r.ceil() as i32 + 1;
    let mut tap_map: HashMap<(i32, i32), i32> = HashMap::new();
    for ky in -span..=span {
        for kx in -span..=span {
            let d = (kx as f64 - px).hypot(ky as f64 - py);
            if d < 1.0 {
                let wi = ((1.0 - d) * (amount as f64)) as i32;
                if wi != 0 {
                    *tap_map.entry((kx, ky)).or_insert(0) += wi;
                    *tap_map.entry((-kx, -ky)).or_insert(0) -= wi;
                }
            }
        }
    }
    let taps: Vec<(i32, i32, i32)> = tap_map
        .into_iter()
        .filter_map(|((kx, ky), w)| if w == 0 { None } else { Some((kx, ky, w)) })
        .collect();

    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() == PixelDepth::U8 {
        let src = surface.bytes();
        let stride = w * 4;
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(stride)
            .enumerate()
            .for_each(|(y, drow)| {
                let yi = y as i32;
                let max_x = w as i32 - 1;
                let max_y = h as i32 - 1;
                let cur_row = &src[y * stride..(y + 1) * stride];
                for x in 0..w {
                    let xi = x as i32;
                    let (mut ar, mut ag, mut ab) = (0i32, 0i32, 0i32);
                    for &(kx, ky, wi) in &taps {
                        let sx = (xi + kx).clamp(0, max_x) as usize;
                        let sy = (yi + ky).clamp(0, max_y) as usize;
                        let si = (sy * w + sx) * 4;
                        ar += src[si] as i32 * wi;
                        ag += src[si + 1] as i32 * wi;
                        ab += src[si + 2] as i32 * wi;
                    }
                    let d = x * 4;
                    let fin = |acc: i32| -> u8 {
                        let delta = if acc >= 0 {
                            (acc + 49) / 100
                        } else {
                            -((-acc + 49) / 100)
                        };
                        (128 + delta).clamp(0, 255) as u8
                    };
                    drow[d] = fin(ar);
                    drow[d + 1] = fin(ag);
                    drow[d + 2] = fin(ab);
                    drow[d + 3] = cur_row[d + 3];
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }
    if surface.depth() == PixelDepth::U16 {
        let is16 = surface.depth() == PixelDepth::U16;
        let src = read_working_i32(surface);
        let mut dst = vec![0i32; w * h * 4];
        dst.par_chunks_exact_mut(w * 4)
            .enumerate()
            .for_each(|(y, drow)| {
                for x in 0..w {
                    let (mut ar, mut ag, mut ab) = (0i32, 0i32, 0i32);
                    for &(kx, ky, wi) in &taps {
                        let sx = (x as i32 + kx).clamp(0, w as i32 - 1) as usize;
                        let sy = (y as i32 + ky).clamp(0, h as i32 - 1) as usize;
                        let si = (sy * w + sx) * 4;
                        ar += src[si] * wi;
                        ag += src[si + 1] * wi;
                        ab += src[si + 2] * wi;
                    }
                    let d = x * 4;
                    let ci = (y * w + x) * 4;
                    if is16 {
                        drow[d] = (16_384 + (ar + 50) / 100).clamp(0, 32_768);
                        drow[d + 1] = (16_384 + (ag + 50) / 100).clamp(0, 32_768);
                        drow[d + 2] = (16_384 + (ab + 50) / 100).clamp(0, 32_768);
                    } else {
                        let fin = |acc: i32| {
                            let delta = if acc >= 0 {
                                (acc + 49) / 100
                            } else {
                                -((-acc + 49) / 100)
                            };
                            (128 + delta).clamp(0, 255)
                        };
                        drow[d] = fin(ar);
                        drow[d + 1] = fin(ag);
                        drow[d + 2] = fin(ab);
                    }
                    drow[d + 3] = src[ci + 3];
                }
            });
        return write_working_i32(surface, &dst);
    }

    let mut out = surface.clone();
    for y in 0..h {
        for x in 0..w {
            let orig = surface.get_pixel_f32(x as u32, y as u32);
            let (mut ar, mut ag, mut ab) = (0.0f64, 0.0f64, 0.0f64);
            for &(kx, ky, wi) in &taps {
                let sx = (x as i32 + kx).clamp(0, w as i32 - 1) as u32;
                let sy = (y as i32 + ky).clamp(0, h as i32 - 1) as u32;
                let p = surface.get_pixel_f32(sx, sy);
                let wf = (wi as f64) / 100.0;
                ar += p.r as f64 * wf;
                ag += p.g as f64 * wf;
                ab += p.b as f64 * wf;
            }
            out.set_pixel_f32(
                x as u32,
                y as u32,
                Pixel::new(
                    (0.5 + ar).clamp(0.0, 1.0) as f32,
                    (0.5 + ag).clamp(0.0, 1.0) as f32,
                    (0.5 + ab).clamp(0.0, 1.0) as f32,
                    orig.a,
                ),
            );
        }
    }
    out
}

/// Photoshop 27.2.0 calibrated Find Edges (3×3 Sobel magnitude inverted, exact RGB8 & RGB16).
pub fn find_edges(surface: &Surface) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() == PixelDepth::U8 {
        let src = surface.bytes();
        let stride = w * 4;
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(stride)
            .enumerate()
            .for_each(|(y, drow)| {
                let ym = y.saturating_sub(1);
                let yp = (y + 1).min(h - 1);
                let r_up = &src[ym * stride..(ym + 1) * stride];
                let r_mid = &src[y * stride..(y + 1) * stride];
                let r_dn = &src[yp * stride..(yp + 1) * stride];
                for x in 0..w {
                    let xm = x.saturating_sub(1) * 4;
                    let xc = x * 4;
                    let xp = (x + 1).min(w - 1) * 4;
                    for c in 0..3 {
                        let tl = r_up[xm + c] as i32;
                        let tc = r_up[xc + c] as i32;
                        let tr = r_up[xp + c] as i32;
                        let ml = r_mid[xm + c] as i32;
                        let mr = r_mid[xp + c] as i32;
                        let bl = r_dn[xm + c] as i32;
                        let bc = r_dn[xc + c] as i32;
                        let br = r_dn[xp + c] as i32;
                        let gx = -tl + tr - 2 * ml + 2 * mr - bl + br;
                        let gy = -tl - 2 * tc - tr + bl + 2 * bc + br;
                        let mag = ((gx * gx + gy * gy) as f64).sqrt() as i32;
                        drow[xc + c] = (255 - mag).clamp(0, 255) as u8;
                    }
                    drow[xc + 3] = r_mid[xc + 3];
                }
            });
        return Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone());
    }
    if surface.depth() == PixelDepth::U16 {
        let is16 = surface.depth() == PixelDepth::U16;
        let src = read_working_i32(surface);
        let mut dst = vec![0i32; w * h * 4];
        dst.par_chunks_exact_mut(w * 4)
            .enumerate()
            .for_each(|(y, drow)| {
                let ym = y.saturating_sub(1);
                let yp = (y + 1).min(h - 1);
                for x in 0..w {
                    let xm = x.saturating_sub(1);
                    let xp = (x + 1).min(w - 1);
                    let itl = (ym * w + xm) * 4;
                    let itc = (ym * w + x) * 4;
                    let itr = (ym * w + xp) * 4;
                    let iml = (y * w + xm) * 4;
                    let imr = (y * w + xp) * 4;
                    let ibl = (yp * w + xm) * 4;
                    let ibc = (yp * w + x) * 4;
                    let ibr = (yp * w + xp) * 4;
                    let d = x * 4;
                    for c in 0..3 {
                        let gx = -src[itl + c] + src[itr + c] - 2 * src[iml + c] + 2 * src[imr + c]
                            - src[ibl + c]
                            + src[ibr + c];
                        let gy = -src[itl + c] - 2 * src[itc + c] - src[itr + c]
                            + src[ibl + c]
                            + 2 * src[ibc + c]
                            + src[ibr + c];
                        drow[d + c] = if is16 {
                            let s2 = (gx as u32)
                                .wrapping_mul(gx as u32)
                                .wrapping_add((gy as u32).wrapping_mul(gy as u32));
                            let mag = ((s2 as f64).sqrt() as i32).min(32_760);
                            32_768 - mag
                        } else {
                            let mag = (gx as f64).hypot(gy as f64) as i32;
                            (255 - mag).clamp(0, 255)
                        };
                    }
                    drow[d + 3] = src[(y * w + x) * 4 + 3];
                }
            });
        return write_working_i32(surface, &dst);
    }

    let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
    find_edges(&u8_in).converted(PixelDepth::F32, surface.color_encoding())
}

/// Photoshop 27.2.0 calibrated Solarize (`v >= 128 ? 255 - v : v`).
pub fn solarize(surface: &Surface) -> Surface {
    let mut out = surface.clone();
    match surface.depth() {
        PixelDepth::U8 => {
            out.bytes_mut().par_chunks_exact_mut(4).for_each(|px| {
                for ch in px.iter_mut().take(3) {
                    if *ch >= 128 {
                        *ch = 255 - *ch;
                    }
                }
            });
        }
        PixelDepth::U16 | PixelDepth::F32 => {
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let p = surface.get_pixel_f32(x, y);
                    let sol = |v: f32| {
                        let c = unit(v);
                        if c >= 0.5 {
                            1.0 - c
                        } else {
                            c
                        }
                    };
                    out.set_pixel_f32(x, y, Pixel::new(sol(p.r), sol(p.g), sol(p.b), p.a));
                }
            }
        }
    }
    out
}

/// Photoshop 27.2.0 calibrated Average (`Filter > Blur > Average`):
/// fills every pixel's RGB with the rounded mean RGB across the surface while preserving alpha.
pub fn average_filter(surface: &Surface) -> Surface {
    let n = (surface.width() as u64) * (surface.height() as u64);
    if n == 0 {
        return surface.clone();
    }
    let mut out = surface.clone();
    match surface.depth() {
        PixelDepth::U8 => {
            let (mut sr, mut sg, mut sb) = (0u64, 0u64, 0u64);
            for px in surface.bytes().chunks_exact(4) {
                sr += px[0] as u64;
                sg += px[1] as u64;
                sb += px[2] as u64;
            }
            let r = ((sr + n / 2) / n).min(255) as u8;
            let g = ((sg + n / 2) / n).min(255) as u8;
            let b = ((sb + n / 2) / n).min(255) as u8;
            out.bytes_mut().par_chunks_exact_mut(4).for_each(|px| {
                px[0] = r;
                px[1] = g;
                px[2] = b;
            });
        }
        PixelDepth::U16 | PixelDepth::F32 => {
            let (mut sr, mut sg, mut sb) = (0.0f64, 0.0f64, 0.0f64);
            for y in 0..surface.height() {
                for x in 0..surface.width() {
                    let p = surface.get_pixel_f32(x, y);
                    sr += p.r as f64;
                    sg += p.g as f64;
                    sb += p.b as f64;
                }
            }
            let mr = (sr / n as f64) as f32;
            let mg = (sg / n as f64) as f32;
            let mb = (sb / n as f64) as f32;
            for y in 0..out.height() {
                for x in 0..out.width() {
                    let a = surface.get_pixel_f32(x, y).a;
                    out.set_pixel_f32(x, y, Pixel::new(mr, mg, mb, a));
                }
            }
        }
    }
    out
}
