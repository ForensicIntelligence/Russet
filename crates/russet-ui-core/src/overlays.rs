//! UI-agnostic canvas coordinate math, marching-ants geometry, overlay primitives,
//! color conversion, and selection rasterizers shared by all three native OS shells.

use russet_core::{SelectionMask, Surface};

use crate::tools::{CursorBadge, CursorKind};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Point2 {
    pub x: f32,
    pub y: f32,
}

impl Point2 {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    pub fn distance(self, other: Self) -> f32 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect2 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect2 {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn from_two_points(a: Point2, b: Point2) -> Self {
        let x0 = a.x.min(b.x);
        let y0 = a.y.min(b.y);
        Self {
            x: x0,
            y: y0,
            w: (a.x - b.x).abs(),
            h: (a.y - b.y).abs(),
        }
    }
    pub fn center(self) -> Point2 {
        Point2::new(self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
    pub fn contains(self, p: Point2) -> bool {
        p.x >= self.x && p.x <= self.x + self.w && p.y >= self.y && p.y <= self.y + self.h
    }
}

/// Complete screen-space overlay packet produced by `RussetSession` for the native canvas view to draw.
#[derive(Debug, Clone, Default)]
pub struct OverlayFrame {
    /// Document image destination rectangle in viewport points (unrotated center + size).
    pub canvas_center: Point2,
    pub canvas_size: Vec2,
    pub view_rotation_rad: f32,
    /// Committed arbitrary-shape selection boundary segments in screen coordinates.
    pub selection_contour_screen: Vec<(Point2, Point2)>,
    /// Live marquee / lasso polyline in screen coordinates (`closed` = true for rect/ellipse).
    pub live_ants_polylines: Vec<(Vec<Point2>, bool)>,
    /// Live brush outline ring on canvas hover `(center_screen, radius_px)`.
    pub brush_ring: Option<(Point2, f32)>,
    /// Live Adobe Photoshop Clone Stamp / Healing Brush tracking source `+` crosshair in screen coordinates.
    pub clone_source_screen: Option<Point2>,
    /// Live Gradient or Ruler vector line `(start_screen, end_screen)`.
    pub vector_line: Option<(Point2, Point2)>,
    /// Active Crop rectangle in screen coordinates.
    pub crop_rect_screen: Option<Rect2>,
    /// 8 interactive Crop handles (NW, N, NE, E, SE, S, SW, W) in screen coordinates.
    pub crop_handles_screen: Vec<Point2>,
    /// Optional Crop straighten angle in degrees.
    pub crop_angle_deg: f32,
    /// Cross-document Move drag target highlight (`true` when hovered over another open canvas).
    pub cross_doc_drop_highlight: bool,
    /// Destination canvas screen position for cross-document Move drag translucent ghost thumbnail.
    pub cross_doc_drop_pos: Option<Point2>,
    /// Active Free Transform 4 corners + center in screen coordinates.
    pub transform_quad_screen: Option<[Point2; 4]>,
    /// Active guide lines in screen coordinates `(start, end)`.
    pub guides_screen: Vec<(Point2, Point2)>,
    /// Desired native OS cursor + optional Adobe modifier badge.
    pub cursor: CursorKind,
    pub cursor_badge: CursorBadge,
    pub cursor_pos: Option<Point2>,
    /// Live Adobe Photoshop dark floating HUD readout pill near cursor (`W: 240 px  H: 180 px`).
    pub hud_pill: Option<(Point2, String)>,
    /// Whether Photoshop pixel rulers (`Cmd/Ctrl+R`) should be drawn along top & left canvas edges.
    pub show_rulers: bool,
    pub zoom: f32,
    pub doc_size: Vec2,
    /// Ruby-red translucent Quick Mask overlay (`Q`).
    pub quick_mask_active: bool,
    /// Optional Quick Compare (`\`) vertical split fraction (`0.0..=1.0`).
    pub quick_compare_split: Option<f32>,
    /// Persistent Color Sampler crosshair pins (`#1..#4`) in screen coordinates.
    pub color_samplers: Vec<(Point2, usize)>,
    /// Live Adobe Photoshop Two-Tone Eyedropper Color Sampling Ring `(center_screen, new_rgb, prev_rgb)`.
    pub eyedropper_ring: Option<(Point2, [u8; 3], [u8; 3])>,
    /// Live Adobe Photoshop `Ctrl+Option+Drag` ruby-red Brush Size/Hardness HUD `(center_screen, radius_px, hardness)`.
    pub brush_hud_drag: Option<(Point2, f32, f32)>,
    /// Live Adobe Photoshop Rotate View on-canvas Compass HUD `(center_screen, rotation_rad)`.
    pub rotate_compass: Option<(Point2, f32)>,
    /// Live cubic Bézier Pen / Direct Selection path polyline in screen coordinates.
    pub pen_path_screen: Vec<Point2>,
    /// Live Bézier knots `(anchor, handle_in, handle_out, selected)` in screen coordinates.
    pub pen_knots_screen: Vec<(Point2, Point2, Point2, bool)>,
    /// Live on-canvas Type tool blinking caret line `(top_screen, bottom_screen)`.
    pub text_caret_screen: Option<(Point2, Point2)>,
    /// Live Blur Gallery on-canvas focal pin `(center_screen, outer_radius_px, inner_radius_px)`.
    pub blur_pin_screen: Option<(Point2, f32, f32)>,
}

/// Maps a viewport screen point into document pixel coordinates (zoom + pan + view rotation).
pub fn screen_to_canvas(
    p: Point2,
    canvas_center: Point2,
    doc_w: f32,
    doc_h: f32,
    zoom: f32,
    rot_rad: f32,
) -> Point2 {
    let dx = p.x - canvas_center.x;
    let dy = p.y - canvas_center.y;
    let (s, c) = (-rot_rad).sin_cos();
    let rx = dx * c - dy * s;
    let ry = dx * s + dy * c;
    let z = zoom.max(1e-4);
    Point2::new(rx / z + doc_w * 0.5, ry / z + doc_h * 0.5)
}

/// Maps a document pixel coordinate into viewport screen points (zoom + pan + view rotation).
pub fn canvas_to_screen(
    cx: f32,
    cy: f32,
    canvas_center: Point2,
    doc_w: f32,
    doc_h: f32,
    zoom: f32,
    rot_rad: f32,
) -> Point2 {
    let lx = (cx - doc_w * 0.5) * zoom;
    let ly = (cy - doc_h * 0.5) * zoom;
    let (s, c) = rot_rad.sin_cos();
    Point2::new(
        canvas_center.x + lx * c - ly * s,
        canvas_center.y + lx * s + ly * c,
    )
}

/// Zooms smoothly while keeping the document pixel under `anchor` stationary on screen.
pub fn apply_anchored_zoom(
    zoom: &mut f32,
    pan: &mut Vec2,
    viewport_center: Point2,
    anchor: Point2,
    factor: f32,
) {
    let old_z = (*zoom).max(0.05);
    let new_z = (old_z * factor).clamp(0.05, 32.0);
    let ratio = new_z / old_z;
    let rel_x = anchor.x - (viewport_center.x + pan.x);
    let rel_y = anchor.y - (viewport_center.y + pan.y);
    pan.x += rel_x * (1.0 - ratio);
    pan.y += rel_y * (1.0 - ratio);
    *zoom = new_z;
}

/// Adobe Photoshop Shift (1:1 square/circle) & Option/Alt (draw from center) rectangle constraint.
pub fn compute_constrained_rect(
    start: Point2,
    end: Point2,
    constrain_square: bool,
    from_center: bool,
) -> Rect2 {
    let mut dx = end.x - start.x;
    let mut dy = end.y - start.y;
    if constrain_square {
        let side = dx.abs().max(dy.abs());
        dx = if dx < 0.0 { -side } else { side };
        dy = if dy < 0.0 { -side } else { side };
    }
    let a = if from_center {
        Point2::new(start.x - dx, start.y - dy)
    } else {
        start
    };
    let b = Point2::new(start.x + dx, start.y + dy);
    Rect2::from_two_points(a, b)
}

/// Adobe Photoshop Shift 45-degree angle snap (for Gradient, Line, Ruler, Move).
pub fn snap_point_45(start: Point2, end: Point2) -> Point2 {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let len = dx.hypot(dy);
    if len < 1e-4 {
        return end;
    }
    let step = std::f32::consts::FRAC_PI_4;
    let snapped = (dy.atan2(dx) / step).round() * step;
    Point2::new(start.x + len * snapped.cos(), start.y + len * snapped.sin())
}

/// Builds perimeter boundary line segments in document coordinates for a `SelectionMask`.
pub fn build_selection_contour(sel: &SelectionMask) -> Vec<(Point2, Point2)> {
    let mut out = Vec::new();
    let (w, h) = (sel.width as usize, sel.height as usize);
    if w == 0 || h == 0 || sel.coverage.len() < w * h {
        return out;
    }
    let step = ((w.max(h)) / 600).max(1);
    let at = |x: usize, y: usize| -> bool { sel.coverage[y * w + x] >= 128 };
    let mut y = 0usize;
    while y < h {
        let mut x = 0usize;
        while x < w {
            if at(x, y) {
                let xf = x as f32;
                let yf = y as f32;
                let sf = step as f32;
                if y < step || !at(x, y - step) {
                    out.push((Point2::new(xf, yf), Point2::new(xf + sf, yf)));
                }
                if y + step >= h || !at(x, y + step) {
                    out.push((Point2::new(xf, yf + sf), Point2::new(xf + sf, yf + sf)));
                }
                if x < step || !at(x - step, y) {
                    out.push((Point2::new(xf, yf), Point2::new(xf, yf + sf)));
                }
                if x + step >= w || !at(x + step, y) {
                    out.push((Point2::new(xf + sf, yf), Point2::new(xf + sf, yf + sf)));
                }
            }
            x += step;
        }
        y += step;
    }
    out
}

/// Builds an elliptical screen-space polyline (96 segments) for smooth elliptical marching ants.
pub fn ellipse_polyline(rect: Rect2, segments: usize) -> Vec<Point2> {
    let segs = segments.max(16);
    let c = rect.center();
    let rx = (rect.w * 0.5).max(0.5);
    let ry = (rect.h * 0.5).max(0.5);
    (0..segs)
        .map(|i| {
            let theta = (i as f32 / segs as f32) * std::f32::consts::TAU;
            Point2::new(c.x + rx * theta.cos(), c.y + ry * theta.sin())
        })
        .collect()
}

/// Scanline even-odd polygon rasterizer for Lasso / Polygon Lasso / Magnetic Lasso selections.
pub fn rasterize_polygon_mask(width: u32, height: u32, pts: &[Point2]) -> SelectionMask {
    let mut cov = vec![0u8; (width as usize) * (height as usize)];
    if pts.len() < 3 || width == 0 || height == 0 {
        return SelectionMask {
            width,
            height,
            coverage: cov,
        };
    }
    let mut min_y = height as f32;
    let mut max_y = 0.0f32;
    for p in pts {
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    let y0 = (min_y.floor() as i32).clamp(0, height as i32 - 1) as u32;
    let y1 = (max_y.ceil() as i32).clamp(0, height as i32 - 1) as u32;
    let mut xs = Vec::with_capacity(16);
    for y in y0..=y1 {
        let yf = y as f32 + 0.5;
        xs.clear();
        for i in 0..pts.len() {
            let a = pts[i];
            let b = pts[(i + 1) % pts.len()];
            if (a.y <= yf && b.y > yf) || (b.y <= yf && a.y > yf) {
                let t = (yf - a.y) / (b.y - a.y);
                xs.push(a.x + t * (b.x - a.x));
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        for pair in xs.chunks_exact(2) {
            let x0 = (pair[0].floor() as i32).clamp(0, width as i32 - 1) as u32;
            let x1 = (pair[1].ceil() as i32).clamp(0, width as i32 - 1) as u32;
            let row = (y * width) as usize;
            for x in x0..=x1 {
                cov[row + x as usize] = 255;
            }
        }
    }
    SelectionMask {
        width,
        height,
        coverage: cov,
    }
}

/// 4-connected tolerance flood-fill mask (Magic Wand, Quick Selection, Paint Bucket, Magic Eraser).
pub fn flood_fill_mask(surface: &Surface, start_x: u32, start_y: u32, tolerance: u8) -> Vec<bool> {
    let (w, h) = (surface.width(), surface.height());
    let mut mask = vec![false; (w as usize) * (h as usize)];
    if start_x >= w || start_y >= h {
        return mask;
    }
    let seed = surface.get_pixel(start_x, start_y);
    let tol = tolerance as i32;
    let mut stack = vec![(start_x, start_y)];
    mask[(start_y * w + start_x) as usize] = true;
    while let Some((x, y)) = stack.pop() {
        for (nx, ny) in [
            (x.wrapping_sub(1), y),
            (x + 1, y),
            (x, y.wrapping_sub(1)),
            (x, y + 1),
        ] {
            if nx < w && ny < h {
                let idx = (ny * w + nx) as usize;
                if !mask[idx] {
                    let p = surface.get_pixel(nx, ny);
                    if (p[0] as i32 - seed[0] as i32).abs() <= tol
                        && (p[1] as i32 - seed[1] as i32).abs() <= tol
                        && (p[2] as i32 - seed[2] as i32).abs() <= tol
                        && (p[3] as i32 - seed[3] as i32).abs() <= tol
                    {
                        mask[idx] = true;
                        stack.push((nx, ny));
                    }
                }
            }
        }
    }
    mask
}

/// Eyedropper neighborhood average sampler (`sample_idx`: 0=1x1, 1=3x3, 2=5x5, ...).
pub fn sample_averaged_pixel(
    surface: &Surface,
    cx: f32,
    cy: f32,
    sample_idx: usize,
) -> Option<[u8; 4]> {
    let (w, h) = (surface.width() as i32, surface.height() as i32);
    let ix = cx.floor() as i32;
    let iy = cy.floor() as i32;
    if ix < 0 || iy < 0 || ix >= w || iy >= h {
        return None;
    }
    let half = match sample_idx {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 5,
        4 => 15,
        5 => 25,
        _ => 50,
    };
    if half == 0 {
        return Some(surface.get_pixel(ix as u32, iy as u32));
    }
    let mut sum = [0u64; 4];
    let mut count = 0u64;
    for dy in -half..=half {
        let ny = (iy + dy).clamp(0, h - 1) as u32;
        for dx in -half..=half {
            let nx = (ix + dx).clamp(0, w - 1) as u32;
            let p = surface.get_pixel(nx, ny);
            sum[0] += p[0] as u64;
            sum[1] += p[1] as u64;
            sum[2] += p[2] as u64;
            sum[3] += p[3] as u64;
            count += 1;
        }
    }
    Some([
        (sum[0] / count) as u8,
        (sum[1] / count) as u8,
        (sum[2] / count) as u8,
        (sum[3] / count) as u8,
    ])
}

pub fn rgb_to_hsv(rgb: [u8; 3]) -> (f32, f32, f32) {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let h = if delta < 1e-6 {
        0.0
    } else if (max - r).abs() < 1e-6 {
        ((g - b) / delta).rem_euclid(6.0) / 6.0
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / delta + 2.0) / 6.0
    } else {
        ((r - g) / delta + 4.0) / 6.0
    };
    let s = if max < 1e-6 { 0.0 } else { delta / max };
    (h, s, max)
}

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h6 = h.rem_euclid(1.0) * 6.0;
    let c = v * s;
    let x = c * (1.0 - (h6 % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h6 as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}
