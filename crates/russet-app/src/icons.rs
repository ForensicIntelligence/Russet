//! Crisp, cross-platform pure-Rust 2D vector icons (`egui::Painter`) for Russet.
//! Zero external icon files, zero Unicode missing-glyph boxes, Retina-sharp on macOS/Windows/Linux.

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke, Vec2};

use crate::state::ActiveTool;

/// Standard stroke color for inactive/active Photato icons.
pub fn icon_color(active: bool) -> Color32 {
    if active {
        Color32::from_rgb(245, 247, 252)
    } else {
        Color32::from_rgb(206, 208, 214)
    }
}

/// Draws a dashed line segment between `a` and `b`.
fn draw_dashed_line(
    painter: &egui::Painter,
    a: Pos2,
    b: Pos2,
    dash: f32,
    gap: f32,
    stroke: Stroke,
) {
    let diff = b - a;
    let len = diff.length();
    if len < 0.5 {
        return;
    }
    let dir = diff / len;
    let mut t = 0.0;
    while t < len {
        let t1 = (t + dash).min(len);
        painter.line_segment([a + dir * t, a + dir * t1], stroke);
        t += dash + gap;
    }
}

/// Draws a dashed rectangle.
fn draw_dashed_rect(painter: &egui::Painter, r: Rect, stroke: Stroke) {
    draw_dashed_line(painter, r.left_top(), r.right_top(), 2.5, 2.0, stroke);
    draw_dashed_line(painter, r.right_top(), r.right_bottom(), 2.5, 2.0, stroke);
    draw_dashed_line(painter, r.right_bottom(), r.left_bottom(), 2.5, 2.0, stroke);
    draw_dashed_line(painter, r.left_bottom(), r.left_top(), 2.5, 2.0, stroke);
}

/// Draws a dashed ellipse/circle.
fn draw_dashed_circle(painter: &egui::Painter, c: Pos2, rad: f32, stroke: Stroke) {
    let segs = 12;
    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let a1 = ((i as f32 + 0.55) / segs as f32) * std::f32::consts::TAU;
        let p0 = c + Vec2::angled(a0) * rad;
        let p1 = c + Vec2::angled(a1) * rad;
        painter.line_segment([p0, p1], stroke);
    }
}

/// Draws a crisp anti-aliased Photoshop-style vector icon for any of the 60+ `ActiveTool` variants.
pub fn draw_tool_icon(painter: &egui::Painter, rect: Rect, tool: ActiveTool, active: bool) {
    let col = icon_color(active);
    let dim = Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 150);
    let st = Stroke::new(1.35_f32, col);
    let st_thin = Stroke::new(1.1_f32, col);
    let c = rect.center();
    let s = (rect.width().min(rect.height()) * 0.38).clamp(5.0, 11.0);

    match tool {
        // 1. Move / Artboard
        ActiveTool::Move => {
            // 4-way crossed move arrows
            let l = s * 0.92;
            let a = s * 0.30;
            painter.line_segment([c - Vec2::new(l, 0.0), c + Vec2::new(l, 0.0)], st);
            painter.line_segment([c - Vec2::new(0.0, l), c + Vec2::new(0.0, l)], st);
            for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                let tip = c + Vec2::new(dx * l, dy * l);
                let perp = Vec2::new(-dy, dx) * a;
                let back = tip - Vec2::new(dx, dy) * a;
                painter.line_segment([tip, back + perp], st_thin);
                painter.line_segment([tip, back - perp], st_thin);
            }
        }
        ActiveTool::Artboard => {
            let r = Rect::from_center_size(c, Vec2::splat(s * 1.35));
            painter.rect_stroke(r, 1.0, st_thin, egui::StrokeKind::Middle);
            painter.line_segment([r.left_top() - Vec2::new(2.5, 0.0), r.left_top()], st_thin);
            painter.line_segment([r.left_top() - Vec2::new(0.0, 2.5), r.left_top()], st_thin);
            painter.line_segment(
                [r.right_bottom(), r.right_bottom() + Vec2::new(2.5, 0.0)],
                st_thin,
            );
            painter.line_segment(
                [r.right_bottom(), r.right_bottom() + Vec2::new(0.0, 2.5)],
                st_thin,
            );
        }

        // 2. Marquee
        ActiveTool::Marquee => {
            let r = Rect::from_center_size(c, Vec2::new(s * 1.75, s * 1.35));
            draw_dashed_rect(painter, r, st);
        }
        ActiveTool::EllipticalMarquee => {
            draw_dashed_circle(painter, c, s * 0.82, st);
        }
        ActiveTool::RowMarquee => {
            let r = Rect::from_center_size(c, Vec2::new(s * 1.8, s * 0.45));
            draw_dashed_rect(painter, r, st_thin);
        }
        ActiveTool::ColumnMarquee => {
            let r = Rect::from_center_size(c, Vec2::new(s * 0.45, s * 1.8));
            draw_dashed_rect(painter, r, st_thin);
        }

        // 3. Lasso
        ActiveTool::Lasso | ActiveTool::MagneticLasso => {
            let pts: Vec<Pos2> = (0..18)
                .map(|i| {
                    let th = (i as f32 / 18.0) * std::f32::consts::TAU;
                    Pos2::new(
                        c.x + th.cos() * s * 0.85,
                        c.y - s * 0.12 + th.sin() * s * 0.58,
                    )
                })
                .collect();
            painter.add(Shape::closed_line(pts, st));
            let knot = Pos2::new(c.x - s * 0.35, c.y + s * 0.44);
            painter.circle_stroke(knot, 2.0, st_thin);
            painter.line_segment(
                [knot + Vec2::new(0.0, 2.0), knot + Vec2::new(0.0, s * 0.55)],
                st,
            );
        }
        ActiveTool::PolygonLasso => {
            let pts = vec![
                c + Vec2::new(-s * 0.75, -s * 0.55),
                c + Vec2::new(s * 0.65, -s * 0.70),
                c + Vec2::new(s * 0.80, s * 0.35),
                c + Vec2::new(-s * 0.25, s * 0.60),
                c + Vec2::new(-s * 0.80, s * 0.15),
            ];
            painter.add(Shape::closed_line(pts, st));
        }

        // 4. Smart Selection / Magic Wand
        ActiveTool::ObjectSelection => {
            let r = Rect::from_center_size(c - Vec2::new(1.5, 1.5), Vec2::splat(s * 1.35));
            draw_dashed_rect(painter, r, st_thin);
            let tip = c + Vec2::new(s * 0.15, s * 0.10);
            painter.add(Shape::convex_polygon(
                vec![
                    tip,
                    tip + Vec2::new(0.0, s * 0.82),
                    tip + Vec2::new(s * 0.62, s * 0.58),
                ],
                col,
                Stroke::NONE,
            ));
        }
        ActiveTool::QuickSelection | ActiveTool::MagicWand => {
            // Diagonal wand handle + sparkling star rays at tip
            let tip = c + Vec2::new(-s * 0.32, -s * 0.32);
            let tail = c + Vec2::new(s * 0.78, s * 0.78);
            painter.line_segment([tip + Vec2::splat(1.8), tail], Stroke::new(2.0_f32, col));
            painter.circle_filled(tip, 1.8, col);
            for i in 0..6 {
                let a = (i as f32 / 6.0) * std::f32::consts::TAU;
                let p0 = tip + Vec2::angled(a) * 3.0;
                let p1 = tip + Vec2::angled(a) * 5.8;
                painter.line_segment([p0, p1], st_thin);
            }
        }

        // 5. Crop / Slice
        ActiveTool::Crop | ActiveTool::PerspectiveCrop => {
            let d = s * 0.60;
            let e = s * 0.92;
            painter.line_segment([c + Vec2::new(-e, -d), c + Vec2::new(d, -d)], st);
            painter.line_segment([c + Vec2::new(d, -d), c + Vec2::new(d, e)], st);
            painter.line_segment([c + Vec2::new(-d, -e), c + Vec2::new(-d, d)], st);
            painter.line_segment([c + Vec2::new(-d, d), c + Vec2::new(e, d)], st);
            painter.line_segment(
                [c + Vec2::new(-d, d), c + Vec2::new(d, -d)],
                Stroke::new(0.9_f32, dim),
            );
        }
        ActiveTool::Slice | ActiveTool::SliceSelect => {
            painter.add(Shape::convex_polygon(
                vec![
                    c + Vec2::new(-s * 0.75, s * 0.70),
                    c + Vec2::new(s * 0.55, -s * 0.75),
                    c + Vec2::new(s * 0.80, -s * 0.35),
                    c + Vec2::new(-s * 0.25, s * 0.70),
                ],
                col,
                Stroke::NONE,
            ));
        }

        // 6. Frame
        ActiveTool::Frame => {
            let r = Rect::from_center_size(c, Vec2::splat(s * 1.55));
            painter.rect_stroke(r, 1.0, st, egui::StrokeKind::Middle);
            painter.line_segment([r.left_top(), r.right_bottom()], st_thin);
            painter.line_segment([r.right_top(), r.left_bottom()], st_thin);
        }

        // 7. Eyedropper / Sampler / Ruler / Count
        ActiveTool::Eyedropper | ActiveTool::ColorSampler => {
            let tip = c + Vec2::new(-s * 0.78, s * 0.78);
            let mid = c + Vec2::new(s * 0.25, -s * 0.25);
            let bulb = c + Vec2::new(s * 0.62, -s * 0.62);
            painter.line_segment([tip, mid], Stroke::new(2.2_f32, col));
            painter.line_segment(
                [
                    mid + Vec2::new(-s * 0.35, -s * 0.35),
                    mid + Vec2::new(s * 0.35, s * 0.35),
                ],
                Stroke::new(2.0_f32, col),
            );
            painter.circle_filled(bulb, s * 0.30, col);
        }
        ActiveTool::Ruler => {
            let a = c + Vec2::new(-s * 0.82, s * 0.42);
            let b = c + Vec2::new(s * 0.82, -s * 0.42);
            painter.line_segment([a, b], Stroke::new(2.2_f32, col));
            for i in 0..=4 {
                let t = i as f32 / 4.0;
                let p = a + (b - a) * t;
                painter.line_segment([p, p + Vec2::new(-1.5, -3.5)], st_thin);
            }
        }
        ActiveTool::Note => {
            let r = Rect::from_center_size(c, Vec2::new(s * 1.35, s * 1.45));
            painter.rect_stroke(r, 1.5, st, egui::StrokeKind::Middle);
            painter.line_segment(
                [
                    c + Vec2::new(-s * 0.40, -s * 0.25),
                    c + Vec2::new(s * 0.40, -s * 0.25),
                ],
                st_thin,
            );
            painter.line_segment(
                [
                    c + Vec2::new(-s * 0.40, s * 0.15),
                    c + Vec2::new(s * 0.25, s * 0.15),
                ],
                st_thin,
            );
        }
        ActiveTool::Count => {
            painter.circle_stroke(c - Vec2::new(2.0, 2.0), s * 0.45, st);
            painter.circle_filled(c + Vec2::new(s * 0.45, s * 0.45), 2.2, col);
        }

        // 8. Healing / Retouch
        ActiveTool::SpotHealing
        | ActiveTool::Remove
        | ActiveTool::HealingBrush
        | ActiveTool::Patch
        | ActiveTool::ContentAwareMove
        | ActiveTool::RedEye => {
            // Angled band-aid capsule with dots
            let p0 = c + Vec2::new(-s * 0.55, s * 0.55);
            let p1 = c + Vec2::new(s * 0.55, -s * 0.55);
            painter.line_segment([p0, p1], Stroke::new(s * 0.75, dim));
            painter.line_segment([p0, p1], Stroke::new(1.5_f32, col));
            painter.circle_filled(c, 1.5, col);
            painter.circle_filled(c + Vec2::new(-s * 0.5, -s * 0.5), 1.4, col);
        }

        // 9. Brush / Pencil / Mixer
        ActiveTool::Brush | ActiveTool::ColorReplacement | ActiveTool::MixerBrush => {
            let handle_top = c + Vec2::new(s * 0.78, -s * 0.78);
            let ferrule = c + Vec2::new(-s * 0.05, s * 0.05);
            painter.line_segment([handle_top, ferrule], Stroke::new(2.6_f32, col));
            // Brush bristle teardrop tip
            let tip = vec![
                ferrule + Vec2::new(-s * 0.15, -s * 0.15),
                ferrule + Vec2::new(s * 0.22, s * 0.22),
                c + Vec2::new(-s * 0.35, s * 0.72),
                c + Vec2::new(-s * 0.85, s * 0.78),
                c + Vec2::new(-s * 0.58, s * 0.25),
            ];
            painter.add(Shape::convex_polygon(tip, col, Stroke::NONE));
        }
        ActiveTool::Pencil => {
            let top = c + Vec2::new(s * 0.68, -s * 0.68);
            let bot = c + Vec2::new(-s * 0.42, s * 0.42);
            painter.line_segment([top, bot], Stroke::new(2.8_f32, col));
            painter.add(Shape::convex_polygon(
                vec![
                    bot + Vec2::new(-1.5, -1.5),
                    bot + Vec2::new(1.5, 1.5),
                    c + Vec2::new(-s * 0.82, s * 0.82),
                ],
                col,
                Stroke::NONE,
            ));
        }

        // 10. Clone / Pattern Stamp
        ActiveTool::CloneStamp | ActiveTool::PatternStamp => {
            // Rubber stamp silhouette
            painter.circle_filled(c + Vec2::new(0.0, -s * 0.48), s * 0.30, col);
            painter.line_segment(
                [c + Vec2::new(0.0, -s * 0.25), c + Vec2::new(0.0, s * 0.20)],
                Stroke::new(2.4_f32, col),
            );
            let base = Rect::from_min_max(
                c + Vec2::new(-s * 0.75, s * 0.20),
                c + Vec2::new(s * 0.75, s * 0.58),
            );
            painter.rect_filled(base, 1.5, col);
            painter.line_segment(
                [
                    c + Vec2::new(-s * 0.85, s * 0.78),
                    c + Vec2::new(s * 0.85, s * 0.78),
                ],
                st,
            );
        }

        // 11. History Brush
        ActiveTool::HistoryBrush | ActiveTool::ArtHistoryBrush => {
            // Curved undo arc + brush tip
            let pts: Vec<Pos2> = (0..10)
                .map(|i| {
                    let a = -2.4 + (i as f32 / 9.0) * 3.8;
                    c + Vec2::angled(a) * (s * 0.68)
                })
                .collect();
            painter.add(Shape::line(pts, st));
            let ah = c + Vec2::angled(-2.4) * (s * 0.68);
            painter.line_segment([ah, ah + Vec2::new(3.5, 0.5)], st_thin);
            painter.line_segment([ah, ah + Vec2::new(0.5, 3.5)], st_thin);
            painter.circle_filled(c, 2.0, col);
        }

        // 12. Erasers
        ActiveTool::Eraser | ActiveTool::BackgroundEraser | ActiveTool::MagicEraser => {
            let poly = vec![
                c + Vec2::new(-s * 0.20, -s * 0.68),
                c + Vec2::new(s * 0.78, -s * 0.10),
                c + Vec2::new(s * 0.15, s * 0.68),
                c + Vec2::new(-s * 0.78, s * 0.12),
            ];
            painter.add(Shape::closed_line(poly.clone(), st));
            let lower = vec![
                c + Vec2::new(-s * 0.49, -s * 0.28),
                c + Vec2::new(s * 0.46, s * 0.29),
                c + Vec2::new(s * 0.15, s * 0.68),
                c + Vec2::new(-s * 0.78, s * 0.12),
            ];
            painter.add(Shape::convex_polygon(lower, col, Stroke::NONE));
            painter.line_segment(
                [
                    c + Vec2::new(-s * 0.10, s * 0.72),
                    c + Vec2::new(s * 0.82, s * 0.72),
                ],
                st_thin,
            );
        }

        // 13. Gradient / Paint Bucket
        ActiveTool::Gradient => {
            let r = Rect::from_center_size(c, Vec2::new(s * 1.65, s * 1.35));
            let bands = 6;
            let bw = r.width() / bands as f32;
            for i in 0..bands {
                let t = i as f32 / (bands - 1) as f32;
                let v = (45.0 + t * 185.0) as u8;
                let br = Rect::from_min_size(
                    Pos2::new(r.left() + i as f32 * bw, r.top()),
                    Vec2::new(bw + 0.5, r.height()),
                );
                painter.rect_filled(br, 0.0, Color32::from_rgb(v, v, v));
            }
            painter.rect_stroke(r, 1.0, st_thin, egui::StrokeKind::Middle);
        }
        ActiveTool::PaintBucket => {
            // Tilted bucket + paint drop
            let poly = vec![
                c + Vec2::new(-s * 0.55, -s * 0.10),
                c + Vec2::new(s * 0.10, -s * 0.72),
                c + Vec2::new(s * 0.72, -s * 0.10),
                c + Vec2::new(s * 0.05, s * 0.55),
            ];
            painter.add(Shape::closed_line(poly, st));
            painter.circle_filled(c + Vec2::new(-s * 0.62, s * 0.55), s * 0.24, col);
        }

        // 14. Focus (Blur / Sharpen / Smudge)
        ActiveTool::BlurBrush => {
            // Water droplet
            let top = c + Vec2::new(0.0, -s * 0.85);
            let pts = vec![
                top,
                c + Vec2::new(s * 0.58, s * 0.18),
                c + Vec2::new(s * 0.42, s * 0.68),
                c + Vec2::new(0.0, s * 0.82),
                c + Vec2::new(-s * 0.42, s * 0.68),
                c + Vec2::new(-s * 0.58, s * 0.18),
            ];
            painter.add(Shape::closed_line(pts, st));
        }
        ActiveTool::SharpenBrush => {
            let pts = vec![
                c + Vec2::new(0.0, -s * 0.82),
                c + Vec2::new(s * 0.75, s * 0.72),
                c + Vec2::new(-s * 0.75, s * 0.72),
            ];
            painter.add(Shape::closed_line(pts, st));
        }
        ActiveTool::SmudgeBrush => {
            painter.line_segment(
                [
                    c + Vec2::new(-s * 0.5, -s * 0.5),
                    c + Vec2::new(s * 0.4, s * 0.5),
                ],
                Stroke::new(2.2_f32, col),
            );
            painter.circle_filled(c + Vec2::new(s * 0.45, s * 0.55), s * 0.28, col);
        }

        // 15. Toning (Dodge / Burn / Sponge)
        ActiveTool::Dodge => {
            let head = c + Vec2::new(-s * 0.28, -s * 0.28);
            painter.circle_filled(head, s * 0.44, col);
            painter.line_segment(
                [head + Vec2::splat(s * 0.28), c + Vec2::splat(s * 0.80)],
                Stroke::new(2.0_f32, col),
            );
        }
        ActiveTool::Burn => {
            painter.circle_stroke(c + Vec2::new(0.0, s * 0.15), s * 0.55, st);
            painter.line_segment(
                [
                    c + Vec2::new(-s * 0.55, -s * 0.25),
                    c + Vec2::new(s * 0.45, -s * 0.55),
                ],
                st,
            );
        }
        ActiveTool::Sponge => {
            let r = Rect::from_center_size(c, Vec2::new(s * 1.5, s * 1.05));
            painter.rect_stroke(r, s * 0.4, st, egui::StrokeKind::Middle);
            painter.circle_filled(c + Vec2::new(-2.5, -1.0), 1.0, col);
            painter.circle_filled(c + Vec2::new(2.0, 1.5), 1.0, col);
        }

        // 16. Pen
        ActiveTool::Pen | ActiveTool::FreeformPen | ActiveTool::CurvaturePen => {
            let nib = vec![
                c + Vec2::new(0.0, -s * 0.88),
                c + Vec2::new(s * 0.55, s * 0.18),
                c + Vec2::new(s * 0.30, s * 0.78),
                c + Vec2::new(-s * 0.30, s * 0.78),
                c + Vec2::new(-s * 0.55, s * 0.18),
            ];
            painter.add(Shape::closed_line(nib, st));
            painter.line_segment([c + Vec2::new(0.0, -s * 0.82), c], st_thin);
            painter.circle_filled(c + Vec2::new(0.0, s * 0.08), 1.8, col);
        }

        // 17. Type
        ActiveTool::HorizontalType | ActiveTool::VerticalType | ActiveTool::TypeMask => {
            let top_y = c.y - s * 0.74;
            let bot_y = c.y + s * 0.78;
            painter.line_segment(
                [
                    Pos2::new(c.x - s * 0.70, top_y),
                    Pos2::new(c.x + s * 0.70, top_y),
                ],
                Stroke::new(2.0_f32, col),
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - s * 0.70, top_y),
                    Pos2::new(c.x - s * 0.70, top_y + s * 0.30),
                ],
                st_thin,
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + s * 0.70, top_y),
                    Pos2::new(c.x + s * 0.70, top_y + s * 0.30),
                ],
                st_thin,
            );
            painter.line_segment(
                [Pos2::new(c.x, top_y), Pos2::new(c.x, bot_y)],
                Stroke::new(2.0_f32, col),
            );
            painter.line_segment(
                [
                    Pos2::new(c.x - s * 0.38, bot_y),
                    Pos2::new(c.x + s * 0.38, bot_y),
                ],
                st,
            );
        }

        // 18. Path Selection / Direct Selection
        ActiveTool::PathSelection => {
            let arrow = vec![
                c + Vec2::new(-s * 0.38, -s * 0.82),
                c + Vec2::new(-s * 0.38, s * 0.65),
                c + Vec2::new(-s * 0.02, s * 0.30),
                c + Vec2::new(s * 0.52, s * 0.30),
            ];
            painter.add(Shape::convex_polygon(arrow, col, Stroke::NONE));
        }
        ActiveTool::DirectSelection => {
            let arrow = vec![
                c + Vec2::new(-s * 0.38, -s * 0.82),
                c + Vec2::new(-s * 0.38, s * 0.65),
                c + Vec2::new(-s * 0.02, s * 0.30),
                c + Vec2::new(s * 0.52, s * 0.30),
            ];
            painter.add(Shape::closed_line(arrow, st));
        }

        // 19. Shapes
        ActiveTool::Rectangle => {
            let r = Rect::from_center_size(c, Vec2::new(s * 1.60, s * 1.20));
            painter.rect_filled(r, 1.5, col);
        }
        ActiveTool::Ellipse => {
            painter.circle_filled(c, s * 0.75, col);
        }
        ActiveTool::Triangle => {
            let pts = vec![
                c + Vec2::new(0.0, -s * 0.78),
                c + Vec2::new(s * 0.78, s * 0.68),
                c + Vec2::new(-s * 0.78, s * 0.68),
            ];
            painter.add(Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        ActiveTool::Polygon => {
            let pts: Vec<Pos2> = (0..6)
                .map(|i| {
                    c + Vec2::angled(i as f32 * std::f32::consts::TAU / 6.0 - 0.5) * (s * 0.78)
                })
                .collect();
            painter.add(Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        ActiveTool::Star => {
            let pts: Vec<Pos2> = (0..10)
                .map(|i| {
                    let r = if i % 2 == 0 { s * 0.84 } else { s * 0.38 };
                    let a = i as f32 * std::f32::consts::TAU / 10.0 - std::f32::consts::FRAC_PI_2;
                    c + Vec2::angled(a) * r
                })
                .collect();
            painter.add(Shape::closed_line(pts, st));
        }
        ActiveTool::Line => {
            painter.line_segment(
                [
                    c + Vec2::new(-s * 0.78, s * 0.65),
                    c + Vec2::new(s * 0.78, -s * 0.65),
                ],
                Stroke::new(2.0_f32, col),
            );
        }
        ActiveTool::CustomShape => {
            // Blob/amoeba custom shape glyph
            let pts: Vec<Pos2> = (0..12)
                .map(|i| {
                    let a = i as f32 * std::f32::consts::TAU / 12.0;
                    let r = s * (0.58 + 0.22 * (a * 3.0).sin());
                    c + Vec2::angled(a) * r
                })
                .collect();
            painter.add(Shape::closed_line(pts, st));
        }

        // 20. Hand / Rotate View
        ActiveTool::Hand => {
            // Open palm + fingers
            let palm = Rect::from_min_max(
                c + Vec2::new(-s * 0.45, -s * 0.05),
                c + Vec2::new(s * 0.48, s * 0.75),
            );
            painter.rect_filled(palm, 2.5, col);
            for (fx, fy) in [(-0.38, -0.58), (-0.12, -0.78), (0.14, -0.72), (0.38, -0.52)] {
                painter.line_segment(
                    [c + Vec2::new(s * fx, 0.0), c + Vec2::new(s * fx, s * fy)],
                    Stroke::new(1.8_f32, col),
                );
            }
            painter.line_segment(
                [
                    c + Vec2::new(-s * 0.42, s * 0.35),
                    c + Vec2::new(-s * 0.78, s * 0.05),
                ],
                Stroke::new(1.8_f32, col),
            );
        }
        ActiveTool::RotateView => {
            let pts: Vec<Pos2> = (0..12)
                .map(|i| c + Vec2::angled(i as f32 * 0.42) * (s * 0.72))
                .collect();
            painter.add(Shape::line(pts, st));
            painter.circle_filled(c, 1.8, col);
        }

        // 21. Zoom
        ActiveTool::Zoom => {
            let lens = c + Vec2::new(-s * 0.22, -s * 0.22);
            painter.circle_stroke(lens, s * 0.56, Stroke::new(1.6_f32, col));
            painter.line_segment(
                [lens + Vec2::splat(s * 0.38), c + Vec2::splat(s * 0.85)],
                Stroke::new(2.2_f32, col),
            );
        }
    }
}

/// Action returned by the overlapping Photoshop FG/BG Swatch Stack widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwatchWidgetAction {
    None,
    EditFg,
    EditBg,
    Swap,
    ResetDefault,
}

/// Renders Photoshop's iconic overlapping Foreground/Background swatch stack with
/// mini B&W reset squares (`D`) and curved swap arrows (`X`).
pub fn show_fg_bg_swatch_stack(ui: &mut egui::Ui, fg: [u8; 3], bg: [u8; 3]) -> SwatchWidgetAction {
    let size = Vec2::new(34.0, 34.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let painter = ui.painter_at(rect);

    let bg_rect = Rect::from_min_size(rect.min + Vec2::new(13.0, 13.0), Vec2::splat(18.0));
    let fg_rect = Rect::from_min_size(rect.min + Vec2::new(3.0, 3.0), Vec2::splat(18.0));
    let reset_rect = Rect::from_min_size(rect.min + Vec2::new(1.0, 23.0), Vec2::splat(10.0));
    let swap_rect = Rect::from_min_size(rect.min + Vec2::new(23.0, 1.0), Vec2::splat(10.0));

    // BG square (back)
    painter.rect_filled(bg_rect, 1.5, Color32::from_rgb(bg[0], bg[1], bg[2]));
    painter.rect_stroke(
        bg_rect,
        1.5,
        Stroke::new(1.0_f32, Color32::from_rgb(200, 200, 204)),
        egui::StrokeKind::Outside,
    );

    // FG square (front)
    painter.rect_filled(fg_rect, 1.5, Color32::from_rgb(fg[0], fg[1], fg[2]));
    painter.rect_stroke(
        fg_rect,
        1.5,
        Stroke::new(1.2_f32, Color32::from_rgb(235, 235, 240)),
        egui::StrokeKind::Outside,
    );
    painter.rect_stroke(
        fg_rect.expand(1.0),
        1.5,
        Stroke::new(1.0_f32, Color32::from_rgb(30, 30, 34)),
        egui::StrokeKind::Outside,
    );

    // Mini B&W reset icon (bottom-left)
    let r_w = Rect::from_min_size(reset_rect.min + Vec2::new(3.5, 3.5), Vec2::splat(5.5));
    let r_b = Rect::from_min_size(reset_rect.min + Vec2::new(0.5, 0.5), Vec2::splat(5.5));
    painter.rect_filled(r_w, 0.5, Color32::WHITE);
    painter.rect_filled(r_b, 0.5, Color32::BLACK);
    painter.rect_stroke(
        r_b,
        0.5,
        Stroke::new(0.8_f32, Color32::from_rgb(200, 200, 205)),
        egui::StrokeKind::Outside,
    );

    // Curved swap arrows (top-right)
    let sc = swap_rect.center();
    let st = Stroke::new(1.1_f32, Color32::from_rgb(210, 212, 218));
    painter.line_segment([sc + Vec2::new(-3.5, -2.5), sc + Vec2::new(2.5, -2.5)], st);
    painter.line_segment([sc + Vec2::new(2.5, -2.5), sc + Vec2::new(2.5, 3.5)], st);
    painter.line_segment([sc + Vec2::new(-3.5, -2.5), sc + Vec2::new(-1.2, -4.5)], st);
    painter.line_segment([sc + Vec2::new(-3.5, -2.5), sc + Vec2::new(-1.2, -0.5)], st);
    painter.line_segment([sc + Vec2::new(2.5, 3.5), sc + Vec2::new(0.5, 1.2)], st);
    painter.line_segment([sc + Vec2::new(2.5, 3.5), sc + Vec2::new(4.5, 1.2)], st);

    let resp = resp.on_hover_text(
        "Foreground / Background Color  •  Click top-right to Swap (X)  •  Click bottom-left to Reset B&W (D)",
    );
    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            if swap_rect.expand(2.0).contains(pos) {
                return SwatchWidgetAction::Swap;
            }
            if reset_rect.expand(2.0).contains(pos) {
                return SwatchWidgetAction::ResetDefault;
            }
            if fg_rect.contains(pos) {
                return SwatchWidgetAction::EditFg;
            }
            if bg_rect.contains(pos) {
                return SwatchWidgetAction::EditBg;
            }
        }
    }
    SwatchWidgetAction::None
}

/// Draws Photoshop's Quick Mask icon (dotted circle inside a rounded rectangle).
pub fn draw_quick_mask_icon(painter: &egui::Painter, rect: Rect, active: bool) {
    let col = if active {
        Color32::from_rgb(245, 92, 92)
    } else {
        icon_color(false)
    };
    let r = Rect::from_center_size(rect.center(), Vec2::new(14.0, 11.0));
    painter.rect_stroke(r, 1.5, Stroke::new(1.2_f32, col), egui::StrokeKind::Middle);
    draw_dashed_circle(painter, rect.center(), 3.4, Stroke::new(1.2_f32, col));
}

/// Draws Photoshop's Selection Mode icon (New / Add / Subtract / Intersect).
pub fn draw_selection_mode_icon(
    painter: &egui::Painter,
    rect: Rect,
    mode_idx: usize,
    active: bool,
) {
    let col = icon_color(active);
    let dim = Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 100);
    let st = Stroke::new(1.1_f32, col);
    let c = rect.center();
    let r1 = Rect::from_center_size(c + Vec2::new(-2.2, -2.2), Vec2::splat(7.5));
    let r2 = Rect::from_center_size(c + Vec2::new(2.2, 2.2), Vec2::splat(7.5));
    match mode_idx {
        0 => {
            let r = Rect::from_center_size(c, Vec2::splat(9.0));
            painter.rect_filled(r, 0.5, dim);
            painter.rect_stroke(r, 0.5, st, egui::StrokeKind::Middle);
        }
        1 => {
            painter.rect_filled(r1, 0.5, dim);
            painter.rect_filled(r2, 0.5, dim);
            painter.rect_stroke(r1, 0.5, st, egui::StrokeKind::Middle);
            painter.rect_stroke(r2, 0.5, st, egui::StrokeKind::Middle);
        }
        2 => {
            painter.rect_filled(r1, 0.5, dim);
            painter.rect_stroke(r1, 0.5, st, egui::StrokeKind::Middle);
            painter.rect_stroke(r2, 0.5, st, egui::StrokeKind::Middle);
        }
        _ => {
            painter.rect_stroke(r1, 0.5, st, egui::StrokeKind::Middle);
            painter.rect_stroke(r2, 0.5, st, egui::StrokeKind::Middle);
            let inter = r1.intersect(r2);
            painter.rect_filled(inter, 0.5, col);
        }
    }
}

/// Draws one of Photoshop's 5 Layer Lock icons (0=Transparent, 1=Image, 2=Position, 3=AutoNest, 4=All).
pub fn draw_lock_icon(painter: &egui::Painter, rect: Rect, kind: usize, active: bool) {
    let col = if active {
        Color32::from_rgb(76, 153, 240)
    } else {
        icon_color(false)
    };
    let st = Stroke::new(1.2_f32, col);
    let c = rect.center();
    match kind {
        0 => {
            // Checkerboard (Lock Transparent Pixels)
            let sz = 3.2;
            let o = c - Vec2::splat(sz * 1.5);
            for gy in 0..3 {
                for gx in 0..3 {
                    if (gx + gy) % 2 == 0 {
                        painter.rect_filled(
                            Rect::from_min_size(
                                o + Vec2::new(gx as f32 * sz, gy as f32 * sz),
                                Vec2::splat(sz),
                            ),
                            0.0,
                            col,
                        );
                    }
                }
            }
        }
        1 => {
            // Brush (Lock Image Pixels)
            draw_tool_icon(painter, rect.shrink(1.5), ActiveTool::Brush, active);
        }
        2 => {
            // Move 4-way (Lock Position)
            draw_tool_icon(painter, rect.shrink(1.5), ActiveTool::Move, active);
        }
        3 => {
            // Brackets (Prevent Auto-Nesting)
            let d = 4.5;
            painter.line_segment([c + Vec2::new(-d, -d), c + Vec2::new(-d, d)], st);
            painter.line_segment([c + Vec2::new(d, -d), c + Vec2::new(d, d)], st);
            painter.circle_filled(c, 1.5, col);
        }
        _ => {
            // Padlock (Lock All)
            let body = Rect::from_min_max(c + Vec2::new(-4.5, -0.5), c + Vec2::new(4.5, 5.5));
            painter.rect_filled(body, 1.0, col);
            let arc: Vec<Pos2> = (0..=8)
                .map(|i| {
                    let a = std::f32::consts::PI + (i as f32 / 8.0) * std::f32::consts::PI;
                    c + Vec2::new(a.cos() * 2.8, -0.5 + a.sin() * 3.5)
                })
                .collect();
            painter.add(Shape::line(arc, st));
        }
    }
}

/// Draws Photoshop's 6 Align icons (0=Left, 1=CenterH, 2=Right, 3=Top, 4=CenterV, 5=Bottom).
pub fn draw_align_icon(painter: &egui::Painter, rect: Rect, kind: usize) {
    let col = icon_color(false);
    let st = Stroke::new(1.2_f32, col);
    let c = rect.center();
    let d = 5.5;
    match kind {
        0 => {
            painter.line_segment([c + Vec2::new(-d, -d), c + Vec2::new(-d, d)], st);
            painter.rect_filled(
                Rect::from_min_size(c + Vec2::new(-d + 2.0, -4.0), Vec2::new(8.0, 3.0)),
                0.5,
                col,
            );
            painter.rect_filled(
                Rect::from_min_size(c + Vec2::new(-d + 2.0, 1.0), Vec2::new(5.0, 3.0)),
                0.5,
                col,
            );
        }
        1 => {
            painter.line_segment([c + Vec2::new(0.0, -d), c + Vec2::new(0.0, d)], st);
            painter.rect_filled(
                Rect::from_center_size(c + Vec2::new(0.0, -2.5), Vec2::new(9.0, 3.0)),
                0.5,
                col,
            );
            painter.rect_filled(
                Rect::from_center_size(c + Vec2::new(0.0, 2.5), Vec2::new(5.5, 3.0)),
                0.5,
                col,
            );
        }
        2 => {
            painter.line_segment([c + Vec2::new(d, -d), c + Vec2::new(d, d)], st);
            painter.rect_filled(
                Rect::from_min_size(c + Vec2::new(d - 10.0, -4.0), Vec2::new(8.0, 3.0)),
                0.5,
                col,
            );
            painter.rect_filled(
                Rect::from_min_size(c + Vec2::new(d - 7.0, 1.0), Vec2::new(5.0, 3.0)),
                0.5,
                col,
            );
        }
        3 => {
            painter.line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, -d)], st);
            painter.rect_filled(
                Rect::from_min_size(c + Vec2::new(-4.0, -d + 2.0), Vec2::new(3.0, 8.0)),
                0.5,
                col,
            );
            painter.rect_filled(
                Rect::from_min_size(c + Vec2::new(1.0, -d + 2.0), Vec2::new(3.0, 5.0)),
                0.5,
                col,
            );
        }
        4 => {
            painter.line_segment([c + Vec2::new(-d, 0.0), c + Vec2::new(d, 0.0)], st);
            painter.rect_filled(
                Rect::from_center_size(c + Vec2::new(-2.5, 0.0), Vec2::new(3.0, 9.0)),
                0.5,
                col,
            );
            painter.rect_filled(
                Rect::from_center_size(c + Vec2::new(2.5, 0.0), Vec2::new(3.0, 5.5)),
                0.5,
                col,
            );
        }
        _ => {
            painter.line_segment([c + Vec2::new(-d, d), c + Vec2::new(d, d)], st);
            painter.rect_filled(
                Rect::from_min_size(c + Vec2::new(-4.0, d - 10.0), Vec2::new(3.0, 8.0)),
                0.5,
                col,
            );
            painter.rect_filled(
                Rect::from_min_size(c + Vec2::new(1.0, d - 7.0), Vec2::new(3.0, 5.0)),
                0.5,
                col,
            );
        }
    }
}

/// Draws Photoshop's Home icon (`⌂`) for the Options bar.
pub fn draw_home_icon(painter: &egui::Painter, rect: Rect) {
    let col = icon_color(false);
    let st = Stroke::new(1.3_f32, col);
    let c = rect.center();
    painter.line_segment([c + Vec2::new(-6.0, 0.0), c + Vec2::new(0.0, -5.5)], st);
    painter.line_segment([c + Vec2::new(0.0, -5.5), c + Vec2::new(6.0, 0.0)], st);
    let body = Rect::from_min_max(c + Vec2::new(-4.2, 0.0), c + Vec2::new(4.2, 5.5));
    painter.rect_stroke(body, 0.5, st, egui::StrokeKind::Middle);
}

/// Draws Photoshop's vector Change Screen Mode icon (`F`) at the bottom of the tool rail:
/// - `Standard`: classic window frame with top title strip + inner canvas box
/// - `FullWithMenus`: full display frame with top menu bar strip + corner expansion chevrons
/// - `CanvasOnly`: borderless full-screen 4-corner expansion brackets
pub fn draw_screen_mode_icon(painter: &egui::Painter, rect: Rect, mode: crate::state::ScreenMode) {
    let active = mode != crate::state::ScreenMode::Standard;
    let col = icon_color(active);
    let dim = Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 150);
    let st = Stroke::new(1.25_f32, col);
    let c = rect.center();
    let frame = Rect::from_center_size(c, Vec2::new(15.0, 11.5));

    match mode {
        crate::state::ScreenMode::Standard => {
            painter.rect_stroke(frame, 1.0, st, egui::StrokeKind::Middle);
            // Top title bar strip
            let bar = Rect::from_min_max(
                frame.min + Vec2::new(0.5, 0.5),
                Pos2::new(frame.max.x - 0.5, frame.min.y + 3.2),
            );
            painter.rect_filled(bar, 0.0, col);
            // Subtle inner canvas rectangle
            let inner = Rect::from_min_max(
                frame.min + Vec2::new(2.5, 5.0),
                frame.max - Vec2::new(2.5, 2.0),
            );
            painter.rect_stroke(
                inner,
                0.0,
                Stroke::new(0.9_f32, dim),
                egui::StrokeKind::Middle,
            );
        }
        crate::state::ScreenMode::FullWithMenus => {
            painter.rect_stroke(frame, 1.0, st, egui::StrokeKind::Middle);
            let bar = Rect::from_min_max(
                frame.min + Vec2::new(0.5, 0.5),
                Pos2::new(frame.max.x - 0.5, frame.min.y + 2.6),
            );
            painter.rect_filled(bar, 0.0, col);
            // Diagonal expand arrow inside canvas
            let p0 = c + Vec2::new(-3.2, 3.2);
            let p1 = c + Vec2::new(3.2, -1.2);
            painter.line_segment([p0, p1], Stroke::new(1.1_f32, col));
            painter.line_segment([p1, p1 + Vec2::new(-2.8, 0.0)], Stroke::new(1.1_f32, col));
            painter.line_segment([p1, p1 + Vec2::new(0.0, 2.5)], Stroke::new(1.1_f32, col));
        }
        crate::state::ScreenMode::CanvasOnly => {
            // 4-corner full-screen brackets
            let arm = 4.0_f32;
            let tl = frame.left_top();
            let tr = frame.right_top();
            let bl = frame.left_bottom();
            let br = frame.right_bottom();
            for (pt, dx, dy) in [
                (tl, arm, arm),
                (tr, -arm, arm),
                (bl, arm, -arm),
                (br, -arm, -arm),
            ] {
                painter.line_segment([pt, pt + Vec2::new(dx, 0.0)], st);
                painter.line_segment([pt, pt + Vec2::new(0.0, dy)], st);
            }
            painter.rect_filled(Rect::from_center_size(c, Vec2::new(5.5, 4.0)), 0.5, dim);
        }
    }
}

/// Draws a crisp Photoshop-style vector Trash Can icon for the Layers / Channels / Paths footer.
pub fn draw_trash_icon(painter: &egui::Painter, rect: Rect, enabled: bool) {
    let col = if enabled {
        Color32::from_rgb(220, 224, 232)
    } else {
        Color32::from_rgb(115, 118, 124)
    };
    let st = Stroke::new(1.25_f32, col);
    let c = rect.center();
    // Lid handle
    painter.line_segment([c + Vec2::new(-2.2, -5.5), c + Vec2::new(2.2, -5.5)], st);
    painter.line_segment([c + Vec2::new(-2.2, -5.5), c + Vec2::new(-2.2, -3.8)], st);
    painter.line_segment([c + Vec2::new(2.2, -5.5), c + Vec2::new(2.2, -3.8)], st);
    // Lid bar
    painter.line_segment([c + Vec2::new(-5.5, -3.6), c + Vec2::new(5.5, -3.6)], st);
    // Tapered bin body
    let tl = c + Vec2::new(-4.4, -3.4);
    let tr = c + Vec2::new(4.4, -3.4);
    let bl = c + Vec2::new(-3.4, 5.4);
    let br = c + Vec2::new(3.4, 5.4);
    painter.line_segment([tl, bl], st);
    painter.line_segment([bl, br], st);
    painter.line_segment([br, tr], st);
    // Interior vertical ribs
    let rib_st = Stroke::new(1.0_f32, col);
    painter.line_segment(
        [c + Vec2::new(-1.5, -1.6), c + Vec2::new(-1.2, 3.6)],
        rib_st,
    );
    painter.line_segment([c + Vec2::new(1.5, -1.6), c + Vec2::new(1.2, 3.6)], rib_st);
}
