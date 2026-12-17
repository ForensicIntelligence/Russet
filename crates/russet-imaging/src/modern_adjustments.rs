//! Photato Build 1089 Modern Adjustments (`Color & Vibrance`, `Light`, `Clarity & Dehaze`, `Grain`)
//! plus Photoshop 27.2.0 Wave 8 calibrated `Auto Color`.

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};
use std::f32::consts::PI;

#[inline]
fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

#[inline]
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_to_srgb(c: f32) -> f32 {
    let v = c.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

#[inline]
fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn luma(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

#[inline]
fn rgb_to_hsv_deg(c: [f32; 3]) -> [f32; 3] {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    let d = mx - mn;
    let h = if d <= 1e-6 {
        0.0
    } else if (mx - c[0]).abs() < 1e-6 {
        60.0 * (((c[1] - c[2]) / d).rem_euclid(6.0))
    } else if (mx - c[1]).abs() < 1e-6 {
        60.0 * ((c[2] - c[0]) / d + 2.0)
    } else {
        60.0 * ((c[0] - c[1]) / d + 4.0)
    };
    let s = if mx > 1e-6 { d / mx } else { 0.0 };
    [h, s, mx]
}

#[inline]
fn hash_noise(x: i32, y: i32, seed: u32) -> f32 {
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
fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let tx = x - ix as f32;
    let ty = y - iy as f32;
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);
    let a = hash_noise(ix, iy, seed);
    let b = hash_noise(ix, iy + 1, seed);
    let top = a + (hash_noise(ix + 1, iy, seed) - a) * sx;
    let bot = b + (hash_noise(ix + 1, iy + 1, seed) - b) * sx;
    top + (bot - top) * sy
}

/// Modern Adjustment: `Color and Vibrance` (`temperature`, `tint`, `vibrance`, `saturation` in `-100..=100`).
pub fn modern_color_vibrance(
    surface: &Surface,
    temperature: f32,
    tint: f32,
    vibrance: f32,
    saturation: f32,
) -> Surface {
    if surface.width() == 0 || surface.height() == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return modern_color_vibrance(&u8_in, temperature, tint, vibrance, saturation)
            .converted(surface.depth(), surface.color_encoding());
    }
    let mut gains = [
        1.0 + 0.35 * temperature / 100.0,
        1.0 - 0.25 * tint / 100.0,
        1.0 - 0.35 * temperature / 100.0,
    ];
    let g_lum = luma(gains).max(1e-4);
    for g in &mut gains {
        *g /= g_lum;
    }
    let wb = temperature != 0.0 || tint != 0.0;
    let sv = vibrance != 0.0 || saturation != 0.0;
    let mut dst = surface.bytes().to_vec();
    dst.par_chunks_exact_mut(4).for_each(|px| {
        if px[3] == 0 {
            return;
        }
        let mut c = [
            px[0] as f32 / 255.0,
            px[1] as f32 / 255.0,
            px[2] as f32 / 255.0,
        ];
        if wb {
            for i in 0..3 {
                c[i] = linear_to_srgb((srgb_to_linear(c[i]) * gains[i]).max(0.0));
            }
        }
        if sv {
            let hsv = rgb_to_hsv_deg(c);
            let l = luma(c);
            let skin = (1.0 - (hsv[0] - 25.0).abs() / 25.0).max(0.0) * 0.5;
            let k = (1.0 + saturation / 100.0 + vibrance / 100.0 * (1.0 - hsv[1]) * (1.0 - skin))
                .max(0.0);
            for ch in &mut c {
                *ch = (l + (*ch - l) * k).clamp(0.0, 1.0);
            }
        }
        px[0] = clamp_u8((c[0] * 255.0 + 0.5).floor() as i32);
        px[1] = clamp_u8((c[1] * 255.0 + 0.5).floor() as i32);
        px[2] = clamp_u8((c[2] * 255.0 + 0.5).floor() as i32);
    });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

/// Modern Adjustment: `Light` (`exposure`, `contrast`, `highlights`, `shadows`, `whites`, `blacks`).
pub fn modern_light(
    surface: &Surface,
    exposure: f32,
    contrast: f32,
    highlights: f32,
    shadows: f32,
    whites: f32,
    blacks: f32,
) -> Surface {
    if surface.width() == 0 || surface.height() == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return modern_light(
            &u8_in, exposure, contrast, highlights, shadows, whites, blacks,
        )
        .converted(surface.depth(), surface.color_encoding());
    }
    let exp_gain = 2.0f32.powf(exposure);
    let mut dst = surface.bytes().to_vec();
    dst.par_chunks_exact_mut(4).for_each(|px| {
        if px[3] == 0 {
            return;
        }
        let mut c = [
            px[0] as f32 / 255.0,
            px[1] as f32 / 255.0,
            px[2] as f32 / 255.0,
        ];
        if exposure != 0.0 {
            for ch in &mut c {
                *ch = linear_to_srgb((srgb_to_linear(*ch) * exp_gain).max(0.0));
            }
        }
        let l = luma(c).max(0.0);
        let lc = l.min(1.0);
        let mut v = lc;
        if shadows != 0.0 {
            let sm = 1.0 - smooth(0.0, 0.55, lc);
            v += (shadows / 100.0) * 0.30 * sm;
        }
        if highlights != 0.0 {
            let hm = smooth(0.45, 1.0, lc);
            v += (highlights / 100.0) * 0.30 * hm;
        }
        v += whites / 100.0 * 0.25 * smooth(0.4, 1.0, v.clamp(0.0, 1.0));
        v += blacks / 100.0 * 0.15 * (1.0 - smooth(0.0, 0.45, v.clamp(0.0, 1.0)));
        v -= contrast / 100.0 * 0.6 * (2.0 * PI * v.clamp(0.0, 1.0)).sin() / (2.0 * PI);
        v = v.max(0.0) + (l - lc);
        if l > 1e-5 {
            let scale = v / l;
            for ch in &mut c {
                *ch = (*ch * scale).clamp(0.0, 1.0);
            }
        } else {
            let delta = v - l;
            for ch in &mut c {
                *ch = (*ch + delta).clamp(0.0, 1.0);
            }
        }
        px[0] = clamp_u8((c[0] * 255.0 + 0.5).floor() as i32);
        px[1] = clamp_u8((c[1] * 255.0 + 0.5).floor() as i32);
        px[2] = clamp_u8((c[2] * 255.0 + 0.5).floor() as i32);
    });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

/// Modern Adjustment: `Clarity and Dehaze` (`clarity`, `dehaze` in `-100..=100`).
pub fn modern_clarity_dehaze(surface: &Surface, clarity: f32, dehaze: f32) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || (clarity == 0.0 && dehaze == 0.0) {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return modern_clarity_dehaze(&u8_in, clarity, dehaze)
            .converted(surface.depth(), surface.color_encoding());
    }
    let blur = crate::filters::gaussian_blur(surface, 12.0);
    let src = surface.bytes();
    let blr = blur.bytes();
    let cl = clarity / 100.0;
    let dh = dehaze / 100.0;
    // Estimate atmospheric veil from upper quantile of blurred dark channel
    let mut air = [0.92f32; 3];
    if dh != 0.0 {
        let mut best_lum = -1.0f32;
        for px in blr.chunks_exact(4).step_by(17) {
            let r = px[0] as f32 / 255.0;
            let g = px[1] as f32 / 255.0;
            let b = px[2] as f32 / 255.0;
            let dc = r.min(g).min(b);
            if dc > best_lum {
                best_lum = dc;
                air = [r.max(0.5), g.max(0.5), b.max(0.5)];
            }
        }
    }
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(4)
        .enumerate()
        .for_each(|(i, out)| {
            let o = i * 4;
            if src[o + 3] == 0 {
                out.copy_from_slice(&src[o..o + 4]);
                return;
            }
            let mut c = [
                src[o] as f32 / 255.0,
                src[o + 1] as f32 / 255.0,
                src[o + 2] as f32 / 255.0,
            ];
            if cl != 0.0 {
                let b = [
                    blr[o] as f32 / 255.0,
                    blr[o + 1] as f32 / 255.0,
                    blr[o + 2] as f32 / 255.0,
                ];
                let l = luma(c);
                let mid_mask = 4.0 * l * (1.0 - l);
                for k in 0..3 {
                    c[k] = (c[k] + (c[k] - b[k]) * cl * 0.75 * mid_mask).clamp(0.0, 1.0);
                }
            }
            if dh != 0.0 {
                let dc = (c[0] / air[0]).min(c[1] / air[1]).min(c[2] / air[2]);
                let t = (1.0 - dh * 0.75 * dc).clamp(0.18, 2.0);
                for k in 0..3 {
                    c[k] = ((c[k] - air[k]) / t + air[k]).clamp(0.0, 1.0);
                }
                let l = luma(c);
                let sat_boost = (1.0 + dh * 0.2).max(0.2);
                for ch in &mut c {
                    *ch = (l + (*ch - l) * sat_boost).clamp(0.0, 1.0);
                }
            }
            out[0] = clamp_u8((c[0] * 255.0 + 0.5).floor() as i32);
            out[1] = clamp_u8((c[1] * 255.0 + 0.5).floor() as i32);
            out[2] = clamp_u8((c[2] * 255.0 + 0.5).floor() as i32);
            out[3] = src[o + 3];
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

/// Modern Adjustment: `Grain` (`amount` 0..=100, `size` 0..=100, `roughness` 0..=100).
pub fn modern_grain(
    surface: &Surface,
    amount: f32,
    size: f32,
    roughness: f32,
    seed: u32,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 || amount <= 0.0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return modern_grain(&u8_in, amount, size, roughness, seed)
            .converted(surface.depth(), surface.color_encoding());
    }
    let cell = 1.0 + size / 25.0;
    let rough = (roughness / 100.0).clamp(0.0, 1.0);
    let amp = amount / 100.0 * 0.12;
    let src = surface.bytes();
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let fy = y as f32 / cell;
            for x in 0..w {
                let si = (y * w + x) * 4;
                let o = x * 4;
                if src[si + 3] == 0 {
                    out_row[o..o + 4].copy_from_slice(&src[si..si + 4]);
                    continue;
                }
                let fx = x as f32 / cell;
                let n = value_noise(fx, fy, seed) * (1.0 - rough)
                    + value_noise(fx * 2.3, fy * 2.3, seed.wrapping_add(7)) * rough;
                let r = src[si] as f32 / 255.0;
                let g = src[si + 1] as f32 / 255.0;
                let b = src[si + 2] as f32 / 255.0;
                let l = luma([r, g, b]).clamp(0.0, 1.0);
                let delta = (n - 0.5) * 2.0 * amp * (0.4 + 2.4 * l * (1.0 - l));
                out_row[o] = clamp_u8(((r + delta).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
                out_row[o + 1] =
                    clamp_u8(((g + delta).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
                out_row[o + 2] =
                    clamp_u8(((b + delta).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as i32);
                out_row[o + 3] = src[si + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

/// Photoshop 27.2.0 Wave 8 calibrated `Auto Color` (Find Dark & Light Colors + Snap Neutral Midtones).
pub fn auto_color_calibrated(surface: &Surface, clip_percent: f64) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let n = w * h;
    if n == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return auto_color_calibrated(&u8_in, clip_percent)
            .converted(surface.depth(), surface.color_encoding());
    }
    let src = surface.bytes();
    // Parallel O(N) 25,501-bin exact integer luma bucket selection (replaces O(N log N) full-image sort)
    // and simultaneous per-channel RGB histograms.
    let (hist, lum_hist) = src
        .par_chunks(16_384 * 4)
        .fold(
            || ([[0usize; 256]; 3], vec![0u32; 25_501]),
            |(mut h, mut lh), chunk| {
                for px in chunk.chunks_exact(4) {
                    let r = px[0] as usize;
                    let g = px[1] as usize;
                    let b = px[2] as usize;
                    h[0][r] += 1;
                    h[1][g] += 1;
                    h[2][b] += 1;
                    lh[r * 30 + g * 59 + b * 11] += 1;
                }
                (h, lh)
            },
        )
        .reduce(
            || ([[0usize; 256]; 3], vec![0u32; 25_501]),
            |(mut ha, mut la), (hb, lb)| {
                for c in 0..3 {
                    for i in 0..256 {
                        ha[c][i] += hb[c][i];
                    }
                }
                for i in 0..25_501 {
                    la[i] += lb[i];
                }
                (ha, la)
            },
        );

    let clip_idx = (((n as f64) * clip_percent.clamp(0.0, 0.25)).floor() as usize).min(n - 1);
    let light_rank = n.saturating_sub(1).saturating_sub(clip_idx);

    let find_bucket_and_offset = |rank: usize| -> (usize, usize) {
        let mut acc = 0usize;
        for (b, &cnt) in lum_hist.iter().enumerate() {
            let next = acc + cnt as usize;
            if next > rank {
                return (b, rank - acc);
            }
            acc = next;
        }
        (25_500, 0)
    };
    let (dark_b, dark_off) = find_bucket_and_offset(clip_idx);
    let (light_b, light_off) = find_bucket_and_offset(light_rank);

    // Exact IEEE-754 tie break: collect ONLY the pixels in the single target bucket (~0.01% of image)
    // and stable-sort by exact `r*0.30 + g*0.59 + b*0.11`, guaranteeing 0-bit identity with full sort.
    let mut dark_bucket: Vec<(f64, u8, u8, u8)> = Vec::new();
    let mut light_bucket: Vec<(f64, u8, u8, u8)> = Vec::new();
    for px in src.chunks_exact(4) {
        let (r, g, b) = (px[0], px[1], px[2]);
        let lum_i = (r as usize) * 30 + (g as usize) * 59 + (b as usize) * 11;
        if lum_i == dark_b {
            let lum = r as f64 * 0.30 + g as f64 * 0.59 + b as f64 * 0.11;
            dark_bucket.push((lum, r, g, b));
        }
        if lum_i == light_b && light_b != dark_b {
            let lum = r as f64 * 0.30 + g as f64 * 0.59 + b as f64 * 0.11;
            light_bucket.push((lum, r, g, b));
        }
    }
    dark_bucket.sort_by(|a, b| a.0.total_cmp(&b.0));
    let d_el = dark_bucket[dark_off.min(dark_bucket.len().saturating_sub(1))];
    let dark = (d_el.1, d_el.2, d_el.3);
    let light = if light_b == dark_b {
        let l_el = dark_bucket[light_off.min(dark_bucket.len().saturating_sub(1))];
        (l_el.1, l_el.2, l_el.3)
    } else {
        light_bucket.sort_by(|a, b| a.0.total_cmp(&b.0));
        let l_el = light_bucket[light_off.min(light_bucket.len().saturating_sub(1))];
        (l_el.1, l_el.2, l_el.3)
    };

    let upper_clip = |h_arr: &[usize; 256]| -> f64 {
        let mut acc = 0usize;
        for v in (0..=255usize).rev() {
            acc += h_arr[v];
            if acc > clip_idx {
                return v as f64;
            }
        }
        255.0
    };
    let cmax = [
        upper_clip(&hist[0]),
        upper_clip(&hist[1]),
        upper_clip(&hist[2]),
    ];
    let ib = [dark.0 as f64, dark.1 as f64, dark.2 as f64];
    let lt = [light.0 as f64, light.1 as f64, light.2 as f64];
    let mut scale = 1.0f64;
    for c in 0..3 {
        let span_c = (cmax[c] - ib[c]).max(1.0);
        let span_l = (lt[c] - ib[c]).max(1.0);
        scale = scale.min(span_l / span_c);
    }
    let mut iw = [0.0f64; 3];
    let mut iw_int = [0.0f64; 3];
    for c in 0..3 {
        let raw_w = (ib[c] + (lt[c] - ib[c]).max(1.0) / scale.max(1e-6)).max(ib[c] + 1.0);
        iw[c] = raw_w;
        iw_int[c] = (raw_w + 0.5).floor().max(ib[c] + 1.0);
    }

    // Precompute exact 256-entry stretch LUTs + parallel neutral midtone accumulation
    let mut stretch_lut = [[0.0f64; 256]; 3];
    for c in 0..3 {
        let denom = iw[c] - ib[c];
        for (v, slot) in stretch_lut[c].iter_mut().enumerate() {
            *slot = ((v as f64 - ib[c]) / denom).clamp(0.0, 1.0);
        }
    }
    let (sum_r, sum_g, sum_b, mid_count) = src
        .par_chunks(16_384 * 4)
        .map(|chunk| {
            let (mut sr_s, mut sg_s, mut sb_s) = (0.0f64, 0.0f64, 0.0f64);
            let mut cnt = 0usize;
            for px in chunk.chunks_exact(4) {
                let sr = stretch_lut[0][px[0] as usize];
                let sg = stretch_lut[1][px[1] as usize];
                let sb = stretch_lut[2][px[2] as usize];
                let mx = sr.max(sg).max(sb);
                let mn = sr.min(sg).min(sb);
                let mean = (sr + sg + sb) / 3.0;
                if (mx - mn) <= 0.40 && (0.20..=0.80).contains(&mean) {
                    sr_s += sr;
                    sg_s += sg;
                    sb_s += sb;
                    cnt += 1;
                }
            }
            (sr_s, sg_s, sb_s, cnt)
        })
        .reduce(
            || (0.0, 0.0, 0.0, 0usize),
            |a, b| (a.0 + b.0, a.1 + b.1, a.2 + b.2, a.3 + b.3),
        );
    let mut gamma = [1.0f64; 3];
    if mid_count > 0 {
        let av = [
            sum_r / mid_count as f64,
            sum_g / mid_count as f64,
            sum_b / mid_count as f64,
        ];
        let tgt = (av[0] + av[1] + av[2]) / 3.0;
        if tgt > 0.01 && tgt < 0.99 {
            for c in 0..3 {
                if av[c] > 0.01 && av[c] < 0.99 {
                    let raw_g = (av[c].ln() / tgt.ln()).clamp(0.1, 9.99);
                    gamma[c] = (raw_g * 100.0 + 0.5).floor() / 100.0;
                }
            }
        }
    }

    let mut luts = [[0u8; 256]; 3];
    for c in 0..3 {
        let inv_g = 1.0 / gamma[c];
        let denom = (iw_int[c] - ib[c]).max(1.0);
        for (v, slot) in luts[c].iter_mut().enumerate() {
            let u = ((v as f64 - ib[c]) / denom).clamp(0.0, 1.0);
            let stretched8 = (u * 255.0 + 0.5).floor().clamp(0.0, 255.0) as i32;
            let mapped = if stretched8 <= 0 {
                0.0
            } else {
                (stretched8 as f64 / 255.0).powf(inv_g)
            };
            *slot = clamp_u8((mapped * 255.0 + 0.5).floor() as i32);
        }
    }
    let stride = w * 4;
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(stride)
        .zip(src.par_chunks_exact(stride))
        .for_each(|(drow, srow)| {
            for (dp, sp) in drow.chunks_exact_mut(4).zip(srow.chunks_exact(4)) {
                dp[0] = luts[0][sp[0] as usize];
                dp[1] = luts[1][sp[1] as usize];
                dp[2] = luts[2][sp[2] as usize];
                dp[3] = sp[3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

/// Photoshop 27.2.0 calibrated Auto Tone (`Image > Auto Tone`):
/// per-channel 0.1% shadow/highlight clip stretched linearly to `[0, 255]`.
pub fn auto_tone_calibrated(surface: &Surface, clip_percent: f64) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let n = w * h;
    if n == 0 {
        return surface.clone();
    }
    let u8_in = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let src = u8_in.bytes();
    let mut hist = [[0usize; 256]; 3];
    for px in src.chunks_exact(4) {
        hist[0][px[0] as usize] += 1;
        hist[1][px[1] as usize] += 1;
        hist[2][px[2] as usize] += 1;
    }
    let clip_count = ((n as f64) * clip_percent).floor() as usize;
    let find_lo = |h_arr: &[usize; 256]| -> u8 {
        let mut acc = 0usize;
        for (v, &c) in h_arr.iter().enumerate() {
            acc += c;
            if acc > clip_count {
                return v as u8;
            }
        }
        0
    };
    let find_hi = |h_arr: &[usize; 256]| -> u8 {
        let mut acc = 0usize;
        for v in (0..256).rev() {
            acc += h_arr[v];
            if acc > clip_count {
                return v as u8;
            }
        }
        255
    };
    let params = crate::adjustments::LevelsParams {
        rgb: crate::adjustments::LevelsChannel::default(),
        red: crate::adjustments::LevelsChannel {
            input_black: find_lo(&hist[0]),
            input_white: find_hi(&hist[0]).max(find_lo(&hist[0]).saturating_add(1)),
            ..Default::default()
        },
        green: crate::adjustments::LevelsChannel {
            input_black: find_lo(&hist[1]),
            input_white: find_hi(&hist[1]).max(find_lo(&hist[1]).saturating_add(1)),
            ..Default::default()
        },
        blue: crate::adjustments::LevelsChannel {
            input_black: find_lo(&hist[2]),
            input_white: find_hi(&hist[2]).max(find_lo(&hist[2]).saturating_add(1)),
            ..Default::default()
        },
    };
    crate::adjustments::levels(surface, params)
}

/// Photoshop 27.2.0 calibrated Auto Contrast (`Image > Auto Contrast`):
/// composite RGB 0.1% shadow/highlight clip stretched uniformly across R, G, B.
pub fn auto_contrast_calibrated(surface: &Surface, clip_percent: f64) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let n = w * h;
    if n == 0 {
        return surface.clone();
    }
    let u8_in = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let src = u8_in.bytes();
    let mut hist = [[0usize; 256]; 3];
    for px in src.chunks_exact(4) {
        hist[0][px[0] as usize] += 1;
        hist[1][px[1] as usize] += 1;
        hist[2][px[2] as usize] += 1;
    }
    let clip_count = ((n as f64) * clip_percent).floor() as usize;
    let find_lo = |h_arr: &[usize; 256]| -> u8 {
        let mut acc = 0usize;
        for (v, &c) in h_arr.iter().enumerate() {
            acc += c;
            if acc > clip_count {
                return v as u8;
            }
        }
        0
    };
    let find_hi = |h_arr: &[usize; 256]| -> u8 {
        let mut acc = 0usize;
        for v in (0..256).rev() {
            acc += h_arr[v];
            if acc > clip_count {
                return v as u8;
            }
        }
        255
    };
    let lo = find_lo(&hist[0])
        .min(find_lo(&hist[1]))
        .min(find_lo(&hist[2]));
    let hi = find_hi(&hist[0])
        .max(find_hi(&hist[1]))
        .max(find_hi(&hist[2]))
        .max(lo.saturating_add(1));
    let params = crate::adjustments::LevelsParams {
        rgb: crate::adjustments::LevelsChannel {
            input_black: lo,
            input_white: hi,
            ..Default::default()
        },
        ..Default::default()
    };
    crate::adjustments::levels(surface, params)
}
