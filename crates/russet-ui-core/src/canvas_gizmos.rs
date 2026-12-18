//! Wave P2 Interactive On-Canvas Studios & Gizmos:
//! 1. Interactive Free Transform (`⌘T`) with 8 bounding handles, rotation, `Shift` aspect lock,
//!    `Option` center scale, and `Cmd` corner Distort/Perspective projective homography.
//! 2. Direct On-Canvas Live Type Editing with blinking caret and live keyboard input.
//! 3. Interactive Cubic Bézier Pen & Direct Selection handle sculpting.
//! 4. Direct On-Canvas Liquify mesh brush warping & Blur Gallery focal pin dragging.

use std::sync::Arc;

use russet_core::{
    BezierKnot, ColorEncoding, Layer, LayerContent, LayerId, PathBooleanOp, Pixel, PixelDepth,
    SubPath, Surface, TextLayerData, VectorFill, VectorPath, VectorShapeData,
};
use russet_imaging::liquify::{LiquifyField, LiquifyStroke, LiquifyTool};
use russet_imaging::vector_engine::flatten_subpath;

use crate::dialog_spec::DialogKind;
use crate::overlays::{Point2, Rect2};
use crate::session::RussetSession;
use crate::tools::{Modifiers, SelectionCombineMode};

// ============================================================================
// 1. Interactive On-Canvas Free Transform (⌘T)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformHandle {
    Corner(usize),        // 0=TL, 1=TR, 2=BR, 3=BL
    Edge(usize),          // 0=Top, 1=Right, 2=Bottom, 3=Left
    DistortCorner(usize), // Cmd+Drag corner for skew/distort/perspective
    Rotate,
    Body,
}

#[derive(Debug, Clone)]
pub struct FreeTransformState {
    pub tab_idx: usize,
    pub layer_id: LayerId,
    pub orig_surface: Surface,
    pub orig_offset: (i32, i32),
    /// Original layer content bounds in canvas pixels `[x, y, w, h]`.
    pub orig_bounds: Rect2,
    /// Current 4 quad corners in canvas coordinates `[TL, TR, BR, BL]`.
    pub corners: [Point2; 4],
    pub drag_handle: Option<TransformHandle>,
    pub drag_start_pt: Point2,
    pub drag_start_corners: [Point2; 4],
}

impl FreeTransformState {
    pub fn center(&self) -> Point2 {
        let mut cx = 0.0;
        let mut cy = 0.0;
        for c in &self.corners {
            cx += c.x;
            cy += c.y;
        }
        Point2::new(cx * 0.25, cy * 0.25)
    }

    pub fn edge_midpoints(&self) -> [Point2; 4] {
        let c = &self.corners;
        [
            Point2::new((c[0].x + c[1].x) * 0.5, (c[0].y + c[1].y) * 0.5),
            Point2::new((c[1].x + c[2].x) * 0.5, (c[1].y + c[2].y) * 0.5),
            Point2::new((c[2].x + c[3].x) * 0.5, (c[2].y + c[3].y) * 0.5),
            Point2::new((c[3].x + c[0].x) * 0.5, (c[3].y + c[0].y) * 0.5),
        ]
    }

    pub fn approx_width_height_deg(&self) -> (f32, f32, f32) {
        let w = self.corners[0].distance(self.corners[1]);
        let h = self.corners[0].distance(self.corners[3]);
        let deg = (self.corners[1].y - self.corners[0].y)
            .atan2(self.corners[1].x - self.corners[0].x)
            .to_degrees();
        (w, h, deg)
    }

    pub fn hit_test(&self, pt: Point2, zoom: f32, cmd_held: bool) -> TransformHandle {
        let tol = (10.0 / zoom.max(0.05)).max(4.0);
        for (i, &c) in self.corners.iter().enumerate() {
            if pt.distance(c) <= tol {
                return if cmd_held {
                    TransformHandle::DistortCorner(i)
                } else {
                    TransformHandle::Corner(i)
                };
            }
        }
        for (i, &m) in self.edge_midpoints().iter().enumerate() {
            if pt.distance(m) <= tol {
                return TransformHandle::Edge(i);
            }
        }
        if point_in_quad(pt, &self.corners) {
            TransformHandle::Body
        } else {
            TransformHandle::Rotate
        }
    }

    pub fn update_drag(&mut self, pt: Point2, mods: Modifiers) {
        let Some(handle) = self.drag_handle else {
            return;
        };
        let sc = self.drag_start_corners;
        let start = self.drag_start_pt;
        let dx = pt.x - start.x;
        let dy = pt.y - start.y;
        let center = Point2::new(
            (sc[0].x + sc[1].x + sc[2].x + sc[3].x) * 0.25,
            (sc[0].y + sc[1].y + sc[2].y + sc[3].y) * 0.25,
        );

        match handle {
            TransformHandle::Body => {
                for (dst, src) in self.corners.iter_mut().zip(sc.iter()) {
                    *dst = Point2::new(src.x + dx, src.y + dy);
                }
            }
            TransformHandle::DistortCorner(idx) => {
                self.corners = sc;
                self.corners[idx] = Point2::new(sc[idx].x + dx, sc[idx].y + dy);
            }
            TransformHandle::Rotate => {
                let a0 = (start.y - center.y).atan2(start.x - center.x);
                let a1 = (pt.y - center.y).atan2(pt.x - center.x);
                let mut da = a1 - a0;
                if mods.shift {
                    let snap = std::f32::consts::FRAC_PI_4 / 3.0; // 15° snap
                    da = (da / snap).round() * snap;
                }
                let (sin, cos) = da.sin_cos();
                for (dst, src) in self.corners.iter_mut().zip(sc.iter()) {
                    let rx = src.x - center.x;
                    let ry = src.y - center.y;
                    *dst = Point2::new(
                        center.x + rx * cos - ry * sin,
                        center.y + rx * sin + ry * cos,
                    );
                }
            }
            TransformHandle::Corner(idx) => {
                let opp = (idx + 2) % 4;
                let pivot = if mods.alt { center } else { sc[opp] };
                let u_vec = (sc[1].x - sc[0].x, sc[1].y - sc[0].y);
                let v_vec = (sc[3].x - sc[0].x, sc[3].y - sc[0].y);
                let u_len = u_vec.0.hypot(u_vec.1).max(1.0);
                let v_len = v_vec.0.hypot(v_vec.1).max(1.0);
                let ux = (u_vec.0 / u_len, u_vec.1 / u_len);
                let vx = (v_vec.0 / v_len, v_vec.1 / v_len);

                let s0 = (sc[idx].x - pivot.x, sc[idx].y - pivot.y);
                let s1 = (pt.x - pivot.x, pt.y - pivot.y);
                let old_u = s0.0 * ux.0 + s0.1 * ux.1;
                let old_v = s0.0 * vx.0 + s0.1 * vx.1;
                let new_u = s1.0 * ux.0 + s1.1 * ux.1;
                let new_v = s1.0 * vx.0 + s1.1 * vx.1;

                let mut sx = if old_u.abs() > 1e-3 {
                    new_u / old_u
                } else {
                    1.0
                };
                let mut sy = if old_v.abs() > 1e-3 {
                    new_v / old_v
                } else {
                    1.0
                };
                if mods.shift {
                    let uni = if sx.abs() >= sy.abs() { sx } else { sy };
                    sx = uni;
                    sy = uni;
                }
                sx = sx.clamp(-20.0, 20.0);
                sy = sy.clamp(-20.0, 20.0);
                if sx.abs() < 0.02 {
                    sx = 0.02;
                }
                if sy.abs() < 0.02 {
                    sy = 0.02;
                }
                for (dst, src) in self.corners.iter_mut().zip(sc.iter()) {
                    let p = (src.x - pivot.x, src.y - pivot.y);
                    let pu = (p.0 * ux.0 + p.1 * ux.1) * sx;
                    let pv = (p.0 * vx.0 + p.1 * vx.1) * sy;
                    *dst = Point2::new(
                        pivot.x + pu * ux.0 + pv * vx.0,
                        pivot.y + pu * ux.1 + pv * vx.1,
                    );
                }
            }
            TransformHandle::Edge(edge_idx) => {
                // Edge 0=Top, 1=Right, 2=Bottom, 3=Left
                let u_vec = (sc[1].x - sc[0].x, sc[1].y - sc[0].y);
                let v_vec = (sc[3].x - sc[0].x, sc[3].y - sc[0].y);
                let u_len = u_vec.0.hypot(u_vec.1).max(1.0);
                let v_len = v_vec.0.hypot(v_vec.1).max(1.0);
                let ux = (u_vec.0 / u_len, u_vec.1 / u_len);
                let vx = (v_vec.0 / v_len, v_vec.1 / v_len);
                let mids = [
                    Point2::new((sc[0].x + sc[1].x) * 0.5, (sc[0].y + sc[1].y) * 0.5),
                    Point2::new((sc[1].x + sc[2].x) * 0.5, (sc[1].y + sc[2].y) * 0.5),
                    Point2::new((sc[2].x + sc[3].x) * 0.5, (sc[2].y + sc[3].y) * 0.5),
                    Point2::new((sc[3].x + sc[0].x) * 0.5, (sc[3].y + sc[0].y) * 0.5),
                ];
                let opp_mid = mids[(edge_idx + 2) % 4];
                let pivot = if mods.alt { center } else { opp_mid };
                let s0 = (mids[edge_idx].x - pivot.x, mids[edge_idx].y - pivot.y);
                let s1 = (pt.x - pivot.x, pt.y - pivot.y);
                let (sx, sy) = match edge_idx {
                    0 | 2 => {
                        let old_v = s0.0 * vx.0 + s0.1 * vx.1;
                        let new_v = s1.0 * vx.0 + s1.1 * vx.1;
                        let f = if old_v.abs() > 1e-3 {
                            (new_v / old_v).clamp(-20.0, 20.0)
                        } else {
                            1.0
                        };
                        (1.0, if f.abs() < 0.02 { 0.02 } else { f })
                    }
                    _ => {
                        let old_u = s0.0 * ux.0 + s0.1 * ux.1;
                        let new_u = s1.0 * ux.0 + s1.1 * ux.1;
                        let f = if old_u.abs() > 1e-3 {
                            (new_u / old_u).clamp(-20.0, 20.0)
                        } else {
                            1.0
                        };
                        (if f.abs() < 0.02 { 0.02 } else { f }, 1.0)
                    }
                };
                for (dst, src) in self.corners.iter_mut().zip(sc.iter()) {
                    let p = (src.x - pivot.x, src.y - pivot.y);
                    let pu = (p.0 * ux.0 + p.1 * ux.1) * sx;
                    let pv = (p.0 * vx.0 + p.1 * vx.1) * sy;
                    *dst = Point2::new(
                        pivot.x + pu * ux.0 + pv * vx.0,
                        pivot.y + pu * ux.1 + pv * vx.1,
                    );
                }
            }
        }
    }

    /// Renders the live projective-warped surface into a document-sized RGBA8 `Surface`
    /// using an exact `3×3` inverse homography with bilinear interpolation.
    pub fn render_preview(&self, doc_w: u32, doc_h: u32) -> Surface {
        let src = if self.orig_surface.depth() == PixelDepth::U8 {
            self.orig_surface.clone()
        } else {
            self.orig_surface
                .converted(PixelDepth::U8, ColorEncoding::SRgb)
        };
        let (sw, sh) = (src.width() as i32, src.height() as i32);
        let sb = src.bytes();

        // Source quad in source-surface coordinates corresponding to `orig_bounds`
        let bx = self.orig_bounds.x - self.orig_offset.0 as f32;
        let by = self.orig_bounds.y - self.orig_offset.1 as f32;
        let bw = self.orig_bounds.w.max(1.0);
        let bh = self.orig_bounds.h.max(1.0);
        let src_quad = [
            (bx as f64, by as f64),
            ((bx + bw) as f64, by as f64),
            ((bx + bw) as f64, (by + bh) as f64),
            (bx as f64, (by + bh) as f64),
        ];
        let dst_quad = [
            (self.corners[0].x as f64, self.corners[0].y as f64),
            (self.corners[1].x as f64, self.corners[1].y as f64),
            (self.corners[2].x as f64, self.corners[2].y as f64),
            (self.corners[3].x as f64, self.corners[3].y as f64),
        ];
        let Some(inv_h) = solve_homography(dst_quad, src_quad) else {
            return src;
        };

        let mut out = vec![0u8; (doc_w as usize) * (doc_h as usize) * 4];
        // Tight screen-space bounding box of transformed quad for fast interactive 60fps updates
        let mut min_x = doc_w as f32;
        let mut min_y = doc_h as f32;
        let mut max_x = 0.0f32;
        let mut max_y = 0.0f32;
        for c in &self.corners {
            min_x = min_x.min(c.x);
            min_y = min_y.min(c.y);
            max_x = max_x.max(c.x);
            max_y = max_y.max(c.y);
        }
        let x0 = (min_x.floor() as i32).clamp(0, doc_w as i32) as u32;
        let y0 = (min_y.floor() as i32).clamp(0, doc_h as i32) as u32;
        let x1 = (max_x.ceil() as i32).clamp(0, doc_w as i32) as u32;
        let y1 = (max_y.ceil() as i32).clamp(0, doc_h as i32) as u32;

        for y in y0..y1 {
            let py = y as f64 + 0.5;
            for x in x0..x1 {
                let px = x as f64 + 0.5;
                let denom = inv_h[6] * px + inv_h[7] * py + inv_h[8];
                if denom.abs() < 1e-9 {
                    continue;
                }
                let sx = (inv_h[0] * px + inv_h[1] * py + inv_h[2]) / denom - 0.5;
                let sy = (inv_h[3] * px + inv_h[4] * py + inv_h[5]) / denom - 0.5;
                if sx < -0.5 || sy < -0.5 || sx >= sw as f64 - 0.5 || sy >= sh as f64 - 0.5 {
                    continue;
                }
                let ix = sx.floor() as i32;
                let iy = sy.floor() as i32;
                let fx = (sx - ix as f64) as f32;
                let fy = (sy - iy as f64) as f32;
                let sample = |xx: i32, yy: i32| -> [f32; 4] {
                    let cx = xx.clamp(0, sw - 1) as u32;
                    let cy = yy.clamp(0, sh - 1) as u32;
                    let o = ((cy * sw as u32 + cx) as usize) * 4;
                    [
                        sb[o] as f32,
                        sb[o + 1] as f32,
                        sb[o + 2] as f32,
                        sb[o + 3] as f32,
                    ]
                };
                let p00 = sample(ix, iy);
                let p10 = sample(ix + 1, iy);
                let p01 = sample(ix, iy + 1);
                let p11 = sample(ix + 1, iy + 1);
                let w00 = (1.0 - fx) * (1.0 - fy);
                let w10 = fx * (1.0 - fy);
                let w01 = (1.0 - fx) * fy;
                let w11 = fx * fy;
                let dp = ((y * doc_w + x) as usize) * 4;
                for ch in 0..4 {
                    out[dp + ch] = (p00[ch] * w00 + p10[ch] * w10 + p01[ch] * w01 + p11[ch] * w11)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
            }
        }
        Surface::from_rgba8(doc_w, doc_h, out).unwrap_or(src)
    }
}

// ============================================================================
// 2. Direct On-Canvas Live Type Editing State
// ============================================================================

#[derive(Debug, Clone)]
pub struct TypeEditState {
    pub tab_idx: usize,
    pub layer_id: LayerId,
    pub cursor_char: usize,
}

// ============================================================================
// 3. Interactive Cubic Bézier Pen & Direct Selection State
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PenDragKind {
    PullNewHandle(usize),
    MoveAnchor(usize),
    MoveHandleIn(usize),
    MoveHandleOut(usize),
    MoveWholePath,
}

#[derive(Debug, Clone, Default)]
pub struct PenPathState {
    pub knots: Vec<BezierKnot>,
    pub closed: bool,
    pub selected_knot: Option<usize>,
    pub drag: Option<PenDragKind>,
    pub drag_prev: Point2,
}

impl PenPathState {
    pub fn flattened_canvas_points(&self) -> Vec<Point2> {
        if self.knots.is_empty() {
            return Vec::new();
        }
        let sp = SubPath::new(self.knots.clone(), self.closed);
        flatten_subpath(&sp, 1.5)
            .into_iter()
            .map(|p| Point2::new(p[0], p[1]))
            .collect()
    }
}

// ============================================================================
// 4. Interactive On-Canvas Liquify & Blur Gallery Gizmo State
// ============================================================================

#[derive(Debug, Clone)]
pub struct LiquifyLiveState {
    pub tab_idx: usize,
    pub layer_id: LayerId,
    pub orig_surface: Surface,
    pub mesh: LiquifyField,
    pub last_pt: Option<Point2>,
}

// ============================================================================
// RussetSession Wave P2 Methods
// ============================================================================

impl RussetSession {
    /// Enters interactive Free Transform (`⌘T`) on the active raster layer with live 8-handle quad.
    pub fn begin_free_transform(&mut self) -> bool {
        if self.free_transform.is_some() {
            return true;
        }
        let tab_idx = self.active_tab;
        let Some(tab) = self.tabs.get(tab_idx) else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let Some(layer) = tab.doc.layer(aid) else {
            return false;
        };
        let Some(surf) = layer.raster_surface().cloned() else {
            self.status_message = "Free Transform requires a raster layer (rasterize first)".into();
            return false;
        };
        let (ox, oy) = (layer.offset_x, layer.offset_y);
        let bounds = tight_alpha_bounds(&surf, ox, oy);
        let corners = [
            Point2::new(bounds.x, bounds.y),
            Point2::new(bounds.x + bounds.w, bounds.y),
            Point2::new(bounds.x + bounds.w, bounds.y + bounds.h),
            Point2::new(bounds.x, bounds.y + bounds.h),
        ];
        self.free_transform = Some(FreeTransformState {
            tab_idx,
            layer_id: aid,
            orig_surface: surf,
            orig_offset: (ox, oy),
            orig_bounds: bounds,
            corners,
            drag_handle: None,
            drag_start_pt: Point2::default(),
            drag_start_corners: corners,
        });
        self.free_transform_active = true;
        self.status_message =
            "Free Transform: drag handles, Cmd+corner to Distort, Enter to commit, Esc to cancel"
                .into();
        true
    }

    pub fn update_free_transform_preview(&mut self) {
        let Some(ft) = self.free_transform.as_ref() else {
            return;
        };
        let Some((dw, dh)) = self
            .tabs
            .get(ft.tab_idx)
            .map(|t| (t.doc.width, t.doc.height))
        else {
            return;
        };
        let rendered = ft.render_preview(dw, dh);
        let (tab_idx, lid) = (ft.tab_idx, ft.layer_id);
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            if let Some(layer) = tab.doc.layer_mut(lid) {
                layer.content = LayerContent::Raster(Arc::new(rendered));
                layer.offset_x = 0;
                layer.offset_y = 0;
                tab.doc.revision += 1;
                tab.dirty = true;
            }
        }
    }

    pub fn commit_free_transform(&mut self) -> bool {
        let Some(ft) = self.free_transform.take() else {
            self.free_transform_active = false;
            return false;
        };
        self.free_transform_active = false;
        if let Some((dw, dh)) = self
            .tabs
            .get(ft.tab_idx)
            .map(|t| (t.doc.width, t.doc.height))
        {
            let rendered = ft.render_preview(dw, dh);
            if let Some(tab) = self.tabs.get_mut(ft.tab_idx) {
                if let Some(layer) = tab.doc.layer_mut(ft.layer_id) {
                    layer.content = LayerContent::Raster(Arc::new(rendered));
                    layer.offset_x = 0;
                    layer.offset_y = 0;
                }
                tab.commit_state("Free Transform");
            }
        }
        self.status_message = "Committed Free Transform".into();
        true
    }

    pub fn cancel_free_transform(&mut self) -> bool {
        let Some(ft) = self.free_transform.take() else {
            self.free_transform_active = false;
            return false;
        };
        self.free_transform_active = false;
        if let Some(tab) = self.tabs.get_mut(ft.tab_idx) {
            if let Some(layer) = tab.doc.layer_mut(ft.layer_id) {
                layer.content = LayerContent::Raster(Arc::new(ft.orig_surface));
                layer.offset_x = ft.orig_offset.0;
                layer.offset_y = ft.orig_offset.1;
                tab.doc.revision += 1;
            }
        }
        self.status_message = "Cancelled Free Transform".into();
        true
    }

    // ── Direct On-Canvas Type Editing ───────────────────────────────────────────────────────────

    pub fn begin_or_focus_type_at(&mut self, tab_idx: usize, pt: Point2) {
        let Some(tab) = self.tabs.get_mut(tab_idx) else {
            return;
        };
        // Check if clicking near an existing live Text layer first
        for layer in tab.doc.layers.iter().rev() {
            if let LayerContent::Text(ref td) = layer.content {
                let dx = (pt.x - td.position[0]).abs();
                let dy = (pt.y - td.position[1]).abs();
                let est_w = (td.text.chars().count().max(4) as f32) * td.font_size_pt * 0.65;
                if dx <= est_w.max(80.0) && dy <= td.font_size_pt * 2.5 {
                    let lid = layer.id;
                    let len = td.text.chars().count();
                    tab.doc.active_layer_id = Some(lid);
                    tab.selected_layers.clear();
                    tab.selected_layers.insert(lid);
                    self.type_edit = Some(TypeEditState {
                        tab_idx,
                        layer_id: lid,
                        cursor_char: len,
                    });
                    self.status_message =
                        "Editing Type layer (type directly, Esc or ⌘Enter to commit)".into();
                    return;
                }
            }
        }
        // Create a brand-new live editable `LayerContent::Text` layer right at `pt`!
        let fg = self.fg_color;
        let col = Pixel::new(
            fg[0] as f32 / 255.0,
            fg[1] as f32 / 255.0,
            fg[2] as f32 / 255.0,
            1.0,
        );
        let mut td = TextLayerData::new(
            "",
            self.type_opts.font_family.clone(),
            self.type_opts.size_pt.max(12.0),
            col,
            [pt.x, pt.y],
        );
        td.bold = self.type_opts.bold;
        td.italic = self.type_opts.italic;
        td.anti_alias = true;
        let new_id = tab.doc.alloc_layer_id();
        let n = tab.doc.layers.len() + 1;
        let layer = Layer::with_id(
            new_id,
            format!("Type {n}"),
            LayerContent::Text(Box::new(td)),
        );
        tab.doc.layers.push(layer);
        tab.doc.active_layer_id = Some(new_id);
        tab.selected_layers.clear();
        tab.selected_layers.insert(new_id);
        tab.doc.revision += 1;
        tab.dirty = true;
        self.type_edit = Some(TypeEditState {
            tab_idx,
            layer_id: new_id,
            cursor_char: 0,
        });
        self.status_message = "Type directly on canvas (Esc or ⌘Enter to commit)".into();
    }

    pub fn type_edit_insert_char(&mut self, ch: char) -> bool {
        let Some(te) = self.type_edit.as_mut() else {
            return false;
        };
        let (tab_idx, lid, cur) = (te.tab_idx, te.layer_id, te.cursor_char);
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            if let Some(layer) = tab.doc.layer_mut(lid) {
                if let LayerContent::Text(ref mut td) = layer.content {
                    let byte_idx = char_to_byte_idx(&td.text, cur);
                    td.text.insert(byte_idx, ch);
                    te.cursor_char = cur + 1;
                    let preview_name: String = td.text.chars().take(24).collect();
                    if !preview_name.trim().is_empty() {
                        layer.name = preview_name;
                    }
                    tab.doc.revision += 1;
                    tab.dirty = true;
                    return true;
                }
            }
        }
        false
    }

    pub fn type_edit_backspace(&mut self) -> bool {
        let Some(te) = self.type_edit.as_mut() else {
            return false;
        };
        if te.cursor_char == 0 {
            return true;
        }
        let (tab_idx, lid, cur) = (te.tab_idx, te.layer_id, te.cursor_char);
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            if let Some(layer) = tab.doc.layer_mut(lid) {
                if let LayerContent::Text(ref mut td) = layer.content {
                    let b0 = char_to_byte_idx(&td.text, cur - 1);
                    let b1 = char_to_byte_idx(&td.text, cur);
                    td.text.replace_range(b0..b1, "");
                    te.cursor_char = cur - 1;
                    tab.doc.revision += 1;
                    tab.dirty = true;
                    return true;
                }
            }
        }
        false
    }

    pub fn type_edit_move_cursor(&mut self, delta: isize) -> bool {
        let Some(te) = self.type_edit.as_mut() else {
            return false;
        };
        if let Some(tab) = self.tabs.get(te.tab_idx) {
            if let Some(LayerContent::Text(ref td)) = tab.doc.layer(te.layer_id).map(|l| &l.content)
            {
                let max_c = td.text.chars().count() as isize;
                te.cursor_char = (te.cursor_char as isize + delta).clamp(0, max_c) as usize;
                return true;
            }
        }
        false
    }

    pub fn commit_type_edit(&mut self) -> bool {
        let Some(te) = self.type_edit.take() else {
            return false;
        };
        if let Some(tab) = self.tabs.get_mut(te.tab_idx) {
            let is_empty = tab
                .doc
                .layer(te.layer_id)
                .and_then(|l| match &l.content {
                    LayerContent::Text(td) => Some(td.text.trim().is_empty()),
                    _ => None,
                })
                .unwrap_or(false);
            if is_empty && tab.doc.layers.len() > 1 {
                tab.doc.layers.retain(|l| l.id != te.layer_id);
                tab.doc.active_layer_id = tab.doc.layers.last().map(|l| l.id);
            } else {
                tab.commit_state("Edit Type Layer");
            }
        }
        self.status_message = "Committed Type layer".into();
        true
    }

    // ── Interactive Cubic Bézier Pen & Direct Selection ─────────────────────────────────────────

    pub fn pen_pointer_down(
        &mut self,
        tab_idx: usize,
        pt: Point2,
        is_direct_sel: bool,
        is_path_sel: bool,
    ) {
        let zoom = self.tabs.get(tab_idx).map(|t| t.zoom).unwrap_or(1.0);
        let tol = (9.0 / zoom.max(0.05)).max(4.0);

        if is_direct_sel || is_path_sel {
            if is_path_sel && !self.pen_path.knots.is_empty() {
                self.pen_path.drag = Some(PenDragKind::MoveWholePath);
                self.pen_path.drag_prev = pt;
                return;
            }
            // Hit test handles first, then anchors
            for (i, k) in self.pen_path.knots.iter().enumerate() {
                let hi = Point2::new(k.handle_in[0], k.handle_in[1]);
                let ho = Point2::new(k.handle_out[0], k.handle_out[1]);
                let an = Point2::new(k.anchor[0], k.anchor[1]);
                if pt.distance(hi) <= tol && hi.distance(an) > 1.5 {
                    self.pen_path.selected_knot = Some(i);
                    self.pen_path.drag = Some(PenDragKind::MoveHandleIn(i));
                    self.pen_path.drag_prev = pt;
                    return;
                }
                if pt.distance(ho) <= tol && ho.distance(an) > 1.5 {
                    self.pen_path.selected_knot = Some(i);
                    self.pen_path.drag = Some(PenDragKind::MoveHandleOut(i));
                    self.pen_path.drag_prev = pt;
                    return;
                }
                if pt.distance(an) <= tol {
                    self.pen_path.selected_knot = Some(i);
                    self.pen_path.drag = Some(PenDragKind::MoveAnchor(i));
                    self.pen_path.drag_prev = pt;
                    return;
                }
            }
            return;
        }

        // Pen tool: closing loop near knot 0
        if self.pen_path.knots.len() >= 3 && !self.pen_path.closed {
            let first = Point2::new(
                self.pen_path.knots[0].anchor[0],
                self.pen_path.knots[0].anchor[1],
            );
            if pt.distance(first) <= tol {
                self.pen_path.closed = true;
                self.pen_path.selected_knot = Some(0);
                self.pen_path.drag = Some(PenDragKind::PullNewHandle(0));
                self.pen_path.drag_prev = pt;
                self.status_message =
                    "Closed Bézier path (Enter -> Shape, ⌘Enter -> Selection)".into();
                return;
            }
        }
        let idx = self.pen_path.knots.len();
        self.pen_path.knots.push(BezierKnot::corner(pt.x, pt.y));
        self.pen_path.selected_knot = Some(idx);
        self.pen_path.drag = Some(PenDragKind::PullNewHandle(idx));
        self.pen_path.drag_prev = pt;
        self.status_message = format!(
            "Pen Path: {} anchor(s) (drag for smooth Bézier handles, Enter -> Shape, ⌘Enter -> Selection)",
            self.pen_path.knots.len()
        );
    }

    pub fn pen_pointer_drag(&mut self, pt: Point2, mods: Modifiers) {
        let Some(drag) = self.pen_path.drag else {
            return;
        };
        let dx = pt.x - self.pen_path.drag_prev.x;
        let dy = pt.y - self.pen_path.drag_prev.y;
        self.pen_path.drag_prev = pt;
        match drag {
            PenDragKind::PullNewHandle(i) => {
                if let Some(k) = self.pen_path.knots.get_mut(i) {
                    k.handle_out = [pt.x, pt.y];
                    if !mods.alt {
                        k.handle_in = [2.0 * k.anchor[0] - pt.x, 2.0 * k.anchor[1] - pt.y];
                    }
                }
            }
            PenDragKind::MoveAnchor(i) => {
                if let Some(k) = self.pen_path.knots.get_mut(i) {
                    k.anchor[0] += dx;
                    k.anchor[1] += dy;
                    k.handle_in[0] += dx;
                    k.handle_in[1] += dy;
                    k.handle_out[0] += dx;
                    k.handle_out[1] += dy;
                }
            }
            PenDragKind::MoveHandleIn(i) => {
                if let Some(k) = self.pen_path.knots.get_mut(i) {
                    k.handle_in = [pt.x, pt.y];
                    if !mods.alt {
                        k.handle_out = [2.0 * k.anchor[0] - pt.x, 2.0 * k.anchor[1] - pt.y];
                    }
                }
            }
            PenDragKind::MoveHandleOut(i) => {
                if let Some(k) = self.pen_path.knots.get_mut(i) {
                    k.handle_out = [pt.x, pt.y];
                    if !mods.alt {
                        k.handle_in = [2.0 * k.anchor[0] - pt.x, 2.0 * k.anchor[1] - pt.y];
                    }
                }
            }
            PenDragKind::MoveWholePath => {
                for k in &mut self.pen_path.knots {
                    k.anchor[0] += dx;
                    k.anchor[1] += dy;
                    k.handle_in[0] += dx;
                    k.handle_in[1] += dy;
                    k.handle_out[0] += dx;
                    k.handle_out[1] += dy;
                }
            }
        }
    }

    pub fn pen_pointer_up(&mut self) {
        self.pen_path.drag = None;
    }

    /// Commits the live cubic Bézier path either as a live `LayerContent::VectorShape` (`to_selection == false`)
    /// or as a crisp Selection Mask (`to_selection == true`, Photoshop `⌘Enter`).
    pub fn commit_pen_path(&mut self, to_selection: bool) -> bool {
        if self.pen_path.knots.len() < 2 {
            return false;
        }
        let pts = self.pen_path.flattened_canvas_points();
        let knots = std::mem::take(&mut self.pen_path.knots);
        let closed = self.pen_path.closed || knots.len() >= 3;
        self.pen_path.closed = false;
        self.pen_path.selected_knot = None;
        self.pen_path.drag = None;

        if to_selection {
            if let Some((w, h)) = self.active_tab_ref().map(|t| (t.doc.width, t.doc.height)) {
                let mask = crate::overlays::rasterize_polygon_mask(w, h, &pts);
                self.combine_selection(mask, SelectionCombineMode::New);
                self.status_message = "Converted Bézier path to Selection".into();
                return true;
            }
            return false;
        }

        let fg = self.fg_color;
        let fill = VectorFill::Solid(Pixel::new(
            fg[0] as f32 / 255.0,
            fg[1] as f32 / 255.0,
            fg[2] as f32 / 255.0,
            1.0,
        ));
        let mut sp = SubPath::new(knots, closed);
        sp.op = PathBooleanOp::Combine;
        let shape = VectorShapeData {
            path: VectorPath { subpaths: vec![sp] },
            fill,
            stroke: None,
            anti_alias: true,
        };
        if let Some(tab) = self.active_tab_mut() {
            let id = tab.doc.alloc_layer_id();
            let n = tab.doc.layers.len() + 1;
            let layer = Layer::with_id(
                id,
                format!("Shape {n}"),
                LayerContent::VectorShape(Box::new(shape)),
            );
            tab.doc.layers.push(layer);
            tab.doc.active_layer_id = Some(id);
            tab.selected_layers.clear();
            tab.selected_layers.insert(id);
            tab.commit_state("Create Vector Shape from Pen Path");
            self.status_message = format!("Created live Vector Shape {n} from Bézier path");
            return true;
        }
        false
    }

    // ── Interactive On-Canvas Liquify & Blur Gallery Gizmos ─────────────────────────────────────

    pub fn handle_active_dialog_canvas_drag(
        &mut self,
        tab_idx: usize,
        pt: Point2,
        is_down: bool,
    ) -> bool {
        let Some(kind) = self.active_dialog.as_ref().map(|d| d.spec.kind) else {
            return false;
        };
        match kind {
            DialogKind::Liquify => {
                if is_down || self.liquify_live.is_none() {
                    if self.liquify_live.is_none() {
                        if let Some(tab) = self.tabs.get(tab_idx) {
                            if let Some(aid) = tab.doc.active_layer_id {
                                if let Some(orig) =
                                    tab.doc.layer(aid).and_then(|l| l.raster_surface())
                                {
                                    let mesh = LiquifyField::new(
                                        orig.width() as usize,
                                        orig.height() as usize,
                                        4.0,
                                    );
                                    self.liquify_live = Some(LiquifyLiveState {
                                        tab_idx,
                                        layer_id: aid,
                                        orig_surface: orig.clone(),
                                        mesh,
                                        last_pt: Some(pt),
                                    });
                                }
                            }
                        }
                    } else if let Some(lq) = self.liquify_live.as_mut() {
                        lq.last_pt = Some(pt);
                    }
                }
                let (mode_idx, radius, pressure, density, rate) = self
                    .active_dialog
                    .as_ref()
                    .map(|d| {
                        (
                            d.choice("mode", 0),
                            d.float("brush_size", 120.0) * 0.5,
                            (d.float("pressure", 60.0) / 100.0).clamp(0.05, 1.0),
                            d.float("density", 65.0).clamp(1.0, 100.0),
                            d.float("rate", 80.0).clamp(1.0, 100.0),
                        )
                    })
                    .unwrap_or((0, 60.0, 0.6, 65.0, 80.0));
                let tool = match mode_idx {
                    1 => LiquifyTool::TwirlCw,
                    2 => LiquifyTool::Pucker,
                    3 => LiquifyTool::Bloat,
                    4 => LiquifyTool::PushLeft,
                    5 => LiquifyTool::Reconstruct,
                    _ => LiquifyTool::ForwardWarp,
                };
                if let Some(lq) = self.liquify_live.as_mut() {
                    let prev = lq.last_pt.unwrap_or(pt);
                    let stroke = LiquifyStroke {
                        tool,
                        size: (radius * 2.0).max(16.0),
                        density,
                        pressure: (pressure * 100.0).clamp(5.0, 100.0),
                        rate,
                        amount: None,
                        points: vec![
                            [prev.x as f64, prev.y as f64, 1.0],
                            [pt.x as f64, pt.y as f64, 1.0],
                        ],
                    };
                    lq.mesh.apply_stroke(&stroke);
                    lq.last_pt = Some(pt);
                    let warped = lq.mesh.render(&lq.orig_surface);
                    let (tidx, lid) = (lq.tab_idx, lq.layer_id);
                    if let Some(tab) = self.tabs.get_mut(tidx) {
                        if let Some(layer) = tab.doc.layer_mut(lid) {
                            layer.content = LayerContent::Raster(Arc::new(warped));
                            tab.doc.revision += 1;
                        }
                    }
                    return true;
                }
                false
            }
            DialogKind::FieldBlur | DialogKind::IrisBlur | DialogKind::TiltShiftBlur => {
                if let Some((dw, dh)) = self
                    .tabs
                    .get(tab_idx)
                    .map(|t| (t.doc.width.max(1) as f64, t.doc.height.max(1) as f64))
                {
                    let nx = ((pt.x as f64) / dw).clamp(0.0, 1.0);
                    let ny = ((pt.y as f64) / dh).clamp(0.0, 1.0);
                    self.blur_gallery_pin = (nx as f32, ny as f32);
                    if let Some(dlg) = self.active_dialog.as_mut() {
                        dlg.values.insert(
                            "center_x".into(),
                            crate::dialog_spec::ControlValue::Float(nx * 100.0),
                        );
                        dlg.values.insert(
                            "center_y".into(),
                            crate::dialog_spec::ControlValue::Float(ny * 100.0),
                        );
                    }
                    self.status_message = format!(
                        "Blur Gallery focal pin moved to ({:.0}%, {:.0}%)",
                        nx * 100.0,
                        ny * 100.0
                    );
                    return true;
                }
                false
            }
            _ => false,
        }
    }
}

// ── Math Helpers ────────────────────────────────────────────────────────────────────────────────

fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

fn tight_alpha_bounds(surf: &Surface, ox: i32, oy: i32) -> Rect2 {
    let (w, h) = (surf.width(), surf.height());
    if surf.depth() == PixelDepth::U8 {
        let b = surf.bytes();
        let mut min_x = w;
        let mut min_y = h;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        for y in 0..h {
            for x in 0..w {
                if b[((y * w + x) as usize) * 4 + 3] > 0 {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        if min_x <= max_x && min_y <= max_y {
            return Rect2::new(
                (ox + min_x as i32) as f32,
                (oy + min_y as i32) as f32,
                (max_x - min_x + 1) as f32,
                (max_y - min_y + 1) as f32,
            );
        }
    }
    Rect2::new(ox as f32, oy as f32, w.max(1) as f32, h.max(1) as f32)
}

fn point_in_quad(pt: Point2, q: &[Point2; 4]) -> bool {
    let mut pos = 0;
    let mut neg = 0;
    for i in 0..4 {
        let a = q[i];
        let b = q[(i + 1) % 4];
        let cross = (b.x - a.x) * (pt.y - a.y) - (b.y - a.y) * (pt.x - a.x);
        if cross > 0.0 {
            pos += 1;
        } else if cross < 0.0 {
            neg += 1;
        }
    }
    pos == 0 || neg == 0
}

/// Solves exact `3×3` projective homography `H` mapping `src[0..4]` -> `dst[0..4]` via Gaussian elimination.
fn solve_homography(src: [(f64, f64); 4], dst: [(f64, f64); 4]) -> Option<[f64; 9]> {
    let mut a = [[0.0f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = src[i];
        let (u, v) = dst[i];
        let r0 = i * 2;
        a[r0] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[r0 + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    // Partial-pivot Gaussian elimination on 8x9 augmented matrix
    for col in 0..8 {
        let mut pivot = col;
        let mut best = a[col][col].abs();
        for (r, row) in a.iter().enumerate().skip(col + 1) {
            if row[col].abs() > best {
                best = row[col].abs();
                pivot = r;
            }
        }
        if best < 1e-12 {
            return None;
        }
        a.swap(col, pivot);
        let div = a[col][col];
        for cell in a[col].iter_mut().skip(col) {
            *cell /= div;
        }
        let pivot_row = a[col];
        for (r, row) in a.iter_mut().enumerate() {
            if r == col {
                continue;
            }
            let f = row[col];
            if f.abs() < 1e-15 {
                continue;
            }
            for (cell, &pcell) in row.iter_mut().zip(pivot_row.iter()).skip(col) {
                *cell -= f * pcell;
            }
        }
    }
    Some([
        a[0][8], a[1][8], a[2][8], a[3][8], a[4][8], a[5][8], a[6][8], a[7][8], 1.0,
    ])
}
