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
    // --- Unified Adobe Photoshop Canvas Input Engine ---

    pub fn on_modifiers_changed(&mut self, mods: Modifiers) -> UpdateHints {
        self.modifiers = mods;
        UpdateHints {
            redraw_canvas: self.marquee_drag.is_some()
                || self.drag_start_canvas.is_some()
                || self.tool.is_brush_tool()
                || self.tool.is_selection_tool(),
            update_cursor: true,
            ..Default::default()
        }
    }

    /// Single-click convenience entry point (delegates to `on_pointer_down_clicks` with `click_count = 1`).
    pub fn on_pointer_down(
        &mut self,
        tab_idx: usize,
        screen_pos: Point2,
        viewport: Vec2,
        button: PointerButton,
        mods: Modifiers,
    ) -> UpdateHints {
        self.on_pointer_down_clicks(tab_idx, screen_pos, viewport, button, mods, 1)
            .1
    }

    /// Full Adobe Photoshop 27.2 pointer-down handler supporting single, double, and triple clicks,
    /// `Ctrl+Option+Drag` brush HUD, ruler-drag cyan guides, inside-selection move/cut/copy,
    /// Polygonal Lasso double-click close, Crop/Free-Transform double-click commit, and Rotate View compass.
    pub fn on_pointer_down_clicks(
        &mut self,
        tab_idx: usize,
        screen_pos: Point2,
        viewport: Vec2,
        button: PointerButton,
        mods: Modifiers,
        click_count: u8,
    ) -> (CommandOutcome, UpdateHints) {
        if tab_idx >= self.tabs.len() {
            if click_count >= 2 && button == PointerButton::Primary {
                return (CommandOutcome::RequestOpenFile, UpdateHints::default());
            }
            return (CommandOutcome::Handled, UpdateHints::default());
        }
        let mut hints = UpdateHints {
            redraw_canvas: true,
            update_cursor: true,
            ..Default::default()
        };
        if self.active_tab != tab_idx {
            self.active_tab = tab_idx;
            hints.sync_panels = true;
            hints.sync_tabs = true;
        }
        self.modifiers = mods;
        self.last_pointer_screen = Some(screen_pos);
        self.hovered_tab_uid = self.tabs.get(tab_idx).map(|t| t.uid);

        if button == PointerButton::Secondary {
            if self.tool == ActiveTool::Zoom {
                self.zoom_tab_at(tab_idx, viewport, screen_pos, 1.0 / 1.25);
                hints.sync_tabs = true;
            }
            return (CommandOutcome::Handled, hints);
        }
        self.pointer_down = true;

        let Some(pt) = self.to_canvas_point(tab_idx, screen_pos, viewport) else {
            return (CommandOutcome::Handled, hints);
        };

        // 0a. Dragging out from Photoshop Pixel Rulers (Cmd+R) creates live Cyan Guides!
        if self.show_rulers && (screen_pos.x < 18.0 || screen_pos.y < 18.0) {
            if screen_pos.x < 18.0 && screen_pos.y < 18.0 && click_count >= 2 {
                self.guides.clear();
                self.status_message = "Cleared all guides".into();
                self.pointer_down = false;
                return (CommandOutcome::Handled, hints);
            }
            let is_horiz = screen_pos.y < 18.0;
            let coord = if is_horiz { pt.y } else { pt.x };
            self.guide_drag = Some((is_horiz, coord));
            self.show_guides = true;
            return (CommandOutcome::Handled, hints);
        }

        // 0b. Double-click inside Free Transform or Crop commits immediately (PS 27.2!)
        if click_count >= 2 {
            if self.free_transform.is_some() || self.free_transform_active {
                self.commit_free_transform();
                self.pointer_down = false;
                return (CommandOutcome::Handled, UpdateHints::all());
            }
            if matches!(self.tool, ActiveTool::Crop | ActiveTool::PerspectiveCrop)
                && self.tabs[tab_idx].crop_rect.is_some()
            {
                self.pointer_down = false;
                self.commit_active_crop();
                return (CommandOutcome::Handled, UpdateHints::all());
            }
            if self.tool == ActiveTool::PolygonLasso && self.lasso_points.len() >= 3 {
                let pts = std::mem::take(&mut self.lasso_points);
                let (w, h) = (self.tabs[tab_idx].doc.width, self.tabs[tab_idx].doc.height);
                let mask = rasterize_polygon_mask(w, h, &pts);
                let mode = self.lasso_mode;
                self.combine_selection(mask, mode);
                self.pointer_down = false;
                hints.sync_panels = true;
                return (CommandOutcome::Handled, hints);
            }
        }

        // 0c2. Interactive Free Transform (⌘T) handle/body/rotate/distort drag
        if self.free_transform.is_some() {
            let zoom = self.tabs[tab_idx].zoom;
            if let Some(ft) = self.free_transform.as_mut() {
                let h = ft.hit_test(pt, zoom, mods.cmd);
                ft.drag_handle = Some(h);
                ft.drag_start_pt = pt;
                ft.drag_start_corners = ft.corners;
            }
            return (CommandOutcome::Handled, hints);
        }

        // 0c3. Interactive on-canvas Liquify brush or Blur Gallery focal pin drag when dialog is open
        if self.handle_active_dialog_canvas_drag(tab_idx, pt, true) {
            return (CommandOutcome::Handled, hints);
        }

        // 0c. Photoshop `Ctrl + Option + Drag` on any Brush tool: live Size (X) & Hardness (Y) Ruby HUD!
        if mods.ctrl && mods.alt && self.tool.is_brush_tool() {
            self.brush_hud_drag = Some((screen_pos, self.brush.size, self.brush.hardness));
            return (CommandOutcome::Handled, hints);
        }

        // 1. Space+Cmd (temp Zoom) or Zoom tool
        if (mods.space && mods.cmd) || self.tool == ActiveTool::Zoom {
            let z = self.tabs[tab_idx].zoom;
            self.zoom_drag = Some((screen_pos, z, false));
            return (CommandOutcome::Handled, hints);
        }
        // 2. Space (temp Hand) or Hand tool
        if mods.space || self.tool == ActiveTool::Hand || button == PointerButton::Middle {
            return (CommandOutcome::Handled, hints);
        }
        // 2b. Rotate View tool (with live on-canvas Compass HUD)
        if self.tool == ActiveTool::RotateView {
            let cur_rot = self.tabs[tab_idx].view_rotation_rad;
            self.rotate_drag = Some((screen_pos, cur_rot));
            return (CommandOutcome::Handled, hints);
        }
        // 3. Option/Alt temp Eyedropper on paint/gradient/bucket tools (with Two-Tone Sampling Ring HUD!)
        if mods.alt && !mods.cmd && self.tool.supports_temp_eyedropper() {
            let prev = self.fg_color;
            self.sample_color_at(tab_idx, pt, false);
            self.eyedropper_ring_state = Some((self.fg_color, prev));
            hints.sync_panels = true;
            return (CommandOutcome::Handled, hints);
        }
        // 4. Cmd-hold temp Move (or Cmd+Option duplicate move) or Move tool
        if (mods.cmd && self.tool != ActiveTool::Move) || self.tool == ActiveTool::Move {
            let is_temp = self.tool != ActiveTool::Move;
            if let Some((ox, oy)) = self.active_layer_offset(tab_idx) {
                self.move_origin = Some((pt, ox, oy, false, is_temp));
                self.move_multi_origins.clear();
                if let Some(tab) = self.tabs.get(tab_idx) {
                    if tab.selected_layers.len() > 1 {
                        for l in &tab.doc.layers {
                            if tab.selected_layers.contains(&l.id)
                                && !l.is_background
                                && !l.locks.lock_position
                                && !l.locks.lock_all
                            {
                                self.move_multi_origins.push((l.id, l.offset_x, l.offset_y));
                            }
                        }
                    }
                }
            }
            return (CommandOutcome::Handled, hints);
        }

        match self.tool {
            ActiveTool::Marquee | ActiveTool::EllipticalMarquee => {
                let has_sel = self.tabs[tab_idx].doc.selection.is_some();
                let mode = if has_sel {
                    self.effective_selection_mode(mods)
                } else {
                    self.sel_opts.combine
                };
                // Photoshop behavior: clicking inside an existing selection with New mode & no Shift/Alt
                // repositions the selection outline itself!
                if has_sel
                    && mode == SelectionCombineMode::New
                    && !mods.shift
                    && !mods.alt
                    && self.point_in_selection(tab_idx, pt)
                {
                    if let Some(sel) = self.tabs[tab_idx].doc.selection.as_ref() {
                        self.sel_move_origin = Some((pt, (**sel).clone()));
                        return (CommandOutcome::Handled, hints);
                    }
                }
                self.marquee_drag = Some(MarqueeDrag {
                    start: pt,
                    end: pt,
                    prev_pointer: pt,
                    is_ellipse: self.tool == ActiveTool::EllipticalMarquee,
                    mode,
                    start_shift_for_mode: has_sel && mods.shift,
                    start_alt_for_mode: has_sel && mods.alt,
                });
            }
            ActiveTool::Lasso | ActiveTool::MagneticLasso => {
                self.lasso_mode = self.effective_selection_mode(mods);
                self.lasso_points.clear();
                self.lasso_points.push(pt);
            }
            ActiveTool::PolygonLasso => {
                if self.lasso_points.is_empty() {
                    self.lasso_mode = self.effective_selection_mode(mods);
                }
                // Closing loop by clicking near starting vertex
                if self.lasso_points.len() >= 3 {
                    let first = self.lasso_points[0];
                    let zoom = self.tabs[tab_idx].zoom.max(0.05);
                    if pt.distance(first) * zoom <= 10.0 {
                        let pts = std::mem::take(&mut self.lasso_points);
                        let (w, h) = (self.tabs[tab_idx].doc.width, self.tabs[tab_idx].doc.height);
                        let mask = rasterize_polygon_mask(w, h, &pts);
                        let mode = self.lasso_mode;
                        self.combine_selection(mask, mode);
                        hints.sync_panels = true;
                        return (CommandOutcome::Handled, hints);
                    }
                }
                let next_pt = if mods.shift && !self.lasso_points.is_empty() {
                    self.lasso_points
                        .last()
                        .map(|&prev| snap_point_45(prev, pt))
                        .unwrap_or(pt)
                } else {
                    pt
                };
                self.lasso_points.push(next_pt);
            }
            ActiveTool::MagicWand | ActiveTool::QuickSelection => {
                let tol = self.sel_opts.tolerance;
                let has_sel = self.tabs[tab_idx].doc.selection.is_some();
                let mode = if self.tool == ActiveTool::QuickSelection
                    && has_sel
                    && !mods.shift
                    && !mods.alt
                {
                    // Photoshop Quick Selection defaults to additive strokes when a selection exists
                    if self.sel_opts.combine == SelectionCombineMode::New {
                        SelectionCombineMode::Add
                    } else {
                        self.sel_opts.combine
                    }
                } else {
                    self.effective_selection_mode(mods)
                };
                let mask_opt = self.tabs.get_mut(tab_idx).and_then(|tab| {
                    let comp = tab.ensure_composite_rgba8()?;
                    let ix = pt.x.floor() as i32;
                    let iy = pt.y.floor() as i32;
                    if ix >= 0
                        && iy >= 0
                        && (ix as u32) < comp.width()
                        && (iy as u32) < comp.height()
                    {
                        let m = flood_fill_mask(comp, ix as u32, iy as u32, tol);
                        Some(SelectionMask {
                            width: comp.width(),
                            height: comp.height(),
                            coverage: m.into_iter().map(|b| if b { 255 } else { 0 }).collect(),
                        })
                    } else {
                        None
                    }
                });
                if let Some(m) = mask_opt {
                    self.combine_selection(m, mode);
                    hints.sync_panels = true;
                } else if mode == SelectionCombineMode::New {
                    self.deselect();
                    hints.sync_panels = true;
                }
            }
            ActiveTool::Eyedropper => {
                if mods.shift {
                    // Shift + Click with Eyedropper places a Color Sampler pin (#1..#4)!
                    self.sample_color_at(tab_idx, pt, false);
                    if self.color_samplers.len() >= 4 {
                        self.color_samplers.remove(0);
                    }
                    self.color_samplers.push(pt);
                    self.status_message = format!(
                        "Color Sampler #{} at ({:.0}, {:.0}) RGB({},{},{})",
                        self.color_samplers.len(),
                        pt.x,
                        pt.y,
                        self.fg_color[0],
                        self.fg_color[1],
                        self.fg_color[2]
                    );
                } else {
                    let prev = if mods.alt {
                        self.bg_color
                    } else {
                        self.fg_color
                    };
                    self.sample_color_at(tab_idx, pt, mods.alt);
                    let sampled = if mods.alt {
                        self.bg_color
                    } else {
                        self.fg_color
                    };
                    self.eyedropper_ring_state = Some((sampled, prev));
                }
                hints.sync_panels = true;
            }
            ActiveTool::Crop | ActiveTool::PerspectiveCrop => {
                let zoom = self.tabs[tab_idx].zoom.max(0.05);
                let tol = 11.0 / zoom;
                let rot_tol = 28.0 / zoom;
                if let Some(cr @ [cx, cy, cw, ch]) = self.tabs[tab_idx].crop_rect {
                    let (x0, y0, x1, y1) =
                        (cx as f32, cy as f32, (cx + cw) as f32, (cy + ch) as f32);
                    let (mx, my) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
                    let handles = [
                        (CropDragKind::ResizeNW, Point2::new(x0, y0)),
                        (CropDragKind::ResizeN, Point2::new(mx, y0)),
                        (CropDragKind::ResizeNE, Point2::new(x1, y0)),
                        (CropDragKind::ResizeE, Point2::new(x1, my)),
                        (CropDragKind::ResizeSE, Point2::new(x1, y1)),
                        (CropDragKind::ResizeS, Point2::new(mx, y1)),
                        (CropDragKind::ResizeSW, Point2::new(x0, y1)),
                        (CropDragKind::ResizeW, Point2::new(x0, my)),
                    ];
                    let hit = handles
                        .iter()
                        .find(|(_, hp)| pt.distance(*hp) <= tol)
                        .map(|(k, _)| *k);
                    let kind = if let Some(k) = hit {
                        k
                    } else if pt.x >= x0 && pt.x <= x1 && pt.y >= y0 && pt.y <= y1 {
                        CropDragKind::MoveBox
                    } else if [
                        Point2::new(x0, y0),
                        Point2::new(x1, y0),
                        Point2::new(x1, y1),
                        Point2::new(x0, y1),
                    ]
                    .iter()
                    .any(|c| pt.distance(*c) <= rot_tol)
                    {
                        CropDragKind::Rotate
                    } else {
                        self.drag_start_canvas = Some(pt);
                        self.drag_cur_canvas = Some(pt);
                        CropDragKind::NewBox
                    };
                    self.crop_drag = Some((kind, pt, cr, self.crop_angle_deg));
                } else {
                    self.drag_start_canvas = Some(pt);
                    self.drag_cur_canvas = Some(pt);
                    self.crop_drag =
                        Some((CropDragKind::NewBox, pt, [0, 0, 1, 1], self.crop_angle_deg));
                }
            }
            ActiveTool::Gradient | ActiveTool::Ruler => {
                self.drag_start_canvas = Some(pt);
                self.drag_cur_canvas = Some(pt);
            }
            ActiveTool::PaintBucket | ActiveTool::MagicEraser => {
                let col = self.fg_color;
                let tol = self.sel_opts.tolerance;
                let erase = self.tool == ActiveTool::MagicEraser;
                self.apply_active_layer_op(
                    if erase {
                        "Magic Eraser"
                    } else {
                        "Paint Bucket"
                    },
                    move |_, s| {
                        if s.depth() == PixelDepth::U8 {
                            let ix = pt.x.floor() as i32;
                            let iy = pt.y.floor() as i32;
                            if ix >= 0
                                && iy >= 0
                                && (ix as u32) < s.width()
                                && (iy as u32) < s.height()
                            {
                                let m = flood_fill_mask(s, ix as u32, iy as u32, tol);
                                let b = s.bytes_mut();
                                for (idx, inside) in m.into_iter().enumerate() {
                                    if inside {
                                        let p = idx * 4;
                                        if erase {
                                            b[p + 3] = 0;
                                        } else {
                                            b[p] = col[0];
                                            b[p + 1] = col[1];
                                            b[p + 2] = col[2];
                                            b[p + 3] = 255;
                                        }
                                    }
                                }
                            }
                        }
                    },
                );
                hints.sync_panels = true;
            }
            t if t.is_brush_tool() => {
                if matches!(t, ActiveTool::CloneStamp | ActiveTool::HealingBrush) && mods.alt {
                    self.clone_source = Some(pt);
                    self.clone_offset = None;
                    self.status_message =
                        format!("{} source set at ({:.0}, {:.0})", t.title(), pt.x, pt.y);
                } else {
                    if matches!(t, ActiveTool::CloneStamp | ActiveTool::HealingBrush) {
                        if let Some(src) = self.clone_source {
                            self.clone_offset = Some(Vec2::new(src.x - pt.x, src.y - pt.y));
                        }
                    }
                    // Capture a single pre-stroke snapshot + zeroed coverage accumulator so continuous
                    // drags respect Photoshop's stroke-level Opacity ceiling and Clone Stamp never self-smears.
                    self.begin_brush_stroke_buffer(tab_idx);
                    self.brush_axis_lock = None;
                    if mods.shift {
                        if let Some(prev) = self.last_brush_endpoint {
                            self.paint_line(prev, pt);
                        } else {
                            self.stamp_dab(pt);
                        }
                    } else {
                        self.stamp_dab(pt);
                    }
                    self.stroke_active = true;
                    self.last_paint_pos = Some(pt);
                }
            }
            ActiveTool::RowMarquee | ActiveTool::ColumnMarquee => {
                let is_row = self.tool == ActiveTool::RowMarquee;
                let mask_opt = self.tabs.get(tab_idx).map(|tab| {
                    let (w, h) = (tab.doc.width, tab.doc.height);
                    let mut cov = vec![0u8; (w as usize) * (h as usize)];
                    if is_row {
                        let y = (pt.y.floor() as i32).clamp(0, h as i32 - 1) as usize;
                        for x in 0..w as usize {
                            cov[y * w as usize + x] = 255;
                        }
                    } else {
                        let x = (pt.x.floor() as i32).clamp(0, w as i32 - 1) as usize;
                        for y in 0..h as usize {
                            cov[y * w as usize + x] = 255;
                        }
                    }
                    SelectionMask {
                        width: w,
                        height: h,
                        coverage: cov,
                    }
                });
                if let Some(m) = mask_opt {
                    let mode = self.effective_selection_mode(mods);
                    self.combine_selection(m, mode);
                    hints.sync_panels = true;
                }
            }
            ActiveTool::ObjectSelection => {
                let mode = self.effective_selection_mode(mods);
                self.marquee_drag = Some(MarqueeDrag {
                    start: pt,
                    end: pt,
                    prev_pointer: pt,
                    is_ellipse: false,
                    mode,
                    start_shift_for_mode: false,
                    start_alt_for_mode: false,
                });
            }
            ActiveTool::ColorSampler => {
                self.sample_color_at(tab_idx, pt, false);
                if self.color_samplers.len() >= 4 {
                    self.color_samplers.remove(0);
                }
                self.color_samplers.push(pt);
                self.status_message = format!(
                    "Color Sampler #{} at ({:.0}, {:.0}) RGB({},{},{})",
                    self.color_samplers.len(),
                    pt.x,
                    pt.y,
                    self.fg_color[0],
                    self.fg_color[1],
                    self.fg_color[2]
                );
                hints.sync_panels = true;
            }
            ActiveTool::Note | ActiveTool::Count => {
                self.status_message =
                    format!("{} placed at ({:.0}, {:.0})", self.tool.title(), pt.x, pt.y);
                hints.sync_panels = true;
            }
            ActiveTool::Artboard
            | ActiveTool::Slice
            | ActiveTool::SliceSelect
            | ActiveTool::Frame
            | ActiveTool::Rectangle
            | ActiveTool::Ellipse
            | ActiveTool::Triangle
            | ActiveTool::Polygon
            | ActiveTool::Line
            | ActiveTool::CustomShape => {
                self.drag_start_canvas = Some(pt);
                self.drag_cur_canvas = Some(pt);
            }
            ActiveTool::Pen
            | ActiveTool::FreeformPen
            | ActiveTool::CurvaturePen
            | ActiveTool::PathSelection
            | ActiveTool::DirectSelection => {
                self.pen_pointer_down(
                    tab_idx,
                    pt,
                    self.tool == ActiveTool::DirectSelection,
                    self.tool == ActiveTool::PathSelection,
                );
                hints.sync_panels = true;
            }
            ActiveTool::HorizontalType | ActiveTool::VerticalType | ActiveTool::TypeMask => {
                if self.tool == ActiveTool::TypeMask {
                    if let Some(tab) = self.tabs.get(tab_idx) {
                        let (w, h) = (tab.doc.width, tab.doc.height);
                        let mut cov = vec![0u8; (w as usize) * (h as usize)];
                        let x0 = (pt.x as i32).clamp(0, w as i32 - 1) as u32;
                        let y0 = (pt.y as i32).clamp(0, h as i32 - 1) as u32;
                        for y in y0..(y0 + 36).min(h) {
                            for x in x0..(x0 + 160).min(w) {
                                cov[(y * w + x) as usize] = 255;
                            }
                        }
                        let m = SelectionMask {
                            width: w,
                            height: h,
                            coverage: cov,
                        };
                        let mode = self.effective_selection_mode(mods);
                        self.combine_selection(m, mode);
                    }
                } else {
                    self.begin_or_focus_type_at(tab_idx, pt);
                }
                hints.sync_panels = true;
            }
            ActiveTool::Move
            | ActiveTool::Hand
            | ActiveTool::Zoom
            | ActiveTool::RotateView
            | ActiveTool::Patch
            | ActiveTool::ContentAwareMove
            | ActiveTool::RedEye => {
                self.drag_start_canvas = Some(pt);
                self.drag_cur_canvas = Some(pt);
            }
            _ => {}
        }
        (CommandOutcome::Handled, hints)
    }

    pub fn on_pointer_move(
        &mut self,
        tab_idx: usize,
        screen_pos: Point2,
        viewport: Vec2,
        mods: Modifiers,
    ) -> UpdateHints {
        let prev_screen = self.last_pointer_screen;
        self.last_pointer_screen = Some(screen_pos);
        let new_hover_uid = self.tabs.get(tab_idx).map(|t| t.uid);
        let hover_changed = self.hovered_tab_uid != new_hover_uid;
        self.hovered_tab_uid = new_hover_uid;
        self.modifiers = mods;
        self.cursor_doc = self.to_canvas_point(tab_idx, screen_pos, viewport);

        let mut hints = UpdateHints {
            update_cursor: true,
            redraw_canvas: self.tool.is_brush_tool()
                || self.pointer_down
                || !self.lasso_points.is_empty()
                || hover_changed
                || (self.tool.is_selection_tool()
                    && (mods.shift
                        || mods.alt
                        || self.sel_opts.combine != SelectionCombineMode::New)),
            ..Default::default()
        };
        if !self.pointer_down || tab_idx != self.active_tab || tab_idx >= self.tabs.len() {
            return hints;
        }
        let Some(pt) = self.to_canvas_point(tab_idx, screen_pos, viewport) else {
            return hints;
        };

        // 0a0. Interactive Free Transform handle drag
        if self
            .free_transform
            .as_ref()
            .is_some_and(|ft| ft.drag_handle.is_some())
        {
            if let Some(ft) = self.free_transform.as_mut() {
                ft.update_drag(pt, mods);
            }
            self.update_free_transform_preview();
            hints.redraw_canvas = true;
            return hints;
        }

        // 0a1. Interactive Liquify / Blur Gallery on-canvas drag
        if self.handle_active_dialog_canvas_drag(tab_idx, pt, false) {
            hints.redraw_canvas = true;
            return hints;
        }

        // 0a2. Interactive Bézier Pen / Direct Selection handle drag
        if self.pen_path.drag.is_some() {
            self.pen_pointer_drag(pt, mods);
            hints.redraw_canvas = true;
            return hints;
        }

        // 0a. Live Ruler Guide drag (Option/Alt flips Horizontal <-> Vertical!)
        if let Some((mut is_horiz, _)) = self.guide_drag {
            if mods.alt {
                is_horiz = !is_horiz;
            }
            let coord = if is_horiz { pt.y } else { pt.x };
            self.guide_drag = Some((is_horiz, coord));
            hints.redraw_canvas = true;
            return hints;
        }

        // 0b. Live `Ctrl + Option + Drag` Ruby Brush Size/Hardness HUD
        if let Some((anchor, start_size, start_hard)) = self.brush_hud_drag {
            let dx = screen_pos.x - anchor.x;
            let dy = screen_pos.y - anchor.y;
            self.brush.size = (start_size + dx * 0.65).clamp(1.0, 500.0);
            self.brush.hardness = (start_hard - dy * 0.005).clamp(0.0, 1.0);
            hints.redraw_canvas = true;
            hints.sync_panels = true;
            return hints;
        }

        // 0c. Rotate View Compass drag
        if let Some((start_sp, start_rot)) = self.rotate_drag {
            let center = Point2::new(
                viewport.x * 0.5 + self.tabs[tab_idx].pan.x,
                viewport.y * 0.5 + self.tabs[tab_idx].pan.y,
            );
            let a0 = (start_sp.y - center.y).atan2(start_sp.x - center.x);
            let a1 = (screen_pos.y - center.y).atan2(screen_pos.x - center.x);
            let mut rot = start_rot + (a1 - a0);
            if mods.shift {
                let step = 15.0_f32.to_radians();
                rot = (rot / step).round() * step;
            }
            self.tabs[tab_idx].view_rotation_rad = rot;
            hints.redraw_canvas = true;
            return hints;
        }

        // 0d. Repositioning an existing selection outline
        if let Some((origin, ref orig_mask)) = self.sel_move_origin {
            let target = if mods.shift {
                snap_point_45(origin, pt)
            } else {
                pt
            };
            let dx = (target.x - origin.x).round() as i32;
            let dy = (target.y - origin.y).round() as i32;
            let shifted = super::overlays_and_paint::shift_selection_mask(orig_mask, dx, dy);
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                tab.doc.selection = Some(Arc::new(shifted));
            }
            hints.redraw_canvas = true;
            return hints;
        }

        // Scrubby zoom drag
        if let Some((anchor, start_z, did_drag)) = self.zoom_drag {
            let dx = screen_pos.x - anchor.x;
            if self.scrubby_zoom && (dx.abs() >= 3.0 || did_drag) {
                self.zoom_drag = Some((anchor, start_z, true));
                let target_z = (start_z * (dx * 0.008).exp()).clamp(0.05, 32.0);
                let factor = target_z / self.tabs[tab_idx].zoom.max(0.05);
                self.zoom_tab_at(tab_idx, viewport, anchor, factor);
                hints.redraw_canvas = true;
                hints.sync_tabs = true;
            }
            return hints;
        }

        // Hand pan
        if (mods.space && self.marquee_drag.is_none()) || self.tool == ActiveTool::Hand {
            if let Some(prev) = prev_screen {
                let tab = &mut self.tabs[tab_idx];
                tab.pan.x += screen_pos.x - prev.x;
                tab.pan.y += screen_pos.y - prev.y;
                tab.clamp_pan(viewport);
                hints.redraw_canvas = true;
            }
            return hints;
        }

        // Move / Temp Move drag
        if let Some((origin, start_ox, start_oy, mut dup, is_temp)) = self.move_origin {
            if mods.alt && !dup && pt.distance(origin) >= 2.0 {
                self.duplicate_active_layer();
                dup = true;
                self.move_origin = Some((origin, start_ox, start_oy, true, is_temp));
                hints.sync_panels = true;
            }
            let target = if mods.shift {
                snap_point_45(origin, pt)
            } else {
                pt
            };
            let dx = (target.x - origin.x).round() as i32;
            let dy = (target.y - origin.y).round() as i32;
            let nx = start_ox + dx;
            let ny = start_oy + dy;
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                if !dup && self.move_multi_origins.len() > 1 {
                    let mut changed = false;
                    for &(lid, sox, soy) in &self.move_multi_origins {
                        if let Some(l) = tab.doc.layer_mut(lid) {
                            let tx = sox + dx;
                            let ty = soy + dy;
                            if l.offset_x != tx || l.offset_y != ty {
                                l.offset_x = tx;
                                l.offset_y = ty;
                                changed = true;
                            }
                        }
                    }
                    if changed {
                        tab.doc.revision += 1;
                        tab.dirty = true;
                        hints.redraw_canvas = true;
                    }
                } else if let Some(aid) = tab.doc.active_layer_id {
                    if let Some(l) = tab.doc.layer_mut(aid) {
                        if !l.locks.lock_position
                            && !l.locks.lock_all
                            && (l.offset_x != nx || l.offset_y != ny)
                        {
                            l.offset_x = nx;
                            l.offset_y = ny;
                            tab.doc.revision += 1;
                            tab.dirty = true;
                            hints.redraw_canvas = true;
                        }
                    }
                }
            }
            let _ = dup;
            return hints;
        }

        // Marquee drag (with live Space reposition!)
        if let Some(ref mut md) = self.marquee_drag {
            if mods.space {
                let dx = pt.x - md.prev_pointer.x;
                let dy = pt.y - md.prev_pointer.y;
                md.start.x += dx;
                md.start.y += dy;
                md.end.x += dx;
                md.end.y += dy;
            } else {
                md.end = pt;
            }
            md.prev_pointer = pt;
            hints.redraw_canvas = true;
            return hints;
        }

        // Brush stroke drag (with Shift axis lock!)
        if self.stroke_active {
            let mut cur = pt;
            if let Some(last) = self.last_paint_pos {
                if mods.shift {
                    if self.brush_axis_lock.is_none() && cur.distance(last) >= 3.0 {
                        self.brush_axis_lock =
                            Some((cur.x - last.x).abs() >= (cur.y - last.y).abs());
                    }
                    match self.brush_axis_lock {
                        Some(true) => cur.y = last.y,
                        Some(false) => cur.x = last.x,
                        None => {}
                    }
                }
                self.paint_line(last, cur);
            } else {
                self.stamp_dab(cur);
            }
            self.last_paint_pos = Some(cur);
            hints.redraw_canvas = true;
            return hints;
        }

        // Freehand Lasso drag
        if matches!(self.tool, ActiveTool::Lasso | ActiveTool::MagneticLasso) {
            if self
                .lasso_points
                .last()
                .map(|&l| pt.distance(l) >= 3.0)
                .unwrap_or(true)
            {
                self.lasso_points.push(pt);
                hints.redraw_canvas = true;
            }
            return hints;
        }

        // Eyedropper live drag (updates Photoshop Two-Tone Color Sampling Ring HUD!)
        if self.tool == ActiveTool::Eyedropper
            || (mods.alt && !mods.cmd && self.tool.supports_temp_eyedropper())
        {
            let to_bg = self.tool == ActiveTool::Eyedropper && mods.alt;
            self.sample_color_at(tab_idx, pt, to_bg);
            let sampled = if to_bg { self.bg_color } else { self.fg_color };
            if let Some((_, prev)) = self.eyedropper_ring_state {
                self.eyedropper_ring_state = Some((sampled, prev));
            }
            hints.redraw_canvas = true;
            hints.sync_panels = true;
            return hints;
        }

        // Interactive 8-point Crop drag (MoveBox / 8 Resize handles / Rotate / Aspect-constrained NewBox)
        if let Some((kind, start_pt, orig_rect, start_angle)) = self.crop_drag {
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                let (dw, dh) = (tab.doc.width as f32, tab.doc.height as f32);
                let [ox, oy, ow, oh] = orig_rect;
                let (mut x0, mut y0, mut x1, mut y1) =
                    (ox as f32, oy as f32, (ox + ow) as f32, (oy + oh) as f32);
                let ratio = if mods.shift {
                    Some(1.0)
                } else {
                    self.crop_aspect.ratio(tab.doc.width, tab.doc.height)
                };
                match kind {
                    CropDragKind::NewBox => {
                        let mut r = compute_constrained_rect(start_pt, pt, mods.shift, mods.alt);
                        if let Some(ar) = ratio {
                            if !mods.shift && r.w > 1.0 && r.h > 1.0 {
                                r.h = (r.w / ar).max(1.0);
                            }
                        }
                        x0 = r.x;
                        y0 = r.y;
                        x1 = r.x + r.w;
                        y1 = r.y + r.h;
                    }
                    CropDragKind::MoveBox => {
                        let dx = pt.x - start_pt.x;
                        let dy = pt.y - start_pt.y;
                        let w = ow as f32;
                        let h = oh as f32;
                        x0 = (x0 + dx).clamp(0.0, (dw - w).max(0.0));
                        y0 = (y0 + dy).clamp(0.0, (dh - h).max(0.0));
                        x1 = x0 + w;
                        y1 = y0 + h;
                    }
                    CropDragKind::Rotate => {
                        let cx = (x0 + x1) * 0.5;
                        let cy = (y0 + y1) * 0.5;
                        let a0 = (start_pt.y - cy).atan2(start_pt.x - cx);
                        let a1 = (pt.y - cy).atan2(pt.x - cx);
                        self.crop_angle_deg =
                            (start_angle + (a1 - a0).to_degrees()).clamp(-45.0, 45.0);
                        self.status_message =
                            format!("Crop Straighten: {:.1}°", self.crop_angle_deg);
                        hints.redraw_canvas = true;
                        return hints;
                    }
                    _ => {
                        let px = pt.x.clamp(0.0, dw);
                        let py = pt.y.clamp(0.0, dh);
                        match kind {
                            CropDragKind::ResizeNW => {
                                x0 = px.min(x1 - 4.0);
                                y0 = py.min(y1 - 4.0);
                            }
                            CropDragKind::ResizeN => {
                                y0 = py.min(y1 - 4.0);
                            }
                            CropDragKind::ResizeNE => {
                                x1 = px.max(x0 + 4.0);
                                y0 = py.min(y1 - 4.0);
                            }
                            CropDragKind::ResizeE => {
                                x1 = px.max(x0 + 4.0);
                            }
                            CropDragKind::ResizeSE => {
                                x1 = px.max(x0 + 4.0);
                                y1 = py.max(y0 + 4.0);
                            }
                            CropDragKind::ResizeS => {
                                y1 = py.max(y0 + 4.0);
                            }
                            CropDragKind::ResizeSW => {
                                x0 = px.min(x1 - 4.0);
                                y1 = py.max(y0 + 4.0);
                            }
                            CropDragKind::ResizeW => {
                                x0 = px.min(x1 - 4.0);
                            }
                            _ => {}
                        }
                        if let Some(ar) = ratio {
                            let w = (x1 - x0).max(4.0);
                            let h = (w / ar).clamp(4.0, dh - y0);
                            y1 = (y0 + h).min(dh);
                        }
                    }
                }
                let rx = x0.floor().clamp(0.0, dw - 1.0) as u32;
                let ry = y0.floor().clamp(0.0, dh - 1.0) as u32;
                let rw = ((x1 - x0).round().max(1.0) as u32).min(tab.doc.width.saturating_sub(rx));
                let rh = ((y1 - y0).round().max(1.0) as u32).min(tab.doc.height.saturating_sub(ry));
                tab.crop_rect = Some([rx, ry, rw.max(1), rh.max(1)]);
                self.status_message =
                    format!("Crop: {rw}×{rh} px (Enter or double-click to apply)");
            }
            hints.redraw_canvas = true;
            return hints;
        }

        // Gradient / Ruler drag
        if self.drag_start_canvas.is_some() {
            self.drag_cur_canvas = Some(pt);
            if matches!(self.tool, ActiveTool::Crop | ActiveTool::PerspectiveCrop) {
                if let Some(start) = self.drag_start_canvas {
                    let r = compute_constrained_rect(start, pt, mods.shift, mods.alt);
                    if let Some(tab) = self.tabs.get_mut(tab_idx) {
                        let rx = r.x.floor().max(0.0) as u32;
                        let ry = r.y.floor().max(0.0) as u32;
                        let rw =
                            (r.w.round().max(1.0) as u32).min(tab.doc.width.saturating_sub(rx));
                        let rh =
                            (r.h.round().max(1.0) as u32).min(tab.doc.height.saturating_sub(ry));
                        tab.crop_rect = Some([rx, ry, rw.max(1), rh.max(1)]);
                    }
                }
            }
            hints.redraw_canvas = true;
        }
        hints
    }

    pub fn on_pointer_up(
        &mut self,
        tab_idx: usize,
        screen_pos: Point2,
        viewport: Vec2,
        mods: Modifiers,
    ) -> UpdateHints {
        self.pointer_down = false;
        self.modifiers = mods;
        let mut hints = UpdateHints {
            redraw_canvas: true,
            update_cursor: true,
            ..Default::default()
        };

        // Finish live Free Transform handle drag / Pen drag / Liquify stroke
        if let Some(ft) = self.free_transform.as_mut() {
            if ft.drag_handle.take().is_some() {
                return hints;
            }
        }
        if self.pen_path.drag.is_some() {
            self.pen_pointer_up();
            return hints;
        }
        if let Some(lq) = self.liquify_live.as_mut() {
            lq.last_pt = None;
            return hints;
        }

        // Finish live Eyedropper sampling ring / Brush HUD / Rotate Compass / Guide drag / Selection Move
        self.eyedropper_ring_state = None;
        if self.brush_hud_drag.take().is_some() {
            hints.sync_panels = true;
            return hints;
        }
        if self.rotate_drag.take().is_some() {
            return hints;
        }
        if let Some((is_horiz, coord)) = self.guide_drag.take() {
            if screen_pos.x >= 18.0 && screen_pos.y >= 18.0 {
                self.guides.push((is_horiz, coord));
                self.status_message = format!(
                    "Added {} guide at {:.0} px",
                    if is_horiz { "horizontal" } else { "vertical" },
                    coord
                );
            }
            return hints;
        }
        if let Some((origin, _)) = self.sel_move_origin.take() {
            if let Some(pt) = self.to_canvas_point(tab_idx, screen_pos, viewport) {
                if pt.distance(origin) < 2.0 {
                    // Plain click without dragging inside selection deselects in Photoshop
                    self.deselect();
                }
            }
            hints.sync_panels = true;
            return hints;
        }

        if let Some((anchor, _start_z, did_drag)) = self.zoom_drag.take() {
            if !did_drag && tab_idx < self.tabs.len() {
                let factor = if mods.alt { 1.0 / 1.25 } else { 1.25 };
                self.zoom_tab_at(tab_idx, viewport, anchor, factor);
                hints.sync_tabs = true;
            }
            return hints;
        }

        if self.crop_drag.take().is_some() {
            self.drag_start_canvas = None;
            self.drag_cur_canvas = None;
            return hints;
        }

        if let Some((_, _, _, dup, _)) = self.move_origin.take() {
            self.move_multi_origins.clear();
            self.cross_doc_hover_uid = None;
            self.cross_doc_hover_doc_pt = None;
            self.cross_doc_drag_source_uid = None;
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                tab.commit_state(if dup {
                    "Duplicate & Move Layer"
                } else {
                    "Move Layer"
                });
                hints.sync_panels = true;
            }
            return hints;
        }

        if let Some(md) = self.marquee_drag.take() {
            let constrain = mods.shift && !md.start_shift_for_mode;
            let from_ctr = mods.alt && !md.start_alt_for_mode;
            let r = compute_constrained_rect(md.start, md.end, constrain, from_ctr);
            if r.w >= 1.5 && r.h >= 1.5 {
                let mask_opt = self.tabs.get(tab_idx).map(|tab| {
                    let (dw, dh) = (tab.doc.width, tab.doc.height);
                    let rx0 = r.x.floor().clamp(0.0, dw as f32) as u32;
                    let ry0 = r.y.floor().clamp(0.0, dh as f32) as u32;
                    let rx1 = (r.x + r.w).ceil().clamp(0.0, dw as f32) as u32;
                    let ry1 = (r.y + r.h).ceil().clamp(0.0, dh as f32) as u32;
                    let rw = rx1.saturating_sub(rx0);
                    let rh = ry1.saturating_sub(ry0);
                    if rw == 0 || rh == 0 {
                        return SelectionMask {
                            width: dw,
                            height: dh,
                            coverage: vec![0u8; (dw as usize) * (dh as usize)],
                        };
                    }
                    if md.is_ellipse {
                        let mut cov = vec![0u8; (dw as usize) * (dh as usize)];
                        let cx = r.x + r.w * 0.5;
                        let cy = r.y + r.h * 0.5;
                        let ax = (r.w * 0.5).max(0.5);
                        let ay = (r.h * 0.5).max(0.5);
                        for y in ry0..ry1 {
                            for x in rx0..rx1 {
                                let dx = (x as f32 + 0.5 - cx) / ax;
                                let dy = (y as f32 + 0.5 - cy) / ay;
                                if dx * dx + dy * dy <= 1.0 {
                                    cov[(y * dw + x) as usize] = 255;
                                }
                            }
                        }
                        SelectionMask {
                            width: dw,
                            height: dh,
                            coverage: cov,
                        }
                    } else {
                        SelectionMask::rect(dw, dh, rx0, ry0, rw, rh)
                    }
                });
                if let Some(m) = mask_opt {
                    self.combine_selection(m, md.mode);
                }
            } else if md.mode == SelectionCombineMode::New {
                self.deselect();
            }
            hints.sync_panels = true;
            return hints;
        }

        if self.stroke_active {
            self.stroke_active = false;
            self.stroke_base_snapshot = None;
            self.stroke_alpha_accum.clear();
            if let Some(ep) = self.last_paint_pos.take() {
                self.last_brush_endpoint = Some(ep);
            }
            self.brush_axis_lock = None;
            let lbl = format!("{} Stroke", self.tool.title());
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                tab.commit_state(lbl);
            }
            hints.sync_panels = true;
            return hints;
        }

        if matches!(self.tool, ActiveTool::Lasso | ActiveTool::MagneticLasso)
            && !self.lasso_points.is_empty()
        {
            let pts = std::mem::take(&mut self.lasso_points);
            if pts.len() >= 3 {
                if let Some((w, h)) = self.tabs.get(tab_idx).map(|t| (t.doc.width, t.doc.height)) {
                    let mask = rasterize_polygon_mask(w, h, &pts);
                    let mode = self.lasso_mode;
                    self.combine_selection(mask, mode);
                }
            } else if self.lasso_mode == SelectionCombineMode::New {
                // Single click without dragging deselects in Photoshop
                self.deselect();
            }
            hints.sync_panels = true;
            return hints;
        }

        if let Some(start) = self.drag_start_canvas.take() {
            let end = self
                .to_canvas_point(tab_idx, screen_pos, viewport)
                .or(self.drag_cur_canvas)
                .unwrap_or(start);
            self.drag_cur_canvas = None;
            if self.tool == ActiveTool::Gradient {
                let end = if mods.shift {
                    snap_point_45(start, end)
                } else {
                    end
                };
                let style_kind = match self.grad_opts.style {
                    GradientStyleUi::Linear => GradientStyleKind::Linear,
                    GradientStyleUi::Radial => GradientStyleKind::Radial,
                    GradientStyleUi::Angle => GradientStyleKind::Angle,
                    GradientStyleUi::Reflected => GradientStyleKind::Reflected,
                    GradientStyleUi::Diamond => GradientStyleKind::Diamond,
                };
                let mut def = if let Some(ref cg) = self.custom_gradient {
                    cg.clone()
                } else if self.grad_opts.foreground_to_transparent {
                    GradientDefinition::foreground_to_transparent(
                        "FG to Transparent",
                        self.fg_color,
                    )
                } else {
                    GradientDefinition::two_color("FG to BG", self.fg_color, self.bg_color)
                };
                def.method = self.grad_opts.method;
                def.smoothness = self.grad_opts.smoothness as f32;
                let stroke = GradientToolStroke {
                    gradient: def,
                    style: style_kind,
                    start: (start.x as f64, start.y as f64),
                    end: (end.x as f64, end.y as f64),
                    reverse: self.grad_opts.reverse,
                    dither: self.grad_opts.dither,
                    transparency: self.grad_opts.transparency,
                    opacity: self.grad_opts.opacity.clamp(0.01, 1.0),
                    blend_mode: self.grad_opts.blend_mode,
                    preserve_transparency: false,
                };
                let sel = self.tabs.get(tab_idx).and_then(|t| t.doc.selection.clone());
                self.apply_active_layer_op("Gradient", move |_, s| {
                    paint_gradient_tool(s, &stroke, sel.as_deref());
                });
                hints.sync_panels = true;
            }
        }
        hints
    }

    pub fn on_scroll(
        &mut self,
        tab_idx: usize,
        delta: Vec2,
        anchor: Point2,
        viewport: Vec2,
        mods: Modifiers,
        is_trackpad_pixel: bool,
    ) -> UpdateHints {
        if tab_idx >= self.tabs.len() {
            return UpdateHints::default();
        }
        if mods.alt || mods.cmd || !is_trackpad_pixel {
            let factor = if is_trackpad_pixel {
                (delta.y * 0.008).exp()
            } else {
                (delta.y * 0.12).exp()
            };
            self.zoom_tab_at(tab_idx, viewport, anchor, factor);
            UpdateHints {
                redraw_canvas: true,
                sync_tabs: true,
                ..Default::default()
            }
        } else {
            let tab = &mut self.tabs[tab_idx];
            tab.pan.x += delta.x;
            tab.pan.y += delta.y;
            tab.clamp_pan(viewport);
            UpdateHints {
                redraw_canvas: true,
                ..Default::default()
            }
        }
    }

    pub fn on_pinch(
        &mut self,
        tab_idx: usize,
        magnification_factor: f32,
        anchor: Point2,
        viewport: Vec2,
    ) -> UpdateHints {
        self.zoom_tab_at(tab_idx, viewport, anchor, magnification_factor);
        UpdateHints {
            redraw_canvas: true,
            sync_tabs: true,
            ..Default::default()
        }
    }

    pub fn on_key_down(
        &mut self,
        key: KeyCode,
        mods: Modifiers,
        viewport: Vec2,
    ) -> (CommandOutcome, UpdateHints) {
        self.modifiers = mods;

        // About box Escape
        if self.about_open && key == KeyCode::Escape {
            self.about_open = false;
            return (
                CommandOutcome::Handled,
                UpdateHints {
                    sync_dialogs: true,
                    ..Default::default()
                },
            );
        }

        // Direct on-canvas live Type layer keyboard input (when `type_edit` is active)
        if self.type_edit.is_some() {
            if key == KeyCode::Escape || (key == KeyCode::Enter && mods.cmd) {
                self.commit_type_edit();
                return (CommandOutcome::Handled, UpdateHints::all());
            }
            if !mods.cmd && !mods.ctrl {
                match key {
                    KeyCode::Backspace | KeyCode::Delete => {
                        self.type_edit_backspace();
                        return (CommandOutcome::Handled, UpdateHints::all());
                    }
                    KeyCode::Enter => {
                        self.type_edit_insert_char('\n');
                        return (CommandOutcome::Handled, UpdateHints::all());
                    }
                    KeyCode::Space => {
                        self.type_edit_insert_char(' ');
                        return (CommandOutcome::Handled, UpdateHints::all());
                    }
                    KeyCode::ArrowLeft => {
                        self.type_edit_move_cursor(-1);
                        return (
                            CommandOutcome::Handled,
                            UpdateHints {
                                redraw_canvas: true,
                                ..Default::default()
                            },
                        );
                    }
                    KeyCode::ArrowRight => {
                        self.type_edit_move_cursor(1);
                        return (
                            CommandOutcome::Handled,
                            UpdateHints {
                                redraw_canvas: true,
                                ..Default::default()
                            },
                        );
                    }
                    KeyCode::Char(ch) => {
                        let out = if mods.shift {
                            ch.to_ascii_uppercase()
                        } else {
                            ch
                        };
                        self.type_edit_insert_char(out);
                        return (CommandOutcome::Handled, UpdateHints::all());
                    }
                    _ => {}
                }
            }
        }

        // While a movable dialog is open: Esc cancels, Enter commits, Cmd+/-/0/1 still zoom canvas!
        if self.active_dialog.is_some() {
            match key {
                KeyCode::Escape => return (CommandOutcome::Handled, self.cancel_dialog()),
                KeyCode::Enter => return (CommandOutcome::Handled, self.commit_dialog()),
                KeyCode::Plus if mods.cmd => return self.execute_command("ps.view.zoom_in"),
                KeyCode::Minus if mods.cmd => return self.execute_command("ps.view.zoom_out"),
                KeyCode::Char('0') if mods.cmd => {
                    self.fit_tab_to_viewport(self.active_tab, viewport);
                    return (
                        CommandOutcome::Handled,
                        UpdateHints {
                            redraw_canvas: true,
                            sync_tabs: true,
                            ..Default::default()
                        },
                    );
                }
                KeyCode::Char('1') if mods.cmd => return self.execute_command("ps.view.100"),
                _ => return (CommandOutcome::Unhandled, UpdateHints::default()),
            }
        }

        // Ctrl+Tab / Ctrl+Shift+Tab: Photoshop-identical document tab cycling
        if mods.ctrl && key == KeyCode::Tab {
            self.cycle_tab(if mods.shift { -1 } else { 1 });
            return (CommandOutcome::Handled, UpdateHints::all());
        }

        // Command chords
        if mods.cmd {
            return match key {
                KeyCode::Char('`') | KeyCode::Char('~') => {
                    self.cycle_tab(if mods.shift { -1 } else { 1 });
                    (CommandOutcome::Handled, UpdateHints::all())
                }
                KeyCode::Char('t') => {
                    if self.free_transform.is_some() {
                        self.commit_free_transform();
                    } else {
                        self.begin_free_transform();
                    }
                    (CommandOutcome::Handled, UpdateHints::all())
                }
                KeyCode::Enter if !self.pen_path.knots.is_empty() => {
                    self.commit_pen_path(true);
                    (CommandOutcome::Handled, UpdateHints::all())
                }
                KeyCode::Char('n') if mods.shift => self.execute_command("ps.layer.new.layer"),
                KeyCode::Char('n') => self.execute_command("ps.file.new"),
                KeyCode::Char('o') => self.execute_command("ps.file.open"),
                KeyCode::Char('s') if !mods.shift => {
                    if self.sync_smart_object_tab_to_parent() {
                        (CommandOutcome::Handled, UpdateHints::all())
                    } else {
                        (
                            CommandOutcome::RequestSaveFile { save_as: false },
                            UpdateHints::default(),
                        )
                    }
                }
                KeyCode::Char('s') => (
                    CommandOutcome::RequestSaveFile { save_as: true },
                    UpdateHints::default(),
                ),
                KeyCode::Char('w') => self.execute_command("ps.file.close"),
                KeyCode::Char('q') => (CommandOutcome::RequestQuit, UpdateHints::default()),
                KeyCode::Char('z') if mods.shift => self.execute_command("ps.edit.redo"),
                KeyCode::Char('z') => self.execute_command("ps.edit.undo"),
                KeyCode::Char('x') => self.execute_command("edit.cut"),
                KeyCode::Char('c') if mods.shift => self.execute_command("edit.copy_merged"),
                KeyCode::Char('c') => self.execute_command("edit.copy"),
                KeyCode::Char('v') if mods.shift => {
                    self.execute_command("ps.edit.paste_special.paste_in_place")
                }
                KeyCode::Char('v') => self.execute_command("edit.paste"),
                KeyCode::Char('j') if mods.shift => {
                    self.execute_command("ps.layer.new.layer_via_cut")
                }
                KeyCode::Char('j') => self.execute_command("ps.layer.duplicate_layer"),
                KeyCode::Char('g') if mods.alt => {
                    self.execute_command("ps.layer.create_clipping_mask")
                }
                KeyCode::Char('g') if mods.shift => self.execute_command("ps.layer.ungroup_layers"),
                KeyCode::Char('g') => self.execute_command("ps.layer.group_layers"),
                KeyCode::Char('e') if mods.shift && mods.alt => {
                    self.merge_visible(true);
                    (CommandOutcome::Handled, UpdateHints::all())
                }
                KeyCode::Char('e') if mods.shift => self.execute_command("ps.layer.merge_visible"),
                KeyCode::Char('e') => self.execute_command("ps.layer.merge_down"),
                KeyCode::Char('a') => self.execute_command("ps.select.all"),
                KeyCode::Char('d') if mods.shift => self.execute_command("sel.reselect"),
                KeyCode::Char('d') => self.execute_command("ps.select.deselect"),
                KeyCode::Char('i') if mods.shift => self.execute_command("ps.select.inverse"),
                KeyCode::Char('i') => self.execute_command("ps.image.adjustments.invert"),
                KeyCode::Char('l') => self.execute_command("ps.image.adjustments.levels"),
                KeyCode::Char('m') => self.execute_command("ps.image.adjustments.curves"),
                KeyCode::Char('u') if mods.shift => {
                    self.execute_command("ps.image.adjustments.desaturate")
                }
                KeyCode::Char('u') => self.execute_command("ps.image.adjustments.hue_saturation"),
                KeyCode::Char('b') => self.execute_command("ps.image.adjustments.color_balance"),
                KeyCode::Char('r') => self.execute_command("ps.view.rulers"),
                KeyCode::Char('h') => self.execute_command("ps.view.extras"),
                KeyCode::Char('0') => {
                    self.fit_tab_to_viewport(self.active_tab, viewport);
                    (
                        CommandOutcome::Handled,
                        UpdateHints {
                            redraw_canvas: true,
                            sync_tabs: true,
                            ..Default::default()
                        },
                    )
                }
                KeyCode::Char('1') => self.execute_command("ps.view.100"),
                KeyCode::Plus | KeyCode::Char('=') => self.execute_command("ps.view.zoom_in"),
                KeyCode::Minus | KeyCode::Char('-') => self.execute_command("ps.view.zoom_out"),
                KeyCode::OpenBracket => self.execute_command("ps.layer.arrange.send_backward"),
                KeyCode::CloseBracket => self.execute_command("ps.layer.arrange.bring_forward"),
                KeyCode::Backspace | KeyCode::Delete => {
                    let bg = self.bg_color;
                    self.fill_active_layer(bg, mods.shift, "Fill Background");
                    (CommandOutcome::Handled, UpdateHints::all())
                }
                _ => (CommandOutcome::Unhandled, UpdateHints::default()),
            };
        }

        // Delete / Backspace fill chords, Polygonal Lasso undo-vertex, & clear
        if matches!(key, KeyCode::Backspace | KeyCode::Delete) {
            if self.tool == ActiveTool::PolygonLasso && !self.lasso_points.is_empty() {
                self.lasso_points.pop();
                return (
                    CommandOutcome::Handled,
                    UpdateHints {
                        redraw_canvas: true,
                        update_cursor: true,
                        ..Default::default()
                    },
                );
            }
            if mods.alt {
                let fg = self.fg_color;
                self.fill_active_layer(fg, mods.shift, "Fill Foreground");
                return (CommandOutcome::Handled, UpdateHints::all());
            } else if mods.shift {
                return self.execute_command("ps.edit.fill");
            } else if self
                .active_tab_ref()
                .is_some_and(|t| t.doc.selection.is_some())
            {
                self.clear_selection_pixels();
                return (CommandOutcome::Handled, UpdateHints::all());
            } else {
                self.delete_active_layer();
                return (CommandOutcome::Handled, UpdateHints::all());
            }
        }

        // Non-command Photoshop daily keys
        match key {
            KeyCode::Tab => {
                if mods.shift {
                    self.show_right_dock = !self.show_right_dock;
                } else if let Some((t, o, r)) = self.panels_hidden_by_tab.take() {
                    self.show_tools_rail = t;
                    self.show_options_bar = o;
                    self.show_right_dock = r;
                } else {
                    self.panels_hidden_by_tab = Some((
                        self.show_tools_rail,
                        self.show_options_bar,
                        self.show_right_dock,
                    ));
                    self.show_tools_rail = false;
                    self.show_options_bar = false;
                    self.show_right_dock = false;
                }
                (CommandOutcome::Handled, UpdateHints::all())
            }
            KeyCode::Escape => {
                if self.free_transform.is_some() {
                    self.cancel_free_transform();
                    return (CommandOutcome::Handled, UpdateHints::all());
                }
                if !self.pen_path.knots.is_empty() {
                    self.pen_path = PenPathState::default();
                    return (CommandOutcome::Handled, UpdateHints::all());
                }
                self.marquee_drag = None;
                self.lasso_points.clear();
                self.free_transform_active = false;
                if let Some(tab) = self.active_tab_mut() {
                    tab.crop_rect = None;
                }
                (
                    CommandOutcome::Handled,
                    UpdateHints {
                        redraw_canvas: true,
                        sync_panels: true,
                        ..Default::default()
                    },
                )
            }
            KeyCode::Enter => {
                if self.free_transform.is_some() || self.free_transform_active {
                    self.commit_free_transform();
                    return (CommandOutcome::Handled, UpdateHints::all());
                }
                if self.active_tab_ref().is_some_and(|t| t.crop_rect.is_some()) {
                    self.commit_active_crop();
                    return (CommandOutcome::Handled, UpdateHints::all());
                }
                if !self.pen_path.knots.is_empty() {
                    self.commit_pen_path(false);
                    return (CommandOutcome::Handled, UpdateHints::all());
                }
                if self.lasso_points.len() >= 3 {
                    let pts = std::mem::take(&mut self.lasso_points);
                    if let Some((w, h)) = self.active_tab_ref().map(|t| (t.doc.width, t.doc.height))
                    {
                        let mask = rasterize_polygon_mask(w, h, &pts);
                        let mode = self.lasso_mode;
                        self.combine_selection(mask, mode);
                    }
                    return (CommandOutcome::Handled, UpdateHints::all());
                }
                (CommandOutcome::Unhandled, UpdateHints::default())
            }
            KeyCode::OpenBracket => {
                if mods.shift {
                    self.brush.hardness = (self.brush.hardness - 0.25).max(0.0);
                } else {
                    let step = (self.brush.size * 0.15).max(1.0);
                    self.brush.size = (self.brush.size - step).round().max(1.0);
                }
                (
                    CommandOutcome::Handled,
                    UpdateHints {
                        redraw_canvas: true,
                        sync_panels: true,
                        ..Default::default()
                    },
                )
            }
            KeyCode::CloseBracket => {
                if mods.shift {
                    self.brush.hardness = (self.brush.hardness + 0.25).min(1.0);
                } else {
                    let step = (self.brush.size * 0.15).max(1.0);
                    self.brush.size = (self.brush.size + step).round().min(500.0);
                }
                (
                    CommandOutcome::Handled,
                    UpdateHints {
                        redraw_canvas: true,
                        sync_panels: true,
                        ..Default::default()
                    },
                )
            }
            KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::ArrowUp | KeyCode::ArrowDown => {
                let step = if mods.shift { 10 } else { 1 };
                let (dx, dy) = match key {
                    KeyCode::ArrowLeft => (-step, 0),
                    KeyCode::ArrowRight => (step, 0),
                    KeyCode::ArrowUp => (0, -step),
                    _ => (0, step),
                };
                if self.tool == ActiveTool::Move {
                    if let Some(tab) = self.active_tab_mut() {
                        if let Some(aid) = tab.doc.active_layer_id {
                            if let Some(l) = tab.doc.layer_mut(aid) {
                                if !l.locks.lock_position && !l.locks.lock_all {
                                    l.offset_x += dx;
                                    l.offset_y += dy;
                                    tab.commit_state("Nudge Layer");
                                }
                            }
                        }
                    }
                    return (
                        CommandOutcome::Handled,
                        UpdateHints {
                            redraw_canvas: true,
                            sync_panels: true,
                            ..Default::default()
                        },
                    );
                }
                (CommandOutcome::Unhandled, UpdateHints::default())
            }
            KeyCode::Char(ch) if !mods.alt => {
                let lc = ch.to_ascii_lowercase();
                if lc.is_ascii_digit() && !mods.shift {
                    self.apply_opacity_digit((lc as u8) - b'0');
                    return (
                        CommandOutcome::Handled,
                        UpdateHints {
                            redraw_canvas: true,
                            sync_panels: true,
                            ..Default::default()
                        },
                    );
                }
                match lc {
                    'd' => {
                        self.fg_color = [0, 0, 0];
                        self.bg_color = [255, 255, 255];
                        self.color_hsv = rgb_to_hsv(self.fg_color);
                        (
                            CommandOutcome::Handled,
                            UpdateHints {
                                sync_panels: true,
                                ..Default::default()
                            },
                        )
                    }
                    'x' => {
                        std::mem::swap(&mut self.fg_color, &mut self.bg_color);
                        self.color_hsv = rgb_to_hsv(self.fg_color);
                        (
                            CommandOutcome::Handled,
                            UpdateHints {
                                sync_panels: true,
                                ..Default::default()
                            },
                        )
                    }
                    'q' => {
                        self.quick_mask_mode = !self.quick_mask_mode;
                        (
                            CommandOutcome::Handled,
                            UpdateHints {
                                redraw_canvas: true,
                                sync_panels: true,
                                ..Default::default()
                            },
                        )
                    }
                    'f' => {
                        self.screen_mode = self.screen_mode.next();
                        self.status_message = self.screen_mode.label().into();
                        (CommandOutcome::Handled, UpdateHints::all())
                    }
                    '\\' => {
                        self.quick_compare = !self.quick_compare;
                        self.status_message = if self.quick_compare {
                            "Quick Compare ON (\\ to exit)".into()
                        } else {
                            "Quick Compare OFF".into()
                        };
                        (CommandOutcome::Handled, UpdateHints::all())
                    }
                    _ => {
                        let s = lc.to_string();
                        let prev = self.tool;
                        self.select_tool_by_shortcut(&s, mods.shift);
                        if self.tool != prev || mods.shift {
                            (
                                CommandOutcome::Handled,
                                UpdateHints {
                                    update_cursor: true,
                                    sync_panels: true,
                                    redraw_canvas: true,
                                    ..Default::default()
                                },
                            )
                        } else {
                            (CommandOutcome::Unhandled, UpdateHints::default())
                        }
                    }
                }
            }
            _ => (CommandOutcome::Unhandled, UpdateHints::default()),
        }
    }


    /// Clears hover tracking when the pointer exits `tab_idx`'s canvas view.
    pub fn on_pointer_leave(&mut self, tab_idx: usize) -> UpdateHints {
        let uid = self.tabs.get(tab_idx).map(|t| t.uid);
        if uid.is_some() && self.hovered_tab_uid == uid {
            self.hovered_tab_uid = None;
            if !self.pointer_down {
                self.last_pointer_screen = None;
            }
            return UpdateHints {
                redraw_canvas: true,
                update_cursor: true,
                ..Default::default()
            };
        }
        UpdateHints::default()
    }

    fn point_in_selection(&self, tab_idx: usize, pt: Point2) -> bool {
        let Some(sel) = self
            .tabs
            .get(tab_idx)
            .and_then(|t| t.doc.selection.as_ref())
        else {
            return false;
        };
        let ix = pt.x.floor() as i32;
        let iy = pt.y.floor() as i32;
        ix >= 0
            && iy >= 0
            && (ix as u32) < sel.width
            && (iy as u32) < sel.height
            && sel.coverage[(iy as u32 * sel.width + ix as u32) as usize] > 127
    }

    // --- Internal Geometry & Painting Helpers ---

    pub fn to_canvas_point(
        &self,
        tab_idx: usize,
        screen: Point2,
        viewport: Vec2,
    ) -> Option<Point2> {
        let tab = self.tabs.get(tab_idx)?;
        let center = Point2::new(viewport.x * 0.5 + tab.pan.x, viewport.y * 0.5 + tab.pan.y);
        Some(screen_to_canvas(
            screen,
            center,
            tab.doc.width as f32,
            tab.doc.height as f32,
            tab.zoom,
            tab.view_rotation_rad,
        ))
    }

    fn zoom_tab_at(&mut self, tab_idx: usize, viewport: Vec2, anchor: Point2, factor: f32) {
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            let vc = Point2::new(viewport.x * 0.5, viewport.y * 0.5);
            apply_anchored_zoom(&mut tab.zoom, &mut tab.pan, vc, anchor, factor);
            tab.clamp_pan(viewport);
        }
    }

    fn active_layer_offset(&self, tab_idx: usize) -> Option<(i32, i32)> {
        let tab = self.tabs.get(tab_idx)?;
        let aid = tab.doc.active_layer_id?;
        let l = tab.doc.layer(aid)?;
        Some((l.offset_x, l.offset_y))
    }

    fn sample_color_at(&mut self, tab_idx: usize, pt: Point2, to_background: bool) {
        let sample_sz = self.brush.eyedropper_sample_size;
        let sampled = self.tabs.get_mut(tab_idx).and_then(|tab| {
            let comp = tab.ensure_composite_rgba8()?;
            sample_averaged_pixel(comp, pt.x, pt.y, sample_sz)
        });
        if let Some(px) = sampled {
            if to_background {
                self.bg_color = [px[0], px[1], px[2]];
            } else {
                self.fg_color = [px[0], px[1], px[2]];
                self.color_hsv = rgb_to_hsv(self.fg_color);
            }
            self.status_message = format!(
                "Sampled {} RGB({}, {}, {})",
                if to_background { "BG" } else { "FG" },
                px[0],
                px[1],
                px[2]
            );
        }
    }

    fn apply_opacity_digit(&mut self, digit: u8) {
        let now = Instant::now();
        let pct: u8 = if let Some((prev, ts)) = self.opacity_key_buf {
            if now.duration_since(ts).as_millis() < 650 {
                self.opacity_key_buf = None;
                let combined = prev.saturating_mul(10).saturating_add(digit);
                if combined == 0 {
                    100
                } else {
                    combined.min(100)
                }
            } else {
                self.opacity_key_buf = Some((digit, now));
                if digit == 0 {
                    100
                } else {
                    digit * 10
                }
            }
        } else {
            self.opacity_key_buf = Some((digit, now));
            if digit == 0 {
                100
            } else {
                digit * 10
            }
        };
        let frac = (pct as f32 / 100.0).clamp(0.01, 1.0);
        if self.tool.is_brush_tool() {
            self.brush.opacity = frac;
            self.status_message = format!("Brush Opacity: {pct}%");
        } else if self.tool == ActiveTool::Gradient {
            self.grad_opts.opacity = frac;
            self.status_message = format!("Gradient Opacity: {pct}%");
        } else if let Some(tab) = self.active_tab_mut() {
            if let Some(aid) = tab.doc.active_layer_id {
                if let Some(l) = tab.doc.layer_mut(aid) {
                    l.opacity = frac;
                    tab.doc.revision += 1;
                    tab.dirty = true;
                }
            }
            self.status_message = format!("Layer Opacity: {pct}%");
        }
    }

}
