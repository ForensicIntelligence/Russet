//! Desktop application state matching Photato Build 1089 / Photoshop 2026 workspace parity:
//! - All 22 Photoshop tool groups (with right-click flyout sub-tools & single/double-column rail)
//! - Tabbed right-dock panels (Color/Swatches/Histogram/Navigator, Properties/Adjustments/Helper,
//!   Layers/Channels/History/Actions)
//! - Exact StudioTheme measured from Photoshop 2026
//! - Full dialog state for all calibrated Adjustments, Filters, Distortions, Layer Styles,
//!   Color Profiles, Guides, Selection Modify, AI Studio, Local API Server, and About/Splash.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

static NEXT_TAB_UID: AtomicU64 = AtomicU64::new(1);

/// Pending close or quit confirmation when unsaved (`dirty`) documents exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingCloseAction {
    CloseTab(usize),
    CloseOthers(usize),
    CloseAll,
    Quit,
}

use eframe::egui;
use russet_ai::{CloudImageProvider, EditPlan};
use russet_api::CommandRequest;
use russet_core::{
    BlendMode, ColorEncoding, ColorMode, Document, HistoryStack, LayerContent, LayerId,
    LayerKnockout, PixelDepth, Surface,
};
use russet_imaging::{
    composite_document, PolarMode, ResamplingMethod, RippleSize, SphereMode, StrokePosition,
    ZigZagStyle,
};

/// Exact Photoshop 2026 neutral dark chrome measured in Photato's `WorkspaceView.swift`.
pub struct StudioTheme;

impl StudioTheme {
    pub const CHROME: egui::Color32 = egui::Color32::from_rgb(82, 82, 82);
    pub const PANEL: egui::Color32 = egui::Color32::from_rgb(74, 74, 74);
    pub const TAB: egui::Color32 = egui::Color32::from_rgb(62, 62, 62);
    pub const FIELD: egui::Color32 = egui::Color32::from_rgb(64, 64, 64);
    pub const SELECTED: egui::Color32 = egui::Color32::from_rgb(102, 102, 102);
    pub const CANVAS_BG: egui::Color32 = egui::Color32::from_rgb(40, 40, 40);
    pub const LINE: egui::Color32 = egui::Color32::from_rgb(38, 38, 38);
    pub const ACCENT: egui::Color32 = egui::Color32::from_rgb(76, 153, 240);
}

/// Complete Photoshop 2026 / Photato Build 1089 tool enum across all 22 tool groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActiveTool {
    // 1. Move / Artboard
    Move,
    Artboard,
    // 2. Marquee
    Marquee,
    EllipticalMarquee,
    RowMarquee,
    ColumnMarquee,
    // 3. Lasso
    Lasso,
    PolygonLasso,
    MagneticLasso,
    // 4. Smart Selection / Wand
    ObjectSelection,
    QuickSelection,
    MagicWand,
    // 5. Crop / Slice
    Crop,
    PerspectiveCrop,
    Slice,
    SliceSelect,
    // 6. Frame
    Frame,
    // 7. Eyedropper / Measurement
    Eyedropper,
    ColorSampler,
    Ruler,
    Note,
    Count,
    // 8. Healing / Retouch
    SpotHealing,
    Remove,
    HealingBrush,
    Patch,
    ContentAwareMove,
    RedEye,
    // 9. Painting
    Brush,
    Pencil,
    ColorReplacement,
    MixerBrush,
    // 10. Clone / Pattern Stamp
    CloneStamp,
    PatternStamp,
    // 11. History Brush
    HistoryBrush,
    ArtHistoryBrush,
    // 12. Erasers
    Eraser,
    BackgroundEraser,
    MagicEraser,
    // 13. Gradient / Fill
    Gradient,
    PaintBucket,
    // 14. Focus
    BlurBrush,
    SharpenBrush,
    SmudgeBrush,
    // 15. Toning
    Dodge,
    Burn,
    Sponge,
    // 16. Pen
    Pen,
    FreeformPen,
    CurvaturePen,
    // 17. Type
    HorizontalType,
    VerticalType,
    TypeMask,
    // 18. Path Selection
    PathSelection,
    DirectSelection,
    // 19. Shapes
    Rectangle,
    Ellipse,
    Triangle,
    Polygon,
    Star,
    Line,
    CustomShape,
    // 20. Navigation
    Hand,
    RotateView,
    // 21. Zoom
    Zoom,
}

impl ActiveTool {
    pub fn title(self) -> &'static str {
        match self {
            Self::Move => "Move Tool",
            Self::Artboard => "Artboard Tool",
            Self::Marquee => "Rectangular Marquee Tool",
            Self::EllipticalMarquee => "Elliptical Marquee Tool",
            Self::RowMarquee => "Single Row Marquee Tool",
            Self::ColumnMarquee => "Single Column Marquee Tool",
            Self::Lasso => "Lasso Tool",
            Self::PolygonLasso => "Polygonal Lasso Tool",
            Self::MagneticLasso => "Magnetic Lasso Tool",
            Self::ObjectSelection => "Object Selection Tool",
            Self::QuickSelection => "Quick Selection Tool",
            Self::MagicWand => "Magic Wand Tool",
            Self::Crop => "Crop Tool",
            Self::PerspectiveCrop => "Perspective Crop Tool",
            Self::Slice => "Slice Tool",
            Self::SliceSelect => "Slice Select Tool",
            Self::Frame => "Frame Tool",
            Self::Eyedropper => "Eyedropper Tool",
            Self::ColorSampler => "Color Sampler Tool",
            Self::Ruler => "Ruler Tool",
            Self::Note => "Note Tool",
            Self::Count => "Count Tool",
            Self::SpotHealing => "Spot Healing Brush Tool",
            Self::Remove => "Remove Tool",
            Self::HealingBrush => "Healing Brush Tool",
            Self::Patch => "Patch Tool",
            Self::ContentAwareMove => "Content-Aware Move Tool",
            Self::RedEye => "Red Eye Tool",
            Self::Brush => "Brush Tool",
            Self::Pencil => "Pencil Tool",
            Self::ColorReplacement => "Color Replacement Tool",
            Self::MixerBrush => "Mixer Brush Tool",
            Self::CloneStamp => "Clone Stamp Tool",
            Self::PatternStamp => "Pattern Stamp Tool",
            Self::HistoryBrush => "History Brush Tool",
            Self::ArtHistoryBrush => "Art History Brush Tool",
            Self::Eraser => "Eraser Tool",
            Self::BackgroundEraser => "Background Eraser Tool",
            Self::MagicEraser => "Magic Eraser Tool",
            Self::Gradient => "Gradient Tool",
            Self::PaintBucket => "Paint Bucket Tool",
            Self::BlurBrush => "Blur Tool",
            Self::SharpenBrush => "Sharpen Tool",
            Self::SmudgeBrush => "Smudge Tool",
            Self::Dodge => "Dodge Tool",
            Self::Burn => "Burn Tool",
            Self::Sponge => "Sponge Tool",
            Self::Pen => "Pen Tool",
            Self::FreeformPen => "Freeform Pen Tool",
            Self::CurvaturePen => "Curvature Pen Tool",
            Self::HorizontalType => "Horizontal Type Tool",
            Self::VerticalType => "Vertical Type Tool",
            Self::TypeMask => "Type Mask Tool",
            Self::PathSelection => "Path Selection Tool",
            Self::DirectSelection => "Direct Selection Tool",
            Self::Rectangle => "Rectangle Tool",
            Self::Ellipse => "Ellipse Tool",
            Self::Triangle => "Triangle Tool",
            Self::Polygon => "Polygon Tool",
            Self::Star => "Star Tool",
            Self::Line => "Line Tool",
            Self::CustomShape => "Custom Shape Tool",
            Self::Hand => "Hand Tool",
            Self::RotateView => "Rotate View Tool",
            Self::Zoom => "Zoom Tool",
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            Self::Move | Self::Artboard => "V",
            Self::Marquee | Self::EllipticalMarquee => "M",
            Self::Lasso | Self::PolygonLasso | Self::MagneticLasso => "L",
            Self::ObjectSelection | Self::QuickSelection | Self::MagicWand => "W",
            Self::Crop | Self::PerspectiveCrop | Self::Slice | Self::SliceSelect => "C",
            Self::Frame => "K",
            Self::Eyedropper | Self::ColorSampler | Self::Ruler | Self::Note | Self::Count => "I",
            Self::SpotHealing
            | Self::Remove
            | Self::HealingBrush
            | Self::Patch
            | Self::ContentAwareMove
            | Self::RedEye => "J",
            Self::Brush | Self::Pencil | Self::ColorReplacement | Self::MixerBrush => "B",
            Self::CloneStamp | Self::PatternStamp => "S",
            Self::HistoryBrush | Self::ArtHistoryBrush => "Y",
            Self::Eraser | Self::BackgroundEraser | Self::MagicEraser => "E",
            Self::Gradient | Self::PaintBucket => "G",
            Self::Dodge | Self::Burn | Self::Sponge => "O",
            Self::Pen | Self::FreeformPen | Self::CurvaturePen => "P",
            Self::HorizontalType | Self::VerticalType | Self::TypeMask => "T",
            Self::PathSelection | Self::DirectSelection => "A",
            Self::Rectangle
            | Self::Ellipse
            | Self::Triangle
            | Self::Polygon
            | Self::Star
            | Self::Line
            | Self::CustomShape => "U",
            Self::Hand => "H",
            Self::RotateView => "R",
            Self::Zoom => "Z",
            _ => "",
        }
    }

    /// All 21 Photoshop tool groups in canonical Photoshop 2026 / Photato order.
    pub const GROUPS: &'static [&'static [ActiveTool]] = &[
        &[Self::Move, Self::Artboard],
        &[
            Self::Marquee,
            Self::EllipticalMarquee,
            Self::RowMarquee,
            Self::ColumnMarquee,
        ],
        &[Self::Lasso, Self::PolygonLasso, Self::MagneticLasso],
        &[Self::ObjectSelection, Self::QuickSelection, Self::MagicWand],
        &[
            Self::Crop,
            Self::PerspectiveCrop,
            Self::Slice,
            Self::SliceSelect,
        ],
        &[Self::Frame],
        &[
            Self::Eyedropper,
            Self::ColorSampler,
            Self::Ruler,
            Self::Note,
            Self::Count,
        ],
        &[
            Self::SpotHealing,
            Self::Remove,
            Self::HealingBrush,
            Self::Patch,
            Self::ContentAwareMove,
            Self::RedEye,
        ],
        &[
            Self::Brush,
            Self::Pencil,
            Self::ColorReplacement,
            Self::MixerBrush,
        ],
        &[Self::CloneStamp, Self::PatternStamp],
        &[Self::HistoryBrush, Self::ArtHistoryBrush],
        &[Self::Eraser, Self::BackgroundEraser, Self::MagicEraser],
        &[Self::Gradient, Self::PaintBucket],
        &[Self::BlurBrush, Self::SharpenBrush, Self::SmudgeBrush],
        &[Self::Dodge, Self::Burn, Self::Sponge],
        &[Self::Pen, Self::FreeformPen, Self::CurvaturePen],
        &[Self::HorizontalType, Self::VerticalType, Self::TypeMask],
        &[Self::PathSelection, Self::DirectSelection],
        &[
            Self::Rectangle,
            Self::Ellipse,
            Self::Triangle,
            Self::Polygon,
            Self::Star,
            Self::Line,
            Self::CustomShape,
        ],
        &[Self::Hand, Self::RotateView],
        &[Self::Zoom],
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopDockTab {
    Color,
    Swatches,
    Gradients,
    Patterns,
    Histogram,
    Navigator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MidDockTab {
    Properties,
    Adjustments,
    Libraries,
    Helper,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotDockTab {
    Layers,
    Channels,
    Paths,
    History,
    Actions,
}

/// Optional collapsed secondary panel drawer toggled from the Photato icon strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondaryDrawer {
    BrushSettings,
    Info,
    Character,
    LayerComps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelViewMode {
    Rgb,
    Red,
    Green,
    Blue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerFilterKind {
    All,
    Pixel,
    Adjustment,
    Fill,
    Group,
}

#[derive(Debug, Clone)]
pub struct VectorPath {
    pub name: String,
    pub points: Vec<(f32, f32)>,
    pub closed: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct LayerCompEntry {
    pub name: String,
    pub visibility: Vec<(LayerId, bool)>,
    pub offsets: Vec<(LayerId, i32, i32)>,
}

/// Live re-editable Type layer parameters (re-rendered via `fontdue` on edit).
#[derive(Debug, Clone)]
pub struct LiveTextMeta {
    pub text: String,
    pub font_family: String,
    pub size_pt: f32,
    pub align: TextAlign,
    pub color: [u8; 3],
    pub x: i32,
    pub y: i32,
}

/// Frame Animation Timeline entry (layer visibility snapshot + delay in milliseconds).
#[derive(Debug, Clone)]
pub struct AnimFrame {
    pub name: String,
    pub delay_ms: u32,
    pub visibility: Vec<(LayerId, bool)>,
}

/// Workspace panel & overlay visibility toggles (matching Photato's `View > Show` & `Window`).
#[derive(Debug, Clone)]
pub struct WorkspaceVisibility {
    pub show_global_menu: bool,
    pub show_in_app_menu: bool,
    pub show_options_bar: bool,
    pub show_tools_rail: bool,
    pub double_tool_columns: bool,
    pub show_right_dock: bool,
    pub show_contextual_bar: bool,
    pub show_timeline: bool,
    pub show_rulers: bool,
    pub show_guides: bool,
    pub lock_guides: bool,
    pub show_grid: bool,
    pub show_selection_edges: bool,
    pub view_flip_horizontal: bool,
    pub quick_mask_mode: bool,
    pub top_tab: TopDockTab,
    pub mid_tab: MidDockTab,
    pub bot_tab: BotDockTab,
    pub secondary_drawer: Option<SecondaryDrawer>,
    pub adj_non_destructive: bool,
    pub layer_filter_kind: LayerFilterKind,
    pub layer_search: String,
}

impl Default for WorkspaceVisibility {
    fn default() -> Self {
        let native_global = cfg!(any(target_os = "macos", target_os = "windows"));
        Self {
            show_global_menu: native_global,
            show_in_app_menu: !native_global,
            show_options_bar: true,
            show_tools_rail: true,
            double_tool_columns: false,
            show_right_dock: true,
            show_contextual_bar: true,
            show_timeline: false,
            show_rulers: false,
            show_guides: true,
            lock_guides: false,
            show_grid: false,
            show_selection_edges: true,
            view_flip_horizontal: false,
            quick_mask_mode: false,
            top_tab: TopDockTab::Color,
            mid_tab: MidDockTab::Properties,
            bot_tab: BotDockTab::Layers,
            secondary_drawer: None,
            adj_non_destructive: true,
            layer_filter_kind: LayerFilterKind::All,
            layer_search: String::new(),
        }
    }
}

impl WorkspaceVisibility {
    /// Toggles the top OS / Global menu bar.
    /// Strict invariant: at least one menu bar (`Global` or `In-App`) MUST remain active.
    pub fn set_global_menu(&mut self, enabled: bool) -> bool {
        if !enabled && !self.show_in_app_menu {
            return false;
        }
        self.show_global_menu = enabled;
        true
    }

    /// Toggles the in-application menu bar.
    /// Strict invariant: at least one menu bar (`Global` or `In-App`) MUST remain active.
    pub fn set_in_app_menu(&mut self, enabled: bool) -> bool {
        if !enabled && !self.show_global_menu {
            return false;
        }
        self.show_in_app_menu = enabled;
        true
    }

    /// Guarantees the invariant (`show_global_menu || show_in_app_menu`) after deserializing prefs or flags.
    pub fn enforce_menu_invariant(&mut self) {
        if !self.show_global_menu && !self.show_in_app_menu {
            if cfg!(any(target_os = "macos", target_os = "windows")) {
                self.show_global_menu = true;
            } else {
                self.show_in_app_menu = true;
            }
        }
    }
}

/// Persisted menu bar preferences across launches (cross-platform: macOS / Windows / Linux).
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct MenuBarPrefs {
    pub show_global_menu: bool,
    pub show_in_app_menu: bool,
}

impl MenuBarPrefs {
    fn prefs_path() -> Option<PathBuf> {
        #[cfg(target_os = "macos")]
        {
            std::env::var_os("HOME").map(|h| {
                PathBuf::from(h)
                    .join("Library")
                    .join("Application Support")
                    .join("Russet")
                    .join("ui_prefs.json")
            })
        }
        #[cfg(target_os = "windows")]
        {
            std::env::var_os("APPDATA")
                .map(|a| PathBuf::from(a).join("Russet").join("ui_prefs.json"))
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
                .map(|b| b.join("russet").join("ui_prefs.json"))
        }
    }

    pub fn load() -> Option<Self> {
        let p = Self::prefs_path()?;
        let data = std::fs::read_to_string(p).ok()?;
        let mut prefs: Self = serde_json::from_str(&data).ok()?;
        if !prefs.show_global_menu && !prefs.show_in_app_menu {
            if cfg!(any(target_os = "macos", target_os = "windows")) {
                prefs.show_global_menu = true;
            } else {
                prefs.show_in_app_menu = true;
            }
        }
        Some(prefs)
    }

    pub fn save(self) {
        if let Some(p) = Self::prefs_path() {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(json) = serde_json::to_string_pretty(&self) {
                let _ = std::fs::write(p, json);
            }
        }
    }
}

/// Downsamples a `Surface` into a `tw × th` RGBA8 thumbnail over Photoshop checkerboard.
fn render_checker_thumb(
    surf: &Surface,
    tw: usize,
    th: usize,
    channel_only: Option<usize>,
) -> egui::ColorImage {
    let s8 = if surf.depth() == PixelDepth::U8 {
        surf.clone()
    } else {
        surf.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let (sw, sh) = (s8.width().max(1), s8.height().max(1));
    let mut out = vec![0u8; tw * th * 4];
    for y in 0..th {
        let sy = ((y as u64 * sh as u64) / th as u64).min(sh as u64 - 1) as u32;
        for x in 0..tw {
            let sx = ((x as u64 * sw as u64) / tw as u64).min(sw as u64 - 1) as u32;
            let px = s8.get_pixel(sx, sy);
            let chk = if ((x / 4) + (y / 4)) % 2 == 0 {
                205u8
            } else {
                155u8
            };
            let (r, g, b, a) = match channel_only {
                Some(ch) => (px[ch], px[ch], px[ch], 255u8),
                None => (px[0], px[1], px[2], px[3]),
            };
            let af = a as f32 / 255.0;
            let inv = 1.0 - af;
            let i = (y * tw + x) * 4;
            out[i] = (r as f32 * af + chk as f32 * inv).round() as u8;
            out[i + 1] = (g as f32 * af + chk as f32 * inv).round() as u8;
            out[i + 2] = (b as f32 * af + chk as f32 * inv).round() as u8;
            out[i + 3] = 255;
        }
    }
    egui::ColorImage::from_rgba_unmultiplied([tw, th], &out)
}

/// One open document tab in the Russet desktop workspace.
pub struct DesktopDoc {
    pub doc: Document,
    pub history: HistoryStack,
    pub file_path: Option<PathBuf>,
    pub zoom: f32,
    pub pan: egui::Vec2,
    pub view_rotation_rad: f32,
    pub dirty: bool,
    pub texture: Option<egui::TextureHandle>,
    pub texture_revision: u64,
    pub texture_channel_view: ChannelViewMode,
    pub channel_view: ChannelViewMode,
    pub editing_mask: bool,
    pub histogram: ([u32; 256], [u32; 256], [u32; 256]),
    pub last_composite: Option<Surface>,
    pub last_selection: Option<russet_core::SelectionMask>,
    pub crop_rect: Option<[u32; 4]>,
    pub layer_thumbs: HashMap<LayerId, egui::TextureHandle>,
    pub mask_thumbs: HashMap<LayerId, egui::TextureHandle>,
    pub channel_thumbs: Option<[egui::TextureHandle; 4]>,
    pub thumbs_revision: u64,
    pub paths: Vec<VectorPath>,
    pub active_path: Option<usize>,
    #[allow(dead_code)]
    pub layer_comps: Vec<LayerCompEntry>,
    pub selection_contour_ptr: usize,
    pub selection_contour: Vec<((f32, f32), (f32, f32))>,
    pub slices: Vec<[u32; 4]>,
    pub count_markers: Vec<(f32, f32)>,
    pub frame_rect: Option<([u32; 4], bool)>,
    pub text_layers: HashMap<LayerId, LiveTextMeta>,
    pub anim_frames: Vec<AnimFrame>,
    pub anim_current: usize,
    pub anim_playing: bool,
    pub anim_last_tick: f64,
    pub smart_object_parent: Option<(usize, LayerId)>,
    /// Multi-layer selection (supports Shift-click contiguous range & Cmd/Ctrl-click toggle).
    pub selected_layer_ids: HashSet<LayerId>,
    /// Anchor layer for Shift-click range selection.
    pub selection_anchor_layer_id: Option<LayerId>,
    /// Inline in-place layer rename state: `(layer_id, draft_text, needs_focus)`.
    pub inline_rename_layer: Option<(LayerId, String, bool)>,
    /// Unique stable identifier for floating native OS windows (`egui::ViewportId`).
    pub tab_uid: u64,
    /// Whether this document tab is currently floated in its own OS window.
    pub floating: bool,
    /// Most recent canvas area size when floated in its own OS window (for `Cmd+0` Fit).
    pub last_float_viewport_size: Option<egui::Vec2>,
    /// Last `WindowLevel` sent to this floating OS viewport (avoids redundant OS commands).
    pub last_window_level: Option<egui::WindowLevel>,
}

/// Interactive Free Transform (`⌘T`) state for scaling, rotating, and translating the active layer.
#[derive(Debug, Clone)]
pub struct FreeTransformState {
    pub layer_id: LayerId,
    pub orig_surface: Surface,
    pub orig_offset_x: i32,
    pub orig_offset_y: i32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub angle_deg: f32,
    pub dx: f32,
    pub dy: f32,
}

impl DesktopDoc {
    pub fn new(doc: Document, file_path: Option<PathBuf>) -> Self {
        let initial_selected: HashSet<LayerId> = doc.active_layer_id.into_iter().collect();
        let initial_anchor = doc.active_layer_id;
        let history = HistoryStack::new("Open / New Document", doc.clone());
        let tab_uid = NEXT_TAB_UID.fetch_add(1, Ordering::Relaxed);
        Self {
            doc,
            history,
            file_path,
            zoom: 1.0,
            pan: egui::Vec2::ZERO,
            view_rotation_rad: 0.0,
            dirty: false,
            texture: None,
            texture_revision: 0,
            texture_channel_view: ChannelViewMode::Rgb,
            channel_view: ChannelViewMode::Rgb,
            editing_mask: false,
            histogram: ([0; 256], [0; 256], [0; 256]),
            last_composite: None,
            last_selection: None,
            crop_rect: None,
            layer_thumbs: HashMap::new(),
            mask_thumbs: HashMap::new(),
            channel_thumbs: None,
            thumbs_revision: u64::MAX,
            paths: Vec::new(),
            active_path: None,
            layer_comps: Vec::new(),
            selection_contour_ptr: 0,
            selection_contour: Vec::new(),
            slices: Vec::new(),
            count_markers: Vec::new(),
            frame_rect: None,
            text_layers: HashMap::new(),
            anim_frames: Vec::new(),
            anim_current: 0,
            anim_playing: false,
            anim_last_tick: 0.0,
            smart_object_parent: None,
            selected_layer_ids: initial_selected,
            selection_anchor_layer_id: initial_anchor,
            inline_rename_layer: None,
            tab_uid,
            floating: false,
            last_float_viewport_size: None,
            last_window_level: None,
        }
    }

    /// Returns all currently selected layer IDs (falling back to `active_layer_id` if empty).
    pub fn effective_selected_layer_ids(&self) -> Vec<LayerId> {
        let valid: Vec<LayerId> = self
            .doc
            .layers
            .iter()
            .filter(|l| self.selected_layer_ids.contains(&l.id))
            .map(|l| l.id)
            .collect();
        if !valid.is_empty() {
            valid
        } else {
            self.doc.active_layer_id.into_iter().collect()
        }
    }

    /// Deletes all layers in `targets` (preserving at least one blank `Layer 0` if all are removed)
    /// and records a single Undo history step. Returns the number of layers deleted.
    pub fn delete_layers_set(&mut self, targets: &HashSet<LayerId>) -> usize {
        if targets.is_empty() {
            return 0;
        }
        let before = self.doc.layers.len();
        self.doc.layers.retain(|l| !targets.contains(&l.id));
        let deleted = before.saturating_sub(self.doc.layers.len());
        if deleted == 0 {
            return 0;
        }
        if self.doc.layers.is_empty() {
            let empty = Surface::new_with_depth(
                self.doc.width,
                self.doc.height,
                self.doc.depth,
                self.doc.color_encoding,
            );
            let nid = self.doc.add_raster_layer("Layer 0", empty, None);
            self.select_single_layer(nid, false);
        } else if let Some(last_id) = self.doc.layers.last().map(|l| l.id) {
            self.select_single_layer(last_id, false);
        }
        self.commit_state(if deleted > 1 {
            "Delete Layers"
        } else {
            "Delete Layer"
        });
        deleted
    }

    /// Duplicates every layer in `targets` (in stack order), selects the duplicates,
    /// and records a single Undo history step. Returns the newly created layer IDs.
    pub fn duplicate_layers_list(&mut self, targets: &[LayerId]) -> Vec<LayerId> {
        let mut new_ids = Vec::new();
        for &tid in targets {
            if let Some(pos) = self.doc.layers.iter().position(|l| l.id == tid) {
                let mut copy = self.doc.layers[pos].clone();
                copy.id = self.doc.alloc_layer_id();
                copy.name = format!("{} copy", copy.name);
                copy.is_background = false;
                let nid = copy.id;
                self.doc.layers.insert(pos + 1, copy);
                new_ids.push(nid);
            }
        }
        if let Some(&last_id) = new_ids.last() {
            self.selected_layer_ids = new_ids.iter().copied().collect();
            self.doc.active_layer_id = Some(last_id);
            self.selection_anchor_layer_id = Some(last_id);
            self.commit_state(if new_ids.len() > 1 {
                "Duplicate Layers"
            } else {
                "Duplicate Layer"
            });
        }
        new_ids
    }

    /// Reorders `source` layer directly above (`place_above = true`) or below (`place_above = false`)
    /// `target` layer in `doc.layers` (where higher indices render on top) and commits Undo.
    pub fn reorder_layer_relative(
        &mut self,
        source: LayerId,
        target: LayerId,
        place_above: bool,
    ) -> bool {
        if source == target {
            return false;
        }
        let Some(src_idx) = self.doc.layers.iter().position(|l| l.id == source) else {
            return false;
        };
        if !self.doc.layers.iter().any(|l| l.id == target) {
            return false;
        }
        let moving = self.doc.layers.remove(src_idx);
        let Some(tgt_idx) = self.doc.layers.iter().position(|l| l.id == target) else {
            self.doc.layers.insert(src_idx, moving);
            return false;
        };
        let insert_idx = if place_above { tgt_idx + 1 } else { tgt_idx };
        if insert_idx == src_idx {
            self.doc.layers.insert(src_idx, moving);
            return false;
        }
        self.doc.layers.insert(insert_idx, moving);
        self.commit_state("Reorder Layer");
        true
    }

    /// Single-selects a layer (updating `active_layer_id`, `selected_layer_ids`, and anchor).
    pub fn select_single_layer(&mut self, id: LayerId, edit_mask: bool) {
        self.doc.active_layer_id = Some(id);
        self.selected_layer_ids.clear();
        self.selected_layer_ids.insert(id);
        self.selection_anchor_layer_id = Some(id);
        self.editing_mask = edit_mask;
    }

    /// Shift-click contiguous range selection along the provided displayed layer order.
    pub fn select_layer_range(&mut self, target: LayerId, displayed_order: &[LayerId]) {
        let anchor = self
            .selection_anchor_layer_id
            .or(self.doc.active_layer_id)
            .unwrap_or(target);
        if let (Some(a_idx), Some(t_idx)) = (
            displayed_order.iter().position(|&id| id == anchor),
            displayed_order.iter().position(|&id| id == target),
        ) {
            let (lo, hi) = if a_idx <= t_idx {
                (a_idx, t_idx)
            } else {
                (t_idx, a_idx)
            };
            self.selected_layer_ids.clear();
            for &id in &displayed_order[lo..=hi] {
                self.selected_layer_ids.insert(id);
            }
            self.doc.active_layer_id = Some(target);
            self.editing_mask = false;
        } else {
            self.select_single_layer(target, false);
        }
    }

    /// Cmd/Ctrl-click toggles an individual layer inside the multi-selection.
    pub fn toggle_layer_in_selection(&mut self, target: LayerId) {
        if self.selected_layer_ids.is_empty() {
            if let Some(aid) = self.doc.active_layer_id {
                self.selected_layer_ids.insert(aid);
            }
        }
        if self.selected_layer_ids.contains(&target) {
            if self.selected_layer_ids.len() > 1 {
                self.selected_layer_ids.remove(&target);
                if self.doc.active_layer_id == Some(target) {
                    self.doc.active_layer_id = self
                        .doc
                        .layers
                        .iter()
                        .rev()
                        .find(|l| self.selected_layer_ids.contains(&l.id))
                        .map(|l| l.id);
                }
            }
        } else {
            self.selected_layer_ids.insert(target);
            self.doc.active_layer_id = Some(target);
            self.selection_anchor_layer_id = Some(target);
        }
        self.editing_mask = false;
    }

    /// Rebuilds the cached boundary segments for arbitrary-shape marching ants when selection changes.
    pub fn ensure_selection_contour(&mut self) {
        let ptr = self
            .doc
            .selection
            .as_ref()
            .map(|a| std::sync::Arc::as_ptr(a) as usize)
            .unwrap_or(0);
        if ptr == self.selection_contour_ptr {
            return;
        }
        self.selection_contour_ptr = ptr;
        self.selection_contour.clear();
        let Some(sel) = &self.doc.selection else {
            return;
        };
        let (w, h) = (sel.width as usize, sel.height as usize);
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
                        self.selection_contour.push(((xf, yf), (xf + sf, yf)));
                    }
                    if y + step >= h || !at(x, y + step) {
                        self.selection_contour
                            .push(((xf, yf + sf), (xf + sf, yf + sf)));
                    }
                    if x < step || !at(x - step, y) {
                        self.selection_contour.push(((xf, yf), (xf, yf + sf)));
                    }
                    if x + step >= w || !at(x + step, y) {
                        self.selection_contour
                            .push(((xf + sf, yf), (xf + sf, yf + sf)));
                    }
                }
                x += step;
            }
            y += step;
        }
    }

    pub fn commit_state(&mut self, label: impl Into<String>) {
        self.doc.revision += 1;
        self.dirty = true;
        self.history.push(label, self.doc.clone());
    }

    /// Re-composites and uploads the GPU display texture only when `doc.revision` or `channel_view` changed.
    pub fn ensure_texture(&mut self, ctx: &egui::Context) -> Option<&egui::TextureHandle> {
        if self.texture.is_some()
            && self.texture_revision == self.doc.revision
            && self.texture_channel_view == self.channel_view
        {
            return self.texture.as_ref();
        }
        let comp = composite_document(&self.doc).ok()?;
        let s8 = if comp.depth() == PixelDepth::U8 {
            comp
        } else {
            comp.converted(PixelDepth::U8, ColorEncoding::SRgb)
        };

        let (mut hr, mut hg, mut hb) = ([0u32; 256], [0u32; 256], [0u32; 256]);
        let px = s8.bytes();
        let stride = ((s8.pixel_count() / 65_536).max(1)) * 4;
        let mut i = 0;
        while i + 3 < px.len() {
            if px[i + 3] > 0 {
                hr[px[i] as usize] += 1;
                hg[px[i + 1] as usize] += 1;
                hb[px[i + 2] as usize] += 1;
            }
            i += stride;
        }
        self.histogram = (hr, hg, hb);

        let w_usize = s8.width() as usize;
        let h_usize = s8.height() as usize;
        let src_bytes = s8.bytes();
        let has_transparency = src_bytes.chunks_exact(4).any(|p| p[3] < 255);

        let display_bytes: std::borrow::Cow<'_, [u8]> =
            if self.channel_view == ChannelViewMode::Rgb && !has_transparency {
                std::borrow::Cow::Borrowed(src_bytes)
            } else {
                let mut out = vec![0u8; src_bytes.len()];
                let ch_opt = match self.channel_view {
                    ChannelViewMode::Rgb => None,
                    ChannelViewMode::Red => Some(0usize),
                    ChannelViewMode::Green => Some(1usize),
                    ChannelViewMode::Blue => Some(2usize),
                };
                for y in 0..h_usize {
                    let cy = (y >> 3) & 1;
                    let row_off = y * w_usize * 4;
                    for x in 0..w_usize {
                        let i = row_off + x * 4;
                        let a = src_bytes[i + 3];
                        let (r, g, b) = match ch_opt {
                            None => (src_bytes[i], src_bytes[i + 1], src_bytes[i + 2]),
                            Some(ch) => {
                                let v = src_bytes[i + ch];
                                (v, v, v)
                            }
                        };
                        if a == 255 {
                            out[i] = r;
                            out[i + 1] = g;
                            out[i + 2] = b;
                            out[i + 3] = 255;
                        } else {
                            let chk = if (((x >> 3) & 1) ^ cy) == 0 {
                                255u32
                            } else {
                                204u32
                            };
                            let a32 = a as u32;
                            let inv = 255 - a32;
                            out[i] = ((r as u32 * a32 + chk * inv + 127) / 255) as u8;
                            out[i + 1] = ((g as u32 * a32 + chk * inv + 127) / 255) as u8;
                            out[i + 2] = ((b as u32 * a32 + chk * inv + 127) / 255) as u8;
                            out[i + 3] = 255;
                        }
                    }
                }
                std::borrow::Cow::Owned(out)
            };

        let color_img =
            egui::ColorImage::from_rgba_unmultiplied([w_usize, h_usize], &display_bytes);
        let tex = ctx.load_texture(
            format!("russet_doc_{}", self.doc.name),
            color_img,
            egui::TextureOptions::NEAREST,
        );
        self.last_composite = Some(s8);
        self.texture = Some(tex);
        self.texture_revision = self.doc.revision;
        self.texture_channel_view = self.channel_view;
        self.texture.as_ref()
    }

    /// Rebuilds cached `36×24` live layer, mask, and channel thumbnails whenever `doc.revision` changes.
    pub fn ensure_thumbnails(&mut self, ctx: &egui::Context) {
        if self.thumbs_revision == self.doc.revision {
            return;
        }
        self.layer_thumbs.clear();
        self.mask_thumbs.clear();
        for layer in &self.doc.layers {
            match &layer.content {
                LayerContent::Raster(s) => {
                    let img = render_checker_thumb(s, 36, 24, None);
                    self.layer_thumbs.insert(
                        layer.id,
                        ctx.load_texture(
                            format!("lthumb_{}_{}", self.doc.name, layer.id.0),
                            img,
                            egui::TextureOptions::LINEAR,
                        ),
                    );
                }
                LayerContent::SolidFill(px) => {
                    let rgba = [
                        (px.r * 255.0).round().clamp(0.0, 255.0) as u8,
                        (px.g * 255.0).round().clamp(0.0, 255.0) as u8,
                        (px.b * 255.0).round().clamp(0.0, 255.0) as u8,
                        255,
                    ];
                    let img =
                        egui::ColorImage::from_rgba_unmultiplied([36, 24], &rgba.repeat(36 * 24));
                    self.layer_thumbs.insert(
                        layer.id,
                        ctx.load_texture(
                            format!("lthumb_{}_{}", self.doc.name, layer.id.0),
                            img,
                            egui::TextureOptions::NEAREST,
                        ),
                    );
                }
                LayerContent::SmartObject(so) => {
                    if let Some(s) = &so.raster_cache {
                        let img = render_checker_thumb(s, 36, 24, None);
                        self.layer_thumbs.insert(
                            layer.id,
                            ctx.load_texture(
                                format!("lthumb_{}_{}", self.doc.name, layer.id.0),
                                img,
                                egui::TextureOptions::LINEAR,
                            ),
                        );
                    }
                }
                _ => {}
            }
            if let Some(m) = &layer.mask {
                let mimg = render_checker_thumb(m, 30, 24, Some(0));
                self.mask_thumbs.insert(
                    layer.id,
                    ctx.load_texture(
                        format!("mthumb_{}_{}", self.doc.name, layer.id.0),
                        mimg,
                        egui::TextureOptions::LINEAR,
                    ),
                );
            }
        }
        if let Some(comp) = &self.last_composite {
            let t_rgb = ctx.load_texture(
                format!("ch_rgb_{}", self.doc.name),
                render_checker_thumb(comp, 36, 24, None),
                egui::TextureOptions::LINEAR,
            );
            let t_r = ctx.load_texture(
                format!("ch_r_{}", self.doc.name),
                render_checker_thumb(comp, 36, 24, Some(0)),
                egui::TextureOptions::LINEAR,
            );
            let t_g = ctx.load_texture(
                format!("ch_g_{}", self.doc.name),
                render_checker_thumb(comp, 36, 24, Some(1)),
                egui::TextureOptions::LINEAR,
            );
            let t_b = ctx.load_texture(
                format!("ch_b_{}", self.doc.name),
                render_checker_thumb(comp, 36, 24, Some(2)),
                egui::TextureOptions::LINEAR,
            );
            self.channel_thumbs = Some([t_rgb, t_r, t_g, t_b]);
        }
        self.thumbs_revision = self.doc.revision;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewDocBackground {
    White,
    Black,
    Transparent,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillChoice {
    Foreground,
    Background,
    Black,
    Gray50,
    White,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionModifyKind {
    Feather,
    Expand,
    Contract,
    Border,
}

/// Complete Photoshop-matched modal dialogs.
#[derive(Debug, Clone)]
pub enum ActiveDialog {
    NewDocument {
        name: String,
        width: u32,
        height: u32,
        dpi: f32,
        depth: PixelDepth,
        background: NewDocBackground,
        custom_bg: [u8; 3],
        clipboard_dims: Option<(u32, u32)>,
        paste_clipboard_on_create: bool,
    },
    Fill {
        contents: FillChoice,
        opacity_pct: f32,
    },
    ImageSize {
        width: u32,
        height: u32,
        constrain: bool,
        aspect: f64,
        method: ResamplingMethod,
    },
    CanvasSize {
        width: u32,
        height: u32,
        anchor_x: usize,
        anchor_y: usize,
    },
    Levels {
        input_black: u8,
        input_white: u8,
        gamma: f32,
        output_black: u8,
        output_white: u8,
    },
    Curves {
        shadow_out: u8,
        mid_out: u8,
        highlight_out: u8,
    },
    BrightnessContrast {
        brightness: i32,
        contrast: i32,
        legacy: bool,
    },
    Exposure {
        exposure: f32,
        offset: f32,
        gamma: f32,
    },
    Vibrance {
        vibrance: f32,
        saturation: f32,
    },
    ColorBalance {
        cyan_red: i32,
        magenta_green: i32,
        yellow_blue: i32,
        preserve_luminosity: bool,
    },
    PhotoFilter {
        rgb: [u8; 3],
        density: f32,
        preserve_luminosity: bool,
    },
    BlackWhite {
        red: f32,
        yellow: f32,
        green: f32,
        cyan: f32,
        blue: f32,
        magenta: f32,
        tint: bool,
        tint_rgb: [u8; 3],
    },
    HueSaturation {
        hue: i32,
        saturation: i32,
        lightness: i32,
        colorize: bool,
    },
    ChannelMixer {
        rr: f32,
        rg: f32,
        rb: f32,
        gr: f32,
        gg: f32,
        gb: f32,
        br: f32,
        bg: f32,
        bb: f32,
        monochrome: bool,
    },
    SelectiveColor {
        range: usize,
        cyan: i32,
        magenta: i32,
        yellow: i32,
        black: i32,
        relative: bool,
    },
    GradientMap {
        shadow_rgb: [u8; 3],
        highlight_rgb: [u8; 3],
        reverse: bool,
    },
    Posterize {
        levels: u16,
    },
    Threshold {
        level: u8,
    },
    GaussianBlur {
        radius: f32,
    },
    BoxBlur {
        radius: usize,
    },
    UnsharpMask {
        amount: f32,
        radius: f32,
        threshold: u8,
    },
    HighPass {
        radius: f32,
    },
    MotionBlur {
        angle: f32,
        distance: f32,
    },
    RadialBlur {
        amount: f32,
    },
    SurfaceBlur {
        radius: usize,
        threshold: u8,
    },
    Median {
        radius: usize,
    },
    DustAndScratches {
        radius: usize,
        threshold: u8,
    },
    Mosaic {
        cell_size: usize,
    },
    Emboss {
        angle: f32,
        height: i32,
        amount: i32,
    },
    Twirl {
        angle: f32,
    },
    Spherize {
        amount: f32,
        mode: SphereMode,
    },
    Pinch {
        amount: f32,
    },
    PolarCoordinates {
        mode: PolarMode,
    },
    ZigZag {
        amount: f32,
        ridges: f32,
        style: ZigZagStyle,
    },
    Ripple {
        amount: f32,
        size: RippleSize,
    },
    LayerStyle {
        drop_shadow: bool,
        ds_distance: f32,
        ds_size: f32,
        ds_opacity: f32,
        inner_shadow: bool,
        outer_glow: bool,
        og_color: [u8; 3],
        color_overlay: bool,
        co_color: [u8; 3],
        stroke: bool,
        stroke_size: u32,
        stroke_pos: StrokePosition,
        stroke_color: [u8; 3],
        knockout: Option<LayerKnockout>,
        blend_if_this_black: u8,
        blend_if_this_white: u8,
    },
    SelectionModify {
        kind: SelectionModifyKind,
        radius_px: f32,
    },
    NewGuide {
        horizontal: bool,
        position: f32,
    },
    ConvertProfile {
        source: usize,
        target: usize,
        intent: usize,
    },
    RenameLayer {
        name: String,
    },
    AiStudio {
        provider: CloudImageProvider,
        base_url: String,
        model: String,
        api_key: String,
        prompt: String,
        feather: f32,
        status: String,
    },
    LocalApiServer,
    SystemInfo,
    About,
    CameraRaw {
        temperature: f32,
        tint: f32,
        exposure: f32,
        contrast: f32,
        highlights: f32,
        shadows: f32,
        whites: f32,
        blacks: f32,
        clarity: f32,
        vibrance: f32,
        saturation: f32,
        vignette: f32,
        grain: f32,
    },
    SelectAndMask {
        smooth: f32,
        feather: f32,
        contrast: f32,
        shift_edge: f32,
        output_mode: usize,
        orig_mask: Option<russet_core::SelectionMask>,
    },
    ColorRange {
        mode: usize,
        target_rgb: [u8; 3],
        fuzziness: f32,
        invert: bool,
    },
    BlurGallery {
        is_iris: bool,
        blur_radius: f32,
        center_x: f32,
        center_y: f32,
        focus_size: f32,
        feather: f32,
    },
    LiquifyWarp {
        preset: usize,
        strength: f32,
        center_x: f32,
        center_y: f32,
        radius: f32,
    },
    ContentAwareFill {
        iterations: u32,
        feather_px: f32,
    },
    ApplyImage {
        source_layer_idx: usize,
        channel: usize,
        blend_mode: BlendMode,
        opacity_pct: f32,
        invert: bool,
    },
    ImageProcessor {
        input_dir: String,
        output_dir: String,
        format_idx: usize,
        resize_enabled: bool,
        max_w: u32,
        max_h: u32,
        action_idx: usize,
        status: String,
    },
    ExportAs {
        format_idx: usize,
        width: u32,
        height: u32,
        constrain: bool,
        aspect: f64,
        resample: ResamplingMethod,
        jpeg_quality: u8,
        embed_srgb: bool,
        estimated_bytes: Option<usize>,
        last_sig: String,
    },
    /// `Edit > Fade…` (blends last history state over active layer).
    Fade {
        opacity: f32,
        blend_mode: BlendMode,
    },
    /// `Edit > Search` (fuzzy Command Palette searching all 718+ Photoshop/Russet commands).
    CommandSearch {
        query: String,
    },
    /// `Edit > Find and Replace Text…`
    FindReplaceText {
        find: String,
        replace: String,
        case_sensitive: bool,
        whole_word: bool,
    },
    /// All 14+ Photoshop `Settings…` preference panes.
    Settings {
        tab: SettingsTab,
    },
    /// `Image > Trim…`
    Trim {
        based_on: TrimBasedOn,
        top: bool,
        bottom: bool,
        left: bool,
        right: bool,
    },
    /// `Image > Image Rotation > Arbitrary…`
    ArbitraryRotation {
        angle_deg: f64,
        clockwise: bool,
    },
    /// `Layer > Layer Style > Global Light…`
    GlobalLight {
        angle: f32,
        altitude: f32,
    },
    /// `Layer > Layer Style > Scale Effects…`
    ScaleEffects {
        scale_pct: f32,
    },
    /// `View > Guides > New Guide Layout…`
    NewGuideLayout {
        columns: u32,
        rows: u32,
        gutter_px: f32,
        margin_px: f32,
        clear_existing: bool,
    },
    /// `Select > Save Selection…`
    SaveSelection {
        name: String,
    },
    /// `Select > Load Selection…`
    LoadSelection {
        selected_idx: usize,
        invert: bool,
    },
    /// `Type > Warp Text…`
    WarpText {
        style_idx: usize,
        bend: f32,
        h_distort: f32,
        v_distort: f32,
        vertical: bool,
    },
    /// `File > Automate > Fit Image…`
    FitImage {
        max_width: u32,
        max_height: u32,
        dont_enlarge: bool,
    },
    /// `Image > Calculations…`
    Calculations {
        src1_layer: usize,
        src1_channel: usize,
        src2_layer: usize,
        src2_channel: usize,
        blend_mode: BlendMode,
        opacity: f32,
    },
    /// `Image > Trap…`
    Trap {
        width_px: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimBasedOn {
    TransparentPixels,
    TopLeftPixelColor,
    BottomRightPixelColor,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProofSetupMode {
    None,
    WorkingCmyk,
    WorkingCyanPlate,
    WorkingMagentaPlate,
    WorkingYellowPlate,
    WorkingBlackPlate,
    WorkingCmyPlates,
    LegacyMacGamma18,
    InternetSrgb,
    MonitorRgb,
    Protanopia,
    Deuteranopia,
}

impl ProofSetupMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Off",
            Self::WorkingCmyk => "Working CMYK",
            Self::WorkingCyanPlate => "Working Cyan Plate",
            Self::WorkingMagentaPlate => "Working Magenta Plate",
            Self::WorkingYellowPlate => "Working Yellow Plate",
            Self::WorkingBlackPlate => "Working Black Plate",
            Self::WorkingCmyPlates => "Working CMY Plates",
            Self::LegacyMacGamma18 => "Legacy Macintosh RGB (Gamma 1.8)",
            Self::InternetSrgb => "Internet Standard RGB (sRGB)",
            Self::MonitorRgb => "Monitor RGB",
            Self::Protanopia => "Color Blindness - Protanopia",
            Self::Deuteranopia => "Color Blindness - Deuteranopia",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelAspectRatio {
    Square,
    Ntsc091,
    Pal109,
    NtscWide121,
    Hdv133,
    PalWide146,
    Dvcpro150,
    Anamorphic200,
    Custom(u16), // ratio * 100
}

impl PixelAspectRatio {
    pub fn factor(self) -> f32 {
        match self {
            Self::Square => 1.0,
            Self::Ntsc091 => 0.91,
            Self::Pal109 => 1.09,
            Self::NtscWide121 => 1.21,
            Self::Hdv133 => 1.33,
            Self::PalWide146 => 1.46,
            Self::Dvcpro150 => 1.50,
            Self::Anamorphic200 => 2.00,
            Self::Custom(v) => (v.max(10) as f32) / 100.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrangeLayout {
    Tabs,
    TileVertical,
    TileHorizontal,
    TwoUpHorizontal,
    TwoUpVertical,
    ThreeUpHorizontal,
    ThreeUpVertical,
    ThreeUpStacked,
    FourUp,
    SixUp,
    Cascade,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartObjectStackMode {
    None,
    Mean,
    Median,
    Minimum,
    Maximum,
    Entropy,
    Kurtosis,
    Range,
    Skewness,
    StandardDeviation,
    Summation,
    Variance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeAntiAliasMode {
    None,
    Sharp,
    Crisp,
    Strong,
    Smooth,
    MacLcd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Interface,
    Workspace,
    Tools,
    HistoryLog,
    FileHandling,
    Export,
    Performance,
    ScratchDisks,
    Cursors,
    TransparencyGamut,
    UnitsRulers,
    GuidesGridSlices,
    ImageProcessing,
    Type,
    Plugins,
    TechnologyPreviews,
}

impl SettingsTab {
    pub const ALL: &'static [Self] = &[
        Self::General,
        Self::Interface,
        Self::Workspace,
        Self::Tools,
        Self::HistoryLog,
        Self::FileHandling,
        Self::Export,
        Self::Performance,
        Self::ScratchDisks,
        Self::Cursors,
        Self::TransparencyGamut,
        Self::UnitsRulers,
        Self::GuidesGridSlices,
        Self::ImageProcessing,
        Self::Type,
        Self::Plugins,
        Self::TechnologyPreviews,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Interface => "Interface",
            Self::Workspace => "Workspace",
            Self::Tools => "Tools",
            Self::HistoryLog => "History & Log",
            Self::FileHandling => "File Handling",
            Self::Export => "Export",
            Self::Performance => "Performance & GPU",
            Self::ScratchDisks => "Scratch Disks",
            Self::Cursors => "Cursors",
            Self::TransparencyGamut => "Transparency & Gamut",
            Self::UnitsRulers => "Units & Rulers",
            Self::GuidesGridSlices => "Guides, Grid & Slices",
            Self::ImageProcessing => "Image Processing",
            Self::Type => "Type",
            Self::Plugins => "Plugins",
            Self::TechnologyPreviews => "Technology Previews",
        }
    }
}

/// Complete Photoshop `View > Show`, `Snap To`, `Proof`, `Pattern Preview`, and 2026 UX flags.
#[derive(Debug, Clone)]
pub struct ViewOverlays {
    pub show_layer_edges: bool,
    pub show_target_path: bool,
    pub show_canvas_guides: bool,
    pub show_artboard_guides: bool,
    pub show_artboard_names: bool,
    pub show_smart_guides: bool,
    pub show_slices: bool,
    pub show_notes: bool,
    pub show_count: bool,
    pub show_pixel_grid: bool,
    pub show_pattern_bounds: bool,
    pub show_mesh: bool,
    pub show_extras: bool,
    pub pattern_preview: bool,
    pub proof_colors: bool,
    pub proof_setup: ProofSetupMode,
    pub gamut_warning: bool,
    pub par_correction: bool,
    pub par: PixelAspectRatio,
    pub snap: bool,
    pub snap_guides: bool,
    pub snap_grid: bool,
    pub snap_layers: bool,
    pub snap_slices: bool,
    pub snap_bounds: bool,
    pub lock_slices: bool,
    pub quick_compare: bool,
    pub quick_compare_split: f32,
    pub quiet_mode: bool,
    pub workspace_locked: bool,
}

impl Default for ViewOverlays {
    fn default() -> Self {
        Self {
            show_layer_edges: false,
            show_target_path: true,
            show_canvas_guides: true,
            show_artboard_guides: true,
            show_artboard_names: true,
            show_smart_guides: true,
            show_slices: false,
            show_notes: true,
            show_count: true,
            show_pixel_grid: true,
            show_pattern_bounds: false,
            show_mesh: false,
            show_extras: true,
            pattern_preview: false,
            proof_colors: false,
            proof_setup: ProofSetupMode::WorkingCmyk,
            gamut_warning: false,
            par_correction: false,
            par: PixelAspectRatio::Square,
            snap: true,
            snap_guides: true,
            snap_grid: true,
            snap_layers: true,
            snap_slices: true,
            snap_bounds: true,
            lock_slices: false,
            quick_compare: false,
            quick_compare_split: 0.5,
            quiet_mode: false,
            workspace_locked: false,
        }
    }
}

/// Complete persisted desktop preferences backing all 14+ Photoshop `Settings…` panes.
#[derive(Debug, Clone)]
pub struct AppPreferences {
    pub ruler_units: String,
    pub type_units: String,
    pub grid_spacing_px: f32,
    pub grid_subdivisions: u32,
    pub guide_color: [u8; 3],
    pub grid_color: [u8; 3],
    pub checkerboard_size: u32,
    pub gamut_warning_color: [u8; 3],
    pub history_states: usize,
    pub cache_levels: u32,
    pub ram_limit_pct: u32,
    pub use_gpu: bool,
    pub engine_calibrated_precision: bool,
    pub default_resample: ResamplingMethod,
    pub scrubby_zoom: bool,
    pub animated_zoom: bool,
    pub zoom_with_scroll_wheel: bool,
    pub auto_save_minutes: u32,
    pub default_export_format: String,
    pub default_export_quality: u8,
    pub brush_crosshair: bool,
    pub brush_full_size_tip: bool,
    pub preserve_details_2: bool,
    pub hdr_display_preview: bool,
    pub font_preview_size: String,
    pub working_rgb_profile: String,
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            ruler_units: "Pixels".into(),
            type_units: "Points".into(),
            grid_spacing_px: 64.0,
            grid_subdivisions: 4,
            guide_color: [74, 255, 255],
            grid_color: [140, 140, 140],
            checkerboard_size: 8,
            gamut_warning_color: [128, 128, 128],
            history_states: 100,
            cache_levels: 4,
            ram_limit_pct: 70,
            use_gpu: true,
            engine_calibrated_precision: true,
            default_resample: ResamplingMethod::Bicubic,
            scrubby_zoom: true,
            animated_zoom: true,
            zoom_with_scroll_wheel: false,
            auto_save_minutes: 10,
            default_export_format: "PNG".into(),
            default_export_quality: 92,
            brush_crosshair: false,
            brush_full_size_tip: true,
            preserve_details_2: true,
            hdr_display_preview: true,
            font_preview_size: "Medium".into(),
            working_rgb_profile: "sRGB IEC61966-2.1".into(),
        }
    }
}

/// Extended persistent controls for upgraded Photoshop dialogs (Wave R2).
#[derive(Debug, Clone)]
pub struct DialogExtrasState {
    pub levels_channel: usize, // 0=RGB, 1=R, 2=G, 3=B
    pub curves_channel: usize, // 0=RGB, 1=R, 2=G, 3=B
    pub huesat_range: usize,   // 0=Master, 1..=6=Reds..Magentas
    pub colorbal_tone: usize,  // 0=Shadows, 1=Midtones, 2=Highlights
    pub photo_filter_preset: usize,
    pub radial_spin: bool,
    pub radial_cx: f32,
    pub radial_cy: f32,
    pub size_unit: usize, // 0=px, 1=in, 2=cm, 3=%
    pub canvas_relative: bool,
    // Remaining 5 lfx2 Layer Styles + Underlying Blend If
    pub ls_inner_glow: bool,
    pub ls_ig_color: [u8; 3],
    pub ls_bevel: bool,
    pub ls_bevel_size: f32,
    pub ls_satin: bool,
    pub ls_satin_color: [u8; 3],
    pub ls_grad_overlay: bool,
    pub ls_grad_a: [u8; 3],
    pub ls_grad_b: [u8; 3],
    pub ls_pat_overlay: bool,
    pub ls_blend_if_under_black: u8,
    pub ls_blend_if_under_white: u8,
    pub blur_gallery_mode: usize, // 0=Field, 1=Iris, 2=Tilt-Shift, 3=Path, 4=Spin
}

impl Default for DialogExtrasState {
    fn default() -> Self {
        Self {
            levels_channel: 0,
            curves_channel: 0,
            huesat_range: 0,
            colorbal_tone: 1,
            photo_filter_preset: 0,
            radial_spin: false,
            radial_cx: 0.5,
            radial_cy: 0.5,
            size_unit: 0,
            canvas_relative: false,
            ls_inner_glow: false,
            ls_ig_color: [255, 240, 180],
            ls_bevel: false,
            ls_bevel_size: 6.0,
            ls_satin: false,
            ls_satin_color: [32, 32, 48],
            ls_grad_overlay: false,
            ls_grad_a: [40, 90, 220],
            ls_grad_b: [255, 160, 60],
            ls_pat_overlay: false,
            ls_blend_if_under_black: 0,
            ls_blend_if_under_white: 255,
            blur_gallery_mode: 2,
        }
    }
}

/// Optional CLI startup configuration for desktop mode.
#[derive(Debug, Clone, Default)]
pub struct LaunchConfig {
    pub open_paths: Vec<PathBuf>,
    pub api_port: Option<u16>,
    pub api_token: Option<String>,
    pub window_pos: Option<[f32; 2]>,
    pub window_size: Option<[f32; 2]>,
    pub no_splash: bool,
    pub global_menu: Option<bool>,
    pub in_app_menu: Option<bool>,
}

/// Live local API server handle when toggled on from the desktop GUI.
pub struct LiveServerInfo {
    pub url: String,
    pub token: String,
    pub state: std::sync::Arc<russet_api::ApiState>,
    pub handle: tokio::task::JoinHandle<()>,
}

/// Helper to create a clean transparent `Untitled-1` document when explicitly requested.
#[allow(dead_code)]
pub fn create_starter_document() -> Document {
    let (w, h) = (1280u32, 800u32);
    let mut doc = Document::new_with_format(
        "Untitled-1",
        w,
        h,
        ColorMode::Rgb,
        PixelDepth::U8,
        ColorEncoding::SRgb,
    );
    doc.dpi = 72.0;
    let surf = Surface::new(w, h);
    doc.add_raster_layer("Layer 0", surf, None);
    doc
}

pub fn read_clipboard_image() -> Option<Surface> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let img = cb.get_image().ok()?;
    let w = img.width as u32;
    let h = img.height as u32;
    if w == 0 || h == 0 {
        return None;
    }
    Surface::from_rgba8(w, h, img.bytes.into_owned()).ok()
}

pub fn write_clipboard_image(surface: &Surface) -> Result<(), String> {
    let s8 = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_image(arboard::ImageData {
        width: s8.width() as usize,
        height: s8.height() as usize,
        bytes: std::borrow::Cow::Borrowed(s8.bytes()),
    })
    .map_err(|e| e.to_string())
}

#[derive(Default)]
pub struct AssistantPanelState {
    pub prompt: String,
    pub last_plan: Option<EditPlan>,
}

/// Actions Recorder state for the Actions panel.
#[derive(Default)]
pub struct ActionsPanelState {
    pub recording: bool,
    pub current_name: String,
    pub recorded: Vec<CommandRequest>,
    pub saved: Vec<(String, Vec<CommandRequest>)>,
}

pub struct SplashState {
    pub shown_at: Instant,
    pub visible: bool,
    pub texture: Option<egui::TextureHandle>,
}

/// Built-in Photoshop-style brush preset.
#[derive(Debug, Clone, Copy)]
pub struct BrushPreset {
    pub name: &'static str,
    pub size: f32,
    pub hardness: f32,
    pub opacity: f32,
    pub flow: f32,
    pub spacing: f32,
    pub scattering: f32,
}

impl BrushPreset {
    pub const BUILTINS: &'static [BrushPreset] = &[
        BrushPreset {
            name: "Soft Round",
            size: 30.0,
            hardness: 0.15,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.18,
            scattering: 0.0,
        },
        BrushPreset {
            name: "Hard Round",
            size: 24.0,
            hardness: 0.98,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.15,
            scattering: 0.0,
        },
        BrushPreset {
            name: "Soft Airbrush",
            size: 64.0,
            hardness: 0.05,
            opacity: 0.65,
            flow: 0.35,
            spacing: 0.12,
            scattering: 0.0,
        },
        BrushPreset {
            name: "Detail Pencil",
            size: 6.0,
            hardness: 1.0,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.10,
            scattering: 0.0,
        },
        BrushPreset {
            name: "Textured Chalk",
            size: 36.0,
            hardness: 0.72,
            opacity: 0.85,
            flow: 0.80,
            spacing: 0.28,
            scattering: 0.18,
        },
        BrushPreset {
            name: "Spatter Scatter",
            size: 28.0,
            hardness: 0.88,
            opacity: 0.90,
            flow: 0.75,
            spacing: 0.45,
            scattering: 0.55,
        },
    ];
}

/// Complete Photoshop / Photato Brush & Painting Options Bar state.
#[derive(Debug, Clone)]
pub struct BrushOptions {
    pub size: f32,
    pub hardness: f32,
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub flow: f32,
    pub smoothing: f32,
    pub spacing: f32,
    pub scattering: f32,
    pub airbrush: bool,
    pub pressure_size: bool,
    pub pressure_opacity: bool,
    pub active_preset: usize,
    pub dynamics: russet_core::BrushDynamicsSpec,
    pub dodge_range: usize, // 0=Shadows, 1=Midtones, 2=Highlights
    pub clone_aligned: bool,
    pub sample_all_layers: bool,
    pub pattern_idx: usize, // 0=Checker, 1=Diagonal, 2=Weave, 3=Dots
    pub bg_eraser_tolerance: u8,
    pub eyedropper_sample_size: usize, // 0=Point, 1=3x3, 2=5x5, 3=11x11, 4=31x31, 5=51x51, 6=101x101
}

impl Default for BrushOptions {
    fn default() -> Self {
        Self {
            size: 30.0,
            hardness: 0.75,
            blend_mode: BlendMode::Normal,
            opacity: 1.0,
            flow: 1.0,
            smoothing: 0.10,
            spacing: 0.18,
            scattering: 0.0,
            airbrush: false,
            pressure_size: false,
            pressure_opacity: false,
            active_preset: 0,
            dynamics: russet_core::BrushDynamicsSpec::default(),
            dodge_range: 1,
            clone_aligned: true,
            sample_all_layers: false,
            pattern_idx: 0,
            bg_eraser_tolerance: 32,
            eyedropper_sample_size: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionCombineMode {
    New,
    Add,
    Subtract,
    Intersect,
}

#[derive(Debug, Clone)]
pub struct SelectionToolOptions {
    pub combine: SelectionCombineMode,
    pub feather_px: f32,
    pub anti_alias: bool,
    pub tolerance: u8,
    pub contiguous: bool,
}

impl Default for SelectionToolOptions {
    fn default() -> Self {
        Self {
            combine: SelectionCombineMode::New,
            feather_px: 0.0,
            anti_alias: true,
            tolerance: 32,
            contiguous: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientStyle {
    Linear,
    Radial,
    Angle,
    Reflected,
    Diamond,
}

#[derive(Debug, Clone)]
pub struct GradientToolOptions {
    pub style: GradientStyle,
    pub method: russet_core::GradientInterpolationMethod,
    pub smoothness: f32,
    pub blend_mode: BlendMode,
    pub reverse: bool,
    pub dither: bool,
    pub transparency: bool,
    pub opacity: f32,
    pub foreground_to_transparent: bool,
}

impl Default for GradientToolOptions {
    fn default() -> Self {
        Self {
            style: GradientStyle::Linear,
            method: russet_core::GradientInterpolationMethod::Classic,
            smoothness: 1.0,
            blend_mode: BlendMode::Normal,
            reverse: false,
            dither: true,
            transparency: true,
            opacity: 1.0,
            foreground_to_transparent: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ShapeToolOptions {
    pub fill_enabled: bool,
    pub stroke_enabled: bool,
    pub stroke_color: [u8; 3],
    pub stroke_width: f32,
    pub polygon_sides: usize,
    pub custom_shape_idx: usize, // 0=Starburst, 1=Arrow, 2=Heart, 3=Speech Bubble, 4=Shield
}

impl Default for ShapeToolOptions {
    fn default() -> Self {
        Self {
            fill_enabled: true,
            stroke_enabled: false,
            stroke_color: [255, 255, 255],
            stroke_width: 3.0,
            polygon_sides: 5,
            custom_shape_idx: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct MoveToolOptions {
    pub auto_select: bool,
    pub show_transform_controls: bool,
}

impl Default for MoveToolOptions {
    fn default() -> Self {
        Self {
            auto_select: true,
            show_transform_controls: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CropAspectPreset {
    Unconstrained,
    Square1x1,
    Ratio4x3,
    Ratio3x2,
    Ratio16x9,
}

impl CropAspectPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unconstrained => "Ratio (Free)",
            Self::Square1x1 => "1 : 1 (Square)",
            Self::Ratio4x3 => "4 : 3",
            Self::Ratio3x2 => "3 : 2",
            Self::Ratio16x9 => "16 : 9",
        }
    }

    pub fn ratio(self) -> Option<f32> {
        match self {
            Self::Unconstrained => None,
            Self::Square1x1 => Some(1.0),
            Self::Ratio4x3 => Some(4.0 / 3.0),
            Self::Ratio3x2 => Some(1.5),
            Self::Ratio16x9 => Some(16.0 / 9.0),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CropToolOptions {
    pub aspect: CropAspectPreset,
    pub delete_cropped_pixels: bool,
}

impl Default for CropToolOptions {
    fn default() -> Self {
        Self {
            aspect: CropAspectPreset::Unconstrained,
            delete_cropped_pixels: true,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RulerState {
    pub start: Option<(f32, f32)>,
    pub end: Option<(f32, f32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone)]
pub struct TypeToolOptions {
    pub text: String,
    pub font_family: String,
    pub size_pt: f32,
    pub align: TextAlign,
}

impl Default for TypeToolOptions {
    fn default() -> Self {
        Self {
            text: "RUSSET".into(),
            font_family: "Helvetica Neue".into(),
            size_pt: 42.0,
            align: TextAlign::Left,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenMode {
    Standard,
    FullWithMenus,
    CanvasOnly,
}

impl ScreenMode {
    pub fn next(self) -> Self {
        match self {
            Self::Standard => Self::FullWithMenus,
            Self::FullWithMenus => Self::CanvasOnly,
            Self::CanvasOnly => Self::Standard,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard Screen Mode",
            Self::FullWithMenus => "Full Screen with Menu Bar",
            Self::CanvasOnly => "Full Screen Canvas Mode",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_has_all_65_photoshop_tools() {
        let total: usize = ActiveTool::GROUPS.iter().map(|g| g.len()).sum();
        assert_eq!(
            total, 65,
            "Russet toolbar must cover all 65 Photoshop/Photato tools"
        );
    }

    #[test]
    fn shift_and_cmd_click_multi_layer_selection() {
        let mut doc = Document::new("MultiSelect", 32, 32);
        let l1 = doc.add_raster_layer("L1", Surface::new(32, 32), None);
        let l2 = doc.add_raster_layer("L2", Surface::new(32, 32), None);
        let l3 = doc.add_raster_layer("L3", Surface::new(32, 32), None);
        let l4 = doc.add_raster_layer("L4", Surface::new(32, 32), None);
        let mut tab = DesktopDoc::new(doc, None);
        // Displayed order in Layers panel is top-to-bottom: [l4, l3, l2, l1]
        let order = [l4, l3, l2, l1];

        tab.select_single_layer(l4, false);
        assert_eq!(tab.effective_selected_layer_ids(), vec![l4]);

        // Shift-click l2 selects contiguous [l2, l3, l4]
        tab.select_layer_range(l2, &order);
        let sel = tab.effective_selected_layer_ids();
        assert_eq!(sel.len(), 3);
        assert!(sel.contains(&l4) && sel.contains(&l3) && sel.contains(&l2));
        assert!(!sel.contains(&l1));

        // Cmd-click l3 toggles it out of selection
        tab.toggle_layer_in_selection(l3);
        let sel2 = tab.effective_selected_layer_ids();
        assert_eq!(sel2.len(), 2);
        assert!(sel2.contains(&l4) && sel2.contains(&l2));
        assert!(!sel2.contains(&l3));

        // Cmd-click l1 adds it to selection
        tab.toggle_layer_in_selection(l1);
        assert_eq!(tab.effective_selected_layer_ids().len(), 3);
    }

    #[test]
    fn drag_to_trash_duplicate_and_reorder_layers() {
        let mut doc = Document::new("DragLayers", 16, 16);
        let l1 = doc.add_raster_layer("Bottom", Surface::new(16, 16), None);
        let l2 = doc.add_raster_layer("Middle", Surface::new(16, 16), None);
        let l3 = doc.add_raster_layer("Top", Surface::new(16, 16), None);
        let mut tab = DesktopDoc::new(doc, None);

        // Reorder Bottom directly above Top -> order becomes [l2, l3, l1]
        assert!(tab.reorder_layer_relative(l1, l3, true));
        let ids: Vec<LayerId> = tab.doc.layers.iter().map(|l| l.id).collect();
        assert_eq!(ids, vec![l2, l3, l1]);

        // Duplicate Middle (Cmd+J or drag onto +) inserts directly above Middle and selects copy
        let dups = tab.duplicate_layers_list(&[l2]);
        assert_eq!(dups.len(), 1);
        assert_eq!(tab.doc.layers.len(), 4);
        assert_eq!(tab.doc.layers[1].id, dups[0]);
        assert_eq!(tab.doc.layers[1].name, "Middle copy");
        assert_eq!(tab.doc.active_layer_id, Some(dups[0]));

        // Drag Top to trash deletes only Top
        let mut trash_set = HashSet::new();
        trash_set.insert(l3);
        assert_eq!(tab.delete_layers_set(&trash_set), 1);
        assert!(!tab.doc.layers.iter().any(|l| l.id == l3));
        assert_eq!(tab.doc.layers.len(), 3);

        // Deleting all remaining layers leaves a fresh blank Layer 0
        let all_ids: HashSet<LayerId> = tab.doc.layers.iter().map(|l| l.id).collect();
        assert_eq!(tab.delete_layers_set(&all_ids), 3);
        assert_eq!(tab.doc.layers.len(), 1);
        assert_eq!(tab.doc.layers[0].name, "Layer 0");
    }
}
