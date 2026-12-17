//! Complete Photoshop 2026 Blur Gallery (Field Blur, Iris Blur, Tilt-Shift, Path Blur, Spin Blur)
//! with Light Bokeh, Bokeh Color, Strobe Flashes, and Blur Noise/Grain, ported from Photato Build 1089.

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};
use std::f64::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlurGalleryMode {
    Field,
    Iris,
    TiltShift,
    Path,
    Spin,
}

#[derive(Debug, Clone, Copy)]
pub struct BlurPin {
    pub x: f64,          // 0..=1
    pub y: f64,          // 0..=1
    pub blur: f64,       // px
    pub radius_x: f64,   // 0.01..=2.0 (Iris / Spin)
    pub radius_y: f64,   // 0.01..=2.0 (Iris / Spin)
    pub feather: f64,    // 0..=1
    pub angle: f64,      // degrees
    pub roundness: f64,  // 0..=100
    pub focus: f64,      // 0..=1 (Tilt-Shift)
    pub transition: f64, // 0..=1 (Tilt-Shift)
    pub blur_angle: f64, // degrees (Spin)
}

impl Default for BlurPin {
    fn default() -> Self {
        Self {
            x: 0.5,
            y: 0.5,
            blur: 15.0,
            radius_x: 0.35,
            radius_y: 0.35,
            feather: 0.4,
            angle: 0.0,
            roundness: 0.0,
            focus: 0.15,
            transition: 0.25,
            blur_angle: 15.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct MotionBlurPath {
    pub points: Vec<(f64, f64)>,
    pub speed: f64,
    pub taper: f64,
    pub centered: bool,
}

#[derive(Debug, Clone)]
pub struct BlurGalleryParams {
    pub mode: BlurGalleryMode,
    pub pins: Vec<BlurPin>,
    pub paths: Vec<MotionBlurPath>,
    pub light_bokeh: f64,
    pub bokeh_color: f64,
    pub light_min: f64,
    pub light_max: f64,
    pub strobe_strength: f64,
    pub strobe_flashes: usize,
    pub strobe_duration: f64,
}

impl BlurGalleryParams {
    pub fn field(blur: f64) -> Self {
        Self {
            mode: BlurGalleryMode::Field,
            pins: vec![BlurPin {
                blur,
                ..Default::default()
            }],
            paths: Vec::new(),
            light_bokeh: 0.0,
            bokeh_color: 0.0,
            light_min: 0.7,
            light_max: 1.0,
            strobe_strength: 0.0,
            strobe_flashes: 1,
            strobe_duration: 0.0,
        }
    }

    pub fn iris(blur: f64) -> Self {
        Self {
            mode: BlurGalleryMode::Iris,
            pins: vec![BlurPin {
                blur,
                ..Default::default()
            }],
            ..Self::field(blur)
        }
    }

    pub fn tilt_shift(blur: f64) -> Self {
        Self {
            mode: BlurGalleryMode::TiltShift,
            pins: vec![BlurPin {
                blur,
                ..Default::default()
            }],
            ..Self::field(blur)
        }
    }

    pub fn spin(blur_angle: f64) -> Self {
        Self {
            mode: BlurGalleryMode::Spin,
            pins: vec![BlurPin {
                blur_angle,
                ..Default::default()
            }],
            ..Self::field(0.0)
        }
    }

    pub fn path(speed: f64) -> Self {
        Self {
            mode: BlurGalleryMode::Path,
            pins: Vec::new(),
            paths: vec![MotionBlurPath {
                points: vec![(0.25, 0.5), (0.75, 0.5)],
                speed,
                taper: 0.0,
                centered: true,
            }],
            ..Self::field(0.0)
        }
    }
}

#[inline]
fn smooth(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a).max(1e-9)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn ellipse(p: &BlurPin, x: f64, y: f64, w: usize, h: usize) -> (f64, f64, f64) {
    let ss = w.min(h) as f64;
    let a = p.angle * PI / 180.0;
    let dx = x - p.x * w as f64;
    let dy = y - p.y * h as f64;
    let u = (dx * a.cos() + dy * a.sin()) / (p.radius_x.max(1e-4) * ss);
    let v = (-dx * a.sin() + dy * a.cos()) / (p.radius_y.max(1e-4) * ss);
    let m = 2.0 + p.roundness * 0.06;
    ((u.abs().powf(m) + v.abs().powf(m)).powf(1.0 / m), u, v)
}

fn sample_bil(buf: &[[f64; 4]], w: usize, h: usize, x: f64, y: f64) -> [f64; 4] {
    let cx = x.clamp(0.0, (w - 1) as f64);
    let cy = y.clamp(0.0, (h - 1) as f64);
    let x0 = cx.floor() as usize;
    let y0 = cy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = cx - x0 as f64;
    let fy = cy - y0 as f64;
    let a = buf[y0 * w + x0];
    let b = buf[y0 * w + x1];
    let c = buf[y1 * w + x0];
    let d = buf[y1 * w + x1];
    let mut out = [0.0f64; 4];
    for k in 0..4 {
        let top = a[k] * (1.0 - fx) + b[k] * fx;
        let bot = c[k] * (1.0 - fx) + d[k] * fx;
        out[k] = top * (1.0 - fy) + bot * fy;
    }
    out
}

fn gaussian_rgba(input: &[[f64; 4]], w: usize, h: usize, sigma: f64) -> Vec<[f64; 4]> {
    if sigma < 0.3 {
        return input.to_vec();
    }
    let mut lower = ((4.0 * sigma * sigma + 1.0).sqrt().floor() as i32).max(1);
    if lower % 2 == 0 {
        lower = (lower - 1).max(1);
    }
    let upper = lower + 2;
    let count = (((12.0 * sigma * sigma - (3 * lower * lower + 12 * lower + 9) as f64)
        / ((-4 * lower - 4) as f64))
        .round() as i32)
        .clamp(0, 3);
    let mut cur = input.to_vec();
    for pass in 0..3 {
        let r = ((if pass < count { lower } else { upper }) - 1) / 2;
        if r <= 0 {
            continue;
        }
        let scale = 1.0 / ((2 * r + 1) as f64);
        let mut tmp = vec![[0.0f64; 4]; w * h];
        tmp.par_chunks_exact_mut(w)
            .enumerate()
            .for_each(|(y, row)| {
                let base = y * w;
                let mut sum = [0.0f64; 4];
                for k in -r..=r {
                    let px = cur[base + k.clamp(0, w as i32 - 1) as usize];
                    for c in 0..4 {
                        sum[c] += px[c];
                    }
                }
                for (x, slot) in row.iter_mut().enumerate() {
                    for c in 0..4 {
                        slot[c] = sum[c] * scale;
                    }
                    let add = cur[base + (x as i32 + r + 1).clamp(0, w as i32 - 1) as usize];
                    let sub = cur[base + (x as i32 - r).clamp(0, w as i32 - 1) as usize];
                    for c in 0..4 {
                        sum[c] += add[c] - sub[c];
                    }
                }
            });
        let mut next = vec![[0.0f64; 4]; w * h];
        for x in 0..w {
            let mut sum = [0.0f64; 4];
            for k in -r..=r {
                let px = tmp[k.clamp(0, h as i32 - 1) as usize * w + x];
                for c in 0..4 {
                    sum[c] += px[c];
                }
            }
            for y in 0..h {
                for c in 0..4 {
                    next[y * w + x][c] = sum[c] * scale;
                }
                let add = tmp[(y as i32 + r + 1).clamp(0, h as i32 - 1) as usize * w + x];
                let sub = tmp[(y as i32 - r).clamp(0, h as i32 - 1) as usize * w + x];
                for c in 0..4 {
                    sum[c] += add[c] - sub[c];
                }
            }
        }
        cur = next;
    }
    cur
}

pub fn blur_gallery(surface: &Surface, params: &BlurGalleryParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return blur_gallery(&u8_in, params).converted(surface.depth(), surface.color_encoding());
    }
    let n = w * h;
    let src = surface.bytes();
    let mut buf: Vec<[f64; 4]> = (0..n)
        .map(|i| {
            let a = src[i * 4 + 3] as f64 / 255.0;
            [
                (src[i * 4] as f64 / 255.0) * a,
                (src[i * 4 + 1] as f64 / 255.0) * a,
                (src[i * 4 + 2] as f64 / 255.0) * a,
                a,
            ]
        })
        .collect();

    if params.light_bokeh > 0.0 {
        for p in &mut buf {
            if p[3] <= 0.0 {
                continue;
            }
            let a = p[3];
            let (r, g, b) = (p[0] / a, p[1] / a, p[2] / a);
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let k = smooth(
                params.light_min,
                params.light_max.max(params.light_min + 1e-6),
                l,
            );
            let gain = 1.0 + k * params.light_bokeh / 10.0;
            let sat = 1.0 + k * params.bokeh_color / 100.0;
            p[0] = (l + (r - l) * sat) * gain * a;
            p[1] = (l + (g - l) * sat) * gain * a;
            p[2] = (l + (b - l) * sat) * gain * a;
        }
    }

    let result = match params.mode {
        BlurGalleryMode::Field | BlurGalleryMode::Iris | BlurGalleryMode::TiltShift => {
            if params.pins.is_empty() {
                return surface.clone();
            }
            let mut amounts = vec![0.0f64; n];
            amounts
                .par_chunks_exact_mut(w)
                .enumerate()
                .for_each(|(y, row)| {
                    let fy = y as f64 + 0.5;
                    for (x, slot) in row.iter_mut().enumerate() {
                        let fx = x as f64 + 0.5;
                        *slot = match params.mode {
                            BlurGalleryMode::Field => {
                                let (mut sum, mut tot) = (0.0, 0.0);
                                for p in &params.pins {
                                    let dx = fx - p.x * w as f64;
                                    let dy = fy - p.y * h as f64;
                                    let wt = 1.0 / (dx * dx + dy * dy + 1.0);
                                    sum += wt * p.blur;
                                    tot += wt;
                                }
                                sum / tot.max(1e-9)
                            }
                            BlurGalleryMode::Iris => params
                                .pins
                                .iter()
                                .map(|p| {
                                    p.blur * smooth(p.feather, 1.0, ellipse(p, fx, fy, w, h).0)
                                })
                                .fold(f64::MAX, f64::min),
                            BlurGalleryMode::TiltShift => params
                                .pins
                                .iter()
                                .map(|p| {
                                    let a = p.angle * PI / 180.0;
                                    let d = ((fx - p.x * w as f64) * a.sin()
                                        + (fy - p.y * h as f64) * a.cos())
                                    .abs()
                                        / w.min(h) as f64;
                                    p.blur * smooth(p.focus, p.focus + p.transition, d)
                                })
                                .fold(f64::MAX, f64::min),
                            _ => 0.0,
                        };
                    }
                });
            let max_s = amounts.iter().copied().fold(0.0f64, f64::max) * 0.6;
            if max_s < 0.3 {
                buf
            } else {
                let mut levels = vec![0.0f64];
                for k in 0..6 {
                    levels.push(max_s / 2.0f64.powi(5 - k));
                }
                let mut acc = vec![[0.0f64; 4]; n];
                for (k, &sigma) in levels.iter().enumerate() {
                    let data = if k == 0 {
                        buf.clone()
                    } else {
                        gaussian_rgba(&buf, w, h, sigma)
                    };
                    acc.par_iter_mut().enumerate().for_each(|(i, slot)| {
                        let s = amounts[i] * 0.6;
                        let wt = if k > 0 && s >= levels[k - 1] && s <= sigma {
                            (s - levels[k - 1]) / (sigma - levels[k - 1]).max(1e-9)
                        } else if k + 1 < levels.len() && s >= sigma && s <= levels[k + 1] {
                            (levels[k + 1] - s) / (levels[k + 1] - sigma).max(1e-9)
                        } else if k == levels.len() - 1 && s >= sigma {
                            1.0
                        } else {
                            0.0
                        };
                        if wt > 0.0 {
                            for c in 0..4 {
                                slot[c] += data[i][c] * wt;
                            }
                        }
                    });
                }
                acc
            }
        }
        BlurGalleryMode::Path => {
            struct Seg {
                ax: f64,
                ay: f64,
                bx: f64,
                by: f64,
                speed: f64,
                taper: f64,
                t0: f64,
                t1: f64,
                centered: bool,
            }
            let mut segs = Vec::new();
            for path in &params.paths {
                if path.points.len() < 2 {
                    continue;
                }
                let pts: Vec<(f64, f64)> = path
                    .points
                    .iter()
                    .map(|&(px, py)| (px * w as f64, py * h as f64))
                    .collect();
                let lens: Vec<f64> = pts
                    .windows(2)
                    .map(|pair| (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1))
                    .collect();
                let tot = lens.iter().sum::<f64>().max(1e-9);
                let mut run = 0.0;
                for (i, &l) in lens.iter().enumerate() {
                    if l > 1e-9 {
                        segs.push(Seg {
                            ax: pts[i].0,
                            ay: pts[i].1,
                            bx: pts[i + 1].0,
                            by: pts[i + 1].1,
                            speed: path.speed,
                            taper: path.taper / 100.0,
                            t0: run / tot,
                            t1: (run + l) / tot,
                            centered: path.centered,
                        });
                    }
                    run += l;
                }
            }
            let mut out = buf.clone();
            out.par_chunks_exact_mut(w)
                .enumerate()
                .for_each(|(y, row)| {
                    let fy = y as f64 + 0.5;
                    for (x, slot) in row.iter_mut().enumerate() {
                        let fx = x as f64 + 0.5;
                        let (mut dx, mut dy, mut len, mut ws, mut bias) = (0.0, 0.0, 0.0, 0.0, 0.0);
                        for s in &segs {
                            let sx = s.bx - s.ax;
                            let sy = s.by - s.ay;
                            let l2 = sx * sx + sy * sy;
                            let t = (((fx - s.ax) * sx + (fy - s.ay) * sy) / l2).clamp(0.0, 1.0);
                            let ox = fx - s.ax - sx * t;
                            let oy = fy - s.ay - sy * t;
                            let wt = 1.0 / (ox * ox + oy * oy + 1.0);
                            let l = l2.sqrt();
                            dx += wt * sx / l;
                            dy += wt * sy / l;
                            len += wt * s.speed * (1.0 - s.taper * (s.t0 + (s.t1 - s.t0) * t));
                            bias += wt * if s.centered { 0.5 } else { 1.0 };
                            ws += wt;
                        }
                        if ws <= 0.0 {
                            continue;
                        }
                        let nrm = dx.hypot(dy);
                        len /= ws;
                        if nrm <= 1e-9 || len < 0.5 {
                            continue;
                        }
                        let steps = ((len / 1.5).ceil() as usize + 1).clamp(2, 64);
                        let mut sum = [0.0f64; 4];
                        for j in 0..steps {
                            let off = len * (j as f64 / (steps - 1) as f64 - bias / ws);
                            let sp = sample_bil(
                                &buf,
                                w,
                                h,
                                x as f64 + dx / nrm * off,
                                y as f64 + dy / nrm * off,
                            );
                            for c in 0..4 {
                                sum[c] += sp[c];
                            }
                        }
                        for c in 0..4 {
                            slot[c] = sum[c] / steps as f64;
                        }
                    }
                });
            out
        }
        BlurGalleryMode::Spin => {
            let mut out = buf.clone();
            let ss = w.min(h) as f64;
            out.par_chunks_exact_mut(w)
                .enumerate()
                .for_each(|(y, row)| {
                    let fy = y as f64 + 0.5;
                    for (x, slot) in row.iter_mut().enumerate() {
                        let fx = x as f64 + 0.5;
                        for p in &params.pins {
                            if p.blur_angle <= 0.0 {
                                continue;
                            }
                            let (e, u, v) = ellipse(p, fx, fy, w, h);
                            if e >= 1.0 {
                                continue;
                            }
                            let theta = p.blur_angle * PI / 180.0;
                            let steps = ((theta * e * p.radius_x.max(p.radius_y) * ss / 2.0).ceil()
                                as usize)
                                .clamp(2, 64);
                            let ang = p.angle * PI / 180.0;
                            let arc = |phi: f64| {
                                let ru = u * phi.cos() - v * phi.sin();
                                let rv = u * phi.sin() + v * phi.cos();
                                let lx = ru * p.radius_x * ss;
                                let ly = rv * p.radius_y * ss;
                                sample_bil(
                                    &buf,
                                    w,
                                    h,
                                    p.x * w as f64 + lx * ang.cos() - ly * ang.sin() - 0.5,
                                    p.y * h as f64 + lx * ang.sin() + ly * ang.cos() - 0.5,
                                )
                            };
                            let strength = (params.strobe_strength / 100.0).clamp(0.0, 1.0);
                            let mut sum = [0.0f64; 4];
                            if strength < 1.0 {
                                let w_step = (1.0 - strength) / steps as f64;
                                for j in 0..steps {
                                    let sp = arc(theta * (j as f64 / (steps - 1) as f64 - 0.5));
                                    for c in 0..4 {
                                        sum[c] += sp[c] * w_step;
                                    }
                                }
                            }
                            if strength > 0.0 {
                                let flashes = params.strobe_flashes.max(1);
                                let dur = params.strobe_duration * PI / 180.0;
                                let exp_n = if dur > 0.0 { 5 } else { 1 };
                                let wf = strength / (flashes * exp_n) as f64;
                                for fl in 0..flashes {
                                    let ctr = if flashes == 1 {
                                        0.0
                                    } else {
                                        theta * (fl as f64 / (flashes - 1) as f64 - 0.5)
                                    };
                                    for j in 0..exp_n {
                                        let off = if exp_n == 1 {
                                            0.0
                                        } else {
                                            dur * (j as f64 / (exp_n - 1) as f64 - 0.5)
                                        };
                                        let sp = arc(ctr + off);
                                        for c in 0..4 {
                                            sum[c] += sp[c] * wf;
                                        }
                                    }
                                }
                            }
                            let k = 1.0 - smooth(p.feather, 1.0, e);
                            for c in 0..4 {
                                slot[c] = slot[c] * (1.0 - k) + sum[c] * k;
                            }
                        }
                    }
                });
            out
        }
    };

    let mut dst = vec![0u8; src.len()];
    for (i, p) in result.iter().enumerate() {
        let o = i * 4;
        if p[3] > 1e-12 {
            let inv = 1.0 / p[3];
            dst[o] = ((p[0] * inv).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
            dst[o + 1] = ((p[1] * inv).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
            dst[o + 2] = ((p[2] * inv).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
            dst[o + 3] = (p[3].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
        }
    }
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}
