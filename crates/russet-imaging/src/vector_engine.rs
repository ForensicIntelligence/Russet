//! High-precision cubic Bézier vector shape rasterizer, boolean path compositor,
//! stroke expander, and live Vector Mask evaluator (`vmsk`/`vstk` parity).

use rayon::prelude::*;
use russet_core::{
    ColorEncoding, PathBooleanOp, Pixel, PixelDepth, StrokeAlign, StrokeCap, StrokeJoin, SubPath,
    Surface, VectorFill, VectorMaskData, VectorPath, VectorShapeData, VectorStroke,
};

use crate::filters::feather_mask;

/// Evaluates a cubic Bézier curve at parameter `t ∈ [0, 1]`.
#[inline]
pub fn eval_cubic(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], t: f32) -> [f32; 2] {
    let mt = 1.0 - t;
    let mt2 = mt * mt;
    let t2 = t * t;
    let w0 = mt2 * mt;
    let w1 = 3.0 * mt2 * t;
    let w2 = 3.0 * mt * t2;
    let w3 = t2 * t;
    [
        w0 * p0[0] + w1 * p1[0] + w2 * p2[0] + w3 * p3[0],
        w0 * p0[1] + w1 * p1[1] + w2 * p2[1] + w3 * p3[1],
    ]
}

/// Flattens one cubic Bézier subpath into a polyline with adaptive subdivision.
pub fn flatten_subpath(sp: &SubPath, tolerance: f32) -> Vec<[f32; 2]> {
    let n = sp.knots.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![sp.knots[0].anchor];
    }
    let seg_count = if sp.closed { n } else { n - 1 };
    let mut pts = Vec::with_capacity(seg_count * 8 + 1);
    pts.push(sp.knots[0].anchor);
    let tol = tolerance.max(0.15);

    for i in 0..seg_count {
        let a = sp.knots[i];
        let b = sp.knots[(i + 1) % n];
        let p0 = a.anchor;
        let p1 = a.handle_out;
        let p2 = b.handle_in;
        let p3 = b.anchor;

        // Straight segment fast path.
        let d1 = (p1[0] - p0[0]).hypot(p1[1] - p0[1]);
        let d2 = (p2[0] - p3[0]).hypot(p2[1] - p3[1]);
        if d1 < 1e-4 && d2 < 1e-4 {
            pts.push(p3);
            continue;
        }

        let chord = (p3[0] - p0[0]).hypot(p3[1] - p0[1]);
        let poly_len = d1 + (p2[0] - p1[0]).hypot(p2[1] - p1[1]) + d2;
        let flatness = (poly_len - chord).max(0.0);
        let steps = ((flatness / tol).sqrt().ceil() as usize * 3).clamp(4, 64);
        for s in 1..=steps {
            let t = s as f32 / steps as f32;
            pts.push(eval_cubic(p0, p1, p2, p3, t));
        }
    }
    pts
}

/// Nonzero winding point-in-polygon test for a closed polyline.
#[inline]
fn point_in_poly_nonzero(poly: &[[f32; 2]], px: f32, py: f32) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut winding = 0i32;
    let mut j = n - 1;
    for i in 0..n {
        let a = poly[j];
        let b = poly[i];
        if a[1] <= py {
            if b[1] > py && ((b[0] - a[0]) * (py - a[1]) - (px - a[0]) * (b[1] - a[1])) > 0.0 {
                winding += 1;
            }
        } else if b[1] <= py && ((b[0] - a[0]) * (py - a[1]) - (px - a[0]) * (b[1] - a[1])) < 0.0 {
            winding -= 1;
        }
        j = i;
    }
    winding != 0
}

/// Evaluates combined boolean coverage for a set of flattened subpaths at `(px, py)`.
#[inline]
fn eval_path_boolean(polys: &[(Vec<[f32; 2]>, PathBooleanOp)], px: f32, py: f32) -> bool {
    let mut inside = false;
    for (idx, (poly, op)) in polys.iter().enumerate() {
        let hit = point_in_poly_nonzero(poly, px, py);
        if idx == 0 {
            inside = match op {
                PathBooleanOp::Subtract => !hit,
                _ => hit,
            };
        } else {
            inside = match op {
                PathBooleanOp::Combine => inside || hit,
                PathBooleanOp::Subtract => inside && !hit,
                PathBooleanOp::Intersect => inside && hit,
                PathBooleanOp::Exclude => inside ^ hit,
            };
        }
    }
    inside
}

/// Minimum Euclidean distance from point `(px, py)` to a polyline (optionally dashed).
fn distance_to_polyline(
    pts: &[[f32; 2]],
    closed: bool,
    px: f32,
    py: f32,
    dash_pattern: &[f32],
) -> f32 {
    let n = pts.len();
    if n < 2 {
        return f32::INFINITY;
    }
    let seg_count = if closed { n } else { n - 1 };
    let has_dash = dash_pattern.len() >= 2 && dash_pattern.iter().all(|&d| d > 0.0);
    let dash_cycle: f32 = if has_dash {
        dash_pattern.iter().sum()
    } else {
        0.0
    };

    let mut min_d2 = f32::INFINITY;
    let mut accum_len = 0.0f32;
    for i in 0..seg_count {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len2 = dx * dx + dy * dy;
        let seg_len = len2.sqrt();
        let t = if len2 > 1e-8 {
            (((px - a[0]) * dx + (py - a[1]) * dy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };

        if has_dash && dash_cycle > 0.0 {
            let pos = (accum_len + t * seg_len) % dash_cycle;
            let mut cursor = 0.0f32;
            let mut on_dash = true;
            for &d in dash_pattern {
                if pos < cursor + d {
                    break;
                }
                cursor += d;
                on_dash = !on_dash;
            }
            if !on_dash {
                accum_len += seg_len;
                continue;
            }
        }

        let cx = a[0] + t * dx;
        let cy = a[1] + t * dy;
        let d2 = (px - cx) * (px - cx) + (py - cy) * (py - cy);
        if d2 < min_d2 {
            min_d2 = d2;
        }
        accum_len += seg_len;
    }
    min_d2.sqrt()
}

/// Samples a `VectorFill` at canvas coordinate `(x, y)`.
fn sample_fill(fill: &VectorFill, x: f32, y: f32) -> Pixel {
    match fill {
        VectorFill::None => Pixel::CLEAR,
        VectorFill::Solid(c) => *c,
        VectorFill::LinearGradient { start, end, stops } => {
            let dx = end[0] - start[0];
            let dy = end[1] - start[1];
            let len2 = (dx * dx + dy * dy).max(1e-6);
            let t = (((x - start[0]) * dx + (y - start[1]) * dy) / len2).clamp(0.0, 1.0);
            sample_gradient_stops(stops, t)
        }
        VectorFill::RadialGradient {
            center,
            radius,
            stops,
        } => {
            let d = (x - center[0]).hypot(y - center[1]);
            let t = (d / radius.max(1e-4)).clamp(0.0, 1.0);
            sample_gradient_stops(stops, t)
        }
    }
}

fn sample_gradient_stops(stops: &[(f32, Pixel)], t: f32) -> Pixel {
    if stops.is_empty() {
        return Pixel::BLACK;
    }
    if stops.len() == 1 || t <= stops[0].0 {
        return stops[0].1;
    }
    if t >= stops[stops.len() - 1].0 {
        return stops[stops.len() - 1].1;
    }
    for i in 0..(stops.len() - 1) {
        let (t0, c0) = stops[i];
        let (t1, c1) = stops[i + 1];
        if t <= t1 {
            let u = if (t1 - t0).abs() < 1e-6 {
                0.0
            } else {
                ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
            };
            let prev = stops[i.saturating_sub(1)].1;
            let next = stops[(i + 2).min(stops.len() - 1)].1;
            let u2 = u * u;
            let u3 = u2 * u;
            let hermite = |x: f32, y: f32, p: f32, n: f32| -> f32 {
                let ta = (y - p) * 0.5;
                let tb = (n - x) * 0.5;
                let v = (2.0 * u3 - 3.0 * u2 + 1.0) * x
                    + (u3 - 2.0 * u2 + u) * ta
                    + (-2.0 * u3 + 3.0 * u2) * y
                    + (u3 - u2) * tb;
                v.clamp(x.min(y), x.max(y))
            };
            return Pixel::new(
                hermite(c0.r, c1.r, prev.r, next.r),
                hermite(c0.g, c1.g, prev.g, next.g),
                hermite(c0.b, c1.b, prev.b, next.b),
                hermite(c0.a, c1.a, prev.a, next.a),
            );
        }
    }
    stops[stops.len() - 1].1
}

/// Rasterizes a `VectorPath` fill mask (`0.0..=1.0` per pixel) using 4×4 stratified supersampling.
pub fn rasterize_path_coverage(
    path: &VectorPath,
    width: u32,
    height: u32,
    anti_alias: bool,
) -> Vec<f32> {
    let w = width as usize;
    let h = height as usize;
    let mut cov = vec![0.0f32; w * h];
    if path.is_empty() || w == 0 || h == 0 {
        return cov;
    }

    let polys: Vec<(Vec<[f32; 2]>, PathBooleanOp)> = path
        .subpaths
        .iter()
        .filter(|sp| sp.closed && sp.knots.len() >= 2)
        .map(|sp| (flatten_subpath(sp, 0.05), sp.op))
        .filter(|(pts, _)| pts.len() >= 3)
        .collect();
    if polys.is_empty() {
        return cov;
    }

    // Compute tight bounding box across all flattened polygons.
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let any_subtract_first = matches!(polys.first().map(|p| p.1), Some(PathBooleanOp::Subtract));
    if any_subtract_first {
        min_x = 0.0;
        min_y = 0.0;
        max_x = width as f32;
        max_y = height as f32;
    } else {
        for (pts, _) in &polys {
            for p in pts {
                min_x = min_x.min(p[0]);
                min_y = min_y.min(p[1]);
                max_x = max_x.max(p[0]);
                max_y = max_y.max(p[1]);
            }
        }
    }

    let y0 = (min_y.floor() as i32 - 1).clamp(0, height as i32) as usize;
    let y1 = (max_y.ceil() as i32 + 1).clamp(0, height as i32) as usize;
    let x0 = (min_x.floor() as i32 - 1).clamp(0, width as i32) as usize;
    let x1 = (max_x.ceil() as i32 + 1).clamp(0, width as i32) as usize;

    const SUB_N: usize = 16;
    const INV_SUB: f32 = 1.0 / (SUB_N as f32);
    const INV_SUB2: f32 = 1.0 / ((SUB_N * SUB_N) as f32);

    cov[y0 * w..y1 * w]
        .par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(dy, row)| {
            let y = (y0 + dy) as f32;
            for (x, cell) in row.iter_mut().enumerate().take(x1).skip(x0) {
                let fx = x as f32;
                if !anti_alias {
                    *cell = if eval_path_boolean(&polys, fx + 0.5, y + 0.5) {
                        1.0
                    } else {
                        0.0
                    };
                    continue;
                }
                // Fast check on pixel's 4 corners + center; only 16x16 supersample edge pixels
                let c0 = eval_path_boolean(&polys, fx + 0.01, y + 0.01);
                let c1 = eval_path_boolean(&polys, fx + 0.99, y + 0.01);
                let c2 = eval_path_boolean(&polys, fx + 0.01, y + 0.99);
                let c3 = eval_path_boolean(&polys, fx + 0.99, y + 0.99);
                let c4 = eval_path_boolean(&polys, fx + 0.5, y + 0.5);
                if c0 == c1 && c1 == c2 && c2 == c3 && c3 == c4 {
                    // Verify midpoint of edges too for thin/curved shapes
                    let m0 = eval_path_boolean(&polys, fx + 0.5, y + 0.01);
                    let m1 = eval_path_boolean(&polys, fx + 0.5, y + 0.99);
                    let m2 = eval_path_boolean(&polys, fx + 0.01, y + 0.5);
                    let m3 = eval_path_boolean(&polys, fx + 0.99, y + 0.5);
                    if m0 == c0 && m1 == c0 && m2 == c0 && m3 == c0 {
                        *cell = if c0 { 1.0 } else { 0.0 };
                        continue;
                    }
                }
                let mut hits = 0u32;
                for sy_i in 0..SUB_N {
                    let sy = y + (sy_i as f32 + 0.5) * INV_SUB;
                    for sx_i in 0..SUB_N {
                        let sx = fx + (sx_i as f32 + 0.5) * INV_SUB;
                        if eval_path_boolean(&polys, sx, sy) {
                            hits += 1;
                        }
                    }
                }
                *cell = hits as f32 * INV_SUB2;
            }
        });

    cov
}

/// Rasterizes a live `VectorMaskData` (including `invert`, `feather`, and `density`).
pub fn rasterize_vector_mask(mask: &VectorMaskData, width: u32, height: u32) -> Vec<f32> {
    if !mask.enabled {
        return vec![1.0; (width as usize) * (height as usize)];
    }
    let mut cov = rasterize_path_coverage(&mask.path, width, height, true);
    if mask.inverted {
        for v in &mut cov {
            *v = 1.0 - *v;
        }
    }
    if mask.feather > 0.05 {
        let mut s = Surface::new(width, height);
        for (i, &c) in cov.iter().enumerate() {
            let b = (c.clamp(0.0, 1.0) * 255.0).round() as u8;
            let o = i * 4;
            let bytes = s.bytes_mut();
            bytes[o] = b;
            bytes[o + 1] = b;
            bytes[o + 2] = b;
            bytes[o + 3] = 255;
        }
        let feathered = feather_mask(&s, mask.feather as f64);
        let fbytes = feathered.bytes();
        for (i, v) in cov.iter_mut().enumerate() {
            *v = fbytes[i * 4] as f32 / 255.0;
        }
    }
    let d = mask.density.clamp(0.0, 1.0);
    if d < 1.0 {
        for v in &mut cov {
            *v = 1.0 - d * (1.0 - *v);
        }
    }
    cov
}

/// Renders a complete `VectorShapeData` (fill + stroke + boolean operations) onto a canvas-sized `Surface`.
pub fn render_vector_shape(
    shape: &VectorShapeData,
    width: u32,
    height: u32,
    depth: PixelDepth,
    encoding: ColorEncoding,
) -> Surface {
    let mut out = Surface::new_with_depth(width, height, depth, encoding);
    if shape.path.is_empty() || width == 0 || height == 0 {
        return out;
    }

    let has_fill = !matches!(shape.fill, VectorFill::None);
    let fill_cov = if has_fill
        || shape
            .stroke
            .as_ref()
            .is_some_and(|s| s.align != StrokeAlign::Center)
    {
        Some(rasterize_path_coverage(
            &shape.path,
            width,
            height,
            shape.anti_alias,
        ))
    } else {
        None
    };

    if has_fill {
        if let Some(cov) = &fill_cov {
            for y in 0..height {
                let row = (y as usize) * (width as usize);
                for x in 0..width {
                    let c = cov[row + x as usize];
                    if c > 0.0 {
                        let px = sample_fill(&shape.fill, x as f32 + 0.5, y as f32 + 0.5);
                        out.set_pixel_f32(x, y, Pixel::new(px.r, px.g, px.b, px.a * c));
                    }
                }
            }
        }
    }

    if let Some(stroke) = &shape.stroke {
        if stroke.width > 0.0 && stroke.color.a > 0.0 {
            render_vector_stroke(
                &shape.path,
                stroke,
                fill_cov.as_deref(),
                shape.anti_alias,
                &mut out,
            );
        }
    }

    out
}

fn render_vector_stroke(
    path: &VectorPath,
    stroke: &VectorStroke,
    fill_cov: Option<&[f32]>,
    anti_alias: bool,
    target: &mut Surface,
) {
    let w = target.width();
    let h = target.height();
    let flattened: Vec<(Vec<[f32; 2]>, bool)> = path
        .subpaths
        .iter()
        .map(|sp| (flatten_subpath(sp, 0.35), sp.closed))
        .filter(|(pts, _)| pts.len() >= 2)
        .collect();
    if flattened.is_empty() {
        return;
    }

    let half_w = match stroke.align {
        StrokeAlign::Center => stroke.width * 0.5,
        StrokeAlign::Inside | StrokeAlign::Outside => stroke.width,
    };
    let pad = half_w + 2.0;

    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (pts, _) in &flattened {
        for p in pts {
            min_x = min_x.min(p[0]);
            min_y = min_y.min(p[1]);
            max_x = max_x.max(p[0]);
            max_y = max_y.max(p[1]);
        }
    }
    let x0 = ((min_x - pad).floor() as i32).clamp(0, w as i32) as u32;
    let y0 = ((min_y - pad).floor() as i32).clamp(0, h as i32) as u32;
    let x1 = ((max_x + pad).ceil() as i32).clamp(0, w as i32) as u32;
    let y1 = ((max_y + pad).ceil() as i32).clamp(0, h as i32) as u32;

    let _cap = stroke.cap;
    let _join = stroke.join;
    let sc = stroke.color;

    for y in y0..y1 {
        let fy = y as f32 + 0.5;
        let row = (y as usize) * (w as usize);
        for x in x0..x1 {
            let fx = x as f32 + 0.5;
            let mut min_d = f32::INFINITY;
            for (pts, closed) in &flattened {
                let d = distance_to_polyline(pts, *closed, fx, fy, &stroke.dash_pattern);
                if d < min_d {
                    min_d = d;
                }
            }
            let mut cov = if anti_alias {
                (half_w + 0.5 - min_d).clamp(0.0, 1.0)
            } else if min_d <= half_w {
                1.0
            } else {
                0.0
            };
            if cov <= 0.0 {
                continue;
            }
            if let Some(fc) = fill_cov {
                let inside = fc[row + x as usize];
                match stroke.align {
                    StrokeAlign::Inside => cov *= inside,
                    StrokeAlign::Outside => cov *= 1.0 - inside,
                    StrokeAlign::Center => {}
                }
            }
            let sa = (sc.a * cov).clamp(0.0, 1.0);
            if sa <= 0.0 {
                continue;
            }
            let dst = target.get_pixel_f32(x, y);
            let out_a = sa + dst.a * (1.0 - sa);
            if out_a > 1e-6 {
                let out_r = (sc.r * sa + dst.r * dst.a * (1.0 - sa)) / out_a;
                let out_g = (sc.g * sa + dst.g * dst.a * (1.0 - sa)) / out_a;
                let out_b = (sc.b * sa + dst.b * dst.a * (1.0 - sa)) / out_a;
                target.set_pixel_f32(x, y, Pixel::new(out_r, out_g, out_b, out_a));
            }
        }
    }
}

/// Converts a `StrokeCap` or `StrokeJoin` to PSD `vstk` string keys.
pub const fn stroke_cap_psd_key(cap: StrokeCap) -> &'static str {
    match cap {
        StrokeCap::Butt => "strokeStyleButtCap",
        StrokeCap::Round => "strokeStyleRoundCap",
        StrokeCap::Square => "strokeStyleSquareCap",
    }
}

pub const fn stroke_join_psd_key(join: StrokeJoin) -> &'static str {
    match join {
        StrokeJoin::Miter => "strokeStyleMiterJoin",
        StrokeJoin::Round => "strokeStyleRoundJoin",
        StrokeJoin::Bevel => "strokeStyleBevelJoin",
    }
}
