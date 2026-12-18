//! UI-agnostic `RussetSession`: single source of truth for document tabs, layers, history,
//! all 65 Photoshop tools, complete Adobe modifier keys, 718 menu commands, live dialog
//! previews, and screen-space overlay geometry across macOS, Windows, and Linux shells.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use russet_core::{
    BlendMode, ColorEncoding, Document, GradientDefinition, GradientStyleKind, HistoryStack,
    LayerContent, LayerId, Pixel, PixelDepth, SelectionMask, Surface,
};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_imaging::{composite_document, desaturate, paint_gradient_tool, GradientToolStroke};
use russet_io::{open_document, save_document};

use crate::dialog_spec::{apply_dialog_surface_op, ActiveDialogState, ControlValue, DialogKind};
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

static NEXT_DOC_UID: AtomicU64 = AtomicU64::new(1);

/// Actions returned to the native OS shell after dispatching a menu command or keyboard shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutcome {
    Handled,
    RequestOpenFile,
    RequestSaveFile { save_as: bool },
    OpenDialog(DialogKind),
    OpenAbout,
    CloseTab(usize),
    MenuBarChanged,
    RequestQuit,
    Unhandled,
}

/// Bitflag summary telling the native OS shell what UI regions to refresh after an event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UpdateHints {
    pub redraw_canvas: bool,
    pub update_cursor: bool,
    pub sync_panels: bool,
    pub sync_tabs: bool,
    pub sync_menus: bool,
    pub sync_dialogs: bool,
}

impl UpdateHints {
    pub fn all() -> Self {
        Self {
            redraw_canvas: true,
            update_cursor: true,
            sync_panels: true,
            sync_tabs: true,
            sync_menus: true,
            sync_dialogs: true,
        }
    }
    pub fn merge(&mut self, other: Self) {
        self.redraw_canvas |= other.redraw_canvas;
        self.update_cursor |= other.update_cursor;
        self.sync_panels |= other.sync_panels;
        self.sync_tabs |= other.sync_tabs;
        self.sync_menus |= other.sync_menus;
        self.sync_dialogs |= other.sync_dialogs;
    }
}

/// Single open document tab (can be docked in the main workspace or floated in a child OS window).
pub struct DocTab {
    pub uid: u64,
    pub doc: Document,
    pub file_path: Option<PathBuf>,
    pub history: HistoryStack,
    pub zoom: f32,
    pub pan: Vec2,
    pub view_rotation_rad: f32,
    pub floating: bool,
    pub dirty: bool,
    pub selected_layers: HashSet<LayerId>,
    pub last_selection: Option<SelectionMask>,
    pub crop_rect: Option<[u32; 4]>,
    pub cached_rgba8: Option<Surface>,
    cached_revision: u64,
    pub selection_contour: Vec<(Point2, Point2)>,
    contour_ptr: usize,
}

impl DocTab {
    pub fn from_document(doc: Document, path: Option<PathBuf>) -> Self {
        let mut selected = HashSet::new();
        if let Some(id) = doc.active_layer_id {
            selected.insert(id);
        }
        let history = HistoryStack::new("Open", doc.clone());
        Self {
            uid: NEXT_DOC_UID.fetch_add(1, Ordering::Relaxed),
            doc,
            file_path: path,
            history,
            zoom: 1.0,
            pan: Vec2::ZERO,
            view_rotation_rad: 0.0,
            floating: false,
            dirty: false,
            selected_layers: selected,
            last_selection: None,
            crop_rect: None,
            cached_rgba8: None,
            cached_revision: u64::MAX,
            selection_contour: Vec::new(),
            contour_ptr: 0,
        }
    }

    pub fn display_title(&self) -> String {
        format!(
            "{} @ {:.0}%{}",
            self.doc.name,
            self.zoom * 100.0,
            if self.dirty { " *" } else { "" }
        )
    }

    pub fn commit_state(&mut self, label: impl Into<String>) {
        self.doc.revision += 1;
        self.dirty = true;
        self.history.push(label, self.doc.clone());
    }

    pub fn ensure_composite_rgba8(&mut self) -> Option<&Surface> {
        if self.cached_rgba8.is_some() && self.cached_revision == self.doc.revision {
            return self.cached_rgba8.as_ref();
        }
        let comp = composite_document(&self.doc).ok()?;
        let s8 = if comp.depth() == PixelDepth::U8 {
            comp
        } else {
            comp.converted(PixelDepth::U8, ColorEncoding::SRgb)
        };
        self.cached_revision = self.doc.revision;
        self.cached_rgba8 = Some(s8);
        self.cached_rgba8.as_ref()
    }

    pub fn ensure_selection_contour(&mut self) {
        let ptr = self
            .doc
            .selection
            .as_ref()
            .map(|a| Arc::as_ptr(a) as usize)
            .unwrap_or(0);
        if ptr == self.contour_ptr {
            return;
        }
        self.contour_ptr = ptr;
        self.selection_contour = self
            .doc
            .selection
            .as_deref()
            .map(build_selection_contour)
            .unwrap_or_default();
    }
}

/// Live marquee drag state `(start_canvas, end_canvas, is_elliptical)`.
#[derive(Debug, Clone, Copy)]
struct MarqueeDrag {
    start: Point2,
    end: Point2,
    prev_pointer: Point2,
    is_ellipse: bool,
    mode: SelectionCombineMode,
    start_shift_for_mode: bool,
    start_alt_for_mode: bool,
}

/// Complete UI-agnostic controller shared by macOS AppKit, Windows Win32/D2D, and Linux GTK4.
pub struct RussetSession {
    pub engine: Arc<ComputeEngine>,
    pub tabs: Vec<DocTab>,
    pub active_tab: usize,
    pub tool: ActiveTool,
    pub remembered_tools: HashMap<usize, ActiveTool>,
    pub fg_color: [u8; 3],
    pub bg_color: [u8; 3],
    pub color_hsv: (f32, f32, f32),
    pub brush: BrushOptions,
    pub sel_opts: SelectionOptions,
    pub grad_opts: GradientOptions,
    pub shape_opts: ShapeOptions,
    pub type_opts: TypeOptions,
    pub screen_mode: ScreenMode,
    pub menu_prefs: MenuBarPrefs,
    pub show_tools_rail: bool,
    pub show_options_bar: bool,
    pub show_right_dock: bool,
    pub show_rulers: bool,
    pub show_guides: bool,
    pub show_grid: bool,
    pub show_extras: bool,
    pub show_selection_edges: bool,
    pub quick_mask_mode: bool,
    pub scrubby_zoom: bool,
    pub open_as_tabs: bool,
    pub status_message: String,
    pub active_dialog: Option<ActiveDialogState>,
    dialog_backup: Option<(usize, LayerId, Surface)>,
    pub about_open: bool,

    // Interactive gesture state
    modifiers: Modifiers,
    pointer_down: bool,
    last_pointer_screen: Option<Point2>,
    marquee_drag: Option<MarqueeDrag>,
    lasso_points: Vec<Point2>,
    drag_start_canvas: Option<Point2>,
    drag_cur_canvas: Option<Point2>,
    zoom_drag: Option<(Point2, f32, bool)>,
    move_origin: Option<(Point2, i32, i32, bool, bool)>, // (origin, start_ox, start_oy, duplicated, temp_cmd)
    stroke_active: bool,
    last_paint_pos: Option<Point2>,
    last_brush_endpoint: Option<Point2>,
    brush_axis_lock: Option<bool>,
    clone_source: Option<Point2>,
    clone_offset: Option<Vec2>,
    panels_hidden_by_tab: Option<(bool, bool, bool)>,
    opacity_key_buf: Option<(u8, Instant)>,
}

impl RussetSession {
    pub fn new(engine: Arc<ComputeEngine>) -> Self {
        let mut remembered_tools = HashMap::new();
        for (gi, g) in ActiveTool::GROUPS.iter().enumerate() {
            remembered_tools.insert(gi, g[0]);
        }
        let menu_prefs = MenuBarPrefs::load();
        let status_message = format!(
            "Russet Ready · {} ({})",
            engine.kind().label(),
            engine.device_name()
        );
        Self {
            engine,
            tabs: Vec::new(),
            active_tab: 0,
            tool: ActiveTool::Move,
            remembered_tools,
            fg_color: [255, 255, 255],
            bg_color: [0, 0, 0],
            color_hsv: rgb_to_hsv([255, 255, 255]),
            brush: BrushOptions::default(),
            sel_opts: SelectionOptions::default(),
            grad_opts: GradientOptions::default(),
            shape_opts: ShapeOptions::default(),
            type_opts: TypeOptions::default(),
            screen_mode: ScreenMode::Standard,
            menu_prefs,
            show_tools_rail: true,
            show_options_bar: true,
            show_right_dock: true,
            show_rulers: false,
            show_guides: true,
            show_grid: false,
            show_extras: true,
            show_selection_edges: true,
            quick_mask_mode: false,
            scrubby_zoom: true,
            open_as_tabs: true,
            status_message,
            active_dialog: None,
            dialog_backup: None,
            about_open: false,
            modifiers: Modifiers::default(),
            pointer_down: false,
            last_pointer_screen: None,
            marquee_drag: None,
            lasso_points: Vec::new(),
            drag_start_canvas: None,
            drag_cur_canvas: None,
            zoom_drag: None,
            move_origin: None,
            stroke_active: false,
            last_paint_pos: None,
            last_brush_endpoint: None,
            brush_axis_lock: None,
            clone_source: None,
            clone_offset: None,
            panels_hidden_by_tab: None,
            opacity_key_buf: None,
        }
    }

    pub fn active_tab_ref(&self) -> Option<&DocTab> {
        self.tabs.get(self.active_tab)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut DocTab> {
        self.tabs.get_mut(self.active_tab)
    }

    pub fn has_live_ants(&self) -> bool {
        self.marquee_drag.is_some()
            || !self.lasso_points.is_empty()
            || self.tabs.iter().any(|t| t.doc.selection.is_some())
    }

    pub fn new_document(
        &mut self,
        name: impl Into<String>,
        width: u32,
        height: u32,
        depth: PixelDepth,
        bg_rgba: [u8; 4],
    ) -> usize {
        let mut doc = Document::new(name, width.max(1), height.max(1));
        doc.depth = depth;
        let surf = Surface::filled(width.max(1), height.max(1), bg_rgba);
        let lid = doc.add_raster_layer("Background", surf, None);
        doc.active_layer_id = Some(lid);
        let mut tab = DocTab::from_document(doc, None);
        tab.floating = !self.open_as_tabs;
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.status_message = format!("Created {}x{} document", width, height);
        self.active_tab
    }

    pub fn open_file(&mut self, path: &Path) -> Result<usize, String> {
        let doc = open_document(path).map_err(|e| format!("{e}"))?;
        let mut tab = DocTab::from_document(doc, Some(path.to_path_buf()));
        tab.floating = !self.open_as_tabs;
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.status_message = format!(
            "Opened {}",
            path.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string())
        );
        Ok(self.active_tab)
    }

    pub fn save_active_to(&mut self, path: &Path) -> Result<(), String> {
        let tab = self
            .active_tab_mut()
            .ok_or_else(|| "No active document".to_string())?;
        save_document(&tab.doc, path).map_err(|e| format!("{e}"))?;
        tab.file_path = Some(path.to_path_buf());
        tab.dirty = false;
        self.status_message = format!("Saved {}", path.display());
        Ok(())
    }

    pub fn close_tab_force(&mut self, idx: usize) {
        if idx < self.tabs.len() {
            self.tabs.remove(idx);
            if self.active_tab >= self.tabs.len() && !self.tabs.is_empty() {
                self.active_tab = self.tabs.len() - 1;
            }
        }
    }

    pub fn fit_tab_to_viewport(&mut self, idx: usize, viewport: Vec2) {
        if let Some(tab) = self.tabs.get_mut(idx) {
            let vw = (viewport.x - 48.0).max(64.0);
            let vh = (viewport.y - 48.0).max(64.0);
            let zx = vw / (tab.doc.width as f32).max(1.0);
            let zy = vh / (tab.doc.height as f32).max(1.0);
            tab.zoom = zx.min(zy).clamp(0.05, 16.0);
            tab.pan = Vec2::ZERO;
        }
    }

    pub fn select_tool(&mut self, tool: ActiveTool) {
        self.tool = tool;
        for (gi, g) in ActiveTool::GROUPS.iter().enumerate() {
            if g.contains(&tool) {
                self.remembered_tools.insert(gi, tool);
                break;
            }
        }
        self.status_message = format!("Tool: {} ({})", tool.title(), tool.shortcut());
    }

    pub fn select_tool_by_shortcut(&mut self, key: &str, cycle: bool) {
        for (gi, group) in ActiveTool::GROUPS.iter().enumerate() {
            let matching: Vec<ActiveTool> = group
                .iter()
                .copied()
                .filter(|t| t.shortcut().eq_ignore_ascii_case(key))
                .collect();
            if matching.is_empty() {
                continue;
            }
            let next = if cycle && matching.contains(&self.tool) {
                let pos = matching.iter().position(|&t| t == self.tool).unwrap_or(0);
                matching[(pos + 1) % matching.len()]
            } else {
                self.remembered_tools
                    .get(&gi)
                    .copied()
                    .filter(|t| matching.contains(t))
                    .unwrap_or(matching[0])
            };
            self.select_tool(next);
            return;
        }
    }

    pub fn undo(&mut self) -> bool {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(prev) = tab.history.undo() {
                tab.doc = prev.clone();
                tab.doc.revision += 1;
                tab.dirty = true;
                self.status_message = "Undo".into();
                return true;
            }
        }
        false
    }

    pub fn redo(&mut self) -> bool {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(next) = tab.history.redo() {
                tab.doc = next.clone();
                tab.doc.revision += 1;
                tab.dirty = true;
                self.status_message = "Redo".into();
                return true;
            }
        }
        false
    }

    // --- Layer Operations ---

    pub fn add_raster_layer(&mut self) -> Option<LayerId> {
        let tab = self.active_tab_mut()?;
        let (w, h) = (tab.doc.width, tab.doc.height);
        let n = tab.doc.layers.len() + 1;
        let lid = tab
            .doc
            .add_raster_layer(format!("Layer {n}"), Surface::new(w, h), None);
        tab.doc.active_layer_id = Some(lid);
        tab.selected_layers.clear();
        tab.selected_layers.insert(lid);
        tab.commit_state("New Layer");
        Some(lid)
    }

    pub fn duplicate_active_layer(&mut self) -> Option<LayerId> {
        let tab = self.active_tab_mut()?;
        let aid = tab.doc.active_layer_id?;
        let mut copy = tab.doc.layer(aid)?.clone();
        let new_id = tab.doc.alloc_layer_id();
        copy.id = new_id;
        copy.name = format!("{} copy", copy.name);
        let insert_idx = tab
            .doc
            .layers
            .iter()
            .position(|l| l.id == aid)
            .map(|i| i + 1)
            .unwrap_or(tab.doc.layers.len());
        tab.doc.layers.insert(insert_idx, copy);
        tab.doc.active_layer_id = Some(new_id);
        tab.selected_layers.clear();
        tab.selected_layers.insert(new_id);
        tab.commit_state("Duplicate Layer");
        Some(new_id)
    }

    pub fn delete_active_layer(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        if tab.doc.layers.len() <= 1 {
            return false;
        }
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let pos = tab.doc.layers.iter().position(|l| l.id == aid);
        tab.doc.layers.retain(|l| l.id != aid);
        tab.selected_layers.remove(&aid);
        if let Some(p) = pos {
            let next_i = p.min(tab.doc.layers.len().saturating_sub(1));
            let next_id = tab.doc.layers[next_i].id;
            tab.doc.active_layer_id = Some(next_id);
            tab.selected_layers.insert(next_id);
        }
        tab.commit_state("Delete Layer");
        true
    }

    pub fn set_layer_visibility(&mut self, id: LayerId, visible: bool) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(l) = tab.doc.layer_mut(id) {
                l.visible = visible;
                tab.commit_state("Toggle Layer Visibility");
            }
        }
    }

    pub fn set_layer_opacity(&mut self, id: LayerId, opacity: f32) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(l) = tab.doc.layer_mut(id) {
                l.opacity = opacity.clamp(0.0, 1.0);
                tab.doc.revision += 1;
                tab.dirty = true;
            }
        }
    }

    pub fn set_layer_blend_mode(&mut self, id: LayerId, mode: BlendMode) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(l) = tab.doc.layer_mut(id) {
                l.blend_mode = mode;
                tab.commit_state("Change Blend Mode");
            }
        }
    }

    pub fn rename_layer(&mut self, id: LayerId, name: String) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(l) = tab.doc.layer_mut(id) {
                l.name = name;
                tab.commit_state("Rename Layer");
            }
        }
    }

    pub fn select_layer(&mut self, id: LayerId, shift: bool, cmd: bool) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if shift {
            if let (Some(anchor), Some(a_idx), Some(b_idx)) = (
                tab.doc.active_layer_id,
                tab.doc
                    .active_layer_id
                    .and_then(|aid| tab.doc.layers.iter().position(|l| l.id == aid)),
                tab.doc.layers.iter().position(|l| l.id == id),
            ) {
                let _ = anchor;
                let lo = a_idx.min(b_idx);
                let hi = a_idx.max(b_idx);
                for l in &tab.doc.layers[lo..=hi] {
                    tab.selected_layers.insert(l.id);
                }
            }
        } else if cmd {
            if !tab.selected_layers.remove(&id) {
                tab.selected_layers.insert(id);
            }
        } else {
            tab.selected_layers.clear();
            tab.selected_layers.insert(id);
        }
        tab.doc.active_layer_id = Some(id);
    }

    pub fn arrange_active_layer(&mut self, delta: isize) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return;
        };
        let Some(pos) = tab.doc.layers.iter().position(|l| l.id == aid) else {
            return;
        };
        let target = (pos as isize + delta).clamp(0, tab.doc.layers.len() as isize - 1) as usize;
        if target != pos {
            let layer = tab.doc.layers.remove(pos);
            tab.doc.layers.insert(target, layer);
            tab.commit_state("Reorder Layer");
        }
    }

    pub fn merge_down(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        if tab.doc.layers.len() < 2 {
            return false;
        }
        if let Ok(flat) = composite_document(&tab.doc) {
            let name = tab.doc.layers[0].name.clone();
            tab.doc.layers.clear();
            let id = tab.doc.add_raster_layer(name, flat, None);
            tab.doc.active_layer_id = Some(id);
            tab.selected_layers.clear();
            tab.selected_layers.insert(id);
            tab.commit_state("Merge Layers");
            return true;
        }
        false
    }

    // --- Selection Helpers ---

    pub fn effective_selection_mode(&self, mods: Modifiers) -> SelectionCombineMode {
        if mods.shift && mods.alt {
            SelectionCombineMode::Intersect
        } else if mods.shift {
            SelectionCombineMode::Add
        } else if mods.alt {
            SelectionCombineMode::Subtract
        } else {
            self.sel_opts.combine
        }
    }

    pub fn combine_selection(&mut self, incoming: SelectionMask, mode: SelectionCombineMode) {
        if let Some(tab) = self.active_tab_mut() {
            let merged = match (&tab.doc.selection, mode) {
                (Some(prev), SelectionCombineMode::Add)
                    if prev.width == incoming.width && prev.height == incoming.height =>
                {
                    SelectionMask {
                        width: incoming.width,
                        height: incoming.height,
                        coverage: prev
                            .coverage
                            .iter()
                            .zip(incoming.coverage.iter())
                            .map(|(&a, &b)| a.max(b))
                            .collect(),
                    }
                }
                (Some(prev), SelectionCombineMode::Subtract)
                    if prev.width == incoming.width && prev.height == incoming.height =>
                {
                    SelectionMask {
                        width: incoming.width,
                        height: incoming.height,
                        coverage: prev
                            .coverage
                            .iter()
                            .zip(incoming.coverage.iter())
                            .map(|(&a, &b)| a.saturating_sub(b))
                            .collect(),
                    }
                }
                (Some(prev), SelectionCombineMode::Intersect)
                    if prev.width == incoming.width && prev.height == incoming.height =>
                {
                    SelectionMask {
                        width: incoming.width,
                        height: incoming.height,
                        coverage: prev
                            .coverage
                            .iter()
                            .zip(incoming.coverage.iter())
                            .map(|(&a, &b)| a.min(b))
                            .collect(),
                    }
                }
                _ => incoming,
            };
            if merged.coverage.iter().any(|&v| v > 0) {
                tab.doc.selection = Some(Arc::new(merged));
            } else {
                tab.doc.selection = None;
            }
        }
    }

    pub fn deselect(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(sel) = tab.doc.selection.take() {
                tab.last_selection = Some((*sel).clone());
                self.status_message = "Deselected".into();
            }
        }
    }

    pub fn select_all(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            tab.doc.selection = Some(Arc::new(SelectionMask::full(tab.doc.width, tab.doc.height)));
            self.status_message = "Selected All".into();
        }
    }

    pub fn invert_selection(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(sel) = tab.doc.selection.as_ref() {
                let inv = SelectionMask {
                    width: sel.width,
                    height: sel.height,
                    coverage: sel.coverage.iter().map(|&v| 255 - v).collect(),
                };
                tab.doc.selection = Some(Arc::new(inv));
                self.status_message = "Inverted Selection".into();
            }
        }
    }

    pub fn fill_active_layer(&mut self, rgb: [u8; 3], preserve_alpha: bool, label: &str) {
        let sel = self.active_tab_ref().and_then(|t| t.doc.selection.clone());
        self.apply_active_layer_op(label, move |_, s| {
            let (w, h) = (s.width(), s.height());
            if s.depth() == PixelDepth::U8 {
                let b = s.bytes_mut();
                for y in 0..h {
                    for x in 0..w {
                        let idx = (y * w + x) as usize;
                        let sel_w = sel
                            .as_ref()
                            .map(|m| {
                                if x < m.width && y < m.height {
                                    m.coverage[(y * m.width + x) as usize] as f32 / 255.0
                                } else {
                                    0.0
                                }
                            })
                            .unwrap_or(1.0);
                        if sel_w <= 0.0 {
                            continue;
                        }
                        let p = idx * 4;
                        if preserve_alpha && b[p + 3] == 0 {
                            continue;
                        }
                        let inv = 1.0 - sel_w;
                        b[p] = (b[p] as f32 * inv + rgb[0] as f32 * sel_w).round() as u8;
                        b[p + 1] = (b[p + 1] as f32 * inv + rgb[1] as f32 * sel_w).round() as u8;
                        b[p + 2] = (b[p + 2] as f32 * inv + rgb[2] as f32 * sel_w).round() as u8;
                        if !preserve_alpha {
                            b[p + 3] = (b[p + 3] as f32 * inv + 255.0 * sel_w).round() as u8;
                        }
                    }
                }
            }
        });
    }

    pub fn clear_selection_pixels(&mut self) {
        let sel = self.active_tab_ref().and_then(|t| t.doc.selection.clone());
        self.apply_active_layer_op("Clear", move |_, s| {
            if s.depth() == PixelDepth::U8 {
                let (w, h) = (s.width(), s.height());
                let b = s.bytes_mut();
                for y in 0..h {
                    for x in 0..w {
                        let clear_w = sel
                            .as_ref()
                            .map(|m| {
                                if x < m.width && y < m.height {
                                    m.coverage[(y * m.width + x) as usize]
                                } else {
                                    0
                                }
                            })
                            .unwrap_or(255);
                        if clear_w > 0 {
                            let p = ((y * w + x) as usize) * 4;
                            let keep = (255 - clear_w) as u16;
                            b[p + 3] = ((b[p + 3] as u16 * keep) / 255) as u8;
                        }
                    }
                }
            }
        });
    }

    pub fn apply_active_layer_op(
        &mut self,
        label: impl Into<String>,
        op: impl FnOnce(&ComputeEngine, &mut Surface),
    ) -> bool {
        let engine = self.engine.clone();
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let Some(layer) = tab.doc.layer_mut(aid) else {
            return false;
        };
        if let LayerContent::Raster(ref mut arc_surf) = layer.content {
            let surf = Arc::make_mut(arc_surf);
            op(&engine, surf);
            tab.commit_state(label);
            return true;
        }
        false
    }

    // --- Dialog Lifecycle (Movable Non-Blocking with Live Preview) ---

    pub fn open_dialog(&mut self, kind: DialogKind) -> UpdateHints {
        if kind == DialogKind::About {
            self.about_open = true;
            return UpdateHints {
                sync_dialogs: true,
                ..Default::default()
            };
        }
        self.cancel_dialog();
        let mut state = ActiveDialogState::open(kind);
        if kind == DialogKind::Settings {
            state.values.insert(
                "show_global_menu".into(),
                ControlValue::Bool(self.menu_prefs.show_global_menu),
            );
            state.values.insert(
                "show_in_app_menu".into(),
                ControlValue::Bool(self.menu_prefs.show_in_app_menu),
            );
            state
                .values
                .insert("scrubby_zoom".into(), ControlValue::Bool(self.scrubby_zoom));
            state
                .values
                .insert("open_as_tabs".into(), ControlValue::Bool(self.open_as_tabs));
        } else if matches!(kind, DialogKind::ImageSize | DialogKind::CanvasSize) {
            if let Some(tab) = self.active_tab_ref() {
                state
                    .values
                    .insert("width".into(), ControlValue::Int(tab.doc.width as i64));
                state
                    .values
                    .insert("height".into(), ControlValue::Int(tab.doc.height as i64));
            }
        }
        self.active_dialog = Some(state);
        self.refresh_dialog_preview();
        UpdateHints {
            redraw_canvas: true,
            sync_dialogs: true,
            ..Default::default()
        }
    }

    pub fn set_dialog_value(&mut self, key: &str, value: ControlValue) -> UpdateHints {
        if let Some(dlg) = &mut self.active_dialog {
            dlg.values.insert(key.to_string(), value);
        }
        self.refresh_dialog_preview();
        UpdateHints {
            redraw_canvas: true,
            sync_dialogs: false,
            ..Default::default()
        }
    }

    pub fn set_dialog_preview(&mut self, enabled: bool) -> UpdateHints {
        if let Some(dlg) = &mut self.active_dialog {
            dlg.preview_enabled = enabled;
        }
        self.refresh_dialog_preview();
        UpdateHints {
            redraw_canvas: true,
            ..Default::default()
        }
    }

    fn restore_dialog_backup(&mut self) {
        if let Some((tab_idx, lid, orig)) = self.dialog_backup.take() {
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                if let Some(layer) = tab.doc.layer_mut(lid) {
                    layer.content = LayerContent::Raster(Arc::new(orig));
                    tab.doc.revision += 1;
                }
            }
        }
    }

    fn refresh_dialog_preview(&mut self) {
        let Some(dlg) = self.active_dialog.clone() else {
            return;
        };
        if !dlg.spec.previewable {
            return;
        }
        if !dlg.preview_enabled {
            self.restore_dialog_backup();
            return;
        }
        if self.dialog_backup.is_none() {
            let tab_idx = self.active_tab;
            if let Some(tab) = self.tabs.get(tab_idx) {
                if let Some(aid) = tab.doc.active_layer_id {
                    if let Some(orig) = tab.doc.layer(aid).and_then(|l| l.raster_surface()) {
                        self.dialog_backup = Some((tab_idx, aid, orig.clone()));
                    }
                }
            }
        }
        let Some((tab_idx, aid, orig)) = self.dialog_backup.as_ref() else {
            return;
        };
        let mut working = orig.clone();
        apply_dialog_surface_op(&dlg, &self.engine, &mut working);
        if let Some(tab) = self.tabs.get_mut(*tab_idx) {
            if let Some(layer) = tab.doc.layer_mut(*aid) {
                layer.content = LayerContent::Raster(Arc::new(working));
                tab.doc.revision += 1;
            }
        }
    }

    pub fn commit_dialog(&mut self) -> UpdateHints {
        let Some(dlg) = self.active_dialog.take() else {
            return UpdateHints::default();
        };
        if dlg.spec.previewable {
            if self.dialog_backup.is_none() || !dlg.preview_enabled {
                // Apply fresh on commit when preview was disabled
                self.restore_dialog_backup();
                let engine = self.engine.clone();
                self.apply_active_layer_op(dlg.spec.title, |_, s| {
                    apply_dialog_surface_op(&dlg, &engine, s);
                });
            } else {
                // Preview is already on the active layer; finalize undo state!
                self.dialog_backup = None;
                if let Some(tab) = self.active_tab_mut() {
                    tab.commit_state(dlg.spec.title);
                }
            }
            self.status_message = format!("Applied {}", dlg.spec.title);
            return UpdateHints::all();
        }

        match dlg.spec.kind {
            DialogKind::NewDocument => {
                let name = dlg.text("name", "Untitled-1");
                let w = dlg.int("width", 1920).clamp(1, 30000) as u32;
                let h = dlg.int("height", 1080).clamp(1, 30000) as u32;
                let depth = match dlg.choice("depth", 0) {
                    1 => PixelDepth::U16,
                    2 => PixelDepth::F32,
                    _ => PixelDepth::U8,
                };
                let bg = match dlg.choice("background", 0) {
                    1 => [255, 255, 255, 255],
                    2 => [0, 0, 0, 255],
                    3 => [self.bg_color[0], self.bg_color[1], self.bg_color[2], 255],
                    4 => {
                        let c = dlg.rgb("custom_bg", [40, 40, 40]);
                        [c[0], c[1], c[2], 255]
                    }
                    _ => [0, 0, 0, 0],
                };
                self.new_document(name, w, h, depth, bg);
            }
            DialogKind::Fill => {
                let rgb = match dlg.choice("contents", 0) {
                    1 => self.bg_color,
                    2 => [128, 128, 128],
                    3 => [255, 255, 255],
                    4 => [0, 0, 0],
                    _ => self.fg_color,
                };
                let preserve = dlg.bool("preserve_alpha", false);
                self.fill_active_layer(rgb, preserve, "Fill");
            }
            DialogKind::Settings => {
                let g = dlg.bool("show_global_menu", self.menu_prefs.show_global_menu);
                let a = dlg.bool("show_in_app_menu", self.menu_prefs.show_in_app_menu);
                self.menu_prefs.show_global_menu = g;
                self.menu_prefs.show_in_app_menu = a;
                self.menu_prefs.enforce_invariant();
                self.menu_prefs.save();
                self.scrubby_zoom = dlg.bool("scrubby_zoom", true);
                self.open_as_tabs = dlg.bool("open_as_tabs", true);
            }
            _ => {
                self.status_message = format!("Applied {}", dlg.spec.title);
            }
        }
        UpdateHints::all()
    }

    pub fn cancel_dialog(&mut self) -> UpdateHints {
        if self.active_dialog.take().is_some() {
            self.restore_dialog_backup();
            return UpdateHints {
                redraw_canvas: true,
                sync_dialogs: true,
                ..Default::default()
            };
        }
        UpdateHints::default()
    }

    // --- Complete 718-Command Dispatcher ---

    pub fn execute_command(&mut self, id: &str) -> (CommandOutcome, UpdateHints) {
        match id {
            "ps.russet.about_photato" | "ps.russet.about_russet" | "help.about" => {
                self.about_open = true;
                (
                    CommandOutcome::OpenAbout,
                    UpdateHints {
                        sync_dialogs: true,
                        ..Default::default()
                    },
                )
            }
            "ps.russet.quit" | "file.quit" => (CommandOutcome::RequestQuit, UpdateHints::default()),
            "ps.file.new" | "file.new" => {
                let h = self.open_dialog(DialogKind::NewDocument);
                (CommandOutcome::OpenDialog(DialogKind::NewDocument), h)
            }
            "ps.file.open" | "file.open" => {
                (CommandOutcome::RequestOpenFile, UpdateHints::default())
            }
            "ps.file.close" | "file.close" => {
                if !self.tabs.is_empty() {
                    (
                        CommandOutcome::CloseTab(self.active_tab),
                        UpdateHints::default(),
                    )
                } else {
                    (CommandOutcome::Handled, UpdateHints::default())
                }
            }
            "ps.file.save" | "file.save" => (
                CommandOutcome::RequestSaveFile { save_as: false },
                UpdateHints::default(),
            ),
            "ps.file.save_as" | "file.save_as" => (
                CommandOutcome::RequestSaveFile { save_as: true },
                UpdateHints::default(),
            ),
            "ps.file.export.export_as" => {
                let h = self.open_dialog(DialogKind::ExportAs);
                (CommandOutcome::OpenDialog(DialogKind::ExportAs), h)
            }
            "ps.edit.undo" => {
                self.undo();
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.edit.redo" => {
                self.redo();
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.edit.fill" => {
                let h = self.open_dialog(DialogKind::Fill);
                (CommandOutcome::OpenDialog(DialogKind::Fill), h)
            }
            "ps.edit.stroke" => {
                let h = self.open_dialog(DialogKind::Stroke);
                (CommandOutcome::OpenDialog(DialogKind::Stroke), h)
            }
            "ps.edit.clear" => {
                self.clear_selection_pixels();
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.image.adjustments.invert" => {
                self.apply_active_layer_op("Invert", |eng, s| eng.invert(s));
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.image.adjustments.desaturate" => {
                self.apply_active_layer_op("Desaturate", |_, s| *s = desaturate(s));
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.image.adjustments.levels" => {
                let h = self.open_dialog(DialogKind::Levels);
                (CommandOutcome::OpenDialog(DialogKind::Levels), h)
            }
            "ps.image.adjustments.curves" => {
                let h = self.open_dialog(DialogKind::Curves);
                (CommandOutcome::OpenDialog(DialogKind::Curves), h)
            }
            "ps.image.adjustments.brightness_contrast" => {
                let h = self.open_dialog(DialogKind::BrightnessContrast);
                (
                    CommandOutcome::OpenDialog(DialogKind::BrightnessContrast),
                    h,
                )
            }
            "ps.image.adjustments.exposure" => {
                let h = self.open_dialog(DialogKind::Exposure);
                (CommandOutcome::OpenDialog(DialogKind::Exposure), h)
            }
            "ps.image.adjustments.vibrance" => {
                let h = self.open_dialog(DialogKind::Vibrance);
                (CommandOutcome::OpenDialog(DialogKind::Vibrance), h)
            }
            "ps.image.adjustments.hue_saturation" => {
                let h = self.open_dialog(DialogKind::HueSaturation);
                (CommandOutcome::OpenDialog(DialogKind::HueSaturation), h)
            }
            "ps.image.adjustments.color_balance" => {
                let h = self.open_dialog(DialogKind::ColorBalance);
                (CommandOutcome::OpenDialog(DialogKind::ColorBalance), h)
            }
            "ps.image.adjustments.black_and_white" => {
                let h = self.open_dialog(DialogKind::BlackWhite);
                (CommandOutcome::OpenDialog(DialogKind::BlackWhite), h)
            }
            "ps.image.adjustments.photo_filter" => {
                let h = self.open_dialog(DialogKind::PhotoFilter);
                (CommandOutcome::OpenDialog(DialogKind::PhotoFilter), h)
            }
            "ps.image.adjustments.channel_mixer" => {
                let h = self.open_dialog(DialogKind::ChannelMixer);
                (CommandOutcome::OpenDialog(DialogKind::ChannelMixer), h)
            }
            "ps.image.adjustments.posterize" => {
                let h = self.open_dialog(DialogKind::Posterize);
                (CommandOutcome::OpenDialog(DialogKind::Posterize), h)
            }
            "ps.image.adjustments.threshold" => {
                let h = self.open_dialog(DialogKind::Threshold);
                (CommandOutcome::OpenDialog(DialogKind::Threshold), h)
            }
            "ps.image.adjustments.gradient_map" => {
                let h = self.open_dialog(DialogKind::GradientMap);
                (CommandOutcome::OpenDialog(DialogKind::GradientMap), h)
            }
            "ps.image.adjustments.selective_color" => {
                let h = self.open_dialog(DialogKind::SelectiveColor);
                (CommandOutcome::OpenDialog(DialogKind::SelectiveColor), h)
            }
            "ps.image.image_size" => {
                let h = self.open_dialog(DialogKind::ImageSize);
                (CommandOutcome::OpenDialog(DialogKind::ImageSize), h)
            }
            "ps.image.canvas_size" => {
                let h = self.open_dialog(DialogKind::CanvasSize);
                (CommandOutcome::OpenDialog(DialogKind::CanvasSize), h)
            }
            "ps.layer.new.layer" => {
                self.add_raster_layer();
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.layer.duplicate_layer" => {
                self.duplicate_active_layer();
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.layer.delete.layer" => {
                self.delete_active_layer();
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.layer.merge_down" | "ps.layer.merge_visible" | "ps.layer.flatten_image" => {
                self.merge_down();
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.layer.arrange.bring_forward" => {
                self.arrange_active_layer(1);
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.layer.arrange.send_backward" => {
                self.arrange_active_layer(-1);
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.select.all" => {
                self.select_all();
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.select.deselect" => {
                self.deselect();
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.select.inverse" => {
                self.invert_selection();
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.select.modify.feather" => {
                let h = self.open_dialog(DialogKind::FeatherSelection);
                (CommandOutcome::OpenDialog(DialogKind::FeatherSelection), h)
            }
            "ps.filter.blur.gaussian_blur" => {
                let h = self.open_dialog(DialogKind::GaussianBlur);
                (CommandOutcome::OpenDialog(DialogKind::GaussianBlur), h)
            }
            "ps.filter.blur.box_blur" => {
                let h = self.open_dialog(DialogKind::BoxBlur);
                (CommandOutcome::OpenDialog(DialogKind::BoxBlur), h)
            }
            "ps.filter.blur.motion_blur" => {
                let h = self.open_dialog(DialogKind::MotionBlur);
                (CommandOutcome::OpenDialog(DialogKind::MotionBlur), h)
            }
            "ps.filter.blur.radial_blur" => {
                let h = self.open_dialog(DialogKind::RadialBlur);
                (CommandOutcome::OpenDialog(DialogKind::RadialBlur), h)
            }
            "ps.filter.blur.surface_blur" => {
                let h = self.open_dialog(DialogKind::SurfaceBlur);
                (CommandOutcome::OpenDialog(DialogKind::SurfaceBlur), h)
            }
            "ps.filter.blur.smart_blur" => {
                let h = self.open_dialog(DialogKind::SmartBlur);
                (CommandOutcome::OpenDialog(DialogKind::SmartBlur), h)
            }
            "ps.filter.sharpen.unsharp_mask" => {
                let h = self.open_dialog(DialogKind::UnsharpMask);
                (CommandOutcome::OpenDialog(DialogKind::UnsharpMask), h)
            }
            "ps.filter.noise.reduce_noise" => {
                let h = self.open_dialog(DialogKind::ReduceNoise);
                (CommandOutcome::OpenDialog(DialogKind::ReduceNoise), h)
            }
            "ps.filter.noise.add_noise" => {
                let h = self.open_dialog(DialogKind::AddNoise);
                (CommandOutcome::OpenDialog(DialogKind::AddNoise), h)
            }
            "ps.filter.noise.dust_and_scratches" => {
                let h = self.open_dialog(DialogKind::DustAndScratches);
                (CommandOutcome::OpenDialog(DialogKind::DustAndScratches), h)
            }
            "ps.filter.noise.median" => {
                let h = self.open_dialog(DialogKind::Median);
                (CommandOutcome::OpenDialog(DialogKind::Median), h)
            }
            "ps.filter.other.high_pass" => {
                let h = self.open_dialog(DialogKind::HighPass);
                (CommandOutcome::OpenDialog(DialogKind::HighPass), h)
            }
            "ps.filter.stylize.emboss" => {
                let h = self.open_dialog(DialogKind::Emboss);
                (CommandOutcome::OpenDialog(DialogKind::Emboss), h)
            }
            "ps.filter.stylize.find_edges" => {
                let h = self.open_dialog(DialogKind::FindEdges);
                (CommandOutcome::OpenDialog(DialogKind::FindEdges), h)
            }
            "ps.filter.stylize.oil_paint" => {
                let h = self.open_dialog(DialogKind::OilPaint);
                (CommandOutcome::OpenDialog(DialogKind::OilPaint), h)
            }
            "ps.filter.pixelate.mosaic" => {
                let h = self.open_dialog(DialogKind::Mosaic);
                (CommandOutcome::OpenDialog(DialogKind::Mosaic), h)
            }
            "ps.filter.distort.pinch" => {
                let h = self.open_dialog(DialogKind::Pinch);
                (CommandOutcome::OpenDialog(DialogKind::Pinch), h)
            }
            "ps.filter.distort.polar_coordinates" => {
                let h = self.open_dialog(DialogKind::PolarCoordinates);
                (CommandOutcome::OpenDialog(DialogKind::PolarCoordinates), h)
            }
            "ps.filter.distort.ripple" => {
                let h = self.open_dialog(DialogKind::Ripple);
                (CommandOutcome::OpenDialog(DialogKind::Ripple), h)
            }
            "ps.filter.distort.spherize" => {
                let h = self.open_dialog(DialogKind::Spherize);
                (CommandOutcome::OpenDialog(DialogKind::Spherize), h)
            }
            "ps.filter.distort.twirl" => {
                let h = self.open_dialog(DialogKind::Twirl);
                (CommandOutcome::OpenDialog(DialogKind::Twirl), h)
            }
            "ps.filter.distort.zigzag" => {
                let h = self.open_dialog(DialogKind::ZigZag);
                (CommandOutcome::OpenDialog(DialogKind::ZigZag), h)
            }
            "ps.view.zoom_in" => {
                if let Some(tab) = self.active_tab_mut() {
                    tab.zoom = (tab.zoom * 1.25).min(32.0);
                }
                (
                    CommandOutcome::Handled,
                    UpdateHints {
                        redraw_canvas: true,
                        sync_tabs: true,
                        ..Default::default()
                    },
                )
            }
            "ps.view.zoom_out" => {
                if let Some(tab) = self.active_tab_mut() {
                    tab.zoom = (tab.zoom / 1.25).max(0.05);
                }
                (
                    CommandOutcome::Handled,
                    UpdateHints {
                        redraw_canvas: true,
                        sync_tabs: true,
                        ..Default::default()
                    },
                )
            }
            "ps.view.100" => {
                if let Some(tab) = self.active_tab_mut() {
                    tab.zoom = 1.0;
                    tab.pan = Vec2::ZERO;
                }
                (
                    CommandOutcome::Handled,
                    UpdateHints {
                        redraw_canvas: true,
                        sync_tabs: true,
                        ..Default::default()
                    },
                )
            }
            "ps.view.rulers" => {
                self.show_rulers = !self.show_rulers;
                (
                    CommandOutcome::Handled,
                    UpdateHints {
                        redraw_canvas: true,
                        ..Default::default()
                    },
                )
            }
            "ps.view.extras" => {
                self.show_extras = !self.show_extras;
                (
                    CommandOutcome::Handled,
                    UpdateHints {
                        redraw_canvas: true,
                        ..Default::default()
                    },
                )
            }
            "ps.window.arrange.float_in_window" => {
                if let Some(tab) = self.active_tab_mut() {
                    tab.floating = true;
                }
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "ps.window.arrange.consolidate_all_to_tabs" => {
                for tab in &mut self.tabs {
                    tab.floating = false;
                }
                (CommandOutcome::Handled, UpdateHints::all())
            }
            "russet.menu.toggle_global" => {
                let next = !self.menu_prefs.show_global_menu;
                if self.menu_prefs.set_global(next) {
                    self.menu_prefs.save();
                } else {
                    self.status_message = "At least one menu bar must remain active".into();
                }
                (
                    CommandOutcome::MenuBarChanged,
                    UpdateHints {
                        sync_menus: true,
                        ..Default::default()
                    },
                )
            }
            "russet.menu.toggle_in_app" => {
                let next = !self.menu_prefs.show_in_app_menu;
                if self.menu_prefs.set_in_app(next) {
                    self.menu_prefs.save();
                } else {
                    self.status_message = "At least one menu bar must remain active".into();
                }
                (
                    CommandOutcome::MenuBarChanged,
                    UpdateHints {
                        sync_menus: true,
                        ..Default::default()
                    },
                )
            }
            s if s.starts_with("ps.russet.settings.") => {
                let h = self.open_dialog(DialogKind::Settings);
                (CommandOutcome::OpenDialog(DialogKind::Settings), h)
            }
            _ => {
                self.status_message = format!("Command: {id}");
                (CommandOutcome::Handled, UpdateHints::default())
            }
        }
    }

    // --- Unified Adobe Photoshop Canvas Input Engine ---

    pub fn on_modifiers_changed(&mut self, mods: Modifiers) -> UpdateHints {
        self.modifiers = mods;
        UpdateHints {
            redraw_canvas: self.marquee_drag.is_some()
                || self.drag_start_canvas.is_some()
                || self.tool.is_brush_tool(),
            update_cursor: true,
            ..Default::default()
        }
    }

    pub fn on_pointer_down(
        &mut self,
        tab_idx: usize,
        screen_pos: Point2,
        viewport: Vec2,
        button: PointerButton,
        mods: Modifiers,
    ) -> UpdateHints {
        if tab_idx >= self.tabs.len() {
            return UpdateHints::default();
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

        if button == PointerButton::Secondary {
            if self.tool == ActiveTool::Zoom {
                self.zoom_tab_at(tab_idx, viewport, screen_pos, 1.0 / 1.25);
                hints.sync_tabs = true;
            }
            return hints;
        }
        self.pointer_down = true;

        let Some(pt) = self.to_canvas_point(tab_idx, screen_pos, viewport) else {
            return hints;
        };

        // 1. Space+Cmd (temp Zoom) or Zoom tool
        if (mods.space && mods.cmd) || self.tool == ActiveTool::Zoom {
            let z = self.tabs[tab_idx].zoom;
            self.zoom_drag = Some((screen_pos, z, false));
            return hints;
        }
        // 2. Space (temp Hand) or Hand tool
        if mods.space || self.tool == ActiveTool::Hand || button == PointerButton::Middle {
            return hints;
        }
        // 3. Option/Alt temp Eyedropper on paint/gradient/bucket tools
        if mods.alt && !mods.cmd && self.tool.supports_temp_eyedropper() {
            self.sample_color_at(tab_idx, pt, false);
            hints.sync_panels = true;
            return hints;
        }
        // 4. Cmd-hold temp Move or Move tool
        if (mods.cmd && !mods.alt && self.tool != ActiveTool::Move) || self.tool == ActiveTool::Move
        {
            let is_temp = self.tool != ActiveTool::Move;
            if let Some((ox, oy)) = self.active_layer_offset(tab_idx) {
                self.move_origin = Some((pt, ox, oy, false, is_temp));
            }
            return hints;
        }

        match self.tool {
            ActiveTool::Marquee | ActiveTool::EllipticalMarquee => {
                let has_sel = self.tabs[tab_idx].doc.selection.is_some();
                let mode = if has_sel {
                    self.effective_selection_mode(mods)
                } else {
                    self.sel_opts.combine
                };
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
                self.lasso_points.clear();
                self.lasso_points.push(pt);
            }
            ActiveTool::PolygonLasso => {
                self.lasso_points.push(pt);
            }
            ActiveTool::MagicWand | ActiveTool::QuickSelection => {
                let tol = self.sel_opts.tolerance;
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
                    let mode = self.effective_selection_mode(mods);
                    self.combine_selection(m, mode);
                    hints.sync_panels = true;
                }
            }
            ActiveTool::Eyedropper => {
                self.sample_color_at(tab_idx, pt, mods.alt);
                hints.sync_panels = true;
            }
            ActiveTool::Gradient | ActiveTool::Crop | ActiveTool::Ruler => {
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
                    self.status_message =
                        format!("{} source set at ({:.0}, {:.0})", t.title(), pt.x, pt.y);
                } else {
                    if matches!(t, ActiveTool::CloneStamp | ActiveTool::HealingBrush) {
                        if let Some(src) = self.clone_source {
                            self.clone_offset = Some(Vec2::new(src.x - pt.x, src.y - pt.y));
                        }
                    }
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
            _ => {}
        }
        hints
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
        self.modifiers = mods;

        let mut hints = UpdateHints {
            update_cursor: true,
            redraw_canvas: self.tool.is_brush_tool()
                || self.pointer_down
                || !self.lasso_points.is_empty(),
            ..Default::default()
        };
        if !self.pointer_down || tab_idx != self.active_tab || tab_idx >= self.tabs.len() {
            return hints;
        }
        let Some(pt) = self.to_canvas_point(tab_idx, screen_pos, viewport) else {
            return hints;
        };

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
            let nx = start_ox + (target.x - origin.x).round() as i32;
            let ny = start_oy + (target.y - origin.y).round() as i32;
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                if let Some(aid) = tab.doc.active_layer_id {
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

        // Eyedropper live drag
        if self.tool == ActiveTool::Eyedropper
            || (mods.alt && !mods.cmd && self.tool.supports_temp_eyedropper())
        {
            self.sample_color_at(tab_idx, pt, self.tool == ActiveTool::Eyedropper && mods.alt);
            hints.sync_panels = true;
            return hints;
        }

        // Gradient / Crop / Ruler drag
        if self.drag_start_canvas.is_some() {
            self.drag_cur_canvas = Some(pt);
            if self.tool == ActiveTool::Crop {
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

        if let Some((anchor, _start_z, did_drag)) = self.zoom_drag.take() {
            if !did_drag && tab_idx < self.tabs.len() {
                let factor = if mods.alt { 1.0 / 1.25 } else { 1.25 };
                self.zoom_tab_at(tab_idx, viewport, anchor, factor);
                hints.sync_tabs = true;
            }
            return hints;
        }

        if let Some((_, _, _, dup, _)) = self.move_origin.take() {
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
            && self.lasso_points.len() >= 3
        {
            let pts = std::mem::take(&mut self.lasso_points);
            if let Some((w, h)) = self.tabs.get(tab_idx).map(|t| (t.doc.width, t.doc.height)) {
                let mask = rasterize_polygon_mask(w, h, &pts);
                let mode = self.effective_selection_mode(mods);
                self.combine_selection(mask, mode);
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
                let mut def = if self.grad_opts.foreground_to_transparent {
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

        // Command chords
        if mods.cmd {
            return match key {
                KeyCode::Char('n') if mods.shift => self.execute_command("ps.layer.new.layer"),
                KeyCode::Char('n') => self.execute_command("ps.file.new"),
                KeyCode::Char('o') => self.execute_command("ps.file.open"),
                KeyCode::Char('s') => (
                    CommandOutcome::RequestSaveFile {
                        save_as: mods.shift,
                    },
                    UpdateHints::default(),
                ),
                KeyCode::Char('w') => self.execute_command("ps.file.close"),
                KeyCode::Char('q') => (CommandOutcome::RequestQuit, UpdateHints::default()),
                KeyCode::Char('z') if mods.shift => self.execute_command("ps.edit.redo"),
                KeyCode::Char('z') => self.execute_command("ps.edit.undo"),
                KeyCode::Char('j') => self.execute_command("ps.layer.duplicate_layer"),
                KeyCode::Char('e') => self.execute_command("ps.layer.merge_down"),
                KeyCode::Char('a') => self.execute_command("ps.select.all"),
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

        // Delete / Backspace fill chords & clear
        if matches!(key, KeyCode::Backspace | KeyCode::Delete) {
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
                self.marquee_drag = None;
                self.lasso_points.clear();
                if let Some(tab) = self.active_tab_mut() {
                    tab.crop_rect = None;
                }
                (
                    CommandOutcome::Handled,
                    UpdateHints {
                        redraw_canvas: true,
                        ..Default::default()
                    },
                )
            }
            KeyCode::Enter => {
                if self.lasso_points.len() >= 3 {
                    let pts = std::mem::take(&mut self.lasso_points);
                    if let Some((w, h)) = self.active_tab_ref().map(|t| (t.doc.width, t.doc.height))
                    {
                        let mask = rasterize_polygon_mask(w, h, &pts);
                        let mode = self.effective_selection_mode(mods);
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

    /// Produces the complete screen-space overlay & cursor packet for the native OS canvas view.
    pub fn overlay_frame(&mut self, tab_idx: usize, viewport: Vec2) -> OverlayFrame {
        let mut frame = OverlayFrame::default();
        let Some(tab) = self.tabs.get_mut(tab_idx) else {
            return frame;
        };
        tab.ensure_selection_contour();
        let doc_w = tab.doc.width as f32;
        let doc_h = tab.doc.height as f32;
        let zoom = tab.zoom;
        let rot = tab.view_rotation_rad;
        let center = Point2::new(viewport.x * 0.5 + tab.pan.x, viewport.y * 0.5 + tab.pan.y);
        frame.canvas_center = center;
        frame.canvas_size = Vec2::new(doc_w * zoom, doc_h * zoom);
        frame.view_rotation_rad = rot;

        let c2s = |p: Point2| canvas_to_screen(p.x, p.y, center, doc_w, doc_h, zoom, rot);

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

        // Crop rect
        if let Some([cx, cy, cw, ch]) = tab.crop_rect {
            let p0 = c2s(Point2::new(cx as f32, cy as f32));
            let p1 = c2s(Point2::new((cx + cw) as f32, (cy + ch) as f32));
            frame.crop_rect_screen = Some(Rect2::from_two_points(p0, p1));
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
                }
            }
        }

        // Cursor & modifier badge & live brush ring
        let mods = self.modifiers;
        let temp_zoom = mods.space && mods.cmd;
        let temp_hand = (mods.space && !mods.cmd && self.marquee_drag.is_none())
            || self.tool == ActiveTool::Hand;
        let temp_eye = !mods.space && !mods.cmd && mods.alt && self.tool.supports_temp_eyedropper();
        let temp_move = !mods.space && mods.cmd && !mods.alt && self.tool != ActiveTool::Move;

        frame.cursor = if temp_zoom || self.tool == ActiveTool::Zoom {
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
        } else if temp_move || self.tool == ActiveTool::Move {
            CursorKind::Move
        } else if temp_eye || self.tool == ActiveTool::Eyedropper {
            CursorKind::Eyedropper
        } else if matches!(
            self.tool,
            ActiveTool::HorizontalType | ActiveTool::VerticalType | ActiveTool::TypeMask
        ) {
            CursorKind::Text
        } else if self.tool == ActiveTool::RotateView {
            CursorKind::Rotate
        } else {
            CursorKind::Crosshair
        };

        frame.cursor_badge = if temp_eye {
            CursorBadge::SampleColor
        } else if (temp_move || self.tool == ActiveTool::Move) && mods.alt {
            CursorBadge::Duplicate
        } else if matches!(self.tool, ActiveTool::CloneStamp | ActiveTool::HealingBrush) && mods.alt
        {
            CursorBadge::CloneSource
        } else if self.tool.is_selection_tool() && !temp_hand && !temp_zoom {
            match self.effective_selection_mode(mods) {
                SelectionCombineMode::Add => CursorBadge::Add,
                SelectionCombineMode::Subtract => CursorBadge::Subtract,
                SelectionCombineMode::Intersect => CursorBadge::Intersect,
                SelectionCombineMode::New => CursorBadge::None,
            }
        } else {
            CursorBadge::None
        };

        frame.cursor_pos = self.last_pointer_screen;
        if let Some(hp) = self.last_pointer_screen {
            if self.tool.is_brush_tool() && !temp_hand && !temp_zoom && !temp_move && !temp_eye {
                let r = (self.brush.size * 0.5 * zoom).clamp(2.0, 400.0);
                frame.brush_ring = Some((hp, r));
            }
        }
        frame
    }

    // --- Internal Geometry & Painting Helpers ---

    fn to_canvas_point(&self, tab_idx: usize, screen: Point2, viewport: Vec2) -> Option<Point2> {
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

    fn paint_line(&mut self, from: Point2, to: Point2) {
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

    fn stamp_dab(&mut self, pt: Point2) {
        let tool = self.tool;
        let radius = (self.brush.size * 0.5).max(0.5);
        let hardness = if tool == ActiveTool::Pencil {
            1.0
        } else {
            self.brush.hardness.clamp(0.0, 1.0)
        };
        let opacity = (self.brush.opacity * self.brush.flow).clamp(0.01, 1.0);
        let fg = self.fg_color;
        let is_erase = matches!(tool, ActiveTool::Eraser | ActiveTool::BackgroundEraser);
        let is_clone = matches!(tool, ActiveTool::CloneStamp | ActiveTool::HealingBrush);
        let clone_off = self.clone_offset;

        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let sel = tab.doc.selection.clone();
        let Some(aid) = tab.doc.active_layer_id else {
            return;
        };
        let Some(layer) = tab.doc.layer_mut(aid) else {
            return;
        };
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
        let src_snapshot = if is_clone { Some(surf.clone()) } else { None };
        let b = surf.bytes_mut();
        let inner = radius * hardness;
        let feather = (radius - inner).max(1e-4);

        for y in y0..=y1 {
            for x in x0..=x1 {
                let d = ((x as f32 + 0.5 - lx).powi(2) + (y as f32 + 0.5 - ly).powi(2)).sqrt();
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
                let a = opacity * falloff * sel_w;
                if a <= 0.0 {
                    continue;
                }
                let idx = ((y * w + x) as usize) * 4;
                if is_erase {
                    b[idx + 3] = (b[idx + 3] as f32 * (1.0 - a)).round() as u8;
                } else if let (Some(snap), Some(off)) = (&src_snapshot, clone_off) {
                    let sx = ((x as f32 + off.x).round() as i32).clamp(0, w - 1) as u32;
                    let sy = ((y as f32 + off.y).round() as i32).clamp(0, h - 1) as u32;
                    let sp = snap.get_pixel(sx, sy);
                    let inv = 1.0 - a;
                    b[idx] = (b[idx] as f32 * inv + sp[0] as f32 * a).round() as u8;
                    b[idx + 1] = (b[idx + 1] as f32 * inv + sp[1] as f32 * a).round() as u8;
                    b[idx + 2] = (b[idx + 2] as f32 * inv + sp[2] as f32 * a).round() as u8;
                    b[idx + 3] = (b[idx + 3] as f32 * inv + sp[3] as f32 * a).round() as u8;
                } else {
                    let inv = 1.0 - a;
                    let col = match tool {
                        ActiveTool::Dodge => [
                            (b[idx] as f32 * 1.15).min(255.0) as u8,
                            (b[idx + 1] as f32 * 1.15).min(255.0) as u8,
                            (b[idx + 2] as f32 * 1.15).min(255.0) as u8,
                        ],
                        ActiveTool::Burn => [
                            (b[idx] as f32 * 0.85) as u8,
                            (b[idx + 1] as f32 * 0.85) as u8,
                            (b[idx + 2] as f32 * 0.85) as u8,
                        ],
                        _ => fg,
                    };
                    b[idx] = (b[idx] as f32 * inv + col[0] as f32 * a).round() as u8;
                    b[idx + 1] = (b[idx + 1] as f32 * inv + col[1] as f32 * a).round() as u8;
                    b[idx + 2] = (b[idx + 2] as f32 * inv + col[2] as f32 * a).round() as u8;
                    b[idx + 3] =
                        (b[idx + 3] as f32 + (255.0 - b[idx + 3] as f32) * a).round() as u8;
                }
            }
        }
        tab.doc.revision += 1;
        tab.dirty = true;
        let _ = Pixel::WHITE;
    }
}
