//! Shared pure-Rust interactive Photoshop studio widgets & panel engines for Russet
//! (rendered natively across macOS AppKit, Windows Win32, and Linux GTK4):
//!
//! 1. **Interactive Curves Spline Studio** (live 256-bin histogram + draggable spline control points)
//! 2. **Interactive Levels Histogram Studio** (live 256-bin histogram + draggable Black/Gamma/White handles)
//! 3. **Interactive Multi-Stop Gradient Editor** (live gradient bar + draggable color/opacity stops + presets)
//! 4. **Interactive Channels Panel** (RGB / R / G / B visibility & soloing, Alpha channels, Quick Mask)
//! 5. **Interactive Actions Panel** (built-in & loaded `.atn` sets played via calibrated `atn_player`)

use russet_core::{
    AtnAction, AtnActionSet, AtnStep, Document, GradientColorStop, GradientDefinition,
    GradientInterpolationMethod, GradientOpacityStop, PsDescriptor, PsValue, Surface,
};
use russet_imaging::{
    build_curve_lut8, play_atn_action, CurveChannel, CurvePoint, CurvesParams, GradientStop,
    LevelsChannel, LevelsParams,
};
use std::collections::{BTreeMap, BTreeSet};

/// Identifies which interactive custom canvas renders inside a `DialogControl::InteractiveCanvas`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InteractiveCanvasKind {
    CurvesGraph,
    LevelsHistogram,
    GradientBar,
    ColorRangeMatte,
    AnchorGrid3x3,
}

// ============================================================================
// Software RGBA8 drawing primitives (anti-aliased lines, circles, rects, triangles)
// ============================================================================

struct Canvas2D {
    w: usize,
    h: usize,
    buf: Vec<u8>,
}

impl Canvas2D {
    fn new(w: u32, h: u32, bg: [u8; 4]) -> Self {
        let count = (w as usize) * (h as usize);
        let mut buf = vec![0u8; count * 4];
        for px in buf.chunks_exact_mut(4) {
            px.copy_from_slice(&bg);
        }
        Self {
            w: w as usize,
            h: h as usize,
            buf,
        }
    }

    #[inline]
    fn blend_px(&mut self, x: i32, y: i32, col: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let o = (y as usize * self.w + x as usize) * 4;
        let a = col[3] as u32;
        if a == 255 {
            self.buf[o..o + 4].copy_from_slice(&col);
        } else if a > 0 {
            let inv = 255 - a;
            self.buf[o] = ((col[0] as u32 * a + self.buf[o] as u32 * inv + 127) / 255) as u8;
            self.buf[o + 1] =
                ((col[1] as u32 * a + self.buf[o + 1] as u32 * inv + 127) / 255) as u8;
            self.buf[o + 2] =
                ((col[2] as u32 * a + self.buf[o + 2] as u32 * inv + 127) / 255) as u8;
            self.buf[o + 3] = 255;
        }
    }

    fn fill_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, col: [u8; 4]) {
        let lx = x0.max(0).min(self.w as i32);
        let rx = x1.max(0).min(self.w as i32);
        let ty = y0.max(0).min(self.h as i32);
        let by = y1.max(0).min(self.h as i32);
        for y in ty..by {
            for x in lx..rx {
                self.blend_px(x, y, col);
            }
        }
    }

    fn stroke_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, col: [u8; 4]) {
        self.fill_rect(x0, y0, x1, y0 + 1, col);
        self.fill_rect(x0, y1 - 1, x1, y1, col);
        self.fill_rect(x0, y0, x0 + 1, y1, col);
        self.fill_rect(x1 - 1, y0, x1, y1, col);
    }

    fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, col: [u8; 4]) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
        let r = (thickness * 0.5).max(0.5);
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let cx = x0 + dx * t;
            let cy = y0 + dy * t;
            let ix0 = (cx - r - 1.0).floor() as i32;
            let ix1 = (cx + r + 1.0).ceil() as i32;
            let iy0 = (cy - r - 1.0).floor() as i32;
            let iy1 = (cy + r + 1.0).ceil() as i32;
            for py in iy0..=iy1 {
                for px in ix0..=ix1 {
                    let dist = ((px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy) - r).max(0.0);
                    if dist < 1.0 {
                        let a = ((1.0 - dist) * col[3] as f32).round() as u8;
                        self.blend_px(px, py, [col[0], col[1], col[2], a]);
                    }
                }
            }
        }
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, col: [u8; 4]) {
        let x0 = (cx - radius - 1.0).floor() as i32;
        let x1 = (cx + radius + 1.0).ceil() as i32;
        let y0 = (cy - radius - 1.0).floor() as i32;
        let y1 = (cy + radius + 1.0).ceil() as i32;
        for py in y0..=y1 {
            for px in x0..=x1 {
                let d = (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy);
                if d <= radius + 0.75 {
                    let cov = (radius + 0.75 - d).clamp(0.0, 1.0);
                    let a = (cov * col[3] as f32).round() as u8;
                    self.blend_px(px, py, [col[0], col[1], col[2], a]);
                }
            }
        }
    }

    fn fill_triangle_up(
        &mut self,
        cx: i32,
        top_y: i32,
        half_w: i32,
        height: i32,
        col: [u8; 4],
        border: [u8; 4],
    ) {
        for dy in 0..height {
            let span = (dy * half_w) / height.max(1);
            let y = top_y + dy;
            for x in (cx - span)..=(cx + span) {
                let is_edge = dy == height - 1 || x == cx - span || x == cx + span;
                self.blend_px(x, y, if is_edge { border } else { col });
            }
        }
    }

    fn fill_triangle_down(
        &mut self,
        cx: i32,
        bot_y: i32,
        half_w: i32,
        height: i32,
        col: [u8; 4],
        border: [u8; 4],
    ) {
        for dy in 0..height {
            let span = (dy * half_w) / height.max(1);
            let y = bot_y - dy;
            for x in (cx - span)..=(cx + span) {
                let is_edge = dy == height - 1 || x == cx - span || x == cx + span;
                self.blend_px(x, y, if is_edge { border } else { col });
            }
        }
    }
}

// ============================================================================
// 1. Live 256-Bin Histogram (RGB + Luma)
// ============================================================================

#[derive(Debug, Clone)]
pub struct Histogram256 {
    pub luma: [u32; 256],
    pub r: [u32; 256],
    pub g: [u32; 256],
    pub b: [u32; 256],
    pub max_luma: u32,
    pub max_r: u32,
    pub max_g: u32,
    pub max_b: u32,
}

impl Default for Histogram256 {
    fn default() -> Self {
        let mut luma = [0u32; 256];
        for (i, slot) in luma.iter_mut().enumerate() {
            let t = (i as f32 - 128.0) / 56.0;
            *slot = (100.0 * (-t * t).exp()) as u32;
        }
        Self {
            luma,
            r: luma,
            g: luma,
            b: luma,
            max_luma: 100,
            max_r: 100,
            max_g: 100,
            max_b: 100,
        }
    }
}

impl Histogram256 {
    pub fn from_surface(surface: &Surface) -> Self {
        let mut luma = [0u32; 256];
        let mut r = [0u32; 256];
        let mut g = [0u32; 256];
        let mut b = [0u32; 256];
        let bytes = surface.bytes();
        // Subsample large canvases smoothly so histogram updates stay < 1 ms.
        let total_px = bytes.len() / 4;
        let stride_px = (total_px / 65_536).max(1);
        for idx in (0..total_px).step_by(stride_px) {
            let o = idx * 4;
            if bytes[o + 3] == 0 {
                continue;
            }
            let rv = bytes[o] as usize;
            let gv = bytes[o + 1] as usize;
            let bv = bytes[o + 2] as usize;
            let lv = ((77 * rv + 150 * gv + 29 * bv + 128) >> 8).min(255);
            r[rv] += 1;
            g[gv] += 1;
            b[bv] += 1;
            luma[lv] += 1;
        }
        // Ignore extreme 0/255 clipping spikes for nice visual scaling if interior bins exist
        let peak = |bins: &[u32; 256]| -> u32 {
            let inner = bins[2..254].iter().copied().max().unwrap_or(0);
            if inner > 0 {
                inner
            } else {
                bins.iter().copied().max().unwrap_or(1).max(1)
            }
        };
        Self {
            max_luma: peak(&luma),
            max_r: peak(&r),
            max_g: peak(&g),
            max_b: peak(&b),
            luma,
            r,
            g,
            b,
        }
    }

    pub fn channel_bins(&self, ch: usize) -> (&[u32; 256], u32, [u8; 4]) {
        match ch {
            1 => (&self.r, self.max_r, [215, 76, 76, 150]),
            2 => (&self.g, self.max_g, [76, 200, 108, 150]),
            3 => (&self.b, self.max_b, [84, 146, 240, 150]),
            _ => (&self.luma, self.max_luma, [132, 138, 150, 145]),
        }
    }
}

// ============================================================================
// 2. Interactive Curves Spline Studio
// ============================================================================

#[derive(Debug, Clone)]
pub struct CurvesStudioState {
    pub channel: usize, // 0=RGB, 1=Red, 2=Green, 3=Blue
    /// Normalized `(x, y)` control points in `0.0..=1.0` per channel `[RGB, R, G, B]`.
    pub points: [Vec<(f32, f32)>; 4],
    pub selected_idx: Option<usize>,
    pub dragging: bool,
    pub histogram: Histogram256,
}

impl Default for CurvesStudioState {
    fn default() -> Self {
        let linear = vec![(0.0, 0.0), (1.0, 1.0)];
        Self {
            channel: 0,
            points: [linear.clone(), linear.clone(), linear.clone(), linear],
            selected_idx: None,
            dragging: false,
            histogram: Histogram256::default(),
        }
    }
}

impl CurvesStudioState {
    pub fn reset_channel(&mut self) {
        let ch = self.channel.min(3);
        self.points[ch] = vec![(0.0, 0.0), (1.0, 1.0)];
        self.selected_idx = None;
        self.dragging = false;
    }

    pub fn reset_all(&mut self) {
        for pts in &mut self.points {
            *pts = vec![(0.0, 0.0), (1.0, 1.0)];
        }
        self.selected_idx = None;
        self.dragging = false;
    }

    pub fn active_points(&self) -> &[(f32, f32)] {
        &self.points[self.channel.min(3)]
    }

    pub fn to_curves_params(&self) -> CurvesParams {
        let make_ch = |pts: &[(f32, f32)]| -> CurveChannel {
            let mut sorted = pts.to_vec();
            sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
            CurveChannel {
                points: sorted
                    .into_iter()
                    .map(|(x, y)| CurvePoint {
                        input: (x.clamp(0.0, 1.0) * 255.0).round() as u8,
                        output: (y.clamp(0.0, 1.0) * 255.0).round() as u8,
                    })
                    .collect(),
            }
        };
        CurvesParams {
            rgb: make_ch(&self.points[0]),
            red: make_ch(&self.points[1]),
            green: make_ch(&self.points[2]),
            blue: make_ch(&self.points[3]),
        }
    }

    pub fn sync_from_slider_values(
        &mut self,
        channel: usize,
        shadow: f64,
        midtone: f64,
        highlight: f64,
    ) {
        self.channel = channel.min(3);
        let ch = self.channel;
        // Only overwrite if user hasn't added custom multi-point curves beyond default 2/3-point
        if self.points[ch].len() <= 3 {
            let sh = (64.0 + shadow).clamp(0.0, 255.0) as f32 / 255.0;
            let mid = (128.0 + midtone).clamp(0.0, 255.0) as f32 / 255.0;
            let hi = (192.0 + highlight).clamp(0.0, 255.0) as f32 / 255.0;
            if shadow.abs() > 0.5 || midtone.abs() > 0.5 || highlight.abs() > 0.5 {
                self.points[ch] = vec![(0.0, 0.0), (0.25, sh), (0.50, mid), (0.75, hi), (1.0, 1.0)];
            }
        }
    }

    fn plot_rect(w: u32, h: u32) -> (f32, f32, f32, f32) {
        let pad_l = 12.0;
        let pad_r = 12.0;
        let pad_t = 10.0;
        let pad_b = 14.0;
        (
            pad_l,
            pad_t,
            (w as f32 - pad_l - pad_r).max(16.0),
            (h as f32 - pad_t - pad_b).max(16.0),
        )
    }

    pub fn pointer_down(&mut self, x: f32, y: f32, w: u32, h: u32) -> bool {
        let (rx, ry, rw, rh) = Self::plot_rect(w, h);
        let nx = ((x - rx) / rw).clamp(0.0, 1.0);
        let ny = (1.0 - (y - ry) / rh).clamp(0.0, 1.0);
        let ch = self.channel.min(3);

        // Hit-test existing control points (10px radius)
        let mut best: Option<(usize, f32)> = None;
        for (i, &(px, py)) in self.points[ch].iter().enumerate() {
            let sx = rx + px * rw;
            let sy = ry + (1.0 - py) * rh;
            let d = (x - sx).hypot(y - sy);
            if d <= 10.0 && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((i, d));
            }
        }
        if let Some((idx, _)) = best {
            self.selected_idx = Some(idx);
            self.dragging = true;
            return true;
        }

        // Add new interior control point (up to 14 points like Photoshop)
        if self.points[ch].len() < 14 {
            self.points[ch].push((nx, ny));
            self.points[ch].sort_by(|a, b| a.0.total_cmp(&b.0));
            let idx = self.points[ch]
                .iter()
                .position(|&(px, py)| (px - nx).abs() < 1e-4 && (py - ny).abs() < 1e-4)
                .unwrap_or(0);
            self.selected_idx = Some(idx);
            self.dragging = true;
            return true;
        }
        false
    }

    pub fn pointer_drag(&mut self, x: f32, y: f32, w: u32, h: u32) -> bool {
        if !self.dragging {
            return false;
        }
        let Some(idx) = self.selected_idx else {
            return false;
        };
        let ch = self.channel.min(3);
        if idx >= self.points[ch].len() {
            return false;
        }
        let (rx, ry, rw, rh) = Self::plot_rect(w, h);
        let nx = ((x - rx) / rw).clamp(0.0, 1.0);
        let ny = (1.0 - (y - ry) / rh).clamp(0.0, 1.0);

        // Endpoints stay monotonic against neighbors; interior points stay strictly between neighbors
        let len = self.points[ch].len();
        let min_x = if idx == 0 {
            0.0
        } else {
            self.points[ch][idx - 1].0 + 0.015
        };
        let max_x = if idx + 1 >= len {
            1.0
        } else {
            self.points[ch][idx + 1].0 - 0.015
        };
        self.points[ch][idx] = (nx.clamp(min_x, max_x.max(min_x)), ny);
        true
    }

    pub fn pointer_up(&mut self) {
        self.dragging = false;
    }

    pub fn remove_selected_point(&mut self) -> bool {
        let ch = self.channel.min(3);
        if let Some(idx) = self.selected_idx {
            let len = self.points[ch].len();
            if len > 2 && idx > 0 && idx + 1 < len {
                self.points[ch].remove(idx);
                self.selected_idx = None;
                return true;
            }
        }
        false
    }

    /// Renders Photoshop's interactive Curves graph (grid + live histogram + smooth spline + handles).
    pub fn render_rgba8(&self, w: u32, h: u32) -> Vec<u8> {
        let mut c = Canvas2D::new(w, h, [28, 28, 30, 255]);
        let (rx, ry, rw, rh) = Self::plot_rect(w, h);
        let ix0 = rx.round() as i32;
        let iy0 = ry.round() as i32;
        let ix1 = (rx + rw).round() as i32;
        let iy1 = (ry + rh).round() as i32;

        // Plot interior background
        c.fill_rect(ix0, iy0, ix1, iy1, [36, 36, 39, 255]);

        // Live 256-bin histogram backdrop
        let (bins, peak, hcol) = self.histogram.channel_bins(self.channel);
        let peak_f = (peak as f32).max(1.0);
        for px in ix0..ix1 {
            let bin = (((px - ix0) as f32 / rw.max(1.0)) * 255.0).round() as usize;
            let norm = (bins[bin.min(255)] as f32 / peak_f).min(1.0);
            let bar_h = (norm * rh * 0.88).round() as i32;
            if bar_h > 0 {
                c.fill_rect(px, iy1 - bar_h, px + 1, iy1, hcol);
            }
        }

        // 4x4 Photoshop grid + subtle diagonal baseline
        for g in 1..4 {
            let gx = (rx + rw * (g as f32 / 4.0)).round() as i32;
            let gy = (ry + rh * (g as f32 / 4.0)).round() as i32;
            c.fill_rect(gx, iy0, gx + 1, iy1, [64, 64, 70, 170]);
            c.fill_rect(ix0, gy, ix1, gy + 1, [64, 64, 70, 170]);
        }
        c.draw_line(rx, ry + rh, rx + rw, ry, 1.0, [95, 95, 104, 150]);

        // Smooth calibrated Photoshop spline LUT curve
        let params = self.to_curves_params();
        let ch_curve = match self.channel {
            1 => &params.red,
            2 => &params.green,
            3 => &params.blue,
            _ => &params.rgb,
        };
        let lut = build_curve_lut8(ch_curve);
        let curve_col = match self.channel {
            1 => [244, 96, 96, 255],
            2 => [88, 224, 128, 255],
            3 => [98, 168, 255, 255],
            _ => [240, 244, 250, 255],
        };
        let mut prev_x = rx;
        let mut prev_y = ry + rh * (1.0 - lut[0] as f32 / 255.0);
        for (i, &val) in lut.iter().enumerate().skip(1) {
            let nx = rx + rw * (i as f32 / 255.0);
            let ny = ry + rh * (1.0 - val as f32 / 255.0);
            c.draw_line(prev_x, prev_y, nx, ny, 2.0, curve_col);
            prev_x = nx;
            prev_y = ny;
        }

        // Control point handles
        for (i, &(px, py)) in self.active_points().iter().enumerate() {
            let sx = rx + px * rw;
            let sy = ry + (1.0 - py) * rh;
            let is_sel = self.selected_idx == Some(i);
            c.fill_circle(sx, sy, if is_sel { 5.5 } else { 4.2 }, [20, 20, 22, 255]);
            c.fill_circle(
                sx,
                sy,
                if is_sel { 4.2 } else { 3.0 },
                if is_sel {
                    [20, 115, 230, 255]
                } else {
                    [242, 245, 250, 255]
                },
            );
        }

        // Bottom input gradient strip
        let strip_y0 = iy1 + 3;
        let strip_y1 = (h as i32 - 3).max(strip_y0 + 2);
        for px in ix0..ix1 {
            let v = (((px - ix0) as f32 / rw.max(1.0)) * 255.0).round() as u8;
            c.fill_rect(px, strip_y0, px + 1, strip_y1, [v, v, v, 255]);
        }
        c.stroke_rect(ix0, iy0, ix1, iy1, [88, 88, 96, 255]);
        c.buf
    }
}

// ============================================================================
// 3. Interactive Levels Histogram Studio
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelsHandle {
    InputBlack,
    InputGamma,
    InputWhite,
    OutputBlack,
    OutputWhite,
}

#[derive(Debug, Clone)]
pub struct LevelsStudioState {
    pub channel: usize, // 0=RGB, 1=Red, 2=Green, 3=Blue
    pub channels: [LevelsChannel; 4],
    pub active_handle: Option<LevelsHandle>,
    pub histogram: Histogram256,
}

impl Default for LevelsStudioState {
    fn default() -> Self {
        let def = LevelsChannel::default();
        Self {
            channel: 0,
            channels: [def, def, def, def],
            active_handle: None,
            histogram: Histogram256::default(),
        }
    }
}

impl LevelsStudioState {
    pub fn current(&self) -> LevelsChannel {
        self.channels[self.channel.min(3)]
    }

    pub fn current_mut(&mut self) -> &mut LevelsChannel {
        &mut self.channels[self.channel.min(3)]
    }

    pub fn to_levels_params(&self) -> LevelsParams {
        LevelsParams {
            rgb: self.channels[0],
            red: self.channels[1],
            green: self.channels[2],
            blue: self.channels[3],
        }
    }

    pub fn sync_from_dialog(
        &mut self,
        ch: usize,
        in_b: f64,
        gamma: f64,
        in_w: f64,
        out_b: f64,
        out_w: f64,
    ) {
        self.channel = ch.min(3);
        let c = self.current_mut();
        c.input_black = in_b.round().clamp(0.0, 253.0) as u8;
        c.input_white = in_w
            .round()
            .clamp((c.input_black as f64 + 2.0).min(255.0), 255.0) as u8;
        c.gamma = gamma.clamp(0.10, 9.99) as f32;
        c.output_black = out_b.round().clamp(0.0, 255.0) as u8;
        c.output_white = out_w.round().clamp(0.0, 255.0) as u8;
    }

    pub fn auto_levels(&mut self) {
        let (bins, _, _) = self.histogram.channel_bins(self.channel);
        let total: u64 = bins.iter().map(|&v| v as u64).sum();
        if total == 0 {
            return;
        }
        let clip = (total / 1000).max(1);
        let mut acc = 0u64;
        let mut lo = 0u8;
        for (i, &b) in bins.iter().enumerate() {
            acc += b as u64;
            if acc >= clip {
                lo = i as u8;
                break;
            }
        }
        acc = 0;
        let mut hi = 255u8;
        for (i, &b) in bins.iter().enumerate().rev() {
            acc += b as u64;
            if acc >= clip {
                hi = i as u8;
                break;
            }
        }
        let c = self.current_mut();
        c.input_black = lo.min(250);
        c.input_white = hi.max(c.input_black.saturating_add(4));
        c.gamma = 1.0;
    }

    fn gamma_screen_x(ch: LevelsChannel, rx: f32, rw: f32) -> f32 {
        let b = ch.input_black as f32 / 255.0;
        let w = ch.input_white as f32 / 255.0;
        // Standard Photoshop midtone handle position: 0.5^(1/gamma) mapped into [b..w]
        let rel = 0.5f32.powf(ch.gamma.clamp(0.10, 9.99));
        rx + (b + (w - b) * rel.clamp(0.02, 0.98)) * rw
    }

    pub fn pointer_down(&mut self, x: f32, y: f32, w: u32, h: u32) -> bool {
        let rx = 12.0f32;
        let rw = (w as f32 - 24.0).max(16.0);
        let hist_bot = (h as f32 * 0.64).round();
        let ch = self.current();

        if y <= hist_bot + 20.0 {
            let bx = rx + (ch.input_black as f32 / 255.0) * rw;
            let gx = Self::gamma_screen_x(ch, rx, rw);
            let wx = rx + (ch.input_white as f32 / 255.0) * rw;
            let dists = [
                (LevelsHandle::InputBlack, (x - bx).abs()),
                (LevelsHandle::InputGamma, (x - gx).abs()),
                (LevelsHandle::InputWhite, (x - wx).abs()),
            ];
            let best = dists
                .into_iter()
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap()
                .0;
            self.active_handle = Some(best);
            self.pointer_drag(x, y, w, h)
        } else {
            let obx = rx + (ch.output_black as f32 / 255.0) * rw;
            let owx = rx + (ch.output_white as f32 / 255.0) * rw;
            let best = if (x - obx).abs() <= (x - owx).abs() {
                LevelsHandle::OutputBlack
            } else {
                LevelsHandle::OutputWhite
            };
            self.active_handle = Some(best);
            self.pointer_drag(x, y, w, h)
        }
    }

    pub fn pointer_drag(&mut self, x: f32, _y: f32, w: u32, _h: u32) -> bool {
        let Some(handle) = self.active_handle else {
            return false;
        };
        let rx = 12.0f32;
        let rw = (w as f32 - 24.0).max(16.0);
        let t = ((x - rx) / rw).clamp(0.0, 1.0);
        let c = self.current_mut();
        match handle {
            LevelsHandle::InputBlack => {
                let max_b = c.input_white.saturating_sub(2);
                c.input_black = ((t * 255.0).round() as u8).min(max_b);
            }
            LevelsHandle::InputWhite => {
                let min_w = c.input_black.saturating_add(2);
                c.input_white = ((t * 255.0).round() as u8).max(min_w);
            }
            LevelsHandle::InputGamma => {
                let b = c.input_black as f32 / 255.0;
                let w_f = c.input_white as f32 / 255.0;
                let rel = ((t - b) / (w_f - b).max(0.02)).clamp(0.04, 0.96);
                // Invert rel = 0.5^gamma => gamma = ln(rel) / ln(0.5)
                c.gamma = ((rel as f64).ln() / 0.5f64.ln()).clamp(0.10, 9.99) as f32;
            }
            LevelsHandle::OutputBlack => {
                c.output_black = (t * 255.0).round() as u8;
            }
            LevelsHandle::OutputWhite => {
                c.output_white = (t * 255.0).round() as u8;
            }
        }
        true
    }

    pub fn pointer_up(&mut self) {
        self.active_handle = None;
    }

    pub fn render_rgba8(&self, w: u32, h: u32) -> Vec<u8> {
        let mut c = Canvas2D::new(w, h, [28, 28, 30, 255]);
        let rx = 12.0f32;
        let rw = (w as f32 - 24.0).max(16.0);
        let ix0 = rx.round() as i32;
        let ix1 = (rx + rw).round() as i32;
        let hy0 = 8i32;
        let hy1 = (h as f32 * 0.60).round() as i32;
        let hh = (hy1 - hy0).max(16) as f32;

        // Histogram box
        c.fill_rect(ix0, hy0, ix1, hy1, [36, 36, 39, 255]);
        let (bins, peak, hcol) = self.histogram.channel_bins(self.channel);
        let peak_f = (peak as f32).max(1.0);
        for px in ix0..ix1 {
            let bin = (((px - ix0) as f32 / rw.max(1.0)) * 255.0).round() as usize;
            let norm = (bins[bin.min(255)] as f32 / peak_f).min(1.0);
            let bar_h = (norm * hh * 0.92).round() as i32;
            if bar_h > 0 {
                c.fill_rect(
                    px,
                    hy1 - bar_h,
                    px + 1,
                    hy1,
                    [hcol[0], hcol[1], hcol[2], 225],
                );
            }
        }
        c.stroke_rect(ix0, hy0, ix1, hy1, [88, 88, 96, 255]);

        // Input handles (Black, Gamma, White triangles pointing up into histogram)
        let ch = self.current();
        let bx = (rx + (ch.input_black as f32 / 255.0) * rw).round() as i32;
        let gx = Self::gamma_screen_x(ch, rx, rw).round() as i32;
        let wx = (rx + (ch.input_white as f32 / 255.0) * rw).round() as i32;
        let tri_y = hy1 + 1;
        c.fill_triangle_up(bx, tri_y, 6, 11, [20, 20, 24, 255], [220, 224, 232, 255]);
        c.fill_triangle_up(gx, tri_y, 6, 11, [128, 132, 140, 255], [220, 224, 232, 255]);
        c.fill_triangle_up(wx, tri_y, 6, 11, [242, 245, 250, 255], [30, 30, 34, 255]);

        // Output Levels gradient bar + handles
        let oy0 = hy1 + 18;
        let oy1 = (oy0 + 14).min(h as i32 - 14);
        for px in ix0..ix1 {
            let v = (((px - ix0) as f32 / rw.max(1.0)) * 255.0).round() as u8;
            c.fill_rect(px, oy0, px + 1, oy1, [v, v, v, 255]);
        }
        c.stroke_rect(ix0, oy0, ix1, oy1, [88, 88, 96, 255]);
        let obx = (rx + (ch.output_black as f32 / 255.0) * rw).round() as i32;
        let owx = (rx + (ch.output_white as f32 / 255.0) * rw).round() as i32;
        c.fill_triangle_up(obx, oy1 + 1, 6, 10, [20, 20, 24, 255], [220, 224, 232, 255]);
        c.fill_triangle_up(owx, oy1 + 1, 6, 10, [242, 245, 250, 255], [30, 30, 34, 255]);

        c.buf
    }
}

// ============================================================================
// 4. Interactive Multi-Stop Gradient Editor
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientStopKind {
    Color,
    Opacity,
}

#[derive(Debug, Clone)]
pub struct GradientEditorState {
    pub color_stops: Vec<(f32, [u8; 3])>,
    pub opacity_stops: Vec<(f32, f32)>,
    pub selected: (GradientStopKind, usize),
    pub dragging: bool,
    pub method: GradientInterpolationMethod,
    pub smoothness: f32,
}

impl Default for GradientEditorState {
    fn default() -> Self {
        Self {
            color_stops: vec![
                (0.0, [20, 40, 120]),
                (0.5, [220, 110, 40]),
                (1.0, [250, 235, 190]),
            ],
            opacity_stops: vec![(0.0, 1.0), (1.0, 1.0)],
            selected: (GradientStopKind::Color, 0),
            dragging: false,
            method: GradientInterpolationMethod::Classic,
            smoothness: 1.0,
        }
    }
}

impl GradientEditorState {
    pub const PRESET_NAMES: &'static [&'static str] = &[
        "Foreground to Background",
        "Foreground to Transparent",
        "Black, White",
        "Red, Green, Blue",
        "Sunset Warm",
        "Ocean Cyan-Blue",
        "Spectrum Rainbow",
        "Copper Metallic",
    ];

    pub fn apply_preset(&mut self, idx: usize, fg: [u8; 3], bg: [u8; 3]) {
        self.opacity_stops = vec![(0.0, 1.0), (1.0, 1.0)];
        self.color_stops = match idx {
            0 => vec![(0.0, fg), (1.0, bg)],
            1 => {
                self.opacity_stops = vec![(0.0, 1.0), (1.0, 0.0)];
                vec![(0.0, fg), (1.0, fg)]
            }
            2 => vec![(0.0, [0, 0, 0]), (1.0, [255, 255, 255])],
            3 => vec![
                (0.0, [235, 35, 35]),
                (0.5, [35, 200, 75]),
                (1.0, [35, 90, 240]),
            ],
            4 => vec![
                (0.0, [25, 18, 62]),
                (0.38, [185, 52, 78]),
                (0.72, [242, 146, 48]),
                (1.0, [255, 236, 175]),
            ],
            5 => vec![
                (0.0, [10, 32, 78]),
                (0.5, [24, 138, 198]),
                (1.0, [180, 242, 255]),
            ],
            6 => vec![
                (0.0, [240, 40, 40]),
                (0.2, [245, 210, 30]),
                (0.4, [40, 210, 70]),
                (0.6, [30, 210, 235]),
                (0.8, [55, 70, 240]),
                (1.0, [225, 45, 210]),
            ],
            _ => vec![
                (0.0, [68, 30, 16]),
                (0.30, [202, 114, 62]),
                (0.55, [255, 218, 178]),
                (0.80, [156, 72, 34]),
                (1.0, [240, 168, 112]),
            ],
        };
        self.selected = (GradientStopKind::Color, 0);
    }

    pub fn selected_color(&self) -> [u8; 3] {
        match self.selected {
            (GradientStopKind::Color, i) => self.color_stops.get(i).map_or([0, 0, 0], |s| s.1),
            _ => self.color_stops.first().map_or([0, 0, 0], |s| s.1),
        }
    }

    pub fn set_selected_color(&mut self, rgb: [u8; 3]) {
        if let (GradientStopKind::Color, i) = self.selected {
            if let Some(s) = self.color_stops.get_mut(i) {
                s.1 = rgb;
            }
        }
    }

    pub fn set_selected_opacity(&mut self, opacity_pct: f32) {
        if let (GradientStopKind::Opacity, i) = self.selected {
            if let Some(s) = self.opacity_stops.get_mut(i) {
                s.1 = (opacity_pct / 100.0).clamp(0.0, 1.0);
            }
        }
    }

    pub fn delete_selected_stop(&mut self) -> bool {
        match self.selected {
            (GradientStopKind::Color, i)
                if self.color_stops.len() > 2 && i < self.color_stops.len() =>
            {
                self.color_stops.remove(i);
                self.selected = (GradientStopKind::Color, i.saturating_sub(1));
                true
            }
            (GradientStopKind::Opacity, i)
                if self.opacity_stops.len() > 2 && i < self.opacity_stops.len() =>
            {
                self.opacity_stops.remove(i);
                self.selected = (GradientStopKind::Opacity, i.saturating_sub(1));
                true
            }
            _ => false,
        }
    }

    pub fn to_gradient_stops(&self) -> Vec<GradientStop> {
        let mut sorted = self.color_stops.clone();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        sorted
            .into_iter()
            .map(|(location, rgb)| GradientStop { location, rgb })
            .collect()
    }

    pub fn to_gradient_definition(&self, name: &str) -> GradientDefinition {
        let mut cs = self.color_stops.clone();
        cs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut os = self.opacity_stops.clone();
        os.sort_by(|a, b| a.0.total_cmp(&b.0));
        GradientDefinition {
            name: name.to_string(),
            color_stops: cs
                .into_iter()
                .map(|(p, c)| GradientColorStop::new(p, c))
                .collect(),
            opacity_stops: os
                .into_iter()
                .map(|(p, a)| GradientOpacityStop::new(p, a))
                .collect(),
            smoothness: self.smoothness,
            method: self.method,
            noise: None,
        }
    }

    pub fn sample_rgba(&self, t: f32) -> [u8; 4] {
        let t = t.clamp(0.0, 1.0);
        let mut cs = self.color_stops.clone();
        cs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let rgb = if cs.is_empty() {
            [0, 0, 0]
        } else if t <= cs[0].0 {
            cs[0].1
        } else if t >= cs[cs.len() - 1].0 {
            cs[cs.len() - 1].1
        } else {
            let mut idx = 1;
            while idx < cs.len() && cs[idx].0 < t {
                idx += 1;
            }
            let (p0, c0) = cs[idx - 1];
            let (p1, c1) = cs[idx];
            let f = ((t - p0) / (p1 - p0).max(1e-6)).clamp(0.0, 1.0);
            [
                (c0[0] as f32 * (1.0 - f) + c1[0] as f32 * f + 0.5) as u8,
                (c0[1] as f32 * (1.0 - f) + c1[1] as f32 * f + 0.5) as u8,
                (c0[2] as f32 * (1.0 - f) + c1[2] as f32 * f + 0.5) as u8,
            ]
        };
        let mut os = self.opacity_stops.clone();
        os.sort_by(|a, b| a.0.total_cmp(&b.0));
        let a = if os.is_empty() {
            1.0
        } else if t <= os[0].0 {
            os[0].1
        } else if t >= os[os.len() - 1].0 {
            os[os.len() - 1].1
        } else {
            let mut idx = 1;
            while idx < os.len() && os[idx].0 < t {
                idx += 1;
            }
            let (p0, a0) = os[idx - 1];
            let (p1, a1) = os[idx];
            let f = ((t - p0) / (p1 - p0).max(1e-6)).clamp(0.0, 1.0);
            a0 * (1.0 - f) + a1 * f
        };
        [
            rgb[0],
            rgb[1],
            rgb[2],
            (a.clamp(0.0, 1.0) * 255.0).round() as u8,
        ]
    }

    pub fn pointer_down(&mut self, x: f32, y: f32, w: u32, h: u32) -> bool {
        let rx = 12.0f32;
        let rw = (w as f32 - 24.0).max(16.0);
        let t = ((x - rx) / rw).clamp(0.0, 1.0);
        let mid_y = h as f32 * 0.5;

        if y < mid_y {
            // Opacity stop row (top)
            for (i, &(p, _)) in self.opacity_stops.iter().enumerate() {
                if (x - (rx + p * rw)).abs() <= 9.0 {
                    self.selected = (GradientStopKind::Opacity, i);
                    self.dragging = true;
                    return true;
                }
            }
            // Add opacity stop
            let sampled_a = self.sample_rgba(t)[3] as f32 / 255.0;
            self.opacity_stops.push((t, sampled_a));
            self.selected = (GradientStopKind::Opacity, self.opacity_stops.len() - 1);
            self.dragging = true;
            true
        } else {
            // Color stop row (bottom)
            for (i, &(p, _)) in self.color_stops.iter().enumerate() {
                if (x - (rx + p * rw)).abs() <= 9.0 {
                    self.selected = (GradientStopKind::Color, i);
                    self.dragging = true;
                    return true;
                }
            }
            // Add color stop sampled from current gradient
            let rgba = self.sample_rgba(t);
            self.color_stops.push((t, [rgba[0], rgba[1], rgba[2]]));
            self.selected = (GradientStopKind::Color, self.color_stops.len() - 1);
            self.dragging = true;
            true
        }
    }

    pub fn pointer_drag(&mut self, x: f32, y: f32, w: u32, h: u32) -> bool {
        if !self.dragging {
            return false;
        }
        let rx = 12.0f32;
        let rw = (w as f32 - 24.0).max(16.0);
        let t = ((x - rx) / rw).clamp(0.0, 1.0);
        // Dragging a stop far off the vertical bounds deletes it (just like Photoshop!)
        if (y < -18.0 || y > h as f32 + 18.0) && self.delete_selected_stop() {
            self.dragging = false;
            return true;
        }
        match self.selected {
            (GradientStopKind::Color, i) => {
                if let Some(s) = self.color_stops.get_mut(i) {
                    s.0 = t;
                    return true;
                }
            }
            (GradientStopKind::Opacity, i) => {
                if let Some(s) = self.opacity_stops.get_mut(i) {
                    s.0 = t;
                    return true;
                }
            }
        }
        false
    }

    pub fn pointer_up(&mut self) {
        self.dragging = false;
    }

    pub fn render_rgba8(&self, w: u32, h: u32) -> Vec<u8> {
        let mut c = Canvas2D::new(w, h, [28, 28, 30, 255]);
        let rx = 12.0f32;
        let rw = (w as f32 - 24.0).max(16.0);
        let ix0 = rx.round() as i32;
        let ix1 = (rx + rw).round() as i32;
        let bar_y0 = 20i32;
        let bar_y1 = (h as i32 - 22).max(bar_y0 + 18);

        // Checkerboard + live gradient fill
        for py in bar_y0..bar_y1 {
            for px in ix0..ix1 {
                let chk = (((px / 6) + (py / 6)) & 1) == 0;
                let bg = if chk { 200u8 } else { 150u8 };
                c.blend_px(px, py, [bg, bg, bg, 255]);
            }
        }
        for px in ix0..ix1 {
            let t = (px - ix0) as f32 / rw.max(1.0);
            let col = self.sample_rgba(t);
            for py in bar_y0..bar_y1 {
                c.blend_px(px, py, col);
            }
        }
        c.stroke_rect(ix0, bar_y0, ix1, bar_y1, [96, 96, 106, 255]);

        // Top opacity stops
        for (i, &(p, a)) in self.opacity_stops.iter().enumerate() {
            let sx = (rx + p * rw).round() as i32;
            let sel = self.selected == (GradientStopKind::Opacity, i);
            let g = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
            let border = if sel {
                [38, 128, 235, 255]
            } else {
                [210, 214, 220, 255]
            };
            c.fill_rect(sx - 5, 4, sx + 6, 13, [g, g, g, 255]);
            c.stroke_rect(sx - 5, 4, sx + 6, 13, border);
            c.fill_triangle_down(sx, bar_y0 - 1, 5, 7, [g, g, g, 255], border);
        }

        // Bottom color stops
        for (i, &(p, rgb)) in self.color_stops.iter().enumerate() {
            let sx = (rx + p * rw).round() as i32;
            let sel = self.selected == (GradientStopKind::Color, i);
            let border = if sel {
                [38, 128, 235, 255]
            } else {
                [210, 214, 220, 255]
            };
            c.fill_triangle_up(sx, bar_y1 + 1, 5, 7, [rgb[0], rgb[1], rgb[2], 255], border);
            c.fill_rect(
                sx - 5,
                bar_y1 + 8,
                sx + 6,
                bar_y1 + 18,
                [rgb[0], rgb[1], rgb[2], 255],
            );
            c.stroke_rect(sx - 5, bar_y1 + 8, sx + 6, bar_y1 + 18, border);
        }

        c.buf
    }
}

// ============================================================================
// 5. Interactive Channels Panel State
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelRowInfo {
    pub id: String,
    pub name: String,
    pub shortcut: &'static str,
    pub visible: bool,
    pub selected: bool,
    pub is_alpha: bool,
    pub alpha_index: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct ChannelsPanelState {
    pub show_red: bool,
    pub show_green: bool,
    pub show_blue: bool,
    /// `None` = composite RGB; `Some(0)` = Red solo; `Some(1)` = Green solo; `Some(2)` = Blue solo.
    pub solo_rgb: Option<usize>,
    /// Optional active Alpha channel index for solo/overlay inspection.
    pub active_alpha: Option<usize>,
    /// Set of Alpha channel indices whose ruby overlay eye is toggled on.
    pub visible_alphas: BTreeSet<usize>,
    pub quick_mask_visible: bool,
}

impl Default for ChannelsPanelState {
    fn default() -> Self {
        Self {
            show_red: true,
            show_green: true,
            show_blue: true,
            solo_rgb: None,
            active_alpha: None,
            visible_alphas: BTreeSet::new(),
            quick_mask_visible: false,
        }
    }
}

impl ChannelsPanelState {
    pub fn reset_rgb(&mut self) {
        self.show_red = true;
        self.show_green = true;
        self.show_blue = true;
        self.solo_rgb = None;
        self.active_alpha = None;
    }

    pub fn is_composite_default(&self) -> bool {
        self.show_red
            && self.show_green
            && self.show_blue
            && self.solo_rgb.is_none()
            && self.active_alpha.is_none()
            && self.visible_alphas.is_empty()
            && !self.quick_mask_visible
    }

    pub fn rows(&self, doc: &Document) -> Vec<ChannelRowInfo> {
        let mut out = vec![
            ChannelRowInfo {
                id: "rgb".into(),
                name: "RGB".into(),
                shortcut: "Cmd+2",
                visible: self.show_red && self.show_green && self.show_blue,
                selected: self.solo_rgb.is_none() && self.active_alpha.is_none(),
                is_alpha: false,
                alpha_index: None,
            },
            ChannelRowInfo {
                id: "red".into(),
                name: "Red".into(),
                shortcut: "Cmd+3",
                visible: self.show_red,
                selected: self.solo_rgb == Some(0),
                is_alpha: false,
                alpha_index: None,
            },
            ChannelRowInfo {
                id: "green".into(),
                name: "Green".into(),
                shortcut: "Cmd+4",
                visible: self.show_green,
                selected: self.solo_rgb == Some(1),
                is_alpha: false,
                alpha_index: None,
            },
            ChannelRowInfo {
                id: "blue".into(),
                name: "Blue".into(),
                shortcut: "Cmd+5",
                visible: self.show_blue,
                selected: self.solo_rgb == Some(2),
                is_alpha: false,
                alpha_index: None,
            },
        ];
        for (idx, ch) in doc.alpha_channels.iter().enumerate() {
            out.push(ChannelRowInfo {
                id: format!("alpha_{idx}"),
                name: ch.name.clone(),
                shortcut: "",
                visible: self.visible_alphas.contains(&idx) || self.active_alpha == Some(idx),
                selected: self.active_alpha == Some(idx),
                is_alpha: true,
                alpha_index: Some(idx),
            });
        }
        out
    }

    pub fn select_row(&mut self, row_idx: usize, doc: &Document) {
        match row_idx {
            0 => self.reset_rgb(),
            1 => {
                self.solo_rgb = Some(0);
                self.active_alpha = None;
                self.show_red = true;
                self.show_green = false;
                self.show_blue = false;
            }
            2 => {
                self.solo_rgb = Some(1);
                self.active_alpha = None;
                self.show_red = false;
                self.show_green = true;
                self.show_blue = false;
            }
            3 => {
                self.solo_rgb = Some(2);
                self.active_alpha = None;
                self.show_red = false;
                self.show_green = false;
                self.show_blue = true;
            }
            n => {
                let aidx = n - 4;
                if aidx < doc.alpha_channels.len() {
                    self.active_alpha = Some(aidx);
                    self.solo_rgb = None;
                }
            }
        }
    }

    pub fn toggle_eye(&mut self, row_idx: usize, doc: &mut Document) {
        match row_idx {
            0 => self.reset_rgb(),
            1 => {
                self.solo_rgb = None;
                self.show_red = !self.show_red;
                if !self.show_red && !self.show_green && !self.show_blue {
                    self.show_red = true;
                }
            }
            2 => {
                self.solo_rgb = None;
                self.show_green = !self.show_green;
                if !self.show_red && !self.show_green && !self.show_blue {
                    self.show_green = true;
                }
            }
            3 => {
                self.solo_rgb = None;
                self.show_blue = !self.show_blue;
                if !self.show_red && !self.show_green && !self.show_blue {
                    self.show_blue = true;
                }
            }
            n => {
                let aidx = n - 4;
                if aidx < doc.alpha_channels.len() && !self.visible_alphas.remove(&aidx) {
                    self.visible_alphas.insert(aidx);
                }
            }
        }
    }

    /// Applies Photoshop-accurate channel solo / visibility filtering to the display surface.
    pub fn filter_display_surface(&self, surface: &Surface, doc: &Document) -> Surface {
        if self.is_composite_default() {
            return surface.clone();
        }
        let mut out = surface.clone();
        let bytes = out.bytes_mut();
        if let Some(aidx) = self.active_alpha {
            if let Some(ch) = doc.alpha_channels.get(aidx) {
                let ab = ch.data.bytes();
                let n = bytes.len() / 4;
                for i in 0..n {
                    let o = i * 4;
                    let v = ab.get(o).copied().unwrap_or(0);
                    bytes[o] = v;
                    bytes[o + 1] = v;
                    bytes[o + 2] = v;
                    bytes[o + 3] = 255;
                }
                return out;
            }
        }
        if let Some(solo) = self.solo_rgb {
            for px in bytes.chunks_exact_mut(4) {
                let v = px[solo.min(2)];
                px[0] = v;
                px[1] = v;
                px[2] = v;
            }
        } else {
            let sr = self.show_red;
            let sg = self.show_green;
            let sb = self.show_blue;
            if !sr || !sg || !sb {
                for px in bytes.chunks_exact_mut(4) {
                    if !sr {
                        px[0] = 0;
                    }
                    if !sg {
                        px[1] = 0;
                    }
                    if !sb {
                        px[2] = 0;
                    }
                }
            }
        }
        // Ruby tint overlay for any visible Alpha channel (just like Photoshop's 50% ruby mask overlay)
        for &aidx in &self.visible_alphas {
            let Some(ch) = doc.alpha_channels.get(aidx) else {
                continue;
            };
            let ab = ch.data.bytes();
            let cr = (ch.color.r.clamp(0.0, 1.0) * 255.0).round() as u32;
            let cg = (ch.color.g.clamp(0.0, 1.0) * 255.0).round() as u32;
            let cb = (ch.color.b.clamp(0.0, 1.0) * 255.0).round() as u32;
            let n = bytes.len() / 4;
            let op = (ch.opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
            for i in 0..n {
                let o = i * 4;
                let mv = ab.get(o).copied().unwrap_or(0);
                let inv_m = (255 - mv) as u32;
                if inv_m == 0 {
                    continue;
                }
                let a = (inv_m * op + 127) / 255;
                let ia = 255 - a;
                bytes[o] = ((bytes[o] as u32 * ia + cr * a + 127) / 255) as u8;
                bytes[o + 1] = ((bytes[o + 1] as u32 * ia + cg * a + 127) / 255) as u8;
                bytes[o + 2] = ((bytes[o + 2] as u32 * ia + cb * a + 127) / 255) as u8;
            }
        }
        out
    }
}

// ============================================================================
// 6. Interactive Actions Panel State (Built-in + Real `.atn` Pack Playback)
// ============================================================================

#[derive(Debug, Clone)]
pub struct ActionFlatItem {
    pub set_idx: usize,
    pub action_idx: usize,
    pub set_name: String,
    pub action_name: String,
    pub step_count: usize,
}

#[derive(Debug, Clone)]
pub struct ActionsPanelState {
    pub sets: Vec<AtnActionSet>,
    pub selected_flat_idx: usize,
    pub last_report: String,
}

impl Default for ActionsPanelState {
    fn default() -> Self {
        Self {
            sets: vec![build_default_actions_set()],
            selected_flat_idx: 0,
            last_report: "Select an action and click Play, or Load .atn...".into(),
        }
    }
}

impl ActionsPanelState {
    pub fn flat_items(&self) -> Vec<ActionFlatItem> {
        let mut out = Vec::new();
        for (si, set) in self.sets.iter().enumerate() {
            for (ai, act) in set.actions.iter().enumerate() {
                out.push(ActionFlatItem {
                    set_idx: si,
                    action_idx: ai,
                    set_name: set.name.clone(),
                    action_name: act.name.clone(),
                    step_count: act.steps.len(),
                });
            }
        }
        out
    }

    pub fn load_atn_bytes(&mut self, bytes: &[u8], fallback_name: &str) -> Result<usize, String> {
        let mut set = AtnActionSet::parse(bytes).map_err(|e| format!("ATN parse error: {e}"))?;
        if set.name.trim().is_empty() {
            set.name = fallback_name.to_string();
        }
        let count = set.actions.len();
        self.sets.push(set);
        let items = self.flat_items();
        if !items.is_empty() {
            self.selected_flat_idx = items.len().saturating_sub(count);
        }
        self.last_report = format!("Loaded {count} actions from {fallback_name}");
        Ok(count)
    }

    pub fn play_selected(&mut self, doc: &mut Document) -> Result<String, String> {
        let items = self.flat_items();
        let item = items
            .get(self.selected_flat_idx)
            .ok_or_else(|| "No action selected".to_string())?;
        let action = self.sets[item.set_idx].actions[item.action_idx].clone();
        let report = play_atn_action(doc, &action);
        let msg = format!(
            "Played '{}' ({}/{} steps executed, {} warnings)",
            action.name,
            report.executed_steps,
            report.total_steps,
            report.warnings.len()
        );
        self.last_report = msg.clone();
        Ok(msg)
    }
}

fn make_step(event_id: &str, name: &str, fields: Vec<(&str, PsValue)>) -> AtnStep {
    let mut map = BTreeMap::new();
    for (k, v) in fields {
        map.insert(k.to_string(), v);
    }
    AtnStep {
        expanded: false,
        enabled: true,
        with_dialog: false,
        dialog_options: 0,
        event_id: event_id.to_string(),
        display_name: name.to_string(),
        descriptor: Some(PsDescriptor {
            name: String::new(),
            class_id: event_id.to_string(),
            fields: map,
        }),
    }
}

/// Photoshop-style built-in Default Actions set executed directly by `russet_imaging::play_atn_action`.
pub fn build_default_actions_set() -> AtnActionSet {
    let actions = vec![
        AtnAction {
            function_key: 0,
            shift_key: false,
            command_key: false,
            color_index: 0,
            expanded: false,
            name: "Sepia Toning (Warm Vintage)".into(),
            steps: vec![
                make_step("Dstt", "Desaturate", vec![]),
                make_step(
                    "photoFilter",
                    "Photo Filter",
                    vec![
                        ("Dnst", PsValue::Integer(40)),
                        ("PrsL", PsValue::Bool(true)),
                    ],
                ),
            ],
        },
        AtnAction {
            function_key: 0,
            shift_key: false,
            command_key: false,
            color_index: 0,
            expanded: false,
            name: "Auto Enhance & Crisp Sharpen".into(),
            steps: vec![
                make_step(
                    "BrgC",
                    "Brightness/Contrast",
                    vec![
                        ("Brgh", PsValue::Integer(8)),
                        ("Cntr", PsValue::Integer(14)),
                        ("useLegacy", PsValue::Bool(false)),
                    ],
                ),
                make_step(
                    "UnsM",
                    "Unsharp Mask",
                    vec![
                        (
                            "Amnt",
                            PsValue::UnitFloat {
                                unit: "#Prc".into(),
                                value: 85.0,
                            },
                        ),
                        (
                            "Rds ",
                            PsValue::UnitFloat {
                                unit: "#Pxl".into(),
                                value: 1.5,
                            },
                        ),
                        ("Thsh", PsValue::Integer(3)),
                    ],
                ),
            ],
        },
        AtnAction {
            function_key: 0,
            shift_key: false,
            command_key: false,
            color_index: 0,
            expanded: false,
            name: "High-Key Black & White".into(),
            steps: vec![
                make_step("Dstt", "Desaturate", vec![]),
                make_step(
                    "BrgC",
                    "Brightness/Contrast",
                    vec![
                        ("Brgh", PsValue::Integer(24)),
                        ("Cntr", PsValue::Integer(22)),
                        ("useLegacy", PsValue::Bool(false)),
                    ],
                ),
            ],
        },
        AtnAction {
            function_key: 0,
            shift_key: false,
            command_key: false,
            color_index: 0,
            expanded: false,
            name: "Soft Dreamy Glow".into(),
            steps: vec![
                make_step("Dplc", "Duplicate Layer", vec![]),
                make_step(
                    "GsnB",
                    "Gaussian Blur",
                    vec![(
                        "Rds ",
                        PsValue::UnitFloat {
                            unit: "#Pxl".into(),
                            value: 6.0,
                        },
                    )],
                ),
            ],
        },
        AtnAction {
            function_key: 0,
            shift_key: false,
            command_key: false,
            color_index: 0,
            expanded: false,
            name: "Vivid Punch (Vibrance +35)".into(),
            steps: vec![make_step(
                "vibrance",
                "Vibrance",
                vec![
                    ("vibrance", PsValue::Integer(35)),
                    ("Strt", PsValue::Integer(10)),
                ],
            )],
        },
        AtnAction {
            function_key: 0,
            shift_key: false,
            command_key: false,
            color_index: 0,
            expanded: false,
            name: "Invert Colors".into(),
            steps: vec![make_step("Invr", "Invert", vec![])],
        },
    ];
    AtnActionSet {
        version: 16,
        name: "Default Actions".into(),
        expanded: true,
        actions,
    }
}

// ============================================================================
// 6. Interactive Color Range Selection Matte Studio
// ============================================================================

#[derive(Debug, Clone)]
pub struct ColorRangeStudioState {
    pub thumb_w: u32,
    pub thumb_h: u32,
    pub thumb_rgba: Vec<u8>,
    pub select_mode: usize, // 0=Sampled, 1=Reds, 2=Yellows, 3=Greens, 4=Cyans, 5=Blues, 6=Magentas, 7=Highlights, 8=Midtones, 9=Shadows
    pub fuzziness: f32,     // 0..=200
    pub target_rgb: [u8; 3],
    pub preview_image: bool,
    pub invert: bool,
    pub sample_uv: (f32, f32),
}

impl Default for ColorRangeStudioState {
    fn default() -> Self {
        Self {
            thumb_w: 0,
            thumb_h: 0,
            thumb_rgba: Vec::new(),
            select_mode: 0,
            fuzziness: 40.0,
            target_rgb: [180, 140, 100],
            preview_image: false,
            invert: false,
            sample_uv: (0.5, 0.5),
        }
    }
}

impl ColorRangeStudioState {
    pub fn init_from_surface(&mut self, surface: &Surface) {
        let sw = surface.width().max(1);
        let sh = surface.height().max(1);
        let max_dim = 220u32;
        let scale = (max_dim as f32 / sw.max(sh) as f32).min(1.0);
        let tw = ((sw as f32 * scale).round() as u32).max(1);
        let th = ((sh as f32 * scale).round() as u32).max(1);
        let mut buf = vec![0u8; (tw * th * 4) as usize];
        let src = surface.bytes();
        for y in 0..th {
            let sy = ((y as f32 + 0.5) * sh as f32 / th as f32)
                .floor()
                .clamp(0.0, (sh - 1) as f32) as u32;
            for x in 0..tw {
                let sx = ((x as f32 + 0.5) * sw as f32 / tw as f32)
                    .floor()
                    .clamp(0.0, (sw - 1) as f32) as u32;
                let si = ((sy * sw + sx) * 4) as usize;
                let di = ((y * tw + x) * 4) as usize;
                if si + 3 < src.len() {
                    buf[di..di + 4].copy_from_slice(&src[si..si + 4]);
                }
            }
        }
        // Default sampled color from center pixel
        let ci = (((th / 2) * tw + (tw / 2)) * 4) as usize;
        if ci + 2 < buf.len() {
            self.target_rgb = [buf[ci], buf[ci + 1], buf[ci + 2]];
        }
        self.thumb_w = tw;
        self.thumb_h = th;
        self.thumb_rgba = buf;
    }

    #[inline]
    pub fn pixel_matte_u8(&self, r: u8, g: u8, b: u8) -> u8 {
        let rf = r as f32;
        let gf = g as f32;
        let bf = b as f32;
        let raw = match self.select_mode {
            0 => {
                // Sampled Colors: Photoshop Euclidean RGB distance against Fuzziness
                let dr = rf - self.target_rgb[0] as f32;
                let dg = gf - self.target_rgb[1] as f32;
                let db = bf - self.target_rgb[2] as f32;
                let dist = (dr * dr + dg * dg + db * db).sqrt();
                let fuzz = self.fuzziness.max(1.0) * 1.15;
                let inner = fuzz * 0.35;
                if dist <= inner {
                    1.0
                } else if dist >= fuzz {
                    0.0
                } else {
                    1.0 - (dist - inner) / (fuzz - inner).max(1e-4)
                }
            }
            1..=6 => {
                // Primary / Secondary hue ranges (Reds, Yellows, Greens, Cyans, Blues, Magentas)
                let mx = rf.max(gf).max(bf);
                let mn = rf.min(gf).min(bf);
                let d = mx - mn;
                if d < 1.0 {
                    0.0
                } else {
                    let hue = if (mx - rf).abs() < 0.5 {
                        60.0 * (((gf - bf) / d).rem_euclid(6.0))
                    } else if (mx - gf).abs() < 0.5 {
                        60.0 * ((bf - rf) / d + 2.0)
                    } else {
                        60.0 * ((rf - gf) / d + 4.0)
                    };
                    let center = match self.select_mode {
                        1 => 0.0,
                        2 => 60.0,
                        3 => 120.0,
                        4 => 180.0,
                        5 => 240.0,
                        _ => 300.0,
                    };
                    let mut diff = (hue - center).abs();
                    if diff > 180.0 {
                        diff = 360.0 - diff;
                    }
                    let sat = d / mx.max(1.0);
                    let w = (1.0 - (diff / 60.0)).clamp(0.0, 1.0);
                    (w * sat * 1.25).clamp(0.0, 1.0)
                }
            }
            7 => {
                // Highlights
                let lum = (0.299 * rf + 0.587 * gf + 0.114 * bf) / 255.0;
                let thresh = (1.0 - self.fuzziness / 250.0).clamp(0.2, 0.9);
                ((lum - thresh) / (1.0 - thresh).max(0.05)).clamp(0.0, 1.0)
            }
            8 => {
                // Midtones
                let lum = (0.299 * rf + 0.587 * gf + 0.114 * bf) / 255.0;
                let spread = (0.18 + self.fuzziness / 400.0).clamp(0.12, 0.55);
                (1.0 - ((lum - 0.5).abs() / spread)).clamp(0.0, 1.0)
            }
            _ => {
                // Shadows
                let lum = (0.299 * rf + 0.587 * gf + 0.114 * bf) / 255.0;
                let thresh = (self.fuzziness / 250.0).clamp(0.1, 0.8);
                (1.0 - lum / thresh.max(0.05)).clamp(0.0, 1.0)
            }
        };
        let v = if self.invert { 1.0 - raw } else { raw };
        (v * 255.0).round().clamp(0.0, 255.0) as u8
    }

    pub fn build_selection_mask(&self, surface: &Surface) -> Vec<u8> {
        let n = (surface.width() as usize) * (surface.height() as usize);
        let src = surface.bytes();
        let mut mask = vec![0u8; n];
        for (i, slot) in mask.iter_mut().enumerate() {
            let o = i * 4;
            if o + 3 < src.len() && src[o + 3] > 0 {
                *slot = self.pixel_matte_u8(src[o], src[o + 1], src[o + 2]);
            }
        }
        mask
    }

    pub fn pointer_pick(&mut self, x: f32, y: f32, w: u32, h: u32) -> Option<[u8; 3]> {
        if self.thumb_w == 0 || self.thumb_h == 0 {
            return None;
        }
        let u = (x / w.max(1) as f32).clamp(0.0, 1.0);
        let v = (y / h.max(1) as f32).clamp(0.0, 1.0);
        self.sample_uv = (u, v);
        let tx = ((u * (self.thumb_w - 1) as f32).round() as u32).min(self.thumb_w - 1);
        let ty = ((v * (self.thumb_h - 1) as f32).round() as u32).min(self.thumb_h - 1);
        let o = ((ty * self.thumb_w + tx) * 4) as usize;
        if o + 2 < self.thumb_rgba.len() {
            let rgb = [
                self.thumb_rgba[o],
                self.thumb_rgba[o + 1],
                self.thumb_rgba[o + 2],
            ];
            self.target_rgb = rgb;
            self.select_mode = 0;
            return Some(rgb);
        }
        None
    }

    pub fn render_rgba8(&self, w: u32, h: u32) -> Vec<u8> {
        let mut c = Canvas2D::new(w, h, [22, 22, 25, 255]);
        if self.thumb_w > 0 && self.thumb_h > 0 {
            let pad = 4i32;
            let iw = (w as i32 - pad * 2).max(4);
            let ih = (h as i32 - pad * 2).max(4);
            let aspect_src = self.thumb_w as f32 / self.thumb_h as f32;
            let aspect_dst = iw as f32 / ih as f32;
            let (dw, dh) = if aspect_src > aspect_dst {
                (iw, ((iw as f32 / aspect_src).round() as i32).max(4))
            } else {
                (((ih as f32 * aspect_src).round() as i32).max(4), ih)
            };
            let ox = (w as i32 - dw) / 2;
            let oy = (h as i32 - dh) / 2;
            for py in 0..dh {
                let ty = ((py as f32 + 0.5) * self.thumb_h as f32 / dh as f32)
                    .floor()
                    .clamp(0.0, (self.thumb_h - 1) as f32) as u32;
                for px in 0..dw {
                    let tx = ((px as f32 + 0.5) * self.thumb_w as f32 / dw as f32)
                        .floor()
                        .clamp(0.0, (self.thumb_w - 1) as f32) as u32;
                    let o = ((ty * self.thumb_w + tx) * 4) as usize;
                    if o + 2 < self.thumb_rgba.len() {
                        let (r, g, b) = (
                            self.thumb_rgba[o],
                            self.thumb_rgba[o + 1],
                            self.thumb_rgba[o + 2],
                        );
                        let col = if self.preview_image {
                            [r, g, b, 255]
                        } else {
                            let m = self.pixel_matte_u8(r, g, b);
                            [m, m, m, 255]
                        };
                        c.blend_px(ox + px, oy + py, col);
                    }
                }
            }
            c.stroke_rect(ox - 1, oy - 1, ox + dw + 1, oy + dh + 1, [92, 92, 98, 255]);
            // Draw crosshair at sampled point when in Sampled Colors mode
            if self.select_mode == 0 {
                let cx = ox as f32 + self.sample_uv.0 * dw as f32;
                let cy = oy as f32 + self.sample_uv.1 * dh as f32;
                c.draw_line(cx - 7.0, cy, cx + 7.0, cy, 1.5, [255, 110, 64, 255]);
                c.draw_line(cx, cy - 7.0, cx, cy + 7.0, 1.5, [255, 110, 64, 255]);
                c.fill_circle(cx, cy, 2.5, [255, 255, 255, 255]);
            }
        }
        c.stroke_rect(0, 0, w as i32, h as i32, [68, 68, 74, 255]);
        c.buf
    }
}

// ============================================================================
// 7. Interactive 3x3 Canvas Size Anchor Grid
// ============================================================================

#[derive(Debug, Clone, Default)]
pub struct AnchorGridStudioState {
    /// Matches Canvas Size anchor dropdown:
    /// 0=Center, 1=TopLeft, 2=Top, 3=TopRight, 4=Left, 5=Right, 6=BottomLeft, 7=Bottom, 8=BottomRight
    pub anchor: usize,
}

impl AnchorGridStudioState {
    fn anchor_to_rc(anchor: usize) -> (usize, usize) {
        match anchor {
            1 => (0, 0),
            2 => (0, 1),
            3 => (0, 2),
            4 => (1, 0),
            5 => (1, 2),
            6 => (2, 0),
            7 => (2, 1),
            8 => (2, 2),
            _ => (1, 1),
        }
    }

    fn rc_to_anchor(row: usize, col: usize) -> usize {
        match (row, col) {
            (0, 0) => 1,
            (0, 1) => 2,
            (0, 2) => 3,
            (1, 0) => 4,
            (1, 1) => 0,
            (1, 2) => 5,
            (2, 0) => 6,
            (2, 1) => 7,
            _ => 8,
        }
    }

    pub fn pointer_down(&mut self, x: f32, y: f32, w: u32, h: u32) -> Option<usize> {
        let side = (w.min(h) as f32 - 8.0).max(36.0);
        let ox = (w as f32 - side) * 0.5;
        let oy = (h as f32 - side) * 0.5;
        if x < ox || x > ox + side || y < oy || y > oy + side {
            return None;
        }
        let col = (((x - ox) / (side / 3.0)).floor() as usize).min(2);
        let row = (((y - oy) / (side / 3.0)).floor() as usize).min(2);
        let next = Self::rc_to_anchor(row, col);
        self.anchor = next;
        Some(next)
    }

    pub fn render_rgba8(&self, w: u32, h: u32) -> Vec<u8> {
        let mut c = Canvas2D::new(w, h, [38, 38, 42, 255]);
        let side = (w.min(h) as i32 - 8).max(36);
        let cell = side / 3;
        let total = cell * 3;
        let ox = (w as i32 - total) / 2;
        let oy = (h as i32 - total) / 2;
        let (ar, ac) = Self::anchor_to_rc(self.anchor);

        for r in 0..3usize {
            for col in 0..3usize {
                let x0 = ox + col as i32 * cell;
                let y0 = oy + r as i32 * cell;
                let x1 = x0 + cell - 2;
                let y1 = y0 + cell - 2;
                let is_active = r == ar && col == ac;
                let fill = if is_active {
                    [38, 128, 235, 255]
                } else {
                    [56, 56, 62, 255]
                };
                c.fill_rect(x0, y0, x1, y1, fill);
                c.stroke_rect(x0, y0, x1, y1, [98, 98, 106, 255]);

                let cx = (x0 + x1) as f32 * 0.5;
                let cy = (y0 + y1) as f32 * 0.5;
                if is_active {
                    c.fill_circle(cx, cy, 4.5, [255, 255, 255, 255]);
                } else {
                    // Draw outward directional arrow from anchor cell toward (r, col)
                    let dx = (col as i32 - ac as i32).signum() as f32;
                    let dy = (r as i32 - ar as i32).signum() as f32;
                    let len = (cell as f32 * 0.24).max(5.0);
                    let norm = dx.hypot(dy).max(1.0);
                    let ux = dx / norm;
                    let uy = dy / norm;
                    let sx = cx - ux * len * 0.6;
                    let sy = cy - uy * len * 0.6;
                    let ex = cx + ux * len * 0.85;
                    let ey = cy + uy * len * 0.85;
                    let arrow_col = [212, 214, 220, 255];
                    c.draw_line(sx, sy, ex, ey, 1.5, arrow_col);
                    // Arrowhead wings
                    let px = -uy;
                    let py = ux;
                    c.draw_line(
                        ex,
                        ey,
                        ex - ux * 4.0 + px * 3.0,
                        ey - uy * 4.0 + py * 3.0,
                        1.4,
                        arrow_col,
                    );
                    c.draw_line(
                        ex,
                        ey,
                        ex - ux * 4.0 - px * 3.0,
                        ey - uy * 4.0 - py * 3.0,
                        1.4,
                        arrow_col,
                    );
                }
            }
        }
        c.buf
    }
}
