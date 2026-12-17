//! Editable cubic Bézier vector paths, shape layers (`LayerContent::VectorShape`),
//! and live non-destructive Vector Masks (`Layer::vector_mask_data`) matching PSD `vmsk`/`vstk`.

use crate::color::Pixel;

/// Boolean path combination operation matching Photoshop Shape / Pen Path Operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PathBooleanOp {
    #[default]
    Combine,
    Subtract,
    Intersect,
    Exclude,
}

impl PathBooleanOp {
    pub const ALL: [Self; 4] = [
        Self::Combine,
        Self::Subtract,
        Self::Intersect,
        Self::Exclude,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Combine => "Combine Shapes",
            Self::Subtract => "Subtract Front Shape",
            Self::Intersect => "Intersect Shape Areas",
            Self::Exclude => "Exclude Overlapping",
        }
    }
}

/// One cubic Bézier knot matching Photoshop's PSD path knot triplet `(preceding, anchor, leaving)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BezierKnot {
    pub anchor: [f32; 2],
    /// Incoming control handle in canvas coordinates (equals `anchor` for a corner).
    pub handle_in: [f32; 2],
    /// Outgoing control handle in canvas coordinates (equals `anchor` for a corner).
    pub handle_out: [f32; 2],
}

impl BezierKnot {
    pub const fn corner(x: f32, y: f32) -> Self {
        Self {
            anchor: [x, y],
            handle_in: [x, y],
            handle_out: [x, y],
        }
    }

    pub const fn smooth(anchor: [f32; 2], handle_in: [f32; 2], handle_out: [f32; 2]) -> Self {
        Self {
            anchor,
            handle_in,
            handle_out,
        }
    }
}

/// A single open or closed cubic Bézier subpath.
#[derive(Debug, Clone, PartialEq)]
pub struct SubPath {
    pub knots: Vec<BezierKnot>,
    pub closed: bool,
    pub op: PathBooleanOp,
}

impl SubPath {
    pub fn new(knots: Vec<BezierKnot>, closed: bool) -> Self {
        Self {
            knots,
            closed,
            op: PathBooleanOp::Combine,
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        for k in &mut self.knots {
            k.anchor[0] += dx;
            k.anchor[1] += dy;
            k.handle_in[0] += dx;
            k.handle_in[1] += dy;
            k.handle_out[0] += dx;
            k.handle_out[1] += dy;
        }
    }
}

/// Collection of Bézier subpaths defining a Shape Layer, Work Path, Saved Path, or Vector Mask.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VectorPath {
    pub subpaths: Vec<SubPath>,
}

impl VectorPath {
    pub fn empty() -> Self {
        Self {
            subpaths: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.subpaths.iter().all(|s| s.knots.is_empty())
    }

    /// Axis-aligned rectangle path `[x, y, w, h]`.
    pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Self {
        let knots = vec![
            BezierKnot::corner(x, y),
            BezierKnot::corner(x + w, y),
            BezierKnot::corner(x + w, y + h),
            BezierKnot::corner(x, y + h),
        ];
        Self {
            subpaths: vec![SubPath::new(knots, true)],
        }
    }

    /// Rounded rectangle using exact cubic Bézier quarter-circle kappa (`0.55228475`).
    pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Self {
        let r = radius.max(0.0).min(w.abs() * 0.5).min(h.abs() * 0.5);
        if r <= 0.01 {
            return Self::rect(x, y, w, h);
        }
        let k = r * 0.552_284_8;
        let x0 = x;
        let y0 = y;
        let x1 = x + w;
        let y1 = y + h;
        let knots = vec![
            BezierKnot::smooth([x0 + r, y0], [x0 + r - k, y0], [x0 + r, y0]),
            BezierKnot::smooth([x1 - r, y0], [x1 - r, y0], [x1 - r + k, y0]),
            BezierKnot::smooth([x1, y0 + r], [x1, y0 + r - k], [x1, y0 + r]),
            BezierKnot::smooth([x1, y1 - r], [x1, y1 - r], [x1, y1 - r + k]),
            BezierKnot::smooth([x1 - r, y1], [x1 - r + k, y1], [x1 - r, y1]),
            BezierKnot::smooth([x0 + r, y1], [x0 + r, y1], [x0 + r - k, y1]),
            BezierKnot::smooth([x0, y1 - r], [x0, y1 - r + k], [x0, y1 - r]),
            BezierKnot::smooth([x0, y0 + r], [x0, y0 + r], [x0, y0 + r - k]),
        ];
        Self {
            subpaths: vec![SubPath::new(knots, true)],
        }
    }

    /// 4-knot cubic Bézier ellipse inscribed in `[x, y, w, h]`.
    pub fn ellipse(x: f32, y: f32, w: f32, h: f32) -> Self {
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let rx = w * 0.5;
        let ry = h * 0.5;
        let kx = rx * 0.552_284_8;
        let ky = ry * 0.552_284_8;
        let knots = vec![
            BezierKnot::smooth([cx, cy - ry], [cx - kx, cy - ry], [cx + kx, cy - ry]),
            BezierKnot::smooth([cx + rx, cy], [cx + rx, cy - ky], [cx + rx, cy + ky]),
            BezierKnot::smooth([cx, cy + ry], [cx + kx, cy + ry], [cx - kx, cy + ry]),
            BezierKnot::smooth([cx - rx, cy], [cx - rx, cy + ky], [cx - rx, cy - ky]),
        ];
        Self {
            subpaths: vec![SubPath::new(knots, true)],
        }
    }

    /// Regular polygon or star centered at `(cx, cy)`.
    pub fn polygon(
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        sides: u32,
        star_ratio: Option<f32>,
    ) -> Self {
        let n = sides.max(3) as usize;
        let mut knots = Vec::with_capacity(if star_ratio.is_some() { n * 2 } else { n });
        let start = -std::f32::consts::FRAC_PI_2;
        for i in 0..n {
            let a = start + (i as f32) * std::f32::consts::TAU / (n as f32);
            knots.push(BezierKnot::corner(cx + rx * a.cos(), cy + ry * a.sin()));
            if let Some(ratio) = star_ratio {
                let b = start + ((i as f32) + 0.5) * std::f32::consts::TAU / (n as f32);
                let r = ratio.clamp(0.1, 0.99);
                knots.push(BezierKnot::corner(
                    cx + rx * r * b.cos(),
                    cy + ry * r * b.sin(),
                ));
            }
        }
        Self {
            subpaths: vec![SubPath::new(knots, true)],
        }
    }

    /// Open straight line segment from `(x0, y0)` to `(x1, y1)`.
    pub fn line(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self {
            subpaths: vec![SubPath::new(
                vec![BezierKnot::corner(x0, y0), BezierKnot::corner(x1, y1)],
                false,
            )],
        }
    }

    /// Computes `[min_x, min_y, width, height]` bounding box over all knots and handles.
    pub fn bounds(&self) -> [f32; 4] {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for sp in &self.subpaths {
            for k in &sp.knots {
                for pt in [k.anchor, k.handle_in, k.handle_out] {
                    min_x = min_x.min(pt[0]);
                    min_y = min_y.min(pt[1]);
                    max_x = max_x.max(pt[0]);
                    max_y = max_y.max(pt[1]);
                }
            }
        }
        if !min_x.is_finite() {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            [
                min_x,
                min_y,
                (max_x - min_x).max(0.0),
                (max_y - min_y).max(0.0),
            ]
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        for sp in &mut self.subpaths {
            sp.translate(dx, dy);
        }
    }
}

/// Fill style for a `VectorShapeData` layer (mirrors Photoshop Shape Fill options).
#[derive(Debug, Clone, PartialEq)]
pub enum VectorFill {
    None,
    Solid(Pixel),
    LinearGradient {
        start: [f32; 2],
        end: [f32; 2],
        stops: Vec<(f32, Pixel)>,
    },
    RadialGradient {
        center: [f32; 2],
        radius: f32,
        stops: Vec<(f32, Pixel)>,
    },
}

/// Vector stroke alignment relative to the Bézier outline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokeAlign {
    Inside,
    #[default]
    Center,
    Outside,
}

/// Vector stroke line-end cap style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokeCap {
    #[default]
    Butt,
    Round,
    Square,
}

/// Vector stroke corner join style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StrokeJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// Vector stroke specification matching PSD `vstk`.
#[derive(Debug, Clone, PartialEq)]
pub struct VectorStroke {
    pub color: Pixel,
    pub width: f32,
    pub align: StrokeAlign,
    pub cap: StrokeCap,
    pub join: StrokeJoin,
    pub dash_pattern: Vec<f32>,
}

impl Default for VectorStroke {
    fn default() -> Self {
        Self {
            color: Pixel::BLACK,
            width: 2.0,
            align: StrokeAlign::Center,
            cap: StrokeCap::Butt,
            join: StrokeJoin::Miter,
            dash_pattern: Vec::new(),
        }
    }
}

/// Complete live editable vector shape layer payload (`LayerContent::VectorShape`).
#[derive(Debug, Clone, PartialEq)]
pub struct VectorShapeData {
    pub path: VectorPath,
    pub fill: VectorFill,
    pub stroke: Option<VectorStroke>,
    pub anti_alias: bool,
}

impl Default for VectorShapeData {
    fn default() -> Self {
        Self {
            path: VectorPath::rect(40.0, 40.0, 200.0, 140.0),
            fill: VectorFill::Solid(Pixel::new(0.2, 0.5, 0.9, 1.0)),
            stroke: None,
            anti_alias: true,
        }
    }
}

/// Live editable Vector Mask attached to any layer (`Layer::vector_mask_data`), matching PSD `vmsk`.
#[derive(Debug, Clone, PartialEq)]
pub struct VectorMaskData {
    pub path: VectorPath,
    pub enabled: bool,
    pub inverted: bool,
    /// `0.0..=1.0` mask strength (`1.0` = full).
    pub density: f32,
    /// Gaussian feather radius in pixels (`>= 0.0`).
    pub feather: f32,
}

impl VectorMaskData {
    pub fn new(path: VectorPath) -> Self {
        Self {
            path,
            enabled: true,
            inverted: false,
            density: 1.0,
            feather: 0.0,
        }
    }
}
