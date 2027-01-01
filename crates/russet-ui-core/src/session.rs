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

static NEXT_DOC_UID: AtomicU64 = AtomicU64::new(1);

/// Pending Export As / Quick Export request awaiting native OS save destination picker.
#[derive(Debug, Clone)]
pub struct PendingExportRequest {
    pub format_ext: String,
    pub quality: u8,
    pub scale_pct: f32,
    pub convert_srgb: bool,
    pub pdf_x_standard: Option<russet_io::PdfXStandard>,
}

/// Actions returned to the native OS shell after dispatching a menu command or keyboard shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutcome {
    Handled,
    RequestOpenFile,
    RequestSaveFile { save_as: bool },
    OpenDialog(DialogKind),
    OpenAbout,
    CheckForUpdates,
    SwitchDockTab(usize),
    RequestLoadAtn,
    RequestRunScript,
    RequestLoadPlugin,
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
    pub editing_mask: bool,
    pub smart_object_parent: Option<(u64, LayerId)>,
    pub last_selection: Option<SelectionMask>,
    pub crop_rect: Option<[u32; 4]>,
    pub cached_rgba8: Option<Surface>,
    cached_revision: u64,
    pub selection_contour: Vec<(Point2, Point2)>,
    contour_ptr: usize,
}

/// Calibrated scrollbar metrics for a single axis, matching Photoshop & Photato overscroll bounds
/// so the document can never scroll off-screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollAxisMetrics {
    pub can_scroll: bool,
    pub max_pan: f32,
    pub scrollable_span: f32,
    pub knob_proportion: f32,
    pub fraction: f32,
}

impl DocTab {
    /// Computes calibrated scrollbar proportion, thumb position, and max pan for `viewport`.
    pub fn scroll_metrics(&self, viewport: Vec2, vertical: bool) -> ScrollAxisMetrics {
        let vp = if vertical { viewport.y } else { viewport.x };
        let dim = if vertical {
            self.doc.height as f32
        } else {
            self.doc.width as f32
        };
        let content = dim * self.zoom;
        let current_pan = if vertical { self.pan.y } else { self.pan.x };
        if vp <= 1.0 || content <= vp + 0.5 {
            return ScrollAxisMetrics {
                can_scroll: false,
                max_pan: 0.0,
                scrollable_span: vp.max(1.0),
                knob_proportion: 1.0,
                fraction: 0.5,
            };
        }
        let margin = (vp * 0.10).min(48.0);
        let span = content + 2.0 * margin;
        let max_pan = ((span - vp) * 0.5).max(0.0);
        let knob_proportion = (vp / span).clamp(0.06, 1.0);
        let clamped = current_pan.clamp(-max_pan, max_pan);
        let fraction = if max_pan > 0.001 {
            (0.5 - clamped / (2.0 * max_pan)).clamp(0.0, 1.0)
        } else {
            0.5
        };
        ScrollAxisMetrics {
            can_scroll: true,
            max_pan,
            scrollable_span: span,
            knob_proportion,
            fraction,
        }
    }

    /// Clamps `self.pan` strictly inside the calibrated scrollable range for `viewport`.
    pub fn clamp_pan(&mut self, viewport: Vec2) {
        if viewport.x <= 1.0 || viewport.y <= 1.0 {
            return;
        }
        let hx = self.scroll_metrics(viewport, false);
        let vy = self.scroll_metrics(viewport, true);
        self.pan.x = if hx.can_scroll {
            self.pan.x.clamp(-hx.max_pan, hx.max_pan)
        } else {
            0.0
        };
        self.pan.y = if vy.can_scroll {
            self.pan.y.clamp(-vy.max_pan, vy.max_pan)
        } else {
            0.0
        };
    }

    /// Sets `self.pan` from a normalized scrollbar thumb value (`0.0..=1.0`).
    pub fn set_scroll_fraction(&mut self, viewport: Vec2, vertical: bool, fraction: f32) {
        let m = self.scroll_metrics(viewport, vertical);
        let target = if m.can_scroll && m.max_pan > 0.001 {
            ((0.5 - fraction.clamp(0.0, 1.0)) * (2.0 * m.max_pan)).clamp(-m.max_pan, m.max_pan)
        } else {
            0.0
        };
        if vertical {
            self.pan.y = target;
        } else {
            self.pan.x = target;
        }
    }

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
            editing_mask: false,
            smart_object_parent: None,
            last_selection: None,
            crop_rect: None,
            cached_rgba8: None,
            cached_revision: u64::MAX,
            selection_contour: Vec::new(),
            contour_ptr: 0,
        }
    }

    pub fn clear_contour_cache(&mut self) {
        self.contour_ptr = 0;
    }

    pub fn display_title(&self) -> String {
        let mode = match self.doc.color_mode {
            russet_core::ColorMode::Rgb => "RGB",
            russet_core::ColorMode::Cmyk => "CMYK",
            russet_core::ColorMode::Lab => "Lab",
            russet_core::ColorMode::Grayscale => "Gray",
            russet_core::ColorMode::Duotone => "Duotone",
            russet_core::ColorMode::Indexed => "Index",
            russet_core::ColorMode::Multichannel => "Multi",
            russet_core::ColorMode::Bitmap => "Bitmap",
        };
        let bits = match self.doc.depth {
            PixelDepth::U8 => "8",
            PixelDepth::U16 => "16",
            PixelDepth::F32 => "32",
        };
        let short_name = if self.doc.name.chars().count() > 24 {
            let s: String = self.doc.name.chars().take(23).collect();
            format!("{s}…")
        } else {
            self.doc.name.clone()
        };
        let layer_name = self
            .doc
            .active_layer_id
            .and_then(|id| self.doc.layers.iter().find(|l| l.id == id))
            .map(|l| l.name.as_str())
            .unwrap_or("No layer");
        format!(
            "{} @ {:.0}% ({}, {}/{}){}",
            short_name,
            self.zoom * 100.0,
            layer_name,
            mode,
            bits,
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
        // Zero-compositing fast path for a single visible normal 100% opaque U8 raster layer matching canvas bounds.
        if self.doc.layers.len() == 1 {
            let l = &self.doc.layers[0];
            if l.visible
                && l.blend_mode == BlendMode::Normal
                && (l.opacity - 1.0).abs() < 1e-5
                && (l.blending.fill_opacity - 1.0).abs() < 1e-5
                && l.offset_x == 0
                && l.offset_y == 0
                && l.mask.is_none()
                && l.vector_mask.is_none()
                && l.styles.is_none()
            {
                if let Some(surf) = l.raster_surface() {
                    if surf.depth() == PixelDepth::U8
                        && surf.width() == self.doc.width
                        && surf.height() == self.doc.height
                    {
                        self.cached_revision = self.doc.revision;
                        self.cached_rgba8 = Some(surf.clone());
                        return self.cached_rgba8.as_ref();
                    }
                }
            }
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

/// Pixel payload stored in the in-app clipboard for Photoshop-identical Copy/Cut/Paste onto a new layer.
#[derive(Debug, Clone)]
pub struct ClipboardLayer {
    pub surface: Surface,
    pub offset_x: i32,
    pub offset_y: i32,
    pub src_doc_w: u32,
    pub src_doc_h: u32,
    pub dpi: f32,
    pub name: String,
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
    pub show_contextual_task_bar: bool,
    pub show_timeline: bool,
    pub timeline_frame_count: usize,
    pub active_timeline_frame: usize,
    pub timeline_fps: u32,
    pub timeline_playing: bool,
    pub show_rulers: bool,
    pub show_guides: bool,
    pub show_grid: bool,
    pub show_extras: bool,
    pub show_selection_edges: bool,
    pub show_pixel_grid: bool,
    pub show_layer_edges: bool,
    pub pattern_preview: bool,
    pub proof_colors: bool,
    pub proof_mode: russet_imaging::ProofSetupMode,
    pub gamut_warning: bool,
    pub show_snap: bool,
    pub quick_mask_mode: bool,
    pub scrubby_zoom: bool,
    pub open_as_tabs: bool,
    pub double_column_rail: bool,
    pub quick_compare: bool,
    pub quick_compare_split: f32,
    pub free_transform_active: bool,
    pub free_transform: Option<FreeTransformState>,
    pub type_edit: Option<TypeEditState>,
    pub pen_path: PenPathState,
    pub liquify_live: Option<LiquifyLiveState>,
    pub blur_gallery_pin: (f32, f32),
    pub color_samplers: Vec<Point2>,
    /// Persistent cyan Photoshop guides `(is_horizontal, doc_coord_px)`.
    pub guides: Vec<(bool, f32)>,
    pub status_message: String,
    pub active_dialog: Option<ActiveDialogState>,
    dialog_backup: Option<(usize, LayerId, Surface)>,
    layer_style_backup: Option<(
        usize,
        LayerId,
        Option<russet_core::LayerStyleSpec>,
        russet_core::LayerBlendingOptions,
        f32,
        BlendMode,
    )>,
    pub about_open: bool,
    pub show_home_screen: bool,
    pub new_doc_catalog: NewDocCatalog,
    pub recent_files: RecentFilesStore,
    pub next_untitled_counter: u32,
    pub channels_panel: ChannelsPanelState,
    pub actions_panel: ActionsPanelState,
    pub custom_gradient: Option<GradientDefinition>,
    pub plugin_manager: russet_scripting::PluginManager,
    pub script_host: Option<Arc<dyn russet_scripting::ScriptHostCallbacks>>,
    pub clipboard: Option<ClipboardLayer>,
    pub clipboard_revision: u64,
    pub style_clipboard: Option<russet_core::LayerStyleSpec>,
    pub engine_mode: russet_core::EngineMode,
    pub cursor_doc: Option<Point2>,
    pub pending_export_request: Option<PendingExportRequest>,
    pub last_active_viewport: Vec2,

    // Interactive gesture state
    modifiers: Modifiers,
    pointer_down: bool,
    last_pointer_screen: Option<Point2>,
    pub hovered_tab_uid: Option<u64>,
    marquee_drag: Option<MarqueeDrag>,
    lasso_points: Vec<Point2>,
    lasso_mode: SelectionCombineMode,
    drag_start_canvas: Option<Point2>,
    drag_cur_canvas: Option<Point2>,
    zoom_drag: Option<(Point2, f32, bool)>,
    move_origin: Option<(Point2, i32, i32, bool, bool)>, // (origin, start_ox, start_oy, duplicated, temp_cmd)
    sel_move_origin: Option<(Point2, SelectionMask)>,
    guide_drag: Option<(bool, f32)>, // (is_horizontal, doc_coord_px)
    brush_hud_drag: Option<(Point2, f32, f32)>, // (anchor_screen, start_size, start_hardness)
    eyedropper_ring_state: Option<([u8; 3], [u8; 3])>, // (sampled_rgb, prev_rgb)
    rotate_drag: Option<(Point2, f32)>, // (start_screen, start_rot_rad)
    solo_layer_backup: Option<Vec<(LayerId, bool)>>,
    stroke_active: bool,
    stroke_base_snapshot: Option<Arc<Surface>>,
    stroke_alpha_accum: Vec<f32>,
    last_paint_pos: Option<Point2>,
    last_brush_endpoint: Option<Point2>,
    brush_axis_lock: Option<bool>,
    clone_source: Option<Point2>,
    clone_offset: Option<Vec2>,
    panels_hidden_by_tab: Option<(bool, bool, bool)>,
    opacity_key_buf: Option<(u8, Instant)>,
}

/// Single button entry on the floating Photoshop-style Contextual Task Bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextualTaskBarItem {
    pub label: &'static str,
    pub command_id: &'static str,
    pub primary: bool,
}

impl RussetSession {
    /// Context-aware Photoshop 27.2.0 / Photato Contextual Task Bar actions for the active
    /// document, tool, selection, and layer mask state. Shared across macOS, Windows, and Linux.
    pub fn contextual_task_bar_items(&self) -> Vec<ContextualTaskBarItem> {
        if !self.show_contextual_task_bar || self.show_home_screen {
            return Vec::new();
        }
        let Some(tab) = self.active_tab_ref() else {
            return Vec::new();
        };
        if self.tool == ActiveTool::Crop {
            return vec![
                ContextualTaskBarItem {
                    label: "Crop to Selection",
                    command_id: "image.crop",
                    primary: true,
                },
                ContextualTaskBarItem {
                    label: "Trim",
                    command_id: "image.trim",
                    primary: false,
                },
                ContextualTaskBarItem {
                    label: "Canvas Size…",
                    command_id: "image.canvas_size",
                    primary: false,
                },
            ];
        }
        if tab.doc.selection.is_some() {
            return vec![
                ContextualTaskBarItem {
                    label: "Generative Fill…",
                    command_id: "ai.generative_fill",
                    primary: true,
                },
                ContextualTaskBarItem {
                    label: "Create Mask",
                    command_id: "ps.layer.layer_mask.reveal_selection",
                    primary: false,
                },
                ContextualTaskBarItem {
                    label: "Feather…",
                    command_id: "sel.feather",
                    primary: false,
                },
                ContextualTaskBarItem {
                    label: "Invert",
                    command_id: "sel.inverse",
                    primary: false,
                },
                ContextualTaskBarItem {
                    label: "Deselect",
                    command_id: "sel.deselect",
                    primary: false,
                },
            ];
        }
        if let Some(layer) = tab.doc.active_layer_id.and_then(|id| tab.doc.layer(id)) {
            if matches!(layer.content, LayerContent::Text(_)) {
                return vec![
                    ContextualTaskBarItem {
                        label: "Warp Text…",
                        command_id: "ps.type.warp_text",
                        primary: true,
                    },
                    ContextualTaskBarItem {
                        label: "Layer Style…",
                        command_id: "ps.layer.layer_style.blending_options",
                        primary: false,
                    },
                    ContextualTaskBarItem {
                        label: "Rasterize Type",
                        command_id: "ps.type.rasterize_type_layer",
                        primary: false,
                    },
                ];
            }
            if layer.mask.is_some() {
                return vec![
                    ContextualTaskBarItem {
                        label: "Generate Background…",
                        command_id: "ai.generate_image",
                        primary: true,
                    },
                    ContextualTaskBarItem {
                        label: "Select and Mask…",
                        command_id: "sel.select_and_mask",
                        primary: false,
                    },
                    ContextualTaskBarItem {
                        label: "Apply Mask",
                        command_id: "ps.layer.layer_mask.apply",
                        primary: false,
                    },
                    ContextualTaskBarItem {
                        label: "Delete Mask",
                        command_id: "ps.layer.layer_mask.delete",
                        primary: false,
                    },
                ];
            }
        }
        vec![
            ContextualTaskBarItem {
                label: "Select Subject",
                command_id: "ps.select.subject",
                primary: true,
            },
            ContextualTaskBarItem {
                label: "Remove Background",
                command_id: "ps.layer.remove_background",
                primary: false,
            },
            ContextualTaskBarItem {
                label: "Levels…",
                command_id: "adj.levels",
                primary: false,
            },
            ContextualTaskBarItem {
                label: "Camera Raw…",
                command_id: "ps.filter.camera_raw_filter",
                primary: false,
            },
        ]
    }
}

impl RussetSession {
    pub fn new(engine: Arc<ComputeEngine>) -> Self {
        russet_ai::register_neural_raw_enhance_hooks();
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
        let open_as_tabs = menu_prefs.open_as_tabs;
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
            show_contextual_task_bar: true,
            show_timeline: false,
            timeline_frame_count: 3,
            active_timeline_frame: 0,
            timeline_fps: 24,
            timeline_playing: false,
            show_rulers: false,
            show_guides: true,
            show_grid: false,
            show_extras: true,
            show_selection_edges: true,
            show_pixel_grid: false,
            show_layer_edges: false,
            pattern_preview: false,
            proof_colors: false,
            proof_mode: russet_imaging::ProofSetupMode::WorkingCmyk,
            gamut_warning: false,
            show_snap: true,
            quick_mask_mode: false,
            scrubby_zoom: true,
            open_as_tabs,
            double_column_rail: false,
            quick_compare: false,
            quick_compare_split: 0.5,
            free_transform_active: false,
            free_transform: None,
            type_edit: None,
            pen_path: PenPathState::default(),
            liquify_live: None,
            blur_gallery_pin: (0.5, 0.5),
            color_samplers: Vec::new(),
            guides: Vec::new(),
            status_message,
            active_dialog: None,
            dialog_backup: None,
            layer_style_backup: None,
            about_open: false,
            show_home_screen: true,
            new_doc_catalog: NewDocCatalog::load(),
            recent_files: RecentFilesStore::load(),
            next_untitled_counter: 1,
            channels_panel: ChannelsPanelState::default(),
            actions_panel: ActionsPanelState::default(),
            custom_gradient: None,
            plugin_manager: russet_scripting::PluginManager::new(),
            script_host: None,
            clipboard: None,
            clipboard_revision: 0,
            style_clipboard: None,
            engine_mode: russet_core::EngineMode::Photoshop2026Calibrated,
            cursor_doc: None,
            pending_export_request: None,
            last_active_viewport: Vec2::new(1000.0, 720.0),
            modifiers: Modifiers::default(),
            pointer_down: false,
            last_pointer_screen: None,
            hovered_tab_uid: None,
            marquee_drag: None,
            lasso_points: Vec::new(),
            lasso_mode: SelectionCombineMode::New,
            drag_start_canvas: None,
            drag_cur_canvas: None,
            zoom_drag: None,
            move_origin: None,
            sel_move_origin: None,
            guide_drag: None,
            brush_hud_drag: None,
            eyedropper_ring_state: None,
            rotate_drag: None,
            solo_layer_backup: None,
            stroke_active: false,
            stroke_base_snapshot: None,
            stroke_alpha_accum: Vec::new(),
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

    pub fn has_dirty_tabs(&self) -> bool {
        self.tabs.iter().any(|t| t.dirty)
    }

    pub fn cycle_tab(&mut self, delta: isize) {
        let len = self.tabs.len();
        if len <= 1 {
            return;
        }
        let next = ((self.active_tab as isize + delta).rem_euclid(len as isize)) as usize;
        self.active_tab = next;
    }

    pub fn is_home_visible(&self) -> bool {
        self.show_home_screen || self.tabs.is_empty()
    }

    pub fn set_home_visible(&mut self, show: bool) {
        self.show_home_screen = show || self.tabs.is_empty();
    }

    pub fn next_untitled_name(&self) -> String {
        format!("Untitled-{}", self.next_untitled_counter)
    }

    pub fn create_document_from_draft(&mut self, draft: &NewDocDraft) -> usize {
        let (w, h) = draft.pixel_dimensions();
        let depth = draft.depth.to_pixel_depth();
        let bg_rgba = draft.background_rgba(self.bg_color);
        let name = if draft.name.trim().is_empty() {
            self.next_untitled_name()
        } else {
            draft.name.trim().to_string()
        };
        if name.starts_with("Untitled-") {
            self.next_untitled_counter = self.next_untitled_counter.saturating_add(1);
        }
        let mut doc = Document::new(name, w.max(1), h.max(1));
        doc.dpi = draft.ppi() as f32;
        doc.color_mode = draft.color_mode.to_color_mode();
        doc.depth = depth;
        doc.engine_mode = self.engine_mode;
        let layer_name = if bg_rgba[3] == 0 {
            "Layer 1"
        } else {
            "Background"
        };
        let surf = Surface::filled(w.max(1), h.max(1), bg_rgba);
        let lid = doc.add_raster_layer(layer_name, surf, None);
        doc.active_layer_id = Some(lid);
        if draft.artboards {
            doc.artboards.push(Artboard {
                id: lid,
                name: "Artboard 1".to_string(),
                x: 0,
                y: 0,
                width: w.max(1),
                height: h.max(1),
                background: Pixel::new(
                    bg_rgba[0] as f32 / 255.0,
                    bg_rgba[1] as f32 / 255.0,
                    bg_rgba[2] as f32 / 255.0,
                    bg_rgba[3] as f32 / 255.0,
                ),
            });
        }
        let mut tab = DocTab::from_document(doc, None);
        tab.floating = !self.open_as_tabs;
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.show_home_screen = false;
        let rec = draft.to_custom_preset(&draft.name, false);
        self.new_doc_catalog.record_recent(rec);
        self.status_message = format!(
            "Created {}x{} px ({} ppi, {})",
            w,
            h,
            draft.ppi().round() as i32,
            draft.color_mode.label()
        );
        self.active_tab
    }

    pub fn add_document_tab(&mut self, mut doc: Document) -> usize {
        doc.engine_mode = self.engine_mode;
        let mut tab = DocTab::from_document(doc, None);
        tab.floating = !self.open_as_tabs;
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.show_home_screen = false;
        self.active_tab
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
        doc.engine_mode = self.engine_mode;
        let layer_name = if bg_rgba[3] == 0 {
            "Layer 1"
        } else {
            "Background"
        };
        let mut surf = Surface::filled(width.max(1), height.max(1), bg_rgba);
        if depth != PixelDepth::U8 {
            let enc = if depth == PixelDepth::F32 {
                ColorEncoding::LinearRgb
            } else {
                ColorEncoding::SRgb
            };
            surf = surf.converted(depth, enc);
        }
        let lid = doc.add_raster_layer(layer_name, surf, None);
        doc.active_layer_id = Some(lid);
        let mut tab = DocTab::from_document(doc, None);
        tab.floating = !self.open_as_tabs;
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.show_home_screen = false;
        self.status_message = format!("Created {}x{} document", width, height);
        self.active_tab
    }

    /// Unified file opener for Desktop/Dock icon drag-and-drop, Finder Open With, CLI args,
    /// and File > Open: routes documents, images, RAW, scripts (.jsx/.js/.jsxbin), actions (.atn),
    /// plugins (.8bf/.plugin/.ccx/manifest.json), presets (.aco/.ase/.acb/.abr/.grd/.pat),
    /// 3D LUTs (.cube/.3dl/.look/.csp), and ICC profiles (.icc/.icm).
    pub fn open_any_external_file(&mut self, path: &Path) -> UpdateHints {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        let file_name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());

        match ext.as_str() {
            "jsx" | "jsxbin" | "js" => return self.run_extendscript_file(path),
            "atn" => return self.actions_load_atn_file(path),
            "8bf" | "plugin" | "ccx" => return self.load_and_run_plugin_file(path),
            "json" if file_name.eq_ignore_ascii_case("manifest.json") => {
                return self.load_and_run_plugin_file(path);
            }
            "aco" => {
                match std::fs::read(path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| russet_io::decode_aco(&b).map_err(|e| format!("{e}")))
                {
                    Ok(swatches) => {
                        if let Some(first) = swatches.first() {
                            self.fg_color = first.rgb;
                        }
                        self.status_message =
                            format!("Loaded {} swatch(es) from {file_name}", swatches.len());
                    }
                    Err(e) => {
                        self.status_message = format!("Failed to load {file_name}: {e}");
                    }
                }
                return UpdateHints::all();
            }
            "ase" => {
                match std::fs::read(path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| russet_io::decode_ase(&b).map_err(|e| format!("{e}")))
                {
                    Ok(swatches) => {
                        if let Some(first) = swatches.first() {
                            self.fg_color = first.rgb;
                        }
                        self.status_message =
                            format!("Loaded {} swatch(es) from {file_name}", swatches.len());
                    }
                    Err(e) => {
                        self.status_message = format!("Failed to load {file_name}: {e}");
                    }
                }
                return UpdateHints::all();
            }
            "acb" => {
                match std::fs::read(path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| russet_io::presets::decode_acb(&b).map_err(|e| format!("{e}")))
                {
                    Ok(book) => {
                        if let Some(first) = book.entries.first() {
                            self.fg_color = first.rgb;
                        }
                        self.status_message = format!(
                            "Loaded Color Book '{}' ({} colors)",
                            book.title,
                            book.entries.len()
                        );
                    }
                    Err(e) => {
                        self.status_message = format!("Failed to load {file_name}: {e}");
                    }
                }
                return UpdateHints::all();
            }
            "abr" => {
                match std::fs::read(path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| russet_io::decode_abr(&b).map_err(|e| format!("{e}")))
                {
                    Ok(brushes) => {
                        if let Some(first) = brushes.first() {
                            self.brush.size = first.diameter.clamp(1.0, 2000.0);
                            self.brush.hardness = first.hardness.clamp(0.0, 1.0);
                        }
                        self.status_message =
                            format!("Loaded {} brush(es) from {file_name}", brushes.len());
                    }
                    Err(e) => {
                        self.status_message = format!("Failed to load {file_name}: {e}");
                    }
                }
                return UpdateHints::all();
            }
            "grd" => {
                match std::fs::read(path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| russet_io::decode_grd(&b).map_err(|e| format!("{e}")))
                {
                    Ok(grads) => {
                        self.status_message =
                            format!("Loaded {} gradient(s) from {file_name}", grads.len());
                    }
                    Err(e) => {
                        self.status_message = format!("Failed to load {file_name}: {e}");
                    }
                }
                return UpdateHints::all();
            }
            "pat" => {
                match std::fs::read(path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| russet_io::decode_pat(&b).map_err(|e| format!("{e}")))
                {
                    Ok(pats) => {
                        self.status_message =
                            format!("Loaded {} pattern(s) from {file_name}", pats.len());
                    }
                    Err(e) => {
                        self.status_message = format!("Failed to load {file_name}: {e}");
                    }
                }
                return UpdateHints::all();
            }
            "cube" | "3dl" | "look" | "csp" => {
                match std::fs::read_to_string(path)
                    .map_err(|e| e.to_string())
                    .and_then(|txt| {
                        russet_io::parse_lut_auto(&txt, &file_name).map_err(|e| format!("{e}"))
                    }) {
                    Ok(lut) => {
                        let title = lut.title().to_string();
                        let gsz = lut.grid_size();
                        let tab_idx = self.active_tab;
                        if let Some(tab) = self.tabs.get_mut(tab_idx) {
                            let active_id = tab.doc.active_layer_id;
                            let target_id =
                                active_id.or_else(|| tab.doc.layers.first().map(|l| l.id));
                            if let Some(layer) = target_id.and_then(|id| tab.doc.layer_mut(id)) {
                                if let LayerContent::Raster(ref mut surf_arc) = layer.content {
                                    let surf = Arc::make_mut(surf_arc);
                                    russet_io::apply_color_lut(surf, &lut, 1.0);
                                    tab.commit_state(format!("Apply 3D LUT: {title}"));
                                    self.status_message =
                                        format!("Applied 3D LUT '{title}' ({gsz}^3)");
                                } else {
                                    self.status_message = format!(
                                        "Loaded 3D LUT '{title}' ({gsz}^3); select a raster layer to apply"
                                    );
                                }
                            }
                        } else {
                            self.status_message = format!(
                                "Validated 3D LUT '{title}' ({gsz}^3); open an image to apply"
                            );
                        }
                    }
                    Err(e) => {
                        self.status_message = format!("Failed to load LUT {file_name}: {e}");
                    }
                }
                return UpdateHints::all();
            }
            "icc" | "icm" => {
                match std::fs::read(path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| {
                        russet_io::parse_icc_profile(&b, None)
                            .map(|p| (b, p))
                            .map_err(|e| format!("{e}"))
                    }) {
                    Ok((bytes, prof)) => {
                        let desc = prof
                            .description
                            .clone()
                            .unwrap_or_else(|| file_name.clone());
                        if let Some(tab) = self.active_tab_mut() {
                            tab.doc.icc_profile = Some(Arc::new(bytes));
                            tab.commit_state(format!("Assign ICC Profile: {desc}"));
                        }
                        self.status_message = format!("Loaded ICC color profile '{desc}'");
                    }
                    Err(e) => {
                        self.status_message =
                            format!("Failed to load ICC profile {file_name}: {e}");
                    }
                }
                return UpdateHints::all();
            }
            _ => {}
        }

        if let Err(e) = self.open_file(path) {
            self.status_message = format!("Failed to open {file_name}: {e}");
        }
        UpdateHints::all()
    }

    pub fn open_file(&mut self, path: &Path) -> Result<usize, String> {
        let doc = open_document(path).map_err(|e| format!("{e}"))?;
        let (w, h) = (doc.width, doc.height);
        let mut tab = DocTab::from_document(doc, Some(path.to_path_buf()));
        tab.floating = !self.open_as_tabs;
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.show_home_screen = false;
        self.recent_files.record(path, w, h);
        self.status_message = format!(
            "Opened {}",
            path.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string())
        );
        Ok(self.active_tab)
    }

    pub fn save_active_to(&mut self, path: &Path) -> Result<(), String> {
        let (w, h) = {
            let tab = self
                .active_tab_mut()
                .ok_or_else(|| "No active document".to_string())?;
            save_document(&tab.doc, path).map_err(|e| format!("{e}"))?;
            tab.file_path = Some(path.to_path_buf());
            tab.dirty = false;
            (tab.doc.width, tab.doc.height)
        };
        self.recent_files.record(path, w, h);
        self.status_message = format!("Saved {}", path.display());
        Ok(())
    }

    /// Exports the active document to `path`, applying optional Export As `scale_pct` without
    /// altering the active document's file path or dirty state (Photoshop Export As semantics).
    pub fn export_active_to(&mut self, path: &Path, scale_pct: f32) -> Result<(), String> {
        self.export_active_with_request(
            path,
            &PendingExportRequest {
                format_ext: path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("png")
                    .to_string(),
                quality: self.menu_prefs.quick_export_quality,
                scale_pct,
                convert_srgb: self.menu_prefs.quick_export_srgb,
                pdf_x_standard: None,
            },
        )
    }

    pub fn export_active_with_request(
        &mut self,
        path: &Path,
        req: &PendingExportRequest,
    ) -> Result<(), String> {
        let (w, h) = {
            let tab = self
                .active_tab_ref()
                .ok_or_else(|| "No active document".to_string())?;
            let comp = composite_document(&tab.doc).map_err(|e| e.to_string())?;
            let scaled = if (req.scale_pct - 100.0).abs() > 0.5 {
                let nw = ((tab.doc.width as f32 * req.scale_pct / 100.0).round() as u32).max(1);
                let nh = ((tab.doc.height as f32 * req.scale_pct / 100.0).round() as u32).max(1);
                russet_imaging::resize(&comp, nw, nh, russet_imaging::ResamplingMethod::Bicubic)
                    .map_err(|e| e.to_string())?
            } else {
                comp
            };
            let dims = (scaled.width(), scaled.height());
            if let Some(pdf_x_std) = req.pdf_x_standard {
                let press = match pdf_x_std {
                    russet_io::PdfXStandard::PdfX4 => russet_io::PressProfile::Fogra39,
                    _ => russet_io::PressProfile::SwopV2,
                };
                let pdf_bytes = russet_io::encode_pdf_x(
                    &scaled,
                    &russet_io::PdfXExportOptions {
                        standard: pdf_x_std,
                        press_profile: press,
                        dpi: tab.doc.dpi,
                        bleed_mm: 3.0,
                        title: tab.doc.name.clone(),
                        ..Default::default()
                    },
                )
                .map_err(|e| format!("{e}"))?;
                std::fs::write(path, pdf_bytes).map_err(|e| format!("{e}"))?;
            } else if (req.scale_pct - 100.0).abs() > 0.5 {
                let mut export_doc = Document::new(&tab.doc.name, dims.0, dims.1);
                export_doc.depth = scaled.depth();
                export_doc.layers[0].content = LayerContent::Raster(Arc::new(scaled));
                save_document(&export_doc, path).map_err(|e| format!("{e}"))?;
            } else {
                save_document(&tab.doc, path).map_err(|e| format!("{e}"))?;
            }
            dims
        };
        self.recent_files.record(path, w, h);
        self.status_message = format!("Exported {}", path.display());
        Ok(())
    }

    /// Returns `true` when the user is actively dragging a layer with the Move tool (or Cmd-drag).
    pub fn is_moving_layer(&self) -> bool {
        self.move_origin.is_some()
    }

    /// Photoshop cross-document Move Tool drag-and-drop: restores the dragged layer's original
    /// position in `src_tab` and composites a copy into `dst_tab` centered at `drop_canvas_pt`
    /// (or centered in `dst_tab` when `center_in_doc` / Shift is held).
    pub fn move_layer_to_document(
        &mut self,
        src_tab: usize,
        dst_tab: usize,
        drop_canvas_pt: Point2,
        center_in_doc: bool,
    ) -> UpdateHints {
        self.pointer_down = false;
        let Some((_, start_ox, start_oy, dup, _)) = self.move_origin.take() else {
            return UpdateHints::default();
        };
        if src_tab == dst_tab || src_tab >= self.tabs.len() || dst_tab >= self.tabs.len() {
            return UpdateHints::all();
        }
        let (src_name, mut cloned_layer) = {
            let src = &mut self.tabs[src_tab];
            let Some(aid) = src.doc.active_layer_id else {
                return UpdateHints::all();
            };
            let Some(layer) = src.doc.layer(aid).cloned() else {
                return UpdateHints::all();
            };
            if dup {
                // Option-drag created a temporary duplicate in source; remove it cleanly.
                if let Some(pos) = src.doc.layers.iter().position(|l| l.id == aid) {
                    src.doc.layers.remove(pos);
                    src.doc.active_layer_id =
                        src.doc.layers.get(pos.saturating_sub(1)).map(|l| l.id);
                    src.doc.revision += 1;
                }
            } else if let Some(l_mut) = src.doc.layer_mut(aid) {
                l_mut.offset_x = start_ox;
                l_mut.offset_y = start_oy;
                src.doc.revision += 1;
            }
            (src.doc.name.clone(), layer)
        };

        let (lw, lh) = cloned_layer
            .raster_surface()
            .map(|s| (s.width() as f32, s.height() as f32))
            .unwrap_or_else(|| {
                let s = &self.tabs[src_tab];
                (s.doc.width as f32, s.doc.height as f32)
            });

        let dst = &mut self.tabs[dst_tab];
        let new_id = dst.doc.alloc_layer_id();
        cloned_layer.id = new_id;
        cloned_layer.is_background = false;
        cloned_layer.locks = Default::default();
        if cloned_layer.name == "Background" {
            cloned_layer.name = src_name.clone();
        }
        if center_in_doc {
            cloned_layer.offset_x = ((dst.doc.width as f32 - lw) * 0.5).round() as i32;
            cloned_layer.offset_y = ((dst.doc.height as f32 - lh) * 0.5).round() as i32;
        } else {
            cloned_layer.offset_x = (drop_canvas_pt.x - lw * 0.5).round() as i32;
            cloned_layer.offset_y = (drop_canvas_pt.y - lh * 0.5).round() as i32;
        }
        let insert_idx = dst
            .doc
            .active_layer_id
            .and_then(|aid| dst.doc.layers.iter().position(|l| l.id == aid))
            .map(|i| i + 1)
            .unwrap_or(dst.doc.layers.len());
        dst.doc.layers.insert(insert_idx, cloned_layer);
        dst.doc.active_layer_id = Some(new_id);
        dst.selected_layers.clear();
        dst.selected_layers.insert(new_id);
        dst.commit_state(format!("Drop Layer from {src_name}"));
        self.active_tab = dst_tab;
        self.status_message = format!(
            "Dropped layer from \"{src_name}\" into \"{}\"",
            self.tabs[dst_tab].doc.name
        );
        UpdateHints::all()
    }

    /// Moves docked tab `uid` by `step` (`-1` = left, `+1` = right) among docked tabs.
    pub fn shift_docked_tab(&mut self, uid: u64, step: isize) -> bool {
        let Some(pos) = self.tabs.iter().position(|t| t.uid == uid && !t.floating) else {
            return false;
        };
        let docked_indices: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.floating)
            .map(|(i, _)| i)
            .collect();
        let Some(dpos) = docked_indices.iter().position(|&i| i == pos) else {
            return false;
        };
        let next_dpos = (dpos as isize + step).clamp(0, docked_indices.len() as isize - 1) as usize;
        if next_dpos == dpos {
            return false;
        }
        let target = docked_indices[next_dpos];
        let active_uid = self.tabs.get(self.active_tab).map(|t| t.uid);
        let tab = self.tabs.remove(pos);
        self.tabs.insert(target, tab);
        if let Some(auid) = active_uid {
            if let Some(new_active) = self.tabs.iter().position(|t| t.uid == auid) {
                self.active_tab = new_active;
            }
        }
        true
    }

    pub fn close_tab_force(&mut self, idx: usize) {
        if idx < self.tabs.len() {
            self.tabs.remove(idx);
            if self.active_tab >= self.tabs.len() && !self.tabs.is_empty() {
                self.active_tab = self.tabs.len() - 1;
            }
            if self.tabs.is_empty() {
                self.show_home_screen = true;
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

    /// Exact Adobe Photoshop 27.2 Toolbar click semantics:
    /// - Single click: selects the group's remembered tool (keeps current tool active if already in group)
    /// - Option/Alt + Click: cycles through sub-tools inside the group
    /// - Double-click Hand -> Fit on Screen (⌘0); Double-click Zoom -> 100% (⌘1); Double-click Rotate -> Reset 0°
    pub fn on_toolbar_tool_click(
        &mut self,
        group_idx: usize,
        option_held: bool,
        click_count: u8,
        viewport: Vec2,
    ) -> UpdateHints {
        let Some(group) = ActiveTool::GROUPS.get(group_idx) else {
            return UpdateHints::default();
        };
        let current = self.tool;
        let next = if option_held && group.len() > 1 {
            if let Some(pos) = group.iter().position(|&t| t == current) {
                group[(pos + 1) % group.len()]
            } else {
                let rem = self
                    .remembered_tools
                    .get(&group_idx)
                    .copied()
                    .unwrap_or(group[0]);
                let pos = group.iter().position(|&t| t == rem).unwrap_or(0);
                group[(pos + 1) % group.len()]
            }
        } else if group.contains(&current) {
            current
        } else {
            self.remembered_tools
                .get(&group_idx)
                .copied()
                .unwrap_or(group[0])
        };
        self.select_tool(next);

        if click_count >= 2 {
            match next {
                ActiveTool::Hand => {
                    self.fit_tab_to_viewport(self.active_tab, viewport);
                    self.status_message = "Fit on Screen (Double-click Hand)".into();
                }
                ActiveTool::Zoom => {
                    if let Some(tab) = self.active_tab_mut() {
                        tab.zoom = 1.0;
                        tab.pan = Vec2::ZERO;
                    }
                    self.status_message = "100% Actual Pixels (Double-click Zoom)".into();
                }
                ActiveTool::RotateView => {
                    if let Some(tab) = self.active_tab_mut() {
                        tab.view_rotation_rad = 0.0;
                    }
                    self.status_message = "View Rotation Reset to 0°".into();
                }
                _ => {}
            }
        }
        UpdateHints {
            redraw_canvas: true,
            update_cursor: true,
            sync_panels: true,
            sync_tabs: click_count >= 2,
            ..Default::default()
        }
    }

    /// Adobe Photoshop `Option/Alt + Click` on a Layer Eye icon:
    /// hides all other layers to solo the clicked layer; Option+Click again restores prior visibilities.
    pub fn solo_layer_visibility(&mut self, target_id: LayerId) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let others_all_hidden = tab
            .doc
            .layers
            .iter()
            .filter(|l| l.id != target_id)
            .all(|l| !l.visible);
        let target_visible = tab
            .doc
            .layers
            .iter()
            .find(|l| l.id == target_id)
            .map(|l| l.visible)
            .unwrap_or(false);
        if others_all_hidden && target_visible {
            if let Some(backup) = self.solo_layer_backup.take() {
                for (lid, vis) in backup {
                    if let Some(l) = tab.doc.layer_mut(lid) {
                        l.visible = vis;
                    }
                }
            } else {
                for l in &mut tab.doc.layers {
                    l.visible = true;
                }
            }
            tab.doc.revision += 1;
            self.status_message = "Restored all layer visibilities".into();
        } else {
            self.solo_layer_backup =
                Some(tab.doc.layers.iter().map(|l| (l.id, l.visible)).collect());
            for l in &mut tab.doc.layers {
                l.visible = l.id == target_id;
            }
            tab.doc.revision += 1;
            self.status_message = "Soloed layer (Option+Click eye again to restore)".into();
        }
    }

    /// Adobe Photoshop `Cmd/Option + Click` on New Layer (`+`) inserts a new transparent layer BELOW active.
    pub fn add_layer_below_active(&mut self) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let idx = tab
            .doc
            .active_layer_id
            .and_then(|aid| tab.doc.layers.iter().position(|l| l.id == aid))
            .unwrap_or(0);
        let name = format!("Layer {}", tab.doc.layers.len() + 1);
        let surf = Surface::filled(tab.doc.width, tab.doc.height, [0, 0, 0, 0]);
        let lid = tab.doc.add_raster_layer(name, surf, None);
        if let Some(new_layer) = tab.doc.layers.pop() {
            let insert_at = idx.min(tab.doc.layers.len());
            tab.doc.layers.insert(insert_at, new_layer);
        }
        tab.doc.active_layer_id = Some(lid);
        tab.selected_layers.clear();
        tab.selected_layers.insert(lid);
        tab.commit_state("New Layer Below");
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
        let has_sel = self
            .active_tab_ref()
            .is_some_and(|t| t.doc.selection.is_some());
        if has_sel {
            // Photoshop Layer via Copy (Cmd+J with active selection): copy ONLY selected pixels
            // onto a new raster layer at the exact same position and clear the selection.
            let prev_clip = self.clipboard.clone();
            let copied = self.copy_selection(false);
            if copied {
                let pasted = self.paste_clipboard_named(true, "Layer via Copy");
                self.clipboard = prev_clip;
                if pasted.is_some() {
                    return pasted;
                }
            } else {
                self.clipboard = prev_clip;
            }
        }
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

    /// Copies the active selection (or full active layer if no selection) into `self.clipboard`.
    /// When `merged == true`, samples the full document composite (Photoshop Copy Merged `⇧⌘C`).
    pub fn copy_selection(&mut self, merged: bool) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let doc_w = tab.doc.width;
        let doc_h = tab.doc.height;
        let doc_dpi = if tab.doc.dpi.is_finite() && tab.doc.dpi > 0.0 {
            tab.doc.dpi
        } else {
            72.0
        };
        let sel = tab.doc.selection.clone();

        let (src_surf, src_ox, src_oy, base_name) = if merged {
            let Some(comp) = tab.ensure_composite_rgba8().cloned() else {
                return false;
            };
            (comp, 0i32, 0i32, "Merged".to_string())
        } else {
            let Some(aid) = tab.doc.active_layer_id else {
                return false;
            };
            let Some(layer) = tab.doc.layer(aid) else {
                return false;
            };
            let name = layer.name.clone();
            let (ox, oy) = (layer.offset_x, layer.offset_y);
            let surf = match layer.raster_surface() {
                Some(s) => {
                    if s.depth() == PixelDepth::U8 {
                        s.clone()
                    } else {
                        s.converted(PixelDepth::U8, ColorEncoding::SRgb)
                    }
                }
                None => match tab.ensure_composite_rgba8().cloned() {
                    Some(c) => c,
                    None => return false,
                },
            };
            (surf, ox, oy, name)
        };

        let (sw, sh) = (src_surf.width(), src_surf.height());
        let src_bytes = src_surf.bytes();

        if let Some(mask) = sel {
            let mut min_x = u32::MAX;
            let mut min_y = u32::MAX;
            let mut max_x = 0u32;
            let mut max_y = 0u32;
            for y in 0..mask.height {
                let row_off = (y * mask.width) as usize;
                for x in 0..mask.width {
                    if mask.coverage[row_off + x as usize] > 0 {
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                }
            }
            if min_x > max_x || min_y > max_y {
                self.status_message = "Nothing selected to copy".into();
                return false;
            }
            let bw = max_x - min_x + 1;
            let bh = max_y - min_y + 1;
            let mut out = vec![0u8; (bw as usize) * (bh as usize) * 4];
            let mut trim_min_x = bw;
            let mut trim_min_y = bh;
            let mut trim_max_x = 0u32;
            let mut trim_max_y = 0u32;
            let mut any_opaque = false;
            for dy in 0..bh {
                let doc_y = min_y + dy;
                let sy = doc_y as i32 - src_oy;
                if sy < 0 || sy >= sh as i32 {
                    continue;
                }
                for dx in 0..bw {
                    let doc_x = min_x + dx;
                    let sx = doc_x as i32 - src_ox;
                    if sx < 0 || sx >= sw as i32 {
                        continue;
                    }
                    let cov = mask.coverage[(doc_y * mask.width + doc_x) as usize] as u16;
                    if cov == 0 {
                        continue;
                    }
                    let sp = ((sy as u32 * sw + sx as u32) as usize) * 4;
                    let a = ((src_bytes[sp + 3] as u16 * cov + 127) / 255) as u8;
                    if a == 0 {
                        continue;
                    }
                    let dp = ((dy * bw + dx) as usize) * 4;
                    out[dp] = src_bytes[sp];
                    out[dp + 1] = src_bytes[sp + 1];
                    out[dp + 2] = src_bytes[sp + 2];
                    out[dp + 3] = a;
                    any_opaque = true;
                    trim_min_x = trim_min_x.min(dx);
                    trim_min_y = trim_min_y.min(dy);
                    trim_max_x = trim_max_x.max(dx);
                    trim_max_y = trim_max_y.max(dy);
                }
            }
            if !any_opaque {
                self.status_message = "Selected area is empty".into();
                return false;
            }
            let tw = trim_max_x - trim_min_x + 1;
            let th = trim_max_y - trim_min_y + 1;
            let final_bytes = if trim_min_x == 0 && trim_min_y == 0 && tw == bw && th == bh {
                out
            } else {
                let mut trimmed = vec![0u8; (tw as usize) * (th as usize) * 4];
                for y in 0..th {
                    let src_off = (((trim_min_y + y) * bw + trim_min_x) as usize) * 4;
                    let dst_off = ((y * tw) as usize) * 4;
                    trimmed[dst_off..dst_off + (tw as usize) * 4]
                        .copy_from_slice(&out[src_off..src_off + (tw as usize) * 4]);
                }
                trimmed
            };
            let Ok(crop) = Surface::from_rgba8(tw, th, final_bytes) else {
                return false;
            };
            self.clipboard = Some(ClipboardLayer {
                surface: crop,
                offset_x: (min_x + trim_min_x) as i32,
                offset_y: (min_y + trim_min_y) as i32,
                src_doc_w: doc_w,
                src_doc_h: doc_h,
                dpi: doc_dpi,
                name: base_name,
            });
            self.clipboard_revision = self.clipboard_revision.wrapping_add(1);
            self.status_message = format!("Copied {tw}×{th} px selection to clipboard");
            true
        } else {
            self.clipboard = Some(ClipboardLayer {
                surface: src_surf,
                offset_x: src_ox,
                offset_y: src_oy,
                src_doc_w: doc_w,
                src_doc_h: doc_h,
                dpi: doc_dpi,
                name: base_name,
            });
            self.clipboard_revision = self.clipboard_revision.wrapping_add(1);
            self.status_message = format!("Copied {sw}×{sh} px layer to clipboard");
            true
        }
    }

    /// Cuts the active selection (or full active layer) to the clipboard and clears the source pixels.
    pub fn cut_selection(&mut self) -> bool {
        if !self.copy_selection(false) {
            return false;
        }
        self.clear_selection_pixels();
        self.status_message = "Cut selection to clipboard".into();
        true
    }

    /// Injects an image decoded from the OS system clipboard (exact pixel dimensions & DPI).
    pub fn set_external_clipboard(&mut self, surface: Surface, dpi: f32) {
        let w = surface.width();
        let h = surface.height();
        self.clipboard = Some(ClipboardLayer {
            surface,
            offset_x: 0,
            offset_y: 0,
            src_doc_w: w,
            src_doc_h: h,
            dpi: if dpi.is_finite() && dpi > 0.0 {
                dpi
            } else {
                72.0
            },
            name: "Clipboard".to_string(),
        });
    }

    /// Creates a new document sized to the exact pixel dimensions and DPI of the current clipboard,
    /// placing the copied pixels directly on Layer 1 (exact Photoshop / Photato `New from Clipboard`).
    pub fn new_document_from_clipboard(&mut self) -> Option<usize> {
        let cb = self.clipboard.clone()?;
        let w = cb.surface.width().max(1);
        let h = cb.surface.height().max(1);
        let dpi = if cb.dpi.is_finite() && cb.dpi > 0.0 {
            cb.dpi
        } else {
            72.0
        };
        let name = self.next_untitled_name();
        let mut doc = Document::new_with_format(
            name,
            w,
            h,
            russet_core::ColorMode::Rgb,
            PixelDepth::U8,
            ColorEncoding::SRgb,
        );
        doc.dpi = dpi;
        let surf = if cb.surface.depth() == PixelDepth::U8 {
            cb.surface
        } else {
            cb.surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
        };
        let lid = doc.add_raster_layer("Layer 1", surf, None);
        doc.active_layer_id = Some(lid);
        let mut tab = DocTab::from_document(doc, None);
        tab.floating = !self.open_as_tabs;
        tab.dirty = true;
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;
        self.show_home_screen = false;
        self.status_message = format!("Created {w}×{h} px document from clipboard");
        Some(self.active_tab)
    }

    /// Pastes `self.clipboard` onto a brand-new raster layer directly above the active layer
    /// and clears any active marching ants selection (exact Photoshop `⌘V` / `⇧⌘V` behavior).
    pub fn paste_clipboard(&mut self, in_place: bool) -> Option<LayerId> {
        self.paste_clipboard_named(in_place, "Paste")
    }

    fn paste_clipboard_named(&mut self, in_place: bool, history_label: &str) -> Option<LayerId> {
        let Some(cb) = self.clipboard.clone() else {
            self.status_message = "Clipboard is empty".into();
            return None;
        };
        let tab = self.active_tab_mut()?;
        let (doc_w, doc_h) = (tab.doc.width, tab.doc.height);
        let (cw, ch) = (cb.surface.width(), cb.surface.height());
        let src_bytes = cb.surface.bytes();

        let (dest_x, dest_y) = if in_place || (cb.src_doc_w == doc_w && cb.src_doc_h == doc_h) {
            (cb.offset_x, cb.offset_y)
        } else {
            (
                (doc_w as i32 - cw as i32) / 2,
                (doc_h as i32 - ch as i32) / 2,
            )
        };

        let mut layer_rgba = vec![0u8; (doc_w as usize) * (doc_h as usize) * 4];
        for sy in 0..ch {
            let dy = dest_y + sy as i32;
            if dy < 0 || dy >= doc_h as i32 {
                continue;
            }
            for sx in 0..cw {
                let dx = dest_x + sx as i32;
                if dx < 0 || dx >= doc_w as i32 {
                    continue;
                }
                let sp = ((sy * cw + sx) as usize) * 4;
                let dp = ((dy as u32 * doc_w + dx as u32) as usize) * 4;
                layer_rgba[dp..dp + 4].copy_from_slice(&src_bytes[sp..sp + 4]);
            }
        }
        let pasted_surf = Surface::from_rgba8(doc_w, doc_h, layer_rgba).ok()?;
        let n = tab.doc.layers.len() + 1;
        let new_id = tab.doc.alloc_layer_id();
        let insert_idx = tab
            .doc
            .active_layer_id
            .and_then(|aid| tab.doc.layers.iter().position(|l| l.id == aid))
            .map(|i| i + 1)
            .unwrap_or(tab.doc.layers.len());
        let new_layer = russet_core::Layer::with_id(
            new_id,
            format!("Layer {n}"),
            LayerContent::Raster(Arc::new(pasted_surf)),
        );
        tab.doc.layers.insert(insert_idx, new_layer);
        tab.doc.active_layer_id = Some(new_id);
        tab.selected_layers.clear();
        tab.selected_layers.insert(new_id);
        // Clear marching ants after pasting onto the new layer (standard Photoshop behavior).
        if let Some(prev) = tab.doc.selection.take() {
            tab.last_selection = Some((*prev).clone());
        }
        tab.selection_contour.clear();
        tab.contour_ptr = 0;
        tab.commit_state(history_label);
        self.status_message = format!("Pasted {cw}×{ch} px onto Layer {n}");
        Some(new_id)
    }

    pub fn delete_active_layer(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        if tab.doc.layers.len() <= 1 {
            return false;
        }
        let mut to_delete: HashSet<LayerId> = tab.selected_layers.clone();
        if to_delete.is_empty() {
            if let Some(aid) = tab.doc.active_layer_id {
                to_delete.insert(aid);
            }
        }
        to_delete.retain(|id| tab.doc.layers.iter().any(|l| l.id == *id));
        if to_delete.is_empty() {
            return false;
        }
        // Keep at least one layer in the document (Photoshop invariant).
        if to_delete.len() >= tab.doc.layers.len() {
            let keep_id = tab.doc.layers[0].id;
            to_delete.remove(&keep_id);
        }
        if to_delete.is_empty() {
            return false;
        }
        let anchor_pos = tab
            .doc
            .active_layer_id
            .and_then(|aid| tab.doc.layers.iter().position(|l| l.id == aid))
            .unwrap_or(0);
        let deleted_count = to_delete.len();
        tab.doc.layers.retain(|l| !to_delete.contains(&l.id));
        tab.selected_layers.clear();
        if !tab.doc.layers.is_empty() {
            let next_i = anchor_pos.min(tab.doc.layers.len() - 1);
            let next_id = tab.doc.layers[next_i].id;
            tab.doc.active_layer_id = Some(next_id);
            tab.selected_layers.insert(next_id);
        } else {
            tab.doc.active_layer_id = None;
        }
        let label = if deleted_count > 1 {
            format!("Delete {deleted_count} Layers")
        } else {
            "Delete Layer".to_string()
        };
        tab.commit_state(label);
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

    pub fn set_layer_fill_opacity(&mut self, id: LayerId, fill_opacity: f32) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(l) = tab.doc.layer_mut(id) {
                let fo = fill_opacity.clamp(0.0, 1.0);
                l.blending.fill_opacity = fo;
                if let Some(st) = l.styles.as_mut() {
                    st.fill_opacity = fo;
                }
                tab.doc.revision += 1;
                tab.dirty = true;
            }
        }
    }

    pub fn stamp_down(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        if let Some(comp) = tab.ensure_composite_rgba8().cloned() {
            let new_id = tab.doc.add_raster_layer("Stamped Layer", comp, None);
            tab.doc.active_layer_id = Some(new_id);
            tab.selected_layers.clear();
            tab.selected_layers.insert(new_id);
            tab.commit_state("Stamp Down");
            self.status_message = "Stamped active composite onto new layer".into();
            return true;
        }
        false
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
        tab.editing_mask = false;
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
            tab.editing_mask = false;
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
        self.marquee_drag = None;
        self.lasso_points.clear();
        self.sel_move_origin = None;
        if let Some(tab) = self.active_tab_mut() {
            let had_sel = tab.doc.selection.is_some() || !tab.selection_contour.is_empty();
            if let Some(sel) = tab.doc.selection.take() {
                tab.last_selection = Some((*sel).clone());
            }
            tab.selection_contour.clear();
            tab.contour_ptr = 0;
            if had_sel {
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
        let (ox, oy) = self
            .active_tab_ref()
            .and_then(|t| {
                t.doc
                    .active_layer_id
                    .and_then(|aid| t.doc.layer(aid))
                    .map(|l| (l.offset_x, l.offset_y))
            })
            .unwrap_or((0, 0));
        self.apply_active_layer_op("Clear", move |_, s| {
            if s.depth() == PixelDepth::U8 {
                let (w, h) = (s.width(), s.height());
                let b = s.bytes_mut();
                for y in 0..h {
                    for x in 0..w {
                        let clear_w = sel
                            .as_ref()
                            .map(|m| {
                                let mx = x as i32 + ox;
                                let my = y as i32 + oy;
                                if mx >= 0
                                    && my >= 0
                                    && (mx as u32) < m.width
                                    && (my as u32) < m.height
                                {
                                    m.coverage[(my as u32 * m.width + mx as u32) as usize]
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
        match &mut layer.content {
            LayerContent::Raster(ref mut arc_surf) => {
                let surf = Arc::make_mut(arc_surf);
                if surf.depth() == PixelDepth::U8 {
                    op(&engine, surf);
                } else {
                    let orig_depth = surf.depth();
                    let orig_enc = surf.color_encoding();
                    let mut s8 = surf.converted(PixelDepth::U8, ColorEncoding::SRgb);
                    op(&engine, &mut s8);
                    *surf = s8.converted(orig_depth, orig_enc);
                }
                tab.commit_state(label);
                return true;
            }
            LayerContent::PagedRaster(ref mut arc_paged) => {
                if let Ok(mut dense) = arc_paged.to_dense() {
                    if dense.depth() == PixelDepth::U8 {
                        op(&engine, &mut dense);
                    } else {
                        let orig_depth = dense.depth();
                        let orig_enc = dense.color_encoding();
                        let mut s8 = dense.converted(PixelDepth::U8, ColorEncoding::SRgb);
                        op(&engine, &mut s8);
                        dense = s8.converted(orig_depth, orig_enc);
                    }
                    if let Ok(p) =
                        russet_core::PagedSurface::from_dense(&dense, Pixel::TRANSPARENT_WHITE)
                    {
                        *arc_paged = Arc::new(p);
                        tab.commit_state(label);
                        return true;
                    }
                }
            }
            _ => {}
        }
        false
    }

    // --- Dialog Lifecycle (Movable Non-Blocking with Live Preview) ---

    pub fn open_settings_category(&mut self, category: usize) -> UpdateHints {
        let mut hints = self.open_dialog(DialogKind::Settings);
        if let Some(dlg) = &mut self.active_dialog {
            let cat = category.min(
                crate::dialog_spec::SETTINGS_CATEGORIES
                    .len()
                    .saturating_sub(1),
            );
            dlg.settings_category = cat;
            dlg.spec.controls = crate::dialog_spec::settings_controls_for_category(cat);
            dlg.values
                .insert("category".into(), ControlValue::Choice(cat));
        }
        hints.sync_dialogs = true;
        hints
    }

    pub fn open_layer_style_dialog(&mut self, enable_effect: Option<&str>) -> UpdateHints {
        let mut hints = self.open_dialog(DialogKind::LayerStyle);
        if let Some(effect_key) = enable_effect {
            let h2 = self.set_dialog_value(effect_key, ControlValue::Bool(true));
            hints.merge(h2);
        }
        hints.sync_dialogs = true;
        hints
    }

    pub fn reset_active_dialog(&mut self) -> UpdateHints {
        if let Some(lq) = self.liquify_live.take() {
            if let Some(tab) = self.tabs.get_mut(lq.tab_idx) {
                if let Some(layer) = tab.doc.layer_mut(lq.layer_id) {
                    layer.content = LayerContent::Raster(Arc::new(lq.orig_surface));
                    tab.doc.revision += 1;
                }
            }
        }
        if let Some(dlg) = &mut self.active_dialog {
            dlg.reset_to_defaults();
        }
        self.refresh_dialog_preview();
        UpdateHints {
            redraw_canvas: true,
            sync_dialogs: true,
            ..Default::default()
        }
    }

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
                "engine_mode".into(),
                ControlValue::Choice(match self.engine_mode {
                    russet_core::EngineMode::Photoshop2026Calibrated => 0,
                    russet_core::EngineMode::Native => 1,
                }),
            );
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
            state.values.insert(
                "show_contextual_bar".into(),
                ControlValue::Bool(self.show_contextual_task_bar),
            );
            state.values.insert(
                "quick_export_format".into(),
                ControlValue::Choice(self.menu_prefs.quick_export_format.min(3)),
            );
            state.values.insert(
                "quick_export_quality".into(),
                ControlValue::Int(self.menu_prefs.quick_export_quality as i64),
            );
            state.values.insert(
                "quick_export_srgb".into(),
                ControlValue::Bool(self.menu_prefs.quick_export_srgb),
            );
            state.values.insert(
                "quick_export_metadata".into(),
                ControlValue::Bool(self.menu_prefs.quick_export_metadata),
            );
            state.values.insert(
                "auto_check_updates".into(),
                ControlValue::Bool(self.menu_prefs.auto_check_updates),
            );
            state.values.insert(
                "auto_install_updates".into(),
                ControlValue::Bool(self.menu_prefs.auto_install_updates),
            );
            state.values.insert(
                "include_prereleases".into(),
                ControlValue::Bool(self.menu_prefs.include_prereleases),
            );
        } else if kind == DialogKind::ExportAs {
            state.values.insert(
                "format".into(),
                ControlValue::Choice(self.menu_prefs.quick_export_format.min(4)),
            );
            state.values.insert(
                "quality".into(),
                ControlValue::Float(self.menu_prefs.quick_export_quality as f64),
            );
            state.values.insert(
                "convert_srgb".into(),
                ControlValue::Bool(self.menu_prefs.quick_export_srgb),
            );
        } else if matches!(kind, DialogKind::ImageSize | DialogKind::CanvasSize) {
            if let Some(tab) = self.active_tab_ref() {
                state.orig_doc_dims = (tab.doc.width.max(1), tab.doc.height.max(1));
                state
                    .values
                    .insert("width".into(), ControlValue::Int(tab.doc.width as i64));
                state
                    .values
                    .insert("height".into(), ControlValue::Int(tab.doc.height as i64));
                state.values.insert(
                    "resolution".into(),
                    ControlValue::Int(tab.doc.dpi.round() as i64),
                );
            }
        } else if matches!(kind, DialogKind::Curves | DialogKind::Levels) {
            let tab_idx = self.active_tab;
            if let Some(surf) = self
                .tabs
                .get_mut(tab_idx)
                .and_then(|t| t.ensure_composite_rgba8().cloned())
            {
                state.init_histogram(&surf);
            }
        } else if kind == DialogKind::ColorRange {
            let tab_idx = self.active_tab;
            if let Some(surf) = self
                .tabs
                .get_mut(tab_idx)
                .and_then(|t| t.ensure_composite_rgba8().cloned())
            {
                state.color_range_studio.init_from_surface(&surf);
                state.values.insert(
                    "target_rgb".into(),
                    ControlValue::Rgb(state.color_range_studio.target_rgb),
                );
            }
        } else if kind == DialogKind::Glyphs {
            let fam = self
                .active_tab_ref()
                .and_then(|t| t.doc.active_layer_id.and_then(|id| t.doc.layer(id)))
                .and_then(|l| match &l.content {
                    LayerContent::Text(td) => Some(td.font_family.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| self.type_opts.font_family.clone());
            let (total, glyphs) = russet_imaging::inspect_font_glyphs(&fam, false, false, 0, 24);
            let preview_chars: String = glyphs
                .iter()
                .filter_map(|g| g.codepoint)
                .filter(|c| !c.is_control())
                .take(18)
                .collect();
            state
                .values
                .insert("font_family".into(), ControlValue::Text(fam.clone()));
            state.values.insert(
                "glyph_summary".into(),
                ControlValue::Text(format!("{fam}: {total} glyphs ({preview_chars})")),
            );
        } else if kind == DialogKind::MatchFont {
            let tab_idx = self.active_tab;
            let region = self
                .tabs
                .get(tab_idx)
                .and_then(|t| t.doc.selection.as_ref())
                .and_then(|s| {
                    let sw = s.width as usize;
                    let sh = s.height as usize;
                    let (mut x0, mut y0, mut x1, mut y1) = (sw, sh, 0usize, 0usize);
                    for y in 0..sh {
                        for x in 0..sw {
                            if s.coverage.get(y * sw + x).copied().unwrap_or(0) > 127 {
                                x0 = x0.min(x);
                                y0 = y0.min(y);
                                x1 = x1.max(x);
                                y1 = y1.max(y);
                            }
                        }
                    }
                    if x1 > x0 && y1 > y0 {
                        Some([x0, y0, x1 - x0 + 1, y1 - y0 + 1])
                    } else {
                        None
                    }
                });
            let matches = if let Some(surf) = self
                .tabs
                .get_mut(tab_idx)
                .and_then(|t| t.ensure_composite_rgba8().cloned())
            {
                let fonts = russet_imaging::discover_system_fonts();
                russet_imaging::match_fonts_in_surface(&surf, region, &fonts, 5)
            } else {
                Vec::new()
            };
            let top = matches
                .first()
                .map(|m| m.font_name.clone())
                .unwrap_or_else(|| "Helvetica".to_string());
            let summary = matches
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    format!(
                        "{}. {} ({}, {:.0}%)",
                        i + 1,
                        m.font_name,
                        m.category,
                        m.score
                    )
                })
                .collect::<Vec<_>>()
                .join(" | ");
            state
                .values
                .insert("top_match".into(), ControlValue::Text(top));
            state.values.insert(
                "candidates".into(),
                ControlValue::Text(if summary.is_empty() {
                    "Helvetica (Sans-Serif, 90%)".to_string()
                } else {
                    summary
                }),
            );
        } else if kind == DialogKind::LayerStyle {
            let tab_idx = self.active_tab;
            if let Some(tab) = self.tabs.get(tab_idx) {
                let target_id = tab
                    .doc
                    .active_layer_id
                    .or_else(|| tab.doc.layers.last().map(|l| l.id));
                if let Some(aid) = target_id {
                    if let Some(layer) = tab.doc.layer(aid) {
                        self.layer_style_backup = Some((
                            tab_idx,
                            aid,
                            layer.styles.clone(),
                            layer.blending.clone(),
                            layer.opacity,
                            layer.blend_mode,
                        ));
                        let bm_idx = BlendMode::ALL
                            .iter()
                            .position(|m| *m == layer.blend_mode)
                            .unwrap_or(0);
                        state
                            .values
                            .insert("blend_mode".into(), ControlValue::Choice(bm_idx));
                        state.values.insert(
                            "opacity".into(),
                            ControlValue::Float((layer.opacity * 100.0) as f64),
                        );
                        state.values.insert(
                            "fill_opacity".into(),
                            ControlValue::Float((layer.blending.fill_opacity * 100.0) as f64),
                        );
                        let ko_idx = match layer.blending.knockout {
                            Some(russet_core::LayerKnockout::Shallow) => 1,
                            Some(russet_core::LayerKnockout::Deep) => 2,
                            None => 0,
                        };
                        state
                            .values
                            .insert("knockout".into(), ControlValue::Choice(ko_idx));
                        state.values.insert(
                            "blend_interior".into(),
                            ControlValue::Bool(layer.blending.blend_interior_as_group),
                        );
                        state.values.insert(
                            "blend_clipped".into(),
                            ControlValue::Bool(layer.blending.blend_clipped_as_group),
                        );
                        state.values.insert(
                            "ch_r".into(),
                            ControlValue::Bool(!layer.blending.restricted_channels.keep_red),
                        );
                        state.values.insert(
                            "ch_g".into(),
                            ControlValue::Bool(!layer.blending.restricted_channels.keep_green),
                        );
                        state.values.insert(
                            "ch_b".into(),
                            ControlValue::Bool(!layer.blending.restricted_channels.keep_blue),
                        );
                        if let Some(bif) = layer.blending.blend_if {
                            let band = bif.band(russet_core::BlendIfChannel::Gray);
                            state.values.insert(
                                "bif_this_black".into(),
                                ControlValue::Float(band.this_layer.black_start as f64),
                            );
                            state.values.insert(
                                "bif_this_white".into(),
                                ControlValue::Float(band.this_layer.white_end as f64),
                            );
                            state.values.insert(
                                "bif_under_black".into(),
                                ControlValue::Float(band.underlying_layer.black_start as f64),
                            );
                            state.values.insert(
                                "bif_under_white".into(),
                                ControlValue::Float(band.underlying_layer.white_end as f64),
                            );
                        }
                        if let Some(st) = &layer.styles {
                            state
                                .values
                                .insert("enable_effects".into(), ControlValue::Bool(st.enabled));
                            state.values.insert(
                                "global_light_angle".into(),
                                ControlValue::Float(st.global_light_angle),
                            );
                            state.values.insert(
                                "global_light_alt".into(),
                                ControlValue::Float(st.global_light_altitude),
                            );
                            if let Some(ds) = st.drop_shadow {
                                state
                                    .values
                                    .insert("drop_shadow".into(), ControlValue::Bool(ds.enabled));
                                state.values.insert(
                                    "ds_angle".into(),
                                    ControlValue::Float(ds.angle_degrees),
                                );
                                state
                                    .values
                                    .insert("ds_distance".into(), ControlValue::Float(ds.distance));
                                state.values.insert(
                                    "ds_spread".into(),
                                    ControlValue::Float(ds.spread_percent),
                                );
                                state
                                    .values
                                    .insert("ds_size".into(), ControlValue::Float(ds.size));
                                state.values.insert(
                                    "ds_opacity".into(),
                                    ControlValue::Float((ds.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("ds_color".into(), ControlValue::Rgb(ds.color));
                            }
                            if let Some(ish) = st.inner_shadow {
                                state
                                    .values
                                    .insert("inner_shadow".into(), ControlValue::Bool(ish.enabled));
                                state.values.insert(
                                    "is_distance".into(),
                                    ControlValue::Float(ish.distance),
                                );
                                state.values.insert(
                                    "is_choke".into(),
                                    ControlValue::Float(ish.choke_percent),
                                );
                                state
                                    .values
                                    .insert("is_size".into(), ControlValue::Float(ish.size));
                                state.values.insert(
                                    "is_opacity".into(),
                                    ControlValue::Float((ish.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("is_color".into(), ControlValue::Rgb(ish.color));
                            }
                            if let Some(sk) = &st.stroke {
                                state
                                    .values
                                    .insert("stroke".into(), ControlValue::Bool(sk.enabled));
                                state.values.insert(
                                    "stroke_size".into(),
                                    ControlValue::Int(sk.size as i64),
                                );
                                let sp = match sk.position {
                                    russet_core::StrokePosition::Outside => 0,
                                    russet_core::StrokePosition::Inside => 1,
                                    russet_core::StrokePosition::Center => 2,
                                };
                                state
                                    .values
                                    .insert("stroke_pos".into(), ControlValue::Choice(sp));
                                state.values.insert(
                                    "stroke_opacity".into(),
                                    ControlValue::Float((sk.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("stroke_color".into(), ControlValue::Rgb(sk.color));
                            }
                            if let Some(og) = st.outer_glow {
                                state
                                    .values
                                    .insert("outer_glow".into(), ControlValue::Bool(og.enabled));
                                state
                                    .values
                                    .insert("og_size".into(), ControlValue::Float(og.size));
                                state.values.insert(
                                    "og_spread".into(),
                                    ControlValue::Float(og.spread_percent),
                                );
                                state.values.insert(
                                    "og_opacity".into(),
                                    ControlValue::Float((og.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("og_color".into(), ControlValue::Rgb(og.color));
                            }
                            if let Some(ig) = st.inner_glow {
                                state
                                    .values
                                    .insert("inner_glow".into(), ControlValue::Bool(ig.enabled));
                                state.values.insert(
                                    "ig_source".into(),
                                    ControlValue::Choice(if ig.source_center { 1 } else { 0 }),
                                );
                                state
                                    .values
                                    .insert("ig_size".into(), ControlValue::Float(ig.size));
                                state.values.insert(
                                    "ig_choke".into(),
                                    ControlValue::Float(ig.choke_percent),
                                );
                                state.values.insert(
                                    "ig_opacity".into(),
                                    ControlValue::Float((ig.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("ig_color".into(), ControlValue::Rgb(ig.color));
                            }
                            if let Some(sat) = st.satin {
                                state
                                    .values
                                    .insert("satin".into(), ControlValue::Bool(sat.enabled));
                                state.values.insert(
                                    "satin_angle".into(),
                                    ControlValue::Float(sat.angle_degrees),
                                );
                                state.values.insert(
                                    "satin_distance".into(),
                                    ControlValue::Float(sat.distance),
                                );
                                state
                                    .values
                                    .insert("satin_size".into(), ControlValue::Float(sat.size));
                                state.values.insert(
                                    "satin_opacity".into(),
                                    ControlValue::Float((sat.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("satin_invert".into(), ControlValue::Bool(sat.invert));
                                state
                                    .values
                                    .insert("satin_color".into(), ControlValue::Rgb(sat.color));
                            }
                            if let Some(bv) = st.bevel_emboss {
                                state
                                    .values
                                    .insert("bevel_emboss".into(), ControlValue::Bool(bv.enabled));
                                let bs = match bv.style {
                                    russet_core::BevelStyle::OuterBevel => 0,
                                    russet_core::BevelStyle::InnerBevel => 1,
                                    russet_core::BevelStyle::Emboss => 2,
                                    russet_core::BevelStyle::PillowEmboss => 3,
                                };
                                let bt = match bv.technique {
                                    russet_core::BevelTechnique::Smooth => 0,
                                    russet_core::BevelTechnique::ChiselHard => 1,
                                    russet_core::BevelTechnique::ChiselSoft => 2,
                                };
                                state
                                    .values
                                    .insert("bevel_style".into(), ControlValue::Choice(bs));
                                state
                                    .values
                                    .insert("bevel_tech".into(), ControlValue::Choice(bt));
                                state.values.insert(
                                    "bevel_depth".into(),
                                    ControlValue::Float(bv.depth_percent),
                                );
                                state
                                    .values
                                    .insert("bevel_size".into(), ControlValue::Float(bv.size));
                                state
                                    .values
                                    .insert("bevel_soften".into(), ControlValue::Float(bv.soften));
                            }
                            if let Some(co) = st.color_overlay {
                                state
                                    .values
                                    .insert("color_overlay".into(), ControlValue::Bool(co.enabled));
                                state
                                    .values
                                    .insert("co_color".into(), ControlValue::Rgb(co.color));
                                state.values.insert(
                                    "co_opacity".into(),
                                    ControlValue::Float((co.opacity * 100.0) as f64),
                                );
                            }
                            if let Some(go) = &st.gradient_overlay {
                                state.values.insert(
                                    "gradient_overlay".into(),
                                    ControlValue::Bool(go.enabled),
                                );
                                let gs = match go.style {
                                    russet_core::GradientOverlayKind::Linear => 0,
                                    russet_core::GradientOverlayKind::Radial => 1,
                                    russet_core::GradientOverlayKind::Angle => 2,
                                    russet_core::GradientOverlayKind::Reflected => 3,
                                    russet_core::GradientOverlayKind::Diamond => 4,
                                };
                                state
                                    .values
                                    .insert("go_style".into(), ControlValue::Choice(gs));
                                state.values.insert(
                                    "go_angle".into(),
                                    ControlValue::Float(go.angle_degrees),
                                );
                                state.values.insert(
                                    "go_scale".into(),
                                    ControlValue::Float(go.scale_percent),
                                );
                                state.values.insert(
                                    "go_opacity".into(),
                                    ControlValue::Float((go.opacity * 100.0) as f64),
                                );
                                state
                                    .values
                                    .insert("go_reverse".into(), ControlValue::Bool(go.reverse));
                                if let Some(first) = go.stops.first() {
                                    state.values.insert(
                                        "go_start".into(),
                                        ControlValue::Rgb([first.1[0], first.1[1], first.1[2]]),
                                    );
                                }
                                if let Some(last) = go.stops.last() {
                                    state.values.insert(
                                        "go_end".into(),
                                        ControlValue::Rgb([last.1[0], last.1[1], last.1[2]]),
                                    );
                                }
                            }
                            if let Some(po) = &st.pattern_overlay {
                                state.values.insert(
                                    "pattern_overlay".into(),
                                    ControlValue::Bool(po.enabled),
                                );
                                state.values.insert(
                                    "po_scale".into(),
                                    ControlValue::Float(po.scale_percent),
                                );
                                state.values.insert(
                                    "po_opacity".into(),
                                    ControlValue::Float((po.opacity * 100.0) as f64),
                                );
                            }
                        }
                    }
                }
            }
        } else if matches!(kind, DialogKind::GradientMap | DialogKind::GradientEditor) {
            let mut gs = GradientEditorState::default();
            if kind == DialogKind::GradientEditor {
                if let Some(ref cg) = self.custom_gradient {
                    gs.color_stops = cg.color_stops.iter().map(|s| (s.location, s.rgb)).collect();
                    gs.opacity_stops = cg
                        .opacity_stops
                        .iter()
                        .map(|s| (s.location, s.opacity))
                        .collect();
                    gs.method = cg.method;
                } else {
                    gs.apply_preset(0, self.fg_color, self.bg_color);
                }
            } else {
                gs.apply_preset(4, self.fg_color, self.bg_color);
            }
            let sel_col = gs.selected_color();
            state
                .values
                .insert("stop_rgb".into(), ControlValue::Rgb(sel_col));
            state.gradient_studio = gs;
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
        let fg = self.fg_color;
        let bg = self.bg_color;
        let mut need_sync = false;
        if let Some(dlg) = &mut self.active_dialog {
            dlg.values.insert(key.to_string(), value.clone());
            match dlg.spec.kind {
                DialogKind::Levels => {
                    if key == "channel" {
                        if let ControlValue::Choice(ch) = value {
                            dlg.levels_studio.channel = ch.min(3);
                            let c = dlg.levels_studio.current();
                            dlg.values.insert(
                                "input_black".into(),
                                ControlValue::Int(c.input_black as i64),
                            );
                            dlg.values
                                .insert("gamma".into(), ControlValue::Float(c.gamma as f64));
                            dlg.values.insert(
                                "input_white".into(),
                                ControlValue::Int(c.input_white as i64),
                            );
                            dlg.values.insert(
                                "output_black".into(),
                                ControlValue::Int(c.output_black as i64),
                            );
                            dlg.values.insert(
                                "output_white".into(),
                                ControlValue::Int(c.output_white as i64),
                            );
                            need_sync = true;
                        }
                    } else if key == "auto_levels" {
                        if matches!(value, ControlValue::Bool(true)) {
                            dlg.levels_studio.auto_levels();
                            let c = dlg.levels_studio.current();
                            dlg.values.insert(
                                "input_black".into(),
                                ControlValue::Int(c.input_black as i64),
                            );
                            dlg.values
                                .insert("gamma".into(), ControlValue::Float(c.gamma as f64));
                            dlg.values.insert(
                                "input_white".into(),
                                ControlValue::Int(c.input_white as i64),
                            );
                            dlg.values
                                .insert("auto_levels".into(), ControlValue::Bool(false));
                            need_sync = true;
                        }
                    } else {
                        let ch = dlg.choice("channel", 0);
                        let ib = dlg.int("input_black", 0) as f64;
                        let gm = dlg.float("gamma", 1.0);
                        let iw = dlg.int("input_white", 255) as f64;
                        let ob = dlg.int("output_black", 0) as f64;
                        let ow = dlg.int("output_white", 255) as f64;
                        dlg.levels_studio.sync_from_dialog(ch, ib, gm, iw, ob, ow);
                    }
                }
                DialogKind::Curves => {
                    if key == "channel" {
                        if let ControlValue::Choice(ch) = value {
                            dlg.curves_studio.channel = ch.min(3);
                            dlg.curves_studio.selected_idx = None;
                            need_sync = true;
                        }
                    } else if key == "reset_curve" {
                        if matches!(value, ControlValue::Bool(true)) {
                            dlg.curves_studio.reset_channel();
                            dlg.values
                                .insert("shadow_out".into(), ControlValue::Int(64));
                            dlg.values.insert("mid_out".into(), ControlValue::Int(128));
                            dlg.values
                                .insert("highlight_out".into(), ControlValue::Int(192));
                            dlg.values
                                .insert("reset_curve".into(), ControlValue::Bool(false));
                            need_sync = true;
                        }
                    } else if matches!(key, "shadow_out" | "mid_out" | "highlight_out") {
                        let ch = dlg.choice("channel", 0);
                        let sh = dlg.int("shadow_out", 64) as f64 - 64.0;
                        let mid = dlg.int("mid_out", 128) as f64 - 128.0;
                        let hi = dlg.int("highlight_out", 192) as f64 - 192.0;
                        dlg.curves_studio.sync_from_slider_values(ch, sh, mid, hi);
                    }
                }
                DialogKind::GradientMap | DialogKind::GradientEditor => {
                    if key == "preset" {
                        if let ControlValue::Choice(idx) = value {
                            dlg.gradient_studio.apply_preset(idx, fg, bg);
                            let sc = dlg.gradient_studio.selected_color();
                            dlg.values.insert("stop_rgb".into(), ControlValue::Rgb(sc));
                            need_sync = true;
                        }
                    } else if key == "stop_rgb" {
                        if let ControlValue::Rgb(rgb) = value {
                            dlg.gradient_studio.set_selected_color(rgb);
                        }
                    } else if key == "stop_opacity" {
                        if let ControlValue::Float(v) = value {
                            dlg.gradient_studio.set_selected_opacity(v as f32);
                        }
                    } else if key == "method" {
                        if let ControlValue::Choice(m) = value {
                            dlg.gradient_studio.method = match m {
                                1 => russet_core::GradientInterpolationMethod::Perceptual,
                                2 => russet_core::GradientInterpolationMethod::Linear,
                                _ => russet_core::GradientInterpolationMethod::Classic,
                            };
                        }
                    }
                }
                DialogKind::HueSaturation => {
                    if key == "range" {
                        if let ControlValue::Choice(next_r) = value {
                            let idx = next_r.min(6);
                            let [h, s, l] = dlg.hue_sat_ranges[idx];
                            dlg.values
                                .insert("hue".into(), ControlValue::Float(h as f64));
                            dlg.values
                                .insert("saturation".into(), ControlValue::Float(s as f64));
                            dlg.values
                                .insert("lightness".into(), ControlValue::Float(l as f64));
                            need_sync = true;
                        }
                    } else if matches!(key, "hue" | "saturation" | "lightness") {
                        let r = dlg.choice("range", 0).min(6);
                        dlg.hue_sat_ranges[r] = [
                            dlg.float("hue", 0.0).round() as i32,
                            dlg.float("saturation", 0.0).round() as i32,
                            dlg.float("lightness", 0.0).round() as i32,
                        ];
                    }
                }
                DialogKind::ColorBalance => {
                    if key == "tone" {
                        if let ControlValue::Choice(next_t) = value {
                            let idx = next_t.min(2);
                            let [cr, mg, yb] = dlg.color_bal_tones[idx];
                            dlg.values
                                .insert("cyan_red".into(), ControlValue::Float(cr as f64));
                            dlg.values
                                .insert("magenta_green".into(), ControlValue::Float(mg as f64));
                            dlg.values
                                .insert("yellow_blue".into(), ControlValue::Float(yb as f64));
                            need_sync = true;
                        }
                    } else if matches!(key, "cyan_red" | "magenta_green" | "yellow_blue") {
                        let t = dlg.choice("tone", 1).min(2);
                        dlg.color_bal_tones[t] = [
                            dlg.float("cyan_red", 0.0).round() as i32,
                            dlg.float("magenta_green", 0.0).round() as i32,
                            dlg.float("yellow_blue", 0.0).round() as i32,
                        ];
                    }
                }
                DialogKind::ChannelMixer => {
                    if key == "output_channel" {
                        if let ControlValue::Choice(next_ch) = value {
                            let idx = next_ch.min(2);
                            let row = dlg.channel_mixer_rows[idx];
                            dlg.values.insert("red".into(), ControlValue::Float(row[0]));
                            dlg.values
                                .insert("green".into(), ControlValue::Float(row[1]));
                            dlg.values
                                .insert("blue".into(), ControlValue::Float(row[2]));
                            dlg.values
                                .insert("constant".into(), ControlValue::Float(row[3]));
                            need_sync = true;
                        }
                    } else if key == "monochrome" {
                        if matches!(value, ControlValue::Bool(true)) {
                            dlg.values.insert("red".into(), ControlValue::Float(40.0));
                            dlg.values.insert("green".into(), ControlValue::Float(40.0));
                            dlg.values.insert("blue".into(), ControlValue::Float(20.0));
                            need_sync = true;
                        }
                    } else if matches!(key, "red" | "green" | "blue" | "constant") {
                        let ch = dlg.choice("output_channel", 0).min(2);
                        dlg.channel_mixer_rows[ch] = [
                            dlg.float("red", 100.0),
                            dlg.float("green", 0.0),
                            dlg.float("blue", 0.0),
                            dlg.float("constant", 0.0),
                        ];
                    }
                }
                DialogKind::PhotoFilter => {
                    if key == "preset" {
                        if let ControlValue::Choice(idx) = value {
                            if let Some(&(_, rgb)) =
                                crate::dialog_spec::PHOTO_FILTER_PRESETS.get(idx)
                            {
                                dlg.values.insert("rgb".into(), ControlValue::Rgb(rgb));
                                need_sync = true;
                            }
                        }
                    }
                }
                DialogKind::BrightnessContrast => {
                    if key == "auto_bc" && matches!(value, ControlValue::Bool(true)) {
                        dlg.values
                            .insert("brightness".into(), ControlValue::Float(10.0));
                        dlg.values
                            .insert("contrast".into(), ControlValue::Float(18.0));
                        dlg.values
                            .insert("auto_bc".into(), ControlValue::Bool(false));
                        need_sync = true;
                    }
                }
                DialogKind::ImageSize => {
                    if key == "fit_to" {
                        if let ControlValue::Choice(idx) = value {
                            let (nw, nh) = match idx {
                                1 => (1920, 1080),
                                2 => (3840, 2160),
                                3 => (1024, 1024),
                                4 => (2400, 3000),
                                _ => (dlg.orig_doc_dims.0 as i64, dlg.orig_doc_dims.1 as i64),
                            };
                            dlg.values.insert("width".into(), ControlValue::Int(nw));
                            dlg.values.insert("height".into(), ControlValue::Int(nh));
                            need_sync = true;
                        }
                    } else if dlg.bool("constrain", true) {
                        let (ow, oh) = dlg.orig_doc_dims;
                        if key == "width" && ow > 0 {
                            let nw = dlg.int("width", ow as i64).max(1);
                            let nh = ((nw as f64 * oh as f64) / ow as f64).round().max(1.0) as i64;
                            dlg.values.insert("height".into(), ControlValue::Int(nh));
                            need_sync = true;
                        } else if key == "height" && oh > 0 {
                            let nh = dlg.int("height", oh as i64).max(1);
                            let nw = ((nh as f64 * ow as f64) / oh as f64).round().max(1.0) as i64;
                            dlg.values.insert("width".into(), ControlValue::Int(nw));
                            need_sync = true;
                        }
                    }
                }
                DialogKind::CanvasSize => {
                    if key == "anchor" {
                        if let ControlValue::Choice(a) = value {
                            dlg.anchor_grid_studio.anchor = a.min(8);
                        }
                    }
                }
                DialogKind::ColorRange => {
                    if key == "select_mode" {
                        if let ControlValue::Choice(m) = value {
                            dlg.color_range_studio.select_mode = m;
                        }
                    } else if key == "fuzziness" {
                        if let ControlValue::Float(f) = value {
                            dlg.color_range_studio.fuzziness = f as f32;
                        }
                    } else if key == "target_rgb" {
                        if let ControlValue::Rgb(rgb) = value {
                            dlg.color_range_studio.target_rgb = rgb;
                        }
                    } else if key == "preview_mode" {
                        if let ControlValue::Choice(m) = value {
                            dlg.color_range_studio.preview_image = m == 1;
                        }
                    } else if key == "invert" {
                        if let ControlValue::Bool(inv) = value {
                            dlg.color_range_studio.invert = inv;
                        }
                    }
                }
                DialogKind::KeyboardShortcuts => {
                    need_sync = true;
                }
                DialogKind::Settings => {
                    if key == "category" {
                        if let ControlValue::Choice(cat) = value {
                            let c = cat.min(
                                crate::dialog_spec::SETTINGS_CATEGORIES
                                    .len()
                                    .saturating_sub(1),
                            );
                            dlg.settings_category = c;
                            dlg.spec.controls =
                                crate::dialog_spec::settings_controls_for_category(c);
                            need_sync = true;
                        }
                    }
                }
                DialogKind::Liquify
                    if key == "reset_mesh" && matches!(value, ControlValue::Bool(true)) =>
                {
                    dlg.values
                        .insert("reset_mesh".into(), ControlValue::Bool(false));
                    need_sync = true;
                }
                _ => {}
            }
        }
        // Handle Liquify mesh reset cleanly outside active_dialog borrow
        if key == "reset_mesh"
            && matches!(value, ControlValue::Bool(true))
            && self
                .active_dialog
                .as_ref()
                .is_some_and(|d| d.spec.kind == DialogKind::Liquify)
        {
            if let Some(lq) = self.liquify_live.take() {
                if let Some(tab) = self.tabs.get_mut(lq.tab_idx) {
                    if let Some(layer) = tab.doc.layer_mut(lq.layer_id) {
                        layer.content = LayerContent::Raster(Arc::new(lq.orig_surface));
                        tab.doc.revision += 1;
                    }
                }
            }
        }
        // Auto-apply and persist Settings immediately as controls change so switching categories
        // or closing the window never silently discards user changes.
        let mut settings_menu_changed = false;
        if key != "category"
            && self
                .active_dialog
                .as_ref()
                .is_some_and(|d| d.spec.kind == DialogKind::Settings)
        {
            if let Some(dlg) = self.active_dialog.clone() {
                self.apply_settings_dialog_values(&dlg);
                settings_menu_changed = true;
            }
        }
        self.refresh_dialog_preview();
        UpdateHints {
            redraw_canvas: true,
            sync_dialogs: need_sync,
            sync_menus: settings_menu_changed,
            sync_panels: settings_menu_changed,
            ..Default::default()
        }
    }

    /// Handles pointer events (`phase`: `0=down`, `1=drag`, `2=up`, `3=right_click`) on an
    /// interactive dialog studio canvas (`CurvesGraph`, `LevelsHistogram`, or `GradientBar`).
    pub fn dialog_canvas_pointer(
        &mut self,
        kind: InteractiveCanvasKind,
        phase: u8,
        x: f32,
        y: f32,
        w: u32,
        h: u32,
    ) -> UpdateHints {
        let mut changed = false;
        if let Some(dlg) = &mut self.active_dialog {
            match kind {
                InteractiveCanvasKind::CurvesGraph => match phase {
                    0 => changed = dlg.curves_studio.pointer_down(x, y, w, h),
                    1 => changed = dlg.curves_studio.pointer_drag(x, y, w, h),
                    2 => dlg.curves_studio.pointer_up(),
                    3 => {
                        let _ = dlg.curves_studio.pointer_down(x, y, w, h);
                        changed = dlg.curves_studio.remove_selected_point();
                    }
                    _ => {}
                },
                InteractiveCanvasKind::LevelsHistogram => {
                    match phase {
                        0 => changed = dlg.levels_studio.pointer_down(x, y, w, h),
                        1 => changed = dlg.levels_studio.pointer_drag(x, y, w, h),
                        2 => dlg.levels_studio.pointer_up(),
                        _ => {}
                    }
                    if changed {
                        let c = dlg.levels_studio.current();
                        dlg.values.insert(
                            "input_black".into(),
                            ControlValue::Int(c.input_black as i64),
                        );
                        dlg.values
                            .insert("gamma".into(), ControlValue::Float(c.gamma as f64));
                        dlg.values.insert(
                            "input_white".into(),
                            ControlValue::Int(c.input_white as i64),
                        );
                        dlg.values.insert(
                            "output_black".into(),
                            ControlValue::Int(c.output_black as i64),
                        );
                        dlg.values.insert(
                            "output_white".into(),
                            ControlValue::Int(c.output_white as i64),
                        );
                    }
                }
                InteractiveCanvasKind::GradientBar => {
                    match phase {
                        0 => changed = dlg.gradient_studio.pointer_down(x, y, w, h),
                        1 => changed = dlg.gradient_studio.pointer_drag(x, y, w, h),
                        2 => dlg.gradient_studio.pointer_up(),
                        3 => changed = dlg.gradient_studio.delete_selected_stop(),
                        _ => {}
                    }
                    if changed {
                        let sc = dlg.gradient_studio.selected_color();
                        dlg.values.insert("stop_rgb".into(), ControlValue::Rgb(sc));
                    }
                }
                InteractiveCanvasKind::ColorRangeMatte => {
                    if matches!(phase, 0 | 1) {
                        if let Some(rgb) = dlg.color_range_studio.pointer_pick(x, y, w, h) {
                            dlg.values
                                .insert("target_rgb".into(), ControlValue::Rgb(rgb));
                            dlg.values
                                .insert("select_mode".into(), ControlValue::Choice(0));
                            changed = true;
                        }
                    }
                }
                InteractiveCanvasKind::AnchorGrid3x3 => {
                    if phase == 0 {
                        if let Some(a) = dlg.anchor_grid_studio.pointer_down(x, y, w, h) {
                            dlg.values.insert("anchor".into(), ControlValue::Choice(a));
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed {
            self.refresh_dialog_preview();
        }
        UpdateHints {
            redraw_canvas: changed,
            ..Default::default()
        }
    }

    /// Returns the display RGBA8 surface for `tab_idx`, applying live Channels panel solo/visibility
    /// filtering plus Soft Proofing / Gamut Warning only when active (zero-copy fast path otherwise).
    pub fn ensure_display_rgba8_for_tab(&mut self, tab_idx: usize) -> Option<Cow<'_, Surface>> {
        let channels = self.channels_panel.clone();
        let proof_on = self.proof_colors;
        let proof_mode = self.proof_mode;
        let gamut_on = self.gamut_warning;
        let tab = self.tabs.get_mut(tab_idx)?;
        if channels.is_composite_default() && !proof_on && !gamut_on {
            return tab.ensure_composite_rgba8().map(Cow::Borrowed);
        }
        let doc_snapshot = tab.doc.clone();
        let base = tab.ensure_composite_rgba8()?;
        let mut out = if channels.is_composite_default() {
            base.clone()
        } else {
            channels.filter_display_surface(base, &doc_snapshot)
        };
        if proof_on || gamut_on {
            if proof_mode == russet_imaging::ProofSetupMode::WorkingCmyk && proof_on {
                let src_icc = doc_snapshot
                    .icc_profile
                    .as_ref()
                    .map(|p| p.as_ref().clone())
                    .unwrap_or_else(|| russet_io::WorkingSpace::SRgb.to_icc_bytes());
                let proof_icc = russet_io::build_cmyk_clut_icc(russet_io::PressProfile::SwopV2);
                if let Ok((proofed, _)) = russet_io::soft_proof_surface(
                    &out,
                    &src_icc,
                    &proof_icc,
                    russet_io::SoftProofOptions {
                        gamut_warning: gamut_on,
                        warning_rgb: [142, 142, 142],
                        ..Default::default()
                    },
                ) {
                    out = proofed;
                }
            } else {
                russet_imaging::apply_soft_proof_and_gamut_warning(
                    out.bytes_mut(),
                    proof_on,
                    proof_mode,
                    gamut_on,
                    [142, 142, 142],
                );
            }
        }
        Some(Cow::Owned(out))
    }

    pub fn channels_select_row(&mut self, row: usize) -> UpdateHints {
        let tab_idx = self.active_tab;
        if let Some(tab) = self.tabs.get(tab_idx) {
            self.channels_panel.select_row(row, &tab.doc);
            self.status_message = match row {
                0 => "Channel: RGB Composite".into(),
                1 => "Channel: Red (Solo)".into(),
                2 => "Channel: Green (Solo)".into(),
                3 => "Channel: Blue (Solo)".into(),
                n => format!("Channel: Alpha {}", n - 3),
            };
        }
        UpdateHints {
            redraw_canvas: true,
            sync_panels: true,
            ..Default::default()
        }
    }

    pub fn channels_toggle_eye(&mut self, row: usize) -> UpdateHints {
        let tab_idx = self.active_tab;
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            self.channels_panel.toggle_eye(row, &mut tab.doc);
        }
        UpdateHints {
            redraw_canvas: true,
            sync_panels: true,
            ..Default::default()
        }
    }

    pub fn channels_save_selection(&mut self) -> UpdateHints {
        if let Some(tab) = self.active_tab_mut() {
            let mask = tab
                .doc
                .selection
                .as_deref()
                .cloned()
                .unwrap_or_else(|| SelectionMask::full(tab.doc.width, tab.doc.height));
            let name = format!("Alpha {}", tab.doc.alpha_channels.len() + 1);
            let mut rgba = Vec::with_capacity((mask.width * mask.height * 4) as usize);
            for &v in &mask.coverage {
                rgba.extend_from_slice(&[v, v, v, 255]);
            }
            let surf = Surface::from_rgba8(mask.width, mask.height, rgba).unwrap_or_else(|_| {
                Surface::filled(tab.doc.width, tab.doc.height, [255, 255, 255, 255])
            });
            tab.doc.alpha_channels.push(russet_core::AlphaChannel {
                name: name.clone(),
                is_spot: false,
                color: Pixel::new(1.0, 0.0, 0.0, 1.0),
                opacity: 0.5,
                data: Arc::new(surf),
            });
            tab.commit_state("Save Selection as Channel");
            self.status_message = format!("Saved selection as {name}");
        }
        UpdateHints::all()
    }

    pub fn channels_load_selected_as_selection(&mut self) -> UpdateHints {
        let aidx = self.channels_panel.active_alpha;
        if let Some(tab) = self.active_tab_mut() {
            let idx = aidx.unwrap_or_else(|| tab.doc.alpha_channels.len().saturating_sub(1));
            if let Some(ch) = tab.doc.alpha_channels.get(idx) {
                let name = ch.name.clone();
                let w = ch.data.width();
                let h = ch.data.height();
                let coverage: Vec<u8> = ch.data.bytes().chunks_exact(4).map(|p| p[0]).collect();
                tab.doc.selection = Some(Arc::new(SelectionMask {
                    width: w,
                    height: h,
                    coverage,
                }));
                tab.commit_state("Load Channel as Selection");
                self.status_message = format!("Loaded {name} as selection");
            }
        }
        UpdateHints::all()
    }

    pub fn channels_delete_selected(&mut self) -> UpdateHints {
        let tab_idx = self.active_tab;
        if let Some(aidx) = self.channels_panel.active_alpha {
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                if aidx < tab.doc.alpha_channels.len() {
                    let removed = tab.doc.alpha_channels.remove(aidx);
                    self.channels_panel.active_alpha = None;
                    self.channels_panel.visible_alphas.remove(&aidx);
                    tab.commit_state("Delete Alpha Channel");
                    self.status_message = format!("Deleted channel {}", removed.name);
                }
            }
        }
        UpdateHints::all()
    }

    pub fn actions_load_atn_file(&mut self, path: &Path) -> UpdateHints {
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Action Set".into());
        match std::fs::read(path) {
            Ok(bytes) => match self.actions_panel.load_atn_bytes(&bytes, &name) {
                Ok(n) => self.status_message = format!("Loaded {n} actions from {name}"),
                Err(e) => self.status_message = e,
            },
            Err(e) => self.status_message = format!("Failed to read {name}: {e}"),
        }
        UpdateHints {
            sync_panels: true,
            ..Default::default()
        }
    }

    pub fn actions_play_selected(&mut self) -> UpdateHints {
        let tab_idx = self.active_tab;
        if let Some(tab) = self.tabs.get_mut(tab_idx) {
            match self.actions_panel.play_selected(&mut tab.doc) {
                Ok(msg) => {
                    tab.commit_state("Play Action");
                    self.status_message = msg;
                }
                Err(e) => {
                    self.status_message = e;
                }
            }
        }
        UpdateHints::all()
    }

    pub fn run_extendscript_source(&mut self, source: &str) -> UpdateHints {
        self.run_extendscript_source_with_path(source, None)
    }

    pub fn run_extendscript_source_with_path(
        &mut self,
        source: &str,
        script_path: Option<PathBuf>,
    ) -> UpdateHints {
        let mut docs: Vec<Document> = self.tabs.iter().map(|t| t.doc.clone()).collect();
        let active_idx = self.active_tab.min(docs.len().saturating_sub(1));
        let mut ctx = russet_scripting::ScriptContext::new(&mut docs, active_idx);
        ctx.fg_rgb = self.fg_color;
        ctx.bg_rgb = self.bg_color;
        ctx.script_path = script_path;
        ctx.host = self.script_host.clone();
        ctx.engine = Some(Arc::clone(&self.engine));
        let rep = russet_scripting::run_extendscript(source, &mut ctx);
        self.fg_color = ctx.fg_rgb;
        self.bg_color = ctx.bg_rgb;
        let final_active = ctx.active_doc_idx;
        let final_len = docs.len();
        if final_len < self.tabs.len() {
            self.tabs.truncate(final_len);
        }
        for (i, d) in docs.into_iter().enumerate() {
            if let Some(tab) = self.tabs.get_mut(i) {
                if tab.doc.revision != d.revision || tab.doc.layers.len() != d.layers.len() {
                    tab.doc = d;
                    tab.commit_state("Run ExtendScript");
                }
            } else {
                let name = d.name.clone();
                let w = d.width;
                let h = d.height;
                let depth = d.depth;
                let new_idx = self.new_document(name, w, h, depth, [255, 255, 255, 255]);
                if let Some(tab) = self.tabs.get_mut(new_idx) {
                    tab.doc = d;
                    tab.commit_state("ExtendScript New Document");
                }
            }
        }
        if !self.tabs.is_empty() {
            self.active_tab = final_active.min(self.tabs.len() - 1);
            self.show_home_screen = false;
        }
        if rep.ok {
            let out_tail = rep
                .stdout
                .last()
                .map(|s| format!(" | {s}"))
                .unwrap_or_default();
            self.status_message = format!(
                "ExtendScript OK ({} actions){out_tail}",
                rep.actions_executed
            );
        } else {
            self.status_message = format!(
                "ExtendScript Error: {}",
                rep.error.unwrap_or_else(|| "unknown error".into())
            );
        }
        UpdateHints::all()
    }

    pub fn run_extendscript_file(&mut self, path: &Path) -> UpdateHints {
        match std::fs::read_to_string(path) {
            Ok(src) => self.run_extendscript_source_with_path(&src, Some(path.to_path_buf())),
            Err(e) => {
                self.status_message = format!("Failed to read script '{}': {e}", path.display());
                UpdateHints::all()
            }
        }
    }

    pub fn load_and_run_plugin_file(&mut self, path: &Path) -> UpdateHints {
        match self.plugin_manager.register_path(path) {
            Ok(meta) => {
                let tab_idx = self.active_tab;
                if let Some(tab) = self.tabs.get_mut(tab_idx) {
                    match self.plugin_manager.run_plugin(&meta, &mut tab.doc) {
                        Ok(rep) => {
                            if rep.ok {
                                tab.commit_state(format!("Plugin: {}", meta.name));
                            }
                            self.status_message = rep.message;
                        }
                        Err(e) => {
                            self.status_message = format!("Plugin error: {e}");
                        }
                    }
                } else {
                    self.status_message = format!(
                        "Registered plugin '{}' ({:?}); open a document to run it",
                        meta.name, meta.kind
                    );
                }
            }
            Err(e) => {
                self.status_message = e;
            }
        }
        UpdateHints::all()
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
        if let Some((tab_idx, lid, orig_styles, orig_blending, orig_op, orig_bm)) =
            self.layer_style_backup.take()
        {
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                if let Some(layer) = tab.doc.layer_mut(lid) {
                    layer.styles = orig_styles;
                    layer.blending = orig_blending;
                    layer.opacity = orig_op;
                    layer.blend_mode = orig_bm;
                    tab.doc.revision += 1;
                }
            }
        }
    }

    fn apply_layer_style_dialog_to_active(&mut self, dlg: &ActiveDialogState) {
        let Some((tab_idx, lid, _, _, _, _)) = self.layer_style_backup.as_ref() else {
            return;
        };
        let tab_idx = *tab_idx;
        let lid = *lid;
        let Some(tab) = self.tabs.get_mut(tab_idx) else {
            return;
        };
        let Some(layer) = tab.doc.layer_mut(lid) else {
            return;
        };
        let bm = BlendMode::ALL
            .get(dlg.choice("blend_mode", 0))
            .copied()
            .unwrap_or(BlendMode::Normal);
        let op = (dlg.float("opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
        let fill_op = (dlg.float("fill_opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
        layer.blend_mode = bm;
        layer.opacity = op;
        layer.blending.fill_opacity = fill_op;
        layer.blending.knockout = match dlg.choice("knockout", 0) {
            1 => Some(russet_core::LayerKnockout::Shallow),
            2 => Some(russet_core::LayerKnockout::Deep),
            _ => None,
        };
        layer.blending.blend_interior_as_group = dlg.bool("blend_interior", false);
        layer.blending.blend_clipped_as_group = dlg.bool("blend_clipped", true);
        layer.blending.restricted_channels = russet_core::ChannelRestrictions {
            keep_red: !dlg.bool("ch_r", true),
            keep_green: !dlg.bool("ch_g", true),
            keep_blue: !dlg.bool("ch_b", true),
        };
        let tb = dlg.float("bif_this_black", 0.0).clamp(0.0, 255.0) as u8;
        let tw = dlg.float("bif_this_white", 255.0).clamp(tb as f64, 255.0) as u8;
        let ub = dlg.float("bif_under_black", 0.0).clamp(0.0, 255.0) as u8;
        let uw = dlg.float("bif_under_white", 255.0).clamp(ub as f64, 255.0) as u8;
        let band = russet_core::BlendIfBand {
            this_layer: russet_core::BlendIfRange::new(tb, tb, tw, tw),
            underlying_layer: russet_core::BlendIfRange::new(ub, ub, uw, uw),
        };
        if band.is_full() {
            layer.blending.blend_if = None;
        } else {
            let mut bif = layer.blending.blend_if.unwrap_or_default();
            bif.set_band(russet_core::BlendIfChannel::Gray, band);
            layer.blending.blend_if = Some(bif);
        }

        let mut st = layer.styles.clone().unwrap_or_default();
        st.enabled = dlg.bool("enable_effects", true);
        st.fill_opacity = fill_op;
        st.layer_opacity = op;
        st.layer_blend_mode = bm;
        st.blend_interior_as_group = layer.blending.blend_interior_as_group;
        st.global_light_angle = dlg.float("global_light_angle", 120.0);
        st.global_light_altitude = dlg.float("global_light_alt", 30.0);

        let ds_on = dlg.bool("drop_shadow", false);
        if ds_on || st.drop_shadow.is_some() {
            let mut ds = st.drop_shadow.unwrap_or_default();
            ds.enabled = ds_on;
            ds.angle_degrees = dlg.float("ds_angle", st.global_light_angle);
            ds.distance = dlg.float("ds_distance", 8.0);
            ds.spread_percent = dlg.float("ds_spread", 0.0);
            ds.size = dlg.float("ds_size", 10.0);
            ds.opacity = (dlg.float("ds_opacity", 75.0) / 100.0).clamp(0.0, 1.0) as f32;
            ds.color = dlg.rgb("ds_color", [0, 0, 0]);
            st.drop_shadow = Some(ds);
        }
        let is_on = dlg.bool("inner_shadow", false);
        if is_on || st.inner_shadow.is_some() {
            let mut ish = st.inner_shadow.unwrap_or_default();
            ish.enabled = is_on;
            ish.angle_degrees = st.global_light_angle;
            ish.distance = dlg.float("is_distance", 5.0);
            ish.choke_percent = dlg.float("is_choke", 0.0);
            ish.size = dlg.float("is_size", 5.0);
            ish.opacity = (dlg.float("is_opacity", 75.0) / 100.0).clamp(0.0, 1.0) as f32;
            ish.color = dlg.rgb("is_color", [0, 0, 0]);
            st.inner_shadow = Some(ish);
        }
        let sk_on = dlg.bool("stroke", false);
        if sk_on || st.stroke.is_some() {
            let mut sk = st.stroke.clone().unwrap_or_default();
            sk.enabled = sk_on;
            sk.size = dlg.int("stroke_size", 4).clamp(1, 250) as u32;
            sk.position = match dlg.choice("stroke_pos", 0) {
                1 => russet_core::StrokePosition::Inside,
                2 => russet_core::StrokePosition::Center,
                _ => russet_core::StrokePosition::Outside,
            };
            sk.opacity = (dlg.float("stroke_opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
            sk.color = dlg.rgb("stroke_color", [255, 255, 255]);
            st.stroke = Some(sk);
        }
        let og_on = dlg.bool("outer_glow", false);
        if og_on || st.outer_glow.is_some() {
            let mut og = st.outer_glow.unwrap_or_default();
            og.enabled = og_on;
            og.size = dlg.float("og_size", 12.0);
            og.spread_percent = dlg.float("og_spread", 0.0);
            og.opacity = (dlg.float("og_opacity", 75.0) / 100.0).clamp(0.0, 1.0) as f32;
            og.color = dlg.rgb("og_color", [255, 232, 140]);
            st.outer_glow = Some(og);
        }
        let ig_on = dlg.bool("inner_glow", false);
        if ig_on || st.inner_glow.is_some() {
            let mut ig = st.inner_glow.unwrap_or_default();
            ig.enabled = ig_on;
            ig.source_center = dlg.choice("ig_source", 0) == 1;
            ig.size = dlg.float("ig_size", 8.0);
            ig.choke_percent = dlg.float("ig_choke", 0.0);
            ig.opacity = (dlg.float("ig_opacity", 75.0) / 100.0).clamp(0.0, 1.0) as f32;
            ig.color = dlg.rgb("ig_color", [255, 255, 190]);
            st.inner_glow = Some(ig);
        }
        let sat_on = dlg.bool("satin", false);
        if sat_on || st.satin.is_some() {
            let mut sat = st.satin.unwrap_or_default();
            sat.enabled = sat_on;
            sat.angle_degrees = dlg.float("satin_angle", 19.0);
            sat.distance = dlg.float("satin_distance", 11.0);
            sat.size = dlg.float("satin_size", 14.0);
            sat.opacity = (dlg.float("satin_opacity", 50.0) / 100.0).clamp(0.0, 1.0) as f32;
            sat.invert = dlg.bool("satin_invert", true);
            sat.color = dlg.rgb("satin_color", [0, 0, 0]);
            st.satin = Some(sat);
        }
        let bv_on = dlg.bool("bevel_emboss", false);
        if bv_on || st.bevel_emboss.is_some() {
            let mut bv = st.bevel_emboss.unwrap_or_default();
            bv.enabled = bv_on;
            bv.style = match dlg.choice("bevel_style", 1) {
                0 => russet_core::BevelStyle::OuterBevel,
                2 => russet_core::BevelStyle::Emboss,
                3 => russet_core::BevelStyle::PillowEmboss,
                _ => russet_core::BevelStyle::InnerBevel,
            };
            bv.technique = match dlg.choice("bevel_tech", 0) {
                1 => russet_core::BevelTechnique::ChiselHard,
                2 => russet_core::BevelTechnique::ChiselSoft,
                _ => russet_core::BevelTechnique::Smooth,
            };
            bv.depth_percent = dlg.float("bevel_depth", 100.0);
            bv.size = dlg.float("bevel_size", 6.0);
            bv.soften = dlg.float("bevel_soften", 0.0);
            bv.angle_degrees = st.global_light_angle;
            bv.altitude_degrees = st.global_light_altitude;
            st.bevel_emboss = Some(bv);
        }
        let co_on = dlg.bool("color_overlay", false);
        if co_on || st.color_overlay.is_some() {
            let mut co = st.color_overlay.unwrap_or_default();
            co.enabled = co_on;
            co.color = dlg.rgb("co_color", [232, 106, 44]);
            co.opacity = (dlg.float("co_opacity", 50.0) / 100.0).clamp(0.0, 1.0) as f32;
            st.color_overlay = Some(co);
        }
        let go_on = dlg.bool("gradient_overlay", false);
        if go_on || st.gradient_overlay.is_some() {
            let mut go = st.gradient_overlay.clone().unwrap_or_default();
            go.enabled = go_on;
            go.style = match dlg.choice("go_style", 0) {
                1 => russet_core::GradientOverlayKind::Radial,
                2 => russet_core::GradientOverlayKind::Angle,
                3 => russet_core::GradientOverlayKind::Reflected,
                4 => russet_core::GradientOverlayKind::Diamond,
                _ => russet_core::GradientOverlayKind::Linear,
            };
            go.angle_degrees = dlg.float("go_angle", 90.0);
            go.scale_percent = dlg.float("go_scale", 100.0);
            go.opacity = (dlg.float("go_opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
            go.reverse = dlg.bool("go_reverse", false);
            let s_rgb = dlg.rgb("go_start", [0, 0, 0]);
            let e_rgb = dlg.rgb("go_end", [255, 255, 255]);
            go.stops = vec![
                (0.0, [s_rgb[0], s_rgb[1], s_rgb[2], 255]),
                (1.0, [e_rgb[0], e_rgb[1], e_rgb[2], 255]),
            ];
            st.gradient_overlay = Some(go);
        }
        let po_on = dlg.bool("pattern_overlay", false);
        if po_on || st.pattern_overlay.is_some() {
            let mut po = st.pattern_overlay.clone().unwrap_or_default();
            po.enabled = po_on;
            po.scale_percent = dlg.float("po_scale", 100.0);
            po.opacity = (dlg.float("po_opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
            if po.tile.is_none() {
                // Default crisp 16x16 subtle diagonal weave pattern tile so Pattern Overlay renders immediately
                let mut tile = vec![0u8; 16 * 16 * 4];
                for py in 0..16usize {
                    for px in 0..16usize {
                        let v = if ((px + py) % 8) < 4 { 210u8 } else { 145u8 };
                        let i = (py * 16 + px) * 4;
                        tile[i] = v;
                        tile[i + 1] = v;
                        tile[i + 2] = v;
                        tile[i + 3] = 255;
                    }
                }
                po.tile = Surface::from_rgba8(16, 16, tile).ok();
            }
            st.pattern_overlay = Some(po);
        }
        layer.styles = if st.has_any_enabled() { Some(st) } else { None };
        tab.doc.revision += 1;
    }

    fn refresh_dialog_preview(&mut self) {
        let Some(dlg) = self.active_dialog.clone() else {
            return;
        };
        if !dlg.spec.previewable {
            return;
        }
        // Liquify warps interactively on canvas drag; never clobber live warps on slider change.
        if dlg.spec.kind == DialogKind::Liquify {
            return;
        }
        // Layer Style previews non-destructively on Layer::styles / blending / opacity.
        if dlg.spec.kind == DialogKind::LayerStyle {
            if !dlg.preview_enabled {
                if let Some((tab_idx, lid, orig_styles, orig_blending, orig_op, orig_bm)) =
                    self.layer_style_backup.clone()
                {
                    if let Some(tab) = self.tabs.get_mut(tab_idx) {
                        if let Some(layer) = tab.doc.layer_mut(lid) {
                            layer.styles = orig_styles;
                            layer.blending = orig_blending;
                            layer.opacity = orig_op;
                            layer.blend_mode = orig_bm;
                            tab.doc.revision += 1;
                        }
                    }
                }
            } else {
                self.apply_layer_style_dialog_to_active(&dlg);
            }
            return;
        }
        if !dlg.preview_enabled {
            self.restore_dialog_backup();
            return;
        }
        if self.dialog_backup.is_none() {
            let tab_idx = self.active_tab;
            if let Some(tab) = self.tabs.get(tab_idx) {
                let target_id = tab
                    .doc
                    .active_layer_id
                    .or_else(|| tab.doc.layers.last().map(|l| l.id));
                if let Some(aid) = target_id {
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
        let had_liquify = self.liquify_live.take().is_some();
        let Some(dlg) = self.active_dialog.take() else {
            return UpdateHints::default();
        };
        if dlg.spec.kind == DialogKind::LayerStyle {
            self.apply_layer_style_dialog_to_active(&dlg);
            self.layer_style_backup = None;
            if let Some(tab) = self.active_tab_mut() {
                tab.commit_state("Layer Style");
            }
            self.status_message = "Applied Layer Style".into();
            return UpdateHints::all();
        }
        if dlg.spec.kind == DialogKind::Calculations {
            let result_mode = dlg.choice("result", 0);
            if result_mode != 2 {
                // Restore original active layer pixels (live preview was temporary) and emit
                // the calculated mask into a New Alpha Channel (0) or Selection (1).
                self.restore_dialog_backup();
                let tab_idx = self.active_tab;
                if let Some(surf) = self
                    .tabs
                    .get_mut(tab_idx)
                    .and_then(|t| t.ensure_composite_rgba8().cloned())
                {
                    let map_ch = |idx: usize| match idx {
                        1 => russet_imaging::CalcChannel::Red,
                        2 => russet_imaging::CalcChannel::Green,
                        3 => russet_imaging::CalcChannel::Blue,
                        4 => russet_imaging::CalcChannel::Alpha,
                        _ => russet_imaging::CalcChannel::Gray,
                    };
                    let bm = match dlg.choice("blend", 0) {
                        1 => BlendMode::Screen,
                        2 => BlendMode::Overlay,
                        3 => BlendMode::SoftLight,
                        4 => BlendMode::HardLight,
                        5 => BlendMode::Darken,
                        6 => BlendMode::Lighten,
                        7 => BlendMode::LinearBurn,
                        8 => BlendMode::LinearDodge,
                        9 => BlendMode::Difference,
                        10 => BlendMode::Normal,
                        _ => BlendMode::Multiply,
                    };
                    let p = russet_imaging::CalculationsParams {
                        source1_channel: map_ch(dlg.choice("ch1", 1)),
                        invert1: dlg.bool("inv1", false),
                        source2_channel: map_ch(dlg.choice("ch2", 2)),
                        invert2: dlg.bool("inv2", false),
                        blend_mode: bm,
                        opacity: (dlg.float("opacity", 100.0) / 100.0) as f32,
                    };
                    let (mask_bytes, calc_surf) = russet_imaging::apply_calculations(&surf, p);
                    if let Some(tab) = self.tabs.get_mut(tab_idx) {
                        if result_mode == 0 {
                            let idx = tab.doc.alpha_channels.len() + 1;
                            tab.doc.alpha_channels.push(russet_core::AlphaChannel {
                                name: format!("Alpha {idx}"),
                                is_spot: false,
                                color: russet_core::Pixel::new(1.0, 0.0, 0.0, 1.0),
                                opacity: 0.5,
                                data: Arc::new(calc_surf),
                            });
                            tab.commit_state("Calculations (New Channel)");
                            self.status_message = format!("Calculations created Alpha {idx}");
                        } else {
                            tab.doc.selection = Some(Arc::new(SelectionMask {
                                width: surf.width(),
                                height: surf.height(),
                                coverage: mask_bytes,
                            }));
                            tab.clear_contour_cache();
                            tab.commit_state("Calculations (Selection)");
                            self.status_message = "Calculations loaded as Selection".into();
                        }
                    }
                }
                return UpdateHints::all();
            }
        }

        if dlg.spec.previewable {
            if had_liquify || dlg.spec.kind == DialogKind::Liquify {
                self.dialog_backup = None;
                if had_liquify {
                    if let Some(tab) = self.active_tab_mut() {
                        tab.commit_state("Liquify");
                    }
                }
            } else if self.dialog_backup.is_none() || !dlg.preview_enabled {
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
            DialogKind::ColorRange => {
                let tab_idx = self.active_tab;
                if let Some(surf) = self
                    .tabs
                    .get_mut(tab_idx)
                    .and_then(|t| t.ensure_composite_rgba8().cloned())
                {
                    let mask_bytes = dlg.color_range_studio.build_selection_mask(&surf);
                    if let Some(tab) = self.tabs.get_mut(tab_idx) {
                        tab.doc.selection = Some(Arc::new(SelectionMask {
                            width: surf.width(),
                            height: surf.height(),
                            coverage: mask_bytes,
                        }));
                        tab.clear_contour_cache();
                        tab.doc.revision += 1;
                        self.status_message = "Created Color Range selection".into();
                    }
                }
            }
            DialogKind::RotateArbitrary => {
                let deg = dlg.float("angle", 15.0);
                let signed_deg = if dlg.choice("dir", 0) == 1 { -deg } else { deg };
                if signed_deg.abs() > 1e-3 {
                    let rad = signed_deg.to_radians();
                    let cos_a = rad.cos();
                    let sin_a = rad.sin();
                    if let Some(tab) = self.active_tab_mut() {
                        let ow = tab.doc.width as f64;
                        let oh = tab.doc.height as f64;
                        let nw = (ow * cos_a.abs() + oh * sin_a.abs()).ceil().max(1.0) as u32;
                        let nh = (ow * sin_a.abs() + oh * cos_a.abs()).ceil().max(1.0) as u32;
                        let ocx = ow * 0.5;
                        let ocy = oh * 0.5;
                        let ncx = nw as f64 * 0.5;
                        let ncy = nh as f64 * 0.5;
                        // Forward mapping: src (x, y) -> dst (dx, dy) rotated by `rad` about center
                        let tx = ncx - cos_a * ocx + sin_a * ocy;
                        let ty = ncy - sin_a * ocx - cos_a * ocy;
                        let xform = russet_core::AffineTransform {
                            a: cos_a,
                            b: sin_a,
                            c: -sin_a,
                            d: cos_a,
                            tx,
                            ty,
                        };
                        let doc_depth = tab.doc.depth;
                        let doc_enc = tab.doc.color_encoding;
                        for layer in &mut tab.doc.layers {
                            if let LayerContent::Raster(ref s) = layer.content {
                                let rot = russet_imaging::resample_affine(
                                    s, xform, nw, nh, doc_depth, doc_enc,
                                );
                                layer.content = LayerContent::Raster(Arc::new(rot));
                            }
                        }
                        tab.doc.width = nw;
                        tab.doc.height = nh;
                        tab.doc.selection = None;
                        tab.clear_contour_cache();
                        tab.commit_state("Rotate Canvas");
                        self.status_message =
                            format!("Rotated canvas {signed_deg:.1}° ({nw}x{nh})");
                    }
                }
            }
            DialogKind::ImageSize => {
                let nw = dlg.int("width", 1920).clamp(1, 30000) as u32;
                let nh = dlg.int("height", 1080).clamp(1, 30000) as u32;
                let dpi = dlg.int("resolution", 72).clamp(1, 2400) as f32;
                let method = match dlg.choice("resample", 0) {
                    1 => russet_imaging::ResamplingMethod::BicubicSmoother,
                    2 => russet_imaging::ResamplingMethod::BicubicSharper,
                    3 => russet_imaging::ResamplingMethod::Bilinear,
                    4 => russet_imaging::ResamplingMethod::Nearest,
                    _ => russet_imaging::ResamplingMethod::Bicubic,
                };
                let do_resample = dlg.bool("do_resample", true);
                if let Some(tab) = self.active_tab_mut() {
                    tab.doc.dpi = dpi;
                    if do_resample && (nw != tab.doc.width || nh != tab.doc.height) {
                        for layer in &mut tab.doc.layers {
                            if let LayerContent::Raster(ref s) = layer.content {
                                if let Ok(resized) = russet_imaging::resize(s, nw, nh, method) {
                                    layer.content = LayerContent::Raster(Arc::new(resized));
                                }
                            }
                        }
                        tab.doc.width = nw;
                        tab.doc.height = nh;
                        tab.doc.selection = None;
                        tab.clear_contour_cache();
                    }
                    tab.commit_state("Image Size");
                    self.status_message = format!("Resized image to {nw}x{nh} @ {dpi:.0} ppi");
                }
            }
            DialogKind::CanvasSize => {
                let rel = dlg.bool("relative", false);
                let anchor = dlg.choice("anchor", 0);
                let ext = match dlg.choice("extension_color", 0) {
                    1 => [self.bg_color[0], self.bg_color[1], self.bg_color[2], 255],
                    2 => [self.fg_color[0], self.fg_color[1], self.fg_color[2], 255],
                    3 => [255, 255, 255, 255],
                    4 => [0, 0, 0, 255],
                    5 => [128, 128, 128, 255],
                    _ => [0, 0, 0, 0],
                };
                if let Some(tab) = self.active_tab_mut() {
                    let ow = tab.doc.width as i64;
                    let oh = tab.doc.height as i64;
                    let w_in = dlg.int("width", ow);
                    let h_in = dlg.int("height", oh);
                    let nw = (if rel { ow + w_in } else { w_in }).clamp(1, 30000) as u32;
                    let nh = (if rel { oh + h_in } else { h_in }).clamp(1, 30000) as u32;
                    if nw != tab.doc.width || nh != tab.doc.height {
                        let dx = match anchor {
                            1 | 4 | 6 => 0i32,
                            3 | 5 | 8 => nw as i32 - tab.doc.width as i32,
                            _ => (nw as i32 - tab.doc.width as i32) / 2,
                        };
                        let dy = match anchor {
                            1..=3 => 0i32,
                            6..=8 => nh as i32 - tab.doc.height as i32,
                            _ => (nh as i32 - tab.doc.height as i32) / 2,
                        };
                        for layer in &mut tab.doc.layers {
                            if let LayerContent::Raster(ref s) = layer.content {
                                let fill = if layer.is_background {
                                    ext
                                } else {
                                    [0, 0, 0, 0]
                                };
                                let mut out = Surface::filled(nw, nh, fill);
                                let sw = s.width() as i32;
                                let sh = s.height() as i32;
                                for sy in 0..sh {
                                    let ty = sy + dy;
                                    if ty < 0 || ty >= nh as i32 {
                                        continue;
                                    }
                                    for sx in 0..sw {
                                        let tx = sx + dx;
                                        if tx < 0 || tx >= nw as i32 {
                                            continue;
                                        }
                                        out.set_pixel(
                                            tx as u32,
                                            ty as u32,
                                            s.get_pixel(sx as u32, sy as u32),
                                        );
                                    }
                                }
                                layer.content = LayerContent::Raster(Arc::new(out));
                            }
                        }
                        tab.doc.width = nw;
                        tab.doc.height = nh;
                        tab.doc.selection = None;
                        tab.clear_contour_cache();
                        tab.commit_state("Canvas Size");
                        self.status_message = format!("Canvas resized to {nw}x{nh}");
                    }
                }
            }
            DialogKind::GradientEditor => {
                let def = dlg
                    .gradient_studio
                    .to_gradient_definition("Custom Gradient");
                self.grad_opts.method = def.method;
                self.custom_gradient = Some(def);
                self.status_message = "Updated active multi-stop gradient".into();
            }
            DialogKind::ScriptConsole => {
                let preset = dlg.choice("preset", 0);
                let src = match preset {
                    1 => "var l = app.activeDocument.activeLayer.duplicate(); l.name = 'Screen Glow'; l.blendMode = BlendMode.SCREEN; l.opacity = 65; l.applyGaussianBlur(4.0);".to_string(),
                    2 => r##"var d = new ActionDescriptor(); d.putUnitDouble(charIDToTypeID("Rds "), charIDToTypeID("#Pxl"), 3.0); executeAction(charIDToTypeID("GsnB"), d, DialogModes.NO);"##.to_string(),
                    3 => r#"const { action, core } = require("photoshop"); core.executeAsModal(() => { action.batchPlay([{ _obj: "invert" }, { _obj: "desaturate" }], {}); });"#.to_string(),
                    4 => "var d = app.activeDocument; $.writeln(d.name + ' ' + d.width + 'x' + d.height + ' (' + d.layers.length + ' layers)');".to_string(),
                    _ => dlg.text("source", ""),
                };
                return self.run_extendscript_source(&src);
            }
            DialogKind::RenderVideo => {
                let path_str = dlg.text("output_path", "/tmp/russet_render.gif");
                let fmt = dlg.choice("format", 0);
                let fps = dlg.int("fps", 24).clamp(1, 60) as u32;
                let f0 = dlg.int("start_frame", 0).max(0) as usize;
                let f1 = dlg.int("end_frame", 24).max(f0 as i64 + 1) as usize;
                let frame_count = (f1 - f0 + 1).min(240);
                let out_path = std::path::PathBuf::from(&path_str);
                let mut rendered_frames: Vec<Surface> = Vec::with_capacity(frame_count);
                if let Some(tab) = self.active_tab_ref() {
                    let mut scratch_doc = tab.doc.clone();
                    for f in f0..(f0 + frame_count) {
                        for layer in &mut scratch_doc.layers {
                            if let Some(ev) = scratch_doc.video_timeline.evaluate_layer(layer.id, f)
                            {
                                layer.visible = ev.visible;
                                layer.offset_x = ev.offset_x;
                                layer.offset_y = ev.offset_y;
                                layer.opacity = ev.opacity;
                                if let LayerContent::Text(ref mut td) = layer.content {
                                    td.warp.bend = ev.text_warp_bend;
                                }
                            }
                        }
                        if let Ok(comp) = composite_document(&scratch_doc) {
                            rendered_frames.push(comp);
                        }
                    }
                }
                if rendered_frames.is_empty() {
                    self.status_message = "Render Video: no document frames to export".into();
                } else if fmt == 1 {
                    // PNG Image Sequence
                    let dir = if out_path.extension().is_some() {
                        out_path
                            .parent()
                            .unwrap_or_else(|| std::path::Path::new("/tmp"))
                            .join("russet_sequence")
                    } else {
                        out_path.clone()
                    };
                    let _ = std::fs::create_dir_all(&dir);
                    let enc_opts = russet_io::RasterEncodeOptions::default();
                    for (idx, frame) in rendered_frames.iter().enumerate() {
                        let fp = dir.join(format!("frame_{idx:04}.png"));
                        if let Ok(bytes) = russet_io::encode_png(frame, &enc_opts) {
                            let _ = std::fs::write(&fp, bytes);
                        }
                    }
                    self.status_message = format!(
                        "Rendered {} PNG frames to {}",
                        rendered_frames.len(),
                        dir.display()
                    );
                } else if fmt == 2 {
                    // H.264 MP4 via ffmpeg (with automatic PNG sequence export + mux)
                    let tmp_dir = std::env::temp_dir().join("russet_render_mp4_seq");
                    let _ = std::fs::remove_dir_all(&tmp_dir);
                    let _ = std::fs::create_dir_all(&tmp_dir);
                    let enc_opts = russet_io::RasterEncodeOptions::default();
                    for (idx, frame) in rendered_frames.iter().enumerate() {
                        if let Ok(bytes) = russet_io::encode_png(frame, &enc_opts) {
                            let _ =
                                std::fs::write(tmp_dir.join(format!("frame_{idx:04}.png")), bytes);
                        }
                    }
                    let status = std::process::Command::new("ffmpeg")
                        .args([
                            "-y",
                            "-framerate",
                            &fps.to_string(),
                            "-i",
                            tmp_dir.join("frame_%04d.png").to_str().unwrap_or(""),
                            "-c:v",
                            "libx264",
                            "-pix_fmt",
                            "yuv420p",
                            out_path.to_str().unwrap_or("/tmp/russet_render.mp4"),
                        ])
                        .status();
                    match status {
                        Ok(st) if st.success() => {
                            self.status_message = format!(
                                "Rendered {} frames ({fps} fps) to {}",
                                rendered_frames.len(),
                                out_path.display()
                            );
                        }
                        _ => {
                            self.status_message = format!(
                                "Saved {} PNG frames to {} (install ffmpeg for MP4 muxing)",
                                rendered_frames.len(),
                                tmp_dir.display()
                            );
                        }
                    }
                } else {
                    // Animated GIF
                    let delay_ms = (1000 / fps.max(1)).max(20);
                    let frames_with_delay: Vec<(Surface, u32)> =
                        rendered_frames.into_iter().map(|s| (s, delay_ms)).collect();
                    match russet_io::encode_animated_gif(&frames_with_delay, true)
                        .and_then(|b| std::fs::write(&out_path, b).map_err(Into::into))
                    {
                        Ok(()) => {
                            self.status_message = format!(
                                "Rendered {} animated GIF frames ({fps} fps) to {}",
                                frames_with_delay.len(),
                                out_path.display()
                            );
                        }
                        Err(e) => {
                            self.status_message = format!("Render Video GIF failed: {e}");
                        }
                    }
                }
            }
            DialogKind::Glyphs => {
                const GLYPH_PRESETS: &[&str] = &[
                    "©", "®", "™", "°", "±", "½", "¼", "¾", "\u{FB01}", "\u{FB02}", "•", "…", "—",
                    "–", "€", "£", "¥", "§", "¶", "∞", "★", "→",
                ];
                let custom = dlg.text("custom_glyph", "").trim().to_string();
                let glyph_str = if !custom.is_empty() {
                    if let Some(hex) = custom
                        .strip_prefix("U+")
                        .or_else(|| custom.strip_prefix("u+"))
                    {
                        u32::from_str_radix(hex, 16)
                            .ok()
                            .and_then(char::from_u32)
                            .map(|c| c.to_string())
                            .unwrap_or(custom)
                    } else {
                        custom
                    }
                } else {
                    let idx = dlg.choice("preset_glyph", 0);
                    GLYPH_PRESETS.get(idx).copied().unwrap_or("©").to_string()
                };
                let fam = dlg.text("font_family", &self.type_opts.font_family);
                let fg = self.fg_color;
                let default_size = self.type_opts.size_pt.max(36.0);
                if let Some(tab) = self.active_tab_mut() {
                    let aid = tab.doc.active_layer_id;
                    let mut inserted = false;
                    if let Some(l) = aid.and_then(|id| tab.doc.layer_mut(id)) {
                        if let LayerContent::Text(ref mut td) = l.content {
                            td.text.push_str(&glyph_str);
                            if !fam.is_empty() {
                                td.font_family = fam.clone();
                            }
                            inserted = true;
                        }
                    }
                    if !inserted {
                        let w = tab.doc.width as f32;
                        let h = tab.doc.height as f32;
                        let td = russet_core::TextLayerData::new(
                            glyph_str.clone(),
                            if fam.is_empty() { "Helvetica" } else { &fam },
                            default_size,
                            russet_core::Pixel::new(
                                fg[0] as f32 / 255.0,
                                fg[1] as f32 / 255.0,
                                fg[2] as f32 / 255.0,
                                1.0,
                            ),
                            [w * 0.25, h * 0.45],
                        );
                        let lid = tab
                            .doc
                            .add_text_layer(format!("Glyph {glyph_str}"), td, None);
                        tab.selected_layers.clear();
                        tab.selected_layers.insert(lid);
                    }
                    tab.commit_state("Insert Glyph");
                }
                self.status_message = format!("Inserted glyph '{glyph_str}'");
            }
            DialogKind::MatchFont => {
                let rank = dlg.choice("pick_rank", 0);
                let cand = dlg.text("candidates", "");
                let picked = cand
                    .split(" | ")
                    .nth(rank)
                    .and_then(|entry| {
                        let after_num = entry.split_once(". ").map(|(_, r)| r).unwrap_or(entry);
                        after_num.split(" (").next()
                    })
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| dlg.text("top_match", "Helvetica"));
                self.type_opts.font_family = picked.clone();
                if dlg.bool("apply_to_layer", true) {
                    if let Some(tab) = self.active_tab_mut() {
                        let aid = tab.doc.active_layer_id;
                        if let Some(l) = aid.and_then(|id| tab.doc.layer_mut(id)) {
                            if let LayerContent::Text(ref mut td) = l.content {
                                td.font_family = picked.clone();
                                tab.commit_state(format!("Match Font: {picked}"));
                            }
                        }
                    }
                }
                self.status_message = format!("Matched font applied: {picked}");
            }
            DialogKind::PluginManager => {
                let act = dlg.choice("action", 0);
                let path_str = dlg.text("plugin_path", "").trim().to_string();
                if act == 1 {
                    for dir in russet_scripting::PluginManager::default_plugin_dirs() {
                        self.plugin_manager.scan_directory(&dir);
                    }
                    self.status_message = format!(
                        "Plugin folders scanned: {} plugins registered",
                        self.plugin_manager.plugins.len()
                    );
                } else if !path_str.is_empty() {
                    let p = std::path::PathBuf::from(&path_str);
                    match self.plugin_manager.register_path(&p) {
                        Ok(meta) => {
                            let pm = self.plugin_manager.clone();
                            if let Some(tab) = self.active_tab_mut() {
                                match pm.run_plugin(&meta, &mut tab.doc) {
                                    Ok(rep) => {
                                        tab.commit_state(format!("Plugin: {}", rep.plugin_name));
                                        self.status_message = rep.message;
                                    }
                                    Err(e) => {
                                        self.status_message = format!("Plugin error: {e}");
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            self.status_message = format!("Plugin load error: {e}");
                        }
                    }
                } else {
                    self.status_message =
                        "Enter a .8bf, .plugin, UXP folder/manifest.json, or .jsx path, or choose Rescan.".into();
                }
            }
            DialogKind::RenameLayer => {
                let new_name = dlg.text("name", "").trim().to_string();
                if !new_name.is_empty() {
                    if let Some(id) = self.active_tab_ref().and_then(|t| t.doc.active_layer_id) {
                        self.rename_layer(id, new_name);
                    }
                }
            }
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
                let opacity = (dlg.float("opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
                let sel = self.active_tab_ref().and_then(|t| t.doc.selection.clone());
                self.apply_active_layer_op("Fill", move |_, s| {
                    russet_imaging::atn_geometry::fill_surface(
                        s,
                        rgb,
                        None,
                        sel.as_deref(),
                        opacity,
                        BlendMode::Normal,
                        preserve,
                    );
                });
            }
            DialogKind::Stroke => {
                let width = dlg.int("width", 4).clamp(1, 250) as u32;
                let rgb = dlg.rgb("color", self.fg_color);
                let loc = match dlg.choice("location", 1) {
                    0 => "inside",
                    2 => "outside",
                    _ => "center",
                };
                let opacity = (dlg.float("opacity", 100.0) / 100.0).clamp(0.0, 1.0) as f32;
                let sel = self.active_tab_ref().and_then(|t| t.doc.selection.clone());
                self.apply_active_layer_op("Stroke", move |_, s| {
                    let mask = sel
                        .as_deref()
                        .cloned()
                        .unwrap_or_else(|| SelectionMask::full(s.width(), s.height()));
                    russet_imaging::atn_geometry::stroke_selection_surface(
                        s,
                        &mask,
                        width,
                        loc,
                        rgb,
                        BlendMode::Normal,
                        opacity,
                        false,
                    );
                });
            }
            DialogKind::ExportAs => {
                let fmt_idx = dlg.choice("format", self.menu_prefs.quick_export_format.min(7));
                let ext = match fmt_idx {
                    1 => "jpg",
                    2 => "webp",
                    3 => "tiff",
                    4 => "psd",
                    5 | 6 => "pdf",
                    7 => "dng",
                    _ => "png",
                };
                let quality = dlg
                    .float("quality", self.menu_prefs.quick_export_quality as f64)
                    .round()
                    .clamp(1.0, 100.0) as u8;
                let scale_pct = dlg.float("scale", 100.0).clamp(10.0, 400.0) as f32;
                let convert_srgb = dlg.bool("convert_srgb", self.menu_prefs.quick_export_srgb);
                if fmt_idx <= 3 {
                    self.menu_prefs.quick_export_format = fmt_idx;
                }
                self.menu_prefs.quick_export_quality = quality;
                self.menu_prefs.quick_export_srgb = convert_srgb;
                self.menu_prefs.save();
                let pdf_x_standard = match fmt_idx {
                    5 => Some(russet_io::PdfXStandard::PdfX1a2001),
                    6 => Some(russet_io::PdfXStandard::PdfX4),
                    _ => None,
                };
                self.pending_export_request = Some(PendingExportRequest {
                    format_ext: ext.to_string(),
                    quality,
                    scale_pct,
                    convert_srgb,
                    pdf_x_standard,
                });
            }
            DialogKind::Settings => {
                self.apply_settings_dialog_values(&dlg);
            }
            _ => {
                self.status_message = format!("Applied {}", dlg.spec.title);
            }
        }
        UpdateHints::all()
    }

    /// Applies and persists all Settings dialog values to live session state and disk.
    fn apply_settings_dialog_values(&mut self, dlg: &ActiveDialogState) {
        let mode = if dlg.choice("engine_mode", 0) == 1 {
            russet_core::EngineMode::Native
        } else {
            russet_core::EngineMode::Photoshop2026Calibrated
        };
        self.set_engine_mode(mode);
        let g = dlg.bool("show_global_menu", self.menu_prefs.show_global_menu);
        let a = dlg.bool("show_in_app_menu", self.menu_prefs.show_in_app_menu);
        self.menu_prefs.show_global_menu = g;
        self.menu_prefs.show_in_app_menu = a;
        self.scrubby_zoom = dlg.bool("scrubby_zoom", self.scrubby_zoom);
        self.open_as_tabs = dlg.bool("open_as_tabs", self.open_as_tabs);
        self.menu_prefs.open_as_tabs = self.open_as_tabs;
        self.menu_prefs.quick_export_format = dlg
            .choice("quick_export_format", self.menu_prefs.quick_export_format)
            .min(3);
        self.menu_prefs.quick_export_quality = dlg
            .int(
                "quick_export_quality",
                self.menu_prefs.quick_export_quality as i64,
            )
            .clamp(1, 100) as u8;
        self.menu_prefs.quick_export_srgb =
            dlg.bool("quick_export_srgb", self.menu_prefs.quick_export_srgb);
        self.menu_prefs.quick_export_metadata = dlg.bool(
            "quick_export_metadata",
            self.menu_prefs.quick_export_metadata,
        );
        self.menu_prefs.auto_check_updates =
            dlg.bool("auto_check_updates", self.menu_prefs.auto_check_updates);
        self.menu_prefs.auto_install_updates =
            dlg.bool("auto_install_updates", self.menu_prefs.auto_install_updates);
        self.menu_prefs.include_prereleases =
            dlg.bool("include_prereleases", self.menu_prefs.include_prereleases);
        self.menu_prefs.enforce_invariant();
        self.menu_prefs.save();
        self.show_contextual_task_bar =
            dlg.bool("show_contextual_bar", self.show_contextual_task_bar);
        if dlg.bool("install_birefnet", false) {
            self.status_message = "Installing BiRefNet-Lite (MIT) model in background…".to_string();
            std::thread::spawn(|| {
                let _ = russet_ai::install_birefnet_model();
            });
        }
        if dlg.bool("install_lensfun", false) {
            self.status_message =
                "Downloading Open Lensfun camera & lens optics database in background…".to_string();
            std::thread::spawn(|| {
                let _ = russet_ai::install_lensfun_database();
            });
        }
        if dlg.bool("install_raw_neural", false) {
            self.status_message =
                "Installing NAFNet (MIT) + Swin2SR 2x (Apache-2.0) RAW Enhance models in background…"
                    .to_string();
            std::thread::spawn(|| {
                let _ = russet_ai::install_neural_raw_enhance_models();
            });
        }
    }

    /// Commits the active Crop rectangle (or active Selection bounding box for `Image > Crop`)
    /// using `russet_imaging::crop_document`, recording a single undoable history state.
    pub fn commit_active_crop(&mut self) -> bool {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return false;
        };
        let bounds = if let Some([cx, cy, cw, ch]) = tab.crop_rect.take() {
            Some((cx as i32, cy as i32, (cx + cw) as i32, (cy + ch) as i32))
        } else if let Some(sel) = tab.doc.selection.as_ref() {
            let (mut min_x, mut min_y, mut max_x, mut max_y) = (u32::MAX, u32::MAX, 0u32, 0u32);
            for y in 0..sel.height {
                let row = (y as usize) * (sel.width as usize);
                for x in 0..sel.width {
                    if sel.coverage[row + x as usize] > 0 {
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x + 1);
                        max_y = max_y.max(y + 1);
                    }
                }
            }
            if min_x < max_x && min_y < max_y {
                Some((min_x as i32, min_y as i32, max_x as i32, max_y as i32))
            } else {
                None
            }
        } else {
            None
        };
        let Some((left, top, right, bottom)) = bounds else {
            self.status_message = "Drag on the canvas with the Crop Tool first".to_string();
            return false;
        };
        russet_imaging::atn_geometry::crop_document(&mut tab.doc, left, top, right, bottom);
        let (nw, nh) = (tab.doc.width, tab.doc.height);
        tab.pan = Vec2::ZERO;
        tab.dirty = true;
        tab.commit_state("Crop");
        self.status_message = format!("Cropped image to {nw}×{nh} px");
        true
    }

    pub fn cancel_dialog(&mut self) -> UpdateHints {
        if let Some(lq) = self.liquify_live.take() {
            if let Some(tab) = self.tabs.get_mut(lq.tab_idx) {
                if let Some(layer) = tab.doc.layer_mut(lq.layer_id) {
                    layer.content = LayerContent::Raster(Arc::new(lq.orig_surface));
                    tab.doc.revision += 1;
                }
            }
        }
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

    // --- Complete 732-Command Dispatcher (delegates to commands.rs, ZERO Unhandled) ---

    pub fn execute_command(&mut self, id: &str) -> (CommandOutcome, UpdateHints) {
        if id == "russet.menu.toggle_global" {
            let next = !self.menu_prefs.show_global_menu;
            if self.menu_prefs.set_global(next) {
                self.menu_prefs.save();
            } else {
                self.status_message = "At least one menu bar must remain active".into();
            }
            return (
                CommandOutcome::MenuBarChanged,
                UpdateHints {
                    sync_menus: true,
                    ..Default::default()
                },
            );
        }
        if id == "russet.menu.toggle_in_app" {
            let next = !self.menu_prefs.show_in_app_menu;
            if self.menu_prefs.set_in_app(next) {
                self.menu_prefs.save();
            } else {
                self.status_message = "At least one menu bar must remain active".into();
            }
            return (
                CommandOutcome::MenuBarChanged,
                UpdateHints {
                    sync_menus: true,
                    ..Default::default()
                },
            );
        }
        let (outcome, hints) = crate::commands::dispatch_command(self, id);
        if outcome == CommandOutcome::OpenAbout {
            self.about_open = true;
        }
        (outcome, hints)
    }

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
            ActiveTool::Gradient
            | ActiveTool::Crop
            | ActiveTool::PerspectiveCrop
            | ActiveTool::Ruler => {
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
            let shifted = shift_selection_mask(orig_mask, dx, dy);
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

        // Gradient / Crop / Ruler drag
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

    fn begin_brush_stroke_buffer(&mut self, tab_idx: usize) {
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

    fn stamp_dab_single(&mut self, pt: Point2) {
        let tool = self.tool;
        let radius = (self.brush.size * 0.5).max(0.5);
        let hardness = if tool == ActiveTool::Pencil {
            1.0
        } else {
            self.brush.hardness.clamp(0.0, 1.0)
        };
        let stroke_opacity = self.brush.opacity.clamp(0.01, 1.0);
        let flow = self.brush.flow.clamp(0.01, 1.0);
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

fn shift_selection_mask(src: &SelectionMask, dx: i32, dy: i32) -> SelectionMask {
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
