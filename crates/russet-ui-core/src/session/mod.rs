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

static NEXT_DOC_UID: AtomicU64 = AtomicU64::new(1);

/// Pending Export As / Quick Export request awaiting native OS save destination picker.
mod dialogs;
mod input;
mod overlays_and_paint;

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
    pub raw_smart_recipes: std::collections::HashMap<
        LayerId,
        (Arc<Surface>, crate::strategic_features::RawSmartParameters),
    >,
    pub ai_mask_smart_recipes: std::collections::HashMap<
        LayerId,
        (
            Arc<Surface>,
            crate::strategic_features::AiMaskSmartParameters,
        ),
    >,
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
            raw_smart_recipes: std::collections::HashMap::new(),
            ai_mask_smart_recipes: std::collections::HashMap::new(),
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
    pub pending_text_clipboard: Option<String>,
    pub macro_recorder: crate::strategic_features::WorkflowMacroRecorder,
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
    move_multi_origins: Vec<(LayerId, i32, i32)>,
    pub align_to_canvas: bool,
    pub crop_aspect: CropAspectPreset,
    pub crop_angle_deg: f32,
    crop_drag: Option<(CropDragKind, Point2, [u32; 4], f32)>,
    /// Live cross-document drag drop highlight (tab uid of hovered destination document, if any).
    pub cross_doc_hover_uid: Option<u64>,
    /// Hovered target document coordinates during cross-document Move drag (for translucent ghost).
    pub cross_doc_hover_doc_pt: Option<Point2>,
    /// Source document UID currently being dragged across documents.
    pub cross_doc_drag_source_uid: Option<u64>,
    /// Live tablet / stylus dynamics (`pressure` 0..1, `tilt` -1..1, barrel `rotation_deg`).
    pub stylus_pressure: f32,
    pub stylus_tilt: (f32, f32),
    pub stylus_rotation_deg: f32,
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
    // Interactive Workflow Flowchart Builder state
    pub flowchart: crate::flowchart::WorkflowFlowchartGraph,
    pub flowchart_selected_port: Option<crate::flowchart::FlowPortSelection>,
    pub flowchart_selected_node: Option<u64>,
    pub flowchart_active_node: Option<u64>,
    pub flowchart_walkthrough_stage: Option<usize>,
    pub flowchart_walkthrough_last_tick: Option<Instant>,
    pub flowchart_caption: Option<String>,
    pub flowchart_status: String,
    pub flowchart_completed_nodes: HashSet<u64>,
    pub flowchart_live_run: Option<ActiveFlowchartRun>,
    pub flowchart_revision: u64,
    pub flowchart_ai_prompt: String,
    pub flowchart_voice_listening: bool,
    pub flowchart_voice_status: Option<String>,
    pub flowchart_ai_refining: bool,
    pub flowchart_creating_axon: bool,
    pub flowchart_pending_axon: Option<crate::axon::AxonProgram>,
    pub flowchart_pending_axon_preview: Option<Surface>,
    pub flowchart_selected_axon_preview: Option<Surface>,
    pub script_studio_items: Vec<crate::script_studio::ScriptStudioItem>,
    pub script_studio_filter: crate::script_studio::ScriptStudioFilter,
    pub script_studio_selected_id: String,
    pub script_studio_params: Vec<crate::script_studio::ScriptParameter>,
    pub script_studio_show_code: bool,
    pub script_studio_preview: Option<Surface>,
    pub script_studio_console: String,
    pub script_studio_revision: u64,
}

/// Origin of a live step-by-step workflow run so status/console messaging updates the right UI.
#[derive(Debug, Clone)]
pub enum FlowchartRunOrigin {
    Flowchart,
    Walkthrough,
    ScriptStudio { item_name: String },
}

/// Live step-by-step workflow runner state: executes ONE node per tick and flushes the updated
/// image immediately to the canvas before advancing to the next step.
#[derive(Debug, Clone)]
pub struct ActiveFlowchartRun {
    pub graph: crate::flowchart::WorkflowFlowchartGraph,
    pub order: Vec<u64>,
    pub cursor: usize,
    pub tab_index: usize,
    pub target_layer_id: LayerId,
    pub width: u32,
    pub height: u32,
    pub depth: PixelDepth,
    pub color_encoding: russet_core::ColorEncoding,
    pub src_rgba: Vec<u8>,
    pub buf: Vec<[f32; 4]>,
    pub executed: Vec<u64>,
    pub resolved_vars: std::collections::BTreeMap<String, f64>,
    pub next_step_at: Instant,
    pub started_at: Instant,
    pub origin: FlowchartRunOrigin,
}

/// Crop tool aspect-ratio presets exposed in the Crop options bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CropAspectPreset {
    #[default]
    Free,
    Square1x1,
    Portrait4x5,
    Landscape16x9,
    Original,
}

impl CropAspectPreset {
    pub fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Square1x1,
            2 => Self::Portrait4x5,
            3 => Self::Landscape16x9,
            4 => Self::Original,
            _ => Self::Free,
        }
    }
    pub fn to_index(self) -> usize {
        match self {
            Self::Free => 0,
            Self::Square1x1 => 1,
            Self::Portrait4x5 => 2,
            Self::Landscape16x9 => 3,
            Self::Original => 4,
        }
    }
    pub fn ratio(self, doc_w: u32, doc_h: u32) -> Option<f32> {
        match self {
            Self::Free => None,
            Self::Square1x1 => Some(1.0),
            Self::Portrait4x5 => Some(4.0 / 5.0),
            Self::Landscape16x9 => Some(16.0 / 9.0),
            Self::Original => Some((doc_w.max(1) as f32) / (doc_h.max(1) as f32)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CropDragKind {
    NewBox,
    MoveBox,
    ResizeNW,
    ResizeN,
    ResizeNE,
    ResizeE,
    ResizeSE,
    ResizeS,
    ResizeSW,
    ResizeW,
    Rotate,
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
            pending_text_clipboard: None,
            macro_recorder: crate::strategic_features::WorkflowMacroRecorder::default(),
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
            move_multi_origins: Vec::new(),
            align_to_canvas: false,
            crop_aspect: CropAspectPreset::Free,
            crop_angle_deg: 0.0,
            crop_drag: None,
            cross_doc_hover_uid: None,
            cross_doc_hover_doc_pt: None,
            cross_doc_drag_source_uid: None,
            stylus_pressure: 1.0,
            stylus_tilt: (0.0, 0.0),
            stylus_rotation_deg: 0.0,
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
            flowchart: {
                crate::flowchart::WorkflowFlowchartGraph::starter()
            },
            flowchart_selected_port: Some(crate::flowchart::FlowPortSelection {
                node_id: 1,
                is_output: true,
            }),
            flowchart_selected_node: Some(1),
            flowchart_active_node: None,
            flowchart_walkthrough_stage: None,
            flowchart_walkthrough_last_tick: None,
            flowchart_caption: None,
            flowchart_status: "Type or speak a workflow, or click any Output/Input port for Top-3 Smart Suggestions.".into(),
            flowchart_completed_nodes: HashSet::new(),
            flowchart_live_run: None,
            flowchart_revision: 1,
            flowchart_ai_prompt: String::new(),
            flowchart_voice_listening: false,
            flowchart_voice_status: None,
            flowchart_ai_refining: false,
            flowchart_creating_axon: false,
            flowchart_pending_axon: None,
            flowchart_pending_axon_preview: None,
            flowchart_selected_axon_preview: None,
            script_studio_items: crate::script_studio::ScriptStudioLibrary::built_in_items(),
            script_studio_filter: crate::script_studio::ScriptStudioFilter::All,
            script_studio_selected_id: "builtin.jsx.soft_glow".into(),
            script_studio_params: {
                let items = crate::script_studio::ScriptStudioLibrary::built_in_items();
                items
                    .iter()
                    .find(|i| i.id == "builtin.jsx.soft_glow")
                    .map(|i| {
                        crate::script_studio::ScriptParameterEngine::extract_parameters(
                            &i.source,
                            i.kind,
                        )
                    })
                    .unwrap_or_default()
            },
            script_studio_show_code: true,
            script_studio_preview: None,
            script_studio_console: "Ready. Pick any Action (.atn), ExtendScript (.jsx), Axon (.axon), or Flowchart (.flow.json), tune GUI parameters, and click Run with GUI Settings.".into(),
            script_studio_revision: 1,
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

    // --- Interactive Workflow Flowchart Builder Controller ---

    /// Ensures a vivid demo document exists so the Animated Walkthrough or Run Flow always
    /// demonstrates a real, visible pixel transformation on screen.
    pub fn ensure_flowchart_demo_document(&mut self) {
        if !self.tabs.is_empty() {
            return;
        }
        let w = 960u32;
        let h = 640u32;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let fy = y as f32 / h as f32;
            for x in 0..w {
                let fx = x as f32 / w as f32;
                // Muted twilight gradient sky -> warm horizon -> deep slate mountain silhouette
                let mut r = 38.0 + 135.0 * (1.0 - fy).powf(0.8) * (0.4 + 0.6 * fx);
                let mut g = 48.0 + 92.0 * (1.0 - fy) + 34.0 * (fx * std::f32::consts::PI).sin();
                let mut b = 82.0 + 96.0 * (1.0 - fy * 0.7);
                // Soft glowing sun disc near upper-right third
                let dx = (fx - 0.68) * (w as f32 / h as f32);
                let dy = fy - 0.34;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist < 0.22 {
                    let glow = ((0.22 - dist) / 0.22).powf(1.5);
                    r += 110.0 * glow;
                    g += 88.0 * glow;
                    b += 45.0 * glow;
                }
                // Layered mountain ridges
                let ridge1 = 0.56 + 0.08 * (fx * 7.5).sin() + 0.04 * (fx * 19.0).cos();
                let ridge2 = 0.68 + 0.06 * (fx * 5.2 + 1.2).cos() + 0.03 * (fx * 14.0).sin();
                if fy > ridge2 {
                    r *= 0.32;
                    g *= 0.36;
                    b *= 0.44;
                } else if fy > ridge1 {
                    r *= 0.52;
                    g *= 0.54;
                    b *= 0.64;
                }
                let idx = ((y * w + x) * 4) as usize;
                rgba[idx] = r.clamp(0.0, 255.0) as u8;
                rgba[idx + 1] = g.clamp(0.0, 255.0) as u8;
                rgba[idx + 2] = b.clamp(0.0, 255.0) as u8;
                rgba[idx + 3] = 255;
            }
        }
        if let Ok(surf) = Surface::from_rgba8(w, h, rgba) {
            let mut doc = Document::new("Flowchart Studio Sample", w, h);
            doc.depth = PixelDepth::U8;
            doc.engine_mode = self.engine_mode;
            let lid = doc.add_raster_layer("Background", surf, None);
            doc.active_layer_id = Some(lid);
            let mut tab = DocTab::from_document(doc, None);
            tab.floating = !self.open_as_tabs;
            self.tabs.push(tab);
            self.active_tab = self.tabs.len() - 1;
            self.show_home_screen = false;
        }
    }

    pub fn flowchart_current_suggestions(&self) -> Vec<crate::flowchart::FlowPathSuggestion> {
        if !self.menu_prefs.flowchart_smart_suggestions {
            return Vec::new();
        }
        let Some(port) = self.flowchart_selected_port else {
            return Vec::new();
        };
        crate::flowchart::FlowchartSuggester::top_three(port, &self.flowchart)
    }

    pub fn flowchart_select_port(&mut self, port: crate::flowchart::FlowPortSelection) {
        if let Some(prev) = self.flowchart_selected_port {
            if prev.node_id != port.node_id && prev.is_output != port.is_output {
                let (from, to) = if prev.is_output {
                    (prev.node_id, port.node_id)
                } else {
                    (port.node_id, prev.node_id)
                };
                if self.flowchart.connect(from, to, None) {
                    self.flowchart_status = "Connected flow wire.".into();
                    self.flowchart_selected_port = Some(crate::flowchart::FlowPortSelection {
                        node_id: to,
                        is_output: true,
                    });
                    self.flowchart_selected_node = Some(to);
                    self.flowchart_revision += 1;
                    return;
                }
            }
        }
        self.flowchart_selected_port = Some(port);
        self.flowchart_selected_node = Some(port.node_id);
        self.flowchart_revision += 1;
    }

    pub fn flowchart_apply_suggestion(&mut self, idx: usize) {
        let suggestions = self.flowchart_current_suggestions();
        let Some(s) = suggestions.get(idx).cloned() else {
            return;
        };
        let Some(anchor) = self.flowchart_selected_port else {
            return;
        };
        if let Some(created_id) = self.flowchart.apply_suggestion(&s, anchor) {
            self.flowchart_selected_node = Some(created_id);
            if s.kind.has_output_port() {
                self.flowchart_selected_port = Some(crate::flowchart::FlowPortSelection {
                    node_id: created_id,
                    is_output: true,
                });
            } else {
                self.flowchart_selected_port = None;
            }
            self.flowchart_status = format!("Added {} ({}% match).", s.title, s.confidence_pct);
            self.flowchart_revision += 1;
        }
    }

    pub fn flowchart_add_node(&mut self, kind: crate::flowchart::FlowNodeKind) {
        let count = self.flowchart.nodes.len();
        let x = 40.0 + ((count as f64 * 160.0) % 520.0);
        let y = 50.0 + ((count % 3) as f64 * 90.0);
        let id = self.flowchart.add_node(kind, None, x, y, None, None, None);
        self.flowchart_selected_node = Some(id);
        if kind.has_output_port() {
            self.flowchart_selected_port = Some(crate::flowchart::FlowPortSelection {
                node_id: id,
                is_output: true,
            });
        }
        self.flowchart_status = format!("Added {} node.", kind.default_title());
        self.flowchart_revision += 1;
    }

    pub fn flowchart_remove_selected_node(&mut self) {
        if let Some(id) = self.flowchart_selected_node {
            if self
                .flowchart
                .node(id)
                .is_some_and(|n| n.kind != crate::flowchart::FlowNodeKind::ActiveImage)
            {
                self.flowchart.remove_node(id);
                self.flowchart_selected_node = None;
                self.flowchart_selected_port = None;
                self.flowchart_status = "Removed selected node.".into();
                self.flowchart_revision += 1;
            }
        }
    }

    pub fn flowchart_set_variable_value(&mut self, node_id: u64, value: f64) {
        if let Some(node) = self.flowchart.node_mut(node_id) {
            if node.kind == crate::flowchart::FlowNodeKind::Variable {
                node.variable_value = Some(value);
                self.flowchart_revision += 1;
            }
        }
    }

    pub fn flowchart_set_variable_name(&mut self, node_id: u64, name: String) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(node) = self.flowchart.node_mut(node_id) {
            if node.kind == crate::flowchart::FlowNodeKind::Variable {
                node.variable_name = Some(trimmed.to_string());
                node.title = format!("Variable: {trimmed}");
                self.flowchart_revision += 1;
            }
        }
    }

    pub fn flowchart_set_param_by_index(&mut self, node_id: u64, param_idx: usize, value: f64) {
        if let Some(node) = self.flowchart.node_mut(node_id) {
            if let Some(key) = node.params.keys().nth(param_idx).cloned() {
                node.params.insert(key, value);
                self.flowchart_revision += 1;
            }
        }
    }

    pub fn flowchart_toggle_suggestions(&mut self, enabled: bool) {
        self.menu_prefs.flowchart_smart_suggestions = enabled;
        #[cfg(not(test))]
        self.menu_prefs.save();
        self.flowchart_status = if enabled {
            "Top-3 Smart Path Suggestions enabled.".into()
        } else {
            "Top-3 Smart Path Suggestions turned off.".into()
        };
        self.flowchart_revision += 1;
    }

    pub fn flowchart_toggle_ai_builder(&mut self, enabled: bool) {
        self.menu_prefs.flowchart_ai_builder_enabled = enabled;
        #[cfg(not(test))]
        self.menu_prefs.save();
        if !enabled {
            self.flowchart_voice_listening = false;
            self.flowchart_voice_status = None;
        }
        self.flowchart_status = if enabled {
            "AI Workflow Builder enabled (real-time typing + optional voice mic).".into()
        } else {
            "AI Workflow Builder turned off.".into()
        };
        self.flowchart_revision += 1;
    }

    pub fn flowchart_apply_ai_prompt_live(&mut self, text: String) {
        self.flowchart_ai_prompt = text.clone();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let lower = trimmed.to_ascii_lowercase();
        let has_existing_axon = self
            .flowchart
            .nodes
            .iter()
            .any(|n| n.kind == crate::flowchart::FlowNodeKind::Axon);
        let artistic_prefix = lower.starts_with("make ")
            || lower.starts_with("turn ")
            || lower.starts_with("change ")
            || lower.starts_with("paint ")
            || lower.starts_with("style ")
            || lower.starts_with("render ");
        if crate::axon::AxonSynthesizer::requires_axon(trimmed)
            || has_existing_axon
            || artistic_prefix
        {
            self.flowchart_status = "Click 'Create Axon' to derive compiled algorithm and live Preview (0 AI calls on run).".into();
            self.flowchart_revision += 1;
            return;
        }
        let plan = crate::flowchart::AiWorkflowPlanner::plan_local(trimmed);
        self.flowchart = plan.graph;
        self.flowchart_completed_nodes.clear();
        if let Some(last_node) = self
            .flowchart
            .nodes
            .iter()
            .rev()
            .find(|n| n.kind.has_output_port())
        {
            self.flowchart_selected_node = Some(last_node.id);
            self.flowchart_selected_port = Some(crate::flowchart::FlowPortSelection {
                node_id: last_node.id,
                is_output: true,
            });
        }
        self.flowchart_status = plan.explanation;
        self.flowchart_revision += 1;
    }

    fn active_surface_for_axon_preview(&mut self) -> Option<Surface> {
        self.ensure_flowchart_demo_document();
        let tab = self.tabs.get_mut(self.active_tab)?;
        let layer_id = tab
            .doc
            .active_layer_id
            .or_else(|| tab.doc.layers.first().map(|l| l.id))?;
        let raster_opt = tab
            .doc
            .layer(layer_id)
            .and_then(|layer| match &layer.content {
                LayerContent::Raster(s) => Some((**s).clone()),
                LayerContent::PagedRaster(p) => p.to_dense().ok(),
                _ => None,
            });
        if let Some(s) = raster_opt {
            Some(s)
        } else {
            tab.ensure_composite_rgba8().cloned()
        }
    }

    pub fn flowchart_set_pending_axon(&mut self, program: crate::axon::AxonProgram) {
        self.flowchart_creating_axon = false;
        let preview = self.active_surface_for_axon_preview().and_then(|src| {
            crate::axon::AxonVirtualMachine::render_preview(&program, &src, Some(1.0), 320).ok()
        });
        let short_hash: String = program.algorithm_hash.chars().take(8).collect();
        self.flowchart_status = format!(
            "Axon compiled once: {} ({} ops, #{short_hash}) · Preview ready. Click '+ Add to Workflow'.",
            program.algorithm_name,
            program.ops.len()
        );
        self.flowchart_pending_axon = Some(program);
        self.flowchart_pending_axon_preview = preview;
        self.flowchart_revision += 1;
    }

    pub fn flowchart_add_pending_axon(&mut self) {
        let Some(prog) = self.flowchart_pending_axon.take() else {
            return;
        };
        let name = prog.algorithm_name.clone();
        let node_id = self.flowchart.insert_axon_node(prog);
        self.flowchart_selected_node = Some(node_id);
        self.flowchart_selected_port = Some(crate::flowchart::FlowPortSelection {
            node_id,
            is_output: true,
        });
        self.flowchart_selected_axon_preview = self.flowchart_pending_axon_preview.take();
        self.flowchart_completed_nodes.clear();
        let count = self
            .flowchart
            .nodes
            .iter()
            .filter(|n| n.kind == crate::flowchart::FlowNodeKind::Axon)
            .count();
        self.flowchart_status = format!(
            "Added Axon '{name}' to workflow ({count} Axon step{} · 0 AI calls on run).",
            if count == 1 { "" } else { "s" }
        );
        self.flowchart_revision += 1;
    }

    pub fn flowchart_dismiss_pending_axon(&mut self) {
        self.flowchart_pending_axon = None;
        self.flowchart_pending_axon_preview = None;
        self.flowchart_revision += 1;
    }

    pub fn flowchart_refresh_selected_axon_preview(&mut self) {
        let (prog_opt, strength) = match self
            .flowchart_selected_node
            .and_then(|id| self.flowchart.node(id))
        {
            Some(node) if node.kind == crate::flowchart::FlowNodeKind::Axon => {
                let resolved = self.flowchart.resolved_parameters(node.id);
                let s = resolved
                    .get("strength")
                    .copied()
                    .or_else(|| node.params.get("strength").copied())
                    .unwrap_or(1.0);
                (node.axon_program.clone(), s)
            }
            _ => (None, 1.0),
        };
        if let Some(prog) = prog_opt {
            self.flowchart_selected_axon_preview =
                self.active_surface_for_axon_preview().and_then(|src| {
                    crate::axon::AxonVirtualMachine::render_preview(
                        &prog,
                        &src,
                        Some(strength),
                        320,
                    )
                    .ok()
                });
        } else {
            self.flowchart_selected_axon_preview = None;
        }
        self.flowchart_revision += 1;
    }

    pub fn run_selected_axon_on_active(&mut self) -> Result<String, String> {
        let (node_id, prog, strength) = {
            let node = self
                .flowchart_selected_node
                .and_then(|id| self.flowchart.node(id))
                .ok_or_else(|| "No Axon node selected.".to_string())?;
            if node.kind != crate::flowchart::FlowNodeKind::Axon {
                return Err("Selected node is not an Axon step.".into());
            }
            let prog = node
                .axon_program
                .clone()
                .ok_or_else(|| "Axon node has no compiled program.".to_string())?;
            let resolved = self.flowchart.resolved_parameters(node.id);
            let s = resolved
                .get("strength")
                .copied()
                .or_else(|| node.params.get("strength").copied())
                .unwrap_or(1.0);
            (node.id, prog, s)
        };
        self.ensure_flowchart_demo_document();
        let tab = self
            .tabs
            .get_mut(self.active_tab)
            .ok_or_else(|| "No active document open.".to_string())?;
        let layer_id = tab
            .doc
            .active_layer_id
            .or_else(|| tab.doc.layers.first().map(|l| l.id))
            .ok_or_else(|| "Active document has no layers.".to_string())?;
        let (source_surface, target_layer_id) = {
            let raster_opt = tab
                .doc
                .layer(layer_id)
                .and_then(|layer| match &layer.content {
                    LayerContent::Raster(s) => Some((**s).clone()),
                    LayerContent::PagedRaster(p) => p.to_dense().ok(),
                    _ => None,
                });
            if let Some(surf) = raster_opt {
                (surf, Some(layer_id))
            } else if let Some(comp) = tab.ensure_composite_rgba8().cloned() {
                (comp, None)
            } else {
                return Err("Open a document with visible artwork to run Axon.".into());
            }
        };

        let result_surface =
            crate::axon::AxonVirtualMachine::execute(&prog, &source_surface, Some(strength))?;
        let label = format!("Axon: {}", prog.algorithm_name);
        if let Some(lid) = target_layer_id {
            if let Some(layer) = tab.doc.layer_mut(lid) {
                layer.content = LayerContent::Raster(Arc::new(result_surface));
            }
        } else {
            let lid = tab.doc.add_raster_layer(&label, result_surface, None);
            tab.doc.active_layer_id = Some(lid);
        }
        tab.commit_state(label);

        self.flowchart_completed_nodes.insert(node_id);
        let msg = format!(
            "Executed compiled Axon '{}' natively (0 AI calls).",
            prog.algorithm_name
        );
        self.flowchart_status = msg.clone();
        self.status_message = msg.clone();
        self.flowchart_revision += 1;
        Ok(msg)
    }

    pub fn flowchart_apply_cloud_plan(&mut self, plan: crate::flowchart::AiWorkflowPlanResult) {
        self.flowchart = plan.graph;
        self.flowchart_completed_nodes.clear();
        self.flowchart_ai_refining = false;
        if let Some(last_node) = self
            .flowchart
            .nodes
            .iter()
            .rev()
            .find(|n| n.kind.has_output_port())
        {
            self.flowchart_selected_node = Some(last_node.id);
            self.flowchart_selected_port = Some(crate::flowchart::FlowPortSelection {
                node_id: last_node.id,
                is_output: true,
            });
        }
        self.flowchart_status = plan.explanation;
        self.flowchart_revision += 1;
    }

    pub fn flowchart_reset_to_starter(&mut self) {
        self.flowchart_ai_prompt.clear();
        self.flowchart = crate::flowchart::WorkflowFlowchartGraph::starter();
        self.flowchart_selected_node = Some(1);
        self.flowchart_selected_port = Some(crate::flowchart::FlowPortSelection {
            node_id: 1,
            is_output: true,
        });
        self.flowchart_completed_nodes.clear();
        self.flowchart_status = "Cleared workflow.".into();
        self.flowchart_revision += 1;
    }

    pub fn flowchart_dismiss_walkthrough_prompt(&mut self) {
        self.menu_prefs.flowchart_walkthrough_seen = true;
        #[cfg(not(test))]
        self.menu_prefs.save();
        self.flowchart_revision += 1;
    }

    pub fn flowchart_start_walkthrough(&mut self) {
        self.menu_prefs.flowchart_walkthrough_seen = true;
        #[cfg(not(test))]
        self.menu_prefs.save();
        self.ensure_flowchart_demo_document();
        self.flowchart_completed_nodes.clear();
        let (g, caption, port) =
            crate::flowchart::WorkflowFlowchartGraph::walkthrough_stage_graph(0);
        self.flowchart = g;
        self.flowchart_selected_port = port;
        self.flowchart_selected_node = port.map(|p| p.node_id);
        self.flowchart_caption = Some(caption.to_string());
        self.flowchart_status = caption.to_string();
        self.flowchart_walkthrough_stage = Some(0);
        self.flowchart_walkthrough_last_tick = Some(Instant::now());
        self.flowchart_revision += 1;
    }

    /// Advances the animated walkthrough every ~0.85s and executes the final workflow LIVE on
    /// the active document at Step 6/6.
    pub fn flowchart_tick_walkthrough(&mut self) -> Option<UpdateHints> {
        let stage = self.flowchart_walkthrough_stage?;
        let last = self.flowchart_walkthrough_last_tick?;
        if last.elapsed().as_millis() < 850 {
            return None;
        }
        let next = stage + 1;
        if next <= 5 {
            let (g, caption, port) =
                crate::flowchart::WorkflowFlowchartGraph::walkthrough_stage_graph(next);
            self.flowchart = g;
            self.flowchart_selected_port = port;
            self.flowchart_selected_node = port.map(|p| p.node_id);
            self.flowchart_caption = Some(caption.to_string());
            self.flowchart_status = caption.to_string();
            self.flowchart_walkthrough_stage = Some(next);
            self.flowchart_walkthrough_last_tick = Some(Instant::now());
            self.flowchart_revision += 1;

            if next == 5 {
                // Start the live step-by-step runner so every step visibly updates the canvas!
                self.flowchart_walkthrough_stage = None;
                self.flowchart_walkthrough_last_tick = None;
                let g = self.flowchart.clone();
                match self.start_flowchart_live_run(g, FlowchartRunOrigin::Walkthrough) {
                    Ok(hints) => return Some(hints),
                    Err(e) => {
                        self.flowchart_caption = Some(format!("Walkthrough error: {e}"));
                        return Some(UpdateHints::all());
                    }
                }
            }
            return Some(UpdateHints {
                sync_dialogs: true,
                ..Default::default()
            });
        }
        self.flowchart_walkthrough_stage = None;
        self.flowchart_walkthrough_last_tick = None;
        None
    }

    pub fn flowchart_export_jsx(&mut self) -> String {
        let jsx = self
            .flowchart
            .to_macro_recorder()
            .export_extendscript("Russet");
        self.pending_text_clipboard = Some(jsx.clone());
        self.flowchart_status = "Copied runnable ExtendScript (.jsx) to clipboard.".into();
        self.status_message = self.flowchart_status.clone();
        self.flowchart_revision += 1;
        jsx
    }

    pub fn is_flowchart_running(&self) -> bool {
        self.flowchart_live_run.is_some()
    }

    /// Starts a live step-by-step workflow run that immediately reflects each step's pixel change
    /// on the active canvas before moving on to the next step, committing ONE undo record at completion.
    pub fn start_flowchart_live_run(
        &mut self,
        graph: crate::flowchart::WorkflowFlowchartGraph,
        origin: FlowchartRunOrigin,
    ) -> Result<UpdateHints, String> {
        if self.flowchart_live_run.is_some() {
            return Ok(UpdateHints::default());
        }
        self.ensure_flowchart_demo_document();
        let order = graph
            .topological_order()
            .ok_or_else(|| "Workflow Flowchart contains a cycle.".to_string())?;
        if order.is_empty() {
            return Err("Flowchart has no executable nodes.".into());
        }
        let tab_index = self.active_tab;
        let tab = self
            .tabs
            .get_mut(tab_index)
            .ok_or_else(|| "No active document open.".to_string())?;
        let layer_id = tab
            .doc
            .active_layer_id
            .or_else(|| tab.doc.layers.first().map(|l| l.id))
            .ok_or_else(|| "Active document has no layers.".to_string())?;
        let (source_surface, target_layer_id) = {
            let raster_opt = tab
                .doc
                .layer(layer_id)
                .and_then(|layer| match &layer.content {
                    LayerContent::Raster(s) => Some((**s).clone()),
                    LayerContent::PagedRaster(p) => p.to_dense().ok(),
                    _ => None,
                });
            if let Some(surf) = raster_opt {
                (surf, layer_id)
            } else if let Some(comp) = tab.ensure_composite_rgba8().cloned() {
                let lid = tab
                    .doc
                    .add_raster_layer("Flowchart Output", comp.clone(), None);
                tab.doc.active_layer_id = Some(lid);
                (comp, lid)
            } else {
                return Err("Open a document with visible artwork to run the flowchart.".into());
            }
        };

        let (src_rgba, buf) =
            crate::flowchart::FlowchartExecutor::surface_to_work_buf(&source_surface);
        let now = Instant::now();
        self.flowchart_completed_nodes.clear();
        self.flowchart_active_node = order.first().copied();
        self.flowchart_live_run = Some(ActiveFlowchartRun {
            graph,
            order,
            cursor: 0,
            tab_index,
            target_layer_id,
            width: source_surface.width(),
            height: source_surface.height(),
            depth: source_surface.depth(),
            color_encoding: source_surface.color_encoding(),
            src_rgba,
            buf,
            executed: Vec::new(),
            resolved_vars: std::collections::BTreeMap::new(),
            next_step_at: now,
            started_at: now,
            origin,
        });
        // Execute step 0 immediately so the user sees immediate feedback!
        Ok(self
            .flowchart_tick_live_run()
            .unwrap_or_else(UpdateHints::all))
    }

    /// Advances an active live workflow by ONE step once the previous step's visible display beat
    /// has elapsed, immediately flushing updated pixels to the live canvas before the next step.
    pub fn flowchart_tick_live_run(&mut self) -> Option<UpdateHints> {
        let ready = self
            .flowchart_live_run
            .as_ref()
            .is_some_and(|r| Instant::now() >= r.next_step_at);
        if !ready {
            return None;
        }

        let mut run = self.flowchart_live_run.take()?;
        let total = run.order.len();
        if run.cursor < total {
            let id = run.order[run.cursor];
            let step_num = run.cursor + 1;
            let node_opt = run.graph.node(id).cloned();
            if let Some(node) = node_opt {
                self.flowchart_active_node = Some(id);
                let did_modify = crate::flowchart::FlowchartExecutor::execute_node_on_buf(
                    &run.graph,
                    &node,
                    &mut run.buf,
                    run.width as usize,
                    run.height as usize,
                    &mut run.resolved_vars,
                );
                run.executed.push(id);
                self.flowchart_completed_nodes.insert(id);

                if did_modify {
                    if let Ok(step_surf) = crate::flowchart::FlowchartExecutor::work_buf_to_surface(
                        &run.buf,
                        run.width,
                        run.height,
                        run.depth,
                        run.color_encoding,
                    ) {
                        if let Some(tab) = self.tabs.get_mut(run.tab_index) {
                            if let Some(layer) = tab.doc.layer_mut(run.target_layer_id) {
                                layer.content = LayerContent::Raster(Arc::new(step_surf));
                                tab.doc.revision += 1;
                                tab.dirty = true;
                            }
                        }
                    }
                    let msg = format!(
                        "Step {step_num}/{total}: Applied {} (live on canvas)",
                        node.title
                    );
                    match &run.origin {
                        FlowchartRunOrigin::Flowchart => {
                            self.flowchart_status = msg.clone();
                        }
                        FlowchartRunOrigin::Walkthrough => {
                            self.flowchart_status = msg.clone();
                            self.flowchart_caption = Some(msg.clone());
                        }
                        FlowchartRunOrigin::ScriptStudio { .. } => {
                            self.script_studio_console = msg.clone();
                            self.script_studio_refresh_preview();
                            self.script_studio_revision += 1;
                        }
                    }
                    self.status_message = msg;
                    run.next_step_at = Instant::now() + std::time::Duration::from_millis(450);
                } else {
                    let msg = format!("Step {step_num}/{total}: {}", node.title);
                    match &run.origin {
                        FlowchartRunOrigin::Flowchart => {
                            self.flowchart_status = msg.clone();
                        }
                        FlowchartRunOrigin::Walkthrough => {
                            self.flowchart_status = msg.clone();
                            self.flowchart_caption = Some(msg.clone());
                        }
                        FlowchartRunOrigin::ScriptStudio { .. } => {
                            self.script_studio_console = msg.clone();
                            self.script_studio_revision += 1;
                        }
                    }
                    run.next_step_at = Instant::now() + std::time::Duration::from_millis(180);
                }
            }
            run.cursor += 1;
            self.flowchart_revision += 1;
            self.flowchart_live_run = Some(run);
            return Some(UpdateHints::all());
        }

        // All steps completed: commit final surface ONCE as a single clean Cmd+Z undo entry!
        let report = crate::flowchart::FlowchartExecutor::summarize_report(
            &run.src_rgba,
            &run.buf,
            run.width as usize,
            run.height as usize,
            run.executed.clone(),
            run.resolved_vars.clone(),
        );
        if let Ok(final_surface) = crate::flowchart::FlowchartExecutor::work_buf_to_surface(
            &run.buf,
            run.width,
            run.height,
            run.depth,
            run.color_encoding,
        ) {
            if let Some(tab) = self.tabs.get_mut(run.tab_index) {
                if let Some(layer) = tab.doc.layer_mut(run.target_layer_id) {
                    layer.content = LayerContent::Raster(Arc::new(final_surface));
                }
                let label = match &run.origin {
                    FlowchartRunOrigin::ScriptStudio { .. } => {
                        format!("Flowchart Script: {}", run.graph.name)
                    }
                    _ => format!("Workflow Flowchart: {}", run.graph.name),
                };
                tab.commit_state(label);
            }
        }

        self.flowchart_active_node = None;
        self.flowchart_completed_nodes = report.executed_node_ids.iter().copied().collect();
        let elapsed_ms = run.started_at.elapsed().as_millis();
        match &run.origin {
            FlowchartRunOrigin::Flowchart => {
                self.flowchart_status = report.summary.clone();
                self.status_message = format!("Flowchart applied: {}", report.summary);
            }
            FlowchartRunOrigin::Walkthrough => {
                self.flowchart_status = report.summary.clone();
                self.flowchart_caption = Some(format!("Walkthrough complete! {}", report.summary));
                self.status_message = format!("Flowchart applied: {}", report.summary);
            }
            FlowchartRunOrigin::ScriptStudio { item_name } => {
                self.script_studio_console = format!(
                    "Executed Flowchart '{}': {} ({elapsed_ms} ms).",
                    item_name, report.summary
                );
                self.status_message = self.script_studio_console.clone();
                self.script_studio_refresh_preview();
                self.script_studio_revision += 1;
            }
        }
        self.flowchart_revision += 1;
        Some(UpdateHints::all())
    }

    pub fn run_flowchart_on_active(
        &mut self,
    ) -> Result<crate::flowchart::FlowchartExecutionReport, String> {
        self.ensure_flowchart_demo_document();
        let tab = self
            .tabs
            .get_mut(self.active_tab)
            .ok_or_else(|| "No active document open.".to_string())?;
        let layer_id = tab
            .doc
            .active_layer_id
            .or_else(|| tab.doc.layers.first().map(|l| l.id))
            .ok_or_else(|| "Active document has no layers.".to_string())?;
        let (source_surface, target_layer_id) = {
            let raster_opt = tab
                .doc
                .layer(layer_id)
                .and_then(|layer| match &layer.content {
                    LayerContent::Raster(s) => Some((**s).clone()),
                    LayerContent::PagedRaster(p) => p.to_dense().ok(),
                    _ => None,
                });
            if let Some(surf) = raster_opt {
                (surf, Some(layer_id))
            } else if let Some(comp) = tab.ensure_composite_rgba8().cloned() {
                (comp, None)
            } else {
                return Err("Open a document with visible artwork to run the flowchart.".into());
            }
        };

        let (result_surface, report) =
            crate::flowchart::FlowchartExecutor::execute(&self.flowchart, &source_surface)?;
        let label = format!("Workflow Flowchart: {}", self.flowchart.name);
        if let Some(lid) = target_layer_id {
            if let Some(layer) = tab.doc.layer_mut(lid) {
                layer.content = LayerContent::Raster(Arc::new(result_surface));
            }
        } else {
            let lid = tab
                .doc
                .add_raster_layer("Flowchart Output", result_surface, None);
            tab.doc.active_layer_id = Some(lid);
        }
        tab.commit_state(label);

        self.flowchart_completed_nodes = report.executed_node_ids.iter().copied().collect();
        self.flowchart_status = report.summary.clone();
        self.status_message = format!("Flowchart applied: {}", report.summary);
        self.flowchart_revision += 1;
        Ok(report)
    }

    // ── Unified Script & Action Runner Studio (`v1.3.0`, 100% parity with Photato) ───────────

    pub fn script_studio_sync_live_actions(&mut self) {
        let flat = self.actions_panel.flat_items();
        for (flat_idx, item) in flat.iter().enumerate() {
            let id = format!("loaded.action.{}.{}", item.set_idx, item.action_idx);
            if self.script_studio_items.iter().any(|i| i.id == id) {
                continue;
            }
            self.script_studio_items.insert(
                0,
                crate::script_studio::ScriptStudioItem {
                    id,
                    name: format!("Action: {}", item.action_name),
                    kind: crate::script_studio::ScriptStudioKind::PhotoshopAction,
                    subtitle: format!(
                        "{} · {} steps (Loaded Photoshop Action)",
                        item.set_name, item.step_count
                    ),
                    source: format!(
                        "// Loaded Photoshop Action: {}\n// Set: {} · {} steps\n// Click 'Run with GUI Settings' to execute on the active document.",
                        item.action_name, item.set_name, item.step_count
                    ),
                    file_path: None,
                    action_flat_index: Some(flat_idx),
                    is_built_in: false,
                },
            );
        }
        self.script_studio_revision += 1;
    }

    pub fn script_studio_filtered_items(&self) -> Vec<&crate::script_studio::ScriptStudioItem> {
        self.script_studio_items
            .iter()
            .filter(|i| self.script_studio_filter.matches(i.kind))
            .collect()
    }

    pub fn script_studio_selected_item(&self) -> Option<&crate::script_studio::ScriptStudioItem> {
        self.script_studio_items
            .iter()
            .find(|i| i.id == self.script_studio_selected_id)
    }

    pub fn script_studio_select_by_filtered_index(&mut self, idx: usize) {
        let target_id = self
            .script_studio_filtered_items()
            .get(idx)
            .map(|i| i.id.clone());
        if let Some(id) = target_id {
            self.script_studio_select_by_id(&id);
        }
    }

    pub fn script_studio_select_by_id(&mut self, id: &str) {
        self.script_studio_selected_id = id.to_string();
        if let Some(item) = self.script_studio_selected_item().cloned() {
            self.script_studio_params =
                crate::script_studio::ScriptParameterEngine::extract_parameters(
                    &item.source,
                    item.kind,
                );
        } else {
            self.script_studio_params.clear();
        }
        self.script_studio_refresh_preview();
        self.script_studio_revision += 1;
    }

    pub fn script_studio_set_filter(&mut self, filter: crate::script_studio::ScriptStudioFilter) {
        self.script_studio_filter = filter;
        let still_visible = self
            .script_studio_filtered_items()
            .iter()
            .any(|i| i.id == self.script_studio_selected_id);
        if !still_visible {
            if let Some(first_id) = self
                .script_studio_filtered_items()
                .first()
                .map(|i| i.id.clone())
            {
                self.script_studio_select_by_id(&first_id);
                return;
            }
        }
        self.script_studio_revision += 1;
    }

    pub fn script_studio_update_param_slider(&mut self, param_idx: usize, value: f64) {
        if let Some(p) = self.script_studio_params.get_mut(param_idx) {
            if let crate::script_studio::ScriptParamControl::Slider {
                min,
                max,
                value: ref mut v,
                ..
            } = p.control
            {
                *v = value.clamp(min, max);
            }
        }
        self.script_studio_rewrite_selected_source_and_preview();
    }

    pub fn script_studio_update_param_toggle(&mut self, param_idx: usize, value: bool) {
        if let Some(p) = self.script_studio_params.get_mut(param_idx) {
            if let crate::script_studio::ScriptParamControl::Toggle { value: ref mut b } = p.control
            {
                *b = value;
            }
        }
        self.script_studio_rewrite_selected_source_and_preview();
    }

    pub fn script_studio_update_param_choice(&mut self, param_idx: usize, selected: usize) {
        if let Some(p) = self.script_studio_params.get_mut(param_idx) {
            if let crate::script_studio::ScriptParamControl::Choice {
                ref options,
                selected: ref mut sel,
            } = p.control
            {
                if selected < options.len() {
                    *sel = selected;
                }
            }
        }
        self.script_studio_rewrite_selected_source_and_preview();
    }

    fn script_studio_rewrite_selected_source_and_preview(&mut self) {
        if let Some(item) = self
            .script_studio_items
            .iter_mut()
            .find(|i| i.id == self.script_studio_selected_id)
        {
            item.source = crate::script_studio::ScriptParameterEngine::apply_parameters(
                &self.script_studio_params,
                &item.source,
                item.kind,
            );
        }
        self.script_studio_refresh_preview();
        self.script_studio_revision += 1;
    }

    pub fn script_studio_refresh_preview(&mut self) {
        let Some(item) = self.script_studio_selected_item().cloned() else {
            self.script_studio_preview = None;
            return;
        };
        let Some(src) = self.active_surface_for_axon_preview() else {
            self.script_studio_preview = None;
            return;
        };
        let prev = match item.kind {
            crate::script_studio::ScriptStudioKind::AxonKernel => {
                crate::axon::AxonCompiler::compile(&item.source, &item.name, "Script Studio GUI")
                    .and_then(|prog| {
                        crate::axon::AxonVirtualMachine::render_preview(&prog, &src, None, 300).ok()
                    })
            }
            crate::script_studio::ScriptStudioKind::WorkflowFlow => {
                serde_json::from_str::<crate::flowchart::WorkflowFlowchartGraph>(&item.source)
                    .ok()
                    .and_then(|g| {
                        let small = Self::downscale_surface_preview(&src, 300).ok()?;
                        crate::flowchart::FlowchartExecutor::execute(&g, &small)
                            .ok()
                            .map(|(s, _)| s)
                    })
            }
            crate::script_studio::ScriptStudioKind::ExtendScript
            | crate::script_studio::ScriptStudioKind::PhotoshopAction => {
                Self::downscale_surface_preview(&src, 300).ok()
            }
        };
        self.script_studio_preview = prev;
    }

    fn downscale_surface_preview(source: &Surface, max_side: usize) -> Result<Surface, String> {
        let w = source.width() as usize;
        let h = source.height() as usize;
        if w == 0 || h == 0 {
            return Ok(source.clone());
        }
        let scale = (max_side as f64 / w.max(h).max(1) as f64).min(1.0);
        let pw = ((w as f64 * scale).round() as usize).max(16);
        let ph = ((h as f64 * scale).round() as usize).max(16);
        if pw == w && ph == h {
            return Ok(source.clone());
        }
        let src = source.to_rgba8_vec();
        let mut out = vec![0u8; pw * ph * 4];
        for y in 0..ph {
            let sy = ((y * h) / ph).min(h - 1);
            for x in 0..pw {
                let sx = ((x * w) / pw).min(w - 1);
                let si = (sy * w + sx) * 4;
                let di = (y * pw + x) * 4;
                out[di..di + 4].copy_from_slice(&src[si..si + 4]);
            }
        }
        Surface::from_rgba8(pw as u32, ph as u32, out).map_err(|e| e.to_string())
    }

    pub fn script_studio_open_file(&mut self, path: &std::path::Path) {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Script")
            .to_string();
        if ext == "atn" {
            let _ = self.actions_load_atn_file(path);
            self.script_studio_sync_live_actions();
            if let Some(first_id) = self.script_studio_items.first().map(|i| i.id.clone()) {
                self.script_studio_select_by_id(&first_id);
            }
            self.script_studio_console = format!("Loaded Photoshop Action file '{fname}'.");
            self.script_studio_revision += 1;
            return;
        }
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let kind = if ext == "axon" {
                    crate::script_studio::ScriptStudioKind::AxonKernel
                } else if ext == "json" || fname.ends_with(".flow.json") {
                    crate::script_studio::ScriptStudioKind::WorkflowFlow
                } else {
                    crate::script_studio::ScriptStudioKind::ExtendScript
                };
                let id = format!("file.{}", path.display());
                self.script_studio_items.retain(|i| i.id != id);
                self.script_studio_items.insert(
                    0,
                    crate::script_studio::ScriptStudioItem {
                        id: id.clone(),
                        name: fname.clone(),
                        kind,
                        subtitle: path.display().to_string(),
                        source: text,
                        file_path: Some(path.display().to_string()),
                        action_flat_index: None,
                        is_built_in: false,
                    },
                );
                self.script_studio_select_by_id(&id);
                self.script_studio_console = format!(
                    "Opened '{fname}' ({} GUI parameters detected).",
                    self.script_studio_params.len()
                );
                self.script_studio_revision += 1;
            }
            Err(e) => {
                self.script_studio_console = format!("Could not read '{fname}': {e}");
                self.script_studio_revision += 1;
            }
        }
    }

    pub fn script_studio_run_selected(&mut self) -> UpdateHints {
        let Some(item) = self.script_studio_selected_item().cloned() else {
            return UpdateHints::default();
        };
        self.ensure_flowchart_demo_document();
        let t0 = Instant::now();
        let final_source = crate::script_studio::ScriptParameterEngine::apply_parameters(
            &self.script_studio_params,
            &item.source,
            item.kind,
        );
        if let Some(slot) = self
            .script_studio_items
            .iter_mut()
            .find(|i| i.id == item.id)
        {
            slot.source = final_source.clone();
        }

        match item.kind {
            crate::script_studio::ScriptStudioKind::PhotoshopAction => {
                if let Some(flat_idx) = item.action_flat_index {
                    self.actions_panel.selected_flat_idx = flat_idx;
                    let hints = self.actions_play_selected();
                    let ms = t0.elapsed().as_millis();
                    self.script_studio_console = format!(
                        "Played Photoshop Action '{}' in {ms} ms ({}).",
                        item.name, self.status_message
                    );
                    self.script_studio_refresh_preview();
                    self.script_studio_revision += 1;
                    return hints;
                }
                let hints = self.run_extendscript_source(&final_source);
                let ms = t0.elapsed().as_millis();
                self.script_studio_console = format!(
                    "Executed Interactive Action '{}' with {} GUI controls in {ms} ms.",
                    item.name,
                    self.script_studio_params.len()
                );
                self.script_studio_refresh_preview();
                self.script_studio_revision += 1;
                hints
            }
            crate::script_studio::ScriptStudioKind::ExtendScript => {
                let p = item.file_path.as_ref().map(std::path::PathBuf::from);
                let hints = self.run_extendscript_source_with_path(&final_source, p);
                let ms = t0.elapsed().as_millis();
                self.script_studio_console = format!(
                    "Executed ExtendScript '{}' with {} GUI controls in {ms} ms ({}).",
                    item.name,
                    self.script_studio_params.len(),
                    self.status_message
                );
                self.script_studio_refresh_preview();
                self.script_studio_revision += 1;
                hints
            }
            crate::script_studio::ScriptStudioKind::AxonKernel => {
                if let Some(prog) = crate::axon::AxonCompiler::compile(
                    &final_source,
                    &item.name,
                    "Script Studio GUI",
                ) {
                    if let Some(src) = self.active_surface_for_axon_preview() {
                        match crate::axon::AxonVirtualMachine::execute(&prog, &src, None) {
                            Ok(res) => {
                                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                    let lid = tab
                                        .doc
                                        .active_layer_id
                                        .or_else(|| tab.doc.layers.first().map(|l| l.id));
                                    if let Some(id) = lid {
                                        if let Some(layer) = tab.doc.layer_mut(id) {
                                            layer.content = LayerContent::Raster(Arc::new(res));
                                        }
                                    }
                                    tab.commit_state(format!(
                                        "Axon Script: {}",
                                        prog.algorithm_name
                                    ));
                                }
                                let ms = t0.elapsed().as_millis();
                                self.script_studio_console = format!(
                                    "Executed compiled Axon '{}' ({} ops, 0 AI calls) in {ms} ms.",
                                    prog.algorithm_name,
                                    prog.ops.len()
                                );
                                self.status_message = self.script_studio_console.clone();
                            }
                            Err(e) => {
                                self.script_studio_console = format!("Axon error: {e}");
                            }
                        }
                    }
                } else {
                    self.script_studio_console =
                        "Axon syntax error: could not compile kernel ops.".into();
                }
                self.script_studio_refresh_preview();
                self.script_studio_revision += 1;
                UpdateHints::all()
            }
            crate::script_studio::ScriptStudioKind::WorkflowFlow => {
                match serde_json::from_str::<crate::flowchart::WorkflowFlowchartGraph>(
                    &final_source,
                ) {
                    Ok(g) => {
                        let origin = FlowchartRunOrigin::ScriptStudio {
                            item_name: g.name.clone(),
                        };
                        match self.start_flowchart_live_run(g, origin) {
                            Ok(hints) => return hints,
                            Err(e) => {
                                self.script_studio_console = format!("Flowchart error: {e}");
                            }
                        }
                    }
                    Err(e) => {
                        self.script_studio_console = format!("Flowchart JSON error: {e}");
                    }
                }
                self.script_studio_refresh_preview();
                self.script_studio_revision += 1;
                UpdateHints::all()
            }
        }
    }
}
