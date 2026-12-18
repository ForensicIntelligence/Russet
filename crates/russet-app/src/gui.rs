//! Native Pure-Rust Photoshop 2026 / Photato Build 1089 Desktop GUI (`eframe` + `wgpu`).
//! Zero Electron, zero WebView — 100% pure Rust with:
//! - Exact Photato `StudioTheme` dark-neutral chrome
//! - Complete 12-menu Photoshop menu bar (`menus.rs`)
//! - All 21 Photoshop tool groups (1/2-column toggle, right-click sub-tool flyouts, FG/BG, Quick Mask)
//! - Photato 3-section tabbed Right Dock (`Color`/`Swatches`/`Histogram`/`Navigator`,
//!   `Properties`/`Adjustments`/`Helper`, `Layers`/`Channels`/`History`/`Actions`)
//! - Interactive GPU canvas with Rulers, Guides, Grid, Quick Mask, Floating Contextual Task Bar,
//!   and full interactive tools (Move, Marquee, Elliptical Marquee, Magic Wand, Crop, Brush/Pencil,
//!   Eraser/Magic Eraser, Clone Stamp, Gradient, Paint Bucket, Blur/Sharpen/Dodge/Burn, Shapes,
//!   Type, Eyedropper, Hand, Zoom).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use russet_ai::{
    remove_background, segment_subject, CloudImageProvider, CredentialStore, DefaultCredentialStore,
};
use russet_api::{bind_loopback, ApiState, CommandRequest, ManagedDocument};
use russet_core::{
    BlendIfChannel, BlendMode, ColorEncoding, ColorMode, Guide, LayerContent, LayerId, Pixel,
    PixelDepth, SelectionMask, Surface,
};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_imaging::{
    blend_integer_rgb, build_levels_lut8, composite_document, desaturate, equalize, LevelsChannel,
    StrokePosition,
};
use russet_io::{open_document, save_document, ColorSwatch};

use crate::dialogs::{show_active_dialog, show_splash_if_visible};
use crate::global_menu::{execute_menu_command, GlobalMenuController};
use crate::icons::{
    draw_align_icon, draw_home_icon, draw_quick_mask_icon, draw_selection_mode_icon,
    draw_tool_icon, show_fg_bg_swatch_stack, SwatchWidgetAction,
};
use crate::menus::show_photoshop_menu_bar;
use crate::panels::{rasterize_polygon_mask, show_photato_right_dock};
use crate::state::{
    read_clipboard_image, write_clipboard_image, ActionsPanelState, ActiveDialog, ActiveTool,
    AppPreferences, ArrangeLayout, AssistantPanelState, BrushOptions, BrushPreset,
    CropAspectPreset, CropToolOptions, DesktopDoc, FillChoice, FreeTransformState, GradientStyle,
    GradientToolOptions, LaunchConfig, LiveServerInfo, MenuBarPrefs, MidDockTab, MoveToolOptions,
    NewDocBackground, PendingCloseAction, RulerState, ScreenMode, SelectionCombineMode,
    SelectionModifyKind, SelectionToolOptions, ShapeToolOptions, SplashState, StudioTheme,
    TextAlign, TopDockTab, TypeAntiAliasMode, TypeToolOptions, VectorPath, ViewOverlays,
    WorkspaceVisibility,
};
use crate::trackpad::{
    apply_anchored_zoom, canvas_to_screen, draw_canvas_quad, screen_to_canvas, TrackpadMonitor,
};
use crate::typography::rasterize_truetype_text;

pub type FilterClosure = Arc<dyn Fn(&ComputeEngine, &mut Surface) + Send + Sync>;

pub struct RussetApp {
    pub engine: Arc<ComputeEngine>,
    pub credentials: DefaultCredentialStore,
    pub tokio_rt: tokio::runtime::Runtime,
    pub tabs: Vec<DesktopDoc>,
    pub active_tab: usize,
    pub tool: ActiveTool,
    pub remembered_tools: HashMap<usize, ActiveTool>,
    pub vis: WorkspaceVisibility,
    pub fg_color: [u8; 3],
    pub bg_color: [u8; 3],
    pub color_hsv: (f32, f32, f32),
    pub editing_bg_swatch: bool,
    pub swatches: Vec<ColorSwatch>,
    pub cursor_info: Option<(u32, u32, [u8; 4])>,
    pub brush: BrushOptions,
    pub sel_opts: SelectionToolOptions,
    pub grad_opts: GradientToolOptions,
    pub shape_opts: ShapeToolOptions,
    pub move_opts: MoveToolOptions,
    pub crop_opts: CropToolOptions,
    pub type_opts: TypeToolOptions,
    pub ruler: RulerState,
    pub screen_mode: ScreenMode,
    pub show_brush_tip_popup: bool,
    pub dialog: Option<ActiveDialog>,
    pub dialog_preview_enabled: bool,
    pub dialog_preview_backup: Option<(usize, LayerId, Surface)>,
    pub free_transform: Option<FreeTransformState>,
    pub lasso_points: Vec<(f32, f32)>,
    smudge_carry: Option<[f32; 3]>,
    pub assistant: AssistantPanelState,
    pub actions: ActionsPanelState,
    pub live_server: Option<LiveServerInfo>,
    pub splash: SplashState,
    pub status_message: String,
    pub last_filter: Option<(String, FilterClosure)>,
    stroke_active: bool,
    last_paint_pos: Option<(f32, f32)>,
    drag_start: Option<(f32, f32)>,
    clone_source: Option<(f32, f32)>,
    clone_offset: Option<(f32, f32)>,
    pub last_viewport_size: egui::Vec2,
    last_api_epoch: u64,
    pending_auto_fit: bool,
    egui_ctx: Option<egui::Context>,
    global_menu: GlobalMenuController,
    trackpad: TrackpadMonitor,
    pub patch_source_mode: bool,
    pub frame_elliptical: bool,
    pub direct_sel_vertex: Option<usize>,
    path_drag_last: Option<(f32, f32)>,
    pub mixer_reservoir: russet_imaging::MixerReservoir,
    dab_counter: u64,
    /// Pending save-changes confirmation modal for closing dirty tab(s) or quitting.
    pub pending_close_confirm: Option<PendingCloseAction>,
    /// Set once user confirms Quit (or no dirty docs exist) so OS close proceeds cleanly.
    allow_close_now: bool,
    /// Full Photoshop 27.2.0 View overlays, soft-proofing, PAR, Snap, Quick Compare, Quiet Mode.
    pub overlays: ViewOverlays,
    /// Multi-document workspace arrangement layout (`Window > Arrange`).
    pub arrange_layout: ArrangeLayout,
    /// Complete desktop preferences backing all 14+ `Settings…` panes.
    pub prefs: AppPreferences,
    /// Copied layer style for `Layer > Layer Style > Copy / Paste Layer Style`.
    pub copied_layer_style: Option<russet_core::LayerStyleSpec>,
    /// Global Light angle & altitude for Layer Styles.
    pub global_light_angle: f32,
    pub global_light_altitude: f32,
    /// Active Type anti-alias, OpenType, and Language Options flags.
    pub type_anti_alias: TypeAntiAliasMode,
    pub opentype_flags: std::collections::HashSet<String>,
    pub language_flags: std::collections::HashSet<String>,
    /// Saved Alpha Channel selections (`Select > Save / Load Selection…`).
    pub saved_selections: Vec<(String, SelectionMask)>,
    /// Color Sampler persistent readout points (up to 4 targets, `ColorSampler` tool).
    pub color_samplers: Vec<(u32, u32)>,
    /// Perspective Crop 4-corner quad in canvas coordinates (`TL, TR, BR, BL`).
    pub perspective_crop_quad: Option<[(f32, f32); 4]>,
    /// Active dragged corner index (`0..4`) for Perspective Crop tool.
    pub perspective_crop_corner: Option<usize>,
    /// Background color sampled at start of a `BackgroundEraser` stroke.
    pub bg_eraser_sample_rgb: Option<[u8; 3]>,
    /// Last applied transform parameters for `Edit > Transform > Again`.
    pub last_transform_op: Option<String>,
    /// Active workspace name (`Essentials`, `Photography`, `Graphic and Web`, etc.).
    pub active_workspace_name: String,
    pub custom_workspaces: Vec<String>,
    /// Persistent extended controls for Wave R2 dialogs.
    pub dlg_ext: crate::state::DialogExtrasState,
    /// Layer currently being dragged in the Layers panel (drag-to-trash, drag-to-duplicate, reorder).
    pub dragging_layer: Option<LayerId>,
    /// Timestamp when all Russet OS viewports last lost focus (prevents window-level flicker
    /// when switching focus between a floating document window and the main workspace panels).
    unfocused_since: Option<Instant>,
    /// Live Marquee / Elliptical Marquee drag preview in canvas coordinates `(start, end, is_ellipse)`.
    marquee_live_rect: Option<MarqueeLiveRect>,
    marquee_drag_mode: SelectionCombineMode,
    marquee_start_had_sel: bool,
    marquee_start_shift: bool,
    marquee_start_alt: bool,
    marquee_prev_pointer: Option<(f32, f32)>,
    /// Scrubby zoom drag state `(anchor_screen_pos, start_zoom, did_drag)`.
    zoom_drag_start: Option<(egui::Pos2, f32, bool)>,
    /// Temporary Move tool held via Cmd on non-Move tools.
    temp_move_active: bool,
    move_origin_canvas: Option<(f32, f32)>,
    move_start_offset: Option<(i32, i32)>,
    move_alt_duplicated: bool,
    /// Last finished brush endpoint for Adobe Shift+click straight connecting strokes.
    last_brush_endpoint: Option<(f32, f32)>,
    /// Axis lock during Shift+drag brush strokes (`Some(true)` = horizontal, `Some(false)` = vertical).
    brush_axis_lock: Option<bool>,
    /// Saved panel visibility before pressing Tab / Shift+Tab.
    panels_hidden_by_tab: Option<(bool, bool, bool)>,
    /// Rapid 2-digit Photoshop opacity entry buffer `(first_digit, timestamp)`.
    opacity_key_buf: Option<(u8, Instant)>,
}

pub fn rgb_to_hsv(rgb: [u8; 3]) -> (f32, f32, f32) {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let h = if delta < 1e-6 {
        0.0
    } else if (max - r).abs() < 1e-6 {
        ((g - b) / delta).rem_euclid(6.0) / 6.0
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / delta + 2.0) / 6.0
    } else {
        ((r - g) / delta + 4.0) / 6.0
    };
    let s = if max < 1e-6 { 0.0 } else { delta / max };
    (h, s, max)
}

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h6 = (h.rem_euclid(1.0)) * 6.0;
    let c = v * s;
    let x = c * (1.0 - (h6 % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h6 as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

/// 5x7 crisp bitmap font for Pure-Rust Type tool rasterization (no external font file required).
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x06, 0x06],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x06, 0x04, 0x08],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        ' ' => [0x00; 7],
        _ => [0x0E, 0x11, 0x02, 0x04, 0x04, 0x00, 0x04],
    }
}

fn rasterize_text_surface(
    w: u32,
    h: u32,
    x0: i32,
    y0: i32,
    text: &str,
    size_pt: f32,
    rgb: [u8; 3],
) -> Surface {
    let mut surf = Surface::new(w, h);
    let scale = ((size_pt / 7.0).round() as i32).clamp(1, 24);
    let mut cursor_x = x0;
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5i32 {
                if (bits & (1 << (4 - rx))) != 0 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = cursor_x + rx * scale + sx;
                            let py = y0 + (ry as i32) * scale + sy;
                            if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                                surf.set_pixel(px as u32, py as u32, [rgb[0], rgb[1], rgb[2], 255]);
                            }
                        }
                    }
                }
            }
        }
        cursor_x += 6 * scale;
    }
    surf
}

fn flood_fill_mask(surf: &Surface, sx: u32, sy: u32, tolerance: u8) -> Vec<bool> {
    let w = surf.width();
    let h = surf.height();
    let mut visited = vec![false; (w as usize) * (h as usize)];
    if sx >= w || sy >= h {
        return visited;
    }
    let seed = surf.get_pixel(sx, sy);
    let tol = tolerance as i32;
    let mut q = VecDeque::new();
    visited[(sy * w + sx) as usize] = true;
    q.push_back((sx, sy));
    while let Some((x, y)) = q.pop_front() {
        for (nx, ny) in [
            (x.wrapping_sub(1), y),
            (x + 1, y),
            (x, y.wrapping_sub(1)),
            (x, y + 1),
        ] {
            if nx < w && ny < h {
                let idx = (ny * w + nx) as usize;
                if !visited[idx] {
                    let p = surf.get_pixel(nx, ny);
                    if (p[0] as i32 - seed[0] as i32).abs() <= tol
                        && (p[1] as i32 - seed[1] as i32).abs() <= tol
                        && (p[2] as i32 - seed[2] as i32).abs() <= tol
                        && (p[3] as i32 - seed[3] as i32).abs() <= tol
                    {
                        visited[idx] = true;
                        q.push_back((nx, ny));
                    }
                }
            }
        }
    }
    visited
}

impl RussetApp {
    pub fn new(
        engine: ComputeEngine,
        cfg: LaunchConfig,
        ctx: egui::Context,
        native_hwnd: Option<isize>,
    ) -> Self {
        let mut vis = WorkspaceVisibility::default();
        if let Some(prefs) = MenuBarPrefs::load() {
            vis.show_global_menu = prefs.show_global_menu;
            vis.show_in_app_menu = prefs.show_in_app_menu;
        }
        if let Some(g) = cfg.global_menu {
            vis.show_global_menu = g;
        }
        if let Some(ia) = cfg.in_app_menu {
            vis.show_in_app_menu = ia;
        }
        vis.enforce_menu_invariant();
        let global_menu = GlobalMenuController::new(
            ctx.clone(),
            vis.show_global_menu,
            vis.show_in_app_menu,
            native_hwnd,
        );
        let trackpad = TrackpadMonitor::new(ctx.clone());
        let engine = Arc::new(engine);
        let status_message = format!(
            "Ready • GPU: {} — {} (22 WGSL Shaders)",
            engine.kind().label(),
            engine.device_name()
        );
        let fg_color = [255, 190, 48];
        let mut tabs = Vec::new();
        for p in &cfg.open_paths {
            if let Ok(doc) = open_document(p) {
                tabs.push(DesktopDoc::new(doc, Some(p.clone())));
            }
        }
        let opened_from_cli = !tabs.is_empty();
        // Start in a clean Photoshop-style dark workspace when no files were passed on CLI
        // (never flash a blinding solid-white document on launch!).
        let active_tab = tabs.len().saturating_sub(1);
        let mut actions = ActionsPanelState {
            current_name: "Custom Action 1".into(),
            ..Default::default()
        };
        actions.saved.push((
            "Cinematic Warmth + Sharpen".into(),
            vec![
                CommandRequest {
                    command: "vibrance".into(),
                    layer_id: None,
                    params: serde_json::json!({"vibrance": 32.0, "saturation": 8.0}),
                },
                CommandRequest {
                    command: "photo_filter".into(),
                    layer_id: None,
                    params: serde_json::json!({"rgb": [236, 138, 0], "density": 18.0, "preserve_luminosity": true}),
                },
                CommandRequest {
                    command: "unsharp_mask".into(),
                    layer_id: None,
                    params: serde_json::json!({"amount": 110.0, "radius": 1.6, "threshold": 2}),
                },
            ],
        ));
        actions.saved.push((
            "High-Contrast Noir B&W".into(),
            vec![
                CommandRequest {
                    command: "black_white".into(),
                    layer_id: None,
                    params: serde_json::json!({"red": 60.0, "yellow": 75.0, "green": 35.0, "cyan": 20.0, "blue": 10.0, "magenta": 65.0}),
                },
                CommandRequest {
                    command: "levels".into(),
                    layer_id: None,
                    params: serde_json::json!({"input_black": 12, "input_white": 244, "gamma": 1.05}),
                },
            ],
        ));
        let mut app = Self {
            engine,
            credentials: DefaultCredentialStore::new(),
            tokio_rt: tokio::runtime::Runtime::new().expect("tokio runtime"),
            tabs,
            active_tab,
            tool: ActiveTool::Brush,
            remembered_tools: HashMap::new(),
            vis,
            fg_color,
            bg_color: [28, 32, 42],
            color_hsv: rgb_to_hsv(fg_color),
            editing_bg_swatch: false,
            swatches: [
                ("White", [255, 255, 255]),
                ("Light Gray", [220, 220, 220]),
                ("Mid Gray", [160, 160, 160]),
                ("Slate", [100, 100, 100]),
                ("Charcoal", [45, 45, 45]),
                ("Black", [0, 0, 0]),
                ("Crimson", [255, 59, 48]),
                ("Tangerine", [255, 149, 0]),
                ("Gold", [255, 204, 0]),
                ("Emerald", [52, 199, 89]),
                ("Teal", [0, 199, 190]),
                ("Cyan", [48, 176, 199]),
                ("Azure", [0, 122, 255]),
                ("Indigo", [88, 86, 214]),
                ("Purple", [175, 82, 222]),
                ("Magenta", [255, 45, 85]),
                ("Deep Red", [180, 30, 30]),
                ("Rust", [190, 95, 20]),
                ("Ochre", [185, 150, 20]),
                ("Forest", [35, 130, 60]),
                ("Deep Teal", [20, 125, 125]),
                ("Cobalt", [25, 85, 165]),
                ("Royal", [90, 45, 150]),
                ("Berry", [165, 35, 95]),
                ("Porcelain", [255, 210, 190]),
                ("Peach", [240, 185, 145]),
                ("Sand", [210, 150, 105]),
                ("Bronze", [165, 105, 70]),
                ("Umber", [115, 70, 45]),
                ("Espresso", [65, 40, 25]),
                ("PS Accent", [76, 153, 240]),
                ("Warming 85", [236, 138, 0]),
            ]
            .into_iter()
            .map(|(n, rgb)| ColorSwatch {
                name: n.into(),
                rgb,
            })
            .collect(),
            cursor_info: None,
            brush: BrushOptions::default(),
            sel_opts: SelectionToolOptions::default(),
            grad_opts: GradientToolOptions::default(),
            shape_opts: ShapeToolOptions::default(),
            move_opts: MoveToolOptions::default(),
            crop_opts: CropToolOptions::default(),
            type_opts: TypeToolOptions::default(),
            ruler: RulerState::default(),
            screen_mode: ScreenMode::Standard,
            show_brush_tip_popup: false,
            dialog: None,
            dialog_preview_enabled: true,
            dialog_preview_backup: None,
            free_transform: None,
            lasso_points: Vec::new(),
            smudge_carry: None,
            assistant: AssistantPanelState::default(),
            actions,
            live_server: None,
            splash: SplashState {
                shown_at: Instant::now(),
                visible: !cfg.no_splash,
                texture: None,
            },
            status_message,
            last_filter: None,
            stroke_active: false,
            last_paint_pos: None,
            drag_start: None,
            clone_source: None,
            clone_offset: None,
            last_viewport_size: egui::vec2(1024.0, 720.0),
            last_api_epoch: 0,
            pending_auto_fit: opened_from_cli,
            egui_ctx: Some(ctx),
            global_menu,
            trackpad,
            patch_source_mode: true,
            frame_elliptical: false,
            direct_sel_vertex: None,
            path_drag_last: None,
            mixer_reservoir: russet_imaging::MixerReservoir::loaded(Pixel::BLACK, 0.5),
            dab_counter: 0,
            pending_close_confirm: None,
            allow_close_now: false,
            overlays: ViewOverlays::default(),
            arrange_layout: ArrangeLayout::Tabs,
            prefs: AppPreferences::default(),
            copied_layer_style: None,
            global_light_angle: 120.0,
            global_light_altitude: 30.0,
            type_anti_alias: TypeAntiAliasMode::Sharp,
            opentype_flags: ["standard_ligatures".to_string()].into_iter().collect(),
            language_flags: ["default_features".to_string()].into_iter().collect(),
            saved_selections: Vec::new(),
            color_samplers: Vec::new(),
            perspective_crop_quad: None,
            perspective_crop_corner: None,
            bg_eraser_sample_rgb: None,
            last_transform_op: None,
            active_workspace_name: "Essentials".into(),
            custom_workspaces: Vec::new(),
            dlg_ext: crate::state::DialogExtrasState::default(),
            dragging_layer: None,
            unfocused_since: None,
            marquee_live_rect: None,
            marquee_drag_mode: SelectionCombineMode::New,
            marquee_start_had_sel: false,
            marquee_start_shift: false,
            marquee_start_alt: false,
            marquee_prev_pointer: None,
            zoom_drag_start: None,
            temp_move_active: false,
            move_origin_canvas: None,
            move_start_offset: None,
            move_alt_duplicated: false,
            last_brush_endpoint: None,
            brush_axis_lock: None,
            panels_hidden_by_tab: None,
            opacity_key_buf: None,
        };
        if let Some(port) = cfg.api_port {
            app.start_local_api_server_with_token(port, cfg.api_token);
        }
        app
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut DesktopDoc> {
        self.tabs.get_mut(self.active_tab)
    }

    pub fn sync_menu_bars(&mut self) {
        self.vis.enforce_menu_invariant();
        self.global_menu
            .apply_visibility(self.vis.show_global_menu, self.vis.show_in_app_menu);
        MenuBarPrefs {
            show_global_menu: self.vis.show_global_menu,
            show_in_app_menu: self.vis.show_in_app_menu,
        }
        .save();
    }

    pub fn set_global_menu_visible(&mut self, enabled: bool) {
        if self.vis.set_global_menu(enabled) {
            self.sync_menu_bars();
            self.status_message = match (self.vis.show_global_menu, self.vis.show_in_app_menu) {
                (true, true) => "Menu Bars: Global + In-App both active".into(),
                (true, false) => "Menu Bars: Global Menu Bar active".into(),
                _ => "Menu Bars: In-App Menu Bar active (Global hidden)".into(),
            };
        } else {
            self.sync_menu_bars();
            self.status_message =
                "At least one menu bar (Global or In-App) must remain active".into();
        }
    }

    pub fn set_in_app_menu_visible(&mut self, enabled: bool) {
        if self.vis.set_in_app_menu(enabled) {
            self.sync_menu_bars();
            self.status_message = match (self.vis.show_global_menu, self.vis.show_in_app_menu) {
                (true, true) => "Menu Bars: Global + In-App both active".into(),
                (false, true) => "Menu Bars: In-App Menu Bar active".into(),
                _ => "Menu Bars: Global Menu Bar active (In-App hidden)".into(),
            };
        } else {
            self.sync_menu_bars();
            self.status_message =
                "At least one menu bar (Global or In-App) must remain active".into();
        }
    }

    pub fn open_new_tab(&mut self, doc: DesktopDoc) {
        self.tabs.push(doc);
        self.active_tab = self.tabs.len() - 1;
    }

    pub fn select_tool(&mut self, tool: ActiveTool) {
        self.tool = tool;
        for (gi, group) in ActiveTool::GROUPS.iter().enumerate() {
            if group.contains(&tool) {
                self.remembered_tools.insert(gi, tool);
                break;
            }
        }
        self.status_message = format!("Tool: {} ({})", tool.title(), tool.shortcut());
    }

    /// Adobe Photoshop tool-group shortcut selection (`key` picks active/remembered tool;
    /// `Shift+key` cycles through all sub-tools in that group).
    pub fn select_tool_by_shortcut(&mut self, key: &str, cycle: bool) {
        for (gi, group) in ActiveTool::GROUPS.iter().enumerate() {
            if group.iter().any(|t| t.shortcut().eq_ignore_ascii_case(key)) {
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
    }

    fn effective_selection_mode(&self, shift: bool, alt: bool) -> SelectionCombineMode {
        if shift && alt {
            SelectionCombineMode::Intersect
        } else if shift {
            SelectionCombineMode::Add
        } else if alt {
            SelectionCombineMode::Subtract
        } else {
            self.sel_opts.combine
        }
    }

    fn fill_active_layer_with_color(&mut self, rgb: [u8; 3], preserve_alpha: bool, label: &str) {
        let sel = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| t.doc.selection.clone());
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

    fn apply_opacity_digit(&mut self, digit: u8) {
        let now = Instant::now();
        let pct: u8 = if let Some((prev, ts)) = self.opacity_key_buf {
            if now.duration_since(ts).as_millis() < 650 {
                self.opacity_key_buf = None;
                let combined = prev.saturating_mul(10).saturating_add(digit);
                if combined == 0 { 100 } else { combined.min(100) }
            } else {
                self.opacity_key_buf = Some((digit, now));
                if digit == 0 { 100 } else { digit * 10 }
            }
        } else {
            self.opacity_key_buf = Some((digit, now));
            if digit == 0 { 100 } else { digit * 10 }
        };
        let frac = (pct as f32 / 100.0).clamp(0.01, 1.0);
        let is_paint = matches!(
            self.tool,
            ActiveTool::Brush
                | ActiveTool::Pencil
                | ActiveTool::ColorReplacement
                | ActiveTool::MixerBrush
                | ActiveTool::Eraser
                | ActiveTool::BackgroundEraser
                | ActiveTool::CloneStamp
                | ActiveTool::PatternStamp
                | ActiveTool::HistoryBrush
                | ActiveTool::ArtHistoryBrush
                | ActiveTool::Dodge
                | ActiveTool::Burn
                | ActiveTool::Sponge
                | ActiveTool::BlurBrush
                | ActiveTool::SharpenBrush
                | ActiveTool::SmudgeBrush
        );
        if is_paint {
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

    pub fn start_local_api_server(&mut self, port: u16) {
        self.start_local_api_server_with_token(port, None);
    }

    pub fn start_local_api_server_with_token(&mut self, port: u16, custom_token: Option<String>) {
        let token = custom_token.unwrap_or_else(|| format!("russet_{}", std::process::id()));
        let state = ApiState::with_token_and_shared_engine(token.clone(), self.engine.clone());
        if let Some(ctx) = self.egui_ctx.clone() {
            state.set_change_listener(Arc::new(move || {
                ctx.request_repaint();
            }));
        }
        let shared_docs: Vec<(String, russet_core::Document)> = self
            .tabs
            .iter()
            .map(|t| (t.doc.name.clone(), t.doc.clone()))
            .collect();
        let st_c = state.clone();
        self.tokio_rt.block_on(async move {
            let mut map = st_c.documents.write().await;
            for (doc_id, doc) in shared_docs {
                map.insert(doc_id.clone(), ManagedDocument::new(doc_id, doc, true));
            }
        });
        let res = self.tokio_rt.block_on(bind_loopback(port, state.clone()));
        match res {
            Ok((addr, handle)) => {
                let url = format!("http://{addr}");
                self.status_message =
                    format!("Local API running at {url} (/studio/v1 & /studio/v2)");
                self.live_server = Some(LiveServerInfo {
                    url,
                    token,
                    state,
                    handle,
                });
            }
            Err(e) => {
                self.status_message = format!("Failed to bind local server: {e}");
            }
        }
    }

    /// Pulls live document edits executed via `/v1/documents/{id}/commands` straight onto the GPU viewport.
    fn sync_from_live_api(&mut self) {
        let Some(srv) = &self.live_server else {
            return;
        };
        let epoch = srv.state.change_epoch.load(Ordering::Acquire);
        if epoch == self.last_api_epoch {
            return;
        }
        self.last_api_epoch = epoch;
        let last_id = srv
            .state
            .last_changed_doc
            .lock()
            .ok()
            .and_then(|g| g.clone());
        if let Ok(docs) = srv.state.documents.try_read() {
            for (idx, tab) in self.tabs.iter_mut().enumerate() {
                if let Some(managed) = docs.get(&tab.doc.name) {
                    if managed.doc.revision != tab.doc.revision {
                        tab.doc = managed.doc.clone();
                        tab.history = managed.history.clone();
                        tab.dirty = true;
                    }
                    if last_id.as_deref() == Some(tab.doc.name.as_str()) {
                        self.active_tab = idx;
                    }
                }
            }
        }
    }

    pub fn apply_active_layer_op<F>(&mut self, label: impl Into<String>, f: F)
    where
        F: FnOnce(&ComputeEngine, &mut Surface),
    {
        self.cancel_dialog_preview();
        let label_str = label.into();
        let engine = self.engine.clone();
        let t0 = Instant::now();
        let mut applied = false;
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let target_id = tab
                .doc
                .active_layer_id
                .or_else(|| tab.doc.layers.last().map(|l| l.id));
            let sel = tab.doc.selection.clone();
            if let Some(lid) = target_id {
                if let Some(layer) = tab.doc.layer_mut(lid) {
                    if let Some(surf) = layer.raster_surface_mut() {
                        if let Some(mask) = sel {
                            let orig = surf.clone();
                            f(&engine, surf);
                            if orig.depth() == PixelDepth::U8
                                && surf.depth() == PixelDepth::U8
                                && orig.width() == mask.width
                                && orig.height() == mask.height
                            {
                                let ob = orig.bytes();
                                let nb = surf.bytes_mut();
                                for (idx, &cov) in mask.coverage.iter().enumerate() {
                                    if cov == 255 {
                                        continue;
                                    }
                                    let p = idx * 4;
                                    if cov == 0 {
                                        nb[p..p + 4].copy_from_slice(&ob[p..p + 4]);
                                    } else {
                                        let c = cov as u32;
                                        let inv = 255 - c;
                                        for ch in 0..4 {
                                            nb[p + ch] = ((nb[p + ch] as u32 * c
                                                + ob[p + ch] as u32 * inv
                                                + 127)
                                                / 255)
                                                as u8;
                                        }
                                    }
                                }
                            }
                        } else {
                            f(&engine, surf);
                        }
                        applied = true;
                    }
                }
            }
            if applied {
                tab.commit_state(label_str.clone());
            }
        }
        if applied {
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            self.status_message = format!(
                "{label_str}: {ms:.2} ms on {} [{}]",
                self.engine.device_name(),
                self.engine.kind().label()
            );
        }
    }

    pub fn repeat_last_filter(&mut self) {
        if let Some((name, f)) = self.last_filter.clone() {
            self.apply_active_layer_op(format!("Repeat {name}"), move |eng, s| f(eng, s));
        }
    }

    /// Live non-destructive canvas preview for Adjustment / Filter / Distortion dialogs.
    pub fn preview_active_layer_op<F>(&mut self, f: F)
    where
        F: FnOnce(&ComputeEngine, &mut Surface),
    {
        if !self.dialog_preview_enabled {
            self.cancel_dialog_preview();
            return;
        }
        let tab_idx = self.active_tab;
        let engine = self.engine.clone();
        let Some(tab) = self.tabs.get_mut(tab_idx) else {
            return;
        };
        let Some(lid) = tab
            .doc
            .active_layer_id
            .or_else(|| tab.doc.layers.last().map(|l| l.id))
        else {
            return;
        };

        // Snapshot original layer surface once per dialog session
        let need_backup = match &self.dialog_preview_backup {
            Some((bi, blid, _)) => *bi != tab_idx || *blid != lid,
            None => true,
        };
        if need_backup {
            if let Some(orig) = tab.doc.layer(lid).and_then(|l| l.raster_surface()).cloned() {
                self.dialog_preview_backup = Some((tab_idx, lid, orig));
            } else {
                return;
            }
        }

        let Some((_, _, orig)) = self.dialog_preview_backup.as_ref() else {
            return;
        };
        let mut work = orig.clone();
        let sel = tab.doc.selection.clone();
        f(&engine, &mut work);
        if let Some(mask) = sel {
            if orig.depth() == PixelDepth::U8
                && work.depth() == PixelDepth::U8
                && orig.width() == mask.width
                && orig.height() == mask.height
            {
                let ob = orig.bytes();
                let nb = work.bytes_mut();
                for (idx, &cov) in mask.coverage.iter().enumerate() {
                    if cov == 255 {
                        continue;
                    }
                    let p = idx * 4;
                    if cov == 0 {
                        nb[p..p + 4].copy_from_slice(&ob[p..p + 4]);
                    } else {
                        let c = cov as u32;
                        let inv = 255 - c;
                        for ch in 0..4 {
                            nb[p + ch] = ((nb[p + ch] as u32 * c + ob[p + ch] as u32 * inv + 127)
                                / 255) as u8;
                        }
                    }
                }
            }
        }
        if let Some(layer) = tab.doc.layer_mut(lid) {
            if let LayerContent::Raster(s) = &mut layer.content {
                *s = Arc::new(work);
            }
        }
        tab.doc.revision += 1;
    }

    /// Restores the pre-preview layer surface when canceling a dialog or unchecking Preview.
    pub fn cancel_dialog_preview(&mut self) {
        if let Some((tab_idx, lid, orig)) = self.dialog_preview_backup.take() {
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                if let Some(layer) = tab.doc.layer_mut(lid) {
                    if let LayerContent::Raster(s) = &mut layer.content {
                        *s = Arc::new(orig);
                    }
                }
                tab.doc.revision += 1;
            }
        }
    }

    /// Begins interactive Free Transform (`⌘T`) on the active raster layer.
    pub fn start_free_transform(&mut self) {
        if self.free_transform.is_some() {
            return;
        }
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let Some(lid) = tab
            .doc
            .active_layer_id
            .or_else(|| tab.doc.layers.last().map(|l| l.id))
        else {
            return;
        };
        let Some(layer) = tab.doc.layer(lid) else {
            return;
        };
        if layer.locks.lock_all || layer.locks.lock_image_pixels || layer.locks.lock_position {
            self.status_message = "Active layer is locked — unlock before Free Transform".into();
            return;
        }
        let Some(orig) = layer.raster_surface().cloned() else {
            self.status_message = "Select a raster layer for Free Transform".into();
            return;
        };
        self.free_transform = Some(FreeTransformState {
            layer_id: lid,
            orig_surface: orig,
            orig_offset_x: layer.offset_x,
            orig_offset_y: layer.offset_y,
            scale_x: 1.0,
            scale_y: 1.0,
            angle_deg: 0.0,
            dx: 0.0,
            dy: 0.0,
        });
        self.status_message =
            "Free Transform active — adjust W/H/Angle/XY or drag, Enter to commit, Esc to cancel"
                .into();
    }

    /// Live bilinear-resamples the Free Transform preview onto the active layer.
    pub fn update_free_transform_preview(&mut self) {
        let Some(ft) = self.free_transform.as_ref() else {
            return;
        };
        let sx = ft.scale_x.clamp(0.05, 8.0);
        let sy = ft.scale_y.clamp(0.05, 8.0);
        let rad = ft.angle_deg.to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        let src = &ft.orig_surface;
        let (sw, sh) = (src.width(), src.height());
        let scx = sw as f32 * 0.5;
        let scy = sh as f32 * 0.5;

        // Compute rotated/scaled bounding box
        let corners = [
            (-scx * sx, -scy * sy),
            (scx * sx, -scy * sy),
            (scx * sx, scy * sy),
            (-scx * sx, scy * sy),
        ];
        let mut max_rx = 1.0f32;
        let mut max_ry = 1.0f32;
        for (cx, cy) in corners {
            let rx = (cx * cos_a - cy * sin_a).abs();
            let ry = (cx * sin_a + cy * cos_a).abs();
            max_rx = max_rx.max(rx);
            max_ry = max_ry.max(ry);
        }
        let dw = ((max_rx * 2.0).ceil() as u32).clamp(1, 8192);
        let dh = ((max_ry * 2.0).ceil() as u32).clamp(1, 8192);
        let dcx = dw as f32 * 0.5;
        let dcy = dh as f32 * 0.5;

        let mut dst = Surface::new(dw, dh);
        let src8 = if src.depth() == PixelDepth::U8 {
            src.clone()
        } else {
            src.converted(PixelDepth::U8, ColorEncoding::SRgb)
        };
        let sbytes = src8.bytes();
        let dbytes = dst.bytes_mut();
        let sw_i = sw as i32;
        let sh_i = sh as i32;

        for y in 0..dh {
            let ry = y as f32 + 0.5 - dcy;
            for x in 0..dw {
                let rx = x as f32 + 0.5 - dcx;
                // Inverse rotation + inverse scale
                let ux = (rx * cos_a + ry * sin_a) / sx + scx - 0.5;
                let uy = (-rx * sin_a + ry * cos_a) / sy + scy - 0.5;
                let ix = ux.floor() as i32;
                let iy = uy.floor() as i32;
                if ix < -1 || iy < -1 || ix >= sw_i || iy >= sh_i {
                    continue;
                }
                let fx = ux - ix as f32;
                let fy = uy - iy as f32;
                let sample = |px: i32, py: i32| -> [f32; 4] {
                    if px < 0 || py < 0 || px >= sw_i || py >= sh_i {
                        return [0.0; 4];
                    }
                    let idx = ((py as u32 * sw + px as u32) * 4) as usize;
                    [
                        sbytes[idx] as f32,
                        sbytes[idx + 1] as f32,
                        sbytes[idx + 2] as f32,
                        sbytes[idx + 3] as f32,
                    ]
                };
                let c00 = sample(ix, iy);
                let c10 = sample(ix + 1, iy);
                let c01 = sample(ix, iy + 1);
                let c11 = sample(ix + 1, iy + 1);
                let out_i = ((y * dw + x) * 4) as usize;
                for ch in 0..4 {
                    let top = c00[ch] * (1.0 - fx) + c10[ch] * fx;
                    let bot = c01[ch] * (1.0 - fx) + c11[ch] * fx;
                    dbytes[out_i + ch] =
                        (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8;
                }
            }
        }

        let new_ox = ft.orig_offset_x + ft.dx.round() as i32 + (scx - dcx).round() as i32;
        let new_oy = ft.orig_offset_y + ft.dy.round() as i32 + (scy - dcy).round() as i32;
        let lid = ft.layer_id;
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if let Some(layer) = tab.doc.layer_mut(lid) {
                if let LayerContent::Raster(s) = &mut layer.content {
                    *s = Arc::new(dst);
                }
                layer.offset_x = new_ox;
                layer.offset_y = new_oy;
            }
            tab.doc.revision += 1;
        }
    }

    pub fn commit_free_transform(&mut self) {
        if self.free_transform.is_none() {
            return;
        }
        self.update_free_transform_preview();
        self.free_transform = None;
        if let Some(tab) = self.active_tab_mut() {
            tab.commit_state("Free Transform");
        }
        self.status_message = "Committed Free Transform".into();
    }

    pub fn cancel_free_transform(&mut self) {
        if let Some(ft) = self.free_transform.take() {
            if let Some(tab) = self.active_tab_mut() {
                if let Some(layer) = tab.doc.layer_mut(ft.layer_id) {
                    if let LayerContent::Raster(s) = &mut layer.content {
                        *s = Arc::new(ft.orig_surface);
                    }
                    layer.offset_x = ft.orig_offset_x;
                    layer.offset_y = ft.orig_offset_y;
                }
                tab.doc.revision += 1;
            }
            self.status_message = "Canceled Free Transform".into();
        }
    }

    pub fn open_new_document_dialog(&mut self) {
        let cb_dims = read_clipboard_image().map(|s| (s.width(), s.height()));
        let (w, h, paste_cb) = match cb_dims {
            Some((cw, ch)) => (cw, ch, true),
            None => (1920, 1080, false),
        };
        let idx = self.tabs.len() + 1;
        self.dialog = Some(ActiveDialog::NewDocument {
            name: format!("Untitled-{idx}"),
            width: w,
            height: h,
            dpi: 72.0,
            depth: PixelDepth::U8,
            background: NewDocBackground::Transparent,
            custom_bg: self.bg_color,
            clipboard_dims: cb_dims,
            paste_clipboard_on_create: paste_cb,
        });
    }

    pub fn new_from_clipboard(&mut self) {
        if let Some(cb) = read_clipboard_image() {
            let (w, h) = (cb.width(), cb.height());
            let mut doc =
                russet_core::Document::new(format!("Clipboard-{}", self.tabs.len() + 1), w, h);
            doc.add_background_layer(cb);
            self.open_new_tab(DesktopDoc::new(doc, None));
            self.status_message = format!("Created document from Clipboard ({w}×{h})");
        } else {
            self.status_message = "No image found on OS clipboard".into();
        }
    }

    pub fn open_file_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .add_filter(
                "Supported Images & Documents",
                &[
                    "png", "jpg", "jpeg", "webp", "tif", "tiff", "psd", "psb", "exr", "jxl", "dng",
                    "cr2", "cr3", "nef", "arw", "orf", "raf", "rw2", "pef", "srw", "photato",
                    "russet", "bmp", "gif", "tga", "qoi", "hdr", "ico",
                ],
            )
            .pick_files();
        if let Some(paths) = picked {
            let t0 = Instant::now();
            let mut opened = 0usize;
            let mut failed = 0usize;
            let mut last_single_msg = String::new();
            let mut last_err = String::new();
            for path in paths {
                match open_document(&path) {
                    Ok(doc) => {
                        let (w, h, layers) = (doc.width, doc.height, doc.layers.len());
                        self.open_new_tab(DesktopDoc::new(doc, Some(path.clone())));
                        opened += 1;
                        last_single_msg = format!(
                            "Opened {} ({w}×{h}, {layers} layers) in {:.1} ms",
                            path.file_name().unwrap_or_default().to_string_lossy(),
                            t0.elapsed().as_secs_f64() * 1000.0
                        );
                    }
                    Err(e) => {
                        failed += 1;
                        last_err = format!("{e}");
                    }
                }
            }
            if opened == 1 && failed == 0 {
                self.status_message = last_single_msg;
            } else if opened > 0 && failed == 0 {
                self.status_message = format!(
                    "Opened {opened} documents in {:.1} ms",
                    t0.elapsed().as_secs_f64() * 1000.0
                );
            } else if opened > 0 {
                self.status_message =
                    format!("Opened {opened} documents ({failed} failed: {last_err})");
            } else if failed > 0 {
                self.status_message = format!("Open failed: {last_err}");
            }
        }
    }

    pub fn place_embedded_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .add_filter(
                "Images",
                &[
                    "png", "jpg", "jpeg", "webp", "tif", "tiff", "psd", "exr", "bmp",
                ],
            )
            .pick_file();
        if let Some(path) = picked {
            match open_document(&path) {
                Ok(src_doc) => {
                    if let Ok(flat) = composite_document(&src_doc) {
                        let name = path
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string();
                        if let Some(tab) = self.active_tab_mut() {
                            tab.doc.add_raster_layer(name.clone(), flat, None);
                            tab.commit_state(format!("Place Embedded: {name}"));
                            self.status_message = format!("Placed {name} as new layer");
                        }
                    }
                }
                Err(e) => self.status_message = format!("Place Embedded failed: {e}"),
            }
        }
    }

    pub fn request_close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        if self.tabs[idx].dirty {
            self.pending_close_confirm = Some(PendingCloseAction::CloseTab(idx));
        } else {
            self.force_close_tab(idx);
        }
    }

    pub fn force_close_tab(&mut self, idx: usize) {
        if idx < self.tabs.len() {
            self.tabs.remove(idx);
            if self.tabs.is_empty() {
                self.active_tab = 0;
            } else if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            } else if idx < self.active_tab {
                self.active_tab = self.active_tab.saturating_sub(1);
            }
            self.status_message = "Closed document".into();
        }
    }

    pub fn close_active_tab(&mut self) {
        if !self.tabs.is_empty() {
            self.request_close_tab(self.active_tab);
        }
    }

    pub fn close_other_tabs(&mut self) {
        if self.tabs.len() <= 1 {
            return;
        }
        let any_dirty = self
            .tabs
            .iter()
            .enumerate()
            .any(|(i, t)| i != self.active_tab && t.dirty);
        if any_dirty {
            self.pending_close_confirm = Some(PendingCloseAction::CloseOthers(self.active_tab));
        } else {
            let keep = self.tabs.remove(self.active_tab);
            self.tabs.clear();
            self.tabs.push(keep);
            self.active_tab = 0;
        }
    }

    pub fn close_all_tabs(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        if self.tabs.iter().any(|t| t.dirty) {
            self.pending_close_confirm = Some(PendingCloseAction::CloseAll);
        } else {
            self.tabs.clear();
            self.active_tab = 0;
        }
    }

    pub fn request_quit(&mut self, ctx: &egui::Context) {
        if self.tabs.iter().any(|t| t.dirty) {
            self.pending_close_confirm = Some(PendingCloseAction::Quit);
        } else {
            self.allow_close_now = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    pub fn float_tab(&mut self, idx: usize) {
        if let Some(tab) = self.tabs.get_mut(idx) {
            tab.floating = true;
            tab.last_window_level = None;
            self.active_tab = idx;
            self.status_message = format!("Floated '{}' in window", tab.doc.name);
        }
    }

    pub fn float_active_tab(&mut self) {
        if !self.tabs.is_empty() {
            self.float_tab(self.active_tab);
        }
    }

    pub fn float_all_tabs(&mut self) {
        for tab in &mut self.tabs {
            tab.floating = true;
            tab.last_window_level = None;
        }
        self.status_message = "Floated all documents in windows".into();
    }

    pub fn consolidate_all_tabs(&mut self) {
        for tab in &mut self.tabs {
            tab.floating = false;
            tab.last_window_level = None;
        }
        self.status_message = "Consolidated all windows to tabs".into();
    }

    pub fn duplicate_tab(&mut self, idx: usize) {
        if let Some(src) = self.tabs.get(idx) {
            let mut doc = src.doc.clone();
            doc.name = format!("{} copy", doc.name);
            let mut copy = DesktopDoc::new(doc, None);
            copy.dirty = true;
            self.open_new_tab(copy);
            self.status_message = "Duplicated document".into();
        }
    }

    /// Saves a specific tab by index; returns `true` if saved cleanly (not canceled).
    pub fn save_tab_by_index(&mut self, idx: usize, save_as: bool) -> bool {
        let Some(existing_path) =
            self.tabs
                .get(idx)
                .map(|t| if save_as { None } else { t.file_path.clone() })
        else {
            return false;
        };
        let path = existing_path.or_else(|| {
            let default_name = self
                .tabs
                .get(idx)
                .map(|t| format!("{}.photato", t.doc.name))
                .unwrap_or_else(|| "Untitled.photato".into());
            rfd::FileDialog::new()
                .set_file_name(&default_name)
                .add_filter("Photato Native", &["photato"])
                .add_filter("Photoshop PSD", &["psd"])
                .add_filter("Photoshop PSB", &["psb"])
                .add_filter("PNG Image", &["png"])
                .add_filter("JPEG Image", &["jpg", "jpeg"])
                .add_filter("TIFF Image", &["tif", "tiff"])
                .add_filter("WebP Image", &["webp"])
                .save_file()
        });
        if let Some(path) = path {
            if let Some(tab) = self.tabs.get_mut(idx) {
                match save_document(&tab.doc, &path) {
                    Ok(()) => {
                        tab.file_path = Some(path.clone());
                        tab.dirty = false;
                        self.status_message = format!(
                            "Saved {}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        );
                        return true;
                    }
                    Err(e) => {
                        self.status_message = format!("Save error: {e}");
                        return false;
                    }
                }
            }
        }
        false
    }

    pub fn save_file_dialog(&mut self, save_as: bool) {
        let existing_path = if save_as {
            None
        } else {
            self.tabs
                .get(self.active_tab)
                .and_then(|t| t.file_path.clone())
        };
        let target = existing_path.or_else(|| {
            let default_name = self
                .tabs
                .get(self.active_tab)
                .map(|t| format!("{}.photato", t.doc.name))
                .unwrap_or_else(|| "Untitled.photato".into());
            rfd::FileDialog::new()
                .set_file_name(default_name)
                .add_filter("Photato / Russet Lossless", &["photato", "russet"])
                .add_filter("Photoshop PSD / PSB", &["psd", "psb"])
                .add_filter("PNG Image", &["png"])
                .add_filter("JPEG Image", &["jpg", "jpeg"])
                .add_filter("TIFF Image", &["tiff", "tif"])
                .add_filter("WebP Image", &["webp"])
                .add_filter("OpenEXR HDR", &["exr"])
                .add_filter("PDF Document", &["pdf"])
                .save_file()
        });
        if let Some(path) = target {
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                match save_document(&tab.doc, &path) {
                    Ok(()) => {
                        tab.file_path = Some(path.clone());
                        tab.dirty = false;
                        self.status_message = format!(
                            "Saved {}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        );
                    }
                    Err(e) => self.status_message = format!("Save failed: {e}"),
                }
            }
        }
    }

    pub fn open_camera_raw_dialog(&mut self) {
        self.dialog = Some(ActiveDialog::CameraRaw {
            temperature: 0.0,
            tint: 0.0,
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            clarity: 0.0,
            vibrance: 0.0,
            saturation: 0.0,
            vignette: 0.0,
            grain: 0.0,
        });
    }

    pub fn open_export_as_dialog(&mut self) {
        let (w, h) = self
            .tabs
            .get(self.active_tab)
            .map(|t| (t.doc.width, t.doc.height))
            .unwrap_or((1280, 800));
        self.dialog = Some(ActiveDialog::ExportAs {
            format_idx: 0,
            width: w,
            height: h,
            constrain: true,
            aspect: (w as f64) / (h.max(1) as f64),
            resample: russet_imaging::ResamplingMethod::Bicubic,
            jpeg_quality: 90,
            embed_srgb: true,
            estimated_bytes: None,
            last_sig: String::new(),
        });
    }

    pub fn quick_export_png(&mut self) {
        let default_name = self
            .tabs
            .get(self.active_tab)
            .map(|t| format!("{}.png", t.doc.name))
            .unwrap_or_else(|| "Untitled.png".into());
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(default_name)
            .add_filter("PNG Image", &["png"])
            .save_file()
        {
            if let Some(tab) = self.tabs.get(self.active_tab) {
                match save_document(&tab.doc, &path) {
                    Ok(()) => {
                        self.status_message = format!(
                            "Quick Exported PNG: {}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        );
                    }
                    Err(e) => self.status_message = format!("Export failed: {e}"),
                }
            }
        }
    }

    pub fn open_ai_studio_dialog(&mut self, provider: CloudImageProvider) {
        let key = self
            .credentials
            .get_api_key(provider)
            .ok()
            .flatten()
            .unwrap_or_default();
        self.dialog = Some(ActiveDialog::AiStudio {
            provider,
            base_url: provider.default_base_url().to_string(),
            model: "google/gemini-2.5-flash-image-preview".into(),
            api_key: key,
            prompt: String::new(),
            feather: 2.0,
            status: String::new(),
        });
    }

    pub fn open_layer_style_dialog(&mut self, stroke_default: bool) {
        let (ko, bi_b, bi_w) = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| {
                let aid = t.doc.active_layer_id?;
                let l = t.doc.layer(aid)?;
                let band = l
                    .blending
                    .blend_if
                    .map(|b| b.band(BlendIfChannel::Gray))
                    .unwrap_or_default();
                Some((
                    l.blending.knockout,
                    band.this_layer.black_start,
                    band.this_layer.white_end,
                ))
            })
            .unwrap_or((None, 0, 255));
        self.dialog = Some(ActiveDialog::LayerStyle {
            drop_shadow: !stroke_default,
            ds_distance: 8.0,
            ds_size: 10.0,
            ds_opacity: 0.75,
            inner_shadow: false,
            outer_glow: false,
            og_color: [255, 220, 120],
            color_overlay: false,
            co_color: self.fg_color,
            stroke: stroke_default,
            stroke_size: 4,
            stroke_pos: StrokePosition::Outside,
            stroke_color: self.fg_color,
            knockout: ko,
            blend_if_this_black: bi_b,
            blend_if_this_white: bi_w,
        });
    }

    pub fn copy_to_clipboard(&mut self) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let Ok(comp) = composite_document(&tab.doc) else {
            return;
        };
        let to_copy = if let Some(sel) = &tab.doc.selection {
            let mut min_x = sel.width;
            let mut min_y = sel.height;
            let mut max_x = 0u32;
            let mut max_y = 0u32;
            for y in 0..sel.height {
                for x in 0..sel.width {
                    if sel.coverage[(y * sel.width + x) as usize] > 0 {
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                }
            }
            if min_x <= max_x && min_y <= max_y {
                let cw = max_x - min_x + 1;
                let ch = max_y - min_y + 1;
                let mut cropped = Surface::new(cw, ch);
                for y in 0..ch {
                    for x in 0..cw {
                        let px = comp.get_pixel(min_x + x, min_y + y);
                        let cov = sel.coverage[((min_y + y) * sel.width + (min_x + x)) as usize];
                        let a = ((px[3] as u32 * cov as u32 + 127) / 255) as u8;
                        cropped.set_pixel(x, y, [px[0], px[1], px[2], a]);
                    }
                }
                cropped
            } else {
                comp
            }
        } else {
            comp
        };
        match write_clipboard_image(&to_copy) {
            Ok(()) => {
                self.status_message = format!(
                    "Copied {}×{} image to OS clipboard",
                    to_copy.width(),
                    to_copy.height()
                );
            }
            Err(e) => self.status_message = format!("Clipboard copy failed: {e}"),
        }
    }

    pub fn paste_from_clipboard(&mut self) {
        let Some(surf) = read_clipboard_image() else {
            self.status_message = "No image on OS clipboard".into();
            return;
        };
        let (w, h) = (surf.width(), surf.height());
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.doc.add_raster_layer("Pasted Layer", surf, None);
            tab.commit_state("Paste");
            self.status_message = format!("Pasted {w}×{h} image as new layer");
        }
    }

    pub fn clear_selection_or_layer(&mut self) {
        self.apply_active_layer_op("Clear", |_, s| {
            if s.depth() == PixelDepth::U8 {
                for px in s.bytes_mut().chunks_exact_mut(4) {
                    px[3] = 0;
                }
            }
        });
    }

    pub fn undo(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if let Some(prev) = tab.history.undo() {
                tab.doc = prev.clone();
                self.status_message = "Undo".into();
            }
        }
    }

    pub fn redo(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if let Some(next) = tab.history.redo() {
                tab.doc = next.clone();
                self.status_message = "Redo".into();
            }
        }
    }

    pub fn rotate_canvas(&mut self, degrees: i32) {
        if let Some(tab) = self.active_tab_mut() {
            let (ow, oh) = (tab.doc.width, tab.doc.height);
            let (nw, nh) = if degrees == 180 { (ow, oh) } else { (oh, ow) };
            for layer in &mut tab.doc.layers {
                if let LayerContent::Raster(s) = &mut layer.content {
                    let (sw, sh) = (s.width(), s.height());
                    let (rw, rh) = if degrees == 180 { (sw, sh) } else { (sh, sw) };
                    let mut dst = Surface::new_with_depth(rw, rh, s.depth(), s.color_encoding());
                    for y in 0..sh {
                        for x in 0..sw {
                            let (nx, ny) = match degrees {
                                90 => (sh - 1 - y, x),
                                -90 => (y, sw - 1 - x),
                                _ => (sw - 1 - x, sh - 1 - y),
                            };
                            dst.set_pixel_f32(nx, ny, s.get_pixel_f32(x, y));
                        }
                    }
                    *s = Arc::new(dst);
                }
            }
            tab.doc.width = nw;
            tab.doc.height = nh;
            tab.doc.selection = None;
            tab.commit_state(format!("Rotate {degrees}°"));
            self.status_message = format!("Rotated canvas {degrees}°");
        }
    }

    pub fn flip_document(&mut self, horizontal: bool) {
        if let Some(tab) = self.active_tab_mut() {
            for layer in &mut tab.doc.layers {
                if let LayerContent::Raster(s) = &mut layer.content {
                    let (sw, sh) = (s.width(), s.height());
                    let mut dst = Surface::new_with_depth(sw, sh, s.depth(), s.color_encoding());
                    for y in 0..sh {
                        for x in 0..sw {
                            let (nx, ny) = if horizontal {
                                (sw - 1 - x, y)
                            } else {
                                (x, sh - 1 - y)
                            };
                            dst.set_pixel_f32(nx, ny, s.get_pixel_f32(x, y));
                        }
                    }
                    *s = Arc::new(dst);
                }
            }
            let lbl = if horizontal {
                "Flip Horizontal"
            } else {
                "Flip Vertical"
            };
            tab.commit_state(lbl);
            self.status_message = lbl.into();
        }
    }

    pub fn set_document_mode(&mut self, mode: ColorMode) {
        if let Some(tab) = self.active_tab_mut() {
            tab.doc.color_mode = mode;
            for layer in &mut tab.doc.layers {
                if let LayerContent::Raster(s) = &mut layer.content {
                    *s = Arc::new(russet_imaging::convert_color_mode(
                        s,
                        mode,
                        russet_imaging::BitmapDitherMethod::FloydSteinberg,
                        256,
                        [180, 120, 60],
                    ));
                }
            }
            tab.commit_state(format!("Mode → {mode:?}"));
            self.status_message = format!("Converted document color mode to {mode:?}");
        }
    }

    pub fn set_document_depth(&mut self, depth: PixelDepth) {
        if let Some(tab) = self.active_tab_mut() {
            let enc = if depth == PixelDepth::F32 {
                ColorEncoding::LinearRgb
            } else {
                ColorEncoding::SRgb
            };
            tab.doc.depth = depth;
            tab.doc.color_encoding = enc;
            for layer in &mut tab.doc.layers {
                if let LayerContent::Raster(s) = &mut layer.content {
                    *s = Arc::new(s.converted(depth, enc));
                }
            }
            tab.commit_state(format!("Depth → {depth:?}"));
            self.status_message = format!("Converted document bit depth to {depth:?}");
        }
    }

    pub fn apply_auto_contrast(&mut self) {
        self.apply_active_layer_op("Auto Contrast", |eng, s| {
            if s.depth() == PixelDepth::U8 {
                let (mut lo, mut hi) = (255u8, 0u8);
                for px in s.bytes().chunks_exact(4) {
                    if px[3] > 0 {
                        let m = px[0].min(px[1]).min(px[2]);
                        let mx = px[0].max(px[1]).max(px[2]);
                        lo = lo.min(m);
                        hi = hi.max(mx);
                    }
                }
                if hi > lo {
                    let lut = build_levels_lut8(LevelsChannel {
                        input_black: lo,
                        input_white: hi,
                        gamma: 1.0,
                        output_black: 0,
                        output_white: 255,
                    });
                    eng.apply_lut_rgb8(s, &lut, &lut, &lut);
                }
            }
        });
    }

    /// Applies feathered Photoshop Patch Tool cloning between selection & dragged sample offset.
    pub fn apply_patch_blend(&mut self, dx: i32, dy: i32) {
        let source_mode = self.patch_source_mode;
        let sel_opt = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| t.doc.selection.clone());
        let Some(sel) = sel_opt else {
            return;
        };
        let (sw, sh) = (sel.width, sel.height);
        let mut mask_rgba = vec![0u8; (sw as usize) * (sh as usize) * 4];
        for (i, &c) in sel.coverage.iter().enumerate() {
            mask_rgba[i * 4] = c;
            mask_rgba[i * 4 + 1] = c;
            mask_rgba[i * 4 + 2] = c;
            mask_rgba[i * 4 + 3] = 255;
        }
        let Ok(mask_surf) = Surface::from_rgba8(sw, sh, mask_rgba) else {
            return;
        };
        let feathered = russet_imaging::feather_mask(&mask_surf, 4.0);
        self.apply_active_layer_op("Patch Tool", |_, s| {
            let orig = s.clone();
            let (w, h) = (s.width(), s.height());
            for y in 0..h.min(sh) {
                for x in 0..w.min(sw) {
                    let cov = feathered.get_pixel(x, y)[0];
                    if cov == 0 {
                        continue;
                    }
                    let (dst_x, dst_y, src_x, src_y) = if source_mode {
                        (x as i32, y as i32, x as i32 + dx, y as i32 + dy)
                    } else {
                        (x as i32 + dx, y as i32 + dy, x as i32, y as i32)
                    };
                    if dst_x >= 0
                        && dst_y >= 0
                        && (dst_x as u32) < w
                        && (dst_y as u32) < h
                        && src_x >= 0
                        && src_y >= 0
                        && (src_x as u32) < w
                        && (src_y as u32) < h
                    {
                        let sp = orig.get_pixel(src_x as u32, src_y as u32);
                        let dp = orig.get_pixel(dst_x as u32, dst_y as u32);
                        let a = cov as f32 / 255.0;
                        let inv = 1.0 - a;
                        s.set_pixel(
                            dst_x as u32,
                            dst_y as u32,
                            [
                                (sp[0] as f32 * a + dp[0] as f32 * inv).round() as u8,
                                (sp[1] as f32 * a + dp[1] as f32 * inv).round() as u8,
                                (sp[2] as f32 * a + dp[2] as f32 * inv).round() as u8,
                                (sp[3] as f32 * a + dp[3] as f32 * inv).round() as u8,
                            ],
                        );
                    }
                }
            }
        });
    }

    /// Exports all Slice Tool rectangles as numbered PNGs into a user-selected directory.
    pub fn export_active_slices(&mut self) {
        let Some(dir) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let Ok(comp) = russet_imaging::composite_document(&tab.doc) else {
            return;
        };
        let mut count = 0usize;
        for (idx, &[sx, sy, sw, sh]) in tab.slices.iter().enumerate() {
            let mut sub = Surface::new(sw.max(1), sh.max(1));
            for y in 0..sh {
                for x in 0..sw {
                    if sx + x < comp.width() && sy + y < comp.height() {
                        sub.set_pixel(x, y, comp.get_pixel(sx + x, sy + y));
                    }
                }
            }
            if let Ok(bytes) =
                russet_io::encode_png(&sub, &russet_io::RasterEncodeOptions::default())
            {
                let out_path = dir.join(format!("slice_{:02}.png", idx + 1));
                if std::fs::write(out_path, bytes).is_ok() {
                    count += 1;
                }
            }
        }
        self.status_message = format!("Exported {count} slices to {}", dir.display());
    }

    /// Imports an image and clips it cleanly into the active Frame Tool rectangle or ellipse.
    pub fn place_image_in_active_frame(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Images",
                &[
                    "png", "jpg", "jpeg", "webp", "tif", "tiff", "bmp", "gif", "psd", "exr",
                ],
            )
            .pick_file()
        else {
            return;
        };
        let Ok(loaded) = open_document(&path) else {
            self.status_message = "Could not open image for Frame".into();
            return;
        };
        let Ok(src) = russet_imaging::composite_document(&loaded) else {
            return;
        };
        if let Some(tab) = self.active_tab_mut() {
            let Some(([fx, fy, fw, fh], ell)) = tab.frame_rect else {
                return;
            };
            let Ok(resized) = russet_imaging::resize(
                &src,
                fw.max(1),
                fh.max(1),
                russet_imaging::ResamplingMethod::Bicubic,
            ) else {
                return;
            };
            let (dw, dh) = (tab.doc.width, tab.doc.height);
            let mut layer_surf = Surface::new(dw, dh);
            let cx = fw as f32 * 0.5;
            let cy = fh as f32 * 0.5;
            for y in 0..fh {
                for x in 0..fw {
                    if ell {
                        let nx = (x as f32 + 0.5 - cx) / cx.max(1.0);
                        let ny = (y as f32 + 0.5 - cy) / cy.max(1.0);
                        if nx * nx + ny * ny > 1.0 {
                            continue;
                        }
                    }
                    if fx + x < dw && fy + y < dh {
                        layer_surf.set_pixel(fx + x, fy + y, resized.get_pixel(x, y));
                    }
                }
            }
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Framed Image");
            tab.doc
                .add_raster_layer(format!("Frame: {name}"), layer_surf, None);
            tab.frame_rect = None;
            tab.commit_state("Place Image in Frame");
            self.status_message = format!("Placed '{name}' inside Frame ({fw}×{fh})");
        }
    }

    /// Loads a `.cube` or `.3dl` 3D Color LUT file and applies tetrahedral color lookup to the active layer.
    pub fn apply_lut_file_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("3D/1D Color LUTs", &["cube", "3dl"])
            .pick_file()
        else {
            return;
        };
        let Ok(txt) = std::fs::read_to_string(&path) else {
            self.status_message = "Could not read LUT file".into();
            return;
        };
        let hint = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Color LUT");
        match russet_io::parse_lut_auto(&txt, hint) {
            Ok(lut) => {
                let title = lut.title().to_string();
                self.apply_active_layer_op(format!("Color Lookup ({title})"), |_, s| {
                    russet_io::apply_color_lut(s, &lut, 1.0);
                });
                self.status_message = format!("Applied Color Lookup LUT: {title}");
            }
            Err(e) => {
                self.status_message = format!("LUT parse failed: {e}");
            }
        }
    }

    /// Imports Adobe Photoshop presets (`.abr` brushes, `.grd` gradients, `.pat` patterns, `.aco`/`.ase` swatches).
    pub fn import_adobe_preset_dialog(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Adobe Photoshop Presets",
                &["abr", "grd", "pat", "aco", "ase"],
            )
            .pick_file()
        else {
            return;
        };
        let Ok(bytes) = std::fs::read(&path) else {
            self.status_message = "Could not read preset file".into();
            return;
        };
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "aco" => match russet_io::decode_aco(&bytes) {
                Ok(sw) => {
                    let n = sw.len();
                    self.swatches.extend(sw);
                    self.status_message = format!("Imported {n} swatches from .aco");
                }
                Err(e) => self.status_message = format!("ACO import error: {e}"),
            },
            "ase" => match russet_io::decode_ase(&bytes) {
                Ok(sw) => {
                    let n = sw.len();
                    self.swatches.extend(sw);
                    self.status_message = format!("Imported {n} swatches from .ase");
                }
                Err(e) => self.status_message = format!("ASE import error: {e}"),
            },
            "abr" => match russet_io::decode_abr(&bytes) {
                Ok(brushes) => {
                    if let Some(first) = brushes.first() {
                        self.brush.size = first.diameter.clamp(1.0, 500.0);
                        self.brush.hardness = first.hardness;
                        self.brush.spacing = first.spacing.clamp(0.05, 2.0);
                    }
                    self.status_message = format!(
                        "Imported {} Photoshop brush preset(s) from .abr",
                        brushes.len()
                    );
                }
                Err(e) => self.status_message = format!("ABR import error: {e}"),
            },
            "grd" => match russet_io::decode_grd(&bytes) {
                Ok(grads) => {
                    if let Some(first) = grads.first() {
                        if let (Some(a), Some(b)) = (first.stops.first(), first.stops.last()) {
                            self.fg_color = a.rgb;
                            self.bg_color = b.rgb;
                            self.color_hsv = rgb_to_hsv(a.rgb);
                        }
                    }
                    self.status_message =
                        format!("Imported {} Photoshop gradient(s) from .grd", grads.len());
                }
                Err(e) => self.status_message = format!("GRD import error: {e}"),
            },
            "pat" => match russet_io::decode_pat(&bytes) {
                Ok(pats) => {
                    self.status_message = format!(
                        "Imported {} Photoshop pattern tile(s) from .pat",
                        pats.len()
                    );
                }
                Err(e) => self.status_message = format!("PAT import error: {e}"),
            },
            _ => self.status_message = format!("Unsupported preset extension '.{ext}'"),
        }
    }

    pub fn crop_to_selection_or_rect(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let rect = tab.crop_rect.take().or_else(|| {
                tab.doc.selection.as_ref().and_then(|sel| {
                    let (mut x0, mut y0, mut x1, mut y1) = (sel.width, sel.height, 0u32, 0u32);
                    let mut any = false;
                    for y in 0..sel.height {
                        for x in 0..sel.width {
                            if sel.coverage[(y * sel.width + x) as usize] > 0 {
                                any = true;
                                x0 = x0.min(x);
                                y0 = y0.min(y);
                                x1 = x1.max(x);
                                y1 = y1.max(y);
                            }
                        }
                    }
                    any.then_some([x0, y0, (x1 - x0 + 1).max(1), (y1 - y0 + 1).max(1)])
                })
            });
            let Some([cx, cy, cw, ch]) = rect else {
                self.status_message =
                    "Drag with Crop or Marquee tool first to define crop bounds".into();
                return;
            };
            for layer in &mut tab.doc.layers {
                if let LayerContent::Raster(s) = &mut layer.content {
                    let mut cropped =
                        Surface::new_with_depth(cw, ch, s.depth(), s.color_encoding());
                    for y in 0..ch {
                        let sy = y as i32 + cy as i32 - layer.offset_y;
                        if sy < 0 || sy >= s.height() as i32 {
                            continue;
                        }
                        for x in 0..cw {
                            let sx = x as i32 + cx as i32 - layer.offset_x;
                            if sx < 0 || sx >= s.width() as i32 {
                                continue;
                            }
                            cropped.set_pixel_f32(x, y, s.get_pixel_f32(sx as u32, sy as u32));
                        }
                    }
                    layer.offset_x = 0;
                    layer.offset_y = 0;
                    *s = Arc::new(cropped);
                }
            }
            tab.doc.width = cw;
            tab.doc.height = ch;
            tab.doc.selection = None;
            tab.commit_state(format!("Crop ({cw}×{ch})"));
            self.status_message = format!("Cropped canvas to {cw}×{ch}");
        }
    }

    pub fn duplicate_active_document(&mut self) {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let mut copy = tab.doc.clone();
            copy.name = format!("{} copy", copy.name);
            self.open_new_tab(DesktopDoc::new(copy, None));
            self.status_message = "Duplicated document into new tab".into();
        }
    }

    pub fn add_new_raster_layer(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let s = Surface::new_with_depth(
                tab.doc.width,
                tab.doc.height,
                tab.doc.depth,
                tab.doc.color_encoding,
            );
            let idx = tab.doc.layers.len() + 1;
            tab.doc.add_raster_layer(format!("Layer {idx}"), s, None);
            tab.commit_state("New Layer");
        }
    }

    pub fn duplicate_active_layer(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let targets = tab.effective_selected_layer_ids();
            let created = tab.duplicate_layers_list(&targets);
            if !created.is_empty() {
                self.status_message = if created.len() > 1 {
                    format!("Duplicated {} layers", created.len())
                } else {
                    "Duplicated layer".into()
                };
            }
        }
    }

    pub fn delete_active_layer(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let targets: std::collections::HashSet<LayerId> =
                tab.effective_selected_layer_ids().into_iter().collect();
            if targets.is_empty() {
                return;
            }
            let count = targets.len();
            tab.doc.layers.retain(|l| !targets.contains(&l.id));
            if tab.doc.layers.is_empty() {
                let empty = Surface::new_with_depth(
                    tab.doc.width,
                    tab.doc.height,
                    tab.doc.depth,
                    tab.doc.color_encoding,
                );
                let nid = tab.doc.add_raster_layer("Layer 0", empty, None);
                tab.select_single_layer(nid, false);
            } else if let Some(last_id) = tab.doc.layers.last().map(|l| l.id) {
                tab.select_single_layer(last_id, false);
            }
            tab.commit_state(if count > 1 {
                format!("Delete {count} Layers")
            } else {
                "Delete Layer".into()
            });
            self.status_message = if count > 1 {
                format!("Deleted {count} layers")
            } else {
                "Deleted layer".into()
            };
        }
    }

    pub fn delete_hidden_or_empty_layers(&mut self, hidden_only: bool) {
        if let Some(tab) = self.active_tab_mut() {
            let before = tab.doc.layers.len();
            if hidden_only {
                tab.doc.layers.retain(|l| l.visible || l.is_background);
            } else {
                tab.doc.layers.retain(|l| {
                    if l.is_background {
                        return true;
                    }
                    match &l.content {
                        LayerContent::Raster(s) if s.depth() == PixelDepth::U8 => {
                            s.bytes().chunks_exact(4).any(|p| p[3] > 0)
                        }
                        _ => true,
                    }
                });
            }
            if tab.doc.layers.is_empty() {
                return;
            }
            let removed = before.saturating_sub(tab.doc.layers.len());
            tab.doc.active_layer_id = tab.doc.layers.last().map(|l| l.id);
            tab.commit_state(if hidden_only {
                "Delete Hidden Layers"
            } else {
                "Delete Empty Layers"
            });
            self.status_message = format!("Removed {removed} layer(s)");
        }
    }

    pub fn flatten_all_masks(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            for layer in &mut tab.doc.layers {
                if let Some(mask) = layer.mask.take() {
                    if let Some(surf) = layer.raster_surface_mut() {
                        if surf.depth() == PixelDepth::U8
                            && mask.depth() == PixelDepth::U8
                            && surf.width() == mask.width()
                            && surf.height() == mask.height()
                        {
                            let count = surf.pixel_count();
                            let mb = mask.bytes();
                            let sb = surf.bytes_mut();
                            for i in 0..count {
                                let p = i * 4;
                                sb[p + 3] = ((sb[p + 3] as u32 * mb[p] as u32 + 127) / 255) as u8;
                            }
                        }
                    }
                }
            }
            tab.commit_state("Flatten All Masks");
            self.status_message = "Flattened all layer masks".into();
        }
    }

    pub fn add_layer_mask(&mut self, hide_all: bool, from_selection: bool) {
        if let Some(tab) = self.active_tab_mut() {
            let (w, h) = (tab.doc.width, tab.doc.height);
            let sel = tab.doc.selection.clone();
            if let Some(aid) = tab.doc.active_layer_id {
                let mut mask_surf = if from_selection {
                    if let Some(s) = sel {
                        let mut ms = Surface::new(w, h);
                        let b = ms.bytes_mut();
                        for (idx, &cov) in s.coverage.iter().enumerate() {
                            let p = idx * 4;
                            if p + 3 < b.len() {
                                b[p] = cov;
                                b[p + 1] = cov;
                                b[p + 2] = cov;
                                b[p + 3] = 255;
                            }
                        }
                        ms
                    } else {
                        Surface::filled(w, h, [255, 255, 255, 255])
                    }
                } else if hide_all {
                    Surface::filled(w, h, [0, 0, 0, 255])
                } else {
                    Surface::filled(w, h, [255, 255, 255, 255])
                };
                let _ = &mut mask_surf;
                if let Some(l) = tab.doc.layer_mut(aid) {
                    l.mask = Some(Arc::new(mask_surf));
                }
                tab.commit_state("Add Layer Mask");
            }
        }
    }

    pub fn arrange_active_layer(&mut self, delta: i32) {
        if let Some(tab) = self.active_tab_mut() {
            let Some(aid) = tab.doc.active_layer_id else {
                return;
            };
            let Some(pos) = tab.doc.layers.iter().position(|l| l.id == aid) else {
                return;
            };
            let len = tab.doc.layers.len();
            let target = match delta {
                2 => len - 1,
                1 => (pos + 1).min(len - 1),
                -1 => pos.saturating_sub(1),
                _ => 0,
            };
            if target != pos {
                let item = tab.doc.layers.remove(pos);
                tab.doc.layers.insert(target, item);
                tab.commit_state("Arrange Layer");
            }
        }
    }

    pub fn merge_down_active(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let Some(aid) = tab.doc.active_layer_id else {
                return;
            };
            let Some(idx) = tab.doc.layers.iter().position(|l| l.id == aid) else {
                return;
            };
            if idx == 0 {
                return;
            }
            let lower = tab.doc.layers[idx - 1].clone();
            let upper = tab.doc.layers[idx].clone();
            let mut sub = russet_core::Document::new_with_format(
                "merge",
                tab.doc.width,
                tab.doc.height,
                tab.doc.color_mode,
                tab.doc.depth,
                tab.doc.color_encoding,
            );
            sub.layers = vec![lower, upper];
            if let Ok(merged) = composite_document(&sub) {
                tab.doc.layers[idx - 1].content = LayerContent::Raster(Arc::new(merged));
                tab.doc.layers[idx - 1].opacity = 1.0;
                tab.doc.layers[idx - 1].blend_mode = BlendMode::Normal;
                let kept_id = tab.doc.layers[idx - 1].id;
                tab.doc.layers.remove(idx);
                tab.select_single_layer(kept_id, false);
                tab.commit_state("Merge Down");
                self.status_message = "Merged layer down".into();
            }
        }
    }

    pub fn merge_visible_active(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            if let Ok(merged) = composite_document(&tab.doc) {
                tab.doc.layers.retain(|l| !l.visible);
                let id = tab.doc.add_raster_layer("Merged Visible", merged, None);
                tab.select_single_layer(id, false);
                tab.commit_state("Merge Visible");
                self.status_message = "Merged visible layers".into();
            }
        }
    }

    pub fn flatten_active_document(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            if let Ok(flat) = composite_document(&tab.doc) {
                tab.doc.layers.clear();
                tab.doc.add_background_layer(flat);
                tab.commit_state("Flatten Image");
            }
        }
    }

    pub fn add_text_layer(&mut self, text: &str, size_pt: f32) {
        let col = self.fg_color;
        let family = self.type_opts.font_family.clone();
        let align = self.type_opts.align;
        if let Some(tab) = self.active_tab_mut() {
            let (w, h) = (tab.doc.width, tab.doc.height);
            let mut surf = rasterize_truetype_text(
                w,
                h,
                (w / 10) as i32,
                (h / 2) as i32,
                text,
                &family,
                size_pt,
                align,
                col,
            );
            if !surf.bytes().chunks_exact(4).any(|p| p[3] > 0) {
                surf = rasterize_text_surface(
                    w,
                    h,
                    (w / 10) as i32,
                    (h / 2) as i32,
                    text,
                    size_pt,
                    col,
                );
            }
            tab.doc.add_raster_layer(format!("T: {text}"), surf, None);
            tab.commit_state("Add Type Layer");
        }
    }

    pub fn invert_selection(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(sel) = &tab.doc.selection {
                let inv = SelectionMask {
                    width: sel.width,
                    height: sel.height,
                    coverage: sel.coverage.iter().map(|&c| 255 - c).collect(),
                };
                tab.doc.selection = Some(Arc::new(inv));
            } else {
                tab.doc.selection =
                    Some(Arc::new(SelectionMask::full(tab.doc.width, tab.doc.height)));
            }
        }
    }

    pub fn fit_active_canvas(&mut self) {
        let fallback_vp = self.last_viewport_size;
        if let Some(tab) = self.active_tab_mut() {
            let vp = if tab.floating {
                tab.last_float_viewport_size.unwrap_or(fallback_vp)
            } else {
                fallback_vp
            };
            let zx = (vp.x - 48.0).max(64.0) / (tab.doc.width.max(1) as f32);
            let zy = (vp.y - 48.0).max(64.0) / (tab.doc.height.max(1) as f32);
            tab.zoom = zx.min(zy).clamp(0.05, 8.0);
            tab.pan = egui::Vec2::ZERO;
            tab.view_rotation_rad = 0.0;
        }
    }

    pub fn reset_view_rotation(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            tab.view_rotation_rad = 0.0;
            self.status_message = "Reset view rotation to 0°".into();
        }
    }

    pub fn align_active_layer(&mut self, kind: usize) {
        if let Some(tab) = self.active_tab_mut() {
            let (dw, dh) = (tab.doc.width as i32, tab.doc.height as i32);
            let Some(aid) = tab.doc.active_layer_id else {
                return;
            };
            if let Some(l) = tab.doc.layer_mut(aid) {
                if l.locks.lock_position || l.locks.lock_all {
                    self.status_message = "Layer position is locked".into();
                    return;
                }
                let (lw, lh) = l
                    .raster_surface()
                    .map(|s| (s.width() as i32, s.height() as i32))
                    .unwrap_or((dw, dh));
                match kind {
                    0 => l.offset_x = 0,
                    1 => l.offset_x = (dw - lw) / 2,
                    2 => l.offset_x = dw - lw,
                    3 => l.offset_y = 0,
                    4 => l.offset_y = (dh - lh) / 2,
                    _ => l.offset_y = dh - lh,
                }
            }
            tab.commit_state("Align Layer");
        }
    }

    fn combine_selection(&mut self, incoming: SelectionMask) {
        let mode = self.sel_opts.combine;
        self.combine_selection_with_mode(incoming, mode);
    }

    fn combine_selection_with_mode(&mut self, incoming: SelectionMask, mode: SelectionCombineMode) {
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

    fn stamp_tool_dab(&mut self, cx: f32, cy: f32) {
        let tool = self.tool;
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let Some(lid) = tab
            .doc
            .active_layer_id
            .or_else(|| tab.doc.layers.last().map(|l| l.id))
        else {
            return;
        };
        let sel = tab.doc.selection.clone();
        let editing_mask = tab.editing_mask;
        let history_src = if matches!(tool, ActiveTool::HistoryBrush | ActiveTool::ArtHistoryBrush)
        {
            tab.history.entries().first().and_then(|e| {
                e.document
                    .layer(lid)
                    .and_then(|l| l.raster_surface())
                    .cloned()
            })
        } else {
            None
        };
        let Some(layer) = tab.doc.layer_mut(lid) else {
            return;
        };
        if layer.locks.lock_image_pixels || layer.locks.lock_all {
            self.status_message = "Layer pixels are locked".into();
            return;
        }
        let lock_trans = !editing_mask && layer.locks.lock_transparent_pixels;
        let (ox, oy) = if editing_mask {
            (0.0, 0.0)
        } else {
            (layer.offset_x as f32, layer.offset_y as f32)
        };
        let surf: &mut Surface = if editing_mask {
            if let Some(m) = layer.mask.as_mut() {
                Arc::make_mut(m)
            } else {
                return;
            }
        } else if let Some(s) = layer.raster_surface_mut() {
            s
        } else {
            return;
        };
        if surf.depth() != PixelDepth::U8 {
            return;
        }
        let rad = (self.brush.size * 0.5).max(1.0);
        let lx = cx - ox;
        let ly = cy - oy;
        let dyn_spec = self.brush.dynamics;
        let use_deep_dynamics = !editing_mask
            && matches!(tool, ActiveTool::Brush | ActiveTool::MixerBrush)
            && (tool == ActiveTool::MixerBrush
                || dyn_spec.dual_brush_enabled
                || dyn_spec.scatter_amount > 0.01
                || dyn_spec.texture_enabled
                || dyn_spec.wet_edges
                || dyn_spec.mixer_enabled
                || dyn_spec.symmetry != russet_core::BrushSymmetryMode::Off);
        if use_deep_dynamics {
            let mut spec = dyn_spec;
            if tool == ActiveTool::MixerBrush {
                spec.mixer_enabled = true;
            }
            let pcol = Pixel::new(
                self.fg_color[0] as f32 / 255.0,
                self.fg_color[1] as f32 / 255.0,
                self.fg_color[2] as f32 / 255.0,
                1.0,
            );
            self.dab_counter = self.dab_counter.wrapping_add(1);
            russet_imaging::stamp_dynamic_brush_dab(
                surf,
                lx,
                ly,
                rad,
                self.brush.hardness.clamp(0.05, 1.0),
                (self.brush.opacity * self.brush.flow).clamp(0.01, 1.0),
                pcol,
                &spec,
                None,
                Some(&mut self.mixer_reservoir),
                self.dab_counter,
            );
            tab.doc.revision += 1;
            return;
        }
        let w = surf.width();
        let h = surf.height();
        let x0 = ((lx - rad).floor() as i32).max(0) as u32;
        let y0 = ((ly - rad).floor() as i32).max(0) as u32;
        let x1 = ((lx + rad).ceil() as i32).min(w as i32 - 1) as u32;
        let y1 = ((ly + rad).ceil() as i32).min(h as i32 - 1) as u32;
        let hard = if tool == ActiveTool::Pencil {
            1.0
        } else {
            self.brush.hardness.clamp(0.05, 1.0)
        };
        let col = if editing_mask {
            let g = if matches!(tool, ActiveTool::Eraser | ActiveTool::BackgroundEraser) {
                0u8
            } else {
                ((self.fg_color[0] as f32 * 0.299
                    + self.fg_color[1] as f32 * 0.587
                    + self.fg_color[2] as f32 * 0.114)
                    .round()
                    .clamp(0.0, 255.0)) as u8
            };
            [g, g, g]
        } else {
            self.fg_color
        };
        let op = (self.brush.opacity * self.brush.flow).clamp(0.01, 1.0);
        let blend_mode = if editing_mask {
            BlendMode::Normal
        } else {
            self.brush.blend_mode
        };
        let clone_off = self.clone_offset;

        // Smudge brush color pickup & carry
        if tool == ActiveTool::SmudgeBrush {
            let sx = lx.round().clamp(0.0, (w.saturating_sub(1)) as f32) as u32;
            let sy = ly.round().clamp(0.0, (h.saturating_sub(1)) as f32) as u32;
            let sp = surf.get_pixel(sx, sy);
            let cur_rgb = [sp[0] as f32, sp[1] as f32, sp[2] as f32];
            self.smudge_carry = Some(match self.smudge_carry {
                Some(prev) => [
                    prev[0] * 0.65 + cur_rgb[0] * 0.35,
                    prev[1] * 0.65 + cur_rgb[1] * 0.35,
                    prev[2] * 0.65 + cur_rgb[2] * 0.35,
                ],
                None => cur_rgb,
            });
        }
        let smudge_rgb = self.smudge_carry;
        let bg_erase_rgb = self.bg_eraser_sample_rgb;
        let bg_erase_tol = self.brush.bg_eraser_tolerance as i32;
        let dodge_range = self.brush.dodge_range;
        let pattern_idx = self.brush.pattern_idx;
        let bg_col = self.bg_color;
        self.dab_counter = self.dab_counter.wrapping_add(1);
        let dab_seed = self.dab_counter;

        // Snapshot patch for neighborhood brushes (Blur/Sharpen/Clone/Heal/Remove)
        let snap = if matches!(
            tool,
            ActiveTool::BlurBrush
                | ActiveTool::SharpenBrush
                | ActiveTool::CloneStamp
                | ActiveTool::SpotHealing
                | ActiveTool::Remove
                | ActiveTool::HealingBrush
        ) {
            Some(surf.clone())
        } else {
            None
        };

        // Precompute local neighborhood mean for HealingBrush seamless luminance/color transfer
        let heal_delta: Option<[f32; 3]> = if tool == ActiveTool::HealingBrush {
            if let (Some(src), Some((off_x, off_y))) = (&snap, clone_off) {
                let (mut dr, mut dg, mut db, mut sr, mut sg, mut sb, mut n) =
                    (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
                let step = (rad / 4.0).max(1.0) as u32;
                let mut py = y0;
                while py <= y1 {
                    let mut px = x0;
                    while px <= x1 {
                        let sx = (px as f32 + off_x).round() as i32;
                        let sy = (py as f32 + off_y).round() as i32;
                        if sx >= 0 && sy >= 0 && (sx as u32) < w && (sy as u32) < h {
                            let dp = src.get_pixel(px, py);
                            let sp = src.get_pixel(sx as u32, sy as u32);
                            dr += dp[0] as f32;
                            dg += dp[1] as f32;
                            db += dp[2] as f32;
                            sr += sp[0] as f32;
                            sg += sp[1] as f32;
                            sb += sp[2] as f32;
                            n += 1.0;
                        }
                        px = px.saturating_add(step);
                    }
                    py = py.saturating_add(step);
                }
                if n > 0.0 {
                    Some([(dr - sr) / n, (dg - sg) / n, (db - sb) / n])
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        // Precompute 8-compass perimeter ring samples outside the brush tip for Remove Tool diffusion
        let remove_ring: Vec<(f32, f32, [f32; 3])> = if tool == ActiveTool::Remove {
            if let Some(src) = &snap {
                let ring_r = rad + 3.0;
                (0..12)
                    .filter_map(|k| {
                        let ang = (k as f32) * std::f32::consts::TAU / 12.0;
                        let rx = (lx + ring_r * ang.cos()).round() as i32;
                        let ry = (ly + ring_r * ang.sin()).round() as i32;
                        if rx >= 0 && ry >= 0 && (rx as u32) < w && (ry as u32) < h {
                            let p = src.get_pixel(rx as u32, ry as u32);
                            Some((
                                rx as f32,
                                ry as f32,
                                [p[0] as f32, p[1] as f32, p[2] as f32],
                            ))
                        } else {
                            None
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        for y in y0..=y1 {
            for x in x0..=x1 {
                let dx = x as f32 + 0.5 - lx;
                let dy = y as f32 + 0.5 - ly;
                let d = (dx * dx + dy * dy).sqrt() / rad;
                if d >= 1.0 {
                    continue;
                }
                let falloff = if d <= hard {
                    1.0
                } else {
                    1.0 - (d - hard) / (1.0 - hard).max(1e-4)
                };
                let mut alpha = (falloff * op).clamp(0.0, 1.0);
                // Clip paint dab to active selection mask if present
                if let Some(m) = &sel {
                    let gx = (x as i32 + ox as i32) as u32;
                    let gy = (y as i32 + oy as i32) as u32;
                    if gx < m.width && gy < m.height {
                        let cov = m.coverage[(gy * m.width + gx) as usize];
                        if cov == 0 {
                            continue;
                        }
                        alpha *= cov as f32 / 255.0;
                    } else {
                        continue;
                    }
                }
                let cur = surf.get_pixel(x, y);
                if lock_trans && cur[3] == 0 {
                    continue;
                }

                if editing_mask {
                    let inv = 1.0 - alpha;
                    let v = (col[0] as f32 * alpha + cur[0] as f32 * inv).round() as u8;
                    surf.set_pixel(x, y, [v, v, v, 255]);
                    continue;
                }

                match tool {
                    ActiveTool::Eraser => {
                        if !lock_trans {
                            let na = ((cur[3] as f32) * (1.0 - alpha)).round() as u8;
                            surf.set_pixel(x, y, [cur[0], cur[1], cur[2], na]);
                        }
                    }
                    ActiveTool::BackgroundEraser => {
                        if !lock_trans {
                            let target = bg_erase_rgb.unwrap_or([cur[0], cur[1], cur[2]]);
                            let dist = (cur[0] as i32 - target[0] as i32)
                                .abs()
                                .max((cur[1] as i32 - target[1] as i32).abs())
                                .max((cur[2] as i32 - target[2] as i32).abs());
                            if dist <= bg_erase_tol.max(1) {
                                let edge_fade =
                                    1.0 - (dist as f32 / (bg_erase_tol.max(1) as f32 + 1.0)) * 0.35;
                                let na =
                                    ((cur[3] as f32) * (1.0 - alpha * edge_fade)).round() as u8;
                                surf.set_pixel(x, y, [cur[0], cur[1], cur[2], na]);
                            }
                        }
                    }
                    ActiveTool::Dodge => {
                        let lum =
                            (cur[0] as f32 * 0.299 + cur[1] as f32 * 0.587 + cur[2] as f32 * 0.114)
                                / 255.0;
                        let tone_w = match dodge_range {
                            0 => (1.0 - lum).powf(1.4),                // Shadows
                            2 => lum.powf(1.4),                        // Highlights
                            _ => 1.0 - (2.0 * lum - 1.0).abs() * 0.65, // Midtones
                        };
                        let k = 1.0 + 0.32 * alpha * tone_w.max(0.15);
                        surf.set_pixel(
                            x,
                            y,
                            [
                                (cur[0] as f32 * k).min(255.0) as u8,
                                (cur[1] as f32 * k).min(255.0) as u8,
                                (cur[2] as f32 * k).min(255.0) as u8,
                                cur[3],
                            ],
                        );
                    }
                    ActiveTool::Burn => {
                        let lum =
                            (cur[0] as f32 * 0.299 + cur[1] as f32 * 0.587 + cur[2] as f32 * 0.114)
                                / 255.0;
                        let tone_w = match dodge_range {
                            0 => (1.0 - lum).powf(1.4),
                            2 => lum.powf(1.4),
                            _ => 1.0 - (2.0 * lum - 1.0).abs() * 0.65,
                        };
                        let k = 1.0 - 0.28 * alpha * tone_w.max(0.15);
                        surf.set_pixel(
                            x,
                            y,
                            [
                                (cur[0] as f32 * k).max(0.0) as u8,
                                (cur[1] as f32 * k).max(0.0) as u8,
                                (cur[2] as f32 * k).max(0.0) as u8,
                                cur[3],
                            ],
                        );
                    }
                    ActiveTool::Sponge => {
                        let gray =
                            cur[0] as f32 * 0.299 + cur[1] as f32 * 0.587 + cur[2] as f32 * 0.114;
                        let t = 0.2 * alpha;
                        surf.set_pixel(
                            x,
                            y,
                            [
                                (cur[0] as f32 * (1.0 - t) + gray * t).round() as u8,
                                (cur[1] as f32 * (1.0 - t) + gray * t).round() as u8,
                                (cur[2] as f32 * (1.0 - t) + gray * t).round() as u8,
                                cur[3],
                            ],
                        );
                    }
                    ActiveTool::SmudgeBrush => {
                        if let Some(sc) = smudge_rgb {
                            let t = (alpha * 0.55).clamp(0.0, 1.0);
                            let inv = 1.0 - t;
                            surf.set_pixel(
                                x,
                                y,
                                [
                                    (sc[0] * t + cur[0] as f32 * inv).round() as u8,
                                    (sc[1] * t + cur[1] as f32 * inv).round() as u8,
                                    (sc[2] * t + cur[2] as f32 * inv).round() as u8,
                                    cur[3],
                                ],
                            );
                        }
                    }
                    ActiveTool::RedEye => {
                        let r = cur[0] as i32;
                        let g = cur[1] as i32;
                        let b = cur[2] as i32;
                        if r > g + 25 && r > b + 25 {
                            let neutral = ((g + b) as f32 * 0.42).clamp(0.0, 255.0);
                            let t = alpha.clamp(0.0, 1.0);
                            surf.set_pixel(
                                x,
                                y,
                                [
                                    (neutral * t + cur[0] as f32 * (1.0 - t)).round() as u8,
                                    (neutral * t + cur[1] as f32 * (1.0 - t)).round() as u8,
                                    (neutral * t + cur[2] as f32 * (1.0 - t)).round() as u8,
                                    cur[3],
                                ],
                            );
                        }
                    }
                    ActiveTool::HistoryBrush => {
                        if let Some(hsrc) = &history_src {
                            if x < hsrc.width() && y < hsrc.height() {
                                let hp = hsrc.get_pixel(x, y);
                                let inv = 1.0 - alpha;
                                surf.set_pixel(
                                    x,
                                    y,
                                    [
                                        (hp[0] as f32 * alpha + cur[0] as f32 * inv).round() as u8,
                                        (hp[1] as f32 * alpha + cur[1] as f32 * inv).round() as u8,
                                        (hp[2] as f32 * alpha + cur[2] as f32 * inv).round() as u8,
                                        (hp[3] as f32 * alpha + cur[3] as f32 * inv).round() as u8,
                                    ],
                                );
                            }
                        }
                    }
                    ActiveTool::ArtHistoryBrush => {
                        if let Some(hsrc) = &history_src {
                            // Painterly tight-curl dab sampling from initial history state
                            let phase = (dab_seed as f32) * 0.7 + d * 4.2;
                            let curl_x = (dx * 0.35 + phase.cos() * rad * 0.28).round() as i32;
                            let curl_y = (dy * 0.35 + phase.sin() * rad * 0.28).round() as i32;
                            let sx = (x as i32 + curl_x).clamp(0, hsrc.width() as i32 - 1) as u32;
                            let sy = (y as i32 + curl_y).clamp(0, hsrc.height() as i32 - 1) as u32;
                            let hp = hsrc.get_pixel(sx, sy);
                            // Bristle modulation across the elliptical stroke
                            let bristle = 0.65 + 0.35 * ((dx * 0.8 - dy * 0.5).sin().abs());
                            let t = (alpha * bristle).clamp(0.0, 1.0);
                            let inv = 1.0 - t;
                            surf.set_pixel(
                                x,
                                y,
                                [
                                    (hp[0] as f32 * t + cur[0] as f32 * inv).round() as u8,
                                    (hp[1] as f32 * t + cur[1] as f32 * inv).round() as u8,
                                    (hp[2] as f32 * t + cur[2] as f32 * inv).round() as u8,
                                    (hp[3] as f32 * t + cur[3] as f32 * inv).round() as u8,
                                ],
                            );
                        }
                    }
                    ActiveTool::ColorReplacement => {
                        let (nr, ng, nb) = blend_integer_rgb(
                            BlendMode::Color,
                            (cur[0] as i32, cur[1] as i32, cur[2] as i32),
                            (col[0] as i32, col[1] as i32, col[2] as i32),
                            255,
                        );
                        let inv = 1.0 - alpha;
                        surf.set_pixel(
                            x,
                            y,
                            [
                                (nr as f32 * alpha + cur[0] as f32 * inv).round() as u8,
                                (ng as f32 * alpha + cur[1] as f32 * inv).round() as u8,
                                (nb as f32 * alpha + cur[2] as f32 * inv).round() as u8,
                                cur[3],
                            ],
                        );
                    }
                    ActiveTool::BlurBrush | ActiveTool::SpotHealing => {
                        if let Some(src) = &snap {
                            let (mut sr, mut sg, mut sb, mut n) = (0u32, 0u32, 0u32, 0u32);
                            let krad = if tool == ActiveTool::SpotHealing {
                                2
                            } else {
                                1
                            };
                            for oy2 in -krad..=krad {
                                for ox2 in -krad..=krad {
                                    let nx = (x as i32 + ox2).clamp(0, w as i32 - 1) as u32;
                                    let ny = (y as i32 + oy2).clamp(0, h as i32 - 1) as u32;
                                    let p = src.get_pixel(nx, ny);
                                    sr += p[0] as u32;
                                    sg += p[1] as u32;
                                    sb += p[2] as u32;
                                    n += 1;
                                }
                            }
                            let t = alpha * 0.65;
                            surf.set_pixel(
                                x,
                                y,
                                [
                                    ((sr as f32 / n as f32) * t + cur[0] as f32 * (1.0 - t)) as u8,
                                    ((sg as f32 / n as f32) * t + cur[1] as f32 * (1.0 - t)) as u8,
                                    ((sb as f32 / n as f32) * t + cur[2] as f32 * (1.0 - t)) as u8,
                                    cur[3],
                                ],
                            );
                        }
                    }
                    ActiveTool::Remove => {
                        // Inverse-distance weighted perimeter-ring diffusion inpainting (object removal)
                        if !remove_ring.is_empty() {
                            let (mut wr, mut wg, mut wb, mut wsum) =
                                (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                            for &(rx, ry, rgb) in &remove_ring {
                                let d2 = (x as f32 - rx).powi(2) + (y as f32 - ry).powi(2) + 1.0;
                                let wt = 1.0 / d2;
                                wr += rgb[0] * wt;
                                wg += rgb[1] * wt;
                                wb += rgb[2] * wt;
                                wsum += wt;
                            }
                            if wsum > 0.0 {
                                let ir = wr / wsum;
                                let ig = wg / wsum;
                                let ib = wb / wsum;
                                let inv = 1.0 - alpha;
                                surf.set_pixel(
                                    x,
                                    y,
                                    [
                                        (ir * alpha + cur[0] as f32 * inv).round().clamp(0.0, 255.0)
                                            as u8,
                                        (ig * alpha + cur[1] as f32 * inv).round().clamp(0.0, 255.0)
                                            as u8,
                                        (ib * alpha + cur[2] as f32 * inv).round().clamp(0.0, 255.0)
                                            as u8,
                                        cur[3],
                                    ],
                                );
                            }
                        }
                    }
                    ActiveTool::HealingBrush => {
                        // Luminance & color-matched seamless patch transfer from Alt-click clone source
                        if let (Some(src), Some((off_x, off_y))) = (&snap, clone_off) {
                            let sx = (x as f32 + off_x).round() as i32;
                            let sy = (y as f32 + off_y).round() as i32;
                            if sx >= 0 && sy >= 0 && (sx as u32) < w && (sy as u32) < h {
                                let sp = src.get_pixel(sx as u32, sy as u32);
                                let delta = heal_delta.unwrap_or([0.0, 0.0, 0.0]);
                                let hr = (sp[0] as f32 + delta[0]).clamp(0.0, 255.0);
                                let hg = (sp[1] as f32 + delta[1]).clamp(0.0, 255.0);
                                let hb = (sp[2] as f32 + delta[2]).clamp(0.0, 255.0);
                                let inv = 1.0 - alpha;
                                surf.set_pixel(
                                    x,
                                    y,
                                    [
                                        (hr * alpha + cur[0] as f32 * inv).round() as u8,
                                        (hg * alpha + cur[1] as f32 * inv).round() as u8,
                                        (hb * alpha + cur[2] as f32 * inv).round() as u8,
                                        cur[3],
                                    ],
                                );
                            }
                        }
                    }
                    ActiveTool::PatternStamp => {
                        // Seamless procedural tiled pattern in document space
                        let gx = x.wrapping_add(ox as u32);
                        let gy = y.wrapping_add(oy as u32);
                        let pat_fg = match pattern_idx % 4 {
                            0 => ((gx / 12) + (gy / 12)).is_multiple_of(2),
                            1 => ((gx + gy) % 16) < 8,
                            2 => (gx % 16 < 4) || (gy % 16 < 4),
                            _ => {
                                let px = (gx % 16) as f32 - 8.0;
                                let py = (gy % 16) as f32 - 8.0;
                                px * px + py * py <= 20.0
                            }
                        };
                        let pc = if pat_fg { col } else { bg_col };
                        let inv = 1.0 - alpha;
                        surf.set_pixel(
                            x,
                            y,
                            [
                                (pc[0] as f32 * alpha + cur[0] as f32 * inv).round() as u8,
                                (pc[1] as f32 * alpha + cur[1] as f32 * inv).round() as u8,
                                (pc[2] as f32 * alpha + cur[2] as f32 * inv).round() as u8,
                                cur[3].max((alpha * 255.0).round() as u8),
                            ],
                        );
                    }
                    ActiveTool::SharpenBrush => {
                        if let Some(src) = &snap {
                            let c = src.get_pixel(x, y);
                            let l = src.get_pixel(x.saturating_sub(1), y);
                            let r = src.get_pixel((x + 1).min(w - 1), y);
                            let u = src.get_pixel(x, y.saturating_sub(1));
                            let d2 = src.get_pixel(x, (y + 1).min(h - 1));
                            let mut out = cur;
                            let t = alpha * 0.35;
                            for ch in 0..3 {
                                let avg =
                                    (l[ch] as f32 + r[ch] as f32 + u[ch] as f32 + d2[ch] as f32)
                                        * 0.25;
                                let sharp =
                                    (c[ch] as f32 + (c[ch] as f32 - avg) * 1.5).clamp(0.0, 255.0);
                                out[ch] = (sharp * t + cur[ch] as f32 * (1.0 - t)).round() as u8;
                            }
                            surf.set_pixel(x, y, out);
                        }
                    }
                    ActiveTool::CloneStamp => {
                        if let (Some(src), Some((off_x, off_y))) = (&snap, clone_off) {
                            let sx = (x as f32 + off_x).round() as i32;
                            let sy = (y as f32 + off_y).round() as i32;
                            if sx >= 0 && sy >= 0 && (sx as u32) < w && (sy as u32) < h {
                                let sp = src.get_pixel(sx as u32, sy as u32);
                                let inv = 1.0 - alpha;
                                let na = if lock_trans {
                                    cur[3]
                                } else {
                                    cur[3].max(sp[3])
                                };
                                surf.set_pixel(
                                    x,
                                    y,
                                    [
                                        (sp[0] as f32 * alpha + cur[0] as f32 * inv).round() as u8,
                                        (sp[1] as f32 * alpha + cur[1] as f32 * inv).round() as u8,
                                        (sp[2] as f32 * alpha + cur[2] as f32 * inv).round() as u8,
                                        na,
                                    ],
                                );
                            }
                        }
                    }
                    _ => {
                        let (br, bg, bb) = if blend_mode == BlendMode::Normal || cur[3] == 0 {
                            (col[0] as i32, col[1] as i32, col[2] as i32)
                        } else {
                            blend_integer_rgb(
                                blend_mode,
                                (cur[0] as i32, cur[1] as i32, cur[2] as i32),
                                (col[0] as i32, col[1] as i32, col[2] as i32),
                                255,
                            )
                        };
                        let inv = 1.0 - alpha;
                        let nr = (br as f32 * alpha + cur[0] as f32 * inv).round() as u8;
                        let ng = (bg as f32 * alpha + cur[1] as f32 * inv).round() as u8;
                        let nb = (bb as f32 * alpha + cur[2] as f32 * inv).round() as u8;
                        let na = if lock_trans {
                            cur[3]
                        } else {
                            (255.0 * alpha + cur[3] as f32 * inv).min(255.0).round() as u8
                        };
                        surf.set_pixel(x, y, [nr, ng, nb, na]);
                    }
                }
            }
        }
        tab.doc.revision += 1;
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        self.handle_shortcuts_inner(ctx, None, None);
    }

    fn handle_shortcuts_inner(
        &mut self,
        ctx: &egui::Context,
        deferred_close: Option<&mut Option<usize>>,
        viewport_tab_idx: Option<usize>,
    ) {
        if self.pending_close_confirm.is_some() {
            return;
        }
        let (cmd, shift, ctrl, alt) = ctx.input(|i| {
            (
                i.modifiers.command,
                i.modifiers.shift,
                i.modifiers.ctrl,
                i.modifiers.alt,
            )
        });
        // Adobe Photoshop: Allow canvas zoom shortcuts (Cmd+, Cmd-, Cmd+0, Cmd+1)
        // even while a filter/adjustment dialog is open so users can inspect Live Preview!
        if self.dialog.is_some() {
            if cmd && ctx.input(|i| i.key_pressed(egui::Key::Num0)) {
                self.fit_active_canvas();
            } else if cmd
                && ctx.input(|i| i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals))
            {
                if let Some(tab) = self.active_tab_mut() {
                    tab.zoom = (tab.zoom * 1.25).min(32.0);
                }
            } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::Minus)) {
                if let Some(tab) = self.active_tab_mut() {
                    tab.zoom = (tab.zoom / 1.25).max(0.05);
                }
            } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::Num1)) {
                if let Some(tab) = self.active_tab_mut() {
                    tab.zoom = 1.0;
                    tab.pan = egui::Vec2::ZERO;
                }
            }
            return;
        }
        if cmd && ctx.input(|i| i.key_pressed(egui::Key::N)) {
            if shift {
                self.add_new_raster_layer();
            } else {
                self.open_new_document_dialog();
            }
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::O)) {
            self.open_file_dialog();
        } else if cmd && shift && alt && ctx.input(|i| i.key_pressed(egui::Key::W)) {
            self.open_export_as_dialog();
        } else if cmd && !shift && !alt && ctx.input(|i| i.key_pressed(egui::Key::W)) {
            if let Some(slot) = deferred_close {
                *slot =
                    viewport_tab_idx.or_else(|| (!self.tabs.is_empty()).then_some(self.active_tab));
            } else {
                self.close_active_tab();
            }
        } else if cmd && shift && ctx.input(|i| i.key_pressed(egui::Key::S)) {
            self.save_file_dialog(true);
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::S)) {
            self.save_file_dialog(false);
        } else if cmd && shift && ctx.input(|i| i.key_pressed(egui::Key::Z)) {
            self.redo();
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::Z)) {
            self.undo();
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::C)) {
            self.copy_to_clipboard();
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::V)) {
            self.paste_from_clipboard();
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::J)) {
            self.duplicate_active_layer();
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::T)) {
            self.start_free_transform();
        } else if !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            if self.free_transform.is_some() {
                self.commit_free_transform();
            } else if self
                .tabs
                .get(self.active_tab)
                .and_then(|t| t.crop_rect)
                .is_some()
            {
                self.crop_to_selection_or_rect();
            } else if self.lasso_points.len() >= 3 {
                let pts = std::mem::take(&mut self.lasso_points);
                if let Some((w, h)) = self
                    .tabs
                    .get(self.active_tab)
                    .map(|t| (t.doc.width, t.doc.height))
                {
                    let mask = rasterize_polygon_mask(w, h, &pts);
                    self.combine_selection(mask);
                    self.status_message = "Closed Polygon Lasso selection".into();
                }
            }
        } else if !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.free_transform.is_some() {
                self.cancel_free_transform();
            } else if !self.lasso_points.is_empty() {
                self.lasso_points.clear();
                self.status_message = "Canceled Lasso path".into();
            } else if let Some(tab) = self.active_tab_mut() {
                if tab.crop_rect.take().is_some() {
                    self.status_message = "Canceled Crop".into();
                }
            }
        } else if cmd && shift && ctx.input(|i| i.key_pressed(egui::Key::I)) {
            self.invert_selection();
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::I)) {
            self.apply_active_layer_op("Invert", |eng, s| eng.invert(s));
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::L)) {
            self.dialog = Some(ActiveDialog::Levels {
                input_black: 0,
                input_white: 255,
                gamma: 1.0,
                output_black: 0,
                output_white: 255,
            });
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::M)) {
            self.dialog = Some(ActiveDialog::Curves {
                shadow_out: 64,
                mid_out: 128,
                highlight_out: 192,
            });
        } else if cmd && shift && ctx.input(|i| i.key_pressed(egui::Key::U)) {
            self.apply_active_layer_op("Desaturate", |_, s| *s = desaturate(s));
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::U)) {
            self.dialog = Some(ActiveDialog::HueSaturation {
                hue: 0,
                saturation: 0,
                lightness: 0,
                colorize: false,
            });
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::B)) {
            self.dialog = Some(ActiveDialog::ColorBalance {
                cyan_red: 0,
                magenta_green: 0,
                yellow_blue: 0,
                preserve_luminosity: true,
            });
        } else if cmd && ctrl && ctx.input(|i| i.key_pressed(egui::Key::F)) {
            self.repeat_last_filter();
        } else if cmd && shift && ctx.input(|i| i.key_pressed(egui::Key::A)) {
            self.open_camera_raw_dialog();
        } else if cmd && shift && ctx.input(|i| i.key_pressed(egui::Key::X)) {
            self.dialog = Some(ActiveDialog::LiquifyWarp {
                preset: 1,
                strength: 35.0,
                center_x: 0.5,
                center_y: 0.5,
                radius: 0.5,
            });
        } else if cmd && alt && ctx.input(|i| i.key_pressed(egui::Key::R)) {
            self.dialog = Some(ActiveDialog::SelectAndMask {
                smooth: 0.0,
                feather: 0.0,
                contrast: 0.0,
                shift_edge: 0.0,
                output_mode: 0,
                orig_mask: None,
            });
        } else if cmd && !shift && !alt && ctx.input(|i| i.key_pressed(egui::Key::Q)) {
            self.request_quit(ctx);
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::R)) {
            self.vis.show_rulers = !self.vis.show_rulers;
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::Semicolon)) {
            self.vis.show_guides = !self.vis.show_guides;
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::Quote)) {
            self.vis.show_grid = !self.vis.show_grid;
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::A)) {
            if let Some(tab) = self.active_tab_mut() {
                tab.doc.selection =
                    Some(Arc::new(SelectionMask::full(tab.doc.width, tab.doc.height)));
                self.status_message = "Selected All".into();
            }
        } else if cmd && shift && ctx.input(|i| i.key_pressed(egui::Key::D)) {
            if let Some(tab) = self.active_tab_mut() {
                if let Some(prev) = tab.last_selection.clone() {
                    tab.doc.selection = Some(Arc::new(prev));
                }
            }
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::D)) {
            if let Some(tab) = self.active_tab_mut() {
                if let Some(sel) = tab.doc.selection.take() {
                    tab.last_selection = Some((*sel).clone());
                }
                self.status_message = "Deselected".into();
            }
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::Num0)) {
            self.fit_active_canvas();
        } else if cmd
            && ctx.input(|i| i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals))
        {
            if let Some(tab) = self.active_tab_mut() {
                tab.zoom = (tab.zoom * 1.25).min(32.0);
            }
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::Minus)) {
            if let Some(tab) = self.active_tab_mut() {
                tab.zoom = (tab.zoom / 1.25).max(0.05);
            }
        } else if cmd && ctx.input(|i| i.key_pressed(egui::Key::Num1)) {
            if let Some(tab) = self.active_tab_mut() {
                tab.zoom = 1.0;
                tab.pan = egui::Vec2::ZERO;
            }
        } else if cmd && shift && ctx.input(|i| i.key_pressed(egui::Key::E)) {
            self.merge_visible_active();
        } else if cmd && !shift && !alt && ctx.input(|i| i.key_pressed(egui::Key::E)) {
            self.merge_down_active();
        } else if cmd && shift && ctx.input(|i| i.key_pressed(egui::Key::G)) {
            self.ungroup_active_layer();
        } else if cmd && !shift && !alt && ctx.input(|i| i.key_pressed(egui::Key::H)) {
            self.overlays.show_extras = !self.overlays.show_extras;
            self.status_message = if self.overlays.show_extras {
                "Show Extras".into()
            } else {
                "Hide Extras".into()
            };
        } else if cmd && !shift && !alt && ctx.input(|i| i.key_pressed(egui::Key::OpenBracket)) {
            self.arrange_active_layer(-1);
        } else if cmd && !shift && !alt && ctx.input(|i| i.key_pressed(egui::Key::CloseBracket)) {
            self.arrange_active_layer(1);
        } else if !ctx.wants_keyboard_input()
            && ctx.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace))
        {
            if alt && !cmd {
                // Adobe Photoshop Option+Delete: Fill with Foreground Color (+Shift preserves alpha)
                let fg = self.fg_color;
                self.fill_active_layer_with_color(fg, shift, "Fill Foreground");
            } else if cmd && !alt {
                // Adobe Photoshop Cmd+Delete: Fill with Background Color (+Shift preserves alpha)
                let bg = self.bg_color;
                self.fill_active_layer_with_color(bg, shift, "Fill Background");
            } else if shift && !cmd && !alt {
                // Adobe Photoshop Shift+Delete: Open Fill dialog
                self.dialog = Some(ActiveDialog::Fill {
                    contents: FillChoice::Foreground,
                    opacity_pct: 100.0,
                });
            } else {
                let has_sel = self
                    .tabs
                    .get(self.active_tab)
                    .is_some_and(|t| t.doc.selection.is_some());
                if has_sel {
                    self.clear_selection_or_layer();
                } else {
                    self.delete_active_layer();
                }
            }
        } else if !cmd && !alt && !ctx.wants_keyboard_input() {
            // Adobe Photoshop Tab (toggle all panels/toolbar) / Shift+Tab (toggle right panels only)
            if ctx.input(|i| i.key_pressed(egui::Key::Tab)) {
                if shift {
                    self.vis.show_right_dock = !self.vis.show_right_dock;
                } else if let Some((tools, opts, right)) = self.panels_hidden_by_tab.take() {
                    self.vis.show_tools_rail = tools;
                    self.vis.show_options_bar = opts;
                    self.vis.show_right_dock = right;
                } else {
                    self.panels_hidden_by_tab = Some((
                        self.vis.show_tools_rail,
                        self.vis.show_options_bar,
                        self.vis.show_right_dock,
                    ));
                    self.vis.show_tools_rail = false;
                    self.vis.show_options_bar = false;
                    self.vis.show_right_dock = false;
                }
            } else if ctx.input(|i| i.key_pressed(egui::Key::V)) {
                self.select_tool_by_shortcut("V", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::M)) {
                self.select_tool_by_shortcut("M", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::L)) {
                self.select_tool_by_shortcut("L", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::W)) {
                self.select_tool_by_shortcut("W", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::C)) {
                self.select_tool_by_shortcut("C", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::K)) {
                self.select_tool_by_shortcut("K", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::I)) {
                self.select_tool_by_shortcut("I", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::J)) {
                self.select_tool_by_shortcut("J", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::B)) {
                self.select_tool_by_shortcut("B", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::S)) {
                self.select_tool_by_shortcut("S", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::Y)) {
                self.select_tool_by_shortcut("Y", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::E)) {
                self.select_tool_by_shortcut("E", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::G)) {
                self.select_tool_by_shortcut("G", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::O)) {
                self.select_tool_by_shortcut("O", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::P)) {
                self.select_tool_by_shortcut("P", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::T)) {
                self.select_tool_by_shortcut("T", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::A)) {
                self.select_tool_by_shortcut("A", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::U)) {
                self.select_tool_by_shortcut("U", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::H)) {
                self.select_tool_by_shortcut("H", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::R)) {
                self.select_tool_by_shortcut("R", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::Z)) {
                self.select_tool_by_shortcut("Z", shift);
            } else if ctx.input(|i| i.key_pressed(egui::Key::Q)) {
                self.vis.quick_mask_mode = !self.vis.quick_mask_mode;
            } else if ctx.input(|i| i.key_pressed(egui::Key::D)) {
                self.fg_color = [0, 0, 0];
                self.bg_color = [255, 255, 255];
                self.color_hsv = rgb_to_hsv(self.fg_color);
            } else if ctx.input(|i| i.key_pressed(egui::Key::X)) {
                std::mem::swap(&mut self.fg_color, &mut self.bg_color);
                self.color_hsv = rgb_to_hsv(self.fg_color);
            } else if ctx.input(|i| i.key_pressed(egui::Key::F)) {
                self.screen_mode = self.screen_mode.next();
                self.status_message = self.screen_mode.label().into();
            } else if ctx.input(|i| i.key_pressed(egui::Key::OpenBracket)) {
                if shift {
                    self.brush.hardness = (self.brush.hardness - 0.25).max(0.0);
                    self.status_message =
                        format!("Brush Hardness: {:.0}%", self.brush.hardness * 100.0);
                } else {
                    let step = (self.brush.size * 0.15).max(1.0);
                    self.brush.size = (self.brush.size - step).round().max(1.0);
                    self.status_message = format!("Brush Size: {:.0} px", self.brush.size);
                }
            } else if ctx.input(|i| i.key_pressed(egui::Key::CloseBracket)) {
                if shift {
                    self.brush.hardness = (self.brush.hardness + 0.25).min(1.0);
                    self.status_message =
                        format!("Brush Hardness: {:.0}%", self.brush.hardness * 100.0);
                } else {
                    let step = (self.brush.size * 0.15).max(1.0);
                    self.brush.size = (self.brush.size + step).round().min(500.0);
                    self.status_message = format!("Brush Size: {:.0} px", self.brush.size);
                }
            } else if ctx.input(|i| {
                i.key_pressed(egui::Key::ArrowLeft)
                    || i.key_pressed(egui::Key::ArrowRight)
                    || i.key_pressed(egui::Key::ArrowUp)
                    || i.key_pressed(egui::Key::ArrowDown)
            }) {
                // Adobe Photoshop Arrow keys nudge active layer (1px; Shift+Arrow = 10px)
                let step = if shift { 10 } else { 1 };
                let (ndx, ndy) = if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                    (-step, 0)
                } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                    (step, 0)
                } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                    (0, -step)
                } else {
                    (0, step)
                };
                if self.tool == ActiveTool::Move {
                    if let Some(tab) = self.active_tab_mut() {
                        if let Some(aid) = tab.doc.active_layer_id {
                            if let Some(l) = tab.doc.layer_mut(aid) {
                                if !l.locks.lock_position && !l.locks.lock_all {
                                    l.offset_x += ndx;
                                    l.offset_y += ndy;
                                    tab.commit_state("Nudge Layer");
                                }
                            }
                        }
                    }
                }
            } else if !shift {
                // Adobe Photoshop 0-9 quick opacity (layer or active paint tool)
                for (k, d) in [
                    (egui::Key::Num0, 0u8),
                    (egui::Key::Num1, 1),
                    (egui::Key::Num2, 2),
                    (egui::Key::Num3, 3),
                    (egui::Key::Num4, 4),
                    (egui::Key::Num5, 5),
                    (egui::Key::Num6, 6),
                    (egui::Key::Num7, 7),
                    (egui::Key::Num8, 8),
                    (egui::Key::Num9, 9),
                ] {
                    if ctx.input(|i| i.key_pressed(k)) {
                        self.apply_opacity_digit(d);
                        break;
                    }
                }
            }
        }
    }

    fn show_options_bar(&mut self, ctx: &egui::Context) {
        if !self.vis.show_options_bar || self.screen_mode == ScreenMode::CanvasOnly {
            return;
        }
        let frame = egui::Frame::NONE
            .fill(StudioTheme::CHROME)
            .inner_margin(egui::Margin::symmetric(6, 3))
            .stroke(egui::Stroke::new(1.0_f32, StudioTheme::LINE));
        egui::TopBottomPanel::top("russet_options_bar")
            .frame(frame)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // Home vector button
                    let (hrect, hresp) =
                        ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
                    if hresp.hovered() {
                        ui.painter().rect_filled(hrect, 3.0, StudioTheme::SELECTED);
                    }
                    draw_home_icon(ui.painter(), hrect);
                    if hresp.on_hover_text("New Document (⌘N)").clicked() {
                        self.open_new_document_dialog();
                    }

                    // Active tool vector badge
                    let (trect, _) =
                        ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
                    draw_tool_icon(ui.painter(), trect, self.tool, true);
                    ui.separator();

                    if self.free_transform.is_some() {
                        let mut changed = false;
                        let mut do_commit = false;
                        let mut do_cancel = false;
                        if let Some(ft) = &mut self.free_transform {
                            ui.strong("Free Transform:");
                            let mut wpct = (ft.scale_x * 100.0).round();
                            ui.label("W:");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut wpct)
                                        .range(5.0..=800.0)
                                        .suffix("%"),
                                )
                                .changed()
                            {
                                ft.scale_x = (wpct / 100.0).clamp(0.05, 8.0);
                                changed = true;
                            }
                            let mut hpct = (ft.scale_y * 100.0).round();
                            ui.label("H:");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut hpct)
                                        .range(5.0..=800.0)
                                        .suffix("%"),
                                )
                                .changed()
                            {
                                ft.scale_y = (hpct / 100.0).clamp(0.05, 8.0);
                                changed = true;
                            }
                            ui.label("∠:");
                            changed |= ui
                                .add(
                                    egui::DragValue::new(&mut ft.angle_deg)
                                        .range(-180.0..=180.0)
                                        .suffix("°"),
                                )
                                .changed();
                            ui.label("X:");
                            changed |= ui
                                .add(egui::DragValue::new(&mut ft.dx).suffix(" px"))
                                .changed();
                            ui.label("Y:");
                            changed |= ui
                                .add(egui::DragValue::new(&mut ft.dy).suffix(" px"))
                                .changed();
                            if ui
                                .add(egui::Button::new("✓ Commit").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                do_commit = true;
                            }
                            if ui.button("✕ Cancel").clicked() {
                                do_cancel = true;
                            }
                        }
                        if changed {
                            self.update_free_transform_preview();
                        }
                        if do_commit {
                            self.commit_free_transform();
                        } else if do_cancel {
                            self.cancel_free_transform();
                        }
                    } else {
                    match self.tool {
                        ActiveTool::Brush
                        | ActiveTool::Pencil
                        | ActiveTool::ColorReplacement
                        | ActiveTool::MixerBrush
                        | ActiveTool::Eraser
                        | ActiveTool::BackgroundEraser
                        | ActiveTool::CloneStamp
                        | ActiveTool::PatternStamp
                        | ActiveTool::HistoryBrush
                        | ActiveTool::ArtHistoryBrush
                        | ActiveTool::SpotHealing
                        | ActiveTool::Remove
                        | ActiveTool::HealingBrush
                        | ActiveTool::BlurBrush
                        | ActiveTool::SharpenBrush
                        | ActiveTool::SmudgeBrush
                        | ActiveTool::Dodge
                        | ActiveTool::Burn
                        | ActiveTool::Sponge => {
                            // Brush Tip Preview + Size Dropdown Popover (Photato parity!)
                            let tip_resp = ui
                                .button(format!("Brush {:.0}px v", self.brush.size))
                                .on_hover_text("Brush Tip Size, Hardness & Presets ([ / ])");
                            if tip_resp.clicked() {
                                self.show_brush_tip_popup = !self.show_brush_tip_popup;
                            }
                            if self.show_brush_tip_popup {
                                let pop_pos = tip_resp.rect.left_bottom() + egui::vec2(0.0, 4.0);
                                egui::Area::new(egui::Id::new("brush_tip_popover"))
                                    .fixed_pos(pop_pos)
                                    .order(egui::Order::Foreground)
                                    .show(ctx, |ui| {
                                        egui::Frame::window(ui.style())
                                            .fill(StudioTheme::PANEL)
                                            .stroke(egui::Stroke::new(1.0_f32, StudioTheme::LINE))
                                            .inner_margin(egui::Margin::same(10))
                                            .show(ui, |ui| {
                                                ui.set_width(240.0);
                                                ui.horizontal(|ui| {
                                                    ui.strong("Brush Tip & Presets");
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            if ui.small_button("×").clicked() {
                                                                self.show_brush_tip_popup = false;
                                                            }
                                                        },
                                                    );
                                                });
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut self.brush.size,
                                                        1.0..=300.0,
                                                    )
                                                    .text("Size px"),
                                                );
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut self.brush.hardness,
                                                        0.05..=1.0,
                                                    )
                                                    .text("Hardness"),
                                                );
                                                ui.add(
                                                    egui::Slider::new(
                                                        &mut self.brush.spacing,
                                                        0.05..=1.0,
                                                    )
                                                    .text("Spacing"),
                                                );
                                                ui.separator();
                                                ui.label(egui::RichText::new("Presets").weak());
                                                for (pi, preset) in
                                                    BrushPreset::BUILTINS.iter().enumerate()
                                                {
                                                    let sel = self.brush.active_preset == pi;
                                                    let lbl = format!(
                                                        "{} ({:.0}px · {:.0}% hard)",
                                                        preset.name,
                                                        preset.size,
                                                        preset.hardness * 100.0
                                                    );
                                                    if ui.selectable_label(sel, lbl).clicked() {
                                                        self.brush.active_preset = pi;
                                                        self.brush.size = preset.size;
                                                        self.brush.hardness = preset.hardness;
                                                        self.brush.opacity = preset.opacity;
                                                        self.brush.flow = preset.flow;
                                                        self.brush.spacing = preset.spacing;
                                                        self.brush.scattering = preset.scattering;
                                                    }
                                                }
                                            });
                                    });
                            }

                            ui.label("Mode:");
                            egui::ComboBox::from_id_salt("opt_brush_mode")
                                .width(88.0)
                                .selected_text(format!("{:?}", self.brush.blend_mode))
                                .show_ui(ui, |ui| {
                                    for bm in BlendMode::ALL {
                                        ui.selectable_value(
                                            &mut self.brush.blend_mode,
                                            bm,
                                            format!("{bm:?}"),
                                        );
                                    }
                                });

                            let mut op_pct = (self.brush.opacity * 100.0).round();
                            ui.label("Opacity:");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut op_pct)
                                        .range(1.0..=100.0)
                                        .suffix("%"),
                                )
                                .changed()
                            {
                                self.brush.opacity = (op_pct / 100.0).clamp(0.01, 1.0);
                            }

                            let mut flow_pct = (self.brush.flow * 100.0).round();
                            ui.label("Flow:");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut flow_pct)
                                        .range(1.0..=100.0)
                                        .suffix("%"),
                                )
                                .changed()
                            {
                                self.brush.flow = (flow_pct / 100.0).clamp(0.01, 1.0);
                            }

                            let mut sm_pct = (self.brush.smoothing * 100.0).round();
                            ui.label("Smoothing:");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut sm_pct)
                                        .range(0.0..=100.0)
                                        .suffix("%"),
                                )
                                .changed()
                            {
                                self.brush.smoothing = (sm_pct / 100.0).clamp(0.0, 1.0);
                            }

                            ui.toggle_value(&mut self.brush.airbrush, "Airbrush");
                            ui.toggle_value(&mut self.brush.pressure_size, "Pressure Size");
                            ui.toggle_value(&mut self.brush.pressure_opacity, "Pressure Opacity");

                            if matches!(self.tool, ActiveTool::CloneStamp | ActiveTool::HealingBrush) {
                                ui.checkbox(&mut self.brush.clone_aligned, "Aligned");
                                ui.checkbox(&mut self.brush.sample_all_layers, "Sample All Layers");
                                ui.label(egui::RichText::new("Alt+Click source").weak());
                            } else if matches!(self.tool, ActiveTool::Dodge | ActiveTool::Burn) {
                                ui.label("Range:");
                                egui::ComboBox::from_id_salt("dodge_burn_range")
                                    .selected_text(match self.brush.dodge_range {
                                        0 => "Shadows",
                                        2 => "Highlights",
                                        _ => "Midtones",
                                    })
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut self.brush.dodge_range, 0, "Shadows");
                                        ui.selectable_value(&mut self.brush.dodge_range, 1, "Midtones");
                                        ui.selectable_value(&mut self.brush.dodge_range, 2, "Highlights");
                                    });
                            } else if self.tool == ActiveTool::BackgroundEraser {
                                ui.label("Tolerance:");
                                ui.add(
                                    egui::DragValue::new(&mut self.brush.bg_eraser_tolerance)
                                        .range(1..=255),
                                );
                            } else if self.tool == ActiveTool::PatternStamp {
                                const PATS: [&str; 4] = [
                                    "Checkerboard",
                                    "Diagonal Stripes",
                                    "Crosshatch Weave",
                                    "Polka Dots",
                                ];
                                ui.label("Pattern:");
                                egui::ComboBox::from_id_salt("pattern_stamp_idx")
                                    .selected_text(PATS[self.brush.pattern_idx % 4])
                                    .show_ui(ui, |ui| {
                                        for (i, n) in PATS.iter().enumerate() {
                                            ui.selectable_value(&mut self.brush.pattern_idx, i, *n);
                                        }
                                    });
                            }
                        }

                        ActiveTool::Marquee
                        | ActiveTool::EllipticalMarquee
                        | ActiveTool::RowMarquee
                        | ActiveTool::ColumnMarquee
                        | ActiveTool::Lasso
                        | ActiveTool::PolygonLasso
                        | ActiveTool::MagneticLasso
                        | ActiveTool::ObjectSelection
                        | ActiveTool::QuickSelection
                        | ActiveTool::MagicWand => {
                            // 4 Photoshop Selection Combine Mode buttons (New / Add / Subtract / Intersect)
                            for (mi, (mode, tip)) in [
                                (SelectionCombineMode::New, "New Selection"),
                                (SelectionCombineMode::Add, "Add to Selection"),
                                (SelectionCombineMode::Subtract, "Subtract from Selection"),
                                (SelectionCombineMode::Intersect, "Intersect with Selection"),
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                let active = self.sel_opts.combine == mode;
                                let (r, resp) = ui.allocate_exact_size(
                                    egui::vec2(22.0, 22.0),
                                    egui::Sense::click(),
                                );
                                if active {
                                    ui.painter().rect_filled(r, 3.0, StudioTheme::SELECTED);
                                }
                                draw_selection_mode_icon(ui.painter(), r, mi, active);
                                if resp.on_hover_text(tip).clicked() {
                                    self.sel_opts.combine = mode;
                                }
                            }
                            ui.separator();
                            ui.label("Feather:");
                            ui.add(
                                egui::DragValue::new(&mut self.sel_opts.feather_px)
                                    .range(0.0..=100.0)
                                    .suffix(" px"),
                            );
                            ui.checkbox(&mut self.sel_opts.anti_alias, "Anti-alias");
                            if self.tool == ActiveTool::MagicWand {
                                ui.label("Tolerance:");
                                ui.add(egui::DragValue::new(&mut self.sel_opts.tolerance).range(0..=255));
                                ui.checkbox(&mut self.sel_opts.contiguous, "Contiguous");
                            }
                            if ui.small_button("Modify Feather…").clicked() {
                                self.dialog = Some(ActiveDialog::SelectionModify {
                                    kind: SelectionModifyKind::Feather,
                                    radius_px: self.sel_opts.feather_px.max(4.0),
                                });
                            }
                        }

                        ActiveTool::PaintBucket | ActiveTool::MagicEraser => {
                            ui.label("Tolerance:");
                            ui.add(
                                egui::Slider::new(&mut self.sel_opts.tolerance, 0..=255),
                            );
                            ui.checkbox(&mut self.sel_opts.contiguous, "Contiguous");
                            ui.checkbox(&mut self.sel_opts.anti_alias, "Anti-alias");
                        }

                        ActiveTool::Move | ActiveTool::Artboard => {
                            ui.checkbox(&mut self.move_opts.auto_select, "Auto-Select");
                            ui.checkbox(
                                &mut self.move_opts.show_transform_controls,
                                "Show Transform Controls",
                            );
                            ui.separator();
                            let mut align_click = None;
                            for (ai, tip) in [
                                "Align Left Edges",
                                "Align Horizontal Centers",
                                "Align Right Edges",
                                "Align Top Edges",
                                "Align Vertical Centers",
                                "Align Bottom Edges",
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                let (r, resp) = ui.allocate_exact_size(
                                    egui::vec2(22.0, 22.0),
                                    egui::Sense::click(),
                                );
                                if resp.hovered() {
                                    ui.painter().rect_filled(r, 3.0, StudioTheme::SELECTED);
                                }
                                draw_align_icon(ui.painter(), r, ai);
                                if resp.on_hover_text(tip).clicked() {
                                    align_click = Some(ai);
                                }
                            }
                            if let Some(ai) = align_click {
                                self.align_active_layer(ai);
                            }
                        }

                        ActiveTool::Gradient => {
                            for (st, lbl) in [
                                (GradientStyle::Linear, "Linear"),
                                (GradientStyle::Radial, "Radial"),
                                (GradientStyle::Angle, "Angle"),
                                (GradientStyle::Reflected, "Reflected"),
                                (GradientStyle::Diamond, "Diamond"),
                            ] {
                                ui.selectable_value(&mut self.grad_opts.style, st, lbl);
                            }
                            ui.separator();
                            egui::ComboBox::from_id_salt("grad_method_opt")
                                .selected_text(self.grad_opts.method.label())
                                .width(84.0)
                                .show_ui(ui, |ui| {
                                    for m in russet_core::GradientInterpolationMethod::ALL {
                                        ui.selectable_value(&mut self.grad_opts.method, m, m.label());
                                    }
                                });
                            ui.checkbox(
                                &mut self.grad_opts.foreground_to_transparent,
                                "FG→Transp",
                            );
                            ui.checkbox(&mut self.grad_opts.reverse, "Reverse");
                            ui.checkbox(&mut self.grad_opts.dither, "Dither");
                            ui.checkbox(&mut self.grad_opts.transparency, "Transparency");
                            let mut op = (self.grad_opts.opacity * 100.0).round();
                            ui.label("Opacity:");
                            if ui
                                .add(egui::DragValue::new(&mut op).range(1.0..=100.0).suffix("%"))
                                .changed()
                            {
                                self.grad_opts.opacity = (op / 100.0).clamp(0.01, 1.0);
                            }
                        }

                        ActiveTool::Crop | ActiveTool::PerspectiveCrop => {
                            egui::ComboBox::from_id_salt("crop_aspect")
                                .selected_text(self.crop_opts.aspect.label())
                                .show_ui(ui, |ui| {
                                    for a in [
                                        CropAspectPreset::Unconstrained,
                                        CropAspectPreset::Square1x1,
                                        CropAspectPreset::Ratio4x3,
                                        CropAspectPreset::Ratio3x2,
                                        CropAspectPreset::Ratio16x9,
                                    ] {
                                        ui.selectable_value(
                                            &mut self.crop_opts.aspect,
                                            a,
                                            a.label(),
                                        );
                                    }
                                });
                            ui.checkbox(
                                &mut self.crop_opts.delete_cropped_pixels,
                                "Delete Cropped Pixels",
                            );
                            if ui
                                .add(egui::Button::new("✓ Apply").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                if self.tool == ActiveTool::PerspectiveCrop
                                    && self.perspective_crop_quad.is_some()
                                {
                                    self.apply_perspective_crop_quad();
                                } else {
                                    self.crop_to_selection_or_rect();
                                }
                            }
                            if ui.button("✕ Cancel").clicked() {
                                self.perspective_crop_quad = None;
                                if let Some(tab) = self.active_tab_mut() {
                                    tab.crop_rect = None;
                                }
                            }
                        }

                        ActiveTool::HorizontalType | ActiveTool::VerticalType | ActiveTool::TypeMask => {
                            egui::ComboBox::from_id_salt("type_font_family")
                                .width(116.0)
                                .selected_text(&self.type_opts.font_family)
                                .show_ui(ui, |ui| {
                                    for f in [
                                        "Helvetica Neue",
                                        "Georgia",
                                        "Avenir Next",
                                        "Menlo",
                                        "Courier New",
                                    ] {
                                        ui.selectable_value(
                                            &mut self.type_opts.font_family,
                                            f.to_string(),
                                            f,
                                        );
                                    }
                                });
                            ui.add(
                                egui::DragValue::new(&mut self.type_opts.size_pt)
                                    .range(8.0..=240.0)
                                    .suffix(" pt"),
                            );
                            ui.selectable_value(&mut self.type_opts.align, TextAlign::Left, "L");
                            ui.selectable_value(&mut self.type_opts.align, TextAlign::Center, "C");
                            ui.selectable_value(&mut self.type_opts.align, TextAlign::Right, "R");
                            ui.label("Text:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.type_opts.text)
                                    .desired_width(130.0),
                            );
                            egui::ComboBox::from_id_salt("type_aa_opt")
                                .width(76.0)
                                .selected_text(format!("{:?}", self.type_anti_alias))
                                .show_ui(ui, |ui| {
                                    for aa in [
                                        TypeAntiAliasMode::None,
                                        TypeAntiAliasMode::Sharp,
                                        TypeAntiAliasMode::Crisp,
                                        TypeAntiAliasMode::Strong,
                                        TypeAntiAliasMode::Smooth,
                                    ] {
                                        ui.selectable_value(
                                            &mut self.type_anti_alias,
                                            aa,
                                            format!("{aa:?}"),
                                        );
                                    }
                                });
                            if ui.small_button("Warp Text…").clicked() {
                                self.dialog = Some(ActiveDialog::WarpText {
                                    style_idx: 0,
                                    bend: 35.0,
                                    h_distort: 0.0,
                                    v_distort: 0.0,
                                    vertical: false,
                                });
                            }
                        }

                        ActiveTool::Rectangle
                        | ActiveTool::Ellipse
                        | ActiveTool::Triangle
                        | ActiveTool::Polygon
                        | ActiveTool::Star
                        | ActiveTool::Line
                        | ActiveTool::CustomShape => {
                            ui.checkbox(&mut self.shape_opts.fill_enabled, "Fill");
                            ui.color_edit_button_srgb(&mut self.fg_color);
                            ui.checkbox(&mut self.shape_opts.stroke_enabled, "Stroke");
                            ui.color_edit_button_srgb(&mut self.shape_opts.stroke_color);
                            ui.add(
                                egui::DragValue::new(&mut self.shape_opts.stroke_width)
                                    .range(1.0..=40.0)
                                    .suffix(" px"),
                            );
                            if matches!(self.tool, ActiveTool::Polygon | ActiveTool::Star) {
                                ui.label("Sides:");
                                ui.add(
                                    egui::DragValue::new(&mut self.shape_opts.polygon_sides)
                                        .range(3..=16),
                                );
                            } else if self.tool == ActiveTool::CustomShape {
                                const SHAPES: [&str; 5] = [
                                    "Starburst",
                                    "Arrow",
                                    "Heart",
                                    "Speech Bubble",
                                    "Shield",
                                ];
                                ui.label("Shape:");
                                egui::ComboBox::from_id_salt("custom_shape_opt")
                                    .selected_text(SHAPES[self.shape_opts.custom_shape_idx % 5])
                                    .show_ui(ui, |ui| {
                                        for (i, n) in SHAPES.iter().enumerate() {
                                            ui.selectable_value(
                                                &mut self.shape_opts.custom_shape_idx,
                                                i,
                                                *n,
                                            );
                                        }
                                    });
                            }
                        }

                        ActiveTool::Patch | ActiveTool::ContentAwareMove => {
                            ui.label("Patch:");
                            ui.selectable_value(&mut self.patch_source_mode, true, "Source");
                            ui.selectable_value(&mut self.patch_source_mode, false, "Destination");
                            ui.label(
                                egui::RichText::new(
                                    "Draw loop to select, then drag selection to patch source",
                                )
                                .weak(),
                            );
                        }
                        ActiveTool::Slice | ActiveTool::SliceSelect => {
                            let n = self
                                .tabs
                                .get(self.active_tab)
                                .map(|t| t.slices.len())
                                .unwrap_or(0);
                            ui.label(format!("Slices: {n}"));
                            if n > 0 {
                                if ui.small_button("Export Slices (PNG)…").clicked() {
                                    self.export_active_slices();
                                }
                                if ui.small_button("Clear Slices").clicked() {
                                    if let Some(tab) = self.active_tab_mut() {
                                        tab.slices.clear();
                                    }
                                }
                            } else {
                                ui.label(
                                    egui::RichText::new("Drag on canvas to define export slices")
                                        .weak(),
                                );
                            }
                        }
                        ActiveTool::Frame => {
                            ui.label("Shape:");
                            ui.selectable_value(&mut self.frame_elliptical, false, "Rectangle");
                            ui.selectable_value(&mut self.frame_elliptical, true, "Ellipse");
                            let has_frame = self
                                .tabs
                                .get(self.active_tab)
                                .and_then(|t| t.frame_rect)
                                .is_some();
                            if has_frame {
                                if ui
                                    .add(
                                        egui::Button::new("Place Image in Frame…")
                                            .fill(StudioTheme::ACCENT),
                                    )
                                    .clicked()
                                {
                                    self.place_image_in_active_frame();
                                }
                                if ui.small_button("Clear Frame").clicked() {
                                    if let Some(tab) = self.active_tab_mut() {
                                        tab.frame_rect = None;
                                    }
                                }
                            } else {
                                ui.label(
                                    egui::RichText::new("Drag to draw a clipping image frame")
                                        .weak(),
                                );
                            }
                        }
                        ActiveTool::Note | ActiveTool::Count => {
                            let n = self
                                .tabs
                                .get(self.active_tab)
                                .map(|t| t.count_markers.len())
                                .unwrap_or(0);
                            ui.label(format!("Count Total: {n}"));
                            if n > 0 && ui.small_button("Clear Count").clicked() {
                                if let Some(tab) = self.active_tab_mut() {
                                    tab.count_markers.clear();
                                }
                            }
                            ui.label(
                                egui::RichText::new("Click to place marker • Right-click to remove")
                                    .weak(),
                            );
                        }
                        ActiveTool::PathSelection => {
                            ui.label("Drag to move entire active vector path");
                        }
                        ActiveTool::DirectSelection => {
                            ui.label("Drag individual path anchor vertices to reshape");
                            if let Some(vi) = self.direct_sel_vertex {
                                ui.label(format!("Selected Anchor: #{}", vi + 1));
                            }
                        }

                        ActiveTool::Ruler => {
                            if let (Some((x0, y0)), Some((x1, y1))) =
                                (self.ruler.start, self.ruler.end)
                            {
                                let dx = x1 - x0;
                                let dy = y1 - y0;
                                let dist = (dx * dx + dy * dy).sqrt();
                                let ang = dy.atan2(dx).to_degrees();
                                ui.label(format!(
                                    "X: {x0:.0}  Y: {y0:.0}  W: {dx:.0}  H: {dy:.0}  ∠: {ang:.1}°  D: {dist:.1} px"
                                ));
                                if ui.small_button("Clear").clicked() {
                                    self.ruler = RulerState::default();
                                }
                            } else {
                                ui.label("Drag on canvas to measure distance & angle");
                            }
                        }

                        ActiveTool::Eyedropper | ActiveTool::ColorSampler => {
                            const SIZES: [&str; 7] = [
                                "Point Sample",
                                "3 by 3 Average",
                                "5 by 5 Average",
                                "11 by 11 Average",
                                "31 by 31 Average",
                                "51 by 51 Average",
                                "101 by 101 Average",
                            ];
                            ui.label("Sample Size:");
                            egui::ComboBox::from_id_salt("eyedropper_sample_sz")
                                .selected_text(SIZES[self.brush.eyedropper_sample_size.min(6)])
                                .show_ui(ui, |ui| {
                                    for (i, n) in SIZES.iter().enumerate() {
                                        ui.selectable_value(
                                            &mut self.brush.eyedropper_sample_size,
                                            i,
                                            *n,
                                        );
                                    }
                                });
                            if self.tool == ActiveTool::ColorSampler {
                                ui.label(format!("Samplers: {}/4", self.color_samplers.len()));
                                if !self.color_samplers.is_empty()
                                    && ui.small_button("Clear All").clicked()
                                {
                                    self.color_samplers.clear();
                                }
                            }
                        }
                        ActiveTool::Hand => {
                            ui.label("Drag to pan viewport (or 2-finger trackpad swipe / Space)");
                            if ui.small_button("Fit Screen").clicked() {
                                self.fit_active_canvas();
                            }
                            if ui.small_button("100%").clicked() {
                                if let Some(tab) = self.active_tab_mut() {
                                    tab.zoom = 1.0;
                                    tab.pan = egui::Vec2::ZERO;
                                    tab.view_rotation_rad = 0.0;
                                }
                            }
                        }
                        ActiveTool::RotateView => {
                            if let Some(tab) = self.active_tab_mut() {
                                let mut deg = tab.view_rotation_rad.to_degrees();
                                ui.label("Rotation Angle:");
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut deg)
                                            .range(-180.0..=180.0)
                                            .suffix("°"),
                                    )
                                    .changed()
                                {
                                    tab.view_rotation_rad = deg.to_radians();
                                }
                                if ui.small_button("Reset View (0°)").clicked() {
                                    tab.view_rotation_rad = 0.0;
                                }
                            }
                            ui.label(
                                egui::RichText::new("Drag or 2-finger twist on trackpad").weak(),
                            );
                        }
                        ActiveTool::Zoom => {
                            ui.checkbox(&mut self.prefs.scrubby_zoom, "Scrubby Zoom");
                            ui.label("Click to zoom in • Alt+Click or Right-Click to zoom out");
                            if ui.small_button("Fit Screen").clicked() {
                                self.fit_active_canvas();
                            }
                            if ui.small_button("100%").clicked() {
                                if let Some(tab) = self.active_tab_mut() {
                                    tab.zoom = 1.0;
                                    tab.pan = egui::Vec2::ZERO;
                                }
                            }
                        }
                        _ => {
                            ui.label(self.tool.title());
                        }
                    }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("API").on_hover_text("Local /v1 & /v2 Automation API").clicked() {
                            self.dialog = Some(ActiveDialog::LocalApiServer);
                        }
                        if ui.small_button("AI").on_hover_text("OpenRouter / OpenUncensored Studio").clicked() {
                            self.open_ai_studio_dialog(CloudImageProvider::OpenRouter);
                        }
                        if ui.small_button("Export").on_hover_text("Export As… (⌥⇧⌘W)").clicked() {
                            self.open_export_as_dialog();
                        }
                        if ui.small_button("Guide").on_hover_text("Offline Workflow Guide / Helper").clicked() {
                            self.vis.show_right_dock = true;
                            self.vis.mid_tab = MidDockTab::Helper;
                        }
                    });
                });
            });
    }

    fn show_tools_panel(&mut self, ctx: &egui::Context) {
        if !self.vis.show_tools_rail || self.screen_mode == ScreenMode::CanvasOnly {
            return;
        }
        let rail_w = if self.vis.double_tool_columns {
            72.0
        } else {
            42.0
        };
        let frame = egui::Frame::NONE
            .fill(StudioTheme::CHROME)
            .inner_margin(egui::Margin::symmetric(3, 4))
            .stroke(egui::Stroke::new(1.0_f32, StudioTheme::LINE));

        egui::SidePanel::left("russet_tools")
            .resizable(false)
            .exact_width(rail_w)
            .frame(frame)
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    let toggle_lbl = if self.vis.double_tool_columns {
                        "«"
                    } else {
                        "»"
                    };
                    if ui
                        .small_button(toggle_lbl)
                        .on_hover_text("Toggle Single / Double Column Tools")
                        .clicked()
                    {
                        self.vis.double_tool_columns = !self.vis.double_tool_columns;
                    }
                    ui.add_space(2.0);
                });

                egui::ScrollArea::vertical()
                    .id_salt("tools_rail_scroll")
                    .show(ui, |ui| {
                        let cols = if self.vis.double_tool_columns { 2 } else { 1 };
                        egui::Grid::new("ps_tool_groups")
                            .num_columns(cols)
                            .spacing(egui::vec2(2.0, 2.0))
                            .show(ui, |ui| {
                                for (gi, group) in ActiveTool::GROUPS.iter().enumerate() {
                                    let active_in_group =
                                        self.remembered_tools.get(&gi).copied().unwrap_or(group[0]);
                                    let is_selected = group.contains(&self.tool);
                                    let btn_size = egui::vec2(30.0, 25.0);
                                    let (rect, resp) =
                                        ui.allocate_exact_size(btn_size, egui::Sense::click());
                                    if is_selected {
                                        // Adobe Photoshop 27.2 recessed dark well + bright Spectrum blue indicator
                                        ui.painter().rect_filled(
                                            rect,
                                            3.0,
                                            egui::Color32::from_rgb(32, 34, 38),
                                        );
                                        ui.painter().rect_stroke(
                                            rect,
                                            3.0,
                                            egui::Stroke::new(1.25_f32, StudioTheme::ACCENT),
                                            egui::StrokeKind::Inside,
                                        );
                                        let bar = egui::Rect::from_min_size(
                                            rect.left_top() + egui::vec2(1.0, 3.0),
                                            egui::vec2(2.5, rect.height() - 6.0),
                                        );
                                        ui.painter().rect_filled(bar, 1.0, StudioTheme::ACCENT);
                                    } else if resp.hovered() {
                                        ui.painter().rect_filled(
                                            rect,
                                            3.0,
                                            egui::Color32::from_rgb(98, 100, 106),
                                        );
                                    }
                                    draw_tool_icon(
                                        ui.painter(),
                                        rect,
                                        active_in_group,
                                        is_selected,
                                    );
                                    // Corner triangle indicator on multi-tool groups
                                    if group.len() > 1 {
                                        let br = rect.right_bottom() - egui::vec2(2.0, 2.0);
                                        ui.painter().add(egui::Shape::convex_polygon(
                                            vec![
                                                br,
                                                br - egui::vec2(4.0, 0.0),
                                                br - egui::vec2(0.0, 4.0),
                                            ],
                                            egui::Color32::from_rgb(190, 192, 198),
                                            egui::Stroke::NONE,
                                        ));
                                    }
                                    let tip = if group.len() > 1 {
                                        format!(
                                            "{} ({}) — Right-click for {} sub-tools",
                                            active_in_group.title(),
                                            active_in_group.shortcut(),
                                            group.len()
                                        )
                                    } else {
                                        format!(
                                            "{} ({})",
                                            active_in_group.title(),
                                            active_in_group.shortcut()
                                        )
                                    };
                                    let resp = resp.on_hover_text(tip);
                                    if resp.clicked() {
                                        self.select_tool(active_in_group);
                                    }
                                    if group.len() > 1 {
                                        resp.context_menu(|ui| {
                                            for &sub in *group {
                                                let lbl = format!(
                                                    "{}  ({})",
                                                    sub.title(),
                                                    sub.shortcut()
                                                );
                                                if ui
                                                    .selectable_label(self.tool == sub, lbl)
                                                    .clicked()
                                                {
                                                    self.select_tool(sub);
                                                    ui.close_menu();
                                                }
                                            }
                                        });
                                    }
                                    if (gi + 1) % cols == 0 {
                                        ui.end_row();
                                    }
                                }
                            });

                        ui.add_space(6.0);
                        ui.separator();
                        ui.vertical_centered(|ui| {
                            // Iconic Photoshop overlapping FG/BG Swatch Stack!
                            match show_fg_bg_swatch_stack(ui, self.fg_color, self.bg_color) {
                                SwatchWidgetAction::Swap => {
                                    std::mem::swap(&mut self.fg_color, &mut self.bg_color);
                                    self.color_hsv = rgb_to_hsv(self.fg_color);
                                }
                                SwatchWidgetAction::ResetDefault => {
                                    self.fg_color = [0, 0, 0];
                                    self.bg_color = [255, 255, 255];
                                    self.color_hsv = rgb_to_hsv(self.fg_color);
                                }
                                SwatchWidgetAction::EditFg => {
                                    self.editing_bg_swatch = false;
                                    self.vis.show_right_dock = true;
                                    self.vis.top_tab = TopDockTab::Color;
                                }
                                SwatchWidgetAction::EditBg => {
                                    self.editing_bg_swatch = true;
                                    self.vis.show_right_dock = true;
                                    self.vis.top_tab = TopDockTab::Color;
                                }
                                SwatchWidgetAction::None => {}
                            }
                            ui.add_space(4.0);
                            // Quick Mask vector icon button (Q)
                            let (qrect, qresp) = ui
                                .allocate_exact_size(egui::vec2(28.0, 22.0), egui::Sense::click());
                            if self.vis.quick_mask_mode {
                                ui.painter().rect_filled(qrect, 3.0, StudioTheme::SELECTED);
                            }
                            draw_quick_mask_icon(ui.painter(), qrect, self.vis.quick_mask_mode);
                            if qresp.on_hover_text("Edit in Quick Mask Mode (Q)").clicked() {
                                self.vis.quick_mask_mode = !self.vis.quick_mask_mode;
                            }
                            // Screen Mode vector icon button (F)
                            ui.add_space(2.0);
                            let (frect, fresp) = ui
                                .allocate_exact_size(egui::vec2(28.0, 22.0), egui::Sense::click());
                            if self.screen_mode != ScreenMode::Standard || fresp.hovered() {
                                ui.painter().rect_filled(frect, 3.0, StudioTheme::SELECTED);
                            }
                            crate::icons::draw_screen_mode_icon(
                                ui.painter(),
                                frect,
                                self.screen_mode,
                            );
                            if fresp
                                .on_hover_text(format!("{} (F)", self.screen_mode.label()))
                                .clicked()
                            {
                                self.screen_mode = self.screen_mode.next();
                                self.status_message = self.screen_mode.label().into();
                            }
                        });
                    });
            });
    }

    fn show_canvas_workspace(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(StudioTheme::CANVAS_BG))
            .show(ctx, |ui| {
                // Document Tabs Bar (Photato format: "Name @ 100% (ActiveLayer, RGB/8) *")
                let docked_indices: Vec<usize> = self
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| !t.floating)
                    .map(|(i, _)| i)
                    .collect();
                if !docked_indices.is_empty() {
                    egui::Frame::NONE
                        .fill(StudioTheme::TAB)
                        .inner_margin(egui::Margin::symmetric(6, 3))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let mut close_idx = None;
                                let mut close_others_idx = None;
                                let mut close_all_req = false;
                                let mut float_idx = None;
                                let mut float_all_req = false;
                                let mut consolidate_req = false;
                                let mut duplicate_idx = None;
                                let has_any_floating = self.tabs.iter().any(|t| t.floating);

                                for &idx in &docked_indices {
                                    let tab = &self.tabs[idx];
                                    let layer_name = tab
                                        .doc
                                        .active_layer_id
                                        .and_then(|id| tab.doc.layer(id))
                                        .map(|l| l.name.as_str())
                                        .unwrap_or("Layer");
                                    let depth_str = match tab.doc.depth {
                                        PixelDepth::U8 => "8",
                                        PixelDepth::U16 => "16",
                                        PixelDepth::F32 => "32",
                                    };
                                    let title = format!(
                                        "{} @ {:.0}% ({}, {:?}/{}){}",
                                        tab.doc.name,
                                        tab.zoom * 100.0,
                                        layer_name,
                                        tab.doc.color_mode,
                                        depth_str,
                                        if tab.dirty { " *" } else { "" }
                                    );
                                    let is_active = idx == self.active_tab;
                                    let tab_resp = ui.selectable_label(is_active, title);
                                    if tab_resp.clicked() {
                                        self.active_tab = idx;
                                    }
                                    tab_resp.context_menu(|ui| {
                                        if ui.button("Float in Window").clicked() {
                                            float_idx = Some(idx);
                                            ui.close_menu();
                                        }
                                        if ui.button("Float All in Windows").clicked() {
                                            float_all_req = true;
                                            ui.close_menu();
                                        }
                                        if ui
                                            .add_enabled(
                                                has_any_floating,
                                                egui::Button::new("Consolidate All to Tabs"),
                                            )
                                            .clicked()
                                        {
                                            consolidate_req = true;
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui.button("Duplicate Document").clicked() {
                                            duplicate_idx = Some(idx);
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui.button("Close  (⌘W)").clicked() {
                                            close_idx = Some(idx);
                                            ui.close_menu();
                                        }
                                        if self.tabs.len() > 1 && ui.button("Close Others").clicked() {
                                            close_others_idx = Some(idx);
                                            ui.close_menu();
                                        }
                                        if ui.button("Close All").clicked() {
                                            close_all_req = true;
                                            ui.close_menu();
                                        }
                                    });
                                    // Always show a clickable `×` close button on EVERY tab!
                                    if ui
                                        .small_button("×")
                                        .on_hover_text("Close Document (⌘W)")
                                        .clicked()
                                    {
                                        close_idx = Some(idx);
                                    }
                                }
                                if let Some(fi) = float_idx {
                                    self.float_tab(fi);
                                } else if float_all_req {
                                    self.float_all_tabs();
                                } else if consolidate_req {
                                    self.consolidate_all_tabs();
                                } else if let Some(di) = duplicate_idx {
                                    self.duplicate_tab(di);
                                } else if let Some(ci) = close_idx {
                                    self.request_close_tab(ci);
                                } else if let Some(keep_i) = close_others_idx {
                                    self.active_tab = keep_i;
                                    self.close_other_tabs();
                                } else if close_all_req {
                                    self.close_all_tabs();
                                }
                            });
                        });
                }

                // If no docked document is open (clean dark startup workspace or all tabs floated),
                // render the Photoshop-style dark empty home workspace instead of a blinding white canvas!
                // Never clobber `self.active_tab` when the user is actively editing a floating document!
                let active_is_docked = self
                    .tabs
                    .get(self.active_tab)
                    .is_some_and(|t| !t.floating);
                let docked_display_idx = if active_is_docked {
                    Some(self.active_tab)
                } else {
                    docked_indices.first().copied()
                };
                let Some(display_idx) = docked_display_idx else {
                    let avail = ui.available_rect_before_wrap();
                    self.last_viewport_size = avail.size();
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(avail), |ui| {
                        ui.centered_and_justified(|ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space((avail.height() * 0.28).max(24.0));
                                ui.label(
                                    egui::RichText::new("Russet")
                                        .size(32.0)
                                        .strong()
                                        .color(egui::Color32::from_rgb(232, 235, 242)),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(
                                        "Photato on Rust · Native Cross-Platform Image Editor",
                                    )
                                    .size(13.0)
                                    .color(egui::Color32::from_rgb(168, 172, 180)),
                                );
                                ui.add_space(18.0);
                                ui.horizontal(|ui| {
                                    let total_w = if self.tabs.is_empty() { 340.0 } else { 490.0 };
                                    let pad = ((ui.available_width() - total_w) * 0.5).max(0.0);
                                    ui.add_space(pad);
                                    if ui
                                        .add(
                                            egui::Button::new("  New Document…  ")
                                                .fill(StudioTheme::ACCENT),
                                        )
                                        .clicked()
                                    {
                                        self.open_new_document_dialog();
                                    }
                                    ui.add_space(8.0);
                                    if ui.button("  Open…  ").clicked() {
                                        self.open_file_dialog();
                                    }
                                    ui.add_space(8.0);
                                    if ui.button("  New from Clipboard  ").clicked() {
                                        self.new_from_clipboard();
                                    }
                                    if !self.tabs.is_empty() {
                                        ui.add_space(8.0);
                                        if ui.button("  Consolidate All to Tabs  ").clicked() {
                                            self.consolidate_all_tabs();
                                        }
                                    }
                                });
                                ui.add_space(12.0);
                                ui.label(
                                    egui::RichText::new(
                                        "⌘N New  ·  ⌘O Open  ·  Drag & drop PSD / PSB / PNG / JPEG / TIFF / EXR / .photato",
                                    )
                                    .size(11.0)
                                    .color(egui::Color32::from_rgb(132, 136, 144)),
                                );
                            });
                        });
                    });
                    return;
                };

                self.show_canvas_viewport(ctx, ui, display_idx, false);
            });
    }

    /// Unified interactive canvas viewport shared by BOTH docked tabs and floating document windows.
    /// Guarantees 100% identical tools, live marching ants, OS cursors, modifier keys, and first-click
    /// responsiveness in every document window.
    fn show_canvas_viewport(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        tab_idx: usize,
        is_floating: bool,
    ) -> bool {
        let mut modified = false;
        let avail = ui.available_rect_before_wrap();
        if is_floating {
            if let Some(tab) = self.tabs.get_mut(tab_idx) {
                tab.last_float_viewport_size = Some(avail.size());
            }
        } else {
            self.last_viewport_size = avail.size();
        }
        let resp = ui.allocate_rect(avail, egui::Sense::click_and_drag());

        // First-click activation: pressing inside ANY document window (docked or floating)
        // immediately makes it active AND executes the tool on that very same click!
        let pointer_pressed_here = ctx.input(|i| {
            i.pointer.primary_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| avail.contains(p))
        });
        let pointer_released = ctx.input(|i| i.pointer.primary_released());
        let pointer_down_here = resp.is_pointer_button_down_on()
            || (pointer_pressed_here)
            || (self.active_tab == tab_idx
                && ctx.input(|i| i.pointer.primary_down())
                && (self.marquee_live_rect.is_some()
                    || self.zoom_drag_start.is_some()
                    || self.stroke_active
                    || self.temp_move_active
                    || self.move_origin_canvas.is_some()));
        if (pointer_pressed_here
            || resp.drag_started()
            || resp.clicked()
            || resp.secondary_clicked())
            && self.active_tab != tab_idx
        {
            self.active_tab = tab_idx;
            modified = true;
        }
        let target_tab = tab_idx;
        let is_active_viewport = self.active_tab == tab_idx;

        // 100% Multitouch Trackpad & Touch Gestures (Pinch-to-Zoom, 2-Finger Pan, Twist Rotation, Smart Zoom)
        let tp_native = if is_active_viewport {
            self.trackpad.drain()
        } else {
            Default::default()
        };
        let anchor_pos = resp.hover_pos().unwrap_or_else(|| avail.center());
        if resp.hovered() {
            let (zoom_delta, multi_touch, wheel_events) = ctx.input(|i| {
                let mut wheels = Vec::new();
                for ev in &i.events {
                    if let egui::Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                    } = ev
                    {
                        wheels.push((*unit, *delta, *modifiers));
                    }
                }
                (i.zoom_delta(), i.multi_touch(), wheels)
            });

            // 1. Pinch-to-zoom (macOS PinchGesture, Windows Precision Touchpad, Linux libinput, Ctrl/Cmd+Scroll)
            if (zoom_delta - 1.0).abs() > 1e-4 {
                let z_anchor = multi_touch.map(|m| m.center_pos).unwrap_or(anchor_pos);
                if let Some(tab) = self.tabs.get_mut(target_tab) {
                    apply_anchored_zoom(
                        &mut tab.zoom,
                        &mut tab.pan,
                        avail.center(),
                        z_anchor,
                        zoom_delta,
                    );
                    modified = true;
                }
            }

            // 2. Multi-touch translation & twist rotation (touchscreens & raw touchpads)
            if let Some(mt) = multi_touch {
                if let Some(tab) = self.tabs.get_mut(target_tab) {
                    tab.pan += mt.translation_delta;
                    if mt.rotation_delta.abs() > 1e-4 {
                        tab.view_rotation_rad = (tab.view_rotation_rad + mt.rotation_delta)
                            .rem_euclid(std::f32::consts::TAU);
                        if tab.view_rotation_rad > std::f32::consts::PI {
                            tab.view_rotation_rad -= std::f32::consts::TAU;
                        }
                    }
                    modified = true;
                }
            }

            // 3. Native macOS two-finger twist rotation (NSEventMask::Rotate)
            if tp_native.rotation_rad.abs() > 1e-4 {
                if let Some(tab) = self.tabs.get_mut(target_tab) {
                    let mut next = tab.view_rotation_rad + tp_native.rotation_rad;
                    if next > std::f32::consts::PI {
                        next -= std::f32::consts::TAU;
                    } else if next < -std::f32::consts::PI {
                        next += std::f32::consts::TAU;
                    }
                    // Gentle magnetic detent when crossing 0 degrees
                    if next.abs() < 0.018 && tab.view_rotation_rad.abs() >= 0.018 {
                        next = 0.0;
                    }
                    tab.view_rotation_rad = next;
                    modified = true;
                }
            }

            // 4. Native macOS two-finger double-tap Smart Zoom (toggles Fit <-> 100% under cursor)
            if tp_native.smart_magnify_taps > 0 {
                let is_near_100 = self
                    .tabs
                    .get(target_tab)
                    .map(|t| (t.zoom - 1.0).abs() < 0.08)
                    .unwrap_or(false);
                if is_near_100 {
                    self.active_tab = target_tab;
                    self.fit_active_canvas();
                    modified = true;
                } else if let Some(tab) = self.tabs.get_mut(target_tab) {
                    let factor = 1.0 / tab.zoom.max(0.05);
                    apply_anchored_zoom(
                        &mut tab.zoom,
                        &mut tab.pan,
                        avail.center(),
                        anchor_pos,
                        factor,
                    );
                    modified = true;
                }
            }

            // 5. Trackpad 2-finger smooth inertial pan (MouseWheelUnit::Point) vs Mouse Wheel zoom (Line/Page)
            for (unit, delta, mods) in wheel_events {
                if let Some(tab) = self.tabs.get_mut(target_tab) {
                    match unit {
                        egui::MouseWheelUnit::Point => {
                            if mods.alt {
                                // Option/Alt + 2-finger scroll zooms smoothly around cursor
                                let factor = (delta.y * 0.006).exp();
                                apply_anchored_zoom(
                                    &mut tab.zoom,
                                    &mut tab.pan,
                                    avail.center(),
                                    anchor_pos,
                                    factor,
                                );
                                modified = true;
                            } else if !mods.command && !mods.ctrl {
                                // Native 2-finger trackpad swipe pans smoothly in 2D with OS inertia!
                                tab.pan += delta;
                                modified = true;
                            }
                        }
                        egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page => {
                            if mods.shift {
                                tab.pan.x += delta.y * 42.0;
                                modified = true;
                            } else if !mods.command && !mods.ctrl {
                                let factor = (delta.y * 0.12).exp();
                                apply_anchored_zoom(
                                    &mut tab.zoom,
                                    &mut tab.pan,
                                    avail.center(),
                                    anchor_pos,
                                    factor,
                                );
                                modified = true;
                            }
                        }
                    }
                }
            }
        }

        let (space_held, mod_cmd, mod_shift, mod_alt) = ctx.input(|i| {
            (
                i.key_down(egui::Key::Space),
                i.modifiers.command,
                i.modifiers.shift,
                i.modifiers.alt,
            )
        });
        let (
            doc_w,
            doc_h,
            zoom,
            pan,
            view_rot,
            tex_id,
            has_sel,
            sel_rect_opt,
            sel_contour,
            guides,
            crop_rect,
            active_path_view,
        ) = {
            let Some(tab) = self.tabs.get_mut(target_tab) else {
                return false;
            };
            let tid = tab.ensure_texture(ctx).map(|t| t.id());
            tab.ensure_selection_contour();
            let sel_bb = tab.doc.selection.as_ref().and_then(|sel| {
                let (mut x0, mut y0, mut x1, mut y1) = (sel.width, sel.height, 0u32, 0u32);
                let mut any = false;
                for y in 0..sel.height {
                    for x in 0..sel.width {
                        if sel.coverage[(y * sel.width + x) as usize] > 0 {
                            any = true;
                            x0 = x0.min(x);
                            y0 = y0.min(y);
                            x1 = x1.max(x);
                            y1 = y1.max(y);
                        }
                    }
                }
                any.then_some((x0 as f32, y0 as f32, (x1 + 1) as f32, (y1 + 1) as f32))
            });
            let apath = tab
                .active_path
                .and_then(|pi| tab.paths.get(pi))
                .map(|p| (p.points.clone(), p.closed));
            (
                tab.doc.width as f32,
                tab.doc.height as f32,
                tab.zoom,
                tab.pan,
                tab.view_rotation_rad,
                tid,
                tab.doc.selection.is_some(),
                sel_bb,
                tab.selection_contour.clone(),
                tab.doc.guides.clone(),
                tab.crop_rect,
                apath,
            )
        };

                let par_scale = if self.overlays.par_correction {
                    self.overlays.par.factor()
                } else {
                    1.0
                };
                let canvas_size = egui::vec2(doc_w * zoom * par_scale, doc_h * zoom);
                let canvas_center = avail.center() + pan;
                let canvas_rect = egui::Rect::from_center_size(canvas_center, canvas_size);

                let painter = ui.painter_at(avail);
                if self.overlays.pattern_preview {
                    for ty in -1..=1 {
                        for tx in -1..=1 {
                            if tx == 0 && ty == 0 {
                                continue;
                            }
                            let tile_center = canvas_center
                                + egui::vec2(tx as f32 * canvas_size.x, ty as f32 * canvas_size.y);
                            draw_canvas_quad(
                                &painter,
                                tex_id,
                                tile_center,
                                egui::vec2(doc_w * par_scale, doc_h),
                                zoom,
                                view_rot,
                                self.vis.view_flip_horizontal,
                            );
                        }
                    }
                }
                draw_canvas_quad(
                    &painter,
                    tex_id,
                    canvas_center,
                    egui::vec2(doc_w * par_scale, doc_h),
                    zoom,
                    view_rot,
                    self.vis.view_flip_horizontal,
                );
                if self.overlays.pattern_preview {
                    painter.rect_stroke(
                        canvas_rect,
                        0.0,
                        egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(76, 175, 255)),
                        egui::StrokeKind::Outside,
                    );
                }

                let c2s = |cx: f32, cy: f32| {
                    canvas_to_screen(cx, cy, canvas_center, doc_w, doc_h, zoom, view_rot)
                };

                // Pixel Grid overlay (`View > Show > Pixel Grid` at >= 800% zoom)
                if self.overlays.show_extras && self.overlays.show_pixel_grid && zoom >= 8.0 {
                    let pcol = egui::Color32::from_rgba_unmultiplied(200, 200, 210, 65);
                    let vx0 = ((avail.left() - canvas_rect.left()) / zoom).floor().max(0.0) as i32;
                    let vx1 = ((avail.right() - canvas_rect.left()) / zoom).ceil().min(doc_w) as i32;
                    let vy0 = ((avail.top() - canvas_rect.top()) / zoom).floor().max(0.0) as i32;
                    let vy1 = ((avail.bottom() - canvas_rect.top()) / zoom).ceil().min(doc_h) as i32;
                    if (vx1 - vx0) <= 240 && (vy1 - vy0) <= 240 {
                        for x in vx0..=vx1 {
                            painter.line_segment(
                                [c2s(x as f32, vy0 as f32), c2s(x as f32, vy1 as f32)],
                                egui::Stroke::new(0.5_f32, pcol),
                            );
                        }
                        for y in vy0..=vy1 {
                            painter.line_segment(
                                [c2s(vx0 as f32, y as f32), c2s(vx1 as f32, y as f32)],
                                egui::Stroke::new(0.5_f32, pcol),
                            );
                        }
                    }
                }

                // Active Layer Edges overlay (`View > Show > Layer Edges`)
                if self.overlays.show_extras && self.overlays.show_layer_edges {
                    if let Some(tab) = self.tabs.get(self.active_tab) {
                        if let Some(l) = tab.doc.active_layer_id.and_then(|id| tab.doc.layer(id)) {
                            let (lw, lh) = l
                                .raster_surface()
                                .map(|s| (s.width() as f32, s.height() as f32))
                                .unwrap_or((doc_w, doc_h));
                            let ox = l.offset_x as f32;
                            let oy = l.offset_y as f32;
                            let est = egui::Stroke::new(1.2_f32, StudioTheme::ACCENT);
                            painter.line_segment([c2s(ox, oy), c2s(ox + lw, oy)], est);
                            painter.line_segment([c2s(ox + lw, oy), c2s(ox + lw, oy + lh)], est);
                            painter.line_segment([c2s(ox + lw, oy + lh), c2s(ox, oy + lh)], est);
                            painter.line_segment([c2s(ox, oy + lh), c2s(ox, oy)], est);
                        }
                    }
                }

                // Quick Compare Before/After split divider (`View > Quick Compare`)
                if self.overlays.quick_compare {
                    let split_x =
                        canvas_rect.left() + canvas_rect.width() * self.overlays.quick_compare_split.clamp(0.05, 0.95);
                    if let Some(hp) = resp.interact_pointer_pos() {
                        if resp.dragged() && (hp.x - split_x).abs() < 24.0 {
                            self.overlays.quick_compare_split =
                                ((hp.x - canvas_rect.left()) / canvas_rect.width().max(1.0)).clamp(0.05, 0.95);
                        }
                    }
                    painter.line_segment(
                        [
                            egui::pos2(split_x, canvas_rect.top()),
                            egui::pos2(split_x, canvas_rect.bottom()),
                        ],
                        egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 200, 60)),
                    );
                    painter.text(
                        egui::pos2(split_x - 8.0, canvas_rect.top() + 8.0),
                        egui::Align2::RIGHT_TOP,
                        "BEFORE",
                        egui::FontId::proportional(11.0),
                        egui::Color32::from_rgb(255, 220, 120),
                    );
                    painter.text(
                        egui::pos2(split_x + 8.0, canvas_rect.top() + 8.0),
                        egui::Align2::LEFT_TOP,
                        "AFTER",
                        egui::FontId::proportional(11.0),
                        egui::Color32::from_rgb(130, 225, 255),
                    );
                }

                // Soft-Proof / Gamut Warning / Pattern Preview HUD badge
                if self.overlays.proof_colors
                    || self.overlays.gamut_warning
                    || self.overlays.pattern_preview
                    || self.vis.quick_mask_mode
                {
                    let mut tags = Vec::new();
                    if self.overlays.proof_colors {
                        tags.push(format!("Proof: {}", self.overlays.proof_setup.label()));
                    }
                    if self.overlays.gamut_warning {
                        tags.push("Gamut Warning".into());
                    }
                    if self.overlays.pattern_preview {
                        tags.push("Pattern Preview".into());
                    }
                    if self.vis.quick_mask_mode {
                        tags.push("Quick Mask".into());
                    }
                    painter.text(
                        avail.right_top() + egui::vec2(-12.0, 10.0),
                        egui::Align2::RIGHT_TOP,
                        tags.join("  •  "),
                        egui::FontId::proportional(11.5),
                        egui::Color32::from_rgb(255, 210, 95),
                    );
                }

                // Grid overlay (⌘')
                let gstep = self.prefs.grid_spacing_px.max(8.0);
                if self.overlays.show_extras && self.vis.show_grid && gstep * zoom >= 6.0 {
                    let gc = self.prefs.grid_color;
                    let grid_col = egui::Color32::from_rgba_unmultiplied(gc[0], gc[1], gc[2], 75);
                    let mut gx = 0.0;
                    while gx <= doc_w {
                        painter.line_segment(
                            [c2s(gx, 0.0), c2s(gx, doc_h)],
                            egui::Stroke::new(1.0_f32, grid_col),
                        );
                        gx += gstep;
                    }
                    let mut gy = 0.0;
                    while gy <= doc_h {
                        painter.line_segment(
                            [c2s(0.0, gy), c2s(doc_w, gy)],
                            egui::Stroke::new(1.0_f32, grid_col),
                        );
                        gy += gstep;
                    }
                }

                // Guides overlay (⌘;)
                if self.overlays.show_extras && self.vis.show_guides {
                    let gc = self.prefs.guide_color;
                    let guide_col = egui::Color32::from_rgb(gc[0], gc[1], gc[2]);
                    for g in &guides {
                        match *g {
                            Guide::Horizontal(py) => {
                                painter.line_segment(
                                    [c2s(-doc_w, py), c2s(doc_w * 2.0, py)],
                                    egui::Stroke::new(1.0_f32, guide_col),
                                );
                            }
                            Guide::Vertical(px) => {
                                painter.line_segment(
                                    [c2s(px, -doc_h), c2s(px, doc_h * 2.0)],
                                    egui::Stroke::new(1.0_f32, guide_col),
                                );
                            }
                        }
                    }
                }

                // Arbitrary-contour animated marching ants & Quick Mask ruby overlay
                let ants_phase = (ctx.input(|i| i.time) as f32 * 22.0).rem_euclid(8.0);
                let replacing_marquee = is_active_viewport
                    && self.marquee_live_rect.is_some()
                    && self.marquee_drag_mode == SelectionCombineMode::New;
                if has_sel && self.vis.show_selection_edges && !replacing_marquee {
                    if let Some((sx0, sy0, sx1, sy1)) = sel_rect_opt {
                        if self.vis.quick_mask_mode {
                            painter.add(egui::Shape::convex_polygon(
                                vec![c2s(sx0, sy0), c2s(sx1, sy0), c2s(sx1, sy1), c2s(sx0, sy1)],
                                egui::Color32::from_rgba_unmultiplied(235, 35, 35, 90),
                                egui::Stroke::NONE,
                            ));
                        }
                    }
                    if !sel_contour.is_empty() {
                        ctx.request_repaint_after(std::time::Duration::from_millis(60));
                        for &((x0, y0), (x1, y1)) in &sel_contour {
                            let p0 = c2s(x0, y0);
                            let p1 = c2s(x1, y1);
                            let diag = (p0.x + p0.y + ants_phase).rem_euclid(8.0);
                            let col = if diag < 4.0 {
                                egui::Color32::WHITE
                            } else {
                                egui::Color32::BLACK
                            };
                            painter.line_segment([p0, p1], egui::Stroke::new(1.25_f32, col));
                        }
                    }
                }

                // Live Marquee / Elliptical Marquee 60fps marching ants preview (visible on pixel 1!)
                if is_active_viewport {
                    if let Some((ms, me, is_ell)) = self.marquee_live_rect {
                        let constrain = mod_shift && !self.marquee_start_shift;
                        let from_ctr = mod_alt && !self.marquee_start_alt;
                        let (rx0, ry0, rx1, ry1) =
                            compute_constrained_rect(ms, me, constrain, from_ctr);
                        ctx.request_repaint_after(std::time::Duration::from_millis(40));
                        if is_ell {
                            let p0 = c2s(rx0, ry0);
                            let p1 = c2s(rx1, ry1);
                            draw_marching_ants_ellipse(
                                &painter,
                                egui::Rect::from_two_pos(p0, p1),
                                ants_phase,
                            );
                        } else {
                            let corners = [
                                c2s(rx0, ry0),
                                c2s(rx1, ry0),
                                c2s(rx1, ry1),
                                c2s(rx0, ry1),
                            ];
                            draw_marching_ants_polyline(&painter, &corners, true, ants_phase);
                        }
                    }
                }

                // Live Gradient drag vector overlay (with Shift 45-degree snap preview)
                if is_active_viewport && self.tool == ActiveTool::Gradient {
                    if let (Some((gx0, gy0)), Some(hp)) = (self.drag_start, resp.hover_pos()) {
                        let raw_end = screen_to_canvas(hp, canvas_center, doc_w, doc_h, zoom, view_rot);
                        let (gx1, gy1) = if mod_shift {
                            snap_point_45((gx0, gy0), raw_end)
                        } else {
                            raw_end
                        };
                        let p0 = c2s(gx0, gy0);
                        let p1 = c2s(gx1, gy1);
                        painter.line_segment([p0, p1], egui::Stroke::new(2.0_f32, egui::Color32::BLACK));
                        painter.line_segment([p0, p1], egui::Stroke::new(1.2_f32, egui::Color32::WHITE));
                        painter.circle_filled(p0, 3.5, egui::Color32::WHITE);
                        painter.circle_stroke(p0, 3.5, egui::Stroke::new(1.0_f32, egui::Color32::BLACK));
                        painter.circle_filled(p1, 3.5, StudioTheme::ACCENT);
                    }
                }

                // Live Lasso rubber-band polyline with marching ants
                if is_active_viewport && !self.lasso_points.is_empty() {
                    let mut screen_pts: Vec<egui::Pos2> =
                        self.lasso_points.iter().map(|&(x, y)| c2s(x, y)).collect();
                    if let Some(hp) = resp.hover_pos() {
                        if self.tool == ActiveTool::PolygonLasso {
                            screen_pts.push(hp);
                        }
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    draw_marching_ants_polyline(&painter, &screen_pts, false, ants_phase);
                }

                // Active Vector Path overlay + anchor handles (rotation-aware)
                if let Some((pts, closed)) = &active_path_view {
                    if !pts.is_empty() {
                        let sp: Vec<egui::Pos2> = pts.iter().map(|&(x, y)| c2s(x, y)).collect();
                        for seg in sp.windows(2) {
                            painter.line_segment(
                                [seg[0], seg[1]],
                                egui::Stroke::new(1.5_f32, StudioTheme::ACCENT),
                            );
                        }
                        if *closed && sp.len() >= 3 {
                            painter.line_segment(
                                [*sp.last().unwrap(), sp[0]],
                                egui::Stroke::new(1.5_f32, StudioTheme::ACCENT),
                            );
                        }
                        for (idx, &pt) in sp.iter().enumerate() {
                            let is_sel = self.tool == ActiveTool::DirectSelection
                                && self.direct_sel_vertex == Some(idx);
                            let sz = if is_sel { 9.0 } else { 6.0 };
                            let hr = egui::Rect::from_center_size(pt, egui::vec2(sz, sz));
                            painter.rect_filled(
                                hr,
                                0.0,
                                if is_sel {
                                    StudioTheme::ACCENT
                                } else {
                                    egui::Color32::WHITE
                                },
                            );
                            painter.rect_stroke(
                                hr,
                                0.0,
                                egui::Stroke::new(1.0_f32, StudioTheme::ACCENT),
                                egui::StrokeKind::Outside,
                            );
                        }
                    }
                }

                // Slice Tool overlays (numbered Photoshop blue slice boxes)
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    if !tab.slices.is_empty() {
                        let slice_col = egui::Color32::from_rgb(58, 152, 245);
                        for (idx, &[sx, sy, sw, sh]) in tab.slices.iter().enumerate() {
                            let p0 = c2s(sx as f32, sy as f32);
                            let p1 = c2s((sx + sw) as f32, sy as f32);
                            let p2 = c2s((sx + sw) as f32, (sy + sh) as f32);
                            let p3 = c2s(sx as f32, (sy + sh) as f32);
                            let st = egui::Stroke::new(1.5_f32, slice_col);
                            painter.line_segment([p0, p1], st);
                            painter.line_segment([p1, p2], st);
                            painter.line_segment([p2, p3], st);
                            painter.line_segment([p3, p0], st);
                            let badge = egui::Rect::from_min_size(p0, egui::vec2(22.0, 15.0));
                            painter.rect_filled(badge, 2.0, slice_col);
                            painter.text(
                                badge.center(),
                                egui::Align2::CENTER_CENTER,
                                format!("{:02}", idx + 1),
                                egui::FontId::proportional(10.0),
                                egui::Color32::WHITE,
                            );
                        }
                    }
                    // Frame Tool placeholder overlay (crossed diagonals)
                    if let Some(([fx, fy, fw, fh], ell)) = tab.frame_rect {
                        let p0 = c2s(fx as f32, fy as f32);
                        let p1 = c2s((fx + fw) as f32, fy as f32);
                        let p2 = c2s((fx + fw) as f32, (fy + fh) as f32);
                        let p3 = c2s(fx as f32, (fy + fh) as f32);
                        let st = egui::Stroke::new(1.5_f32, StudioTheme::ACCENT);
                        if ell {
                            let c = c2s(fx as f32 + fw as f32 * 0.5, fy as f32 + fh as f32 * 0.5);
                            let r = (fw.min(fh) as f32 * 0.5 * zoom).max(4.0);
                            painter.circle_stroke(c, r, st);
                        } else {
                            painter.line_segment([p0, p1], st);
                            painter.line_segment([p1, p2], st);
                            painter.line_segment([p2, p3], st);
                            painter.line_segment([p3, p0], st);
                        }
                        let diag = egui::Stroke::new(
                            1.0_f32,
                            egui::Color32::from_rgba_unmultiplied(76, 153, 240, 165),
                        );
                        painter.line_segment([p0, p2], diag);
                        painter.line_segment([p1, p3], diag);
                    }
                    // Count Tool numbered markers
                    if !tab.count_markers.is_empty() {
                        for (idx, &(mx, my)) in tab.count_markers.iter().enumerate() {
                            let sp = c2s(mx, my);
                            painter.circle_filled(sp, 9.0, egui::Color32::from_rgb(245, 200, 38));
                            painter.circle_stroke(
                                sp,
                                9.0,
                                egui::Stroke::new(1.25_f32, egui::Color32::from_rgb(25, 28, 36)),
                            );
                            painter.text(
                                sp,
                                egui::Align2::CENTER_CENTER,
                                format!("{}", idx + 1),
                                egui::FontId::proportional(10.5),
                                egui::Color32::from_rgb(20, 22, 28),
                            );
                        }
                    }
                }

                // Live Shape / Slice / Frame drag preview overlay
                if matches!(
                    self.tool,
                    ActiveTool::Rectangle
                        | ActiveTool::Ellipse
                        | ActiveTool::Triangle
                        | ActiveTool::Polygon
                        | ActiveTool::Star
                        | ActiveTool::Line
                        | ActiveTool::CustomShape
                        | ActiveTool::Slice
                        | ActiveTool::SliceSelect
                        | ActiveTool::Frame
                ) {
                    if let (Some((x0, y0)), Some(hp)) = (self.drag_start, resp.hover_pos()) {
                        let p0 = canvas_rect.min + egui::vec2(x0 * zoom, y0 * zoom);
                        let p1 = hp;
                        let r = egui::Rect::from_two_pos(p0, p1);
                        if self.tool == ActiveTool::Line {
                            painter.line_segment([p0, p1], egui::Stroke::new(1.5_f32, StudioTheme::ACCENT));
                        } else {
                            painter.rect_stroke(
                                r,
                                0.0,
                                egui::Stroke::new(1.25_f32, StudioTheme::ACCENT),
                                egui::StrokeKind::Outside,
                            );
                        }
                    }
                }

                // Full Photoshop Crop overlay (dimmed exterior + Rule-of-Thirds grid + corner brackets)
                if let Some([cx, cy, cw, ch]) = crop_rect {
                    let cr = egui::Rect::from_min_size(
                        canvas_rect.min + egui::vec2(cx as f32 * zoom, cy as f32 * zoom),
                        egui::vec2(cw as f32 * zoom, ch as f32 * zoom),
                    );
                    let dim = egui::Color32::from_rgba_unmultiplied(0, 0, 0, 145);
                    // Top, bottom, left, right dimmed regions
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            canvas_rect.min,
                            egui::pos2(canvas_rect.right(), cr.top().max(canvas_rect.top())),
                        ),
                        0.0,
                        dim,
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(canvas_rect.left(), cr.bottom().min(canvas_rect.bottom())),
                            canvas_rect.max,
                        ),
                        0.0,
                        dim,
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(canvas_rect.left(), cr.top()),
                            egui::pos2(cr.left().max(canvas_rect.left()), cr.bottom()),
                        ),
                        0.0,
                        dim,
                    );
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(cr.right().min(canvas_rect.right()), cr.top()),
                            egui::pos2(canvas_rect.right(), cr.bottom()),
                        ),
                        0.0,
                        dim,
                    );
                    // Rule of Thirds grid lines
                    let third_col = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 110);
                    for i in 1..=2 {
                        let f = i as f32 / 3.0;
                        let gx = cr.left() + cr.width() * f;
                        let gy = cr.top() + cr.height() * f;
                        painter.line_segment(
                            [egui::pos2(gx, cr.top()), egui::pos2(gx, cr.bottom())],
                            egui::Stroke::new(1.0_f32, third_col),
                        );
                        painter.line_segment(
                            [egui::pos2(cr.left(), gy), egui::pos2(cr.right(), gy)],
                            egui::Stroke::new(1.0_f32, third_col),
                        );
                    }
                    painter.rect_stroke(
                        cr,
                        0.0,
                        egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
                        egui::StrokeKind::Outside,
                    );
                    // Thick white corner brackets
                    let bl = 12.0f32.min(cr.width() * 0.25).min(cr.height() * 0.25);
                    let bst = egui::Stroke::new(3.0_f32, egui::Color32::WHITE);
                    for (corner, sx, sy) in [
                        (cr.left_top(), 1.0, 1.0),
                        (cr.right_top(), -1.0, 1.0),
                        (cr.left_bottom(), 1.0, -1.0),
                        (cr.right_bottom(), -1.0, -1.0),
                    ] {
                        painter.line_segment([corner, corner + egui::vec2(sx * bl, 0.0)], bst);
                        painter.line_segment([corner, corner + egui::vec2(0.0, sy * bl)], bst);
                    }
                }

                // Free Transform (⌘T) 8-handle bounding box overlay
                if let Some(ft) = &self.free_transform {
                    let sw = ft.orig_surface.width() as f32 * ft.scale_x;
                    let sh = ft.orig_surface.height() as f32 * ft.scale_y;
                    let center_x = ft.orig_offset_x as f32
                        + ft.orig_surface.width() as f32 * 0.5
                        + ft.dx;
                    let center_y = ft.orig_offset_y as f32
                        + ft.orig_surface.height() as f32 * 0.5
                        + ft.dy;
                    let (sa, ca) = ft.angle_deg.to_radians().sin_cos();
                    let xform = |lx: f32, ly: f32| -> egui::Pos2 {
                        let rx = lx * ca - ly * sa + center_x;
                        let ry = lx * sa + ly * ca + center_y;
                        canvas_rect.min + egui::vec2(rx * zoom, ry * zoom)
                    };
                    let hw = sw * 0.5;
                    let hh = sh * 0.5;
                    let c_tl = xform(-hw, -hh);
                    let c_tr = xform(hw, -hh);
                    let c_br = xform(hw, hh);
                    let c_bl = xform(-hw, hh);
                    let st = egui::Stroke::new(1.5_f32, StudioTheme::ACCENT);
                    painter.line_segment([c_tl, c_tr], st);
                    painter.line_segment([c_tr, c_br], st);
                    painter.line_segment([c_br, c_bl], st);
                    painter.line_segment([c_bl, c_tl], st);
                    // 8 transform handles (corners + edge midpoints)
                    for pt in [
                        c_tl,
                        c_tr,
                        c_br,
                        c_bl,
                        xform(0.0, -hh),
                        xform(0.0, hh),
                        xform(-hw, 0.0),
                        xform(hw, 0.0),
                    ] {
                        let hr = egui::Rect::from_center_size(pt, egui::vec2(7.0, 7.0));
                        painter.rect_filled(hr, 0.0, egui::Color32::WHITE);
                        painter.rect_stroke(
                            hr,
                            0.0,
                            egui::Stroke::new(1.2_f32, StudioTheme::ACCENT),
                            egui::StrokeKind::Outside,
                        );
                    }
                    // Pivot crosshair
                    let ctr = xform(0.0, 0.0);
                    painter.circle_stroke(ctr, 4.0, st);
                }

                // Rulers overlay (⌘R)
                if self.vis.show_rulers {
                    let rbg = StudioTheme::TAB;
                    let rfg = egui::Color32::from_rgb(190, 190, 195);
                    let top_r =
                        egui::Rect::from_min_size(avail.min, egui::vec2(avail.width(), 18.0));
                    let left_r =
                        egui::Rect::from_min_size(avail.min, egui::vec2(18.0, avail.height()));
                    painter.rect_filled(top_r, 0.0, rbg);
                    painter.rect_filled(left_r, 0.0, rbg);
                    let tick_px = (100.0f32).max((50.0 / zoom).round());
                    let mut v = 0.0;
                    while v <= doc_w {
                        let sx = canvas_rect.left() + v * zoom;
                        if sx >= avail.left() + 18.0 && sx <= avail.right() {
                            painter.line_segment(
                                [
                                    egui::pos2(sx, avail.top() + 10.0),
                                    egui::pos2(sx, avail.top() + 18.0),
                                ],
                                egui::Stroke::new(1.0_f32, rfg),
                            );
                        }
                        v += tick_px;
                    }
                    let mut vy = 0.0;
                    while vy <= doc_h {
                        let sy = canvas_rect.top() + vy * zoom;
                        if sy >= avail.top() + 18.0 && sy <= avail.bottom() {
                            painter.line_segment(
                                [
                                    egui::pos2(avail.left() + 10.0, sy),
                                    egui::pos2(avail.left() + 18.0, sy),
                                ],
                                egui::Stroke::new(1.0_f32, rfg),
                            );
                        }
                        vy += tick_px;
                    }
                }

                // Live Ruler measurement overlay
                if let (Some((rx0, ry0)), Some((rx1, ry1))) = (self.ruler.start, self.ruler.end) {
                    let p0 = canvas_rect.min + egui::vec2(rx0 * zoom, ry0 * zoom);
                    let p1 = canvas_rect.min + egui::vec2(rx1 * zoom, ry1 * zoom);
                    painter.line_segment([p0, p1], egui::Stroke::new(1.5_f32, StudioTheme::ACCENT));
                    painter.circle_filled(p0, 3.5, egui::Color32::WHITE);
                    painter.circle_filled(p1, 3.5, StudioTheme::ACCENT);
                }

                // Artboard frames & top-left title labels (`View > Show > Artboard Names`)
                if self.overlays.show_artboard_names {
                    if let Some(tab) = self.tabs.get(self.active_tab) {
                        for ab in &tab.doc.artboards {
                            let r = egui::Rect::from_min_size(
                                canvas_rect.min + egui::vec2(ab.x as f32 * zoom, ab.y as f32 * zoom),
                                egui::vec2(ab.width as f32 * zoom, ab.height as f32 * zoom),
                            );
                            painter.rect_stroke(
                                r,
                                0.0,
                                egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(130, 195, 255)),
                                egui::StrokeKind::Outside,
                            );
                            painter.text(
                                r.min + egui::vec2(4.0, -14.0),
                                egui::Align2::LEFT_TOP,
                                format!("{} ({}×{})", ab.name, ab.width, ab.height),
                                egui::FontId::proportional(11.0),
                                egui::Color32::from_rgb(185, 220, 255),
                            );
                        }
                    }
                }

                // Persistent Color Sampler crosshair targets (#1..#4)
                if !self.color_samplers.is_empty() {
                    let comp_ref = self
                        .tabs
                        .get(self.active_tab)
                        .and_then(|t| t.last_composite.as_ref());
                    for (idx, &(sx, sy)) in self.color_samplers.iter().enumerate() {
                        let pt = canvas_rect.min + egui::vec2(sx as f32 * zoom, sy as f32 * zoom);
                        let st = egui::Stroke::new(1.3_f32, egui::Color32::from_rgb(74, 245, 255));
                        painter.circle_stroke(pt, 6.0, st);
                        painter.line_segment([pt - egui::vec2(9.0, 0.0), pt + egui::vec2(9.0, 0.0)], st);
                        painter.line_segment([pt - egui::vec2(0.0, 9.0), pt + egui::vec2(0.0, 9.0)], st);
                        let rgb_txt = comp_ref
                            .filter(|c| sx < c.width() && sy < c.height())
                            .map(|c| {
                                let p = c.get_pixel(sx, sy);
                                format!("#{} ({},{},{})", idx + 1, p[0], p[1], p[2])
                            })
                            .unwrap_or_else(|| format!("#{}", idx + 1));
                        painter.text(
                            pt + egui::vec2(9.0, -12.0),
                            egui::Align2::LEFT_TOP,
                            rgb_txt,
                            egui::FontId::monospace(10.5),
                            egui::Color32::from_rgb(110, 250, 255),
                        );
                    }
                }

                // Perspective Crop 4-corner mesh & draggable corner handles
                if let Some(quad) = self.perspective_crop_quad {
                    let pts: [egui::Pos2; 4] = [
                        canvas_rect.min + egui::vec2(quad[0].0 * zoom, quad[0].1 * zoom),
                        canvas_rect.min + egui::vec2(quad[1].0 * zoom, quad[1].1 * zoom),
                        canvas_rect.min + egui::vec2(quad[2].0 * zoom, quad[2].1 * zoom),
                        canvas_rect.min + egui::vec2(quad[3].0 * zoom, quad[3].1 * zoom),
                    ];
                    let edge = egui::Stroke::new(1.6_f32, StudioTheme::ACCENT);
                    let grid = egui::Stroke::new(0.8_f32, egui::Color32::from_rgba_unmultiplied(120, 195, 255, 160));
                    for i in 0..4 {
                        painter.line_segment([pts[i], pts[(i + 1) % 4]], edge);
                    }
                    for k in 1..4 {
                        let t = k as f32 / 4.0;
                        let top = pts[0].lerp(pts[1], t);
                        let bot = pts[3].lerp(pts[2], t);
                        let left = pts[0].lerp(pts[3], t);
                        let right = pts[1].lerp(pts[2], t);
                        painter.line_segment([top, bot], grid);
                        painter.line_segment([left, right], grid);
                    }
                    for pt in pts {
                        let hr = egui::Rect::from_center_size(pt, egui::vec2(9.0, 9.0));
                        painter.rect_filled(hr, 1.0, egui::Color32::WHITE);
                        painter.rect_stroke(hr, 1.0, edge, egui::StrokeKind::Outside);
                    }
                }

                // Live Adobe Photoshop OS Tool Cursor + Modifier Badges + Circular Brush Ring
                let temp_zoom_active = space_held && mod_cmd;
                let temp_hand_active =
                    (space_held && !mod_cmd && self.marquee_live_rect.is_none())
                        || self.tool == ActiveTool::Hand;
                let temp_eyedropper_active = !space_held
                    && !mod_cmd
                    && mod_alt
                    && matches!(
                        self.tool,
                        ActiveTool::Brush
                            | ActiveTool::Pencil
                            | ActiveTool::ColorReplacement
                            | ActiveTool::MixerBrush
                            | ActiveTool::Gradient
                            | ActiveTool::PaintBucket
                    );
                let temp_move_held = !space_held
                    && mod_cmd
                    && !mod_alt
                    && self.tool != ActiveTool::Move
                    && self.free_transform.is_none()
                    && !matches!(
                        self.tool,
                        ActiveTool::Pen
                            | ActiveTool::FreeformPen
                            | ActiveTool::CurvaturePen
                            | ActiveTool::PathSelection
                            | ActiveTool::DirectSelection
                    );

                if let Some(hover_pos) = resp.hover_pos() {
                    let os_cursor = if temp_zoom_active || self.tool == ActiveTool::Zoom {
                        if mod_alt {
                            egui::CursorIcon::ZoomOut
                        } else {
                            egui::CursorIcon::ZoomIn
                        }
                    } else if temp_hand_active {
                        if pointer_down_here {
                            egui::CursorIcon::Grabbing
                        } else {
                            egui::CursorIcon::Grab
                        }
                    } else if temp_move_held || self.tool == ActiveTool::Move {
                        if pointer_down_here {
                            egui::CursorIcon::Grabbing
                        } else {
                            egui::CursorIcon::Move
                        }
                    } else if temp_eyedropper_active {
                        egui::CursorIcon::Crosshair
                    } else {
                        match self.tool {
                            ActiveTool::HorizontalType
                            | ActiveTool::VerticalType
                            | ActiveTool::TypeMask => egui::CursorIcon::Text,
                            ActiveTool::Marquee
                            | ActiveTool::EllipticalMarquee
                            | ActiveTool::RowMarquee
                            | ActiveTool::ColumnMarquee
                            | ActiveTool::Lasso
                            | ActiveTool::PolygonLasso
                            | ActiveTool::MagneticLasso
                            | ActiveTool::MagicWand
                            | ActiveTool::QuickSelection
                            | ActiveTool::ObjectSelection
                            | ActiveTool::Crop
                            | ActiveTool::PerspectiveCrop
                            | ActiveTool::Slice
                            | ActiveTool::SliceSelect
                            | ActiveTool::Frame
                            | ActiveTool::Eyedropper
                            | ActiveTool::ColorSampler
                            | ActiveTool::Ruler
                            | ActiveTool::Gradient
                            | ActiveTool::PaintBucket
                            | ActiveTool::Pen
                            | ActiveTool::FreeformPen
                            | ActiveTool::CurvaturePen
                            | ActiveTool::Rectangle
                            | ActiveTool::Ellipse
                            | ActiveTool::Triangle
                            | ActiveTool::Polygon
                            | ActiveTool::Star
                            | ActiveTool::Line
                            | ActiveTool::CustomShape => egui::CursorIcon::Crosshair,
                            ActiveTool::RotateView => egui::CursorIcon::Alias,
                            _ => egui::CursorIcon::Crosshair,
                        }
                    };
                    ctx.set_cursor_icon(os_cursor);

                    // Live modifier badge next to cursor (+ / - / x for selection, Copy for Alt+Move, Sample ring for Alt+Paint)
                    let is_selection_tool = matches!(
                        self.tool,
                        ActiveTool::Marquee
                            | ActiveTool::EllipticalMarquee
                            | ActiveTool::RowMarquee
                            | ActiveTool::ColumnMarquee
                            | ActiveTool::Lasso
                            | ActiveTool::PolygonLasso
                            | ActiveTool::MagneticLasso
                            | ActiveTool::MagicWand
                            | ActiveTool::QuickSelection
                            | ActiveTool::ObjectSelection
                    );
                    let badge_txt: Option<&str> = if temp_eyedropper_active {
                        Some("◉")
                    } else if (temp_move_held || self.tool == ActiveTool::Move) && mod_alt {
                        Some("❐")
                    } else if is_selection_tool && !temp_hand_active && !temp_zoom_active {
                        match self.effective_selection_mode(mod_shift, mod_alt) {
                            SelectionCombineMode::Add => Some("+"),
                            SelectionCombineMode::Subtract => Some("−"),
                            SelectionCombineMode::Intersect => Some("×"),
                            SelectionCombineMode::New => None,
                        }
                    } else {
                        None
                    };
                    if let Some(badge) = badge_txt {
                        let bp = hover_pos + egui::vec2(12.0, 12.0);
                        painter.circle_filled(
                            bp,
                            7.0,
                            egui::Color32::from_rgba_unmultiplied(18, 20, 26, 215),
                        );
                        painter.circle_stroke(
                            bp,
                            7.0,
                            egui::Stroke::new(1.0_f32, egui::Color32::WHITE),
                        );
                        painter.text(
                            bp,
                            egui::Align2::CENTER_CENTER,
                            badge,
                            egui::FontId::proportional(11.0),
                            egui::Color32::WHITE,
                        );
                    }

                    // Live circular Brush Cursor Ring preview on canvas hover (hidden during Space/Cmd/Alt overrides)
                    if !temp_hand_active
                        && !temp_zoom_active
                        && !temp_move_held
                        && !temp_eyedropper_active
                        && matches!(
                            self.tool,
                            ActiveTool::Brush
                                | ActiveTool::Pencil
                                | ActiveTool::ColorReplacement
                                | ActiveTool::MixerBrush
                                | ActiveTool::Eraser
                                | ActiveTool::BackgroundEraser
                                | ActiveTool::CloneStamp
                                | ActiveTool::PatternStamp
                                | ActiveTool::HistoryBrush
                                | ActiveTool::ArtHistoryBrush
                                | ActiveTool::SpotHealing
                                | ActiveTool::Remove
                                | ActiveTool::HealingBrush
                                | ActiveTool::RedEye
                                | ActiveTool::BlurBrush
                                | ActiveTool::SharpenBrush
                                | ActiveTool::SmudgeBrush
                                | ActiveTool::Dodge
                                | ActiveTool::Burn
                                | ActiveTool::Sponge
                        )
                    {
                        let r_px = (self.brush.size * 0.5 * zoom).clamp(2.0, 400.0);
                        painter.circle_stroke(
                            hover_pos,
                            r_px,
                            egui::Stroke::new(1.2_f32, egui::Color32::WHITE),
                        );
                        painter.circle_stroke(
                            hover_pos,
                            (r_px + 1.0).max(3.0),
                            egui::Stroke::new(
                                0.8_f32,
                                egui::Color32::from_rgba_unmultiplied(0, 0, 0, 180),
                            ),
                        );
                        if r_px >= 7.0 {
                            let ch = egui::Stroke::new(0.9_f32, egui::Color32::WHITE);
                            painter.line_segment(
                                [hover_pos - egui::vec2(3.0, 0.0), hover_pos + egui::vec2(3.0, 0.0)],
                                ch,
                            );
                            painter.line_segment(
                                [hover_pos - egui::vec2(0.0, 3.0), hover_pos + egui::vec2(0.0, 3.0)],
                                ch,
                            );
                        }
                    }
                }

                // Interactive tool handling on canvas (rotation-aware coordinate mapping!)
                let to_canvas = |p: egui::Pos2| -> (f32, f32) {
                    screen_to_canvas(p, canvas_center, doc_w, doc_h, zoom, view_rot)
                };
                let pointer_pos = ctx.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos()));

                // Live cursor RGB / CMYK / XY sampling for Info Panel
                if is_active_viewport {
                    self.cursor_info = resp.hover_pos().and_then(|hp| {
                        let (cx, cy) = to_canvas(hp);
                        let tab = self.tabs.get(target_tab)?;
                        let comp = tab.last_composite.as_ref()?;
                        let ix = cx.floor() as i32;
                        let iy = cy.floor() as i32;
                        if ix >= 0
                            && iy >= 0
                            && (ix as u32) < comp.width()
                            && (iy as u32) < comp.height()
                        {
                            Some((ix as u32, iy as u32, comp.get_pixel(ix as u32, iy as u32)))
                        } else {
                            None
                        }
                    });
                }

                // Only dispatch mutating tools for the active viewport (first click activates immediately!)
                if is_active_viewport {
                if temp_zoom_active || self.zoom_drag_start.is_some() && self.tool != ActiveTool::Zoom {
                    // Adobe Photoshop Space+Cmd (Zoom In) / Space+Cmd+Alt (Zoom Out) + Scrubby Zoom
                    if pointer_pressed_here {
                        if let Some(pos) = pointer_pos {
                            self.zoom_drag_start = Some((pos, zoom, false));
                        }
                    } else if let Some((anchor, start_z, did_drag)) = self.zoom_drag_start {
                        if ctx.input(|i| i.pointer.primary_down()) {
                            if let Some(pos) = pointer_pos {
                                let dx = pos.x - anchor.x;
                                if dx.abs() >= 3.0 || did_drag {
                                    self.zoom_drag_start = Some((anchor, start_z, true));
                                    if let Some(tab) = self.tabs.get_mut(target_tab) {
                                        let target_z = (start_z * (dx * 0.008).exp()).clamp(0.05, 32.0);
                                        let factor = target_z / tab.zoom.max(0.05);
                                        apply_anchored_zoom(
                                            &mut tab.zoom,
                                            &mut tab.pan,
                                            avail.center(),
                                            anchor,
                                            factor,
                                        );
                                        modified = true;
                                    }
                                }
                            }
                        } else if pointer_released || !ctx.input(|i| i.pointer.primary_down()) {
                            self.zoom_drag_start = None;
                            if !did_drag {
                                if let Some(tab) = self.tabs.get_mut(target_tab) {
                                    let factor = if mod_alt { 1.0 / 1.25 } else { 1.25 };
                                    apply_anchored_zoom(
                                        &mut tab.zoom,
                                        &mut tab.pan,
                                        avail.center(),
                                        anchor,
                                        factor,
                                    );
                                    modified = true;
                                }
                            }
                        }
                    }
                } else if temp_hand_active {
                    if pointer_down_here {
                        let delta = ctx.input(|i| i.pointer.delta());
                        if delta.length_sq() > 0.0 {
                            if let Some(tab) = self.tabs.get_mut(target_tab) {
                                tab.pan += delta;
                                modified = true;
                            }
                        }
                    }
                } else if temp_eyedropper_active && (pointer_pressed_here || pointer_down_here) {
                    if let Some(pos) = pointer_pos {
                        let (cx, cy) = to_canvas(pos);
                        let sample_sz = self.brush.eyedropper_sample_size;
                        if let Some(tab) = self.tabs.get(target_tab) {
                            if let Some(comp) = &tab.last_composite {
                                if let Some(px) = sample_averaged_pixel(comp, cx, cy, sample_sz) {
                                    self.fg_color = [px[0], px[1], px[2]];
                                    self.color_hsv = rgb_to_hsv(self.fg_color);
                                    self.status_message = format!(
                                        "Sampled FG RGB({}, {}, {})",
                                        px[0], px[1], px[2]
                                    );
                                    modified = true;
                                }
                            }
                        }
                    }
                } else if temp_move_held || self.temp_move_active {
                    // Adobe Photoshop Cmd-hold = Temporary Move Tool from any non-Move tool
                    if pointer_pressed_here {
                        if let Some(pos) = pointer_pos {
                            self.temp_move_active = true;
                            self.move_origin_canvas = Some(to_canvas(pos));
                            self.move_alt_duplicated = false;
                            self.move_start_offset = self.tabs.get(target_tab).and_then(|tab| {
                                let aid = tab.doc.active_layer_id?;
                                let l = tab.doc.layer(aid)?;
                                Some((l.offset_x, l.offset_y))
                            });
                        }
                    } else if self.temp_move_active && ctx.input(|i| i.pointer.primary_down()) {
                        if let (Some((ox, oy)), Some((sox, soy)), Some(pos)) =
                            (self.move_origin_canvas, self.move_start_offset, pointer_pos)
                        {
                            let cur = to_canvas(pos);
                            let (tx, ty) = if mod_shift {
                                snap_point_45((ox, oy), cur)
                            } else {
                                cur
                            };
                            let dx = (tx - ox).round() as i32;
                            let dy = (ty - oy).round() as i32;
                            if let Some(tab) = self.tabs.get_mut(target_tab) {
                                if let Some(aid) = tab.doc.active_layer_id {
                                    if let Some(l) = tab.doc.layer_mut(aid) {
                                        if !l.locks.lock_position && !l.locks.lock_all {
                                            let nx = sox + dx;
                                            let ny = soy + dy;
                                            if l.offset_x != nx || l.offset_y != ny {
                                                l.offset_x = nx;
                                                l.offset_y = ny;
                                                tab.doc.revision += 1;
                                                tab.dirty = true;
                                                modified = true;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    } else if self.temp_move_active {
                        if let Some(tab) = self.tabs.get_mut(target_tab) {
                            tab.commit_state("Move Layer");
                        }
                        self.temp_move_active = false;
                        self.move_origin_canvas = None;
                        self.move_start_offset = None;
                        modified = true;
                    }
                } else if self.tool == ActiveTool::RotateView {
                    if resp.dragged() {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let prev = pos - resp.drag_delta();
                            let a0 = (prev.y - canvas_center.y).atan2(prev.x - canvas_center.x);
                            let a1 = (pos.y - canvas_center.y).atan2(pos.x - canvas_center.x);
                            let mut da = a1 - a0;
                            if da > std::f32::consts::PI {
                                da -= std::f32::consts::TAU;
                            } else if da < -std::f32::consts::PI {
                                da += std::f32::consts::TAU;
                            }
                            if let Some(tab) = self.tabs.get_mut(target_tab) {
                                tab.view_rotation_rad += da;
                                modified = true;
                            }
                        }
                    } else if resp.double_clicked() {
                        self.reset_view_rotation();
                        modified = true;
                    }
                } else if self.free_transform.is_some() {
                    if resp.dragged() {
                        let d = resp.drag_delta() / zoom.max(0.05);
                        if let Some(ft) = &mut self.free_transform {
                            if mod_alt {
                                ft.angle_deg = (ft.angle_deg + d.x * 0.5).clamp(-180.0, 180.0);
                            } else if mod_shift {
                                let sf = (1.0 + d.x * 0.004).clamp(0.2, 4.0);
                                ft.scale_x = (ft.scale_x * sf).clamp(0.05, 8.0);
                                ft.scale_y = (ft.scale_y * sf).clamp(0.05, 8.0);
                            } else {
                                ft.dx += d.x;
                                ft.dy += d.y;
                            }
                        }
                        self.update_free_transform_preview();
                        modified = true;
                    }
                } else {
                    match self.tool {
                        ActiveTool::Zoom => {
                            if pointer_pressed_here {
                                if let Some(pos) = pointer_pos {
                                    self.zoom_drag_start = Some((pos, zoom, false));
                                }
                            } else if let Some((anchor, start_z, did_drag)) = self.zoom_drag_start {
                                if ctx.input(|i| i.pointer.primary_down()) {
                                    if let Some(pos) = pointer_pos {
                                        let dx = pos.x - anchor.x;
                                        if self.prefs.scrubby_zoom && (dx.abs() >= 3.0 || did_drag) {
                                            self.zoom_drag_start = Some((anchor, start_z, true));
                                            if let Some(tab) = self.tabs.get_mut(target_tab) {
                                                let target_z = (start_z * (dx * 0.008).exp()).clamp(0.05, 32.0);
                                                let factor = target_z / tab.zoom.max(0.05);
                                                apply_anchored_zoom(
                                                    &mut tab.zoom,
                                                    &mut tab.pan,
                                                    avail.center(),
                                                    anchor,
                                                    factor,
                                                );
                                                modified = true;
                                            }
                                        }
                                    }
                                } else {
                                    self.zoom_drag_start = None;
                                    if !did_drag {
                                        if let Some(tab) = self.tabs.get_mut(target_tab) {
                                            let factor = if mod_alt { 1.0 / 1.25 } else { 1.25 };
                                            apply_anchored_zoom(
                                                &mut tab.zoom,
                                                &mut tab.pan,
                                                avail.center(),
                                                anchor,
                                                factor,
                                            );
                                            modified = true;
                                        }
                                    }
                                }
                            } else if resp.secondary_clicked() {
                                if let Some(tab) = self.tabs.get_mut(target_tab) {
                                    apply_anchored_zoom(
                                        &mut tab.zoom,
                                        &mut tab.pan,
                                        avail.center(),
                                        anchor_pos,
                                        1.0 / 1.25,
                                    );
                                    modified = true;
                                }
                            }
                        }
                        ActiveTool::Eyedropper => {
                            if pointer_pressed_here || pointer_down_here {
                                if let Some(pos) = pointer_pos {
                                    let (cx, cy) = to_canvas(pos);
                                    let sample_sz = self.brush.eyedropper_sample_size;
                                    if let Some(tab) = self.tabs.get(target_tab) {
                                        if let Some(comp) = &tab.last_composite {
                                            if let Some(px) = sample_averaged_pixel(comp, cx, cy, sample_sz) {
                                                if mod_alt {
                                                    self.bg_color = [px[0], px[1], px[2]];
                                                    self.status_message = format!(
                                                        "Eyedropper sampled BG RGB({}, {}, {}) at ({:.0}, {:.0})",
                                                        px[0], px[1], px[2], cx, cy
                                                    );
                                                } else {
                                                    self.fg_color = [px[0], px[1], px[2]];
                                                    self.color_hsv = rgb_to_hsv(self.fg_color);
                                                    self.status_message = format!(
                                                        "Eyedropper sampled FG RGB({}, {}, {}) at ({:.0}, {:.0})",
                                                        px[0], px[1], px[2], cx, cy
                                                    );
                                                }
                                                modified = true;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        ActiveTool::ColorSampler => {
                            if resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
                                    if let Some(tab) = self.tabs.get(self.active_tab) {
                                        let ix = (cx.floor() as i32).clamp(0, tab.doc.width.saturating_sub(1) as i32) as u32;
                                        let iy = (cy.floor() as i32).clamp(0, tab.doc.height.saturating_sub(1) as i32) as u32;
                                        if self.color_samplers.len() >= 4 {
                                            self.color_samplers.remove(0);
                                        }
                                        self.color_samplers.push((ix, iy));
                                        let n = self.color_samplers.len();
                                        let rgb = tab
                                            .last_composite
                                            .as_ref()
                                            .map(|c| c.get_pixel(ix.min(c.width() - 1), iy.min(c.height() - 1)))
                                            .unwrap_or([0, 0, 0, 255]);
                                        self.vis.secondary_drawer = Some(crate::state::SecondaryDrawer::Info);
                                        self.status_message = format!(
                                            "Color Sampler #{n} pinned at ({ix}, {iy}) — RGB({}, {}, {}) (Right-click to remove)",
                                            rgb[0], rgb[1], rgb[2]
                                        );
                                    }
                                }
                            } else if resp.secondary_clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
                                    if let Some((best_i, _)) = self
                                        .color_samplers
                                        .iter()
                                        .enumerate()
                                        .min_by(|(_, a), (_, b)| {
                                            let da = (a.0 as f32 - cx).hypot(a.1 as f32 - cy);
                                            let db = (b.0 as f32 - cx).hypot(b.1 as f32 - cy);
                                            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                                        })
                                    {
                                        self.color_samplers.remove(best_i);
                                        self.status_message = format!(
                                            "Removed Color Sampler ({} active)",
                                            self.color_samplers.len()
                                        );
                                    }
                                }
                            }
                        }
                        ActiveTool::MagicWand => {
                            if resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
                                    let tol = self.sel_opts.tolerance;
                                    let new_mask = self.tabs.get(self.active_tab).and_then(|tab| {
                                        let comp = tab.last_composite.as_ref()?;
                                        let ix = cx.floor() as i32;
                                        let iy = cy.floor() as i32;
                                        if ix >= 0
                                            && iy >= 0
                                            && (ix as u32) < comp.width()
                                            && (iy as u32) < comp.height()
                                        {
                                            let mask =
                                                flood_fill_mask(comp, ix as u32, iy as u32, tol);
                                            let cov: Vec<u8> = mask
                                                .into_iter()
                                                .map(|b| if b { 255 } else { 0 })
                                                .collect();
                                            Some(SelectionMask {
                                                width: comp.width(),
                                                height: comp.height(),
                                                coverage: cov,
                                            })
                                        } else {
                                            None
                                        }
                                    });
                                    if let Some(m) = new_mask {
                                        let mode = self.effective_selection_mode(mod_shift, mod_alt);
                                        self.combine_selection_with_mode(m, mode);
                                        self.status_message =
                                            format!("Magic Wand selected (tolerance {tol})");
                                        modified = true;
                                    }
                                }
                            }
                        }
                        ActiveTool::PaintBucket | ActiveTool::MagicEraser => {
                            if resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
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
                                                let ix = cx.floor() as i32;
                                                let iy = cy.floor() as i32;
                                                if ix >= 0
                                                    && iy >= 0
                                                    && (ix as u32) < s.width()
                                                    && (iy as u32) < s.height()
                                                {
                                                    let mask = flood_fill_mask(
                                                        s, ix as u32, iy as u32, tol,
                                                    );
                                                    let b = s.bytes_mut();
                                                    for (idx, inside) in
                                                        mask.into_iter().enumerate()
                                                    {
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
                                }
                            }
                        }
                        ActiveTool::Gradient => {
                            if pointer_pressed_here {
                                self.drag_start = pointer_pos.map(to_canvas);
                            }
                            if pointer_released {
                                if let (Some((x0, y0)), Some(pos)) =
                                    (self.drag_start.take(), pointer_pos)
                                {
                                    let raw = to_canvas(pos);
                                    let (x1, y1) = if mod_shift {
                                        snap_point_45((x0, y0), raw)
                                    } else {
                                        raw
                                    };
                                    let (fg, bg) = (self.fg_color, self.bg_color);
                                    let style_kind = match self.grad_opts.style {
                                        GradientStyle::Linear => russet_core::GradientStyleKind::Linear,
                                        GradientStyle::Radial => russet_core::GradientStyleKind::Radial,
                                        GradientStyle::Angle => russet_core::GradientStyleKind::Angle,
                                        GradientStyle::Reflected => russet_core::GradientStyleKind::Reflected,
                                        GradientStyle::Diamond => russet_core::GradientStyleKind::Diamond,
                                    };
                                    let mut def = if self.grad_opts.foreground_to_transparent {
                                        russet_core::GradientDefinition::foreground_to_transparent(
                                            "FG to Transparent",
                                            fg,
                                        )
                                    } else {
                                        russet_core::GradientDefinition::two_color(
                                            "FG to BG",
                                            fg,
                                            bg,
                                        )
                                    };
                                    def.method = self.grad_opts.method;
                                    def.smoothness = self.grad_opts.smoothness;
                                    let stroke = russet_imaging::GradientToolStroke {
                                        gradient: def,
                                        style: style_kind,
                                        start: (x0 as f64, y0 as f64),
                                        end: (x1 as f64, y1 as f64),
                                        reverse: self.grad_opts.reverse,
                                        dither: self.grad_opts.dither,
                                        transparency: self.grad_opts.transparency,
                                        opacity: self.grad_opts.opacity.clamp(0.01, 1.0),
                                        blend_mode: self.grad_opts.blend_mode,
                                        preserve_transparency: false,
                                    };
                                    let sel = self
                                        .tabs
                                        .get(self.active_tab)
                                        .and_then(|t| t.doc.selection.clone());
                                    let style_lbl = style_kind.label();
                                    self.apply_active_layer_op(
                                        format!("Gradient ({style_lbl})"),
                                        move |_, s| {
                                            russet_imaging::paint_gradient_tool(
                                                s,
                                                &stroke,
                                                sel.as_deref(),
                                            );
                                        },
                                    );
                                }
                            }
                        }
                        ActiveTool::Ruler => {
                            if resp.drag_started() {
                                let st = resp.interact_pointer_pos().map(to_canvas);
                                self.ruler.start = st;
                                self.ruler.end = st;
                            } else if resp.dragged() || resp.drag_stopped() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    self.ruler.end = Some(to_canvas(pos));
                                }
                            }
                        }
                        ActiveTool::TypeMask => {
                            if resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
                                    let text = self.type_opts.text.clone();
                                    let family = self.type_opts.font_family.clone();
                                    let align = self.type_opts.align;
                                    let sz = self.type_opts.size_pt;
                                    let mask_opt = self.tabs.get(self.active_tab).map(|tab| {
                                        let (w, h) = (tab.doc.width, tab.doc.height);
                                        let mut surf = rasterize_truetype_text(
                                            w,
                                            h,
                                            cx.round() as i32,
                                            cy.round() as i32,
                                            &text,
                                            &family,
                                            sz,
                                            align,
                                            [255, 255, 255],
                                        );
                                        if !surf.bytes().chunks_exact(4).any(|p| p[3] > 0) {
                                            surf = rasterize_text_surface(
                                                w,
                                                h,
                                                cx.round() as i32,
                                                cy.round() as i32,
                                                &text,
                                                sz,
                                                [255, 255, 255],
                                            );
                                        }
                                        let cov: Vec<u8> =
                                            surf.bytes().chunks_exact(4).map(|p| p[3]).collect();
                                        SelectionMask {
                                            width: w,
                                            height: h,
                                            coverage: cov,
                                        }
                                    });
                                    if let Some(m) = mask_opt {
                                        self.combine_selection(m);
                                        self.status_message =
                                            format!("Type Mask selection created for '{text}'");
                                    }
                                }
                            }
                        }
                        ActiveTool::Artboard => {
                            if resp.drag_started() {
                                self.drag_start = resp.interact_pointer_pos().map(to_canvas);
                            }
                            if resp.drag_stopped() {
                                if let (Some((x0, y0)), Some(pos)) =
                                    (self.drag_start.take(), resp.interact_pointer_pos())
                                {
                                    let (x1, y1) = to_canvas(pos);
                                    let rx = x0.min(x1).round() as i32;
                                    let ry = y0.min(y1).round() as i32;
                                    let rw = (x0 - x1).abs().round().max(32.0) as u32;
                                    let rh = (y0 - y1).abs().round().max(32.0) as u32;
                                    if let Some(tab) = self.active_tab_mut() {
                                        let idx = tab.doc.artboards.len() + 1;
                                        let name = format!("Artboard {idx}");
                                        let gid = tab.doc.add_group(name.clone(), true, None);
                                        tab.doc.artboards.push(russet_core::Artboard {
                                            id: gid,
                                            name: name.clone(),
                                            x: rx,
                                            y: ry,
                                            width: rw,
                                            height: rh,
                                            background: Pixel::WHITE,
                                        });
                                        tab.select_single_layer(gid, false);
                                        tab.commit_state(format!("Create {name}"));
                                        self.overlays.show_artboard_names = true;
                                        self.status_message =
                                            format!("Created {name} ({rw}×{rh} at {rx},{ry})");
                                    }
                                }
                            }
                        }
                        ActiveTool::HorizontalType | ActiveTool::VerticalType => {
                            if resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
                                    let text = self.type_opts.text.clone();
                                    let family = self.type_opts.font_family.clone();
                                    let align = match self.type_opts.align {
                                        TextAlign::Left => russet_core::TextAlignment::Left,
                                        TextAlign::Center => russet_core::TextAlignment::Center,
                                        TextAlign::Right => russet_core::TextAlignment::Right,
                                    };
                                    let sz = self.type_opts.size_pt;
                                    let col = self.fg_color;
                                    if let Some(tab) = self.active_tab_mut() {
                                        let mut td = russet_core::TextLayerData::new(
                                            text.clone(),
                                            family,
                                            sz,
                                            Pixel::new(
                                                col[0] as f32 / 255.0,
                                                col[1] as f32 / 255.0,
                                                col[2] as f32 / 255.0,
                                                1.0,
                                            ),
                                            [cx, cy],
                                        );
                                        td.alignment = align;
                                        tab.doc.add_text_layer(format!("T: {text}"), td, None);
                                        tab.commit_state("Live Type Layer");
                                        self.status_message = "Created live non-destructive Type Layer (edit anytime in Properties)".into();
                                    }
                                }
                            }
                        }
                        ActiveTool::Rectangle
                        | ActiveTool::Ellipse
                        | ActiveTool::Triangle
                        | ActiveTool::Polygon
                        | ActiveTool::Star
                        | ActiveTool::Line
                        | ActiveTool::CustomShape => {
                            let shape_tool = self.tool;
                            if resp.drag_started() {
                                self.drag_start = resp.interact_pointer_pos().map(to_canvas);
                            }
                            if resp.drag_stopped() {
                                if let (Some((x0, y0)), Some(pos)) =
                                    (self.drag_start.take(), resp.interact_pointer_pos())
                                {
                                    let raw = to_canvas(pos);
                                    let (x1, y1) = if shape_tool == ActiveTool::Line && mod_shift {
                                        snap_point_45((x0, y0), raw)
                                    } else {
                                        raw
                                    };
                                    let (cx0, cy0, cx1, cy1) = if shape_tool == ActiveTool::Line {
                                        (x0, y0, x1, y1)
                                    } else {
                                        compute_constrained_rect((x0, y0), (x1, y1), mod_shift, mod_alt)
                                    };
                                    let fill_col = self.fg_color;
                                    let sopts = self.shape_opts.clone();
                                    if let Some(tab) = self.active_tab_mut() {
                                        let (w, h) = (tab.doc.width, tab.doc.height);
                                        let rx0 = cx0.min(cx1).max(0.0);
                                        let ry0 = cy0.min(cy1).max(0.0);
                                        let rx1 = cx0.max(cx1).min(w as f32);
                                        let ry1 = cy0.max(cy1).min(h as f32);
                                        let rw = (rx1 - rx0).max(2.0);
                                        let rh = (ry1 - ry0).max(2.0);
                                        let cx = rx0 + rw * 0.5;
                                        let cy = ry0 + rh * 0.5;
                                        let radx = (rw * 0.5).max(1.0);
                                        let rady = (rh * 0.5).max(1.0);
                                        let sw = sopts.stroke_width.max(1.0);
                                        let scol = sopts.stroke_color;

                                        let (name, vpath) = match shape_tool {
                                            ActiveTool::Rectangle => {
                                                ("Rectangle", russet_core::VectorPath::rect(rx0, ry0, rw, rh))
                                            }
                                            ActiveTool::Ellipse => {
                                                ("Ellipse", russet_core::VectorPath::ellipse(rx0, ry0, rw, rh))
                                            }
                                            ActiveTool::Triangle => (
                                                "Triangle",
                                                russet_core::VectorPath::polygon(cx, cy, radx, rady, 3, None),
                                            ),
                                            ActiveTool::Polygon => (
                                                "Polygon",
                                                russet_core::VectorPath::polygon(
                                                    cx,
                                                    cy,
                                                    radx,
                                                    rady,
                                                    sopts.polygon_sides.clamp(3, 16) as u32,
                                                    None,
                                                ),
                                            ),
                                            ActiveTool::Star => (
                                                "Star",
                                                russet_core::VectorPath::polygon(
                                                    cx,
                                                    cy,
                                                    radx,
                                                    rady,
                                                    sopts.polygon_sides.clamp(3, 16) as u32,
                                                    Some(0.42),
                                                ),
                                            ),
                                            ActiveTool::Line => (
                                                "Line",
                                                russet_core::VectorPath::line(x0, y0, x1, y1),
                                            ),
                                            ActiveTool::CustomShape => {
                                                let (cname, cpath) = build_custom_shape_path(
                                                    sopts.custom_shape_idx,
                                                    rx0,
                                                    ry0,
                                                    rw,
                                                    rh,
                                                );
                                                (cname, cpath)
                                            }
                                            _ => ("Line", russet_core::VectorPath::line(x0, y0, x1, y1)),
                                        };
                                        let is_line = matches!(shape_tool, ActiveTool::Line);
                                        let fill = if sopts.fill_enabled && !is_line {
                                            russet_core::VectorFill::Solid(Pixel::new(
                                                fill_col[0] as f32 / 255.0,
                                                fill_col[1] as f32 / 255.0,
                                                fill_col[2] as f32 / 255.0,
                                                1.0,
                                            ))
                                        } else {
                                            russet_core::VectorFill::None
                                        };
                                        let stroke = if sopts.stroke_enabled || is_line {
                                            let c = if sopts.stroke_enabled { scol } else { fill_col };
                                            Some(russet_core::VectorStroke {
                                                color: Pixel::new(
                                                    c[0] as f32 / 255.0,
                                                    c[1] as f32 / 255.0,
                                                    c[2] as f32 / 255.0,
                                                    1.0,
                                                ),
                                                width: sw,
                                                ..Default::default()
                                            })
                                        } else {
                                            None
                                        };
                                        let vdata = russet_core::VectorShapeData {
                                            path: vpath,
                                            fill,
                                            stroke,
                                            anti_alias: true,
                                        };
                                        tab.doc.add_vector_shape_layer(name, vdata, None);
                                        tab.commit_state(format!("Draw Vector {name}"));
                                        self.status_message = format!("Created live Vector Shape '{name}' (editable fill/stroke/path in Properties)");
                                    }
                                }
                            }
                        }
                        ActiveTool::Pen | ActiveTool::CurvaturePen => {
                            let is_curv = self.tool == ActiveTool::CurvaturePen;
                            if resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let pt = to_canvas(pos);
                                    if let Some(tab) = self.active_tab_mut() {
                                        if tab.active_path.is_none() || tab.paths.is_empty() {
                                            let idx = tab.paths.len();
                                            tab.paths.push(VectorPath {
                                                name: format!("Work Path {}", idx + 1),
                                                points: Vec::new(),
                                                closed: false,
                                            });
                                            tab.active_path = Some(idx);
                                        }
                                        if let Some(pi) = tab.active_path {
                                            if let Some(vp) = tab.paths.get_mut(pi) {
                                                if is_curv && vp.points.len() >= 2 {
                                                    // Catmull-Rom smooth midpoint curve insertion
                                                    let p0 = vp.points[vp.points.len() - 2];
                                                    let p1 = vp.points[vp.points.len() - 1];
                                                    let p2 = pt;
                                                    for step in 1..=4 {
                                                        let t = step as f32 / 5.0;
                                                        let omt = 1.0 - t;
                                                        // Quadratic Bezier midpoint arc through control offset
                                                        let ctrl = (
                                                            p1.0 + (p2.0 - p0.0) * 0.22,
                                                            p1.1 + (p2.1 - p0.1) * 0.22,
                                                        );
                                                        let sx = omt * omt * p1.0
                                                            + 2.0 * omt * t * ctrl.0
                                                            + t * t * p2.0;
                                                        let sy = omt * omt * p1.1
                                                            + 2.0 * omt * t * ctrl.1
                                                            + t * t * p2.1;
                                                        vp.points.push((sx, sy));
                                                    }
                                                }
                                                vp.points.push(pt);
                                                self.status_message = format!(
                                                    "{} anchor added ({} pts) — Right-click to close path",
                                                    if is_curv { "Curvature Pen" } else { "Pen" },
                                                    vp.points.len()
                                                );
                                            }
                                        }
                                    }
                                }
                            } else if resp.secondary_clicked() {
                                if let Some(tab) = self.active_tab_mut() {
                                    if let Some(pi) = tab.active_path {
                                        if let Some(vp) = tab.paths.get_mut(pi) {
                                            vp.closed = !vp.closed;
                                            self.status_message = if vp.closed {
                                                "Closed vector path — use Paths panel to Fill or Make Selection".into()
                                            } else {
                                                "Opened vector path".into()
                                            };
                                        }
                                    }
                                }
                            }
                        }
                        ActiveTool::FreeformPen => {
                            if resp.drag_started() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let pt = to_canvas(pos);
                                    if let Some(tab) = self.active_tab_mut() {
                                        let idx = tab.paths.len();
                                        tab.paths.push(VectorPath {
                                            name: format!("Freeform Path {}", idx + 1),
                                            points: vec![pt],
                                            closed: false,
                                        });
                                        tab.active_path = Some(idx);
                                    }
                                }
                            } else if resp.dragged() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let pt = to_canvas(pos);
                                    if let Some(tab) = self.active_tab_mut() {
                                        if let Some(pi) = tab.active_path {
                                            if let Some(vp) = tab.paths.get_mut(pi) {
                                                let add = vp
                                                    .points
                                                    .last()
                                                    .map(|&(lx, ly)| (pt.0 - lx).hypot(pt.1 - ly) >= 6.0)
                                                    .unwrap_or(true);
                                                if add {
                                                    vp.points.push(pt);
                                                }
                                            }
                                        }
                                    }
                                }
                            } else if resp.drag_stopped() {
                                if let Some(tab) = self.active_tab_mut() {
                                    if let Some(pi) = tab.active_path {
                                        if let Some(vp) = tab.paths.get_mut(pi) {
                                            if let (Some(&first), Some(&last)) =
                                                (vp.points.first(), vp.points.last())
                                            {
                                                if vp.points.len() >= 4
                                                    && (first.0 - last.0).hypot(first.1 - last.1) <= 18.0
                                                {
                                                    vp.closed = true;
                                                }
                                            }
                                            self.status_message = format!(
                                                "Freeform Pen path ({} pts{})",
                                                vp.points.len(),
                                                if vp.closed { ", closed" } else { "" }
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        ActiveTool::Lasso | ActiveTool::MagneticLasso => {
                            let is_magnetic = self.tool == ActiveTool::MagneticLasso;
                            if resp.drag_started() {
                                self.lasso_points.clear();
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let raw = to_canvas(pos);
                                    let pt = if is_magnetic {
                                        self.tabs
                                            .get(self.active_tab)
                                            .and_then(|t| t.last_composite.as_ref())
                                            .map(|c| snap_to_sobel_edge(c, raw.0, raw.1))
                                            .unwrap_or(raw)
                                    } else {
                                        raw
                                    };
                                    self.lasso_points.push(pt);
                                }
                            } else if resp.dragged() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let raw = to_canvas(pos);
                                    let pt = if is_magnetic {
                                        self.tabs
                                            .get(self.active_tab)
                                            .and_then(|t| t.last_composite.as_ref())
                                            .map(|c| snap_to_sobel_edge(c, raw.0, raw.1))
                                            .unwrap_or(raw)
                                    } else {
                                        raw
                                    };
                                    let add = self
                                        .lasso_points
                                        .last()
                                        .map(|&(lx, ly)| (pt.0 - lx).hypot(pt.1 - ly) >= 3.0)
                                        .unwrap_or(true);
                                    if add {
                                        self.lasso_points.push(pt);
                                    }
                                }
                            }
                            if resp.drag_stopped() {
                                let pts = std::mem::take(&mut self.lasso_points);
                                if pts.len() >= 3 {
                                    if let Some((w, h)) = self
                                        .tabs
                                        .get(self.active_tab)
                                        .map(|t| (t.doc.width, t.doc.height))
                                    {
                                        let mask = rasterize_polygon_mask(w, h, &pts);
                                        let mode = self.effective_selection_mode(mod_shift, mod_alt);
                                        self.combine_selection_with_mode(mask, mode);
                                        self.status_message = format!(
                                            "{} selection created ({} vertices)",
                                            if is_magnetic { "Magnetic Lasso" } else { "Lasso" },
                                            pts.len()
                                        );
                                        modified = true;
                                    }
                                }
                            }
                        }
                        ActiveTool::PolygonLasso => {
                            if resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    self.lasso_points.push(to_canvas(pos));
                                    self.status_message = format!(
                                        "Polygon Lasso: {} pts — Enter or Right-click to close",
                                        self.lasso_points.len()
                                    );
                                }
                            } else if resp.secondary_clicked() || resp.double_clicked() {
                                let pts = std::mem::take(&mut self.lasso_points);
                                if pts.len() >= 3 {
                                    if let Some((w, h)) = self
                                        .tabs
                                        .get(self.active_tab)
                                        .map(|t| (t.doc.width, t.doc.height))
                                    {
                                        let mask = rasterize_polygon_mask(w, h, &pts);
                                        let mode = self.effective_selection_mode(mod_shift, mod_alt);
                                        self.combine_selection_with_mode(mask, mode);
                                        self.status_message = "Closed Polygon Lasso selection".into();
                                        modified = true;
                                    }
                                }
                            }
                        }
                        ActiveTool::RowMarquee | ActiveTool::ColumnMarquee => {
                            if resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
                                    let is_row = self.tool == ActiveTool::RowMarquee;
                                    let mask_opt = self.tabs.get(self.active_tab).map(|tab| {
                                        let (dw, dh) = (tab.doc.width, tab.doc.height);
                                        if is_row {
                                            let y = (cy.floor() as i32)
                                                .clamp(0, dh.saturating_sub(1) as i32)
                                                as u32;
                                            SelectionMask::rect(dw, dh, 0, y, dw, 1)
                                        } else {
                                            let x = (cx.floor() as i32)
                                                .clamp(0, dw.saturating_sub(1) as i32)
                                                as u32;
                                            SelectionMask::rect(dw, dh, x, 0, 1, dh)
                                        }
                                    });
                                    if let Some(m) = mask_opt {
                                        self.combine_selection(m);
                                    }
                                }
                            }
                        }
                        ActiveTool::ObjectSelection | ActiveTool::QuickSelection => {
                            if resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
                                    let is_obj = self.tool == ActiveTool::ObjectSelection;
                                    let tol = self.sel_opts.tolerance.max(24);
                                    let new_mask = self.tabs.get(self.active_tab).and_then(|tab| {
                                        let comp = tab.last_composite.as_ref()?;
                                        if is_obj {
                                            let m = segment_subject(comp, 28.0, 1.0);
                                            let cov: Vec<u8> = m
                                                .bytes()
                                                .chunks_exact(4)
                                                .map(|p| p[0])
                                                .collect();
                                            Some(SelectionMask {
                                                width: m.width(),
                                                height: m.height(),
                                                coverage: cov,
                                            })
                                        } else {
                                            let ix = cx.floor() as i32;
                                            let iy = cy.floor() as i32;
                                            if ix >= 0
                                                && iy >= 0
                                                && (ix as u32) < comp.width()
                                                && (iy as u32) < comp.height()
                                            {
                                                let mask = flood_fill_mask(
                                                    comp,
                                                    ix as u32,
                                                    iy as u32,
                                                    tol,
                                                );
                                                Some(SelectionMask {
                                                    width: comp.width(),
                                                    height: comp.height(),
                                                    coverage: mask
                                                        .into_iter()
                                                        .map(|b| if b { 255 } else { 0 })
                                                        .collect(),
                                                })
                                            } else {
                                                None
                                            }
                                        }
                                    });
                                    if let Some(m) = new_mask {
                                        let mode = self.effective_selection_mode(mod_shift, mod_alt);
                                        self.combine_selection_with_mode(m, mode);
                                        self.status_message = format!("{} applied", self.tool.title());
                                        modified = true;
                                    }
                                }
                            }
                        }
                        ActiveTool::Crop => {
                            if resp.drag_started() {
                                self.drag_start = resp.interact_pointer_pos().map(to_canvas);
                            }
                            if resp.dragged() || resp.drag_stopped() {
                                if let (Some((x0, y0)), Some(pos)) =
                                    (self.drag_start, resp.interact_pointer_pos())
                                {
                                    let (x1, y1) = to_canvas(pos);
                                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                        let rx = x0.min(x1).max(0.0) as u32;
                                        let ry = y0.min(y1).max(0.0) as u32;
                                        let rw = ((x0 - x1).abs().max(1.0) as u32)
                                            .min(tab.doc.width.saturating_sub(rx));
                                        let mut rh = ((y0 - y1).abs().max(1.0) as u32)
                                            .min(tab.doc.height.saturating_sub(ry));
                                        if let Some(ratio) = self.crop_opts.aspect.ratio() {
                                            rh = ((rw as f32 / ratio).round() as u32)
                                                .max(1)
                                                .min(tab.doc.height.saturating_sub(ry));
                                        }
                                        tab.crop_rect = Some([rx, ry, rw.max(1), rh.max(1)]);
                                    }
                                }
                            }
                            if resp.drag_stopped() {
                                self.drag_start = None;
                            }
                        }
                        ActiveTool::PerspectiveCrop => {
                            if resp.drag_started() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let pt = to_canvas(pos);
                                    let hit_r = 20.0 / zoom.max(0.1);
                                    let corner_hit = self.perspective_crop_quad.and_then(|q| {
                                        q.iter()
                                            .enumerate()
                                            .filter_map(|(i, &(qx, qy))| {
                                                let d = (qx - pt.0).hypot(qy - pt.1);
                                                (d <= hit_r).then_some((i, d))
                                            })
                                            .min_by(|a, b| {
                                                a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)
                                            })
                                            .map(|(i, _)| i)
                                    });
                                    if let Some(ci) = corner_hit {
                                        self.perspective_crop_corner = Some(ci);
                                    } else {
                                        self.perspective_crop_corner = None;
                                        self.drag_start = Some(pt);
                                    }
                                }
                            }
                            if resp.dragged() || resp.drag_stopped() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let pt = to_canvas(pos);
                                    if let Some(ci) = self.perspective_crop_corner {
                                        if let Some(q) = &mut self.perspective_crop_quad {
                                            q[ci] = pt;
                                        }
                                    } else if let Some((x0, y0)) = self.drag_start {
                                        let rx0 = x0.min(pt.0).max(0.0);
                                        let ry0 = y0.min(pt.1).max(0.0);
                                        let rx1 = x0.max(pt.0).min(doc_w);
                                        let ry1 = y0.max(pt.1).min(doc_h);
                                        if (rx1 - rx0) >= 8.0 && (ry1 - ry0) >= 8.0 {
                                            self.perspective_crop_quad =
                                                Some([(rx0, ry0), (rx1, ry0), (rx1, ry1), (rx0, ry1)]);
                                        }
                                    }
                                }
                            }
                            if resp.drag_stopped() {
                                self.drag_start = None;
                                self.perspective_crop_corner = None;
                            }
                        }
                        ActiveTool::Marquee | ActiveTool::EllipticalMarquee => {
                            let is_ell = self.tool == ActiveTool::EllipticalMarquee;
                            if pointer_pressed_here {
                                if let Some(pos) = pointer_pos {
                                    let pt = to_canvas(pos);
                                    self.marquee_start_had_sel = has_sel;
                                    self.marquee_start_shift = has_sel && mod_shift;
                                    self.marquee_start_alt = has_sel && mod_alt;
                                    self.marquee_drag_mode = if has_sel {
                                        self.effective_selection_mode(mod_shift, mod_alt)
                                    } else {
                                        self.sel_opts.combine
                                    };
                                    self.marquee_live_rect = Some((pt, pt, is_ell));
                                    self.marquee_prev_pointer = Some(pt);
                                    modified = true;
                                }
                            }
                            if let Some((mut ms, mut me, ell)) = self.marquee_live_rect {
                                if ctx.input(|i| i.pointer.primary_down()) {
                                    if let Some(pos) = pointer_pos {
                                        let pt = to_canvas(pos);
                                        if space_held {
                                            if let Some((px, py)) = self.marquee_prev_pointer {
                                                let dx = pt.0 - px;
                                                let dy = pt.1 - py;
                                                ms.0 += dx;
                                                ms.1 += dy;
                                                me.0 += dx;
                                                me.1 += dy;
                                            }
                                        } else {
                                            me = pt;
                                        }
                                        self.marquee_live_rect = Some((ms, me, ell));
                                        self.marquee_prev_pointer = Some(pt);
                                        modified = true;
                                    }
                                } else {
                                    self.marquee_live_rect = None;
                                    self.marquee_prev_pointer = None;
                                    let constrain = mod_shift && !self.marquee_start_shift;
                                    let from_ctr = mod_alt && !self.marquee_start_alt;
                                    let (fx0, fy0, fx1, fy1) =
                                        compute_constrained_rect(ms, me, constrain, from_ctr);
                                    if (fx1 - fx0) >= 1.5 && (fy1 - fy0) >= 1.5 {
                                        let new_mask = self.tabs.get(target_tab).map(|tab| {
                                            let (dw, dh) = (tab.doc.width, tab.doc.height);
                                            let rx0 = fx0.floor().clamp(0.0, dw as f32) as u32;
                                            let ry0 = fy0.floor().clamp(0.0, dh as f32) as u32;
                                            let rx1 = fx1.ceil().clamp(0.0, dw as f32) as u32;
                                            let ry1 = fy1.ceil().clamp(0.0, dh as f32) as u32;
                                            let rw = rx1.saturating_sub(rx0);
                                            let rh = ry1.saturating_sub(ry0);
                                            if rw == 0 || rh == 0 {
                                                return SelectionMask {
                                                    width: dw,
                                                    height: dh,
                                                    coverage: vec![0u8; (dw as usize) * (dh as usize)],
                                                };
                                            }
                                            if ell {
                                                let mut cov = vec![0u8; (dw as usize) * (dh as usize)];
                                                let cx = (fx0 + fx1) * 0.5;
                                                let cy = (fy0 + fy1) * 0.5;
                                                let ax = ((fx1 - fx0) * 0.5).max(0.5);
                                                let ay = ((fy1 - fy0) * 0.5).max(0.5);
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
                                        if let Some(m) = new_mask {
                                            let mode = self.marquee_drag_mode;
                                            self.combine_selection_with_mode(m, mode);
                                            modified = true;
                                        }
                                    } else if self.marquee_drag_mode == SelectionCombineMode::New {
                                        // Adobe Photoshop: plain click with New Selection clears existing selection
                                        if let Some(tab) = self.tabs.get_mut(target_tab) {
                                            if let Some(sel) = tab.doc.selection.take() {
                                                tab.last_selection = Some((*sel).clone());
                                                self.status_message = "Deselected".into();
                                                modified = true;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        ActiveTool::Move => {
                            if pointer_pressed_here {
                                if let Some(pos) = pointer_pos {
                                    self.move_origin_canvas = Some(to_canvas(pos));
                                    self.move_alt_duplicated = false;
                                    self.move_start_offset = self.tabs.get(target_tab).and_then(|tab| {
                                        let aid = tab.doc.active_layer_id?;
                                        let l = tab.doc.layer(aid)?;
                                        Some((l.offset_x, l.offset_y))
                                    });
                                }
                            } else if let (Some((ox, oy)), Some((sox, soy))) =
                                (self.move_origin_canvas, self.move_start_offset)
                            {
                                if ctx.input(|i| i.pointer.primary_down()) {
                                    if let Some(pos) = pointer_pos {
                                        let cur = to_canvas(pos);
                                        if mod_alt
                                            && !self.move_alt_duplicated
                                            && (cur.0 - ox).hypot(cur.1 - oy) >= 2.0
                                        {
                                            // Adobe Photoshop Alt+Drag duplicates active layer!
                                            self.duplicate_active_layer();
                                            self.move_alt_duplicated = true;
                                            modified = true;
                                        }
                                        let (tx, ty) = if mod_shift {
                                            snap_point_45((ox, oy), cur)
                                        } else {
                                            cur
                                        };
                                        let dx = (tx - ox).round() as i32;
                                        let dy = (ty - oy).round() as i32;
                                        if let Some(tab) = self.tabs.get_mut(target_tab) {
                                            if let Some(aid) = tab.doc.active_layer_id {
                                                if let Some(l) = tab.doc.layer_mut(aid) {
                                                    if !l.locks.lock_position && !l.locks.lock_all {
                                                        let nx = sox + dx;
                                                        let ny = soy + dy;
                                                        if l.offset_x != nx || l.offset_y != ny {
                                                            l.offset_x = nx;
                                                            l.offset_y = ny;
                                                            tab.doc.revision += 1;
                                                            tab.dirty = true;
                                                            modified = true;
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                } else {
                                    let lbl = if self.move_alt_duplicated {
                                        "Duplicate & Move Layer"
                                    } else {
                                        "Move Layer"
                                    };
                                    if let Some(tab) = self.tabs.get_mut(target_tab) {
                                        tab.commit_state(lbl);
                                    }
                                    self.move_origin_canvas = None;
                                    self.move_start_offset = None;
                                    self.move_alt_duplicated = false;
                                    modified = true;
                                }
                            }
                        }
                        ActiveTool::Brush
                        | ActiveTool::Pencil
                        | ActiveTool::ColorReplacement
                        | ActiveTool::MixerBrush
                        | ActiveTool::Eraser
                        | ActiveTool::BackgroundEraser
                        | ActiveTool::CloneStamp
                        | ActiveTool::PatternStamp
                        | ActiveTool::HistoryBrush
                        | ActiveTool::ArtHistoryBrush
                        | ActiveTool::SpotHealing
                        | ActiveTool::Remove
                        | ActiveTool::HealingBrush
                        | ActiveTool::RedEye
                        | ActiveTool::BlurBrush
                        | ActiveTool::SharpenBrush
                        | ActiveTool::SmudgeBrush
                        | ActiveTool::Dodge
                        | ActiveTool::Burn
                        | ActiveTool::Sponge => {
                            if matches!(self.tool, ActiveTool::CloneStamp | ActiveTool::HealingBrush)
                                && mod_alt
                                && pointer_pressed_here
                            {
                                if let Some(pos) = pointer_pos {
                                    let (cx, cy) = to_canvas(pos);
                                    self.clone_source = Some((cx, cy));
                                    self.status_message = format!(
                                        "{} source set at ({cx:.0}, {cy:.0})",
                                        self.tool.title()
                                    );
                                    modified = true;
                                }
                            } else {
                                if pointer_pressed_here {
                                    if let Some(pos) = pointer_pos {
                                        let (cx, cy) = to_canvas(pos);
                                        if matches!(
                                            self.tool,
                                            ActiveTool::CloneStamp | ActiveTool::HealingBrush
                                        ) {
                                            if let Some((sx, sy)) = self.clone_source {
                                                self.clone_offset = Some((sx - cx, sy - cy));
                                            }
                                        }
                                        if self.tool == ActiveTool::BackgroundEraser {
                                            self.bg_eraser_sample_rgb =
                                                self.tabs.get(target_tab).and_then(|t| {
                                                    let comp = t.last_composite.as_ref()?;
                                                    let ix = (cx.floor() as i32)
                                                        .clamp(0, comp.width().saturating_sub(1) as i32)
                                                        as u32;
                                                    let iy = (cy.floor() as i32)
                                                        .clamp(0, comp.height().saturating_sub(1) as i32)
                                                        as u32;
                                                    let p = comp.get_pixel(ix, iy);
                                                    Some([p[0], p[1], p[2]])
                                                });
                                        }
                                        self.brush_axis_lock = None;
                                        // Adobe Photoshop Shift+Click connects straight line from last brush endpoint!
                                        if mod_shift {
                                            if let Some((lx, ly)) = self.last_brush_endpoint {
                                                let dist = ((cx - lx).powi(2) + (cy - ly).powi(2)).sqrt();
                                                let step = (self.brush.size * self.brush.spacing).max(1.0);
                                                let n = (dist / step).ceil().max(1.0) as usize;
                                                for i in 1..=n {
                                                    let t = i as f32 / n as f32;
                                                    self.stamp_tool_dab(
                                                        lx + (cx - lx) * t,
                                                        ly + (cy - ly) * t,
                                                    );
                                                }
                                            } else {
                                                self.stamp_tool_dab(cx, cy);
                                            }
                                        } else {
                                            self.stamp_tool_dab(cx, cy);
                                        }
                                        self.stroke_active = true;
                                        self.last_paint_pos = Some((cx, cy));
                                        modified = true;
                                    }
                                } else if self.stroke_active && ctx.input(|i| i.pointer.primary_down()) {
                                    if let Some(pos) = pointer_pos {
                                        let (mut cx, mut cy) = to_canvas(pos);
                                        if let Some((lx, ly)) = self.last_paint_pos {
                                            if mod_shift {
                                                // Adobe Photoshop Shift+Drag locks stroke to horizontal or vertical axis
                                                if self.brush_axis_lock.is_none()
                                                    && (cx - lx).hypot(cy - ly) >= 3.0
                                                {
                                                    self.brush_axis_lock =
                                                        Some((cx - lx).abs() >= (cy - ly).abs());
                                                }
                                                match self.brush_axis_lock {
                                                    Some(true) => cy = ly,
                                                    Some(false) => cx = lx,
                                                    None => {}
                                                }
                                            }
                                            let dist =
                                                ((cx - lx).powi(2) + (cy - ly).powi(2)).sqrt();
                                            let step =
                                                (self.brush.size * self.brush.spacing).max(1.0);
                                            if dist >= step * 0.5 {
                                                let n = (dist / step).ceil().max(1.0) as usize;
                                                for i in 1..=n {
                                                    let t = i as f32 / n as f32;
                                                    self.stamp_tool_dab(
                                                        lx + (cx - lx) * t,
                                                        ly + (cy - ly) * t,
                                                    );
                                                }
                                                self.last_paint_pos = Some((cx, cy));
                                                modified = true;
                                            }
                                        } else {
                                            self.stamp_tool_dab(cx, cy);
                                            self.last_paint_pos = Some((cx, cy));
                                            modified = true;
                                        }
                                    }
                                }
                                if self.stroke_active && !ctx.input(|i| i.pointer.primary_down()) {
                                    self.stroke_active = false;
                                    if let Some(ep) = self.last_paint_pos.take() {
                                        self.last_brush_endpoint = Some(ep);
                                    }
                                    self.brush_axis_lock = None;
                                    self.smudge_carry = None;
                                    let lbl = format!("{} Stroke", self.tool.title());
                                    if let Some(tab) = self.tabs.get_mut(target_tab) {
                                        tab.commit_state(lbl);
                                    }
                                    modified = true;
                                }
                            }
                        }
                        ActiveTool::Patch | ActiveTool::ContentAwareMove => {
                            let has_existing_sel = self
                                .tabs
                                .get(self.active_tab)
                                .and_then(|t| t.doc.selection.as_ref())
                                .is_some();
                            if !has_existing_sel {
                                // Stage 1: Freehand lasso contour to define patch region
                                if resp.drag_started() {
                                    self.lasso_points.clear();
                                    if let Some(pos) = resp.interact_pointer_pos() {
                                        self.lasso_points.push(to_canvas(pos));
                                    }
                                } else if resp.dragged() {
                                    if let Some(pos) = resp.interact_pointer_pos() {
                                        let pt = to_canvas(pos);
                                        let add = self
                                            .lasso_points
                                            .last()
                                            .map(|&(lx, ly)| (pt.0 - lx).hypot(pt.1 - ly) >= 3.0)
                                            .unwrap_or(true);
                                        if add {
                                            self.lasso_points.push(pt);
                                        }
                                    }
                                }
                                if resp.drag_stopped() {
                                    let pts = std::mem::take(&mut self.lasso_points);
                                    if pts.len() >= 3 {
                                        if let Some((w, h)) = self
                                            .tabs
                                            .get(self.active_tab)
                                            .map(|t| (t.doc.width, t.doc.height))
                                        {
                                            let mask = rasterize_polygon_mask(w, h, &pts);
                                            self.combine_selection(mask);
                                            self.status_message = "Patch region selected — drag selection to sample area".into();
                                        }
                                    }
                                }
                            } else {
                                // Stage 2: Drag selection to sample offset and seamlessly blend on release
                                if resp.drag_started() {
                                    self.drag_start = resp.interact_pointer_pos().map(to_canvas);
                                }
                                if resp.drag_stopped() {
                                    if let (Some((x0, y0)), Some(pos)) =
                                        (self.drag_start.take(), resp.interact_pointer_pos())
                                    {
                                        let (x1, y1) = to_canvas(pos);
                                        let dx = (x1 - x0).round() as i32;
                                        let dy = (y1 - y0).round() as i32;
                                        if dx != 0 || dy != 0 {
                                            self.apply_patch_blend(dx, dy);
                                        }
                                    }
                                }
                            }
                        }
                        ActiveTool::Slice | ActiveTool::SliceSelect => {
                            if resp.drag_started() {
                                self.drag_start = resp.interact_pointer_pos().map(to_canvas);
                            }
                            if resp.drag_stopped() {
                                if let (Some((x0, y0)), Some(pos)) =
                                    (self.drag_start.take(), resp.interact_pointer_pos())
                                {
                                    let (x1, y1) = to_canvas(pos);
                                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                        let rx = x0.min(x1).max(0.0) as u32;
                                        let ry = y0.min(y1).max(0.0) as u32;
                                        let rw = ((x0 - x1).abs() as u32)
                                            .min(tab.doc.width.saturating_sub(rx));
                                        let rh = ((y0 - y1).abs() as u32)
                                            .min(tab.doc.height.saturating_sub(ry));
                                        if rw >= 4 && rh >= 4 {
                                            tab.slices.push([rx, ry, rw, rh]);
                                            self.status_message = format!(
                                                "Added Slice #{:02} ({rw}×{rh} at {rx},{ry})",
                                                tab.slices.len()
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        ActiveTool::Frame => {
                            if resp.drag_started() {
                                self.drag_start = resp.interact_pointer_pos().map(to_canvas);
                            }
                            if resp.drag_stopped() {
                                if let (Some((x0, y0)), Some(pos)) =
                                    (self.drag_start.take(), resp.interact_pointer_pos())
                                {
                                    let (x1, y1) = to_canvas(pos);
                                    let ell = self.frame_elliptical;
                                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                        let rx = x0.min(x1).max(0.0) as u32;
                                        let ry = y0.min(y1).max(0.0) as u32;
                                        let rw = ((x0 - x1).abs() as u32)
                                            .min(tab.doc.width.saturating_sub(rx));
                                        let rh = ((y0 - y1).abs() as u32)
                                            .min(tab.doc.height.saturating_sub(ry));
                                        if rw >= 8 && rh >= 8 {
                                            tab.frame_rect = Some(([rx, ry, rw, rh], ell));
                                            self.status_message = format!(
                                                "Frame placed ({rw}×{rh}) — click 'Place Image in Frame…' in Options Bar"
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        ActiveTool::Note | ActiveTool::Count => {
                            if resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let pt = to_canvas(pos);
                                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                        tab.count_markers.push(pt);
                                        self.status_message =
                                            format!("Count marker #{} placed", tab.count_markers.len());
                                    }
                                }
                            } else if resp.secondary_clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
                                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                        if let Some((best_i, _)) = tab
                                            .count_markers
                                            .iter()
                                            .enumerate()
                                            .min_by(|(_, a), (_, b)| {
                                                let da = (a.0 - cx).hypot(a.1 - cy);
                                                let db = (b.0 - cx).hypot(b.1 - cy);
                                                da.partial_cmp(&db)
                                                    .unwrap_or(std::cmp::Ordering::Equal)
                                            })
                                        {
                                            tab.count_markers.remove(best_i);
                                            self.status_message = format!(
                                                "Removed marker ({} remaining)",
                                                tab.count_markers.len()
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        ActiveTool::PathSelection => {
                            if resp.drag_started() {
                                self.path_drag_last = resp.interact_pointer_pos().map(to_canvas);
                            } else if resp.dragged() {
                                if let (Some((lx, ly)), Some(pos)) =
                                    (self.path_drag_last, resp.interact_pointer_pos())
                                {
                                    let (cx, cy) = to_canvas(pos);
                                    let (dx, dy) = (cx - lx, cy - ly);
                                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                        if let Some(pi) = tab.active_path {
                                            if let Some(vp) = tab.paths.get_mut(pi) {
                                                for p in &mut vp.points {
                                                    p.0 += dx;
                                                    p.1 += dy;
                                                }
                                            }
                                        }
                                    }
                                    self.path_drag_last = Some((cx, cy));
                                }
                            }
                            if resp.drag_stopped() {
                                self.path_drag_last = None;
                            }
                        }
                        ActiveTool::DirectSelection => {
                            if resp.drag_started() || resp.clicked() {
                                if let Some(pos) = resp.interact_pointer_pos() {
                                    let (cx, cy) = to_canvas(pos);
                                    let hit_r = 18.0 / zoom.max(0.1);
                                    let found = self.tabs.get(self.active_tab).and_then(|tab| {
                                        let pi = tab.active_path?;
                                        let vp = tab.paths.get(pi)?;
                                        vp.points
                                            .iter()
                                            .enumerate()
                                            .filter_map(|(i, &(px, py))| {
                                                let d = (px - cx).hypot(py - cy);
                                                (d <= hit_r).then_some((i, d))
                                            })
                                            .min_by(|a, b| {
                                                a.1.partial_cmp(&b.1)
                                                    .unwrap_or(std::cmp::Ordering::Equal)
                                            })
                                            .map(|(i, _)| i)
                                    });
                                    self.direct_sel_vertex = found;
                                }
                            }
                            if resp.dragged() {
                                if let (Some(vi), Some(pos)) =
                                    (self.direct_sel_vertex, resp.interact_pointer_pos())
                                {
                                    let pt = to_canvas(pos);
                                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                        if let Some(pi) = tab.active_path {
                                            if let Some(vp) = tab.paths.get_mut(pi) {
                                                if let Some(slot) = vp.points.get_mut(vi) {
                                                    *slot = pt;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        // Hand & RotateView are handled above the match before tool dispatch.
                        // Zero wildcard `_ => {}`: compiler enforces all 65 Photoshop tools are explicitly handled!
                        ActiveTool::Hand | ActiveTool::RotateView => {}
                    }
                }
                } // end if is_active_viewport

                // Floating Photoshop Contextual Task Bar pinned at bottom-center of docked canvas
                if !is_floating && self.vis.show_contextual_bar {
                    egui::Area::new(egui::Id::new("russet_contextual_bar"))
                        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(-110.0, -34.0))
                        .order(egui::Order::Middle)
                        .show(ctx, |ui| {
                            egui::Frame::window(ui.style())
                                .fill(StudioTheme::CHROME)
                                .stroke(egui::Stroke::new(1.0_f32, StudioTheme::LINE))
                                .corner_radius(egui::CornerRadius::same(8))
                                .inner_margin(egui::Margin::symmetric(10, 5))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        if self.perspective_crop_quad.is_some() {
                                            if ui
                                                .add(
                                                    egui::Button::new("✓ Apply Perspective Crop")
                                                        .fill(StudioTheme::ACCENT),
                                                )
                                                .clicked()
                                            {
                                                self.apply_perspective_crop_quad();
                                            }
                                            if ui.button("Cancel").clicked() {
                                                self.perspective_crop_quad = None;
                                            }
                                        } else if crop_rect.is_some() {
                                            if ui
                                                .add(
                                                    egui::Button::new("✓ Apply Crop")
                                                        .fill(StudioTheme::ACCENT),
                                                )
                                                .clicked()
                                            {
                                                self.crop_to_selection_or_rect();
                                            }
                                            if ui.button("Cancel").clicked() {
                                                if let Some(tab) = self.active_tab_mut() {
                                                    tab.crop_rect = None;
                                                }
                                            }
                                        } else if has_sel {
                                            if ui
                                                .add(
                                                    egui::Button::new("Generative Fill")
                                                        .fill(StudioTheme::ACCENT),
                                                )
                                                .clicked()
                                            {
                                                self.open_ai_studio_dialog(
                                                    CloudImageProvider::OpenRouter,
                                                );
                                            }
                                            if ui.button("Fill…").clicked() {
                                                self.dialog = Some(ActiveDialog::Fill {
                                                    contents: FillChoice::Foreground,
                                                    opacity_pct: 100.0,
                                                });
                                            }
                                            if ui.button("Add Mask").clicked() {
                                                self.add_layer_mask(false, true);
                                            }
                                            if ui.button("Inverse").clicked() {
                                                self.invert_selection();
                                            }
                                            if ui.button("Deselect").clicked() {
                                                if let Some(tab) = self.active_tab_mut() {
                                                    if let Some(sel) = tab.doc.selection.take() {
                                                        tab.last_selection = Some((*sel).clone());
                                                    }
                                                }
                                            }
                                        } else {
                                            if ui.button("Select Subject").clicked() {
                                                if let Some(tab) = self.active_tab_mut() {
                                                    if let Ok(flat) = composite_document(&tab.doc) {
                                                        let m = segment_subject(&flat, 28.0, 1.0);
                                                        let cov: Vec<u8> = m
                                                            .bytes()
                                                            .chunks_exact(4)
                                                            .map(|p| p[0])
                                                            .collect();
                                                        tab.doc.selection =
                                                            Some(Arc::new(SelectionMask {
                                                                width: m.width(),
                                                                height: m.height(),
                                                                coverage: cov,
                                                            }));
                                                    }
                                                }
                                            }
                                            if ui.button("Remove Background").clicked() {
                                                if let Some(tab) = self.active_tab_mut() {
                                                    if let Ok(flat) = composite_document(&tab.doc) {
                                                        let cut =
                                                            remove_background(&flat, 28.0, 1.0);
                                                        tab.doc.add_raster_layer(
                                                            "Subject Cutout",
                                                            cut,
                                                            None,
                                                        );
                                                        tab.commit_state("Remove Background");
                                                    }
                                                }
                                            }
                                            if ui.button("Generate Image").clicked() {
                                                self.open_ai_studio_dialog(
                                                    CloudImageProvider::OpenRouter,
                                                );
                                            }
                                        }
                                    });
                                });
                        });
                }
        modified
    }

    /// Converts the active layer (Raster, Text, VectorShape, SolidFill) into a full nested Smart Object.
    pub fn convert_active_to_smart_object(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let Some(aid) = tab.doc.active_layer_id else {
                return;
            };
            let (doc_w, doc_h, depth, enc) = (
                tab.doc.width,
                tab.doc.height,
                tab.doc.depth,
                tab.doc.color_encoding,
            );
            if let Some(layer) = tab.doc.layer_mut(aid) {
                if matches!(layer.content, LayerContent::SmartObject(_)) {
                    self.status_message = "Active layer is already a Smart Object".into();
                    return;
                }
                let src_name = format!("{}.psb", layer.name);
                let mut child_doc = russet_core::Document::new_with_format(
                    src_name.clone(),
                    doc_w,
                    doc_h,
                    russet_core::ColorMode::Rgb,
                    depth,
                    enc,
                );
                let cid = child_doc.alloc_layer_id();
                let mut child_layer =
                    russet_core::Layer::with_id(cid, layer.name.clone(), layer.content.clone());
                child_layer.styles = layer.styles.clone();
                child_doc.layers.push(child_layer);
                child_doc.active_layer_id = Some(cid);
                let rendered = composite_document(&child_doc).ok();
                let so = russet_core::SmartObjectData::from_document(src_name, child_doc, rendered);
                layer.content = LayerContent::SmartObject(Box::new(so));
                tab.commit_state("Convert to Smart Object");
                self.status_message = "Converted layer to Smart Object (non-destructive transforms, Smart Filters & nested document)".into();
            }
        }
    }

    /// Opens the active Smart Object's full nested document contents in a linked child tab.
    pub fn edit_active_smart_object(&mut self) {
        let parent_idx = self.active_tab;
        let extracted = self.tabs.get(parent_idx).and_then(|tab| {
            let aid = tab.doc.active_layer_id?;
            let layer = tab.doc.layers.iter().find(|l| l.id == aid)?;
            if let LayerContent::SmartObject(so) = &layer.content {
                let sub_doc = match &so.source {
                    russet_core::SmartObjectSource::EmbeddedDocument(d) => (**d).clone(),
                    _ => {
                        let surf = russet_imaging::resolve_smart_object_source(
                            so,
                            tab.doc.depth,
                            tab.doc.color_encoding,
                        );
                        let mut d = russet_core::Document::new(
                            so.source_name.clone(),
                            surf.width(),
                            surf.height(),
                        );
                        d.add_background_layer(surf);
                        d
                    }
                };
                Some((aid, so.source_name.clone(), sub_doc))
            } else {
                None
            }
        });
        if let Some((aid, src_name, sub_doc)) = extracted {
            let mut child = DesktopDoc::new(sub_doc, None);
            child.smart_object_parent = Some((parent_idx, aid));
            self.open_new_tab(child);
            self.status_message = format!(
                "Editing Smart Object '{src_name}' — use Layer > Smart Objects > Sync to Parent when done"
            );
        } else {
            self.status_message =
                "Active layer is not a Smart Object — convert it first via Layer > Smart Objects"
                    .into();
        }
    }

    /// Syncs the active Smart Object child tab's full nested `Document` back into its parent layer.
    pub fn sync_smart_object_to_parent(&mut self) {
        let info = self.tabs.get(self.active_tab).and_then(|tab| {
            let (p_idx, lid) = tab.smart_object_parent?;
            let flat = composite_document(&tab.doc).ok()?;
            Some((p_idx, lid, tab.doc.clone(), flat))
        });
        if let Some((p_idx, lid, child_doc, flat)) = info {
            if let Some(parent) = self.tabs.get_mut(p_idx) {
                if let Some(layer) = parent.doc.layer_mut(lid) {
                    if let LayerContent::SmartObject(so) = &mut layer.content {
                        so.original_width = child_doc.width;
                        so.original_height = child_doc.height;
                        so.source =
                            russet_core::SmartObjectSource::EmbeddedDocument(Box::new(child_doc));
                        so.raster_cache = Some(Arc::new(flat));
                    }
                }
                parent.commit_state("Update Smart Object Contents");
                self.active_tab = p_idx;
                self.status_message =
                    "Synced Smart Object document back to parent (Smart Filters re-evaluated)"
                        .into();
            }
        } else {
            self.status_message = "Current tab is not a Smart Object child document".into();
        }
    }

    /// Places an external file as a Linked Smart Object (`File > Place Linked…` / `Layer > Smart Objects`).
    pub fn place_linked_smart_object(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Images & Documents",
                &[
                    "png", "jpg", "jpeg", "psd", "psb", "photato", "tif", "tiff", "webp",
                ],
            )
            .pick_file()
        else {
            return;
        };
        if let Ok(doc) = russet_io::open_document(&path) {
            if let Ok(surf) = composite_document(&doc) {
                let mtime = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Linked Smart Object")
                    .to_string();
                let so = russet_core::SmartObjectData::from_linked_file(
                    name.clone(),
                    path.to_string_lossy().into_owned(),
                    mtime,
                    surf,
                );
                if let Some(tab) = self.active_tab_mut() {
                    tab.doc.add_smart_object_layer(name.clone(), so, None);
                    tab.commit_state("Place Linked Smart Object");
                    self.status_message = format!("Placed Linked Smart Object '{name}'");
                }
            }
        }
    }

    /// Relinks the active Smart Object to a new external file on disk.
    pub fn relink_smart_object(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Images & Documents",
                &[
                    "png", "jpg", "jpeg", "psd", "psb", "photato", "tif", "tiff", "webp",
                ],
            )
            .pick_file()
        else {
            return;
        };
        if let Ok(doc) = russet_io::open_document(&path) {
            if let Ok(surf) = composite_document(&doc) {
                let mtime = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let arc = Arc::new(surf);
                if let Some(tab) = self.active_tab_mut() {
                    if let Some(aid) = tab.doc.active_layer_id {
                        if let Some(layer) = tab.doc.layer_mut(aid) {
                            if let LayerContent::SmartObject(so) = &mut layer.content {
                                so.original_width = arc.width();
                                so.original_height = arc.height();
                                so.source = russet_core::SmartObjectSource::LinkedFile {
                                    path: path.to_string_lossy().into_owned(),
                                    last_modified_unix: mtime,
                                    cached_surface: Some(arc.clone()),
                                };
                                so.raster_cache = Some(arc);
                                tab.commit_state("Relink Smart Object");
                                self.status_message =
                                    format!("Relinked Smart Object to {}", path.display());
                            }
                        }
                    }
                }
            }
        }
    }

    /// Reloads every modified Linked Smart Object in the active document from disk.
    pub fn update_modified_smart_objects(&mut self) {
        let mut updated = 0usize;
        if let Some(tab) = self.active_tab_mut() {
            for layer in &mut tab.doc.layers {
                if let LayerContent::SmartObject(so) = &mut layer.content {
                    if let russet_core::SmartObjectSource::LinkedFile {
                        path,
                        last_modified_unix,
                        cached_surface,
                    } = &mut so.source
                    {
                        let p = std::path::PathBuf::from(path.as_str());
                        if let Ok(doc) = russet_io::open_document(&p) {
                            if let Ok(surf) = composite_document(&doc) {
                                let mtime = std::fs::metadata(&p)
                                    .and_then(|m| m.modified())
                                    .ok()
                                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                    .map(|d| d.as_secs())
                                    .unwrap_or(0);
                                let arc = Arc::new(surf);
                                so.original_width = arc.width();
                                so.original_height = arc.height();
                                *last_modified_unix = mtime;
                                *cached_surface = Some(arc.clone());
                                so.raster_cache = Some(arc);
                                updated += 1;
                            }
                        }
                    }
                }
            }
            if updated > 0 {
                tab.commit_state("Update Modified Smart Objects");
            }
        }
        self.status_message = format!("Updated {updated} Linked Smart Object(s)");
    }

    /// Duplicates the active Smart Object with an independent backing copy (`New Smart Object via Copy`).
    pub fn new_smart_object_via_copy(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let Some(aid) = tab.doc.active_layer_id else {
                return;
            };
            let cloned = tab.doc.layer(aid).and_then(|l| {
                if let LayerContent::SmartObject(so) = &l.content {
                    Some((format!("{} copy", l.name), (**so).clone()))
                } else {
                    None
                }
            });
            if let Some((name, so)) = cloned {
                tab.doc.add_smart_object_layer(name, so, None);
                tab.commit_state("New Smart Object via Copy");
                self.status_message = "Created independent Smart Object copy".into();
            }
        }
    }

    /// Exports the active Smart Object's raw contents to a `.photato` or `.png` file.
    pub fn export_smart_object_contents(&mut self) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return;
        };
        let Some(layer) = tab.doc.layer(aid) else {
            return;
        };
        let LayerContent::SmartObject(so) = &layer.content else {
            self.status_message = "Active layer is not a Smart Object".into();
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Photato / PNG / PSD", &["photato", "png", "psd"])
            .set_file_name(&so.source_name)
            .save_file()
        else {
            return;
        };
        let ok = match &so.source {
            russet_core::SmartObjectSource::EmbeddedDocument(child_doc) => {
                russet_io::save_document(child_doc, &path).is_ok()
            }
            _ => {
                let surf = russet_imaging::resolve_smart_object_source(
                    so,
                    tab.doc.depth,
                    tab.doc.color_encoding,
                );
                let mut tmp =
                    russet_core::Document::new(so.source_name.clone(), surf.width(), surf.height());
                tmp.add_background_layer(surf);
                russet_io::save_document(&tmp, &path).is_ok()
            }
        };
        self.status_message = if ok {
            format!("Exported Smart Object contents to {}", path.display())
        } else {
            "Failed to export Smart Object contents".into()
        };
    }

    /// Attaches a live non-destructive Smart Filter to the active Smart Object layer.
    #[allow(dead_code)]
    pub fn add_smart_filter_to_active(&mut self, name: &str, command: &str, params_json: &str) {
        if let Some(tab) = self.active_tab_mut() {
            let Some(aid) = tab.doc.active_layer_id else {
                return;
            };
            if let Some(layer) = tab.doc.layer_mut(aid) {
                if let LayerContent::SmartObject(so) = &mut layer.content {
                    so.add_smart_filter(name, command, params_json);
                    tab.commit_state(format!("Add Smart Filter: {name}"));
                    self.status_message = format!("Added live Smart Filter '{name}'");
                    return;
                }
            }
        }
        self.status_message =
            "Convert the active layer to a Smart Object first to attach Smart Filters".into();
    }

    /// Attaches a live editable Bézier Vector Mask to the active layer.
    pub fn add_vector_mask_to_active(&mut self, ellipse: bool) {
        if let Some(tab) = self.active_tab_mut() {
            let (w, h) = (tab.doc.width as f32, tab.doc.height as f32);
            let Some(aid) = tab.doc.active_layer_id else {
                return;
            };
            if let Some(layer) = tab.doc.layer_mut(aid) {
                let path = if ellipse {
                    russet_core::VectorPath::ellipse(w * 0.1, h * 0.1, w * 0.8, h * 0.8)
                } else {
                    russet_core::VectorPath::rounded_rect(
                        w * 0.08,
                        h * 0.08,
                        w * 0.84,
                        h * 0.84,
                        24.0,
                    )
                };
                layer.vector_mask_data = Some(Arc::new(russet_core::VectorMaskData::new(path)));
                tab.commit_state("Add Vector Mask");
                self.status_message =
                    "Added live Vector Mask (adjust Feather/Density/Invert in Properties)".into();
            }
        }
    }

    /// Converts the active `LayerContent::Text` layer into an editable `LayerContent::VectorShape`.
    pub fn convert_active_text_to_shape(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let Some(aid) = tab.doc.active_layer_id else {
                return;
            };
            if let Some(layer) = tab.doc.layer_mut(aid) {
                if let LayerContent::Text(td) = &layer.content {
                    let (vpath, is_outline) = russet_imaging::text_to_vector_path(td);
                    let shape = russet_core::VectorShapeData {
                        path: vpath,
                        fill: if is_outline {
                            russet_core::VectorFill::Solid(td.color)
                        } else {
                            russet_core::VectorFill::None
                        },
                        stroke: if is_outline {
                            None
                        } else {
                            Some(russet_core::VectorStroke {
                                color: td.color,
                                width: (td.font_size_pt * 0.09).max(1.5),
                                ..Default::default()
                            })
                        },
                        anti_alias: td.anti_alias,
                    };
                    layer.content = LayerContent::VectorShape(Box::new(shape));
                    tab.commit_state("Convert Type to Shape");
                    self.status_message = "Converted Type Layer to editable Vector Shape".into();
                }
            }
        }
    }

    /// Groups the active layer into a new Pass Through Layer Group (`⌘G`).
    pub fn group_active_layer(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(aid) = tab.doc.active_layer_id {
                let idx = tab.doc.layers.len() + 1;
                if tab
                    .doc
                    .group_layers(format!("Group {idx}"), &[aid])
                    .is_some()
                {
                    tab.commit_state("Group Layers");
                    self.status_message = "Grouped active layer".into();
                }
            }
        }
    }

    /// Ungroups the active Layer Group (`⇧⌘G`).
    #[allow(dead_code)]
    pub fn ungroup_active_layer(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(aid) = tab.doc.active_layer_id {
                if tab.doc.ungroup_layer(aid) {
                    tab.commit_state("Ungroup Layers");
                    self.status_message = "Ungrouped layer group".into();
                }
            }
        }
    }

    /// Runs `File > Automate > Photomerge` across all visible raster layers in the active document.
    pub fn run_photomerge_from_layers(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let imgs: Vec<Surface> = tab
                .doc
                .layers
                .iter()
                .filter(|l| l.visible)
                .filter_map(|l| l.raster_surface().cloned())
                .collect();
            if imgs.len() < 2 {
                self.status_message = "Photomerge needs at least 2 visible raster layers".into();
                return;
            }
            match russet_imaging::photomerge_panorama(&imgs) {
                Ok(stitched) => {
                    let mut doc = russet_core::Document::new(
                        "Photomerge Panorama",
                        stitched.width(),
                        stitched.height(),
                    );
                    doc.add_background_layer(stitched);
                    self.open_new_tab(DesktopDoc::new(doc, None));
                    self.status_message = format!("Photomerge stitched {} layers", imgs.len());
                }
                Err(e) => self.status_message = format!("Photomerge error: {e}"),
            }
        }
    }

    /// Runs `File > Automate > Merge to HDR Pro` (Mertens Exposure Fusion) across visible layers.
    pub fn run_merge_to_hdr_pro(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let imgs: Vec<Surface> = tab
                .doc
                .layers
                .iter()
                .filter(|l| l.visible)
                .filter_map(|l| l.raster_surface().cloned())
                .collect();
            if imgs.len() < 2 {
                self.status_message =
                    "Merge to HDR Pro needs at least 2 visible raster layers".into();
                return;
            }
            match russet_imaging::merge_to_hdr_pro(&imgs, 1.0, 0.25) {
                Ok(hdr) => {
                    tab.doc.add_raster_layer("HDR Pro Merged", hdr, None);
                    tab.commit_state("Merge to HDR Pro");
                    self.status_message = format!("Merged {} exposures with HDR Pro", imgs.len());
                }
                Err(e) => self.status_message = format!("HDR Merge error: {e}"),
            }
        }
    }

    /// Runs `Edit > Auto-Blend Layers > Focus Stack` across visible raster layers.
    pub fn run_focus_stack(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let imgs: Vec<Surface> = tab
                .doc
                .layers
                .iter()
                .filter(|l| l.visible)
                .filter_map(|l| l.raster_surface().cloned())
                .collect();
            if imgs.len() < 2 {
                self.status_message = "Focus Stack needs at least 2 visible raster layers".into();
                return;
            }
            match russet_imaging::focus_stack_blend(&imgs) {
                Ok(stacked) => {
                    tab.doc.add_raster_layer("Focus Stacked", stacked, None);
                    tab.commit_state("Focus Stack");
                    self.status_message = format!("Focus-stacked {} layers", imgs.len());
                }
                Err(e) => self.status_message = format!("Focus Stack error: {e}"),
            }
        }
    }

    /// Runs `File > Automate > Contact Sheet II` across all raster layers in the active document.
    pub fn run_contact_sheet_ii(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let imgs: Vec<Surface> = tab
                .doc
                .layers
                .iter()
                .filter_map(|l| l.raster_surface().cloned())
                .collect();
            if imgs.is_empty() {
                self.status_message = "Contact Sheet II needs at least 1 raster layer".into();
                return;
            }
            let cols = (imgs.len() as f32).sqrt().ceil().max(1.0) as u32;
            let rows = (imgs.len() as u32).div_ceil(cols);
            let sheet = russet_imaging::generate_contact_sheet(
                &imgs,
                1600,
                1200,
                cols,
                rows,
                24,
                [245, 245, 245, 255],
            );
            let mut doc =
                russet_core::Document::new("Contact Sheet II", sheet.width(), sheet.height());
            doc.add_background_layer(sheet);
            self.open_new_tab(DesktopDoc::new(doc, None));
            self.status_message = format!("Generated {cols}×{rows} Contact Sheet II");
        }
    }

    /// Exports the active Animation Timeline frames as a true multi-frame Animated GIF.
    pub fn export_timeline_gif(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Animated GIF", &["gif"])
            .set_file_name("animation.gif")
            .save_file()
        else {
            return;
        };
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let saved_vis: Vec<(LayerId, bool)> =
            tab.doc.layers.iter().map(|l| (l.id, l.visible)).collect();
        let frames = if tab.anim_frames.is_empty() {
            vec![crate::state::AnimFrame {
                name: "Frame 1".into(),
                delay_ms: 200,
                visibility: saved_vis.clone(),
            }]
        } else {
            tab.anim_frames.clone()
        };
        let mut rendered: Vec<(Surface, u32)> = Vec::with_capacity(frames.len());
        for f in &frames {
            for &(lid, vis) in &f.visibility {
                if let Some(l) = tab.doc.layer_mut(lid) {
                    l.visible = vis;
                }
            }
            if let Ok(comp) = composite_document(&tab.doc) {
                rendered.push((comp, f.delay_ms));
            }
        }
        for (lid, vis) in saved_vis {
            if let Some(l) = tab.doc.layer_mut(lid) {
                l.visible = vis;
            }
        }
        tab.doc.revision += 1;
        let frame_count = rendered.len();
        match russet_io::encode_animated_gif(&rendered, true)
            .and_then(|bytes| std::fs::write(&path, bytes).map_err(Into::into))
        {
            Ok(()) => {
                self.status_message = format!(
                    "Exported {frame_count}-frame Animated GIF to {}",
                    path.display()
                );
            }
            Err(e) => {
                self.status_message = format!("Animated GIF export failed: {e}");
            }
        }
    }

    /// Collapsible Frame Animation Timeline panel (`Window > Timeline`).
    fn show_timeline_panel(&mut self, ctx: &egui::Context) {
        if !self.vis.show_timeline {
            return;
        }
        let now = ctx.input(|i| i.time);
        let mut do_export_gif = false;
        egui::TopBottomPanel::bottom("timeline_panel")
            .exact_height(104.0)
            .frame(
                egui::Frame::NONE
                    .fill(StudioTheme::PANEL)
                    .stroke(egui::Stroke::new(1.0_f32, StudioTheme::LINE))
                    .inner_margin(egui::Margin::symmetric(10, 6)),
            )
            .show(ctx, |ui| {
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    if tab.anim_frames.is_empty() {
                        let vis: Vec<(LayerId, bool)> =
                            tab.doc.layers.iter().map(|l| (l.id, l.visible)).collect();
                        tab.anim_frames.push(crate::state::AnimFrame {
                            name: "Frame 1".into(),
                            delay_ms: 200,
                            visibility: vis,
                        });
                        tab.anim_current = 0;
                    }
                    // Advance playback if playing
                    if tab.anim_playing && tab.anim_frames.len() > 1 {
                        let delay_s = tab
                            .anim_frames
                            .get(tab.anim_current)
                            .map(|f| (f.delay_ms.max(30) as f64) / 1000.0)
                            .unwrap_or(0.2);
                        if now - tab.anim_last_tick >= delay_s {
                            tab.anim_last_tick = now;
                            tab.anim_current = (tab.anim_current + 1) % tab.anim_frames.len();
                            if let Some(fr) = tab.anim_frames.get(tab.anim_current).cloned() {
                                for (lid, vis) in fr.visibility {
                                    if let Some(l) = tab.doc.layer_mut(lid) {
                                        l.visible = vis;
                                    }
                                }
                                tab.doc.revision += 1;
                            }
                        }
                        ctx.request_repaint_after(std::time::Duration::from_millis(33));
                    }

                    ui.horizontal(|ui| {
                        ui.strong("Timeline (Frame Animation)");
                        ui.separator();
                        let play_lbl = if tab.anim_playing { "Pause" } else { "Play" };
                        if ui.small_button(play_lbl).clicked() {
                            tab.anim_playing = !tab.anim_playing;
                            tab.anim_last_tick = now;
                        }
                        if ui.small_button("+ Add Frame").clicked() {
                            let vis: Vec<(LayerId, bool)> =
                                tab.doc.layers.iter().map(|l| (l.id, l.visible)).collect();
                            let n = tab.anim_frames.len() + 1;
                            tab.anim_frames.push(crate::state::AnimFrame {
                                name: format!("Frame {n}"),
                                delay_ms: 200,
                                visibility: vis,
                            });
                            tab.anim_current = tab.anim_frames.len() - 1;
                        }
                        if tab.anim_frames.len() > 1 && ui.small_button("Delete Frame").clicked() {
                            let idx = tab.anim_current.min(tab.anim_frames.len() - 1);
                            tab.anim_frames.remove(idx);
                            tab.anim_current = tab.anim_current.min(tab.anim_frames.len() - 1);
                        }
                        if let Some(fr) = tab.anim_frames.get_mut(tab.anim_current) {
                            ui.label("Delay:");
                            ui.add(
                                egui::DragValue::new(&mut fr.delay_ms)
                                    .range(30..=5000)
                                    .suffix(" ms"),
                            );
                        }
                        if ui.small_button("Export GIF…").clicked() {
                            do_export_gif = true;
                        }
                    });
                    ui.add_space(4.0);
                    egui::ScrollArea::horizontal().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let mut select_idx: Option<usize> = None;
                            for (idx, fr) in tab.anim_frames.iter().enumerate() {
                                let selected = idx == tab.anim_current;
                                let btn =
                                    egui::Button::new(format!("{}\n{} ms", fr.name, fr.delay_ms))
                                        .fill(if selected {
                                            StudioTheme::ACCENT
                                        } else {
                                            StudioTheme::FIELD
                                        });
                                if ui.add_sized([68.0, 52.0], btn).clicked() {
                                    select_idx = Some(idx);
                                }
                            }
                            if let Some(idx) = select_idx {
                                tab.anim_current = idx;
                                if let Some(fr) = tab.anim_frames.get(idx).cloned() {
                                    for (lid, vis) in fr.visibility {
                                        if let Some(l) = tab.doc.layer_mut(lid) {
                                            l.visible = vis;
                                        }
                                    }
                                    tab.doc.revision += 1;
                                }
                            }
                        });
                    });
                }
            });
        if do_export_gif {
            self.export_timeline_gif();
        }
    }

    fn show_status_bar(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::NONE
            .fill(StudioTheme::CHROME)
            .inner_margin(egui::Margin::symmetric(8, 3))
            .stroke(egui::Stroke::new(1.0_f32, StudioTheme::LINE));
        egui::TopBottomPanel::bottom("russet_status_bar")
            .frame(frame)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let mut reset_rot = false;
                    if let Some(tab) = self.tabs.get(self.active_tab) {
                        ui.strong(format!("{:.0}%", tab.zoom * 100.0));
                        if tab.view_rotation_rad.abs() > 0.005 {
                            ui.separator();
                            if ui
                                .small_button(format!(
                                    "∠ {:.1}°",
                                    tab.view_rotation_rad.to_degrees()
                                ))
                                .on_hover_text("Click to reset canvas rotation to 0°")
                                .clicked()
                            {
                                reset_rot = true;
                            }
                        }
                        ui.separator();
                        ui.label(format!(
                            "Doc: {} × {} px ({:.0} ppi)  {:?}/{:?}",
                            tab.doc.width,
                            tab.doc.height,
                            tab.doc.dpi,
                            tab.doc.color_mode,
                            tab.doc.depth
                        ));
                        ui.separator();
                    }
                    if reset_rot {
                        self.reset_view_rotation();
                    }
                    ui.label(
                        egui::RichText::new(&self.status_message)
                            .color(egui::Color32::from_rgb(200, 224, 255)),
                    );
                });
            });
    }
    /// Renders every floated document tab in its own independent native OS window!
    /// Keeps floated windows cleanly above the main workspace while Russet is active
    /// (so clicking Layers/Tools panels never buries the image behind the workspace),
    /// and routes all keyboard commands (`⌘+`, `⌘-`, `⌘0`, `⌘1`, `⌘W`, `⌘J`, `⌘Z`, etc.)
    /// plus trackpad pinch/scroll zoom directly to the focused floating document.
    fn show_floating_document_windows(&mut self, ctx: &egui::Context) {
        let floating_indices: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| t.floating)
            .map(|(i, _)| i)
            .collect();
        if floating_indices.is_empty() {
            self.unfocused_since = None;
            return;
        }

        // Keep floating document windows above the main workspace whenever ANY Russet window
        // has focus (with a short 150ms grace window so clicking between the floating image
        // and the right-hand Layers panel never lets the image slip behind the workspace).
        let any_russet_focused =
            ctx.input(|i| i.raw.viewports.values().any(|v| v.focused == Some(true)));
        let modal_open = self.dialog.is_some() || self.pending_close_confirm.is_some();
        let keep_above = if modal_open {
            false
        } else if any_russet_focused {
            self.unfocused_since = None;
            true
        } else {
            let since = *self.unfocused_since.get_or_insert_with(Instant::now);
            let elapsed_ms = since.elapsed().as_millis();
            if elapsed_ms < 150 {
                ctx.request_repaint_after(std::time::Duration::from_millis(
                    (160u128.saturating_sub(elapsed_ms)) as u64,
                ));
                true
            } else {
                false
            }
        };
        let desired_level = if keep_above {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        };

        let mut dock_idx = None;
        let mut close_idx = None;
        let mut activate_idx = None;
        let mut needs_root_repaint = false;

        for idx in floating_indices {
            if idx >= self.tabs.len() {
                continue;
            }
            let (vp_id, title, win_w, win_h) = {
                let tab = &self.tabs[idx];
                let t = format!(
                    "{} @ {:.0}%{}",
                    tab.doc.name,
                    tab.zoom * 100.0,
                    if tab.dirty { " *" } else { "" }
                );
                let w = ((tab.doc.width as f32 * tab.zoom) + 64.0).clamp(360.0, 1180.0);
                let h = ((tab.doc.height as f32 * tab.zoom) + 96.0).clamp(280.0, 820.0);
                (
                    egui::ViewportId::from_hash_of(("russet_floating_tab", tab.tab_uid)),
                    t,
                    w,
                    h,
                )
            };
            ctx.show_viewport_immediate(
                vp_id,
                egui::ViewportBuilder::default()
                    .with_title(title)
                    .with_inner_size([win_w, win_h])
                    .with_min_inner_size([260.0, 200.0])
                    .with_window_level(desired_level),
                |vctx, _class| {
                    // Never allow Cmd+/Cmd- to scale egui chrome inside floating windows.
                    vctx.options_mut(|o| o.zoom_with_keyboard = false);
                    if (vctx.zoom_factor() - 1.0).abs() > 1e-4 {
                        vctx.set_zoom_factor(1.0);
                    }
                    if let Some(tab) = self.tabs.get_mut(idx) {
                        if tab.last_window_level != Some(desired_level) {
                            vctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                                desired_level,
                            ));
                            tab.last_window_level = Some(desired_level);
                        }
                    }

                    if vctx.input(|i| i.viewport().close_requested()) {
                        vctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                        close_idx = Some(idx);
                    }

                    let vp_focused = vctx.input(|i| i.viewport().focused == Some(true));
                    let any_key_pressed = vctx.input(|i| {
                        i.events
                            .iter()
                            .any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))
                    });
                    if vp_focused || any_key_pressed || vctx.input(|i| i.pointer.any_pressed()) {
                        self.active_tab = idx;
                        activate_idx = Some(idx);
                    }

                    // Dispatch ALL keyboard shortcuts (Cmd+, Cmd-, Cmd+0, Cmd+1, Cmd+W, Cmd+J,
                    // Cmd+Z, Cmd+S, adjustments, tool keys, Delete, etc.) directly in this floating window!
                    if vp_focused || any_key_pressed {
                        self.handle_shortcuts_inner(vctx, Some(&mut close_idx), Some(idx));
                        if any_key_pressed {
                            needs_root_repaint = true;
                        }
                    }

                    egui::TopBottomPanel::top(egui::Id::new(("float_bar", idx)))
                        .frame(
                            egui::Frame::NONE
                                .fill(StudioTheme::CHROME)
                                .inner_margin(egui::Margin::symmetric(8, 3)),
                        )
                        .show(vctx, |ui| {
                            ui.horizontal(|ui| {
                                if ui.small_button("Dock to Tabs").clicked() {
                                    dock_idx = Some(idx);
                                }
                                if let Some(tab) = self.tabs.get_mut(idx) {
                                    if ui.small_button("−").clicked() {
                                        tab.zoom = (tab.zoom / 1.25).max(0.05);
                                        needs_root_repaint = true;
                                    }
                                    ui.label(format!("{:.0}%", tab.zoom * 100.0));
                                    if ui.small_button("+").clicked() {
                                        tab.zoom = (tab.zoom * 1.25).min(32.0);
                                        needs_root_repaint = true;
                                    }
                                    if ui.small_button("100%").clicked() {
                                        tab.zoom = 1.0;
                                        tab.pan = egui::Vec2::ZERO;
                                        needs_root_repaint = true;
                                    }
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("Close ×").clicked() {
                                            close_idx = Some(idx);
                                        }
                                    },
                                );
                            });
                        });
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE.fill(StudioTheme::CANVAS_BG))
                        .show(vctx, |ui| {
                            if self.show_canvas_viewport(vctx, ui, idx, true) {
                                needs_root_repaint = true;
                            }
                        });
                },
            );
        }

        if let Some(ai) = activate_idx {
            if ai < self.tabs.len() {
                self.active_tab = ai;
            }
        }
        if let Some(di) = dock_idx {
            if let Some(tab) = self.tabs.get_mut(di) {
                tab.floating = false;
                tab.last_window_level = None;
                self.active_tab = di;
                self.status_message = format!("Docked '{}' back to tabs", tab.doc.name);
            }
        }
        if let Some(ci) = close_idx {
            self.request_close_tab(ci);
            needs_root_repaint = true;
        }
        if needs_root_repaint {
            ctx.request_repaint();
        }
    }

    /// Modal Save / Don't Save / Cancel prompt when closing dirty documents or quitting.
    fn show_close_confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending_close_confirm else {
            return;
        };
        let dirty_indices: Vec<usize> = match action {
            PendingCloseAction::CloseTab(idx) => {
                if self.tabs.get(idx).is_some_and(|t| t.dirty) {
                    vec![idx]
                } else {
                    Vec::new()
                }
            }
            PendingCloseAction::CloseOthers(keep) => self
                .tabs
                .iter()
                .enumerate()
                .filter(|&(i, t)| i != keep && t.dirty)
                .map(|(i, _)| i)
                .collect(),
            PendingCloseAction::CloseAll | PendingCloseAction::Quit => self
                .tabs
                .iter()
                .enumerate()
                .filter(|(_, t)| t.dirty)
                .map(|(i, _)| i)
                .collect(),
        };

        if dirty_indices.is_empty() {
            self.pending_close_confirm = None;
            match action {
                PendingCloseAction::CloseTab(idx) => self.force_close_tab(idx),
                PendingCloseAction::CloseOthers(keep) => {
                    if keep < self.tabs.len() {
                        let kept = self.tabs.remove(keep);
                        self.tabs.clear();
                        self.tabs.push(kept);
                        self.active_tab = 0;
                    }
                }
                PendingCloseAction::CloseAll => {
                    self.tabs.clear();
                    self.active_tab = 0;
                }
                PendingCloseAction::Quit => {
                    self.allow_close_now = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            return;
        }

        let first_idx = dirty_indices[0];
        let doc_name = self
            .tabs
            .get(first_idx)
            .map(|t| t.doc.name.clone())
            .unwrap_or_else(|| "Untitled".into());
        let extra = dirty_indices.len().saturating_sub(1);

        let mut do_save = false;
        let mut do_dont_save = false;
        let mut do_cancel = false;

        egui::Window::new("Save Changes?")
            .collapsible(false)
            .resizable(false)
            .movable(true)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.screen_rect().center())
            .show(ctx, |ui| {
                let heading = if extra > 0 {
                    format!(
                        "Save changes to \"{doc_name}\" (+ {extra} other unsaved document{}) before {}?",
                        if extra == 1 { "" } else { "s" },
                        if matches!(action, PendingCloseAction::Quit) {
                            "quitting"
                        } else {
                            "closing"
                        }
                    )
                } else {
                    format!(
                        "Save changes to \"{doc_name}\" before {}?",
                        if matches!(action, PendingCloseAction::Quit) {
                            "quitting"
                        } else {
                            "closing"
                        }
                    )
                };
                ui.label(egui::RichText::new(heading).strong());
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("Your edits will be lost if you don't save them.")
                        .weak()
                        .size(11.5),
                );
                ui.add_space(10.0);
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    do_cancel = true;
                } else if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    do_save = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("Don't Save").clicked() {
                        do_dont_save = true;
                    }
                    ui.add_space(16.0);
                    if ui.button("Cancel").clicked() {
                        do_cancel = true;
                    }
                    if ui
                        .add(egui::Button::new("Save").fill(StudioTheme::ACCENT))
                        .clicked()
                    {
                        do_save = true;
                    }
                });
            });

        if do_cancel {
            self.pending_close_confirm = None;
        } else if do_dont_save {
            self.pending_close_confirm = None;
            match action {
                PendingCloseAction::CloseTab(idx) => self.force_close_tab(idx),
                PendingCloseAction::CloseOthers(keep) => {
                    if keep < self.tabs.len() {
                        let kept = self.tabs.remove(keep);
                        self.tabs.clear();
                        self.tabs.push(kept);
                        self.active_tab = 0;
                    }
                }
                PendingCloseAction::CloseAll => {
                    self.tabs.clear();
                    self.active_tab = 0;
                }
                PendingCloseAction::Quit => {
                    self.allow_close_now = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        } else if do_save {
            let mut all_saved = true;
            for idx in dirty_indices {
                if !self.save_tab_by_index(idx, false) {
                    all_saved = false;
                    break;
                }
            }
            if all_saved {
                self.pending_close_confirm = None;
                match action {
                    PendingCloseAction::CloseTab(idx) => self.force_close_tab(idx),
                    PendingCloseAction::CloseOthers(keep) => {
                        if keep < self.tabs.len() {
                            let kept = self.tabs.remove(keep);
                            self.tabs.clear();
                            self.tabs.push(kept);
                            self.active_tab = 0;
                        }
                    }
                    PendingCloseAction::CloseAll => {
                        self.tabs.clear();
                        self.active_tab = 0;
                    }
                    PendingCloseAction::Quit => {
                        self.allow_close_now = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        }
    }
}

impl eframe::App for RussetApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Ensure egui NEVER hijacks Cmd+/Cmd-/Cmd+0 to scale the UI chrome instead of the image!
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        if (ctx.zoom_factor() - 1.0).abs() > 1e-4 {
            ctx.set_zoom_factor(1.0);
        }

        // Intercept OS window close / Cmd+Q to prompt for unsaved edits before quitting!
        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_close_now
            && self.tabs.iter().any(|t| t.dirty)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending_close_confirm = Some(PendingCloseAction::Quit);
        }

        for cmd_id in self.global_menu.drain_events() {
            execute_menu_command(self, ctx, &cmd_id);
        }
        self.sync_from_live_api();
        self.handle_shortcuts(ctx);
        show_photoshop_menu_bar(self, ctx);
        self.show_options_bar(ctx);
        self.show_status_bar(ctx);
        self.show_timeline_panel(ctx);
        self.show_tools_panel(ctx);
        show_photato_right_dock(self, ctx);
        self.show_canvas_workspace(ctx);
        self.show_floating_document_windows(ctx);
        if self.pending_auto_fit && self.last_viewport_size.x > 100.0 {
            let vp = self.last_viewport_size;
            for tab in &mut self.tabs {
                let zx = (vp.x - 48.0).max(64.0) / (tab.doc.width.max(1) as f32);
                let zy = (vp.y - 48.0).max(64.0) / (tab.doc.height.max(1) as f32);
                tab.zoom = zx.min(zy).clamp(0.05, 8.0);
                tab.pan = egui::Vec2::ZERO;
            }
            self.pending_auto_fit = false;
            ctx.request_repaint();
        }
        show_active_dialog(self, ctx);
        self.show_close_confirm_dialog(ctx);
        show_splash_if_visible(self, ctx);
    }
}

/// Applies exact Photato Build 1089 / Photoshop 2026 StudioTheme neutral dark chrome to `egui`.
fn apply_studio_theme(ctx: &egui::Context) {
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx.set_zoom_factor(1.0);
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = StudioTheme::PANEL;
    visuals.panel_fill = StudioTheme::CHROME;
    visuals.extreme_bg_color = StudioTheme::FIELD;
    visuals.faint_bg_color = StudioTheme::TAB;
    visuals.selection.bg_fill = StudioTheme::ACCENT;
    visuals.widgets.noninteractive.bg_fill = StudioTheme::PANEL;
    visuals.widgets.inactive.bg_fill = StudioTheme::FIELD;
    visuals.widgets.hovered.bg_fill = StudioTheme::SELECTED;
    visuals.widgets.active.bg_fill = StudioTheme::ACCENT;
    ctx.set_visuals(visuals);
}

/// Launches the native pure-Rust desktop application (zero Electron, zero WebView).
pub fn launch_desktop(engine: ComputeEngine, cfg: LaunchConfig) -> eframe::Result<()> {
    let size = cfg.window_size.unwrap_or([1480.0, 920.0]);
    let mut vp = egui::ViewportBuilder::default()
        .with_title("Russet — Photato on Rust")
        .with_inner_size(size)
        .with_min_inner_size([960.0, 620.0]);
    if let Some(pos) = cfg.window_pos {
        vp = vp.with_position(pos);
    }
    let options = eframe::NativeOptions {
        viewport: vp,
        ..Default::default()
    };
    eframe::run_native(
        "Russet — Photato on Rust",
        options,
        Box::new(move |cc| {
            apply_studio_theme(&cc.egui_ctx);
            let ctx = cc.egui_ctx.clone();
            #[cfg(target_os = "windows")]
            let native_hwnd = {
                use raw_window_handle::{HasWindowHandle, RawWindowHandle};
                cc.window_handle().ok().and_then(|wh| match wh.as_raw() {
                    RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
                    _ => None,
                })
            };
            #[cfg(not(target_os = "windows"))]
            let native_hwnd = None;
            Ok(Box::new(RussetApp::new(engine, cfg, ctx, native_hwnd)))
        }),
    )
}

#[allow(dead_code)]
fn _unused_guard(_: (&Pixel, fn(&Surface) -> Surface)) {
    let _ = equalize;
}

impl RussetApp {
    /// Applies the 4-corner Perspective Crop quad (`TL, TR, BR, BL`) using an exact inverse homography.
    pub fn apply_perspective_crop_quad(&mut self) {
        let Some(quad) = self.perspective_crop_quad.take() else {
            return;
        };
        let top_w = (quad[1].0 - quad[0].0).hypot(quad[1].1 - quad[0].1);
        let bot_w = (quad[2].0 - quad[3].0).hypot(quad[2].1 - quad[3].1);
        let left_h = (quad[3].0 - quad[0].0).hypot(quad[3].1 - quad[0].1);
        let right_h = (quad[2].0 - quad[1].0).hypot(quad[2].1 - quad[1].1);
        let out_w = top_w.max(bot_w).round().max(16.0) as u32;
        let out_h = left_h.max(right_h).round().max(16.0) as u32;

        let dst_rect = [
            (0.0, 0.0),
            (out_w as f64, 0.0),
            (out_w as f64, out_h as f64),
            (0.0, out_h as f64),
        ];
        let src_quad = [
            (quad[0].0 as f64, quad[0].1 as f64),
            (quad[1].0 as f64, quad[1].1 as f64),
            (quad[2].0 as f64, quad[2].1 as f64),
            (quad[3].0 as f64, quad[3].1 as f64),
        ];
        let Some(h_inv) = russet_imaging::solve_homography(dst_rect, src_quad) else {
            self.status_message = "Perspective Crop: degenerate quad".into();
            return;
        };
        if let Some(tab) = self.active_tab_mut() {
            if let Ok(comp) = composite_document(&tab.doc) {
                let mut out =
                    Surface::new_with_depth(out_w, out_h, comp.depth(), comp.color_encoding());
                let (sw, sh) = (comp.width() as f64, comp.height() as f64);
                for y in 0..out_h {
                    for x in 0..out_w {
                        let xf = x as f64 + 0.5;
                        let yf = y as f64 + 0.5;
                        let wv = h_inv[6] * xf + h_inv[7] * yf + h_inv[8];
                        if wv.abs() < 1e-9 {
                            continue;
                        }
                        let sx = (h_inv[0] * xf + h_inv[1] * yf + h_inv[2]) / wv;
                        let sy = (h_inv[3] * xf + h_inv[4] * yf + h_inv[5]) / wv;
                        if sx >= 0.0 && sy >= 0.0 && sx < sw - 1.0 && sy < sh - 1.0 {
                            let ix = sx.floor() as u32;
                            let iy = sy.floor() as u32;
                            let fx = (sx - ix as f64) as f32;
                            let fy = (sy - iy as f64) as f32;
                            let p00 = comp.get_pixel_f32(ix, iy);
                            let p10 = comp.get_pixel_f32(ix + 1, iy);
                            let p01 = comp.get_pixel_f32(ix, iy + 1);
                            let p11 = comp.get_pixel_f32(ix + 1, iy + 1);
                            let bilerp = |a: f32, b: f32, c: f32, d: f32| {
                                (a * (1.0 - fx) + b * fx) * (1.0 - fy)
                                    + (c * (1.0 - fx) + d * fx) * fy
                            };
                            out.set_pixel_f32(
                                x,
                                y,
                                Pixel::new(
                                    bilerp(p00.r, p10.r, p01.r, p11.r),
                                    bilerp(p00.g, p10.g, p01.g, p11.g),
                                    bilerp(p00.b, p10.b, p01.b, p11.b),
                                    bilerp(p00.a, p10.a, p01.a, p11.a),
                                ),
                            );
                        }
                    }
                }
                tab.doc.width = out_w;
                tab.doc.height = out_h;
                tab.doc.layers.clear();
                tab.doc.add_background_layer(out);
                tab.commit_state("Perspective Crop");
                self.status_message = format!("Applied Perspective Crop ({out_w}×{out_h} px)");
            }
        }
    }
}

/// Samples a single pixel or N×N square average (`0=Point, 1=3×3, 2=5×5, 3=11×11, 4=31×31, 5=51×51, 6=101×101`).
fn sample_averaged_pixel(
    comp: &Surface,
    cx: f32,
    cy: f32,
    sample_size_idx: usize,
) -> Option<[u8; 4]> {
    let ix = cx.floor() as i32;
    let iy = cy.floor() as i32;
    if ix < 0 || iy < 0 || (ix as u32) >= comp.width() || (iy as u32) >= comp.height() {
        return None;
    }
    let half = match sample_size_idx {
        0 => 0i32,
        1 => 1,
        2 => 2,
        3 => 5,
        4 => 15,
        5 => 25,
        _ => 50,
    };
    if half == 0 {
        return Some(comp.get_pixel(ix as u32, iy as u32));
    }
    let (w, h) = (comp.width() as i32, comp.height() as i32);
    let x0 = (ix - half).max(0);
    let x1 = (ix + half).min(w - 1);
    let y0 = (iy - half).max(0);
    let y1 = (iy + half).min(h - 1);
    let (mut sr, mut sg, mut sb, mut sa, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let p = comp.get_pixel(x as u32, y as u32);
            sr += p[0] as u64;
            sg += p[1] as u64;
            sb += p[2] as u64;
            sa += p[3] as u64;
            n += 1;
        }
    }
    let r = sr.checked_div(n)? as u8;
    let g = sg.checked_div(n)? as u8;
    let b = sb.checked_div(n)? as u8;
    let a = sa.checked_div(n)? as u8;
    Some([r, g, b, a])
}

/// Magnetic Lasso edge snapper: finds highest Sobel luminance gradient within a 9×9 search window.
fn snap_to_sobel_edge(comp: &Surface, cx: f32, cy: f32) -> (f32, f32) {
    let (w, h) = (comp.width() as i32, comp.height() as i32);
    if w < 3 || h < 3 {
        return (cx, cy);
    }
    let ix = cx.round() as i32;
    let iy = cy.round() as i32;
    let lum = |x: i32, y: i32| -> f32 {
        let p = comp.get_pixel(x.clamp(0, w - 1) as u32, y.clamp(0, h - 1) as u32);
        0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32
    };
    let mut best_mag = 18.0f32;
    let mut best_pt = (cx, cy);
    for dy in -4..=4 {
        let y = (iy + dy).clamp(1, h - 2);
        for dx in -4..=4 {
            let x = (ix + dx).clamp(1, w - 2);
            let gx = -lum(x - 1, y - 1) - 2.0 * lum(x - 1, y) - lum(x - 1, y + 1)
                + lum(x + 1, y - 1)
                + 2.0 * lum(x + 1, y)
                + lum(x + 1, y + 1);
            let gy = -lum(x - 1, y - 1) - 2.0 * lum(x, y - 1) - lum(x + 1, y - 1)
                + lum(x - 1, y + 1)
                + 2.0 * lum(x, y + 1)
                + lum(x + 1, y + 1);
            let mag = gx.hypot(gy);
            if mag > best_mag {
                best_mag = mag;
                best_pt = (x as f32, y as f32);
            }
        }
    }
    best_pt
}

/// Builds 5 Photoshop-style Custom Vector Shapes (`Starburst`, `Arrow`, `Heart`, `Speech Bubble`, `Shield`).
fn build_custom_shape_path(
    idx: usize,
    rx0: f32,
    ry0: f32,
    rw: f32,
    rh: f32,
) -> (&'static str, russet_core::VectorPath) {
    use russet_core::{BezierKnot, SubPath, VectorPath};
    let pt = |u: f32, v: f32| BezierKnot::corner(rx0 + u * rw, ry0 + v * rh);
    match idx % 5 {
        0 => (
            "Starburst",
            VectorPath::polygon(
                rx0 + rw * 0.5,
                ry0 + rh * 0.5,
                rw * 0.5,
                rh * 0.5,
                12,
                Some(0.52),
            ),
        ),
        1 => (
            "Arrow",
            VectorPath {
                subpaths: vec![SubPath::new(
                    vec![
                        pt(0.0, 0.30),
                        pt(0.58, 0.30),
                        pt(0.58, 0.08),
                        pt(1.0, 0.50),
                        pt(0.58, 0.92),
                        pt(0.58, 0.70),
                        pt(0.0, 0.70),
                    ],
                    true,
                )],
            },
        ),
        2 => {
            let mut knots = Vec::with_capacity(32);
            for i in 0..32 {
                let t = (i as f32) * std::f32::consts::TAU / 32.0;
                let hx = 16.0 * t.sin().powi(3);
                let hy = -(13.0 * t.cos()
                    - 5.0 * (2.0 * t).cos()
                    - 2.0 * (3.0 * t).cos()
                    - (4.0 * t).cos());
                let u = (hx / 34.0) + 0.5;
                let v = (hy / 34.0) + 0.48;
                knots.push(pt(u, v));
            }
            (
                "Heart",
                VectorPath {
                    subpaths: vec![SubPath::new(knots, true)],
                },
            )
        }
        3 => (
            "Speech Bubble",
            VectorPath {
                subpaths: vec![SubPath::new(
                    vec![
                        pt(0.06, 0.06),
                        pt(0.94, 0.06),
                        pt(0.94, 0.74),
                        pt(0.42, 0.74),
                        pt(0.18, 0.98),
                        pt(0.24, 0.74),
                        pt(0.06, 0.74),
                    ],
                    true,
                )],
            },
        ),
        _ => (
            "Shield",
            VectorPath {
                subpaths: vec![SubPath::new(
                    vec![
                        pt(0.50, 0.02),
                        pt(0.95, 0.16),
                        pt(0.88, 0.62),
                        pt(0.50, 0.98),
                        pt(0.12, 0.62),
                        pt(0.05, 0.16),
                    ],
                    true,
                )],
            },
        ),
    }
}

/// Live marquee drag preview `(start_canvas, end_canvas, is_elliptical)`.
type MarqueeLiveRect = ((f32, f32), (f32, f32), bool);

/// Adobe Photoshop Shift (1:1 square/circle) & Option/Alt (draw from center) rectangle constraint.
fn compute_constrained_rect(
    start: (f32, f32),
    end: (f32, f32),
    constrain_square: bool,
    from_center: bool,
) -> (f32, f32, f32, f32) {
    let mut dx = end.0 - start.0;
    let mut dy = end.1 - start.1;
    if constrain_square {
        let side = dx.abs().max(dy.abs());
        dx = if dx < 0.0 { -side } else { side };
        dy = if dy < 0.0 { -side } else { side };
    }
    let (ax, ay) = if from_center {
        (start.0 - dx, start.1 - dy)
    } else {
        start
    };
    let (bx, by) = (start.0 + dx, start.1 + dy);
    (ax.min(bx), ay.min(by), ax.max(bx), ay.max(by))
}

/// Adobe Photoshop Shift 45-degree angle snap (for Gradient, Line, Ruler, Move).
fn snap_point_45(start: (f32, f32), end: (f32, f32)) -> (f32, f32) {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let len = dx.hypot(dy);
    if len < 1e-4 {
        return end;
    }
    let step = std::f32::consts::FRAC_PI_4;
    let snapped = (dy.atan2(dx) / step).round() * step;
    (start.0 + len * snapped.cos(), start.1 + len * snapped.sin())
}

/// Draws crisp screen-space Adobe Photoshop marching ants (4px alternating white/black dashes)
/// along any polyline (marquee rect, ellipse, or live lasso).
fn draw_marching_ants_polyline(
    painter: &egui::Painter,
    pts: &[egui::Pos2],
    closed: bool,
    phase: f32,
) {
    if pts.len() < 2 {
        return;
    }
    let count = if closed { pts.len() } else { pts.len() - 1 };
    let dash_len = 4.0_f32;
    let period = dash_len * 2.0;
    let mut dist_accum = phase.rem_euclid(period);
    for i in 0..count {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        let seg_len = a.distance(b);
        if seg_len < 0.25 {
            continue;
        }
        // Solid white underlay guarantees 100% contrast on dark canvases
        painter.line_segment([a, b], egui::Stroke::new(1.25_f32, egui::Color32::WHITE));
        let dir = (b - a) / seg_len;
        let mut s = 0.0_f32;
        while s < seg_len {
            let cyc = (dist_accum + s).rem_euclid(period);
            let in_black = cyc >= dash_len;
            let rem = if in_black { period - cyc } else { dash_len - cyc };
            let next_s = (s + rem).min(seg_len);
            if in_black {
                painter.line_segment(
                    [a + dir * s, a + dir * next_s],
                    egui::Stroke::new(1.25_f32, egui::Color32::BLACK),
                );
            }
            s = next_s;
        }
        dist_accum = (dist_accum + seg_len).rem_euclid(period);
    }
}

/// Draws crisp screen-space Adobe Photoshop animated marching ants around an ellipse.
fn draw_marching_ants_ellipse(painter: &egui::Painter, rect: egui::Rect, phase: f32) {
    let c = rect.center();
    let rx = (rect.width() * 0.5).max(0.5);
    let ry = (rect.height() * 0.5).max(0.5);
    let segs = 96usize;
    let pts: Vec<egui::Pos2> = (0..segs)
        .map(|i| {
            let theta = (i as f32 / segs as f32) * std::f32::consts::TAU;
            egui::pos2(c.x + rx * theta.cos(), c.y + ry * theta.sin())
        })
        .collect();
    draw_marching_ants_polyline(painter, &pts, true, phase);
}

#[cfg(test)]
mod wave_r1b_tool_tests {
    use super::*;

    #[test]
    fn custom_shapes_all_five_produce_valid_closed_vector_paths() {
        for idx in 0..5 {
            let (name, path) = build_custom_shape_path(idx, 10.0, 20.0, 100.0, 80.0);
            assert!(!name.is_empty());
            assert_eq!(path.subpaths.len(), 1);
            assert!(path.subpaths[0].closed);
            assert!(path.subpaths[0].knots.len() >= 6);
        }
    }

    #[test]
    fn magnetic_lasso_snaps_to_high_contrast_vertical_edge() {
        let mut s = Surface::filled(32, 32, [0, 0, 0, 255]);
        for y in 0..32 {
            for x in 16..32 {
                s.set_pixel(x, y, [255, 255, 255, 255]);
            }
        }
        let snapped = snap_to_sobel_edge(&s, 13.0, 16.0);
        assert!(
            (snapped.0 - 15.5).abs() <= 1.0,
            "Expected Magnetic Lasso to snap near x=15..16 edge, got {:?}",
            snapped
        );
    }

    #[test]
    fn eyedropper_average_sampling_blends_neighborhood() {
        let mut s = Surface::filled(16, 16, [0, 0, 0, 255]);
        s.set_pixel(8, 8, [90, 180, 255, 255]);
        let pt = sample_averaged_pixel(&s, 8.2, 8.2, 0).unwrap();
        assert_eq!(pt, [90, 180, 255, 255]);
        let avg3 = sample_averaged_pixel(&s, 8.2, 8.2, 1).unwrap();
        assert_eq!(avg3[0], 10); // 90 / 9 = 10
        assert_eq!(avg3[1], 20); // 180 / 9 = 20
    }

    #[test]
    fn adobe_marquee_shift_and_alt_constraints() {
        // Shift constrains to 1:1 square
        let (x0, y0, x1, y1) = compute_constrained_rect((50.0, 50.0), (110.0, 80.0), true, false);
        assert_eq!((x0, y0, x1, y1), (50.0, 50.0, 110.0, 110.0));
        // Option/Alt draws symmetrically from center
        let (x0, y0, x1, y1) = compute_constrained_rect((50.0, 50.0), (70.0, 60.0), false, true);
        assert_eq!((x0, y0, x1, y1), (30.0, 40.0, 70.0, 60.0));
        // Shift + Option/Alt draws centered 1:1 square
        let (x0, y0, x1, y1) = compute_constrained_rect((50.0, 50.0), (80.0, 60.0), true, true);
        assert_eq!((x0, y0, x1, y1), (20.0, 20.0, 80.0, 80.0));
    }

    #[test]
    fn adobe_shift_45_degree_angle_snap() {
        let (sx, sy) = snap_point_45((10.0, 10.0), (110.0, 15.0));
        assert!((sy - 10.0).abs() < 1e-3);
        assert!(sx > 100.0);
        let (dx, dy) = snap_point_45((0.0, 0.0), (100.0, 90.0));
        assert!((dx - dy).abs() < 1e-3);
    }
}
