//! Complete Photoshop 2026 Liquify engine (all 15 Liquify tools + Face-Aware Liquify +
//! Keys bicubic displacement resampling) ported from Photato Build 1089 (`LiquifyField.swift`).

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiquifyTool {
    ForwardWarp,
    Reconstruct,
    Smooth,
    TwirlCw,
    TwirlCcw,
    Pucker,
    Bloat,
    PushLeft,
    Freeze,
    Thaw,
    LassoMask,
    ReconstructAll,
    FreezeAll,
    ThawAll,
    InvertFreeze,
}

impl LiquifyTool {
    pub fn is_global(self) -> bool {
        matches!(
            self,
            Self::ReconstructAll | Self::FreezeAll | Self::ThawAll | Self::InvertFreeze
        )
    }
    pub fn is_stationary(self) -> bool {
        matches!(
            self,
            Self::Reconstruct
                | Self::Smooth
                | Self::TwirlCw
                | Self::TwirlCcw
                | Self::Pucker
                | Self::Bloat
                | Self::Freeze
                | Self::Thaw
        )
    }
}

#[derive(Debug, Clone)]
pub struct LiquifyStroke {
    pub tool: LiquifyTool,
    pub size: f64,
    pub density: f64,
    pub pressure: f64,
    pub rate: f64,
    pub amount: Option<f64>,
    /// Points as `(x, y, pressure)` in image pixels.
    pub points: Vec<[f64; 3]>,
}

impl Default for LiquifyStroke {
    fn default() -> Self {
        Self {
            tool: LiquifyTool::ForwardWarp,
            size: 100.0,
            density: 50.0,
            pressure: 100.0,
            rate: 80.0,
            amount: None,
            points: Vec::new(),
        }
    }
}

/// Face-Aware Liquify parameters (normalized `-100..=100` sliders).
#[derive(Debug, Clone, Copy, Default)]
pub struct LiquifyFaceParams {
    pub face_rect: [f64; 4], // x, y, w, h in 0..=1
    pub eye_size: f64,
    pub eye_height: f64,
    pub eye_width: f64,
    pub eye_tilt: f64,
    pub eye_distance: f64,
    pub nose_height: f64,
    pub nose_width: f64,
    pub smile: f64,
    pub upper_lip: f64,
    pub lower_lip: f64,
    pub mouth_width: f64,
    pub mouth_height: f64,
    pub forehead: f64,
    pub chin_height: f64,
    pub jawline: f64,
    pub face_width: f64,
}

/// Inverse displacement mesh: output pixel `p` samples source at `p + d(p)`.
#[derive(Debug, Clone)]
pub struct LiquifyField {
    pub width: usize,
    pub height: usize,
    pub columns: usize,
    pub rows: usize,
    pub cell: f64,
    pub displacement: Vec<[f32; 2]>,
    pub freeze: Vec<f32>,
}

impl LiquifyField {
    pub fn new(width: usize, height: usize, cell: f64) -> Self {
        let spacing = if cell <= 0.0 {
            if width * height <= 4_200_000 {
                2.0
            } else {
                4.0
            }
        } else {
            cell.clamp(1.0, 64.0)
        };
        let columns = ((width as f64) / spacing).ceil() as usize + 2;
        let rows = ((height as f64) / spacing).ceil() as usize + 2;
        Self {
            width,
            height,
            columns,
            rows,
            cell: spacing,
            displacement: vec![[0.0, 0.0]; columns * rows],
            freeze: vec![0.0; columns * rows],
        }
    }

    pub fn is_identity(&self) -> bool {
        self.displacement
            .iter()
            .all(|&d| d[0] == 0.0 && d[1] == 0.0)
    }

    #[inline]
    fn node(&self, x: usize, y: usize) -> (f64, f64) {
        (0.5 + x as f64 * self.cell, 0.5 + y as f64 * self.cell)
    }

    fn bilinear(vals: &[[f32; 2]], w: usize, h: usize, x: f64, y: f64) -> (f64, f64) {
        if x <= -1.0 || y <= -1.0 || x >= w as f64 || y >= h as f64 {
            return (0.0, 0.0);
        }
        let cx = x.clamp(0.0, (w - 1) as f64);
        let cy = y.clamp(0.0, (h - 1) as f64);
        let i = (cx as usize).min(w.saturating_sub(2));
        let j = (cy as usize).min(h.saturating_sub(2));
        let fx = cx - i as f64;
        let fy = cy - j as f64;
        let a = vals[j * w + i];
        let b = vals[j * w + (i + 1).min(w - 1)];
        let c = vals[(j + 1).min(h - 1) * w + i];
        let d = vals[(j + 1).min(h - 1) * w + (i + 1).min(w - 1)];
        let tx = a[0] as f64 * (1.0 - fx) + b[0] as f64 * fx;
        let bx = c[0] as f64 * (1.0 - fx) + d[0] as f64 * fx;
        let ty = a[1] as f64 * (1.0 - fx) + b[1] as f64 * fx;
        let by = c[1] as f64 * (1.0 - fx) + d[1] as f64 * fx;
        (tx * (1.0 - fy) + bx * fy, ty * (1.0 - fy) + by * fy)
    }

    pub fn sample(&self, x: f64, y: f64) -> (f64, f64) {
        Self::bilinear(
            &self.displacement,
            self.columns,
            self.rows,
            (x - 0.5) / self.cell,
            (y - 0.5) / self.cell,
        )
    }

    #[inline]
    fn cubic_weights(t: f64) -> [f64; 4] {
        let a = t * t;
        let b = a * t;
        [
            -0.5 * b + a - 0.5 * t,
            1.5 * b - 2.5 * a + 1.0,
            -1.5 * b + 2.0 * a + 0.5 * t,
            0.5 * b - 0.5 * a,
        ]
    }

    pub fn cubic_sample(&self, x: f64, y: f64) -> (f64, f64) {
        if !x.is_finite() || !y.is_finite() {
            return (0.0, 0.0);
        }
        let gx = (x - 0.5) / self.cell;
        let gy = (y - 0.5) / self.cell;
        let ix = gx.floor() as i32;
        let iy = gy.floor() as i32;
        let wx = Self::cubic_weights(gx - gx.floor());
        let wy = Self::cubic_weights(gy - gy.floor());
        let mut rx = 0.0;
        let mut ry = 0.0;
        for (j, &wyj) in wy.iter().enumerate() {
            let yy = (iy - 1 + j as i32).clamp(0, self.rows as i32 - 1) as usize;
            for (i, &wxi) in wx.iter().enumerate() {
                let xx = (ix - 1 + i as i32).clamp(0, self.columns as i32 - 1) as usize;
                let d = self.displacement[yy * self.columns + xx];
                let wt = wxi * wyj;
                rx += d[0] as f64 * wt;
                ry += d[1] as f64 * wt;
            }
        }
        (rx, ry)
    }

    pub fn apply_stroke(&mut self, s: &LiquifyStroke) {
        match s.tool {
            LiquifyTool::FreezeAll => self.freeze.fill(1.0),
            LiquifyTool::ThawAll => self.freeze.fill(0.0),
            LiquifyTool::InvertFreeze => {
                for f in &mut self.freeze {
                    *f = 1.0 - *f;
                }
            }
            LiquifyTool::ReconstructAll => {
                let k = (s.amount.unwrap_or(100.0) / 100.0) as f32;
                for (d, &f) in self.displacement.iter_mut().zip(self.freeze.iter()) {
                    let keep = 1.0 - k * (1.0 - f);
                    d[0] *= keep;
                    d[1] *= keep;
                }
            }
            LiquifyTool::LassoMask => self.apply_lasso(s),
            _ => {
                let Some(&first) = s.points.first() else {
                    return;
                };
                if s.tool.is_stationary() {
                    self.dab(s, (first[0], first[1]), (0.0, 0.0), first[2]);
                }
                for pair in s.points.windows(2) {
                    self.segment(s, pair[0], pair[1]);
                }
            }
        }
    }

    fn apply_lasso(&mut self, s: &LiquifyStroke) {
        if s.points.len() < 3 {
            return;
        }
        let min_y = s.points.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
        let max_y = s.points.iter().map(|p| p[1]).fold(f64::MIN, f64::max);
        let lower = (((min_y - 0.5) / self.cell).ceil() as i32).max(0) as usize;
        let upper = (((max_y - 0.5) / self.cell).floor() as i32).min(self.rows as i32 - 1);
        if (lower as i32) > upper {
            return;
        }
        let val = if s.amount.unwrap_or(1.0) > 0.5 {
            1.0
        } else {
            0.0
        };
        for j in lower..=(upper as usize) {
            let y = self.node(0, j).1;
            let mut xs = Vec::new();
            let mut last = *s.points.last().unwrap();
            for &p in &s.points {
                if (p[1] > y) != (last[1] > y) {
                    xs.push(p[0] + (y - p[1]) * (last[0] - p[0]) / (last[1] - p[1]));
                }
                last = p;
            }
            xs.sort_by(|a, b| a.total_cmp(b));
            for pair in xs.chunks_exact(2) {
                let start = (((pair[0] - 0.5) / self.cell).ceil() as i32).max(0) as usize;
                let end =
                    (((pair[1] - 0.5) / self.cell).ceil() as i32 - 1).min(self.columns as i32 - 1);
                if (start as i32) <= end {
                    for i in start..=(end as usize) {
                        self.freeze[j * self.columns + i] = val;
                    }
                }
            }
        }
    }

    fn segment(&mut self, s: &LiquifyStroke, a: [f64; 3], b: [f64; 3]) {
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = dx.hypot(dy);
        if len == 0.0 {
            if s.tool.is_stationary() {
                self.dab(s, (b[0], b[1]), (0.0, 0.0), b[2]);
            }
            return;
        }
        let steps = ((len / (s.size * 0.1).max(0.5)).ceil() as usize).clamp(1, 50_000);
        let mx = dx / steps as f64;
        let my = dy / steps as f64;
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let cx = a[0] + dx * t;
            let cy = a[1] + dy * t;
            let center = if s.tool.is_stationary() {
                (cx, cy)
            } else {
                (cx - mx, cy - my)
            };
            self.dab(s, center, (mx, my), a[2] + (b[2] - a[2]) * t);
        }
    }

    fn dab(&mut self, s: &LiquifyStroke, c: (f64, f64), delta: (f64, f64), pt_press: f64) {
        if s.tool == LiquifyTool::LassoMask || s.tool.is_global() {
            return;
        }
        let r = (s.size * 0.5).max(1.0);
        let strength = (s.pressure / 100.0) * pt_press;
        let rate = s.rate / 100.0;
        let density = s.density / 100.0;
        if strength <= 0.0 {
            return;
        }
        let i0 = (((c.0 - r - 0.5) / self.cell).floor() as i32).max(0) as usize;
        let j0 = (((c.1 - r - 0.5) / self.cell).floor() as i32).max(0) as usize;
        let i1 = (((c.0 + r - 0.5) / self.cell).ceil() as i32).min(self.columns as i32 - 1);
        let j1 = (((c.1 + r - 0.5) / self.cell).ceil() as i32).min(self.rows as i32 - 1);
        if (i0 as i32) > i1 || (j0 as i32) > j1 {
            return;
        }
        let i1 = i1 as usize;
        let j1 = j1 as usize;
        let margin = ((delta.0.abs().max(delta.1.abs()) + r * 0.2) / self.cell).ceil() as usize + 2;
        let sx = i0.saturating_sub(margin);
        let sy = j0.saturating_sub(margin);
        let ex = (i1 + margin).min(self.columns - 1);
        let ey = (j1 + margin).min(self.rows - 1);
        let sw = ex - sx + 1;
        let sh = ey - sy + 1;
        let mut snap = Vec::with_capacity(sw * sh);
        for j in sy..=ey {
            snap.extend_from_slice(
                &self.displacement[j * self.columns + sx..=j * self.columns + ex],
            );
        }
        let mut writes: Vec<(usize, [f32; 2], f32)> =
            Vec::with_capacity((i1 - i0 + 1) * (j1 - j0 + 1));
        for j in j0..=j1 {
            for i in i0..=i1 {
                let p = self.node(i, j);
                let diff = (p.0 - c.0, p.1 - c.1);
                let dist = (diff.0 * diff.0 + diff.1 * diff.1) / (r * r);
                if dist >= 1.0 {
                    continue;
                }
                let fall = 1.0 - density + density * (1.0 - dist) * (1.0 - dist);
                let idx = j * self.columns + i;
                let raw = strength * fall;
                if matches!(s.tool, LiquifyTool::Freeze | LiquifyTool::Thaw) {
                    let f = (self.freeze[idx] as f64
                        + if s.tool == LiquifyTool::Freeze {
                            raw
                        } else {
                            -raw
                        })
                    .clamp(0.0, 1.0) as f32;
                    writes.push((idx, self.displacement[idx], f));
                    continue;
                }
                let k = raw * (1.0 - self.freeze[idx] as f64);
                if k <= 0.0 {
                    continue;
                }
                let cur = self.displacement[idx];
                let val = match s.tool {
                    LiquifyTool::Reconstruct => {
                        let f = (1.0 - k * (0.1 + 0.4 * rate)) as f32;
                        [cur[0] * f, cur[1] * f]
                    }
                    LiquifyTool::Smooth => {
                        let mut mx = 0.0f32;
                        let mut my = 0.0f32;
                        for (dx, dy) in [
                            (-1, 0),
                            (1, 0),
                            (0, -1),
                            (0, 1),
                            (-1, -1),
                            (1, -1),
                            (-1, 1),
                            (1, 1),
                        ] {
                            let xx = (i as i32 - sx as i32 + dx).clamp(0, sw as i32 - 1) as usize;
                            let yy = (j as i32 - sy as i32 + dy).clamp(0, sh as i32 - 1) as usize;
                            mx += snap[yy * sw + xx][0] / 8.0;
                            my += snap[yy * sw + xx][1] / 8.0;
                        }
                        let f = (k * (0.1 + 0.4 * rate)) as f32;
                        [cur[0] + (mx - cur[0]) * f, cur[1] + (my - cur[1]) * f]
                    }
                    _ => {
                        let q = match s.tool {
                            LiquifyTool::ForwardWarp => (p.0 - delta.0 * k, p.1 - delta.1 * k),
                            LiquifyTool::PushLeft => (p.0 - k * delta.1, p.1 + k * delta.0),
                            LiquifyTool::TwirlCw | LiquifyTool::TwirlCcw => {
                                let th = -k
                                    * rate
                                    * 0.12
                                    * if s.tool == LiquifyTool::TwirlCw {
                                        1.0
                                    } else {
                                        -1.0
                                    };
                                let (sn, cs) = (th.sin(), th.cos());
                                (
                                    c.0 + diff.0 * cs - diff.1 * sn,
                                    c.1 + diff.0 * sn + diff.1 * cs,
                                )
                            }
                            LiquifyTool::Pucker => (
                                c.0 + diff.0 * (1.0 + k * rate * 0.06),
                                c.1 + diff.1 * (1.0 + k * rate * 0.06),
                            ),
                            _ => (
                                c.0 + diff.0 * (1.0 - k * rate * 0.06),
                                c.1 + diff.1 * (1.0 - k * rate * 0.06),
                            ),
                        };
                        let gx = (q.0 - p.0) / self.cell + i as f64;
                        let gy = (q.1 - p.1) / self.cell + j as f64;
                        let lx = gx - sx as f64;
                        let ly = gy - sy as f64;
                        let prev = if lx >= 0.0
                            && ly >= 0.0
                            && lx <= (sw - 1) as f64
                            && ly <= (sh - 1) as f64
                        {
                            Self::bilinear(&snap, sw, sh, lx, ly)
                        } else {
                            Self::bilinear(&self.displacement, self.columns, self.rows, gx, gy)
                        };
                        [(q.0 + prev.0 - p.0) as f32, (q.1 + prev.1 - p.1) as f32]
                    }
                };
                writes.push((idx, val, self.freeze[idx]));
            }
        }
        for (i, d, f) in writes {
            self.displacement[i] = d;
            self.freeze[i] = f;
        }
    }

    pub fn apply_face(&mut self, face: &LiquifyFaceParams) {
        let bx = (face.face_rect[0] + face.face_rect[2] * 0.5) * self.width as f64;
        let by = (face.face_rect[1] + face.face_rect[3] * 0.5) * self.height as f64;
        let bw = (face.face_rect[2] * self.width as f64).max(8.0);
        let bh = (face.face_rect[3] * self.height as f64).max(8.0);
        for &side in &[-1.0f64, 1.0] {
            let ex = bx + side * bw * 0.22;
            let ey = by - bh * 0.12;
            let sz = face.eye_size / 100.0;
            self.warp_feature(
                (ex, ey),
                (bw * 0.26, bh * 0.16),
                (
                    1.0 + 0.35 * (sz + face.eye_width / 100.0),
                    1.0 + 0.35 * (sz + face.eye_height / 100.0),
                ),
                (face.eye_distance / 100.0 * bw * 0.1 * side, 0.0),
                face.eye_tilt / 100.0 * std::f64::consts::PI / 12.0,
            );
        }
        self.warp_feature(
            (bx, by + bh * 0.04),
            (bw * 0.25, bh * 0.25),
            (
                1.0 + face.nose_width / 250.0,
                1.0 + face.nose_height / 250.0,
            ),
            (0.0, 0.0),
            0.0,
        );
        let my = by + bh * 0.26;
        self.warp_feature(
            (bx, my),
            (bw * 0.36, bh * 0.18),
            (
                1.0 + face.mouth_width / 250.0,
                1.0 + face.mouth_height / 250.0,
            ),
            (0.0, 0.0),
            0.0,
        );
        for &dir in &[-1.0f64, 1.0] {
            self.warp_feature(
                (bx + dir * bw * 0.16, my),
                (bw * 0.18, bh * 0.14),
                (1.0, 1.0),
                (0.0, -face.smile / 100.0 * bh * 0.04),
                0.0,
            );
        }
        self.warp_feature(
            (bx, by),
            (bw * 0.75, bh * 0.75),
            (1.0 + face.face_width / 500.0, 1.0),
            (0.0, 0.0),
            0.0,
        );
        self.warp_feature(
            (bx, by + bh * 0.28),
            (bw * 0.65, bh * 0.35),
            (1.0 + face.jawline / 400.0, 1.0),
            (0.0, 0.0),
            0.0,
        );
        self.warp_feature(
            (bx, by + bh * 0.42),
            (bw * 0.55, bh * 0.28),
            (1.0, 1.0),
            (0.0, face.chin_height / 100.0 * bh * 0.1),
            0.0,
        );
        self.warp_feature(
            (bx, by - bh * 0.38),
            (bw * 0.60, bh * 0.35),
            (1.0, 1.0),
            (0.0, -face.forehead / 100.0 * bh * 0.1),
            0.0,
        );
    }

    fn warp_feature(
        &mut self,
        center: (f64, f64),
        radius: (f64, f64),
        scale: (f64, f64),
        shift: (f64, f64),
        angle: f64,
    ) {
        if (scale.0 - 1.0).abs() < 1e-6
            && (scale.1 - 1.0).abs() < 1e-6
            && shift.0 == 0.0
            && shift.1 == 0.0
            && angle == 0.0
        {
            return;
        }
        let rx = radius.0.max(1.0);
        let ry = radius.1.max(1.0);
        let x0 = (((center.0 - rx - 0.5) / self.cell).floor() as i32).max(0) as usize;
        let x1 = (((center.0 + rx - 0.5) / self.cell).ceil() as i32).min(self.columns as i32 - 1);
        let y0 = (((center.1 - ry - 0.5) / self.cell).floor() as i32).max(0) as usize;
        let y1 = (((center.1 + ry - 0.5) / self.cell).ceil() as i32).min(self.rows as i32 - 1);
        if (x0 as i32) > x1 || (y0 as i32) > y1 {
            return;
        }
        let mut writes = Vec::new();
        for y in y0..=(y1 as usize) {
            for x in x0..=(x1 as usize) {
                let p = self.node(x, y);
                let dx = p.0 - center.0;
                let dy = p.1 - center.1;
                let t = dx * dx / (rx * rx) + dy * dy / (ry * ry);
                let i = y * self.columns + x;
                if t >= 1.0 || self.freeze[i] >= 1.0 {
                    continue;
                }
                let wt = (1.0 - t) * (1.0 - t) * (1.0 - self.freeze[i] as f64);
                let vx = (dx - shift.0) / scale.0;
                let vy = (dy - shift.1) / scale.1;
                let qx = center.0 + vx * (-angle).cos() - vy * (-angle).sin();
                let qy = center.1 + vx * (-angle).sin() + vy * (-angle).cos();
                let fx = p.0 + (qx - p.0) * wt;
                let fy = p.1 + (qy - p.1) * wt;
                let old = self.sample(fx, fy);
                writes.push((i, [(fx + old.0 - p.0) as f32, (fy + old.1 - p.1) as f32]));
            }
        }
        for (i, d) in writes {
            self.displacement[i] = d;
        }
    }

    pub fn render(&self, surface: &Surface) -> Surface {
        let w = surface.width() as usize;
        let h = surface.height() as usize;
        if w == 0 || h == 0 || self.is_identity() {
            return surface.clone();
        }
        if surface.depth() != PixelDepth::U8 {
            let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
            return self
                .render(&u8_in)
                .converted(surface.depth(), surface.color_encoding());
        }
        let src = surface.bytes();
        let sx = w as f64 / self.width.max(1) as f64;
        let sy = h as f64 / self.height.max(1) as f64;
        let mut dst = vec![0u8; src.len()];
        dst.par_chunks_exact_mut(w * 4)
            .enumerate()
            .for_each(|(y, out_row)| {
                for x in 0..w {
                    let px = (x as f64 + 0.5) / sx;
                    let py = (y as f64 + 0.5) / sy;
                    let off = self.cubic_sample(px, py);
                    let o = x * 4;
                    if off.0 == 0.0 && off.1 == 0.0 {
                        let si = (y * w + x) * 4;
                        out_row[o..o + 4].copy_from_slice(&src[si..si + 4]);
                        continue;
                    }
                    let u = x as f64 + off.0 * sx;
                    let v = y as f64 + off.1 * sy;
                    let ix = u.floor() as i32;
                    let iy = v.floor() as i32;
                    let wx = Self::cubic_weights(u - u.floor());
                    let wy = Self::cubic_weights(v - v.floor());
                    let mut sum = [0.0f64; 4];
                    for (j, &wyj) in wy.iter().enumerate() {
                        let yy = (iy - 1 + j as i32).clamp(0, h as i32 - 1) as usize;
                        for (i, &wxi) in wx.iter().enumerate() {
                            let xx = (ix - 1 + i as i32).clamp(0, w as i32 - 1) as usize;
                            let si = (yy * w + xx) * 4;
                            let wt = wxi * wyj;
                            let a = src[si + 3] as f64 / 255.0;
                            sum[0] += (src[si] as f64 / 255.0) * a * wt;
                            sum[1] += (src[si + 1] as f64 / 255.0) * a * wt;
                            sum[2] += (src[si + 2] as f64 / 255.0) * a * wt;
                            sum[3] += a * wt;
                        }
                    }
                    let a = sum[3].clamp(0.0, 1.0);
                    if a <= 1e-12 {
                        out_row[o..o + 4].fill(0);
                    } else {
                        out_row[o] = ((sum[0] / a).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                        out_row[o + 1] = ((sum[1] / a).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                        out_row[o + 2] = ((sum[2] / a).clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                        out_row[o + 3] = (a * 255.0 + 0.5).floor() as u8;
                    }
                }
            });
        Surface::from_rgba8(surface.width(), surface.height(), dst)
            .unwrap_or_else(|_| surface.clone())
    }
}
