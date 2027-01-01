#![allow(unused_imports)]
//! UI-agnostic `RussetSession`: single source of truth for document tabs, layers, history,
//! all 65 Photoshop tools, complete Adobe modifier keys, 718 menu commands, live dialog
//! previews, and screen-space overlay geometry across macOS, Windows, and Linux shells.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use russet_core::{
    Artboard, BlendMode, ColorEncoding, Document, GradientDefinition, GradientStyleKind,
    HistoryStack, LayerContent, LayerId, Pixel, PixelDepth, SelectionMask, Surface,
};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_imaging::{composite_document, paint_gradient_tool, GradientToolStroke};
use russet_io::{open_document, save_document};

use crate::canvas_gizmos::{FreeTransformState, LiquifyLiveState, PenPathState, TypeEditState};
use crate::dialog_spec::{apply_dialog_surface_op, ActiveDialogState, ControlValue, DialogKind};
use crate::interactive_studios::{
    ActionsPanelState, ChannelsPanelState, GradientEditorState, InteractiveCanvasKind,
};
use crate::new_doc::{NewDocCatalog, NewDocDraft, RecentFilesStore};
use crate::overlays::{
    apply_anchored_zoom, build_selection_contour, canvas_to_screen, compute_constrained_rect,
    ellipse_polyline, flood_fill_mask, rasterize_polygon_mask, rgb_to_hsv, sample_averaged_pixel,
    screen_to_canvas, snap_point_45, OverlayFrame, Point2, Rect2, Vec2,
};
use crate::theme::MenuBarPrefs;
use crate::tools::{
    ActiveTool, BrushOptions, CursorBadge, CursorKind, GradientOptions, GradientStyleUi, KeyCode,
    Modifiers, PointerButton, ScreenMode, SelectionCombineMode, SelectionOptions, ShapeOptions,
    TypeOptions,
};

/// Pending Export As / Quick Export request awaiting native OS save destination picker.
use super::*;

impl RussetSession {
    /// Produces the complete screen-space overlay & cursor packet for the native OS canvas view.
    pub fn overlay_frame(&mut self, tab_idx: usize, viewport: Vec2) -> OverlayFrame {
        let mut frame = OverlayFrame::default();
        let Some(tab) = self.tabs.get_mut(tab_idx) else {
            return frame;
        };
        tab.clamp_pan(viewport);
        tab.ensure_selection_contour();
        let tab_uid = tab.uid;
        let doc_w = tab.doc.width as f32;
        let doc_h = tab.doc.height as f32;
        let zoom = tab.zoom;
        let rot = tab.view_rotation_rad;
        let center = Point2::new(viewport.x * 0.5 + tab.pan.x, viewport.y * 0.5 + tab.pan.y);
        frame.canvas_center = center;
        frame.canvas_size = Vec2::new(doc_w * zoom, doc_h * zoom);
        frame.view_rotation_rad = rot;
        frame.show_rulers = self.show_rulers;
        frame.zoom = zoom;
        frame.doc_size = Vec2::new(doc_w, doc_h);
        frame.quick_mask_active = self.quick_mask_mode;
        frame.quick_compare_split = if self.quick_compare {
            Some(self.quick_compare_split)
        } else {
            None
        };
        let c2s = |p: Point2| canvas_to_screen(p.x, p.y, center, doc_w, doc_h, zoom, rot);
        frame.color_samplers = self
            .color_samplers
            .iter()
            .enumerate()
            .map(|(i, &p)| (c2s(p), i + 1))
            .collect();
        if self.free_transform_active && tab_idx == self.active_tab {
            frame.transform_quad_screen = Some([
                c2s(Point2::new(0.0, 0.0)),
                c2s(Point2::new(doc_w, 0.0)),
                c2s(Point2::new(doc_w, doc_h)),
                c2s(Point2::new(0.0, doc_h)),
            ]);
        }

        // Committed selection marching ants (hidden while replacing with new marquee)
        let replacing = tab_idx == self.active_tab
            && self
                .marquee_drag
                .is_some_and(|m| m.mode == SelectionCombineMode::New);
        if self.show_extras && self.show_selection_edges && !replacing {
            frame.selection_contour_screen = tab
                .selection_contour
                .iter()
                .map(|&(a, b)| (c2s(a), c2s(b)))
                .collect();
        }

        // Crop rect + 8 interactive grab handles
        if let Some([cx, cy, cw, ch]) = tab.crop_rect {
            let p0 = c2s(Point2::new(cx as f32, cy as f32));
            let p1 = c2s(Point2::new((cx + cw) as f32, (cy + ch) as f32));
            let cr = Rect2::from_two_points(p0, p1);
            frame.crop_rect_screen = Some(cr);
            let mx = cr.x + cr.w * 0.5;
            let my = cr.y + cr.h * 0.5;
            frame.crop_handles_screen = vec![
                Point2::new(cr.x, cr.y),
                Point2::new(mx, cr.y),
                Point2::new(cr.x + cr.w, cr.y),
                Point2::new(cr.x + cr.w, my),
                Point2::new(cr.x + cr.w, cr.y + cr.h),
                Point2::new(mx, cr.y + cr.h),
                Point2::new(cr.x, cr.y + cr.h),
                Point2::new(cr.x, my),
            ];
            frame.crop_angle_deg = self.crop_angle_deg;
        }
        frame.cross_doc_drop_highlight = self.cross_doc_hover_uid == Some(tab_uid);
        if frame.cross_doc_drop_highlight {
            frame.cross_doc_drop_pos = self.cross_doc_hover_doc_pt.map(c2s);
        }

        // Active live marquee / lasso / gradient overlays
        if tab_idx == self.active_tab {
            if let Some(md) = self.marquee_drag {
                let constrain = self.modifiers.shift && !md.start_shift_for_mode;
                let from_ctr = self.modifiers.alt && !md.start_alt_for_mode;
                let r = compute_constrained_rect(md.start, md.end, constrain, from_ctr);
                if md.is_ellipse {
                    let p0 = c2s(Point2::new(r.x, r.y));
                    let p1 = c2s(Point2::new(r.x + r.w, r.y + r.h));
                    frame
                        .live_ants_polylines
                        .push((ellipse_polyline(Rect2::from_two_points(p0, p1), 96), true));
                } else {
                    let pts = vec![
                        c2s(Point2::new(r.x, r.y)),
                        c2s(Point2::new(r.x + r.w, r.y)),
                        c2s(Point2::new(r.x + r.w, r.y + r.h)),
                        c2s(Point2::new(r.x, r.y + r.h)),
                    ];
                    frame.live_ants_polylines.push((pts, true));
                }
                if let Some(hp) = self.last_pointer_screen {
                    frame.hud_pill = Some((hp, format!("W: {:.0} px   H: {:.0} px", r.w, r.h)));
                }
            }
            if !self.lasso_points.is_empty() {
                let mut pts: Vec<Point2> = self.lasso_points.iter().map(|&p| c2s(p)).collect();
                if self.tool == ActiveTool::PolygonLasso {
                    if let Some(hp) = self.last_pointer_screen {
                        pts.push(hp);
                    }
                }
                frame.live_ants_polylines.push((pts, false));
            }
            if matches!(self.tool, ActiveTool::Gradient | ActiveTool::Ruler) {
                if let (Some(a), Some(b)) = (self.drag_start_canvas, self.drag_cur_canvas) {
                    let b = if self.modifiers.shift {
                        snap_point_45(a, b)
                    } else {
                        b
                    };
                    frame.vector_line = Some((c2s(a), c2s(b)));
                    if let Some(hp) = self.last_pointer_screen {
                        let dist = a.distance(b);
                        let deg = (b.y - a.y).atan2(b.x - a.x).to_degrees();
                        frame.hud_pill = Some((hp, format!("D: {:.1} px   A: {:.1}°", dist, deg)));
                    }
                }
            }
            if let Some((origin, _, _, _, _)) = self.move_origin {
                if let (Some(hp), Some(cur)) = (
                    self.last_pointer_screen,
                    self.last_pointer_screen
                        .map(|sp| screen_to_canvas(sp, center, doc_w, doc_h, zoom, rot)),
                ) {
                    frame.hud_pill = Some((
                        hp,
                        format!(
                            "ΔX: {:+.0} px   ΔY: {:+.0} px",
                            cur.x - origin.x,
                            cur.y - origin.y
                        ),
                    ));
                }
            }
            if self.zoom_drag.is_some() {
                if let Some(hp) = self.last_pointer_screen {
                    frame.hud_pill = Some((hp, format!("{:.0}%", zoom * 100.0)));
                }
            }
            // Live Photoshop Guides (persisted + active drag from rulers)
            if self.show_extras && self.show_guides {
                for &(is_horiz, coord) in &self.guides {
                    if is_horiz {
                        let s = c2s(Point2::new(0.0, coord));
                        frame
                            .guides_screen
                            .push((Point2::new(0.0, s.y), Point2::new(viewport.x, s.y)));
                    } else {
                        let s = c2s(Point2::new(coord, 0.0));
                        frame
                            .guides_screen
                            .push((Point2::new(s.x, 0.0), Point2::new(s.x, viewport.y)));
                    }
                }
                if let Some((is_horiz, coord)) = self.guide_drag {
                    if is_horiz {
                        let s = c2s(Point2::new(0.0, coord));
                        frame
                            .guides_screen
                            .push((Point2::new(0.0, s.y), Point2::new(viewport.x, s.y)));
                        if let Some(hp) = self.last_pointer_screen {
                            frame.hud_pill = Some((hp, format!("Y: {:.0} px", coord)));
                        }
                    } else {
                        let s = c2s(Point2::new(coord, 0.0));
                        frame
                            .guides_screen
                            .push((Point2::new(s.x, 0.0), Point2::new(s.x, viewport.y)));
                        if let Some(hp) = self.last_pointer_screen {
                            frame.hud_pill = Some((hp, format!("X: {:.0} px", coord)));
                        }
                    }
                }
            }
            // Live `Ctrl+Option+Drag` Ruby Brush Size/Hardness HUD
            if let Some((anchor, _, _)) = self.brush_hud_drag {
                let r = (self.brush.size * 0.5 * zoom).clamp(3.0, 400.0);
                frame.brush_hud_drag = Some((anchor, r, self.brush.hardness));
                frame.hud_pill = Some((
                    Point2::new(anchor.x + r + 10.0, anchor.y - 10.0),
                    format!(
                        "Diameter: {:.0} px   Hardness: {:.0}%",
                        self.brush.size,
                        self.brush.hardness * 100.0
                    ),
                ));
            }
            // Live Two-Tone Eyedropper Color Sampling Ring HUD
            if let Some((new_rgb, prev_rgb)) = self.eyedropper_ring_state {
                if let Some(hp) = self.last_pointer_screen {
                    frame.eyedropper_ring = Some((hp, new_rgb, prev_rgb));
                    frame.hud_pill = Some((
                        Point2::new(hp.x + 28.0, hp.y + 18.0),
                        format!(
                            "R:{} G:{} B:{}  #{:02X}{:02X}{:02X}",
                            new_rgb[0], new_rgb[1], new_rgb[2], new_rgb[0], new_rgb[1], new_rgb[2]
                        ),
                    ));
                }
            }
            // Live Rotate View on-canvas Compass HUD
            if self.rotate_drag.is_some() {
                frame.rotate_compass = Some((center, rot));
                if let Some(hp) = self.last_pointer_screen {
                    frame.hud_pill = Some((hp, format!("{:.1}°", rot.to_degrees())));
                }
            }
            // Live Free Transform (⌘T) 4-corner quad + live W/H/Angle HUD
            if let Some(ref ft) = self.free_transform {
                if ft.tab_idx == tab_idx {
                    frame.transform_quad_screen = Some([
                        c2s(ft.corners[0]),
                        c2s(ft.corners[1]),
                        c2s(ft.corners[2]),
                        c2s(ft.corners[3]),
                    ]);
                    if ft.drag_handle.is_some() {
                        if let Some(hp) = self.last_pointer_screen {
                            let (w, h, deg) = ft.approx_width_height_deg();
                            frame.hud_pill = Some((
                                hp,
                                format!("W: {:.0} px  H: {:.0} px  ∠: {:.1}°", w, h, deg),
                            ));
                        }
                    }
                }
            }
            // Live Cubic Bézier Pen & Direct Selection overlay
            if !self.pen_path.knots.is_empty() {
                frame.pen_path_screen = self
                    .pen_path
                    .flattened_canvas_points()
                    .into_iter()
                    .map(&c2s)
                    .collect();
                for (i, k) in self.pen_path.knots.iter().enumerate() {
                    frame.pen_knots_screen.push((
                        c2s(Point2::new(k.anchor[0], k.anchor[1])),
                        c2s(Point2::new(k.handle_in[0], k.handle_in[1])),
                        c2s(Point2::new(k.handle_out[0], k.handle_out[1])),
                        self.pen_path.selected_knot == Some(i),
                    ));
                }
            }
            // Live On-Canvas Type Caret overlay
            if let Some(ref te) = self.type_edit {
                if te.tab_idx == tab_idx {
                    if let Some(LayerContent::Text(ref td)) =
                        tab.doc.layer(te.layer_id).map(|l| &l.content)
                    {
                        let prefix: String = td.text.chars().take(te.cursor_char).collect();
                        let line_idx = prefix.matches('\n').count() as f32;
                        let col_chars = prefix
                            .rsplit('\n')
                            .next()
                            .map(|l| l.chars().count())
                            .unwrap_or(0) as f32;
                        let lh = td.leading.unwrap_or(td.font_size_pt * 1.2);
                        let cx = td.position[0] + col_chars * td.font_size_pt * 0.56;
                        let cy0 = td.position[1] + line_idx * lh;
                        let cy1 = cy0 + td.font_size_pt;
                        frame.text_caret_screen =
                            Some((c2s(Point2::new(cx, cy0)), c2s(Point2::new(cx, cy1))));
                    }
                }
            }
            // Live Adobe Photoshop Clone Stamp / Healing Brush tracking `+` source crosshair
            if matches!(self.tool, ActiveTool::CloneStamp | ActiveTool::HealingBrush) {
                let src_pt_canvas = if self.stroke_active {
                    self.last_paint_pos
                        .zip(self.clone_offset)
                        .map(|(p, off)| Point2::new(p.x + off.x, p.y + off.y))
                } else if let (Some(hp_s), Some(off)) =
                    (self.last_pointer_screen, self.clone_offset)
                {
                    let hp_c = screen_to_canvas(hp_s, center, doc_w, doc_h, zoom, rot);
                    Some(Point2::new(hp_c.x + off.x, hp_c.y + off.y))
                } else {
                    self.clone_source
                };
                if let Some(sp_c) = src_pt_canvas {
                    frame.clone_source_screen = Some(c2s(sp_c));
                }
            }
            // Live Blur Gallery Focal Pin Gizmo
            if self.active_dialog.as_ref().is_some_and(|d| {
                matches!(
                    d.spec.kind,
                    DialogKind::FieldBlur | DialogKind::IrisBlur | DialogKind::TiltShiftBlur
                )
            }) {
                let pin_c = Point2::new(
                    self.blur_gallery_pin.0 * doc_w,
                    self.blur_gallery_pin.1 * doc_h,
                );
                let pin_s = c2s(pin_c);
                let outer_r = (doc_w.min(doc_h) * 0.22 * zoom).clamp(24.0, 260.0);
                let inner_r = outer_r * 0.55;
                frame.blur_pin_screen = Some((pin_s, outer_r, inner_r));
            }
        }

        // Complete Adobe Photoshop 27.2 Cursor & Modifier Badge Resolution
        let mods = self.modifiers;
        let temp_zoom = mods.space && mods.cmd;
        let temp_hand = (mods.space && !mods.cmd && self.marquee_drag.is_none())
            || self.tool == ActiveTool::Hand;
        let temp_eye = !mods.space && !mods.cmd && mods.alt && self.tool.supports_temp_eyedropper();
        let temp_move = !mods.space && mods.cmd && self.tool != ActiveTool::Move;
        let hover_canvas_pt = self
            .last_pointer_screen
            .map(|sp| screen_to_canvas(sp, center, doc_w, doc_h, zoom, rot));
        let in_selection = hover_canvas_pt.is_some_and(|p| {
            tab.doc.selection.as_ref().is_some_and(|sel| {
                let ix = p.x.floor() as i32;
                let iy = p.y.floor() as i32;
                ix >= 0
                    && iy >= 0
                    && (ix as u32) < sel.width
                    && (iy as u32) < sel.height
                    && sel.coverage[(iy as u32 * sel.width + ix as u32) as usize] > 127
            })
        });
        let poly_near_start = self.tool == ActiveTool::PolygonLasso
            && self.lasso_points.len() >= 3
            && hover_canvas_pt
                .is_some_and(|p| p.distance(self.lasso_points[0]) * zoom.max(0.05) <= 10.0);

        frame.cursor = if self.marquee_drag.is_some() && mods.space {
            CursorKind::ClosedHand
        } else if self.guide_drag.is_some() {
            if self.guide_drag.is_some_and(|(h, _)| h) {
                CursorKind::ResizeNS
            } else {
                CursorKind::ResizeEW
            }
        } else if self.brush_hud_drag.is_some() {
            CursorKind::Crosshair
        } else if temp_zoom || self.tool == ActiveTool::Zoom {
            if mods.alt {
                CursorKind::ZoomOut
            } else {
                CursorKind::ZoomIn
            }
        } else if temp_hand {
            if self.pointer_down {
                CursorKind::ClosedHand
            } else {
                CursorKind::OpenHand
            }
        } else if temp_eye {
            CursorKind::Eyedropper
        } else if temp_move || self.tool == ActiveTool::Move {
            if mods.alt {
                CursorKind::MoveDuplicate
            } else if temp_move && in_selection {
                CursorKind::SelectionCutMove
            } else {
                CursorKind::Move
            }
        } else {
            match self.tool {
                ActiveTool::Marquee
                | ActiveTool::EllipticalMarquee
                | ActiveTool::RowMarquee
                | ActiveTool::ColumnMarquee => {
                    if in_selection
                        && self.effective_selection_mode(mods) == SelectionCombineMode::New
                        && self.marquee_drag.is_none()
                    {
                        CursorKind::SelectionMove
                    } else {
                        CursorKind::Crosshair
                    }
                }
                ActiveTool::Lasso | ActiveTool::MagneticLasso => CursorKind::Lasso,
                ActiveTool::PolygonLasso => {
                    if poly_near_start {
                        CursorKind::PolygonLassoClose
                    } else {
                        CursorKind::PolygonLasso
                    }
                }
                ActiveTool::MagicWand => CursorKind::MagicWand,
                ActiveTool::QuickSelection => {
                    if mods.alt {
                        CursorKind::QuickSelectMinus
                    } else {
                        CursorKind::QuickSelectPlus
                    }
                }
                ActiveTool::Crop | ActiveTool::PerspectiveCrop => {
                    if mods.shift || mods.caps_lock {
                        CursorKind::Crosshair
                    } else {
                        CursorKind::Crop
                    }
                }
                ActiveTool::Eyedropper => {
                    if mods.shift {
                        CursorKind::ColorSampler
                    } else if mods.alt {
                        CursorKind::EyedropperBg
                    } else {
                        CursorKind::Eyedropper
                    }
                }
                ActiveTool::ColorSampler => CursorKind::ColorSampler,
                ActiveTool::Ruler => CursorKind::Ruler,
                ActiveTool::CloneStamp | ActiveTool::HealingBrush if mods.alt => {
                    CursorKind::CloneTarget
                }
                ActiveTool::PaintBucket => CursorKind::PaintBucket,
                ActiveTool::Pen | ActiveTool::FreeformPen | ActiveTool::CurvaturePen => {
                    CursorKind::Pen
                }
                ActiveTool::HorizontalType | ActiveTool::VerticalType | ActiveTool::TypeMask => {
                    CursorKind::Text
                }
                ActiveTool::RotateView => CursorKind::Rotate,
                _ => CursorKind::Crosshair,
            }
        };

        frame.cursor_badge = if self.brush_hud_drag.is_some() {
            CursorBadge::None
        } else if temp_eye {
            CursorBadge::SampleColor
        } else if self.tool == ActiveTool::Eyedropper && mods.alt {
            CursorBadge::Background
        } else if (temp_move || self.tool == ActiveTool::Move) && mods.alt {
            CursorBadge::Duplicate
        } else if matches!(self.tool, ActiveTool::CloneStamp | ActiveTool::HealingBrush) && mods.alt
        {
            CursorBadge::CloneSource
        } else if poly_near_start {
            CursorBadge::CloseLoop
        } else if let Some(md) = self.marquee_drag.filter(|_| !mods.space) {
            let constrain = mods.shift && !md.start_shift_for_mode;
            let from_ctr = mods.alt && !md.start_alt_for_mode;
            if constrain {
                CursorBadge::Constrain
            } else if from_ctr {
                CursorBadge::Center
            } else {
                CursorBadge::None
            }
        } else if self.tool.is_selection_tool() && !temp_hand && !temp_zoom && !temp_move {
            match self.effective_selection_mode(mods) {
                SelectionCombineMode::Add => CursorBadge::Add,
                SelectionCombineMode::Subtract => CursorBadge::Subtract,
                SelectionCombineMode::Intersect => CursorBadge::Intersect,
                SelectionCombineMode::New => CursorBadge::None,
            }
        } else {
            CursorBadge::None
        };

        let is_hovered = self.hovered_tab_uid == Some(tab_uid);
        if is_hovered {
            frame.cursor_pos = self.last_pointer_screen;
            if let Some(hp) = self.last_pointer_screen {
                let hide_ring_for_caps = mods.caps_lock;
                let show_ring = (self.tool.is_brush_tool()
                    || self.tool == ActiveTool::QuickSelection)
                    && !temp_hand
                    && !temp_zoom
                    && !temp_move
                    && !temp_eye
                    && !hide_ring_for_caps
                    && self.brush_hud_drag.is_none()
                    && !(matches!(self.tool, ActiveTool::CloneStamp | ActiveTool::HealingBrush)
                        && mods.alt);
                if show_ring {
                    let r = (self.brush.size * 0.5 * zoom).clamp(2.5, 400.0);
                    frame.brush_ring = Some((hp, r));
                }
            }
        } else {
            frame.cursor_badge = CursorBadge::None;
        }
        frame
    }

    pub(super) fn paint_line(&mut self, from: Point2, to: Point2) {
        let dist = from.distance(to);
        let step = (self.brush.size * self.brush.spacing).max(1.0);
        let n = (dist / step).ceil().max(1.0) as usize;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            self.stamp_dab(Point2::new(
                from.x + (to.x - from.x) * t,
                from.y + (to.y - from.y) * t,
            ));
        }
    }

    pub(super) fn stamp_dab(&mut self, pt: Point2) {
        self.stamp_dab_single(pt);
        let sym = self.brush.symmetry_mode;
        if sym == 0 {
            return;
        }
        let Some((dw, dh)) = self
            .tabs
            .get(self.active_tab)
            .map(|t| (t.doc.width as f32, t.doc.height as f32))
        else {
            return;
        };
        let mx = dw - pt.x;
        let my = dh - pt.y;
        match sym {
            1 => self.stamp_dab_single(Point2::new(mx, pt.y)), // Vertical axis
            2 => self.stamp_dab_single(Point2::new(pt.x, my)), // Horizontal axis
            3 => {
                // Dual axis
                self.stamp_dab_single(Point2::new(mx, pt.y));
                self.stamp_dab_single(Point2::new(pt.x, my));
                self.stamp_dab_single(Point2::new(mx, my));
            }
            _ => {
                // Radial 4-way
                let cx = dw * 0.5;
                let cy = dh * 0.5;
                let dx = pt.x - cx;
                let dy = pt.y - cy;
                self.stamp_dab_single(Point2::new(cx - dy, cy + dx));
                self.stamp_dab_single(Point2::new(cx - dx, cy - dy));
                self.stamp_dab_single(Point2::new(cx + dy, cy - dx));
            }
        }
    }

    pub(super) fn begin_brush_stroke_buffer(&mut self, tab_idx: usize) {
        self.stroke_base_snapshot = None;
        self.stroke_alpha_accum.clear();
        let Some(tab) = self.tabs.get(tab_idx) else {
            return;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return;
        };
        let Some(layer) = tab.doc.layer(aid) else {
            return;
        };
        if tab.editing_mask {
            if let Some(ref mask) = layer.mask {
                self.stroke_base_snapshot = Some(Arc::clone(mask));
                self.stroke_alpha_accum = vec![0.0f32; (mask.width() * mask.height()) as usize];
            }
        } else if let LayerContent::Raster(ref surf) = layer.content {
            self.stroke_base_snapshot = Some(Arc::clone(surf));
            self.stroke_alpha_accum = vec![0.0f32; (surf.width() * surf.height()) as usize];
        }
    }

    /// Builds 3-plane RGBA8 slices `(below, moving, above)` for GPU-backed CoreGraphics live Move
    /// compositing at 60–120 fps without re-compositing the full layer stack on every drag frame.
    #[allow(clippy::type_complexity)]
    pub fn build_move_preview_planes(
        &self,
        tab_idx: usize,
    ) -> Option<(
        Vec<LayerId>,
        (i32, i32),
        Option<Surface>,
        Surface,
        Option<Surface>,
    )> {
        if !self.is_moving_layer() || tab_idx != self.active_tab {
            return None;
        }
        let tab = self.tabs.get(tab_idx)?;
        if tab.doc.depth != PixelDepth::U8 || tab.doc.layers.len() < 2 {
            return None;
        }
        let moving_ids: Vec<LayerId> = if self.move_multi_origins.len() > 1 {
            self.move_multi_origins
                .iter()
                .map(|&(id, _, _)| id)
                .collect()
        } else if let Some(aid) = tab.doc.active_layer_id {
            vec![aid]
        } else {
            return None;
        };
        let mut indices = Vec::with_capacity(moving_ids.len());
        for (i, l) in tab.doc.layers.iter().enumerate() {
            if moving_ids.contains(&l.id) {
                if l.is_background || l.clipped || l.blend_mode != BlendMode::Normal {
                    return None;
                }
                indices.push(i);
            }
        }
        if indices.is_empty() {
            return None;
        }
        let min_i = *indices.first()?;
        let max_i = *indices.last()?;
        if indices.len() != (max_i - min_i + 1) {
            return None;
        }
        if max_i + 1 < tab.doc.layers.len() && tab.doc.layers[max_i + 1].clipped {
            return None;
        }
        let anchor_layer = &tab.doc.layers[min_i];
        let base_offset = (anchor_layer.offset_x, anchor_layer.offset_y);

        let below = if min_i > 0 {
            let mut d = tab.doc.clone();
            for i in min_i..d.layers.len() {
                d.layers[i].visible = false;
            }
            russet_imaging::composite_document(&d).ok()
        } else {
            None
        };

        let moving = {
            let mut d = tab.doc.clone();
            for (i, l) in d.layers.iter_mut().enumerate() {
                if i < min_i || i > max_i {
                    l.visible = false;
                }
            }
            russet_imaging::composite_document(&d).ok()?
        };

        let above = if max_i + 1 < tab.doc.layers.len() {
            let mut d = tab.doc.clone();
            for i in 0..=max_i {
                d.layers[i].visible = false;
            }
            russet_imaging::composite_document(&d).ok()
        } else {
            None
        };

        Some((moving_ids, base_offset, below, moving, above))
    }

    /// Returns the current live offset delta `(dx, dy)` in document pixels relative to `base_offset`
    /// for the first moving layer during an active Move drag.
    pub fn current_move_preview_delta(
        &self,
        tab_idx: usize,
        anchor_id: LayerId,
        base_offset: (i32, i32),
    ) -> Option<(i32, i32)> {
        if !self.is_moving_layer() || tab_idx != self.active_tab {
            return None;
        }
        let tab = self.tabs.get(tab_idx)?;
        let layer = tab.doc.layers.iter().find(|l| l.id == anchor_id)?;
        Some((
            layer.offset_x - base_offset.0,
            layer.offset_y - base_offset.1,
        ))
    }

    /// Returns a small RGBA8 thumbnail `(bytes, width, height)` for the source document's active
    /// layer being dragged across documents, used to render a translucent Photoshop drag ghost.
    pub fn cross_doc_drag_ghost_rgba(&self) -> Option<(Vec<u8>, u32, u32)> {
        let src_uid = self.cross_doc_drag_source_uid?;
        let tab = self.tabs.iter().find(|t| t.uid == src_uid)?;
        let aid = tab.doc.active_layer_id?;
        let layer = tab.doc.layers.iter().find(|l| l.id == aid)?;
        let LayerContent::Raster(ref surf) = layer.content else {
            return None;
        };
        if surf.depth() != PixelDepth::U8 || surf.width() == 0 || surf.height() == 0 {
            return None;
        }
        let max_side = 128u32;
        let sw = surf.width();
        let sh = surf.height();
        let scale = (max_side as f32 / sw.max(sh) as f32).min(1.0);
        let tw = ((sw as f32 * scale).round() as u32).max(1);
        let th = ((sh as f32 * scale).round() as u32).max(1);
        let mut out = vec![0u8; (tw * th * 4) as usize];
        let src = surf.bytes();
        for y in 0..th {
            let sy = ((y as f32 + 0.5) / scale)
                .floor()
                .clamp(0.0, (sh - 1) as f32) as u32;
            for x in 0..tw {
                let sx = ((x as f32 + 0.5) / scale)
                    .floor()
                    .clamp(0.0, (sw - 1) as f32) as u32;
                let si = ((sy * sw + sx) * 4) as usize;
                let di = ((y * tw + x) * 4) as usize;
                out[di] = src[si];
                out[di + 1] = src[si + 1];
                out[di + 2] = src[si + 2];
                out[di + 3] = ((src[si + 3] as f32) * 0.62).round().clamp(0.0, 255.0) as u8;
            }
        }
        Some((out, tw, th))
    }

    fn stamp_dab_single(&mut self, pt: Point2) {
        let tool = self.tool;
        let p = self.stylus_pressure.clamp(0.05, 1.0);
        let tilt_mag = self.stylus_tilt.0.hypot(self.stylus_tilt.1).min(1.0);
        let pressure_scale = if p < 0.999 { 0.25 + 0.75 * p } else { 1.0 };
        let tilt_scale = if tilt_mag > 0.05 {
            1.0 + 0.35 * tilt_mag
        } else {
            1.0
        };
        let radius = (self.brush.size * 0.5 * pressure_scale * tilt_scale).max(0.5);
        let minor_radius = if tilt_mag > 0.05 {
            (radius * (1.0 - 0.55 * tilt_mag)).max(0.5)
        } else {
            radius
        };
        let nib_angle = if self.stylus_rotation_deg.abs() > 0.01 {
            self.stylus_rotation_deg.to_radians()
        } else if tilt_mag > 0.05 {
            self.stylus_tilt.1.atan2(self.stylus_tilt.0)
        } else {
            0.0
        };
        let (cos_a, sin_a) = (nib_angle.cos(), nib_angle.sin());
        let use_elliptical_nib = tilt_mag > 0.05;
        let hardness = if tool == ActiveTool::Pencil {
            1.0
        } else {
            self.brush.hardness.clamp(0.0, 1.0)
        };
        let stroke_opacity = self.brush.opacity.clamp(0.01, 1.0);
        let flow = (self.brush.flow * if p < 0.999 { 0.2 + 0.8 * p } else { 1.0 }).clamp(0.01, 1.0);
        let fg = self.fg_color;
        let bg = self.bg_color;
        let is_erase = matches!(tool, ActiveTool::Eraser | ActiveTool::BackgroundEraser);
        let is_clone = matches!(tool, ActiveTool::CloneStamp | ActiveTool::HealingBrush);
        let clone_off = self.clone_offset;

        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let editing_mask = tab.editing_mask;
        let sel = tab.doc.selection.clone();
        let Some(aid) = tab.doc.active_layer_id else {
            return;
        };
        let is_background_layer = tab
            .doc
            .layers
            .first()
            .is_some_and(|l| l.id == aid && l.name.eq_ignore_ascii_case("Background"));
        let Some(layer) = tab.doc.layer_mut(aid) else {
            return;
        };
        if layer.locks.lock_all || layer.locks.lock_image_pixels {
            return;
        }
        // If editing the active layer's Pixel Mask, paint grayscale into `layer.mask`!
        if editing_mask {
            if let Some(ref mut arc_mask) = layer.mask {
                let mask = Arc::make_mut(arc_mask);
                if mask.depth() == PixelDepth::U8 {
                    let (w, h) = (mask.width() as i32, mask.height() as i32);
                    let x0 = ((pt.x - radius).floor() as i32).max(0);
                    let y0 = ((pt.y - radius).floor() as i32).max(0);
                    let x1 = ((pt.x + radius).ceil() as i32).min(w - 1);
                    let y1 = ((pt.y + radius).ceil() as i32).min(h - 1);
                    if x0 <= x1 && y0 <= y1 {
                        let target_v = if is_erase {
                            0.0f32
                        } else {
                            ((77 * fg[0] as u32 + 150 * fg[1] as u32 + 29 * fg[2] as u32 + 128)
                                >> 8) as f32
                        };
                        let b = mask.bytes_mut();
                        let inner = radius * hardness;
                        let feather = (radius - inner).max(1e-4);
                        for y in y0..=y1 {
                            for x in x0..=x1 {
                                let d = ((x as f32 + 0.5 - pt.x).powi(2)
                                    + (y as f32 + 0.5 - pt.y).powi(2))
                                .sqrt();
                                if d > radius {
                                    continue;
                                }
                                let falloff = if d <= inner {
                                    1.0
                                } else {
                                    let t = ((radius - d) / feather).clamp(0.0, 1.0);
                                    t * t * (3.0 - 2.0 * t)
                                };
                                let sel_w = sel
                                    .as_ref()
                                    .map(|m| {
                                        if (x as u32) < m.width && (y as u32) < m.height {
                                            m.coverage[(y as u32 * m.width + x as u32) as usize]
                                                as f32
                                                / 255.0
                                        } else {
                                            0.0
                                        }
                                    })
                                    .unwrap_or(1.0);
                                let dab_a = (falloff * flow * sel_w).clamp(0.0, 1.0);
                                if dab_a <= 0.0 {
                                    continue;
                                }
                                let p_idx = (y as u32 * w as u32 + x as u32) as usize;
                                let p = p_idx * 4;
                                let (base_v, eff_a) = if let (Some(base), Some(acc_slot)) = (
                                    self.stroke_base_snapshot.as_ref(),
                                    self.stroke_alpha_accum.get_mut(p_idx),
                                ) {
                                    *acc_slot = (*acc_slot + dab_a * (1.0 - *acc_slot)).min(1.0);
                                    (base.bytes()[p] as f32, *acc_slot * stroke_opacity)
                                } else {
                                    (b[p] as f32, (dab_a * stroke_opacity).min(1.0))
                                };
                                let nv = (base_v * (1.0 - eff_a) + target_v * eff_a)
                                    .round()
                                    .clamp(0.0, 255.0)
                                    as u8;
                                b[p] = nv;
                                b[p + 1] = nv;
                                b[p + 2] = nv;
                                b[p + 3] = 255;
                            }
                        }
                        tab.doc.revision += 1;
                        tab.dirty = true;
                    }
                }
            }
            return;
        }
        let (ox, oy) = (layer.offset_x as f32, layer.offset_y as f32);
        let lx = pt.x - ox;
        let ly = pt.y - oy;
        let LayerContent::Raster(ref mut arc_surf) = layer.content else {
            return;
        };
        let surf = Arc::make_mut(arc_surf);
        if surf.depth() != PixelDepth::U8 {
            return;
        }
        let (w, h) = (surf.width() as i32, surf.height() as i32);
        let x0 = ((lx - radius).floor() as i32).max(0);
        let y0 = ((ly - radius).floor() as i32).max(0);
        let x1 = ((lx + radius).ceil() as i32).min(w - 1);
        let y1 = ((ly + radius).ceil() as i32).min(h - 1);
        if x0 > x1 || y0 > y1 {
            return;
        }
        let use_stroke_accum = self
            .stroke_base_snapshot
            .as_ref()
            .is_some_and(|s| s.width() as i32 == w && s.height() as i32 == h)
            && self.stroke_alpha_accum.len() == (w as usize * h as usize);
        let clone_fallback = if is_clone && !use_stroke_accum {
            Some(surf.clone())
        } else {
            None
        };
        let b = surf.bytes_mut();
        let inner = radius * hardness;
        let feather = (radius - inner).max(1e-4);

        let sample_bilinear = |snap: &Surface, sx: f32, sy: f32| -> [f32; 4] {
            let sw = snap.width() as i32;
            let sh = snap.height() as i32;
            let cx = sx.clamp(0.0, (sw - 1) as f32);
            let cy = sy.clamp(0.0, (sh - 1) as f32);
            let ix0 = cx.floor() as i32;
            let iy0 = cy.floor() as i32;
            let ix1 = (ix0 + 1).min(sw - 1);
            let iy1 = (iy0 + 1).min(sh - 1);
            let fx = cx - ix0 as f32;
            let fy = cy - iy0 as f32;
            let sb = snap.bytes();
            let i00 = ((iy0 * sw + ix0) as usize) * 4;
            let i10 = ((iy0 * sw + ix1) as usize) * 4;
            let i01 = ((iy1 * sw + ix0) as usize) * 4;
            let i11 = ((iy1 * sw + ix1) as usize) * 4;
            let w00 = (1.0 - fx) * (1.0 - fy);
            let w10 = fx * (1.0 - fy);
            let w01 = (1.0 - fx) * fy;
            let w11 = fx * fy;
            [
                sb[i00] as f32 * w00
                    + sb[i10] as f32 * w10
                    + sb[i01] as f32 * w01
                    + sb[i11] as f32 * w11,
                sb[i00 + 1] as f32 * w00
                    + sb[i10 + 1] as f32 * w10
                    + sb[i01 + 1] as f32 * w01
                    + sb[i11 + 1] as f32 * w11,
                sb[i00 + 2] as f32 * w00
                    + sb[i10 + 2] as f32 * w10
                    + sb[i01 + 2] as f32 * w01
                    + sb[i11 + 2] as f32 * w11,
                sb[i00 + 3] as f32 * w00
                    + sb[i10 + 3] as f32 * w10
                    + sb[i01 + 3] as f32 * w01
                    + sb[i11 + 3] as f32 * w11,
            ]
        };

        for y in y0..=y1 {
            for x in x0..=x1 {
                let d_x = x as f32 + 0.5 - lx;
                let d_y = y as f32 + 0.5 - ly;
                let d = if use_elliptical_nib {
                    let rx_l = d_x * cos_a + d_y * sin_a;
                    let ry_l = -d_x * sin_a + d_y * cos_a;
                    ((rx_l / radius).powi(2) + (ry_l / minor_radius).powi(2)).sqrt() * radius
                } else {
                    (d_x.powi(2) + d_y.powi(2)).sqrt()
                };
                if d > radius {
                    continue;
                }
                let falloff = if d <= inner {
                    1.0
                } else {
                    let t = ((d - inner) / feather).clamp(0.0, 1.0);
                    1.0 - t * t * (3.0 - 2.0 * t)
                };
                let sel_w = sel
                    .as_ref()
                    .map(|m| {
                        let gx = (x + ox as i32) as u32;
                        let gy = (y + oy as i32) as u32;
                        if gx < m.width && gy < m.height {
                            m.coverage[(gy * m.width + gx) as usize] as f32 / 255.0
                        } else {
                            0.0
                        }
                    })
                    .unwrap_or(1.0);
                let dab_a = (flow * falloff * sel_w).clamp(0.0, 1.0);
                if dab_a <= 0.0 {
                    continue;
                }
                let p_idx = (y * w + x) as usize;
                let idx = p_idx * 4;
                let (base_px, a) = if use_stroke_accum {
                    let acc = &mut self.stroke_alpha_accum[p_idx];
                    *acc = (*acc + dab_a * (1.0 - *acc)).min(1.0);
                    let sb = self.stroke_base_snapshot.as_ref().unwrap().bytes();
                    (
                        [sb[idx], sb[idx + 1], sb[idx + 2], sb[idx + 3]],
                        (*acc * stroke_opacity).clamp(0.0, 1.0),
                    )
                } else {
                    (
                        [b[idx], b[idx + 1], b[idx + 2], b[idx + 3]],
                        (dab_a * stroke_opacity).clamp(0.0, 1.0),
                    )
                };

                if is_erase {
                    if is_background_layer {
                        // Photoshop Background layer erase paints with Background Color (keeps alpha opaque).
                        let inv = 1.0 - a;
                        b[idx] = (base_px[0] as f32 * inv + bg[0] as f32 * a).round() as u8;
                        b[idx + 1] = (base_px[1] as f32 * inv + bg[1] as f32 * a).round() as u8;
                        b[idx + 2] = (base_px[2] as f32 * inv + bg[2] as f32 * a).round() as u8;
                        b[idx + 3] = base_px[3];
                    } else {
                        b[idx + 3] = (base_px[3] as f32 * (1.0 - a)).round() as u8;
                    }
                } else if is_clone {
                    if let (Some(snap), Some(off)) = (
                        self.stroke_base_snapshot
                            .as_deref()
                            .or(clone_fallback.as_ref()),
                        clone_off,
                    ) {
                        let sp = sample_bilinear(snap, x as f32 + off.x, y as f32 + off.y);
                        let inv = 1.0 - a;
                        b[idx] = (base_px[0] as f32 * inv + sp[0] * a).round() as u8;
                        b[idx + 1] = (base_px[1] as f32 * inv + sp[1] * a).round() as u8;
                        b[idx + 2] = (base_px[2] as f32 * inv + sp[2] * a).round() as u8;
                        b[idx + 3] = (base_px[3] as f32 * inv + sp[3] * a).round() as u8;
                    }
                } else {
                    let inv = 1.0 - a;
                    let col = match tool {
                        ActiveTool::Dodge => [
                            (base_px[0] as f32 * 1.15).min(255.0) as u8,
                            (base_px[1] as f32 * 1.15).min(255.0) as u8,
                            (base_px[2] as f32 * 1.15).min(255.0) as u8,
                        ],
                        ActiveTool::Burn => [
                            (base_px[0] as f32 * 0.85) as u8,
                            (base_px[1] as f32 * 0.85) as u8,
                            (base_px[2] as f32 * 0.85) as u8,
                        ],
                        _ => fg,
                    };
                    let out_a = base_px[3] as f32 / 255.0;
                    let res_a = a + out_a * inv;
                    if res_a > 1e-4 {
                        b[idx] = ((col[0] as f32 * a + base_px[0] as f32 * out_a * inv) / res_a)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        b[idx + 1] = ((col[1] as f32 * a + base_px[1] as f32 * out_a * inv) / res_a)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        b[idx + 2] = ((col[2] as f32 * a + base_px[2] as f32 * out_a * inv) / res_a)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        b[idx + 3] = (res_a * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
        tab.doc.revision += 1;
        tab.dirty = true;
        let _ = Pixel::WHITE;
    }
}

pub(super) fn shift_selection_mask(src: &SelectionMask, dx: i32, dy: i32) -> SelectionMask {
    let (w, h) = (src.width, src.height);
    let mut out = vec![0u8; (w as usize) * (h as usize)];
    for y in 0..h as i32 {
        let sy = y - dy;
        if sy < 0 || sy >= h as i32 {
            continue;
        }
        for x in 0..w as i32 {
            let sx = x - dx;
            if sx < 0 || sx >= w as i32 {
                continue;
            }
            out[(y as usize) * (w as usize) + (x as usize)] =
                src.coverage[(sy as usize) * (w as usize) + (sx as usize)];
        }
    }
    SelectionMask {
        width: w,
        height: h,
        coverage: out,
    }
}
