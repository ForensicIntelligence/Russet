//! Photoshop 2026 (27.2.0)-calibrated `lfx2` Layer Styles engine (all 10 styles, RGB8 & RGB16)
//! ported bit-for-bit from Photato Build 1089's `PhotoshopCalibratedLayerStyles.swift`.
//!
//! Uses Photoshop's exact `lsBox2Raw` (`H(r0,r1)->H(r1,r0)->V(r0,r1)->V(r1,r0)`), RGB16
//! `lsBox2Alt15` / `lsBox2MixedRaw15`, 2-pass Chamfer-256 & Chamfer-16 distance transforms,
//! 15-bit `4,097`-entry gradient LUTs, and 8-bit quantized bevel lighting.

#![allow(clippy::needless_range_loop)]

use rayon::prelude::*;
pub use russet_core::{
    BevelEmbossStyle, BevelStyle, BevelTechnique, ColorOverlayStyle, DropShadowStyle,
    GradientOverlayKind, GradientOverlayStyle, InnerGlowStyle, InnerShadowStyle, LayerStyleSpec,
    OuterGlowStyle, PatternOverlayStyle, SatinStyle, StrokePosition, StrokeStyle,
};
use russet_core::{BlendMode, ColorEncoding, PixelDepth, Surface};

use crate::blend::blend_integer_rgb;
use crate::gradients::ps_atan2_index_4096;

#[inline]
fn ls_div255(x: i32) -> i32 {
    (x + 127) / 255
}

#[inline]
fn ls_u8(f: f32) -> i32 {
    ((f as f64 * 255.0 + 0.5 + 1e-5).floor() as i32).clamp(0, 255)
}

#[inline]
fn ls_u8_to_15(v8: i32) -> i32 {
    (v8 * 32_768 + 127) / 255
}

#[inline]
fn ls_u16_to_15(v16: i32) -> i32 {
    (v16 * 32_768 + 32_767) / 65_535
}

#[inline]
fn ls_15_to_16(v15: i32) -> u16 {
    (((v15 * 65_535 + 16_383) / 32_768).clamp(0, 65_535)) as u16
}

#[inline]
fn ls_mul15(a: i32, b: i32) -> i32 {
    (a * b + 16_384) >> 15
}

#[inline]
fn ls_lerp15(b: i32, s: i32, a: i32) -> i32 {
    (b * (32_768 - a) + s * a + 16_384) >> 15
}

#[inline]
fn round_shift(v: f64) -> isize {
    if v >= 0.0 {
        (v + 0.5 + 1e-9).floor() as isize
    } else {
        -(((-v) + 0.5 + 1e-9).floor() as isize)
    }
}

#[inline]
fn ls_cov_from_chamfer(radius: i32, dist: i32) -> i32 {
    let raw = ((radius + 1) * 256 - dist).clamp(0, 256);
    (raw * 255 + 128) >> 8
}

#[inline]
fn ls_cov_from_chamfer256(radius256: i32, dist: i32) -> i32 {
    let raw = (radius256 - dist).clamp(0, 256);
    (raw * 255 + 128) >> 8
}

#[inline]
fn ls_blend_rgb8(mode: BlendMode, b: (i32, i32, i32), s: (i32, i32, i32)) -> (i32, i32, i32) {
    if mode == BlendMode::Normal {
        s
    } else {
        blend_integer_rgb(mode, b, s, 255)
    }
}

#[inline]
fn ls_blend_rgb15(mode: BlendMode, b: (i32, i32, i32), s: (i32, i32, i32)) -> (i32, i32, i32) {
    if mode == BlendMode::Normal {
        s
    } else {
        blend_integer_rgb(mode, b, s, 32_768)
    }
}

/// 2-pass Chamfer-16 Euclidean distance transform (`d1 = 65536, d2 = 92682, d5 = 146543`).
pub fn chamfer_16(seed_is_zero: &[bool], w: usize, h: usize) -> Vec<i32> {
    let inf: i32 = 1 << 28;
    let mut d = vec![inf; w * h];
    for (i, &z) in seed_is_zero.iter().enumerate() {
        if z {
            d[i] = 0;
        }
    }
    const D1: i32 = 65_536;
    const D2: i32 = 92_682;
    const D5: i32 = 146_543;
    const FWD: [(isize, isize, i32); 8] = [
        (-1, 0, D1),
        (0, -1, D1),
        (-1, -1, D2),
        (1, -1, D2),
        (-2, -1, D5),
        (2, -1, D5),
        (-1, -2, D5),
        (1, -2, D5),
    ];
    const BWD: [(isize, isize, i32); 8] = [
        (1, 0, D1),
        (0, 1, D1),
        (1, 1, D2),
        (-1, 1, D2),
        (2, 1, D5),
        (-2, 1, D5),
        (1, 2, D5),
        (-1, 2, D5),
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

fn ls_box_pass_h(input: &[i64], w: usize, h: usize, rl: usize, rr: usize) -> Vec<i64> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let mut dst = vec![0i64; w * h];
    dst.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, drow)| {
            let srow = &input[y * w..(y + 1) * w];
            let mut s = 0i64;
            let init_hi = (w - 1).min(rr);
            for &v in &srow[..=init_hi] {
                s += v;
            }
            drow[0] = s;
            for x in 1..w {
                if x > rl {
                    s -= srow[x - 1 - rl];
                }
                if x + rr < w {
                    s += srow[x + rr];
                }
                drow[x] = s;
            }
        });
    dst
}

fn ls_box_pass_v(input: &[i64], w: usize, h: usize, rt: usize, rb: usize) -> Vec<i64> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let mut dst = vec![0i64; w * h];
    for x in 0..w {
        let mut s = 0i64;
        let init_hi = (h - 1).min(rb);
        for ny in 0..=init_hi {
            s += input[ny * w + x];
        }
        dst[x] = s;
        for y in 1..h {
            if y > rt {
                s -= input[(y - 1 - rt) * w + x];
            }
            if y + rb < h {
                s += input[(y + rb) * w + x];
            }
            dst[y * w + x] = s;
        }
    }
    dst
}

fn ls_box2_raw(src: &[i32], w: usize, h: usize, size: usize) -> (Vec<i64>, i64) {
    let cur: Vec<i64> = src.iter().map(|&v| v as i64).collect();
    if size <= 1 {
        return (cur, 1);
    }
    let r0 = (size - 1) / 2;
    let r1 = size / 2;
    let cur = ls_box_pass_h(&cur, w, h, r0, r1);
    let cur = ls_box_pass_h(&cur, w, h, r1, r0);
    let cur = ls_box_pass_v(&cur, w, h, r0, r1);
    let cur = ls_box_pass_v(&cur, w, h, r1, r0);
    let d2 = (size as i64) * (size as i64);
    (cur, d2 * d2)
}

fn ls_box2_mixed_raw15(src: &[i32], w: usize, h: usize, size: usize) -> (Vec<i64>, i64) {
    let cur: Vec<i64> = src.iter().map(|&v| v as i64).collect();
    if size <= 1 {
        return (cur, 1);
    }
    let r0 = (size - 1) / 2;
    let r1 = size / 2;
    let s64 = size as i64;
    let b_h = s64 / 2;
    let mut h1 = ls_box_pass_h(&cur, w, h, r0, r1);
    for v in &mut h1 {
        *v = (*v + b_h) / s64;
    }
    let h2 = ls_box_pass_h(&h1, w, h, r1, r0);
    let mut v1 = ls_box_pass_v(&h2, w, h, r0, r1);
    for v in &mut v1 {
        *v /= s64;
    }
    let v2 = ls_box_pass_v(&v1, w, h, r1, r0);
    (v2, s64 * s64)
}

fn ls_box2_alt15(src: &[i32], w: usize, h: usize, size: usize) -> Vec<i32> {
    if size <= 1 {
        return src.to_vec();
    }
    let r0 = (size - 1) / 2;
    let r1 = size / 2;
    let s64 = size as i64;
    let b_hi = s64 / 2;
    let b_lo = (s64 / 2 - 1).max(0);
    let mut cur: Vec<i64> = src.iter().map(|&v| v as i64).collect();
    cur = ls_box_pass_h(&cur, w, h, r0, r1);
    for v in &mut cur {
        *v = (*v + b_hi) / s64;
    }
    cur = ls_box_pass_v(&cur, w, h, r0, r1);
    for v in &mut cur {
        *v = (*v + b_hi) / s64;
    }
    cur = ls_box_pass_h(&cur, w, h, r1, r0);
    for v in &mut cur {
        *v = (*v + b_lo) / s64;
    }
    cur = ls_box_pass_v(&cur, w, h, r1, r0);
    cur.into_iter().map(|v| ((v + b_lo) / s64) as i32).collect()
}

fn ls_eval_hermite(u: f64, a: f64, b: f64, ta: f64, tb: f64, sm: f64, max_val: i32) -> i32 {
    let u2 = u * u;
    let u3 = u2 * u;
    let linear = a + (b - a) * u;
    let cubic = (2.0 * u3 - 3.0 * u2 + 1.0) * a
        + (u3 - 2.0 * u2 + u) * ta
        + (-2.0 * u3 + 3.0 * u2) * b
        + (u3 - u2) * tb;
    let v = linear * (1.0 - sm) + cubic * sm;
    let clamped = v.clamp(a.min(b), a.max(b));
    ((clamped + 0.5).floor() as i32).clamp(0, max_val)
}

fn ls_build_gradient_lut8(stops_in: &[(f64, [u8; 4])]) -> Vec<(i32, i32, i32, i32)> {
    let mut c_stops: Vec<(f64, f64, f64, f64, f64)> = stops_in
        .iter()
        .map(|&(p, c)| (p, c[0] as f64, c[1] as f64, c[2] as f64, c[3] as f64))
        .collect();
    c_stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let sm = 1.0;
    let mut lut = vec![(0, 0, 0, 255); 4097];
    if c_stops.is_empty() {
        return lut;
    }
    for (i, slot) in lut.iter_mut().enumerate() {
        let t = i as f64 / 4096.0;
        let (r, g, b, a) = if t <= c_stops[0].0 {
            let s = c_stops[0];
            (
                (s.1 + 0.5).floor() as i32,
                (s.2 + 0.5).floor() as i32,
                (s.3 + 0.5).floor() as i32,
                (s.4 + 0.5).floor() as i32,
            )
        } else if t >= c_stops[c_stops.len() - 1].0 {
            let s = c_stops[c_stops.len() - 1];
            (
                (s.1 + 0.5).floor() as i32,
                (s.2 + 0.5).floor() as i32,
                (s.3 + 0.5).floor() as i32,
                (s.4 + 0.5).floor() as i32,
            )
        } else {
            let mut end = 1;
            while end < c_stops.len() && c_stops[end].0 < t {
                end += 1;
            }
            let ia = end - 1;
            let ib = end;
            let sa = c_stops[ia];
            let sb = c_stops[ib];
            let u = (t - sa.0) / (sb.0 - sa.0).max(1e-9);
            let prev = c_stops[ia.saturating_sub(1)];
            let next = c_stops[(ib + 1).min(c_stops.len() - 1)];
            (
                ls_eval_hermite(
                    u,
                    sa.1,
                    sb.1,
                    (sb.1 - prev.1) * 0.5,
                    (next.1 - sa.1) * 0.5,
                    sm,
                    255,
                ),
                ls_eval_hermite(
                    u,
                    sa.2,
                    sb.2,
                    (sb.2 - prev.2) * 0.5,
                    (next.2 - sa.2) * 0.5,
                    sm,
                    255,
                ),
                ls_eval_hermite(
                    u,
                    sa.3,
                    sb.3,
                    (sb.3 - prev.3) * 0.5,
                    (next.3 - sa.3) * 0.5,
                    sm,
                    255,
                ),
                ls_eval_hermite(
                    u,
                    sa.4,
                    sb.4,
                    (sb.4 - prev.4) * 0.5,
                    (next.4 - sa.4) * 0.5,
                    sm,
                    255,
                ),
            )
        };
        *slot = (r, g, b, a);
    }
    lut
}

fn ls_build_gradient_lut15(stops_in: &[(f64, [u8; 4])]) -> Vec<(i32, i32, i32, i32)> {
    struct Stop15 {
        pos: i32,
        vals: [f64; 3],
        a_pos: f64,
        a_val: f64,
    }
    let mut sorted = stops_in.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let stops: Vec<Stop15> = sorted
        .iter()
        .map(|&(p, c)| {
            let conv = |u: u8| {
                let n = ((u as f64 / 255.0) * 32_768.0).round() as i32;
                let center = ((n + 63) / 128) * 128;
                (256 * n - center) as f64
            };
            Stop15 {
                pos: (p * 4096.0).round() as i32,
                vals: [conv(c[0]), conv(c[1]), conv(c[2])],
                a_pos: p,
                a_val: (c[3] as f64 / 255.0) * 32_768.0,
            }
        })
        .collect();
    let mut lut = vec![(0, 0, 0, 32_768); 4097];
    if stops.is_empty() {
        return lut;
    }
    let mut end = 0usize;
    for (i, slot) in lut.iter_mut().enumerate() {
        let ii = i as i32;
        while end < stops.len() && stops[end].pos <= ii {
            end += 1;
        }
        let values = if end == 0 {
            stops[0].vals
        } else if end == stops.len() || stops[end - 1].pos == ii {
            stops[end - 1].vals
        } else {
            let a_idx = end - 1;
            let b_idx = end;
            let span = stops[b_idx].pos - stops[a_idx].pos;
            let offset = ii - stops[a_idx].pos;
            let midpoint = (span * 50 + 50) / 100;
            let u = if offset <= midpoint {
                offset as f64 * (0.5 / midpoint as f64)
            } else {
                0.5 + (offset - midpoint) as f64 / (span - midpoint) as f64 * 0.5
            };
            let u2 = u * u;
            let u3 = u2 * u;
            let prev = stops[a_idx.saturating_sub(1)].vals;
            let next = stops[(b_idx + 1).min(stops.len() - 1)].vals;
            let mut out = [0.0; 3];
            for c in 0..3 {
                let x = stops[a_idx].vals[c];
                let y = stops[b_idx].vals[c];
                let ta = (y - prev[c]) * 0.5;
                let tb = (next[c] - x) * 0.5;
                let cubic = (2.0 * u3 - 3.0 * u2 + 1.0) * x
                    + (u3 - 2.0 * u2 + u) * ta
                    + (-2.0 * u3 + 3.0 * u2) * y
                    + (u3 - u2) * tb;
                out[c] = cubic.clamp(x.min(y), x.max(y));
            }
            out
        };
        let to15 = |value: f64| -> i32 {
            let bucket = (value / 32_640.0).floor();
            (((value + 128.0 * bucket + 128.0) / 256.0).floor() as i32).clamp(0, 32_768)
        };
        let t = i as f64 / 4096.0;
        let a = if t <= stops[0].a_pos {
            (stops[0].a_val + 0.5).floor() as i32
        } else if t >= stops[stops.len() - 1].a_pos {
            (stops[stops.len() - 1].a_val + 0.5).floor() as i32
        } else {
            let mut oe = 1;
            while oe < stops.len() && stops[oe].a_pos < t {
                oe += 1;
            }
            let ia = oe - 1;
            let ib = oe;
            let u = (t - stops[ia].a_pos) / (stops[ib].a_pos - stops[ia].a_pos).max(1e-9);
            let prev_a = stops[ia.saturating_sub(1)].a_val;
            let next_a = stops[(ib + 1).min(stops.len() - 1)].a_val;
            ls_eval_hermite(
                u,
                stops[ia].a_val,
                stops[ib].a_val,
                (stops[ib].a_val - prev_a) * 0.5,
                (next_a - stops[ia].a_val) * 0.5,
                1.0,
                32_768,
            )
        };
        *slot = (to15(values[0]), to15(values[1]), to15(values[2]), a);
    }
    lut
}

fn ls_sample_gradient_idx(
    x: usize,
    y: usize,
    go: &GradientOverlayStyle,
    min_x: isize,
    min_y: isize,
    max_x: isize,
    max_y: isize,
) -> usize {
    let cx = (min_x + max_x) as f64 * 0.5;
    let cy = (min_y + max_y) as f64 * 0.5;
    let bw = (max_x - min_x) as f64;
    let bh = (max_y - min_y) as f64;
    let sc = (go.scale_percent / 100.0).max(0.001);
    let rad = go.angle_degrees.to_radians();
    let dx = rad.cos();
    let dy = -rad.sin();
    let half_proj = (0.5 * (bw * dx.abs() + bh * dy.abs()) * sc).max(1e-6);
    let radius = (0.5 * bw.min(bh) * sc).max(1e-6);
    let px = x as f64 - cx;
    let py = y as f64 - cy;
    let mut t = match go.style {
        GradientOverlayKind::Linear => 0.5 + (px * dx + py * dy) / (2.0 * half_proj),
        GradientOverlayKind::Radial => px.hypot(py) / radius,
        GradientOverlayKind::Angle => {
            let ang_idx = (go.angle_degrees / 360.0 * 4096.0 + 0.5).floor() as i32;
            let a = ps_atan2_index_4096(-py, px);
            let mut idx = (ang_idx - a).rem_euclid(4096);
            if go.reverse {
                idx = 4096 - idx;
            }
            return idx.clamp(0, 4096) as usize;
        }
        GradientOverlayKind::Reflected => (px * dx + py * dy).abs() / half_proj,
        GradientOverlayKind::Diamond => {
            let ax = (px * dx + py * dy).abs();
            let ay = (-px * dy + py * dx).abs();
            (ax + ay) / radius
        }
    };
    t = t.clamp(0.0, 1.0);
    if go.reverse {
        t = 1.0 - t;
    }
    let idx = if go.style == GradientOverlayKind::Radial {
        (t * 4096.0).floor() as i32
    } else {
        (t * 4096.0 + 0.5).floor() as i32
    };
    idx.clamp(0, 4096) as usize
}

/// Porter-Duff source-over RGB8 compositing onto `(br, bg, bb, ba)` with source `(sr, sg, sb)` and coverage `a` (`0..=255`).
/// When `ba == 255` (opaque backdrop), executes the exact Photoshop integer path with 0-bit regression.
/// When `ba < 255` (e.g. transparent backdrop when Background layer is hidden), computes true alpha-weighted RGB and updates `ba`.
#[inline]
#[allow(clippy::too_many_arguments)]
fn ls_composite_over_rgb8(
    br: i32,
    bg: i32,
    bb: i32,
    ba: i32,
    sr: i32,
    sg: i32,
    sb: i32,
    a: i32,
    mode: BlendMode,
) -> (i32, i32, i32, i32) {
    if ba >= 255 {
        let bl = ls_blend_rgb8(mode, (br, bg, bb), (sr, sg, sb));
        if a >= 255 {
            return (bl.0, bl.1, bl.2, 255);
        }
        return (
            ls_div255(br * (255 - a) + bl.0 * a),
            ls_div255(bg * (255 - a) + bl.1 * a),
            ls_div255(bb * (255 - a) + bl.2 * a),
            255,
        );
    }
    if ba <= 0 {
        return (sr, sg, sb, a.clamp(0, 255));
    }
    let bl = ls_blend_rgb8(mode, (br, bg, bb), (sr, sg, sb));
    let out_a = (a + ls_div255(ba * (255 - a))).clamp(1, 255);
    let ba_inv_a = ls_div255(ba * (255 - a));
    let a_ba = ls_div255(a * ba);
    let a_inv_ba = ls_div255(a * (255 - ba));
    let r = ((br * ba_inv_a + bl.0 * a_ba + sr * a_inv_ba) + (out_a / 2)) / out_a;
    let g = ((bg * ba_inv_a + bl.1 * a_ba + sg * a_inv_ba) + (out_a / 2)) / out_a;
    let b = ((bb * ba_inv_a + bl.2 * a_ba + sb * a_inv_ba) + (out_a / 2)) / out_a;
    (r.clamp(0, 255), g.clamp(0, 255), b.clamp(0, 255), out_a)
}

/// Porter-Duff source-over 15-bit (`0..=32768`) compositing for RGB16 layer styles.
/// When `ba >= 32768` (opaque backdrop), executes the exact Photoshop 15-bit path with 0-bit regression.
#[inline]
#[allow(clippy::too_many_arguments)]
fn ls_composite_over_rgb15(
    br: i32,
    bg: i32,
    bb: i32,
    ba: i32,
    sr: i32,
    sg: i32,
    sb: i32,
    a15: i32,
    mode: BlendMode,
) -> (i32, i32, i32, i32) {
    if ba >= 32_768 {
        let bl = ls_blend_rgb15(mode, (br, bg, bb), (sr, sg, sb));
        return (
            ls_lerp15(br, bl.0, a15),
            ls_lerp15(bg, bl.1, a15),
            ls_lerp15(bb, bl.2, a15),
            32_768,
        );
    }
    if ba <= 0 {
        return (sr, sg, sb, a15.clamp(0, 32_768));
    }
    let bl = ls_blend_rgb15(mode, (br, bg, bb), (sr, sg, sb));
    let ba_inv_a = ls_mul15(ba, 32_768 - a15);
    let out_a = (a15 + ba_inv_a).clamp(1, 32_768) as i64;
    let a_ba = ls_mul15(a15, ba) as i64;
    let a_inv_ba = ls_mul15(a15, 32_768 - ba) as i64;
    let ba_inv_a_64 = ba_inv_a as i64;
    let half = out_a / 2;
    let r = ((br as i64 * ba_inv_a_64 + bl.0 as i64 * a_ba + sr as i64 * a_inv_ba + half) / out_a)
        as i32;
    let g = ((bg as i64 * ba_inv_a_64 + bl.1 as i64 * a_ba + sg as i64 * a_inv_ba + half) / out_a)
        as i32;
    let b = ((bb as i64 * ba_inv_a_64 + bl.2 as i64 * a_ba + sb as i64 * a_inv_ba + half) / out_a)
        as i32;
    (
        r.clamp(0, 32_768),
        g.clamp(0, 32_768),
        b.clamp(0, 32_768),
        out_a as i32,
    )
}

#[allow(clippy::too_many_arguments)]
fn ls_composite_solid(
    canvas: &mut [i32],
    mut canvas_a: Option<&mut [i32]>,
    count: usize,
    col: (i32, i32, i32),
    cov: &[i32],
    op_byte: i32,
    mode: BlendMode,
    clip_mask: Option<&[i32]>,
) {
    for i in 0..count {
        let mut c = cov[i];
        if let Some(cm) = clip_mask {
            c = ls_div255(c * cm[i]);
        }
        if c == 0 {
            continue;
        }
        let a = ls_div255(c * op_byte);
        if a == 0 {
            continue;
        }
        let base = i * 3;
        let (br, bg, bb) = (canvas[base], canvas[base + 1], canvas[base + 2]);
        if let Some(ca) = canvas_a.as_deref_mut() {
            let (nr, ng, nb, na) =
                ls_composite_over_rgb8(br, bg, bb, ca[i], col.0, col.1, col.2, a, mode);
            canvas[base] = nr;
            canvas[base + 1] = ng;
            canvas[base + 2] = nb;
            ca[i] = na;
        } else {
            let bl = ls_blend_rgb8(mode, (br, bg, bb), col);
            canvas[base] = ls_div255(br * (255 - a) + bl.0 * a);
            canvas[base + 1] = ls_div255(bg * (255 - a) + bl.1 * a);
            canvas[base + 2] = ls_div255(bb * (255 - a) + bl.2 * a);
        }
    }
}

fn ls_apply_bevel_emboss(
    canvas: &mut [i32],
    w: usize,
    h: usize,
    mask: &[i32],
    spec: &LayerStyleSpec,
    be: &BevelEmbossStyle,
) {
    let size = (be.size + 0.5).floor().max(1.0) as usize;
    let is_emboss = matches!(be.style, BevelStyle::Emboss | BevelStyle::PillowEmboss);
    let is_pillow = be.style == BevelStyle::PillowEmboss;
    let w_eff = if is_emboss { size.div_ceil(2) } else { size };
    let count = w * h;
    let mut h_field = vec![0.0f64; count];
    let base_slope_scale: f64 = if be.technique == BevelTechnique::Smooth {
        let (raw, denom) = ls_box2_raw(mask, w, h, w_eff);
        let inv_den = 1.0 / (denom as f64 * 255.0);
        for i in 0..count {
            h_field[i] = raw[i] as f64 * inv_den;
        }
        w_eff as f64
    } else {
        let is_soft = be.technique == BevelTechnique::ChiselSoft;
        let out_seeds: Vec<bool> = mask.iter().map(|&m| m < 128).collect();
        let in_seeds: Vec<bool> = mask.iter().map(|&m| m >= 128).collect();
        let din16 = chamfer_16(&out_seeds, w, h);
        let dout16 = chamfer_16(&in_seeds, w, h);
        let cap = (size + 1) as f64;
        if be.style == BevelStyle::OuterBevel {
            for i in 0..count {
                h_field[i] = if mask[i] >= 128 {
                    cap + din16[i] as f64 / 65_536.0 - 1.0
                } else {
                    (cap - dout16[i] as f64 / 65_536.0).max(0.0)
                };
            }
        } else {
            let soft_offset = if is_soft { 256.0 / 255.0 } else { 0.0 };
            for i in 0..count {
                if mask[i] >= 128 {
                    let d = din16[i] as f64 / 65_536.0;
                    h_field[i] = d.min(cap) + soft_offset;
                } else {
                    h_field[i] = 1.0 - dout16[i] as f64 / 65_536.0;
                }
            }
        }
        size as f64 / 12.0
    };

    let angle_deg = if be.use_global_light {
        spec.global_light_angle
    } else {
        be.angle_degrees
    };
    let alt_deg = if be.use_global_light {
        spec.global_light_altitude
    } else {
        be.altitude_degrees
    };
    let ang = angle_deg.to_radians();
    let alt = alt_deg.to_radians();
    let lx = ang.cos() * alt.cos();
    let ly = -ang.sin() * alt.cos();
    let lz = alt.sin();
    let lx_q = (lx * 255.0).round();
    let ly_q = (ly * 255.0).round();
    let lz_q = (lz * 256.0).round().clamp(0.0, 255.0);
    let depth_mag = base_slope_scale * (be.depth_percent / 100.0);
    let dir_sign = if be.direction_up { 1.0 } else { -1.0 };
    let hi_col = (
        be.highlight_color[0] as i32,
        be.highlight_color[1] as i32,
        be.highlight_color[2] as i32,
    );
    let sh_col = (
        be.shadow_color[0] as i32,
        be.shadow_color[1] as i32,
        be.shadow_color[2] as i32,
    );
    let hi_op = ls_u8(be.highlight_opacity);
    let sh_op = ls_u8(be.shadow_opacity);

    for y in 0..h {
        let ym = y as isize - 1;
        let yp = y as isize + 1;
        for x in 0..w {
            let i = y * w + x;
            let inside = mask[i] >= 128;
            if be.style == BevelStyle::InnerBevel && !inside {
                continue;
            }
            if be.style == BevelStyle::OuterBevel && inside {
                continue;
            }
            let xm = x as isize - 1;
            let xp = x as isize + 1;
            let at = |nx: isize, ny: isize| -> f64 {
                if nx >= 0 && nx < w as isize && ny >= 0 && ny < h as isize {
                    h_field[ny as usize * w + nx as usize]
                } else {
                    0.0
                }
            };
            let h_tl = at(xm, ym);
            let h_tc = at(x as isize, ym);
            let h_tr = at(xp, ym);
            let h_ml = at(xm, y as isize);
            let h_mr = at(xp, y as isize);
            let h_bl = at(xm, yp);
            let h_bc = at(x as isize, yp);
            let h_br = at(xp, yp);
            let gx = ((h_tr + h_mr + h_br) - (h_tl + h_ml + h_bl)) / 6.0;
            let gy = ((h_bl + h_bc + h_br) - (h_tl + h_tc + h_tr)) / 6.0;
            if gx.abs() < 1e-12 && gy.abs() < 1e-12 {
                continue;
            }
            let sign = if is_pillow && !inside {
                -dir_sign
            } else {
                dir_sign
            };
            let depth_scale = depth_mag * sign;
            let nx = -gx * depth_scale;
            let ny = -gy * depth_scale;
            let inv_n = 1.0 / (nx * nx + ny * ny + 1.0).sqrt();
            let dot_raw = ((nx * lx_q + ny * ly_q + lz_q) * inv_n).max(0.0);
            let dot = (dot_raw * 64.0).floor() / 64.0;
            let base = i * 3;
            let (br, bg, bb) = (canvas[base], canvas[base + 1], canvas[base + 2]);
            if dot > lz_q && hi_op > 0 {
                let t = (dot - lz_q) / (255.0 - lz_q).max(1e-6);
                let cov = ((t * 255.0 + 0.5).floor() as i32).clamp(0, 255);
                let a = ls_div255(cov * hi_op);
                if a > 0 {
                    let bl = ls_blend_rgb8(be.highlight_mode, (br, bg, bb), hi_col);
                    canvas[base] = ls_div255(br * (255 - a) + bl.0 * a);
                    canvas[base + 1] = ls_div255(bg * (255 - a) + bl.1 * a);
                    canvas[base + 2] = ls_div255(bb * (255 - a) + bl.2 * a);
                }
            } else if dot < lz_q && sh_op > 0 {
                let t = (lz_q - dot) / lz_q.max(1e-6);
                let cov = ((t * 255.0 + 0.5).floor() as i32).clamp(0, 255);
                let a = ls_div255(cov * sh_op);
                if a > 0 {
                    let bl = ls_blend_rgb8(be.shadow_mode, (br, bg, bb), sh_col);
                    canvas[base] = ls_div255(br * (255 - a) + bl.0 * a);
                    canvas[base + 1] = ls_div255(bg * (255 - a) + bl.1 * a);
                    canvas[base + 2] = ls_div255(bb * (255 - a) + bl.2 * a);
                }
            }
        }
    }
}

fn render_layer_style_rgb16(layer: &Surface, backdrop: &Surface, spec: &LayerStyleSpec) -> Surface {
    let w = backdrop.width() as usize;
    let h = backdrop.height() as usize;
    let count = w * h;
    let bg_u16 = if backdrop.depth() == PixelDepth::U16 {
        backdrop.clone()
    } else {
        backdrop.converted(PixelDepth::U16, ColorEncoding::SRgb)
    };
    let fg_u16 = if layer.depth() == PixelDepth::U16 {
        layer.clone()
    } else {
        layer.converted(PixelDepth::U16, ColorEncoding::SRgb)
    };
    let bg_s = bg_u16.u16_slice().unwrap();
    let fg_s = fg_u16.u16_slice().unwrap();

    let mut canvas = vec![0i32; count * 3];
    let mut canvas_a = vec![32_768i32; count];
    let mut fg = vec![0i32; count * 3];
    let mut mask15 = vec![0i32; count];
    let mut mask8 = vec![0i32; count];
    let mut min_x = w as isize;
    let mut min_y = h as isize;
    let mut max_x = 0isize;
    let mut max_y = 0isize;

    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let p4 = i * 4;
            let p3 = i * 3;
            canvas[p3] = ls_u16_to_15(bg_s[p4] as i32);
            canvas[p3 + 1] = ls_u16_to_15(bg_s[p4 + 1] as i32);
            canvas[p3 + 2] = ls_u16_to_15(bg_s[p4 + 2] as i32);
            canvas_a[i] = ls_u16_to_15(bg_s[p4 + 3] as i32);
            fg[p3] = ls_u16_to_15(fg_s[p4] as i32);
            fg[p3 + 1] = ls_u16_to_15(fg_s[p4 + 1] as i32);
            fg[p3 + 2] = ls_u16_to_15(fg_s[p4 + 2] as i32);
            let ma15 = ls_u16_to_15(fg_s[p4 + 3] as i32);
            mask15[i] = ma15;
            mask8[i] = ls_u8(fg_s[p4 + 3] as f32 / 65_535.0);
            if ma15 > 0 {
                min_x = min_x.min(x as isize);
                min_y = min_y.min(y as isize);
                max_x = max_x.max(x as isize + 1);
                max_y = max_y.max(y as isize + 1);
            }
        }
    }
    if max_x <= min_x || max_y <= min_y {
        min_x = 0;
        min_y = 0;
        max_x = w as isize;
        max_y = h as isize;
    }

    let mut dist_out_cache: Option<Vec<i32>> = None;
    let mut dist_in_cache: Option<Vec<i32>> = None;

    // 1. Behind-layer effects: Drop Shadow, Outer Glow
    if let Some(ds) = spec.drop_shadow.filter(|e| e.enabled && e.opacity > 0.0) {
        let angle_deg = if ds.use_global_light {
            spec.global_light_angle
        } else {
            ds.angle_degrees
        };
        let rad = angle_deg.to_radians();
        let dx = round_shift(-rad.cos() * ds.distance);
        let dy = round_shift(rad.sin() * ds.distance);
        let size = ds.size.max(0.0);
        let spread_px = (size * ds.spread_percent.clamp(0.0, 100.0) / 100.0).floor() as i32;
        let blur_size = (((size + 0.5).floor() as i32) - spread_px).max(0) as usize;
        let src_mask: Vec<i32> = if spread_px > 0 {
            let dout = dist_out_cache.get_or_insert_with(|| {
                let seeds: Vec<bool> = mask8.iter().map(|&m| m >= 128).collect();
                chamfer_256(&seeds, w, h)
            });
            dout.iter()
                .map(|&d| ls_u8_to_15(ls_cov_from_chamfer(spread_px, d)))
                .collect()
        } else {
            mask15.clone()
        };
        let mut shifted = vec![0i32; count];
        for y in 0..h {
            let sy = y as isize - dy;
            if sy < 0 || sy >= h as isize {
                continue;
            }
            for x in 0..w {
                let sx = x as isize - dx;
                if sx >= 0 && sx < w as isize {
                    shifted[y * w + x] = src_mask[sy as usize * w + sx as usize];
                }
            }
        }
        let blurred = ls_box2_alt15(&shifted, w, h, blur_size);
        let op15 = ls_u8_to_15(ls_u8(ds.opacity));
        let col = (
            ls_u8_to_15(ds.color[0] as i32),
            ls_u8_to_15(ds.color[1] as i32),
            ls_u8_to_15(ds.color[2] as i32),
        );
        for i in 0..count {
            let mut c15 = blurred[i];
            if ds.layer_knocks_out_shadow && mask15[i] > 0 {
                c15 = ls_mul15(c15, 32_768 - mask15[i]);
            }
            if c15 == 0 {
                continue;
            }
            let a15 = ls_mul15(c15, op15);
            if a15 == 0 {
                continue;
            }
            let base = i * 3;
            let (nr, ng, nb, na) = ls_composite_over_rgb15(
                canvas[base],
                canvas[base + 1],
                canvas[base + 2],
                canvas_a[i],
                col.0,
                col.1,
                col.2,
                a15,
                ds.blend_mode,
            );
            canvas[base] = nr;
            canvas[base + 1] = ng;
            canvas[base + 2] = nb;
            canvas_a[i] = na;
        }
    }

    if let Some(og) = spec.outer_glow.filter(|e| e.enabled && e.opacity > 0.0) {
        let size = og.size.max(0.0);
        let spread_px = (size * og.spread_percent.clamp(0.0, 100.0) / 100.0).floor() as i32;
        let blur_size = (((size + 0.5).floor() as i32) - spread_px).max(0) as usize;
        let range = og.range;
        let range_byte = ((range * 256.0 + 0.5).floor() as i64).max(1);
        let op15 = ls_u8_to_15(ls_u8(og.opacity));
        let col = (
            ls_u8_to_15(og.color[0] as i32),
            ls_u8_to_15(og.color[1] as i32),
            ls_u8_to_15(og.color[2] as i32),
        );
        if og.precise_technique {
            let seeds: Vec<bool> = mask8.iter().map(|&m| m >= 128).collect();
            let dout16 = chamfer_16(&seeds, w, h);
            let span16 = ((((size + 0.5).floor() as i32) + 1) * 65_536).max(65_536);
            let r_byte = if range < 1.0 { range_byte } else { 255 };
            let denom_d = 2.0 * r_byte as f64 * span16 as f64;
            for i in 0..count {
                if mask8[i] >= 128 || dout16[i] >= span16 {
                    continue;
                }
                let c8 = (((span16 - dout16[i]) as f64 * 255.0 * 255.0) / denom_d + 0.5)
                    .floor()
                    .min(255.0) as i32;
                let a15 = ls_mul15(ls_u8_to_15(c8), op15);
                if a15 == 0 {
                    continue;
                }
                let base = i * 3;
                let (nr, ng, nb, na) = ls_composite_over_rgb15(
                    canvas[base],
                    canvas[base + 1],
                    canvas[base + 2],
                    canvas_a[i],
                    col.0,
                    col.1,
                    col.2,
                    a15,
                    og.blend_mode,
                );
                canvas[base] = nr;
                canvas[base + 1] = ng;
                canvas[base + 2] = nb;
                canvas_a[i] = na;
            }
        } else {
            let src_mask: Vec<i32> = if spread_px > 0 {
                let dout = dist_out_cache.get_or_insert_with(|| {
                    let seeds: Vec<bool> = mask8.iter().map(|&m| m >= 128).collect();
                    chamfer_256(&seeds, w, h)
                });
                dout.iter()
                    .map(|&d| ls_u8_to_15(ls_cov_from_chamfer(spread_px, d)))
                    .collect()
            } else {
                mask15.clone()
            };
            let (raw, denom) = ls_box2_mixed_raw15(&src_mask, w, h, blur_size);
            let r_den = denom * range_byte;
            for i in 0..count {
                if mask15[i] >= 32_768 {
                    continue;
                }
                let r_val = raw[i];
                if r_val == 0 {
                    continue;
                }
                let v = ((r_val * 255) / r_den) as i32;
                if v < 64 {
                    continue;
                }
                let c15 = v.min(32_768);
                let a15 = ls_mul15(c15, op15);
                if a15 == 0 {
                    continue;
                }
                let base = i * 3;
                let (nr, ng, nb, na) = ls_composite_over_rgb15(
                    canvas[base],
                    canvas[base + 1],
                    canvas[base + 2],
                    canvas_a[i],
                    col.0,
                    col.1,
                    col.2,
                    a15,
                    og.blend_mode,
                );
                canvas[base] = nr;
                canvas[base + 1] = ng;
                canvas[base + 2] = nb;
                canvas_a[i] = na;
            }
        }
    }

    // 2. Layer fill & interior effects
    let fill_op15 = ls_u8_to_15(ls_u8(spec.fill_opacity));
    let layer_op15 = ls_u8_to_15(ls_u8(spec.layer_opacity));
    let mut target = if spec.blend_interior_as_group {
        fg.clone()
    } else {
        canvas.clone()
    };
    if !spec.blend_interior_as_group && fill_op15 > 0 && layer_op15 > 0 {
        let eff_fill15 = ls_mul15(fill_op15, layer_op15);
        for i in 0..count {
            let a15 = ls_mul15(mask15[i], eff_fill15);
            if a15 == 0 {
                continue;
            }
            let base = i * 3;
            let (nr, ng, nb, na) = ls_composite_over_rgb15(
                target[base],
                target[base + 1],
                target[base + 2],
                canvas_a[i],
                fg[base],
                fg[base + 1],
                fg[base + 2],
                a15,
                spec.layer_blend_mode,
            );
            target[base] = nr;
            target[base + 1] = ng;
            target[base + 2] = nb;
            canvas_a[i] = na;
        }
    }

    if let Some(go) = spec
        .gradient_overlay
        .as_ref()
        .filter(|e| e.enabled && e.opacity > 0.0 && !e.stops.is_empty())
    {
        let lut = ls_build_gradient_lut15(&go.stops);
        let op15 = ls_u8_to_15(ls_u8(go.opacity));
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let ma15 = mask15[i];
                if ma15 == 0 {
                    continue;
                }
                let idx = ls_sample_gradient_idx(x, y, go, min_x, min_y, max_x, max_y);
                let (gr, gg, gb, ga) = lut[idx];
                let a15 = ls_mul15(ls_mul15(ma15, ga), op15);
                if a15 == 0 {
                    continue;
                }
                let base = i * 3;
                let (br, bg, bb) = (target[base], target[base + 1], target[base + 2]);
                let bl = ls_blend_rgb15(go.blend_mode, (br, bg, bb), (gr, gg, gb));
                target[base] = ls_lerp15(br, bl.0, a15);
                target[base + 1] = ls_lerp15(bg, bl.1, a15);
                target[base + 2] = ls_lerp15(bb, bl.2, a15);
            }
        }
    }

    if let Some(co) = spec.color_overlay.filter(|e| e.enabled && e.opacity > 0.0) {
        let op15 = ls_u8_to_15(ls_u8(co.opacity));
        let col = (
            ls_u8_to_15(co.color[0] as i32),
            ls_u8_to_15(co.color[1] as i32),
            ls_u8_to_15(co.color[2] as i32),
        );
        for i in 0..count {
            if mask15[i] == 0 {
                continue;
            }
            let a15 = ls_mul15(mask15[i], op15);
            if a15 == 0 {
                continue;
            }
            let base = i * 3;
            let (br, bg, bb) = (target[base], target[base + 1], target[base + 2]);
            let bl = ls_blend_rgb15(co.blend_mode, (br, bg, bb), col);
            target[base] = ls_lerp15(br, bl.0, a15);
            target[base + 1] = ls_lerp15(bg, bl.1, a15);
            target[base + 2] = ls_lerp15(bb, bl.2, a15);
        }
    }

    if let Some(sa) = spec.satin.filter(|e| e.enabled && e.opacity > 0.0) {
        let rad = sa.angle_degrees.to_radians();
        let dx = round_shift(-rad.cos() * sa.distance);
        let dy = round_shift(rad.sin() * sa.distance);
        let blur_size = (sa.size + 0.5).floor().max(0.0) as usize;
        let (raw, denom) = ls_box2_mixed_raw15(&mask15, w, h, blur_size);
        let op15 = ls_u8_to_15(ls_u8(sa.opacity));
        let col = (
            ls_u8_to_15(sa.color[0] as i32),
            ls_u8_to_15(sa.color[1] as i32),
            ls_u8_to_15(sa.color[2] as i32),
        );
        let h_den = denom / 2;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let ma15 = mask15[i];
                if ma15 == 0 {
                    continue;
                }
                let x1 = x as isize + dx;
                let y1 = y as isize + dy;
                let x2 = x as isize - dx;
                let y2 = y as isize - dy;
                let r1 = if x1 >= 0 && x1 < w as isize && y1 >= 0 && y1 < h as isize {
                    raw[y1 as usize * w + x1 as usize]
                } else {
                    0
                };
                let r2 = if x2 >= 0 && x2 < w as isize && y2 >= 0 && y2 < h as isize {
                    raw[y2 as usize * w + x2 as usize]
                } else {
                    0
                };
                let diff = (r1 - r2).abs();
                let c15 = if sa.invert {
                    32_768 - ((diff + h_den) / denom) as i32
                } else {
                    ((diff + h_den) / denom) as i32
                };
                let mut a15 = ls_mul15(c15.clamp(0, 32_768), op15);
                if ma15 < 32_768 {
                    a15 = ls_mul15(a15, ma15);
                }
                if a15 == 0 {
                    continue;
                }
                let base = i * 3;
                let (br, bg, bb) = (target[base], target[base + 1], target[base + 2]);
                let bl = ls_blend_rgb15(sa.blend_mode, (br, bg, bb), col);
                target[base] = ls_lerp15(br, bl.0, a15);
                target[base + 1] = ls_lerp15(bg, bl.1, a15);
                target[base + 2] = ls_lerp15(bb, bl.2, a15);
            }
        }
    }

    if spec.blend_interior_as_group {
        let eff_op15 = ls_mul15(fill_op15, layer_op15);
        for i in 0..count {
            let a15 = ls_mul15(mask15[i], eff_op15);
            if a15 == 0 {
                continue;
            }
            let base = i * 3;
            let (nr, ng, nb, na) = ls_composite_over_rgb15(
                canvas[base],
                canvas[base + 1],
                canvas[base + 2],
                canvas_a[i],
                target[base],
                target[base + 1],
                target[base + 2],
                a15,
                spec.layer_blend_mode,
            );
            canvas[base] = nr;
            canvas[base + 1] = ng;
            canvas[base + 2] = nb;
            canvas_a[i] = na;
        }
    } else {
        canvas = target;
    }

    // 3. Stroke (RGB16)
    if let Some(st) = spec
        .stroke
        .as_ref()
        .filter(|e| e.enabled && e.size > 0 && e.opacity > 0.0)
    {
        let sz = st.size.max(1) as i32;
        let op15 = ls_u8_to_15(ls_u8(st.opacity));
        if matches!(
            st.position,
            StrokePosition::Outside | StrokePosition::Center
        ) && dist_out_cache.is_none()
        {
            let seeds: Vec<bool> = mask8.iter().map(|&m| m >= 128).collect();
            dist_out_cache = Some(chamfer_256(&seeds, w, h));
        }
        if matches!(st.position, StrokePosition::Inside | StrokePosition::Center)
            && dist_in_cache.is_none()
        {
            let seeds: Vec<bool> = mask8.iter().map(|&m| m < 128).collect();
            dist_in_cache = Some(chamfer_256(&seeds, w, h));
        }
        let center_r256 = (sz + 2) * 128;
        let solid_col = (
            ls_u8_to_15(st.color[0] as i32),
            ls_u8_to_15(st.color[1] as i32),
            ls_u8_to_15(st.color[2] as i32),
        );
        let grad_lut = st
            .gradient
            .as_ref()
            .map(|g| ls_build_gradient_lut15(&g.stops));
        let grow = match st.position {
            StrokePosition::Outside => sz as isize,
            StrokePosition::Center => (sz / 2) as isize,
            StrokePosition::Inside => 0,
        };
        let (g_min_x, g_min_y, g_max_x, g_max_y) =
            (min_x - grow, min_y - grow, max_x + grow, max_y + grow);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let cov8 = match st.position {
                    StrokePosition::Outside => {
                        if mask8[i] >= 128 {
                            0
                        } else {
                            ls_cov_from_chamfer(sz, dist_out_cache.as_ref().unwrap()[i])
                        }
                    }
                    StrokePosition::Inside => {
                        if mask8[i] < 128 {
                            0
                        } else {
                            ls_cov_from_chamfer(sz, dist_in_cache.as_ref().unwrap()[i])
                        }
                    }
                    StrokePosition::Center => {
                        let d = if mask8[i] >= 128 {
                            dist_in_cache.as_ref().unwrap()[i]
                        } else {
                            dist_out_cache.as_ref().unwrap()[i]
                        };
                        ls_cov_from_chamfer256(center_r256, d)
                    }
                };
                if cov8 == 0 {
                    continue;
                }
                let cov15 = ls_u8_to_15(cov8);
                let col = if let (Some(gf), Some(lut)) = (&st.gradient, &grad_lut) {
                    let idx = ls_sample_gradient_idx(x, y, gf, g_min_x, g_min_y, g_max_x, g_max_y);
                    let (r, g, b, _) = lut[idx];
                    (r, g, b)
                } else {
                    solid_col
                };
                let base = i * 3;
                if canvas_a[i] >= 32_768 {
                    let (br, bg, bb) = (canvas[base], canvas[base + 1], canvas[base + 2]);
                    let bl = ls_blend_rgb15(st.blend_mode, (br, bg, bb), col);
                    let t1r = ls_lerp15(br, bl.0, op15);
                    let t1g = ls_lerp15(bg, bl.1, op15);
                    let t1b = ls_lerp15(bb, bl.2, op15);
                    canvas[base] = ls_lerp15(br, t1r, cov15);
                    canvas[base + 1] = ls_lerp15(bg, t1g, cov15);
                    canvas[base + 2] = ls_lerp15(bb, t1b, cov15);
                } else {
                    let a15 = ls_mul15(op15, cov15);
                    let (nr, ng, nb, na) = ls_composite_over_rgb15(
                        canvas[base],
                        canvas[base + 1],
                        canvas[base + 2],
                        canvas_a[i],
                        col.0,
                        col.1,
                        col.2,
                        a15,
                        st.blend_mode,
                    );
                    canvas[base] = nr;
                    canvas[base + 1] = ng;
                    canvas[base + 2] = nb;
                    canvas_a[i] = na;
                }
            }
        }
    }

    let mut out_words = vec![0u16; count * 4];
    for i in 0..count {
        let p3 = i * 3;
        let p4 = i * 4;
        out_words[p4] = ls_15_to_16(canvas[p3]);
        out_words[p4 + 1] = ls_15_to_16(canvas[p3 + 1]);
        out_words[p4 + 2] = ls_15_to_16(canvas[p3 + 2]);
        out_words[p4 + 3] = ls_15_to_16(canvas_a[i]);
    }
    Surface::from_rgba16(w as u32, h as u32, out_words).unwrap()
}

/// Renders a Photoshop 27.2.0-calibrated `lfx2` Layer Style stack onto `backdrop` for `layer`.
pub fn render_layer_style(layer: &Surface, backdrop: &Surface, spec: &LayerStyleSpec) -> Surface {
    if !spec.enabled || layer.width() != backdrop.width() || layer.height() != backdrop.height() {
        return backdrop.clone();
    }
    if backdrop.depth() == PixelDepth::U16 || layer.depth() == PixelDepth::U16 {
        return render_layer_style_rgb16(layer, backdrop, spec);
    }
    if layer.depth() != PixelDepth::U8 || backdrop.depth() != PixelDepth::U8 {
        let l8 = layer.converted(PixelDepth::U8, ColorEncoding::SRgb);
        let b8 = backdrop.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return render_layer_style(&l8, &b8, spec)
            .converted(backdrop.depth(), backdrop.color_encoding());
    }

    let w = layer.width() as usize;
    let h = layer.height() as usize;
    let count = w * h;
    let bp = backdrop.bytes();
    let lp = layer.bytes();

    let mut canvas = vec![0i32; count * 3];
    let mut canvas_a = vec![255i32; count];
    let mut fg = vec![0i32; count * 3];
    let mut mask = vec![0i32; count];
    let mut min_x = w as isize;
    let mut min_y = h as isize;
    let mut max_x = 0isize;
    let mut max_y = 0isize;

    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let p4 = i * 4;
            let p3 = i * 3;
            canvas[p3] = bp[p4] as i32;
            canvas[p3 + 1] = bp[p4 + 1] as i32;
            canvas[p3 + 2] = bp[p4 + 2] as i32;
            canvas_a[i] = bp[p4 + 3] as i32;
            fg[p3] = lp[p4] as i32;
            fg[p3 + 1] = lp[p4 + 1] as i32;
            fg[p3 + 2] = lp[p4 + 2] as i32;
            let ma = lp[p4 + 3] as i32;
            mask[i] = ma;
            if ma > 0 {
                min_x = min_x.min(x as isize);
                min_y = min_y.min(y as isize);
                max_x = max_x.max(x as isize + 1);
                max_y = max_y.max(y as isize + 1);
            }
        }
    }
    if max_x <= min_x || max_y <= min_y {
        min_x = 0;
        min_y = 0;
        max_x = w as isize;
        max_y = h as isize;
    }

    let mut dist_out_cache: Option<Vec<i32>> = None;
    let mut dist_in_cache: Option<Vec<i32>> = None;

    // 1. Behind-layer effects: Drop Shadow, Outer Glow
    if let Some(ds) = spec.drop_shadow.filter(|e| e.enabled && e.opacity > 0.0) {
        let angle_deg = if ds.use_global_light {
            spec.global_light_angle
        } else {
            ds.angle_degrees
        };
        let rad = angle_deg.to_radians();
        let dx = round_shift(-rad.cos() * ds.distance);
        let dy = round_shift(rad.sin() * ds.distance);
        let size = ds.size.max(0.0);
        let spread_px = (size * ds.spread_percent.clamp(0.0, 100.0) / 100.0).floor() as i32;
        let blur_size = (((size + 0.5).floor() as i32) - spread_px).max(0) as usize;
        let src_mask: Vec<i32> = if spread_px > 0 {
            let dout = dist_out_cache.get_or_insert_with(|| {
                let seeds: Vec<bool> = mask.iter().map(|&m| m >= 128).collect();
                chamfer_256(&seeds, w, h)
            });
            dout.iter()
                .map(|&d| ls_cov_from_chamfer(spread_px, d))
                .collect()
        } else {
            mask.clone()
        };
        let mut shifted = vec![0i32; count];
        for y in 0..h {
            let sy = y as isize - dy;
            if sy < 0 || sy >= h as isize {
                continue;
            }
            for x in 0..w {
                let sx = x as isize - dx;
                if sx >= 0 && sx < w as isize {
                    shifted[y * w + x] = src_mask[sy as usize * w + sx as usize];
                }
            }
        }
        let (raw, denom) = ls_box2_raw(&shifted, w, h, blur_size);
        let hden = denom / 2;
        let mut cov = vec![0i32; count];
        for i in 0..count {
            let mut c = ((raw[i] + hden) / denom) as i32;
            if ds.layer_knocks_out_shadow && mask[i] > 0 {
                c = ls_div255(c * (255 - mask[i]));
            }
            cov[i] = c;
        }
        let col = (ds.color[0] as i32, ds.color[1] as i32, ds.color[2] as i32);
        ls_composite_solid(
            &mut canvas,
            Some(&mut canvas_a),
            count,
            col,
            &cov,
            ls_u8(ds.opacity),
            ds.blend_mode,
            None,
        );
    }

    if let Some(og) = spec.outer_glow.filter(|e| e.enabled && e.opacity > 0.0) {
        let size = og.size.max(0.0);
        let spread_px = (size * og.spread_percent.clamp(0.0, 100.0) / 100.0).floor() as i32;
        let blur_size = (((size + 0.5).floor() as i32) - spread_px).max(0) as usize;
        let mut cov = vec![0i32; count];
        if og.precise_technique {
            let seeds: Vec<bool> = mask.iter().map(|&m| m >= 128).collect();
            let dout16 = chamfer_16(&seeds, w, h);
            let span16 = ((((size + 0.5).floor() as i32) + 1) * 65_536).max(65_536);
            let range = og.range;
            let range_byte = if range < 1.0 {
                ((range * 256.0 + 0.5).floor() as i32).max(1)
            } else {
                255
            };
            let denom_d = 2.0 * range_byte as f64 * span16 as f64;
            for i in 0..count {
                if mask[i] < 128 && dout16[i] < span16 {
                    cov[i] = (((span16 - dout16[i]) as f64 * 255.0 * 255.0) / denom_d + 0.5)
                        .floor()
                        .min(255.0) as i32;
                }
            }
        } else {
            let range_byte = ((og.range * 256.0 + 0.5).floor() as i64).max(1);
            let src_mask: Vec<i32> = if spread_px > 0 {
                let dout = dist_out_cache.get_or_insert_with(|| {
                    let seeds: Vec<bool> = mask.iter().map(|&m| m >= 128).collect();
                    chamfer_256(&seeds, w, h)
                });
                dout.iter()
                    .map(|&d| ls_cov_from_chamfer(spread_px, d))
                    .collect()
            } else {
                mask.clone()
            };
            let (raw, denom) = ls_box2_raw(&src_mask, w, h, blur_size);
            let r_den = range_byte * denom;
            let half_r_den = r_den / 2;
            for i in 0..count {
                cov[i] = (((raw[i] * 255 + half_r_den) / r_den) as i32).min(255);
            }
        }
        let col = (og.color[0] as i32, og.color[1] as i32, og.color[2] as i32);
        ls_composite_solid(
            &mut canvas,
            Some(&mut canvas_a),
            count,
            col,
            &cov,
            ls_u8(og.opacity),
            og.blend_mode,
            None,
        );
    }

    // 2. Layer fill with `spec.fill_opacity` (supporting Blend Interior Effects as Group)
    let fill_op = ls_u8(spec.fill_opacity);
    let layer_op = ls_u8(spec.layer_opacity);
    let mut target = if spec.blend_interior_as_group {
        fg.clone()
    } else {
        canvas.clone()
    };
    if !spec.blend_interior_as_group && fill_op > 0 && layer_op > 0 {
        let eff_fill = ls_div255(fill_op * layer_op);
        for i in 0..count {
            let a = ls_div255(mask[i] * eff_fill);
            if a == 0 {
                continue;
            }
            let base = i * 3;
            let (nr, ng, nb, na) = ls_composite_over_rgb8(
                target[base],
                target[base + 1],
                target[base + 2],
                canvas_a[i],
                fg[base],
                fg[base + 1],
                fg[base + 2],
                a,
                spec.layer_blend_mode,
            );
            target[base] = nr;
            target[base + 1] = ng;
            target[base + 2] = nb;
            canvas_a[i] = na;
        }
    }

    // 3. Interior effects: Pattern Overlay, Gradient Overlay, Color Overlay, Satin, Inner Glow, Inner Shadow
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
                let op_byte = ls_u8(po.opacity);
                for y in 0..h {
                    let ty = (((y as i32 - po.offset_y) as f64 / sc).floor() as i32)
                        .rem_euclid(th as i32) as usize;
                    for x in 0..w {
                        let i = y * w + x;
                        let ma = mask[i];
                        if ma == 0 {
                            continue;
                        }
                        let tx = (((x as i32 - po.offset_x) as f64 / sc).floor() as i32)
                            .rem_euclid(tw as i32) as usize;
                        let ti = (ty * tw + tx) * 4;
                        let a = ls_div255(ls_div255(ma * tb[ti + 3] as i32) * op_byte);
                        if a == 0 {
                            continue;
                        }
                        let base = i * 3;
                        let (br, bg, bb) = (target[base], target[base + 1], target[base + 2]);
                        let bl = ls_blend_rgb8(
                            po.blend_mode,
                            (br, bg, bb),
                            (tb[ti] as i32, tb[ti + 1] as i32, tb[ti + 2] as i32),
                        );
                        target[base] = ls_div255(br * (255 - a) + bl.0 * a);
                        target[base + 1] = ls_div255(bg * (255 - a) + bl.1 * a);
                        target[base + 2] = ls_div255(bb * (255 - a) + bl.2 * a);
                    }
                }
            }
        }
    }

    if let Some(go) = spec
        .gradient_overlay
        .as_ref()
        .filter(|e| e.enabled && e.opacity > 0.0 && !e.stops.is_empty())
    {
        let lut = ls_build_gradient_lut8(&go.stops);
        let op_byte = ls_u8(go.opacity);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let ma = mask[i];
                if ma == 0 {
                    continue;
                }
                let idx = ls_sample_gradient_idx(x, y, go, min_x, min_y, max_x, max_y);
                let (gr, gg, gb, ga) = lut[idx];
                let a = ls_div255(ls_div255(ma * ga) * op_byte);
                if a == 0 {
                    continue;
                }
                let base = i * 3;
                let (br, bg, bb) = (target[base], target[base + 1], target[base + 2]);
                let bl = ls_blend_rgb8(go.blend_mode, (br, bg, bb), (gr, gg, gb));
                target[base] = ls_div255(br * (255 - a) + bl.0 * a);
                target[base + 1] = ls_div255(bg * (255 - a) + bl.1 * a);
                target[base + 2] = ls_div255(bb * (255 - a) + bl.2 * a);
            }
        }
    }

    if let Some(co) = spec.color_overlay.filter(|e| e.enabled && e.opacity > 0.0) {
        let col = (co.color[0] as i32, co.color[1] as i32, co.color[2] as i32);
        ls_composite_solid(
            &mut target,
            None,
            count,
            col,
            &mask,
            ls_u8(co.opacity),
            co.blend_mode,
            None,
        );
    }

    if let Some(sa) = spec.satin.filter(|e| e.enabled && e.opacity > 0.0) {
        let rad = sa.angle_degrees.to_radians();
        let dx = round_shift(-rad.cos() * sa.distance);
        let dy = round_shift(rad.sin() * sa.distance);
        let blur_size = (sa.size + 0.5).floor().max(0.0) as usize;
        let (raw, denom) = ls_box2_raw(&mask, w, h, blur_size);
        let col = (sa.color[0] as i32, sa.color[1] as i32, sa.color[2] as i32);
        let op_f = sa.opacity.clamp(0.0, 1.0) as f64;
        let full_num = 255 * denom;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let ma = mask[i];
                if ma == 0 {
                    continue;
                }
                let x1 = x as isize + dx;
                let y1 = y as isize + dy;
                let x2 = x as isize - dx;
                let y2 = y as isize - dy;
                let r1 = if x1 >= 0 && x1 < w as isize && y1 >= 0 && y1 < h as isize {
                    raw[y1 as usize * w + x1 as usize]
                } else {
                    0
                };
                let r2 = if x2 >= 0 && x2 < w as isize && y2 >= 0 && y2 < h as isize {
                    raw[y2 as usize * w + x2 as usize]
                } else {
                    0
                };
                let diff = (r1 - r2).abs();
                let num = if sa.invert { full_num - diff } else { diff };
                let mut a =
                    (((num as f64 * op_f) / denom as f64 + 0.5).floor() as i32).clamp(0, 255);
                if ma < 255 {
                    a = ls_div255(a * ma);
                }
                if a == 0 {
                    continue;
                }
                let base = i * 3;
                let (br, bg, bb) = (target[base], target[base + 1], target[base + 2]);
                let bl = ls_blend_rgb8(sa.blend_mode, (br, bg, bb), col);
                target[base] = ls_div255(br * (255 - a) + bl.0 * a);
                target[base + 1] = ls_div255(bg * (255 - a) + bl.1 * a);
                target[base + 2] = ls_div255(bb * (255 - a) + bl.2 * a);
            }
        }
    }

    if let Some(ig) = spec.inner_glow.filter(|e| e.enabled && e.opacity > 0.0) {
        let size = ig.size.max(0.0);
        let choke_px = (size * ig.choke_percent.clamp(0.0, 100.0) / 100.0).floor() as i32;
        let blur_size = (((size + 0.5).floor() as i32) - choke_px).max(0) as usize;
        let range_byte = ((ig.range * 256.0 + 0.5).floor() as i64).max(1);
        let src_inv: Vec<i32> = if choke_px > 0 {
            let din = dist_in_cache.get_or_insert_with(|| {
                let seeds: Vec<bool> = mask.iter().map(|&m| m < 128).collect();
                chamfer_256(&seeds, w, h)
            });
            din.iter()
                .map(|&d| ls_cov_from_chamfer(choke_px, d))
                .collect()
        } else {
            mask.iter().map(|&m| 255 - m).collect()
        };
        let (raw, denom) = ls_box2_raw(&src_inv, w, h, blur_size);
        let r_den = range_byte * denom;
        let half_r_den = r_den / 2;
        let mut cov = vec![0i32; count];
        for i in 0..count {
            let edge = (((raw[i] * 255 + half_r_den) / r_den) as i32).min(255);
            cov[i] = if ig.source_center { 255 - edge } else { edge };
        }
        let col = (ig.color[0] as i32, ig.color[1] as i32, ig.color[2] as i32);
        ls_composite_solid(
            &mut target,
            None,
            count,
            col,
            &cov,
            ls_u8(ig.opacity),
            ig.blend_mode,
            Some(&mask),
        );
    }

    if let Some(is) = spec.inner_shadow.filter(|e| e.enabled && e.opacity > 0.0) {
        let angle_deg = if is.use_global_light {
            spec.global_light_angle
        } else {
            is.angle_degrees
        };
        let rad = angle_deg.to_radians();
        let dx = round_shift(-rad.cos() * is.distance);
        let dy = round_shift(rad.sin() * is.distance);
        let size = is.size.max(0.0);
        let choke_px = (size * is.choke_percent.clamp(0.0, 100.0) / 100.0).floor() as i32;
        let blur_size = (((size + 0.5).floor() as i32) - choke_px).max(0) as usize;
        let src_inv: Vec<i32> = if choke_px > 0 {
            let din = dist_in_cache.get_or_insert_with(|| {
                let seeds: Vec<bool> = mask.iter().map(|&m| m < 128).collect();
                chamfer_256(&seeds, w, h)
            });
            din.iter()
                .map(|&d| ls_cov_from_chamfer(choke_px, d))
                .collect()
        } else {
            mask.iter().map(|&m| 255 - m).collect()
        };
        let mut shifted = vec![255i32; count];
        for y in 0..h {
            let sy = y as isize - dy;
            if sy < 0 || sy >= h as isize {
                continue;
            }
            for x in 0..w {
                let sx = x as isize - dx;
                if sx >= 0 && sx < w as isize {
                    shifted[y * w + x] = src_inv[sy as usize * w + sx as usize];
                }
            }
        }
        let (raw, denom) = ls_box2_raw(&shifted, w, h, blur_size);
        let hden = denom / 2;
        let cov: Vec<i32> = raw.iter().map(|&r| ((r + hden) / denom) as i32).collect();
        let col = (is.color[0] as i32, is.color[1] as i32, is.color[2] as i32);
        ls_composite_solid(
            &mut target,
            None,
            count,
            col,
            &cov,
            ls_u8(is.opacity),
            is.blend_mode,
            Some(&mask),
        );
    }

    if spec.blend_interior_as_group {
        let eff_op = ls_div255(fill_op * layer_op);
        for i in 0..count {
            let a = ls_div255(mask[i] * eff_op);
            if a == 0 {
                continue;
            }
            let base = i * 3;
            let (nr, ng, nb, na) = ls_composite_over_rgb8(
                canvas[base],
                canvas[base + 1],
                canvas[base + 2],
                canvas_a[i],
                target[base],
                target[base + 1],
                target[base + 2],
                a,
                spec.layer_blend_mode,
            );
            canvas[base] = nr;
            canvas[base + 1] = ng;
            canvas[base + 2] = nb;
            canvas_a[i] = na;
        }
    } else {
        canvas = target;
    }

    // 4. Bevel & Emboss
    if let Some(be) = spec.bevel_emboss.filter(|e| e.enabled && e.size > 0.0) {
        ls_apply_bevel_emboss(&mut canvas, w, h, &mask, spec, &be);
    }

    // 5. Stroke (Solid & Gradient, Outside/Inside/Center including odd widths, two-step compositing)
    if let Some(st) = spec
        .stroke
        .as_ref()
        .filter(|e| e.enabled && e.size > 0 && e.opacity > 0.0)
    {
        let sz = st.size.max(1) as i32;
        let op_byte = ls_u8(st.opacity);
        if matches!(
            st.position,
            StrokePosition::Outside | StrokePosition::Center
        ) && dist_out_cache.is_none()
        {
            let seeds: Vec<bool> = mask.iter().map(|&m| m >= 128).collect();
            dist_out_cache = Some(chamfer_256(&seeds, w, h));
        }
        if matches!(st.position, StrokePosition::Inside | StrokePosition::Center)
            && dist_in_cache.is_none()
        {
            let seeds: Vec<bool> = mask.iter().map(|&m| m < 128).collect();
            dist_in_cache = Some(chamfer_256(&seeds, w, h));
        }
        let center_r256 = (sz + 2) * 128;
        let solid_col = (st.color[0] as i32, st.color[1] as i32, st.color[2] as i32);
        let grad_lut = st
            .gradient
            .as_ref()
            .map(|g| ls_build_gradient_lut8(&g.stops));
        let grow = match st.position {
            StrokePosition::Outside => sz as isize,
            StrokePosition::Center => (sz / 2) as isize,
            StrokePosition::Inside => 0,
        };
        let (g_min_x, g_min_y, g_max_x, g_max_y) =
            (min_x - grow, min_y - grow, max_x + grow, max_y + grow);
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let cov = match st.position {
                    StrokePosition::Outside => {
                        if mask[i] >= 128 {
                            0
                        } else {
                            ls_cov_from_chamfer(sz, dist_out_cache.as_ref().unwrap()[i])
                        }
                    }
                    StrokePosition::Inside => {
                        if mask[i] < 128 {
                            0
                        } else {
                            ls_cov_from_chamfer(sz, dist_in_cache.as_ref().unwrap()[i])
                        }
                    }
                    StrokePosition::Center => {
                        let d = if mask[i] >= 128 {
                            dist_in_cache.as_ref().unwrap()[i]
                        } else {
                            dist_out_cache.as_ref().unwrap()[i]
                        };
                        ls_cov_from_chamfer256(center_r256, d)
                    }
                };
                if cov == 0 {
                    continue;
                }
                let col = if let (Some(gf), Some(lut)) = (&st.gradient, &grad_lut) {
                    let idx = ls_sample_gradient_idx(x, y, gf, g_min_x, g_min_y, g_max_x, g_max_y);
                    let (r, g, b, _) = lut[idx];
                    (r, g, b)
                } else {
                    solid_col
                };
                let base = i * 3;
                if canvas_a[i] >= 255 {
                    let (br, bg, bb) = (canvas[base], canvas[base + 1], canvas[base + 2]);
                    let bl = ls_blend_rgb8(st.blend_mode, (br, bg, bb), col);
                    let t1r = ls_div255(br * (255 - op_byte) + bl.0 * op_byte);
                    let t1g = ls_div255(bg * (255 - op_byte) + bl.1 * op_byte);
                    let t1b = ls_div255(bb * (255 - op_byte) + bl.2 * op_byte);
                    canvas[base] = ls_div255(br * (255 - cov) + t1r * cov);
                    canvas[base + 1] = ls_div255(bg * (255 - cov) + t1g * cov);
                    canvas[base + 2] = ls_div255(bb * (255 - cov) + t1b * cov);
                } else {
                    let a = ls_div255(op_byte * cov);
                    let (nr, ng, nb, na) = ls_composite_over_rgb8(
                        canvas[base],
                        canvas[base + 1],
                        canvas[base + 2],
                        canvas_a[i],
                        col.0,
                        col.1,
                        col.2,
                        a,
                        st.blend_mode,
                    );
                    canvas[base] = nr;
                    canvas[base + 1] = ng;
                    canvas[base + 2] = nb;
                    canvas_a[i] = na;
                }
            }
        }
    }

    let mut out_bytes = vec![0u8; count * 4];
    for i in 0..count {
        let p3 = i * 3;
        let p4 = i * 4;
        out_bytes[p4] = canvas[p3].clamp(0, 255) as u8;
        out_bytes[p4 + 1] = canvas[p3 + 1].clamp(0, 255) as u8;
        out_bytes[p4 + 2] = canvas[p3 + 2].clamp(0, 255) as u8;
        out_bytes[p4 + 3] = canvas_a[i].clamp(0, 255) as u8;
    }
    Surface::from_rgba8(w as u32, h as u32, out_bytes).unwrap()
}

#[cfg(test)]
mod rc2_transparent_backdrop_tests {
    use super::*;
    use russet_core::DropShadowStyle;

    #[test]
    fn drop_shadow_over_transparent_backdrop_stays_visible_rgb8_and_rgb16() {
        let w = 40u32;
        let h = 40u32;
        let backdrop8 = Surface::new(w, h);
        let mut layer8 = Surface::new(w, h);
        for y in 12..24 {
            for x in 12..24 {
                layer8.set_pixel(x, y, [220, 40, 40, 255]);
            }
        }
        let spec = LayerStyleSpec {
            enabled: true,
            drop_shadow: Some(DropShadowStyle {
                enabled: true,
                opacity: 0.75,
                angle_degrees: 120.0,
                distance: 4.0,
                spread_percent: 0.0,
                size: 4.0,
                color: [0, 0, 0],
                blend_mode: BlendMode::Multiply,
                use_global_light: false,
                layer_knocks_out_shadow: true,
            }),
            ..Default::default()
        };

        let out8 = render_layer_style(&layer8, &backdrop8, &spec);
        // Center of layer MUST remain opaque and red even with transparent backdrop (Background hidden)
        let c8 = out8.get_pixel(18, 18);
        assert_eq!(
            c8[3], 255,
            "Layer center alpha must remain 255 over transparent backdrop"
        );
        assert!(
            c8[0] > 200 && c8[1] < 60,
            "Layer center RGB must remain red, got {c8:?}"
        );
        // Offset shadow pixel outside the red square MUST have non-zero alpha
        let s8 = out8.get_pixel(25, 25);
        assert!(
            s8[3] > 20,
            "Drop shadow over transparent backdrop must have non-zero alpha, got {s8:?}"
        );

        // Verify RGB16 path as well
        let backdrop16 = backdrop8.converted(PixelDepth::U16, ColorEncoding::SRgb);
        let layer16 = layer8.converted(PixelDepth::U16, ColorEncoding::SRgb);
        let out16 = render_layer_style(&layer16, &backdrop16, &spec);
        let out16_as_8 = out16.converted(PixelDepth::U8, ColorEncoding::SRgb);
        let c16 = out16_as_8.get_pixel(18, 18);
        assert_eq!(
            c16[3], 255,
            "RGB16 layer center alpha must remain 255 over transparent backdrop"
        );
        assert!(
            c16[0] > 200 && c16[1] < 60,
            "RGB16 layer center RGB must remain red, got {c16:?}"
        );
        let s16 = out16_as_8.get_pixel(25, 25);
        assert!(
            s16[3] > 20,
            "RGB16 drop shadow over transparent backdrop must have non-zero alpha, got {s16:?}"
        );
    }
}
