//! Declarative schema for all 61+ Adobe Photoshop 27.2.0 & Russet dialogs.
//!
//! Each native OS shell (macOS AppKit `NSPanel`, Windows Win32 modeless `HWND`, Linux GTK4
//! `GtkWindow`) implements ONE generic `DialogRenderer` that reads `DialogSpec` and produces
//! genuine, movable, non-blocking native OS controls with live canvas preview.

use std::collections::BTreeMap;

use crate::interactive_studios::{
    AnchorGridStudioState, ColorRangeStudioState, CurvesStudioState, GradientEditorState,
    Histogram256, InteractiveCanvasKind, LevelsStudioState,
};
use russet_core::{GradientInterpolationMethod, PixelDepth, Surface};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_imaging::{
    apply_acr_local_masks, apply_calculations, apply_depth_lens_blur, apply_lens_optics,
    apply_trap, apply_upright_transform, apply_vanishing_point_plane, black_and_white_calibrated,
    blur_gallery, box_blur, brightness_contrast, build_levels_lut8, channel_mixer, color_balance,
    color_halftone, crystallize, curves, develop_camera_raw, dust_and_scratches, emboss,
    enhance_raw_pipeline_f32, estimate_auto_upright, exposure, find_edges, gradient_map,
    hue_saturation, lens_blur, levels, median, oil_paint, pointillize, polar_coordinates,
    reduce_noise, render_flame, render_picture_frame, render_tree, ripple, selective_color,
    shadows_highlights, smart_blur, smart_sharpen, wave, zigzag, AcrLocalAdjustments,
    AcrLocalMaskLayer, AcrMaskComponent, AcrMaskKind, AcrMaskOp, BlackWhiteWeights,
    BlurGalleryParams, CalcChannel, CalculationsParams, CameraRawParams, ColorBalanceParams,
    ColorBalanceTriplet, DepthLensBlurParams, FlameParams, HueSatRange, HueSatValues,
    HueSaturationParams, LensBlurParams, LensOpticsParams, LevelsChannel, OilPaintParams,
    PictureFrameParams, PolarMode, RawEnhanceOptions, ReduceNoiseParams, RippleSize,
    ShadowsHighlightsParams, SmartBlurMode, SmartBlurQuality, SmartSharpenParams, SphereMode,
    TreeParams, UprightMode, VanishingPointParams, WaveParams, WaveType, ZigZagStyle,
};

/// All 21 Photoshop 27.2.0 Settings / Preferences categories.
pub const SETTINGS_CATEGORIES: &[&str] = &[
    "General",
    "Interface",
    "Workspace",
    "Notifications",
    "Tools",
    "History",
    "File Handling",
    "Export",
    "Performance",
    "Image Processing",
    "Scratch Disks",
    "Cursors",
    "Transparency & Gamut",
    "Units & Rulers",
    "Guides, Grid & Slices",
    "Plugins",
    "Type",
    "Enhanced Controls",
    "Technology Previews",
    "Product Improvement",
    "Camera Raw",
];

/// Returns dedicated Photoshop 27.2.0 controls for each of the 21 Preferences categories.
pub fn settings_controls_for_category(cat: usize) -> Vec<DialogControl> {
    use DialogControl::*;
    let mut controls = vec![
        dropdown(
            "category",
            "Category",
            SETTINGS_CATEGORIES,
            cat.min(SETTINGS_CATEGORIES.len() - 1),
        ),
        Separator,
    ];
    match cat {
        // 0: General
        0 => {
            controls.extend([
                dropdown(
                    "color_picker",
                    "Color Picker",
                    &["Russet / Adobe Spectrum", "System Color Picker"],
                    0,
                ),
                dropdown(
                    "interpolation",
                    "Image Interpolation",
                    &[
                        "Bicubic Automatic",
                        "Bicubic Smoother",
                        "Bicubic Sharper",
                        "Bilinear",
                        "Nearest Neighbor",
                    ],
                    0,
                ),
                toggle("auto_show_home", "Auto-Show Home Screen", true),
                toggle("legacy_new_doc", "Use Legacy New Document Interface", false),
                toggle("export_clipboard", "Export Clipboard", true),
                toggle("resize_on_place", "Resize Image During Place", true),
                Separator,
                toggle(
                    "auto_check_updates",
                    "Automatically Check for Updates on Launch (GitHub Releases)",
                    true,
                ),
                toggle(
                    "auto_install_updates",
                    "Automatically Download & Install Updates",
                    false,
                ),
                toggle(
                    "include_prereleases",
                    "Include Pre-Release (RC) Builds",
                    true,
                ),
            ]);
        }
        // 1: Interface
        1 => {
            controls.extend([
                dropdown(
                    "ui_theme",
                    "Color Theme",
                    &[
                        "Darkest (Spectrum)",
                        "Dark Gray",
                        "Medium Gray",
                        "Light Gray",
                    ],
                    0,
                ),
                dropdown(
                    "highlight_color",
                    "Highlight Color",
                    &["Blue (Adobe)", "Default"],
                    0,
                ),
                toggle("show_global_menu", "Show Global OS Menu Bar", true),
                toggle("show_in_app_menu", "Show In-App Menu Bar", false),
                toggle("show_tooltips", "Show Tool Tips", true),
                toggle("show_menu_colors", "Show Menu Colors", true),
            ]);
        }
        // 2: Workspace
        2 => {
            controls.extend([
                toggle("open_as_tabs", "Open Documents as Tabs", true),
                toggle(
                    "floating_docking",
                    "Enable Floating Document Window Docking",
                    true,
                ),
                toggle("auto_collapse_panels", "Auto-Collapse Iconic Panels", false),
                toggle("large_tabs", "Large Tabs", false),
                toggle("show_contextual_bar", "Show Contextual Task Bar", true),
            ]);
        }
        // 3: Notifications
        3 => {
            controls.extend([
                toggle(
                    "desktop_notifications",
                    "Enable Desktop Notifications",
                    true,
                ),
                toggle(
                    "notify_export_complete",
                    "Notify When Batch / Export Completes",
                    true,
                ),
            ]);
        }
        // 4: Tools
        4 => {
            controls.extend([
                toggle("scrubby_zoom", "Scrubby Zoom", true),
                toggle("animated_zoom", "Animated Zoom", true),
                toggle("zoom_scroll_wheel", "Zoom with Scroll Wheel", false),
                toggle("spring_loaded_tools", "Spring-Loaded Tool Shortcuts", true),
                toggle("shift_tool_switch", "Use Shift Key for Tool Switch", true),
                toggle("overscroll", "Overscroll", false),
            ]);
        }
        // 5: History
        5 => {
            controls.extend([
                int_field("history_states", "History States", 10, 1000, 50, ""),
                toggle("history_log", "Save History Log", false),
                dropdown(
                    "history_detail",
                    "Edit Log Items",
                    &["Sessions Only", "Concise", "Detailed"],
                    1,
                ),
            ]);
        }
        // 6: File Handling
        6 => {
            controls.extend([
                toggle("save_in_background", "Save in Background", true),
                toggle(
                    "auto_recovery",
                    "Automatically Save Recovery Information",
                    true,
                ),
                dropdown(
                    "auto_recovery_interval",
                    "Recovery Interval",
                    &["5 Minutes", "10 Minutes", "15 Minutes", "30 Minutes"],
                    1,
                ),
                toggle(
                    "maximize_psd_compat",
                    "Maximize PSD and PSB File Compatibility",
                    true,
                ),
                int_field(
                    "recent_files_count",
                    "Recent File List Contains",
                    5,
                    100,
                    20,
                    "",
                ),
            ]);
        }
        // 7: Export
        7 => {
            controls.extend([
                dropdown(
                    "quick_export_format",
                    "Quick Export Format",
                    &["PNG", "JPEG", "WebP", "TIFF"],
                    0,
                ),
                int_field(
                    "quick_export_quality",
                    "Quick Export Quality",
                    1,
                    100,
                    92,
                    "%",
                ),
                toggle("quick_export_srgb", "Convert to sRGB on Export", true),
                toggle(
                    "quick_export_metadata",
                    "Include Copyright & Contact Metadata",
                    false,
                ),
            ]);
        }
        // 8: Performance
        8 => {
            controls.extend([
                toggle(
                    "gpu_accel",
                    "Use Graphics Processor (Metal/Vulkan/DX12)",
                    true,
                ),
                int_field("mem_usage_pct", "Let Russet Use RAM", 20, 90, 70, "%"),
                int_field("cache_levels", "Cache Levels", 1, 8, 4, ""),
                dropdown(
                    "cache_tile_size",
                    "Cache Tile Size",
                    &["128K", "256K", "512K", "1024K"],
                    1,
                ),
                toggle(
                    "paged_canvas_streaming",
                    "Enable 300k Paged Tile Viewport Streaming",
                    true,
                ),
            ]);
        }
        // 9: Image Processing
        9 => {
            controls.extend([
                dropdown(
                    "engine_mode",
                    "Imaging Engine Mode",
                    &["Photoshop 27.2 Calibrated", "Native / Legacy"],
                    0,
                ),
                dropdown(
                    "select_subject_mode",
                    "Subject / Remove BG",
                    &[
                        "Automatic (Hybrid + Local BiRefNet-Lite)",
                        "High Precision Local Neural (BiRefNet-Lite MIT)",
                        "Device Fast (Vision / Uniform Backdrop)",
                    ],
                    0,
                ),
                toggle(
                    "install_birefnet",
                    "Download / Install Local BiRefNet-Lite (MIT) Model on OK",
                    false,
                ),
                toggle(
                    "install_lensfun",
                    "Download / Update Open Lensfun Camera & Lens Optics Database on OK",
                    false,
                ),
                toggle(
                    "install_raw_neural",
                    "Download / Install Neural RAW Denoise (NAFNet MIT) + 2x Super-Res (Swin2SR Apache-2.0) on OK",
                    false,
                ),
                InfoText {
                    text: "Installed models and Lensfun XML profiles are shared automatically across Photato and Russet.",
                },
            ]);
        }
        // 10: Scratch Disks
        10 => {
            controls.extend([
                toggle(
                    "scratch_primary",
                    "Use System Startup Volume as Primary Scratch Disk",
                    true,
                ),
                int_field(
                    "scratch_limit_gb",
                    "Scratch Disk Soft Cap",
                    2,
                    256,
                    32,
                    "GB",
                ),
            ]);
        }
        // 11: Cursors
        11 => {
            controls.extend([
                dropdown(
                    "painting_cursor",
                    "Painting Cursors",
                    &[
                        "Normal Brush Tip",
                        "Full Size Brush Tip",
                        "Standard",
                        "Precise",
                    ],
                    0,
                ),
                dropdown("other_cursor", "Other Cursors", &["Standard", "Precise"], 0),
                toggle("brush_crosshair", "Show Crosshair in Brush Tip", false),
                toggle("brush_leash", "Show Brush Leash While Smoothing", true),
            ]);
        }
        // 12: Transparency & Gamut
        12 => {
            controls.extend([
                dropdown(
                    "checker_size",
                    "Grid Size",
                    &["None", "Small", "Medium", "Large"],
                    2,
                ),
                dropdown(
                    "checker_colors",
                    "Grid Colors",
                    &["Light", "Medium", "Dark"],
                    1,
                ),
                int_field("gamut_opacity", "Gamut Warning Opacity", 10, 100, 100, "%"),
            ]);
        }
        // 13: Units & Rulers
        13 => {
            controls.extend([
                dropdown(
                    "ruler_units",
                    "Ruler Units",
                    &["Pixels", "Inches", "Centimeters", "Millimeters", "Points"],
                    0,
                ),
                dropdown(
                    "type_units",
                    "Type Units",
                    &["Points", "Pixels", "Millimeters"],
                    0,
                ),
                int_field("print_res", "Print Resolution", 72, 1200, 300, "ppi"),
                int_field("screen_res", "Screen Resolution", 72, 300, 72, "ppi"),
            ]);
        }
        // 14: Guides, Grid & Slices
        14 => {
            controls.extend([
                dropdown(
                    "guide_color",
                    "Canvas Guide Color",
                    &["Cyan", "Light Blue", "Red", "Green", "Light Gray"],
                    0,
                ),
                int_field("grid_spacing", "Gridline Every", 8, 512, 64, "px"),
                int_field("grid_subdivisions", "Subdivisions", 1, 16, 4, ""),
                toggle("show_slice_numbers", "Show Slice Numbers", true),
            ]);
        }
        // 15: Plugins
        15 => {
            controls.extend([
                toggle(
                    "allow_dev_plugins",
                    "Enable Developer Mode for Local Plugins",
                    true,
                ),
                toggle(
                    "enable_remote_api",
                    "Allow Loopback /v1 & /v2 Automation Connections",
                    true,
                ),
            ]);
        }
        // 16: Type
        16 => {
            controls.extend([
                toggle("smart_quotes", "Use Smart Quotes", true),
                toggle(
                    "missing_glyph_protect",
                    "Enable Missing Glyph Protection",
                    true,
                ),
                dropdown(
                    "text_engine",
                    "Text Engine Options",
                    &["Latin and East Asian Layout", "World-Ready Layout"],
                    1,
                ),
            ]);
        }
        // 17: Enhanced Controls
        17 => {
            controls.extend([
                toggle("show_contextual_bar", "Show Contextual Task Bar", true),
                toggle("live_brush_preview", "Live Brush Tip Preview", true),
                toggle(
                    "quick_compare_split",
                    "Enable Quick Compare (\\) Split View",
                    true,
                ),
            ]);
        }
        // 18: Technology Previews
        18 => {
            controls.extend([
                toggle(
                    "gpu_accel",
                    "Enable Native GPU Compute Previews (Metal/Vulkan/DX12)",
                    true,
                ),
                toggle(
                    "preserve_details_2",
                    "Enable Preserve Details 2.0 Upscale",
                    true,
                ),
                toggle(
                    "precise_color_mgmt",
                    "Enable Wide-Gamut 16/32-bit HDR Display",
                    true,
                ),
            ]);
        }
        // 19: Product Improvement
        19 => {
            controls.extend([
                toggle(
                    "local_diagnostics",
                    "Keep Diagnostics Strictly Local (Zero Telemetry)",
                    true,
                ),
                InfoText {
                    text: "Russet never phones home or uploads user artwork or telemetry.",
                },
            ]);
        }
        // 20: Camera Raw
        _ => {
            controls.extend([
                dropdown(
                    "raw_default",
                    "Global RAW Default",
                    &["Russet / Adobe Default", "Camera Settings"],
                    1,
                ),
                dropdown(
                    "raw_bit_depth",
                    "Default RAW Output Depth",
                    &["8 Bits/Channel", "16 Bits/Channel"],
                    1,
                ),
                toggle(
                    "raw_lens_profile",
                    "Enable Lens Profile Corrections Automatically",
                    true,
                ),
            ]);
        }
    }
    controls
}

/// Photoshop Photo Filter preset names & RGB values (matches PS 27.2.0 Photo Filter list).
pub const PHOTO_FILTER_PRESETS: &[(&str, [u8; 3])] = &[
    ("Warming Filter (85)", [236, 138, 0]),
    ("Warming Filter (LBA)", [250, 150, 0]),
    ("Warming Filter (81)", [235, 177, 19]),
    ("Cooling Filter (80)", [0, 109, 255]),
    ("Cooling Filter (LBB)", [0, 93, 255]),
    ("Cooling Filter (82)", [0, 181, 255]),
    ("Red", [234, 26, 26]),
    ("Orange", [243, 132, 23]),
    ("Yellow", [249, 227, 28]),
    ("Green", [25, 201, 25]),
    ("Cyan", [29, 203, 234]),
    ("Blue", [29, 53, 234]),
    ("Violet", [155, 29, 234]),
    ("Magenta", [227, 24, 227]),
    ("Sepia", [172, 122, 51]),
    ("Deep Red", [255, 0, 0]),
    ("Deep Blue", [0, 34, 205]),
    ("Deep Emerald", [0, 141, 0]),
    ("Deep Yellow", [255, 213, 0]),
    ("Underwater", [0, 194, 177]),
    ("Custom Color", [236, 138, 0]),
];

pub const PHOTO_FILTER_PRESET_NAMES: &[&str] = &[
    "Warming Filter (85)",
    "Warming Filter (LBA)",
    "Warming Filter (81)",
    "Cooling Filter (80)",
    "Cooling Filter (LBB)",
    "Cooling Filter (82)",
    "Red",
    "Orange",
    "Yellow",
    "Green",
    "Cyan",
    "Blue",
    "Violet",
    "Magenta",
    "Sepia",
    "Deep Red",
    "Deep Blue",
    "Deep Emerald",
    "Deep Yellow",
    "Underwater",
    "Custom Color",
];

/// Every dialog supported across macOS, Windows, and Linux native shells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DialogKind {
    // Document / File
    NewDocument,
    ImageSize,
    CanvasSize,
    Fill,
    Stroke,
    ExportAs,
    BatchProcessor,
    Trim,
    FitImage,
    RotateArbitrary,
    // Adjustments
    Levels,
    Curves,
    BrightnessContrast,
    Exposure,
    Vibrance,
    HueSaturation,
    ColorBalance,
    BlackWhite,
    PhotoFilter,
    ChannelMixer,
    ColorLookup,
    Posterize,
    Threshold,
    GradientMap,
    GradientEditor,
    SelectiveColor,
    ShadowsHighlights,
    // Blur Filters
    GaussianBlur,
    BoxBlur,
    MotionBlur,
    RadialBlur,
    SurfaceBlur,
    SmartBlur,
    LensBlur,
    FieldBlur,
    IrisBlur,
    TiltShiftBlur,
    // Sharpen & Noise Filters
    UnsharpMask,
    SmartSharpen,
    ReduceNoise,
    AddNoise,
    DustAndScratches,
    Median,
    // Stylize, Pixelate & Other Filters
    HighPass,
    Emboss,
    FindEdges,
    OilPaint,
    Mosaic,
    ColorHalftone,
    Crystallize,
    Pointillize,
    // Distort Filters
    Pinch,
    PolarCoordinates,
    Ripple,
    Spherize,
    Twirl,
    Wave,
    ZigZag,
    Displace,
    Liquify,
    // Selection, Layer & Workspace
    FeatherSelection,
    SelectionModify,
    ColorRange,
    SelectAndMask,
    LayerStyle,
    GlobalLight,
    ScaleEffects,
    FadeLastOp,
    FindReplaceText,
    WarpText,
    Glyphs,
    MatchFont,
    RenderFlame,
    RenderTree,
    RenderPictureFrame,
    VanishingPoint,
    RenderVideo,
    NewGuideLayout,
    SaveSelection,
    LoadSelection,
    Calculations,
    Trap,
    CameraRaw,
    Settings,
    SearchCommands,
    AiStudio,
    LocalApiServer,
    FilterGallery,
    ApplyImage,
    ContentAwareFill,
    RenameLayer,
    HelpCenter,
    WhatsNew,
    WorkflowGuide,
    WorkflowFlowchart,
    ScriptActionStudio,
    WelcomeTour,
    ScriptConsole,
    PluginManager,
    KeyboardShortcuts,
    About,
}

impl DialogKind {
    pub const ALL: &'static [DialogKind] = &[
        Self::NewDocument,
        Self::ImageSize,
        Self::CanvasSize,
        Self::Fill,
        Self::Stroke,
        Self::ExportAs,
        Self::BatchProcessor,
        Self::Trim,
        Self::FitImage,
        Self::RotateArbitrary,
        Self::Levels,
        Self::Curves,
        Self::BrightnessContrast,
        Self::Exposure,
        Self::Vibrance,
        Self::HueSaturation,
        Self::ColorBalance,
        Self::BlackWhite,
        Self::PhotoFilter,
        Self::ChannelMixer,
        Self::ColorLookup,
        Self::Posterize,
        Self::Threshold,
        Self::GradientMap,
        Self::GradientEditor,
        Self::SelectiveColor,
        Self::ShadowsHighlights,
        Self::GaussianBlur,
        Self::BoxBlur,
        Self::MotionBlur,
        Self::RadialBlur,
        Self::SurfaceBlur,
        Self::SmartBlur,
        Self::LensBlur,
        Self::FieldBlur,
        Self::IrisBlur,
        Self::TiltShiftBlur,
        Self::UnsharpMask,
        Self::SmartSharpen,
        Self::ReduceNoise,
        Self::AddNoise,
        Self::DustAndScratches,
        Self::Median,
        Self::HighPass,
        Self::Emboss,
        Self::FindEdges,
        Self::OilPaint,
        Self::Mosaic,
        Self::ColorHalftone,
        Self::Crystallize,
        Self::Pointillize,
        Self::Pinch,
        Self::PolarCoordinates,
        Self::Ripple,
        Self::Spherize,
        Self::Twirl,
        Self::Wave,
        Self::ZigZag,
        Self::Displace,
        Self::Liquify,
        Self::FeatherSelection,
        Self::SelectionModify,
        Self::ColorRange,
        Self::SelectAndMask,
        Self::LayerStyle,
        Self::GlobalLight,
        Self::ScaleEffects,
        Self::FadeLastOp,
        Self::FindReplaceText,
        Self::WarpText,
        Self::Glyphs,
        Self::MatchFont,
        Self::RenderFlame,
        Self::RenderTree,
        Self::RenderPictureFrame,
        Self::VanishingPoint,
        Self::RenderVideo,
        Self::NewGuideLayout,
        Self::SaveSelection,
        Self::LoadSelection,
        Self::Calculations,
        Self::Trap,
        Self::CameraRaw,
        Self::Settings,
        Self::SearchCommands,
        Self::AiStudio,
        Self::LocalApiServer,
        Self::FilterGallery,
        Self::ApplyImage,
        Self::ContentAwareFill,
        Self::RenameLayer,
        Self::HelpCenter,
        Self::WhatsNew,
        Self::WorkflowGuide,
        Self::WorkflowFlowchart,
        Self::ScriptActionStudio,
        Self::WelcomeTour,
        Self::ScriptConsole,
        Self::PluginManager,
        Self::KeyboardShortcuts,
        Self::About,
    ];
}

#[derive(Debug, Clone, PartialEq)]
pub enum ControlValue {
    Float(f64),
    Int(i64),
    Bool(bool),
    Choice(usize),
    Text(String),
    Rgb([u8; 3]),
}

#[derive(Debug, Clone)]
pub enum DialogControl {
    Slider {
        key: &'static str,
        label: &'static str,
        min: f64,
        max: f64,
        default: f64,
        unit: &'static str,
        decimals: u8,
    },
    IntField {
        key: &'static str,
        label: &'static str,
        min: i64,
        max: i64,
        default: i64,
        unit: &'static str,
    },
    Toggle {
        key: &'static str,
        label: &'static str,
        default: bool,
    },
    Dropdown {
        key: &'static str,
        label: &'static str,
        options: &'static [&'static str],
        default: usize,
    },
    TextField {
        key: &'static str,
        label: &'static str,
        default: &'static str,
    },
    ColorRgb {
        key: &'static str,
        label: &'static str,
        default: [u8; 3],
    },
    InteractiveCanvas {
        key: &'static str,
        kind: InteractiveCanvasKind,
        width: u32,
        height: u32,
    },
    InfoText {
        text: &'static str,
    },
    Separator,
}

/// Complete UI-agnostic description of a native movable dialog.
#[derive(Debug, Clone)]
pub struct DialogSpec {
    pub kind: DialogKind,
    pub title: &'static str,
    pub ok_label: &'static str,
    pub width: f32,
    pub previewable: bool,
    pub controls: Vec<DialogControl>,
}

/// Live mutable dialog session held inside `RussetSession`.
#[derive(Debug, Clone)]
pub struct ActiveDialogState {
    pub spec: DialogSpec,
    pub values: BTreeMap<String, ControlValue>,
    pub preview_enabled: bool,
    pub curves_studio: CurvesStudioState,
    pub levels_studio: LevelsStudioState,
    pub gradient_studio: GradientEditorState,
    pub color_range_studio: ColorRangeStudioState,
    pub anchor_grid_studio: AnchorGridStudioState,
    /// Per-range `[hue, sat, lightness]` for Hue/Saturation (0=Master, 1..6=R,Y,G,C,B,M).
    pub hue_sat_ranges: [[i32; 3]; 7],
    /// Per-tone `[cyan_red, magenta_green, yellow_blue]` for Color Balance (0=Shadows, 1=Midtones, 2=Highlights).
    pub color_bal_tones: [[i32; 3]; 3],
    /// Per-output-channel `[red, green, blue, constant]` for Channel Mixer (0=R, 1=G, 2=B).
    pub channel_mixer_rows: [[f64; 4]; 3],
    /// Selected Preferences / Settings category index (`0..SETTINGS_CATEGORIES.len()`).
    pub settings_category: usize,
    /// Original aspect ratio `(width, height)` captured when opening Image Size.
    pub orig_doc_dims: (u32, u32),
}

impl ActiveDialogState {
    pub fn open(kind: DialogKind) -> Self {
        let spec = build_dialog_spec(kind);
        let values = Self::default_values_for(&spec);
        Self {
            preview_enabled: spec.previewable,
            spec,
            values,
            curves_studio: CurvesStudioState::default(),
            levels_studio: LevelsStudioState::default(),
            gradient_studio: GradientEditorState::default(),
            color_range_studio: ColorRangeStudioState::default(),
            anchor_grid_studio: AnchorGridStudioState::default(),
            hue_sat_ranges: [[0; 3]; 7],
            color_bal_tones: [[0; 3]; 3],
            channel_mixer_rows: [
                [100.0, 0.0, 0.0, 0.0],
                [0.0, 100.0, 0.0, 0.0],
                [0.0, 0.0, 100.0, 0.0],
            ],
            settings_category: 0,
            orig_doc_dims: (1920, 1080),
        }
    }

    pub fn default_values_for(spec: &DialogSpec) -> BTreeMap<String, ControlValue> {
        let mut values = BTreeMap::new();
        for c in &spec.controls {
            match *c {
                DialogControl::Slider { key, default, .. } => {
                    values.insert(key.to_string(), ControlValue::Float(default));
                }
                DialogControl::IntField { key, default, .. } => {
                    values.insert(key.to_string(), ControlValue::Int(default));
                }
                DialogControl::Toggle { key, default, .. } => {
                    values.insert(key.to_string(), ControlValue::Bool(default));
                }
                DialogControl::Dropdown { key, default, .. } => {
                    values.insert(key.to_string(), ControlValue::Choice(default));
                }
                DialogControl::TextField { key, default, .. } => {
                    values.insert(key.to_string(), ControlValue::Text(default.to_string()));
                }
                DialogControl::ColorRgb { key, default, .. } => {
                    values.insert(key.to_string(), ControlValue::Rgb(default));
                }
                DialogControl::InteractiveCanvas { .. }
                | DialogControl::InfoText { .. }
                | DialogControl::Separator => {}
            }
        }
        values
    }

    pub fn reset_to_defaults(&mut self) {
        self.values = Self::default_values_for(&self.spec);
        self.curves_studio.reset_all();
        self.levels_studio = LevelsStudioState {
            histogram: self.levels_studio.histogram.clone(),
            ..Default::default()
        };
        self.anchor_grid_studio.anchor = 0;
        self.hue_sat_ranges = [[0; 3]; 7];
        self.color_bal_tones = [[0; 3]; 3];
        self.channel_mixer_rows = [
            [100.0, 0.0, 0.0, 0.0],
            [0.0, 100.0, 0.0, 0.0],
            [0.0, 0.0, 100.0, 0.0],
        ];
        if matches!(
            self.spec.kind,
            DialogKind::ImageSize | DialogKind::CanvasSize
        ) {
            self.values.insert(
                "width".into(),
                ControlValue::Int(self.orig_doc_dims.0 as i64),
            );
            self.values.insert(
                "height".into(),
                ControlValue::Int(self.orig_doc_dims.1 as i64),
            );
        }
    }

    pub fn init_histogram(&mut self, surface: &Surface) {
        let hist = Histogram256::from_surface(surface);
        self.curves_studio.histogram = hist.clone();
        self.levels_studio.histogram = hist;
    }

    pub fn render_interactive_canvas(
        &self,
        kind: InteractiveCanvasKind,
        w: u32,
        h: u32,
    ) -> Vec<u8> {
        match kind {
            InteractiveCanvasKind::CurvesGraph => self.curves_studio.render_rgba8(w, h),
            InteractiveCanvasKind::LevelsHistogram => self.levels_studio.render_rgba8(w, h),
            InteractiveCanvasKind::GradientBar => self.gradient_studio.render_rgba8(w, h),
            InteractiveCanvasKind::ColorRangeMatte => self.color_range_studio.render_rgba8(w, h),
            InteractiveCanvasKind::AnchorGrid3x3 => self.anchor_grid_studio.render_rgba8(w, h),
        }
    }

    pub fn float(&self, key: &str, fallback: f64) -> f64 {
        match self.values.get(key) {
            Some(ControlValue::Float(v)) => *v,
            Some(ControlValue::Int(v)) => *v as f64,
            _ => fallback,
        }
    }

    pub fn int(&self, key: &str, fallback: i64) -> i64 {
        match self.values.get(key) {
            Some(ControlValue::Int(v)) => *v,
            Some(ControlValue::Float(v)) => v.round() as i64,
            _ => fallback,
        }
    }

    pub fn bool(&self, key: &str, fallback: bool) -> bool {
        match self.values.get(key) {
            Some(ControlValue::Bool(v)) => *v,
            _ => fallback,
        }
    }

    pub fn choice(&self, key: &str, fallback: usize) -> usize {
        match self.values.get(key) {
            Some(ControlValue::Choice(v)) => *v,
            _ => fallback,
        }
    }

    pub fn text(&self, key: &str, fallback: &str) -> String {
        match self.values.get(key) {
            Some(ControlValue::Text(v)) => v.clone(),
            _ => fallback.to_string(),
        }
    }

    pub fn rgb(&self, key: &str, fallback: [u8; 3]) -> [u8; 3] {
        match self.values.get(key) {
            Some(ControlValue::Rgb(v)) => *v,
            _ => fallback,
        }
    }
}

fn slider(
    key: &'static str,
    label: &'static str,
    min: f64,
    max: f64,
    default: f64,
    unit: &'static str,
    decimals: u8,
) -> DialogControl {
    DialogControl::Slider {
        key,
        label,
        min,
        max,
        default,
        unit,
        decimals,
    }
}

fn int_field(
    key: &'static str,
    label: &'static str,
    min: i64,
    max: i64,
    default: i64,
    unit: &'static str,
) -> DialogControl {
    DialogControl::IntField {
        key,
        label,
        min,
        max,
        default,
        unit,
    }
}

fn toggle(key: &'static str, label: &'static str, default: bool) -> DialogControl {
    DialogControl::Toggle {
        key,
        label,
        default,
    }
}

fn dropdown(
    key: &'static str,
    label: &'static str,
    options: &'static [&'static str],
    default: usize,
) -> DialogControl {
    DialogControl::Dropdown {
        key,
        label,
        options,
        default,
    }
}

/// Builds the complete declarative `DialogSpec` for any of Russet's 80 dialogs.
pub fn build_dialog_spec(kind: DialogKind) -> DialogSpec {
    use DialogControl::{ColorRgb, InfoText, Separator, TextField};
    match kind {
        DialogKind::NewDocument => DialogSpec {
            kind,
            title: "New Document",
            ok_label: "Create",
            width: 440.0,
            previewable: false,
            controls: vec![
                TextField {
                    key: "name",
                    label: "Name",
                    default: "Untitled-1",
                },
                int_field("width", "Width", 1, 30000, 1920, "px"),
                int_field("height", "Height", 1, 30000, 1080, "px"),
                int_field("dpi", "Resolution", 1, 2400, 72, "ppi"),
                dropdown("depth", "Bit Depth", &["8-bit", "16-bit", "32-bit HDR"], 0),
                dropdown(
                    "background",
                    "Background Contents",
                    &[
                        "Transparent",
                        "White",
                        "Black",
                        "Background Color",
                        "Custom Color",
                    ],
                    0,
                ),
                ColorRgb {
                    key: "custom_bg",
                    label: "Custom Color",
                    default: [40, 40, 40],
                },
            ],
        },
        DialogKind::ImageSize => DialogSpec {
            kind,
            title: "Image Size",
            ok_label: "OK",
            width: 420.0,
            previewable: false,
            controls: vec![
                dropdown(
                    "fit_to",
                    "Fit To",
                    &[
                        "Original Size",
                        "1920 x 1080 px (HD)",
                        "3840 x 2160 px (4K UHD)",
                        "1024 x 1024 px (Square)",
                        "8 x 10 in @ 300 ppi",
                    ],
                    0,
                ),
                int_field("width", "Width", 1, 30000, 1920, "px"),
                int_field("height", "Height", 1, 30000, 1080, "px"),
                dropdown(
                    "units",
                    "Units",
                    &["Pixels", "Percent", "Inches", "Centimeters"],
                    0,
                ),
                int_field("resolution", "Resolution", 1, 2400, 72, "ppi"),
                toggle("constrain", "Constrain Proportions", true),
                toggle("do_resample", "Resample", true),
                dropdown(
                    "resample",
                    "Method",
                    &[
                        "Bicubic Automatic",
                        "Bicubic Smoother",
                        "Bicubic Sharper",
                        "Bilinear",
                        "Nearest Neighbor",
                    ],
                    0,
                ),
            ],
        },
        DialogKind::CanvasSize => DialogSpec {
            kind,
            title: "Canvas Size",
            ok_label: "OK",
            width: 410.0,
            previewable: false,
            controls: vec![
                int_field("width", "Width", 1, 30000, 1920, "px"),
                int_field("height", "Height", 1, 30000, 1080, "px"),
                dropdown(
                    "units",
                    "Units",
                    &["Pixels", "Percent", "Inches", "Centimeters"],
                    0,
                ),
                toggle("relative", "Relative", false),
                Separator,
                DialogControl::InteractiveCanvas {
                    key: "anchor_grid",
                    kind: InteractiveCanvasKind::AnchorGrid3x3,
                    width: 112,
                    height: 112,
                },
                dropdown(
                    "anchor",
                    "Anchor",
                    &[
                        "Center",
                        "Top Left",
                        "Top",
                        "Top Right",
                        "Left",
                        "Right",
                        "Bottom Left",
                        "Bottom",
                        "Bottom Right",
                    ],
                    0,
                ),
                dropdown(
                    "extension_color",
                    "Canvas Extension",
                    &[
                        "Transparent",
                        "Background",
                        "Foreground",
                        "White",
                        "Black",
                        "Gray",
                    ],
                    0,
                ),
            ],
        },
        DialogKind::Fill => DialogSpec {
            kind,
            title: "Fill",
            ok_label: "OK",
            width: 340.0,
            previewable: false,
            controls: vec![
                dropdown(
                    "contents",
                    "Contents",
                    &[
                        "Foreground Color",
                        "Background Color",
                        "50% Gray",
                        "White",
                        "Black",
                        "Content-Aware",
                    ],
                    0,
                ),
                slider("opacity", "Opacity", 1.0, 100.0, 100.0, "%", 0),
                toggle("preserve_alpha", "Preserve Transparency", false),
            ],
        },
        DialogKind::Stroke => DialogSpec {
            kind,
            title: "Stroke",
            ok_label: "OK",
            width: 340.0,
            previewable: false,
            controls: vec![
                int_field("width", "Width", 1, 250, 4, "px"),
                ColorRgb {
                    key: "color",
                    label: "Color",
                    default: [0, 0, 0],
                },
                dropdown("location", "Location", &["Inside", "Center", "Outside"], 1),
                slider("opacity", "Opacity", 1.0, 100.0, 100.0, "%", 0),
            ],
        },
        DialogKind::Levels => DialogSpec {
            kind,
            title: "Levels",
            ok_label: "OK",
            width: 420.0,
            previewable: true,
            controls: vec![
                dropdown("channel", "Channel", &["RGB", "Red", "Green", "Blue"], 0),
                DialogControl::InteractiveCanvas {
                    key: "levels_hist",
                    kind: InteractiveCanvasKind::LevelsHistogram,
                    width: 360,
                    height: 152,
                },
                toggle("auto_levels", "Auto Levels (0.1% Clip)", false),
                int_field("input_black", "Input Black", 0, 253, 0, ""),
                slider("gamma", "Midtones (Gamma)", 0.1, 9.99, 1.0, "", 2),
                int_field("input_white", "Input White", 2, 255, 255, ""),
                Separator,
                int_field("output_black", "Output Black", 0, 255, 0, ""),
                int_field("output_white", "Output White", 0, 255, 255, ""),
            ],
        },
        DialogKind::Curves => DialogSpec {
            kind,
            title: "Curves",
            ok_label: "OK",
            width: 420.0,
            previewable: true,
            controls: vec![
                dropdown("channel", "Channel", &["RGB", "Red", "Green", "Blue"], 0),
                DialogControl::InteractiveCanvas {
                    key: "curves_graph",
                    kind: InteractiveCanvasKind::CurvesGraph,
                    width: 360,
                    height: 214,
                },
                InfoText {
                    text: "Click curve to add points, drag to shape, right-click to remove.",
                },
                toggle("reset_curve", "Reset Channel Curve", false),
                int_field("shadow_out", "Shadows (64 ->)", 0, 255, 64, ""),
                int_field("mid_out", "Midtones (128 ->)", 0, 255, 128, ""),
                int_field("highlight_out", "Highlights (192 ->)", 0, 255, 192, ""),
            ],
        },
        DialogKind::BrightnessContrast => DialogSpec {
            kind,
            title: "Brightness/Contrast",
            ok_label: "OK",
            width: 390.0,
            previewable: true,
            controls: vec![
                slider("brightness", "Brightness", -150.0, 150.0, 0.0, "", 0),
                slider("contrast", "Contrast", -100.0, 100.0, 0.0, "", 0),
                toggle("legacy", "Use Legacy", false),
                toggle("auto_bc", "Auto Brightness/Contrast", false),
            ],
        },
        DialogKind::Exposure => DialogSpec {
            kind,
            title: "Exposure",
            ok_label: "OK",
            width: 390.0,
            previewable: true,
            controls: vec![
                slider("exposure", "Exposure", -20.0, 20.0, 0.0, "EV", 2),
                slider("offset", "Offset", -0.5, 0.5, 0.0, "", 3),
                slider("gamma", "Gamma Correction", 0.01, 9.99, 1.0, "", 2),
            ],
        },
        DialogKind::Vibrance => DialogSpec {
            kind,
            title: "Vibrance",
            ok_label: "OK",
            width: 390.0,
            previewable: true,
            controls: vec![
                slider("vibrance", "Vibrance", -100.0, 100.0, 0.0, "", 0),
                slider("saturation", "Saturation", -100.0, 100.0, 0.0, "", 0),
            ],
        },
        DialogKind::HueSaturation => DialogSpec {
            kind,
            title: "Hue/Saturation",
            ok_label: "OK",
            width: 400.0,
            previewable: true,
            controls: vec![
                dropdown(
                    "range",
                    "Color Range",
                    &[
                        "Master", "Reds", "Yellows", "Greens", "Cyans", "Blues", "Magentas",
                    ],
                    0,
                ),
                slider("hue", "Hue", -180.0, 180.0, 0.0, "°", 0),
                slider("saturation", "Saturation", -100.0, 100.0, 0.0, "", 0),
                slider("lightness", "Lightness", -100.0, 100.0, 0.0, "", 0),
                toggle("colorize", "Colorize", false),
            ],
        },
        DialogKind::ColorBalance => DialogSpec {
            kind,
            title: "Color Balance",
            ok_label: "OK",
            width: 400.0,
            previewable: true,
            controls: vec![
                dropdown("tone", "Tone", &["Shadows", "Midtones", "Highlights"], 1),
                slider("cyan_red", "Cyan / Red", -100.0, 100.0, 0.0, "", 0),
                slider(
                    "magenta_green",
                    "Magenta / Green",
                    -100.0,
                    100.0,
                    0.0,
                    "",
                    0,
                ),
                slider("yellow_blue", "Yellow / Blue", -100.0, 100.0, 0.0, "", 0),
                toggle("preserve_luminosity", "Preserve Luminosity", true),
            ],
        },
        DialogKind::BlackWhite => DialogSpec {
            kind,
            title: "Black & White",
            ok_label: "OK",
            width: 400.0,
            previewable: true,
            controls: vec![
                slider("red", "Reds", -200.0, 300.0, 40.0, "%", 0),
                slider("yellow", "Yellows", -200.0, 300.0, 60.0, "%", 0),
                slider("green", "Greens", -200.0, 300.0, 40.0, "%", 0),
                slider("cyan", "Cyans", -200.0, 300.0, 60.0, "%", 0),
                slider("blue", "Blues", -200.0, 300.0, 20.0, "%", 0),
                slider("magenta", "Magentas", -200.0, 300.0, 80.0, "%", 0),
                toggle("tint", "Tint", false),
                ColorRgb {
                    key: "tint_rgb",
                    label: "Tint Color",
                    default: [225, 204, 173],
                },
            ],
        },
        DialogKind::PhotoFilter => DialogSpec {
            kind,
            title: "Photo Filter",
            ok_label: "OK",
            width: 400.0,
            previewable: true,
            controls: vec![
                dropdown("preset", "Filter", PHOTO_FILTER_PRESET_NAMES, 0),
                ColorRgb {
                    key: "rgb",
                    label: "Color",
                    default: [236, 138, 0],
                },
                slider("density", "Density", 1.0, 100.0, 25.0, "%", 0),
                toggle("preserve_luminosity", "Preserve Luminosity", true),
            ],
        },
        DialogKind::ChannelMixer => DialogSpec {
            kind,
            title: "Channel Mixer",
            ok_label: "OK",
            width: 400.0,
            previewable: true,
            controls: vec![
                dropdown("output_channel", "Output Channel", &["Red", "Green", "Blue"], 0),
                slider("red", "Red", -200.0, 200.0, 100.0, "%", 0),
                slider("green", "Green", -200.0, 200.0, 0.0, "%", 0),
                slider("blue", "Blue", -200.0, 200.0, 0.0, "%", 0),
                slider("constant", "Constant", -200.0, 200.0, 0.0, "%", 0),
                toggle("monochrome", "Monochrome", false),
            ],
        },
        DialogKind::Posterize => DialogSpec {
            kind,
            title: "Posterize",
            ok_label: "OK",
            width: 340.0,
            previewable: true,
            controls: vec![int_field("levels", "Levels", 2, 255, 4, "")],
        },
        DialogKind::Threshold => DialogSpec {
            kind,
            title: "Threshold",
            ok_label: "OK",
            width: 340.0,
            previewable: true,
            controls: vec![int_field("level", "Threshold Level", 1, 255, 128, "")],
        },
        DialogKind::GradientMap => DialogSpec {
            kind,
            title: "Gradient Map",
            ok_label: "OK",
            width: 420.0,
            previewable: true,
            controls: vec![
                dropdown("preset", "Preset", GradientEditorState::PRESET_NAMES, 4),
                DialogControl::InteractiveCanvas {
                    key: "gradient_bar",
                    kind: InteractiveCanvasKind::GradientBar,
                    width: 360,
                    height: 92,
                },
                InfoText {
                    text: "Click below bar to add color stop, drag off to remove.",
                },
                ColorRgb {
                    key: "stop_rgb",
                    label: "Selected Stop Color",
                    default: [20, 40, 120],
                },
                toggle("reverse", "Reverse", false),
            ],
        },
        DialogKind::GradientEditor => DialogSpec {
            kind,
            title: "Gradient Editor",
            ok_label: "OK",
            width: 440.0,
            previewable: false,
            controls: vec![
                dropdown("preset", "Preset", GradientEditorState::PRESET_NAMES, 0),
                DialogControl::InteractiveCanvas {
                    key: "gradient_bar",
                    kind: InteractiveCanvasKind::GradientBar,
                    width: 380,
                    height: 98,
                },
                InfoText {
                    text: "Click top for opacity stops, bottom for color stops; drag off to delete.",
                },
                ColorRgb {
                    key: "stop_rgb",
                    label: "Selected Stop Color",
                    default: [20, 40, 120],
                },
                slider("stop_opacity", "Selected Opacity", 0.0, 100.0, 100.0, "%", 0),
                dropdown(
                    "method",
                    "Method",
                    &["Classic", "Perceptual", "Linear"],
                    0,
                ),
            ],
        },
        DialogKind::SelectiveColor => DialogSpec {
            kind,
            title: "Selective Color",
            ok_label: "OK",
            width: 380.0,
            previewable: true,
            controls: vec![
                dropdown(
                    "range",
                    "Colors",
                    &[
                        "Reds", "Yellows", "Greens", "Cyans", "Blues", "Magentas", "Whites",
                        "Neutrals", "Blacks",
                    ],
                    0,
                ),
                slider("cyan", "Cyan", -100.0, 100.0, 0.0, "%", 0),
                slider("magenta", "Magenta", -100.0, 100.0, 0.0, "%", 0),
                slider("yellow", "Yellow", -100.0, 100.0, 0.0, "%", 0),
                slider("black", "Black", -100.0, 100.0, 0.0, "%", 0),
                toggle("absolute", "Absolute", false),
            ],
        },
        DialogKind::GaussianBlur => DialogSpec {
            kind,
            title: "Gaussian Blur",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![slider("radius", "Radius", 0.1, 250.0, 4.0, "px", 1)],
        },
        DialogKind::BoxBlur => DialogSpec {
            kind,
            title: "Box Blur",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![int_field("radius", "Radius", 1, 200, 5, "px")],
        },
        DialogKind::MotionBlur => DialogSpec {
            kind,
            title: "Motion Blur",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![
                slider("angle", "Angle", -90.0, 90.0, 0.0, "°", 0),
                int_field("distance", "Distance", 1, 500, 15, "px"),
            ],
        },
        DialogKind::RadialBlur => DialogSpec {
            kind,
            title: "Radial Blur",
            ok_label: "OK",
            width: 390.0,
            previewable: true,
            controls: vec![
                int_field("amount", "Amount", 1, 100, 15, ""),
                dropdown("method", "Blur Method", &["Spin", "Zoom"], 1),
                dropdown("quality", "Quality", &["Draft", "Good", "Best"], 2),
                slider("center_x", "Blur Center X", 0.0, 100.0, 50.0, "%", 0),
                slider("center_y", "Blur Center Y", 0.0, 100.0, 50.0, "%", 0),
            ],
        },
        DialogKind::SurfaceBlur => DialogSpec {
            kind,
            title: "Surface Blur",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![
                int_field("radius", "Radius", 1, 100, 5, "px"),
                int_field("threshold", "Threshold", 2, 255, 15, "levels"),
            ],
        },
        DialogKind::SmartBlur => DialogSpec {
            kind,
            title: "Smart Blur",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![
                slider("radius", "Radius", 0.1, 100.0, 3.0, "px", 1),
                slider("threshold", "Threshold", 0.1, 100.0, 25.0, "", 1),
            ],
        },
        DialogKind::UnsharpMask => DialogSpec {
            kind,
            title: "Unsharp Mask",
            ok_label: "OK",
            width: 380.0,
            previewable: true,
            controls: vec![
                slider("amount", "Amount", 1.0, 500.0, 80.0, "%", 0),
                slider("radius", "Radius", 0.1, 250.0, 1.5, "px", 1),
                int_field("threshold", "Threshold", 0, 255, 0, "levels"),
            ],
        },
        DialogKind::ReduceNoise => DialogSpec {
            kind,
            title: "Reduce Noise",
            ok_label: "OK",
            width: 390.0,
            previewable: true,
            controls: vec![
                int_field("strength", "Strength", 0, 10, 6, ""),
                slider(
                    "preserve_details",
                    "Preserve Details",
                    0.0,
                    100.0,
                    25.0,
                    "%",
                    0,
                ),
                slider(
                    "reduce_color_noise",
                    "Reduce Color Noise",
                    0.0,
                    100.0,
                    40.0,
                    "%",
                    0,
                ),
                slider(
                    "sharpen_details",
                    "Sharpen Details",
                    0.0,
                    100.0,
                    20.0,
                    "%",
                    0,
                ),
                toggle("remove_jpeg", "Remove JPEG Artifact", false),
            ],
        },
        DialogKind::AddNoise => DialogSpec {
            kind,
            title: "Add Noise",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![
                slider("amount", "Amount", 0.1, 400.0, 12.0, "%", 1),
                dropdown("distribution", "Distribution", &["Uniform", "Gaussian"], 1),
                toggle("monochromatic", "Monochromatic", false),
            ],
        },
        DialogKind::DustAndScratches => DialogSpec {
            kind,
            title: "Dust & Scratches",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![
                int_field("radius", "Radius", 1, 100, 3, "px"),
                int_field("threshold", "Threshold", 0, 255, 0, "levels"),
            ],
        },
        DialogKind::Median => DialogSpec {
            kind,
            title: "Median",
            ok_label: "OK",
            width: 340.0,
            previewable: true,
            controls: vec![int_field("radius", "Radius", 1, 100, 3, "px")],
        },
        DialogKind::HighPass => DialogSpec {
            kind,
            title: "High Pass",
            ok_label: "OK",
            width: 340.0,
            previewable: true,
            controls: vec![slider("radius", "Radius", 0.1, 250.0, 10.0, "px", 1)],
        },
        DialogKind::Emboss => DialogSpec {
            kind,
            title: "Emboss",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![
                slider("angle", "Angle", -180.0, 180.0, 135.0, "°", 0),
                int_field("height", "Height", 1, 100, 3, "px"),
                slider("amount", "Amount", 1.0, 500.0, 100.0, "%", 0),
            ],
        },
        DialogKind::FindEdges => DialogSpec {
            kind,
            title: "Find Edges",
            ok_label: "OK",
            width: 320.0,
            previewable: true,
            controls: vec![InfoText {
                text: "Highlights areas of high contrast (PS 27.2.0 Sobel calibrated).",
            }],
        },
        DialogKind::OilPaint => DialogSpec {
            kind,
            title: "Oil Paint",
            ok_label: "OK",
            width: 380.0,
            previewable: true,
            controls: vec![
                slider("stylization", "Stylization", 0.1, 10.0, 4.0, "", 1),
                slider("cleanliness", "Cleanliness", 0.0, 10.0, 4.0, "", 1),
                slider("scale", "Scale", 0.1, 10.0, 1.0, "", 1),
                slider("bristle", "Bristle Detail", 0.0, 10.0, 5.0, "", 1),
                toggle("lighting", "Lighting", true),
                slider("angle", "Angle", -180.0, 180.0, -60.0, "°", 0),
                slider("shine", "Shine", 0.0, 10.0, 2.0, "", 1),
            ],
        },
        DialogKind::Mosaic => DialogSpec {
            kind,
            title: "Mosaic",
            ok_label: "OK",
            width: 340.0,
            previewable: true,
            controls: vec![int_field("cell_size", "Cell Size", 2, 200, 16, "sq")],
        },
        DialogKind::Pinch => DialogSpec {
            kind,
            title: "Pinch",
            ok_label: "OK",
            width: 340.0,
            previewable: true,
            controls: vec![slider("amount", "Amount", -100.0, 100.0, 50.0, "%", 0)],
        },
        DialogKind::PolarCoordinates => DialogSpec {
            kind,
            title: "Polar Coordinates",
            ok_label: "OK",
            width: 340.0,
            previewable: true,
            controls: vec![dropdown(
                "mode",
                "Options",
                &["Rectangular to Polar", "Polar to Rectangular"],
                0,
            )],
        },
        DialogKind::Ripple => DialogSpec {
            kind,
            title: "Ripple",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![
                slider("amount", "Amount", -999.0, 999.0, 100.0, "%", 0),
                dropdown("size", "Size", &["Small", "Medium", "Large"], 1),
            ],
        },
        DialogKind::Spherize => DialogSpec {
            kind,
            title: "Spherize",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![
                slider("amount", "Amount", -100.0, 100.0, 50.0, "%", 0),
                dropdown(
                    "mode",
                    "Mode",
                    &["Normal", "Horizontal Only", "Vertical Only"],
                    0,
                ),
            ],
        },
        DialogKind::Twirl => DialogSpec {
            kind,
            title: "Twirl",
            ok_label: "OK",
            width: 340.0,
            previewable: true,
            controls: vec![slider("angle", "Angle", -999.0, 999.0, 50.0, "°", 0)],
        },
        DialogKind::ZigZag => DialogSpec {
            kind,
            title: "ZigZag",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![
                slider("amount", "Amount", -100.0, 100.0, 30.0, "%", 0),
                int_field("ridges", "Ridges", 1, 20, 5, ""),
                dropdown(
                    "style",
                    "Style",
                    &["Around Center", "Out From Center", "Pond Ripples"],
                    2,
                ),
            ],
        },
        DialogKind::FeatherSelection => DialogSpec {
            kind,
            title: "Feather Selection",
            ok_label: "OK",
            width: 340.0,
            previewable: false,
            controls: vec![slider("radius", "Feather Radius", 0.2, 250.0, 5.0, "px", 1)],
        },
        DialogKind::SelectionModify => DialogSpec {
            kind,
            title: "Modify Selection",
            ok_label: "OK",
            width: 360.0,
            previewable: false,
            controls: vec![
                dropdown(
                    "op",
                    "Operation",
                    &["Expand", "Contract", "Border", "Smooth"],
                    0,
                ),
                int_field("radius", "Pixels", 1, 200, 8, "px"),
            ],
        },
        DialogKind::RotateArbitrary => DialogSpec {
            kind,
            title: "Rotate Canvas",
            ok_label: "OK",
            width: 340.0,
            previewable: false,
            controls: vec![
                slider("angle", "Angle", 0.0, 360.0, 15.0, "°", 1),
                dropdown(
                    "dir",
                    "Direction",
                    &["Clockwise (CW)", "Counter-Clockwise (CCW)"],
                    0,
                ),
            ],
        },
        DialogKind::FitImage => DialogSpec {
            kind,
            title: "Fit Image",
            ok_label: "OK",
            width: 340.0,
            previewable: false,
            controls: vec![
                int_field("width", "Constrain Within Width", 1, 30000, 1920, "px"),
                int_field("height", "Constrain Within Height", 1, 30000, 1080, "px"),
            ],
        },
        DialogKind::GlobalLight => DialogSpec {
            kind,
            title: "Global Light",
            ok_label: "OK",
            width: 340.0,
            previewable: false,
            controls: vec![
                slider("angle", "Angle", -180.0, 180.0, 120.0, "°", 0),
                slider("altitude", "Altitude", 0.0, 90.0, 30.0, "°", 0),
            ],
        },
        DialogKind::Settings => DialogSpec {
            kind,
            title: "Settings",
            ok_label: "OK",
            width: 560.0,
            previewable: false,
            controls: settings_controls_for_category(0),
        },
        DialogKind::ExportAs => DialogSpec {
            kind,
            title: "Export As",
            ok_label: "Export…",
            width: 420.0,
            previewable: false,
            controls: vec![
                dropdown(
                    "format",
                    "Format",
                    &[
                        "PNG",
                        "JPEG",
                        "WebP",
                        "TIFF",
                        "PSD",
                        "PDF/X-1a (CMYK Press)",
                        "PDF/X-4 (Press)",
                        "Linear DNG (16-bit)",
                    ],
                    0,
                ),
                slider("quality", "Quality", 1.0, 100.0, 92.0, "%", 0),
                slider("scale", "Scale", 10.0, 400.0, 100.0, "%", 0),
                toggle("convert_srgb", "Convert to sRGB", true),
            ],
        },
        DialogKind::About => DialogSpec {
            kind,
            title: "About Russet",
            ok_label: "OK",
            width: 580.0,
            previewable: false,
            controls: vec![
                InfoText {
                    text: "Russet — Photato on Rust (Native OS UI + Universal GPU Compute)",
                },
                InfoText {
                    text: "Zero Electron · Zero WebView · Native AppKit / Win32 Direct2D / GTK4",
                },
                InfoText {
                    text: "© 2026 FI Forensic Intelligence, Ltd. · MIT OR Apache-2.0",
                },
            ],
        },
        DialogKind::HelpCenter => DialogSpec {
            kind,
            title: "Russet v1.0.0 Help Center (Offline)",
            ok_label: "Close",
            width: 560.0,
            previewable: false,
            controls: vec![
                DialogControl::TextField {
                    key: "search",
                    label: "Search Help",
                    default: "",
                },
                DialogControl::Dropdown {
                    key: "topic",
                    label: "Help Topic",
                    options: &[
                        "Edit your first image",
                        "Drag & Drop 50+ Formats onto Desktop or Dock Icon",
                        "Native OS Workspace, 60fps Tab Tear-Off & Dual Menu Bars",
                        "Adobe Photoshop 27.2 Modifier Keys, Cursors & Marching Ants",
                        "Layers, 27 Blend Modes, Alpha-Aware Layer Styles & Cross-Doc Drag",
                        "Selections, Quick Mask, Remove Background & Select and Mask",
                        "Photoshop ExtendScript (.jsx + ScriptUI), UXP & .8bf Plugins",
                        "Adobe Photoshop .atn v16 Actions, Export & /v1 + /v2 HTTP APIs",
                        "Adobe Color Books (.acb), 3D LUTs (.cube/.3dl), ACR PV5 & EDR HDR",
                        "Calibrated Reduce Noise, Perona-Malik Smart Blur & Noise Gradients",
                        "Apple Silicon Native Metal, Heterogeneous GPU/NEON UMA & Cross-Platform wgpu",
                        "13-Format Save As, Sticky Export As, Camera RAW & 7/7 PS Round-Trip",
                        "3-Second Instant-Dismiss Splash, Movable About Card & Diagnostics",
                    ],
                    default: 0,
                },
                DialogControl::Separator,
                DialogControl::InfoText {
                    text: "Drop any of 50+ formats (PSD, PSB, RAW, .photato, .russet, .jsx, .atn, .8bf, .aco, .acb, .abr, .grd, .pat, .cube, .3dl, .icc) onto the Russet icon.",
                },
                DialogControl::InfoText {
                    text: "Apple Silicon Native Metal + Heterogeneous GPU/NEON UMA: 18.46 s (11.85x faster than PS 27.2.0 at 64.01 dB PSNR) + 420/420 live PS oracles.",
                },
                DialogControl::InfoText {
                    text: "All 718 Photoshop 27.2.0 local commands, 65 tools, 7/7 live PSD/PSB round-trip, .atn v16 export, .jsx + ScriptUI, UXP, and Rosetta 2 .8bf built in.",
                },
            ],
        },
        DialogKind::WorkflowGuide => DialogSpec {
            kind,
            title: "Workflow Guide (Interactive Lessons)",
            ok_label: "Done",
            width: 540.0,
            previewable: false,
            controls: vec![
                DialogControl::Dropdown {
                    key: "lesson",
                    label: "Guided Lesson",
                    options: &[
                        "1. Non-Destructive Retouch & Color Grade",
                        "2. Precision Selection & Marching Ants",
                        "3. Multi-Document Floating Workspace & Cross-Doc Comp",
                        "4. Photoshop .atn v16 Actions & Batch Processing",
                        "5. ExtendScript (.jsx + ScriptUI), UXP & .8bf Plugins",
                        "6. Drag & Drop 50+ Formats onto the App Icon",
                        "7. 3D Color LUTs (.cube / .3dl) & .acb Color Books",
                        "8. Hybrid AI Remove Background & Transparent Layer Styles",
                    ],
                    default: 0,
                },
                DialogControl::Separator,
                DialogControl::InfoText {
                    text: "Step 1: Duplicate base layer (Cmd/Ctrl+J) or drop any image, .jsx script, .atn action, or .cube LUT right onto Russet.",
                },
                DialogControl::InfoText {
                    text: "Step 2: Apply calibrated Reduce Noise, Levels/Curves, Hybrid BiRefNet Remove Background, or Layer Styles with live Preview.",
                },
                DialogControl::InfoText {
                    text: "Step 3: Press \\ for Quick Compare or Save As from 13 formats (.photato, .russet, .psd, .psb, PNG, JPEG, TIFF, WebP, EXR).",
                },
            ],
        },
        DialogKind::WorkflowFlowchart => DialogSpec {
            kind,
            title: "Workflow Flowchart Builder",
            ok_label: "Run Flow",
            width: 1040.0,
            previewable: false,
            controls: vec![
                DialogControl::InfoText {
                    text: "Build visual actions with connected nodes, live Variables, and Top-3 Smart Path Suggestions.",
                },
                DialogControl::Toggle {
                    key: "smart_suggestions",
                    label: "Top-3 Smart Path Suggestions",
                    default: true,
                },
            ],
        },
        DialogKind::ScriptActionStudio => DialogSpec {
            kind,
            title: "Script & Action Runner Studio",
            ok_label: "Run with GUI Settings",
            width: 1080.0,
            previewable: false,
            controls: vec![DialogControl::InfoText {
                text: "Run Photoshop Actions (.atn), ExtendScript (.jsx), Axon (.axon), and Flowchart (.flow.json) scripts with an interactive parameter GUI.",
            }],
        },
        DialogKind::WhatsNew => DialogSpec {
            kind,
            title: "What's New in Russet",
            ok_label: "Continue",
            width: 600.0,
            previewable: false,
            controls: vec![
                DialogControl::InfoText {
                    text: "LATEST BUILD: Russet v1.3.0 (Build 1112)",
                },
                DialogControl::InfoText {
                    text: "• Interactive Script & Action Runner Studio GUI (File > Scripts > Script & Action Studio…): Run Photoshop Actions (.atn), ExtendScript (.jsx), Axon (.axon), and Flowchart (.flow.json) scripts with live auto-generated parameter sliders, toggles, palette pickers, and live Preview.",
                },
                DialogControl::InfoText {
                    text: "• Auto-Parameter GUI Engine: Scans // @param directives, top-level JS variables, Axon op parameters, and Flowchart Variables, syncing edits bidirectionally with source code and disk Open/Save.",
                },
                DialogControl::InfoText {
                    text: "• 100% Per-Commit Parity with Photato v1.3.0 across Script & Action Studio GUI, Axon VM, AI Flowchart Builder, and Developer ID signing.",
                },
                DialogControl::Separator,
                DialogControl::InfoText {
                    text: "PREVIOUS BUILD: Russet v1.2.0 (Build 1111)",
                },
                DialogControl::InfoText {
                    text: "• Axon Compiled Algorithmic Workflow Steps (live Preview, zero stored prompts, 0 AI calls on run, multi-Axon workflows) verified on Starry Night (Van Gogh & Van Gogh on LSD).",
                },
                DialogControl::InfoText {
                    text: "• Optional AI Workflow Builder (Real-Time Typing + Lazy Voice Mic) + Visual Workflow Flowchart Builder.",
                },
                DialogControl::Toggle {
                    key: "dont_show_again",
                    label: "Don't show this again",
                    default: false,
                },
            ],
        },
        DialogKind::WelcomeTour => DialogSpec {
            kind,
            title: "Welcome to Russet v1.0.0 - Onboarding Tour",
            ok_label: "Start Editing",
            width: 540.0,
            previewable: false,
            controls: vec![
                DialogControl::Dropdown {
                    key: "route",
                    label: "Choose Path",
                    options: &[
                        "Coming from Adobe Photoshop 27.2",
                        "New to Image Editing (Guided Tour)",
                    ],
                    default: 0,
                },
                DialogControl::Separator,
                DialogControl::InfoText {
                    text: "Native OS UI: macOS AppKit + Native Metal, Windows Win32 + DX12, Linux GTK4 + Vulkan (zero Electron, zero WebView).",
                },
                DialogControl::InfoText {
                    text: "60fps tab tear-off, cross-doc Move compositing, 3-second instant-dismiss splash, and drag-and-drop for 50+ formats onto the app icon.",
                },
                DialogControl::InfoText {
                    text: "Press Cmd/Ctrl+N for New Document, Cmd/Ctrl+O to open any format, or drag PSD/PSB/RAW/.jsx/.atn/.cube/.acb files directly onto Russet.",
                },
            ],
        },
        DialogKind::ScriptConsole => DialogSpec {
            kind,
            title: "Photoshop ExtendScript (.jsx) / UXP Console",
            ok_label: "Run Script",
            width: 540.0,
            previewable: false,
            controls: vec![
                DialogControl::InfoText {
                    text: "Run Photoshop ExtendScript (.jsx) or UXP batchPlay directly against the active document.",
                },
                DialogControl::Dropdown {
                    key: "preset",
                    label: "Sample Script",
                    options: &[
                        "Custom (use script field below)",
                        "Duplicate + Screen Glow (Gaussian Blur 4px)",
                        "ScriptListener ActionDescriptor Gaussian Blur",
                        "UXP batchPlay Invert + Desaturate",
                        "Print Document & Layer Info ($.writeln)",
                    ],
                    default: 0,
                },
                DialogControl::TextField {
                    key: "source",
                    label: "Script",
                    default: "var l = app.activeDocument.activeLayer; l.applyGaussianBlur(3.0); $.writeln('Blurred ' + l.name);",
                },
                DialogControl::InfoText {
                    text: "Tip: Use File > Scripts > Browse... to run multi-line .jsx files from disk.",
                },
            ],
        },
        DialogKind::PluginManager => DialogSpec {
            kind,
            title: "Photoshop Plugins (.8bf & UXP Manager)",
            ok_label: "Run / Browse",
            width: 520.0,
            previewable: false,
            controls: vec![
                DialogControl::InfoText {
                    text: "Supports native-architecture Adobe .8bf / .plugin Filter SDK filters and UXP manifest.json plugins.",
                },
                DialogControl::Dropdown {
                    key: "action",
                    label: "Action",
                    options: &[
                        "Run Plugin Path Below (.8bf / UXP folder / .jsx)",
                        "Rescan Standard Plugin Folders",
                    ],
                    default: 0,
                },
                DialogControl::TextField {
                    key: "plugin_path",
                    label: "Plugin Path",
                    default: "",
                },
                DialogControl::InfoText {
                    text: "Standard folders: ~/Library/Application Support/Russet/Plugins, ~/Library/Application Support/Photato/Plugins, ~/.russet/plugins, %APPDATA%/Russet/Plugins.",
                },
            ],
        },
        DialogKind::KeyboardShortcuts => DialogSpec {
            kind,
            title: "Keyboard Shortcuts & Adobe Modifiers",
            ok_label: "Close",
            width: 500.0,
            previewable: false,
            controls: vec![
                DialogControl::InfoText {
                    text: "Tools: V Move | M Marquee | L Lasso | W Wand | C Crop | I Eyedropper | J Heal | B Brush | S Clone | E Eraser | G Gradient | P Pen | T Type | U Shape | H Hand | R Rotate | Z Zoom",
                },
                DialogControl::InfoText {
                    text: "Modifiers: Space Pan | Space+Cmd/Ctrl Scrubby Zoom | Opt/Alt Temp Eyedropper / Subtract / Center | Shift Add / 1:1 / 45 deg",
                },
                DialogControl::InfoText {
                    text: "Brush & Fill: [ / ] Size | Shift+[ / ] Hardness | Opt+Del Fill FG | Cmd+Del Fill BG | X Swap | D Reset | Q Quick Mask | F Screen Mode | Tab Panels",
                },
                DialogControl::InfoText {
                    text: "Documents: Cmd+N New | Cmd+O Open | Cmd+W Close | Cmd+S Save | Cmd+Z Undo | Cmd+J Dup Layer | Cmd+T Free Transform | Cmd+0 Fit | Cmd+1 100%",
                },
            ],
        },
        DialogKind::RenameLayer => DialogSpec {
            kind,
            title: "Rename Layer",
            ok_label: "Rename",
            width: 340.0,
            previewable: false,
            controls: vec![DialogControl::TextField {
                key: "name",
                label: "Layer Name",
                default: "Layer",
            }],
        },
        DialogKind::FilterGallery => DialogSpec {
            kind,
            title: "Filter Gallery (47 Photoshop Filters)",
            ok_label: "Apply",
            width: 420.0,
            previewable: true,
            controls: vec![
                DialogControl::Dropdown {
                    key: "filter",
                    label: "Filter",
                    options: &[
                        "Poster Edges",
                        "Cutout",
                        "Dry Brush",
                        "Film Grain",
                        "Fresco",
                        "Neon Glow",
                        "Paint Daubs",
                        "Plastic Wrap",
                        "Watercolor",
                        "Accented Edges",
                        "Crosshatch",
                        "Dark Strokes",
                        "Ink Outlines",
                        "Diffuse Glow",
                        "Glass",
                        "Ocean Ripple",
                        "Bas Relief",
                        "Chalk & Charcoal",
                        "Chrome",
                        "Halftone Pattern",
                        "Photocopy",
                        "Plaster",
                        "Stamp",
                        "Glowing Edges",
                        "Craquelure",
                        "Grain",
                        "Mosaic Tiles",
                        "Patchwork",
                        "Stained Glass",
                        "Texturizer",
                    ],
                    default: 0,
                },
                slider("size", "Size / Intensity", 1.0, 20.0, 4.0, "", 0),
                slider("detail", "Detail / Contrast", 0.0, 50.0, 10.0, "", 0),
            ],
        },
        DialogKind::ShadowsHighlights => DialogSpec {
            kind,
            title: "Shadows/Highlights",
            ok_label: "OK",
            width: 420.0,
            previewable: true,
            controls: vec![
                InfoText {
                    text: "Shadows",
                },
                slider("shadow_amount", "Amount", 0.0, 100.0, 35.0, "%", 0),
                slider("shadow_tone", "Tone", 0.0, 100.0, 50.0, "%", 0),
                slider("shadow_radius", "Radius", 1.0, 2500.0, 30.0, "px", 0),
                Separator,
                InfoText {
                    text: "Highlights",
                },
                slider("highlight_amount", "Amount", 0.0, 100.0, 0.0, "%", 0),
                slider("highlight_tone", "Tone", 0.0, 100.0, 50.0, "%", 0),
                slider("highlight_radius", "Radius", 1.0, 2500.0, 30.0, "px", 0),
                Separator,
                InfoText {
                    text: "Adjustments",
                },
                slider("color_correction", "Color", -100.0, 100.0, 20.0, "", 0),
                slider("midtone_contrast", "Midtone", -100.0, 100.0, 0.0, "", 0),
            ],
        },
        DialogKind::LensBlur => DialogSpec {
            kind,
            title: "Lens Blur",
            ok_label: "OK",
            width: 420.0,
            previewable: true,
            controls: vec![
                dropdown(
                    "depth_source",
                    "Depth Map Source",
                    &["None", "Layer Mask", "Transparency"],
                    0,
                ),
                slider("focal_distance", "Blur Focal Distance", 0.0, 255.0, 0.0, "", 0),
                toggle("invert_depth", "Invert Depth Map", false),
                Separator,
                dropdown(
                    "iris_shape",
                    "Iris Shape",
                    &[
                        "Triangle (3)",
                        "Square (4)",
                        "Pentagon (5)",
                        "Hexagon (6)",
                        "Heptagon (7)",
                        "Octagon (8)",
                    ],
                    3,
                ),
                slider("radius", "Radius", 0.0, 100.0, 12.0, "px", 0),
                slider("blade_curvature", "Blade Curvature", 0.0, 100.0, 0.0, "", 0),
                slider("rotation", "Rotation", 0.0, 360.0, 0.0, "°", 0),
                Separator,
                slider("specular_brightness", "Specular Brightness", 0.0, 100.0, 0.0, "", 0),
                slider("specular_threshold", "Threshold", 0.0, 255.0, 255.0, "", 0),
                slider("noise_amount", "Noise Amount", 0.0, 100.0, 0.0, "%", 0),
                toggle("monochromatic", "Monochromatic", true),
            ],
        },
        DialogKind::SmartSharpen => DialogSpec {
            kind,
            title: "Smart Sharpen",
            ok_label: "OK",
            width: 410.0,
            previewable: true,
            controls: vec![
                slider("amount", "Amount", 1.0, 500.0, 100.0, "%", 0),
                slider("radius", "Radius", 0.1, 64.0, 1.5, "px", 1),
                slider("reduce_noise", "Reduce Noise", 0.0, 100.0, 10.0, "%", 0),
                dropdown(
                    "remove",
                    "Remove",
                    &["Lens Blur", "Gaussian Blur", "Motion Blur"],
                    0,
                ),
                Separator,
                slider("shadow_fade", "Fade Shadows", 0.0, 100.0, 0.0, "%", 0),
                slider("highlight_fade", "Fade Highlights", 0.0, 100.0, 0.0, "%", 0),
            ],
        },
        DialogKind::LayerStyle => DialogSpec {
            kind,
            title: "Layer Style",
            ok_label: "OK",
            width: 490.0,
            previewable: true,
            controls: vec![
                toggle("enable_effects", "Enable Layer Effects (fx)", true),
                // 1. Drop Shadow (top of dialog so Angle, Distance, Size, Spread, Opacity, Color are immediately accessible)
                toggle("drop_shadow", "Drop Shadow", false),
                slider("ds_angle", "Shadow Angle", -180.0, 180.0, 120.0, "°", 0),
                slider("ds_distance", "Shadow Distance", 0.0, 120.0, 8.0, "px", 0),
                slider("ds_spread", "Shadow Spread", 0.0, 100.0, 0.0, "%", 0),
                slider("ds_size", "Shadow Size", 0.0, 120.0, 10.0, "px", 0),
                slider("ds_opacity", "Shadow Opacity", 0.0, 100.0, 75.0, "%", 0),
                ColorRgb {
                    key: "ds_color",
                    label: "Shadow Color",
                    default: [0, 0, 0],
                },
                Separator,
                // 2. Stroke
                toggle("stroke", "Stroke", false),
                int_field("stroke_size", "Stroke Size", 1, 250, 4, "px"),
                dropdown("stroke_pos", "Stroke Position", &["Outside", "Inside", "Center"], 0),
                slider("stroke_opacity", "Stroke Opacity", 0.0, 100.0, 100.0, "%", 0),
                ColorRgb {
                    key: "stroke_color",
                    label: "Stroke Color",
                    default: [255, 255, 255],
                },
                Separator,
                // 3. Outer Glow
                toggle("outer_glow", "Outer Glow", false),
                slider("og_size", "Outer Glow Size", 0.0, 120.0, 12.0, "px", 0),
                slider("og_spread", "Outer Glow Spread", 0.0, 100.0, 0.0, "%", 0),
                slider("og_opacity", "Outer Glow Opacity", 0.0, 100.0, 75.0, "%", 0),
                ColorRgb {
                    key: "og_color",
                    label: "Outer Glow Color",
                    default: [255, 232, 140],
                },
                Separator,
                // 4. Inner Shadow
                toggle("inner_shadow", "Inner Shadow", false),
                slider("is_distance", "Inner Shadow Distance", 0.0, 120.0, 5.0, "px", 0),
                slider("is_choke", "Inner Shadow Choke", 0.0, 100.0, 0.0, "%", 0),
                slider("is_size", "Inner Shadow Size", 0.0, 120.0, 5.0, "px", 0),
                slider("is_opacity", "Inner Shadow Opacity", 0.0, 100.0, 75.0, "%", 0),
                ColorRgb {
                    key: "is_color",
                    label: "Inner Shadow Color",
                    default: [0, 0, 0],
                },
                Separator,
                // 5. Inner Glow
                toggle("inner_glow", "Inner Glow", false),
                dropdown("ig_source", "Inner Glow Source", &["Edge", "Center"], 0),
                slider("ig_size", "Inner Glow Size", 0.0, 120.0, 8.0, "px", 0),
                slider("ig_choke", "Inner Glow Choke", 0.0, 100.0, 0.0, "%", 0),
                slider("ig_opacity", "Inner Glow Opacity", 0.0, 100.0, 75.0, "%", 0),
                ColorRgb {
                    key: "ig_color",
                    label: "Inner Glow Color",
                    default: [255, 255, 190],
                },
                Separator,
                // 6. Bevel & Emboss
                toggle("bevel_emboss", "Bevel & Emboss", false),
                dropdown(
                    "bevel_style",
                    "Bevel Style",
                    &["Outer Bevel", "Inner Bevel", "Emboss", "Pillow Emboss"],
                    1,
                ),
                dropdown(
                    "bevel_tech",
                    "Bevel Technique",
                    &["Smooth", "Chisel Hard", "Chisel Soft"],
                    0,
                ),
                slider("bevel_depth", "Bevel Depth", 1.0, 1000.0, 100.0, "%", 0),
                slider("bevel_size", "Bevel Size", 0.0, 120.0, 6.0, "px", 0),
                slider("bevel_soften", "Bevel Soften", 0.0, 32.0, 0.0, "px", 0),
                Separator,
                // 7. Color Overlay
                toggle("color_overlay", "Color Overlay", false),
                ColorRgb {
                    key: "co_color",
                    label: "Overlay Color",
                    default: [232, 106, 44],
                },
                slider("co_opacity", "Overlay Opacity", 0.0, 100.0, 50.0, "%", 0),
                Separator,
                // 8. Gradient Overlay
                toggle("gradient_overlay", "Gradient Overlay", false),
                dropdown(
                    "go_style",
                    "Gradient Style",
                    &["Linear", "Radial", "Angle", "Reflected", "Diamond"],
                    0,
                ),
                slider("go_angle", "Gradient Angle", -180.0, 180.0, 90.0, "°", 0),
                slider("go_scale", "Gradient Scale", 10.0, 150.0, 100.0, "%", 0),
                slider("go_opacity", "Gradient Opacity", 0.0, 100.0, 100.0, "%", 0),
                toggle("go_reverse", "Gradient Reverse", false),
                ColorRgb {
                    key: "go_start",
                    label: "Gradient Start Color",
                    default: [0, 0, 0],
                },
                ColorRgb {
                    key: "go_end",
                    label: "Gradient End Color",
                    default: [255, 255, 255],
                },
                Separator,
                // 9. Satin
                toggle("satin", "Satin", false),
                slider("satin_angle", "Satin Angle", -180.0, 180.0, 19.0, "°", 0),
                slider("satin_distance", "Satin Distance", 0.0, 120.0, 11.0, "px", 0),
                slider("satin_size", "Satin Size", 0.0, 120.0, 14.0, "px", 0),
                slider("satin_opacity", "Satin Opacity", 0.0, 100.0, 50.0, "%", 0),
                toggle("satin_invert", "Satin Invert", true),
                ColorRgb {
                    key: "satin_color",
                    label: "Satin Color",
                    default: [0, 0, 0],
                },
                Separator,
                // 10. Pattern Overlay
                toggle("pattern_overlay", "Pattern Overlay", false),
                slider("po_scale", "Pattern Scale", 10.0, 400.0, 100.0, "%", 0),
                slider("po_opacity", "Pattern Opacity", 0.0, 100.0, 100.0, "%", 0),
                Separator,
                // Blending Options (Advanced)
                dropdown(
                    "blend_mode",
                    "Blend Mode",
                    &[
                        "Normal",
                        "Dissolve",
                        "Darken",
                        "Multiply",
                        "Color Burn",
                        "Linear Burn",
                        "Darker Color",
                        "Lighten",
                        "Screen",
                        "Color Dodge",
                        "Linear Dodge (Add)",
                        "Lighter Color",
                        "Overlay",
                        "Soft Light",
                        "Hard Light",
                        "Vivid Light",
                        "Linear Light",
                        "Pin Light",
                        "Hard Mix",
                        "Difference",
                        "Exclusion",
                        "Subtract",
                        "Divide",
                        "Hue",
                        "Saturation",
                        "Color",
                        "Luminosity",
                    ],
                    0,
                ),
                slider("opacity", "Opacity", 0.0, 100.0, 100.0, "%", 0),
                slider("fill_opacity", "Fill Opacity", 0.0, 100.0, 100.0, "%", 0),
                dropdown("knockout", "Knockout", &["None", "Shallow", "Deep"], 0),
                toggle("blend_interior", "Blend Interior Effects as Group", false),
                toggle("blend_clipped", "Blend Clipped Layers as Group", true),
                toggle("ch_r", "Channel R", true),
                toggle("ch_g", "Channel G", true),
                toggle("ch_b", "Channel B", true),
                slider("global_light_angle", "Global Light Angle", -180.0, 180.0, 120.0, "°", 0),
                slider("global_light_alt", "Global Light Altitude", 0.0, 90.0, 30.0, "°", 0),
                slider("bif_this_black", "This Layer Black", 0.0, 255.0, 0.0, "", 0),
                slider("bif_this_white", "This Layer White", 0.0, 255.0, 255.0, "", 0),
                slider("bif_under_black", "Underlying Black", 0.0, 255.0, 0.0, "", 0),
                slider("bif_under_white", "Underlying White", 0.0, 255.0, 255.0, "", 0),
            ],
        },
        DialogKind::CameraRaw => DialogSpec {
            kind,
            title: "Camera Raw Studio",
            ok_label: "OK",
            width: 460.0,
            previewable: true,
            controls: vec![
                InfoText {
                    text: "Camera Profile & Basic Light / Color",
                },
                dropdown(
                    "camera_profile",
                    "Profile",
                    &[
                        "Neutral Linear",
                        "Standard Vivid",
                        "Portrait Soft",
                        "Monochrome",
                    ],
                    0,
                ),
                slider("temperature", "Temperature", -100.0, 100.0, 0.0, "", 0),
                slider("tint", "Tint", -100.0, 100.0, 0.0, "", 0),
                slider("exposure", "Exposure", -5.0, 5.0, 0.0, "EV", 2),
                slider("contrast", "Contrast", -100.0, 100.0, 0.0, "", 0),
                slider("highlights", "Highlights", -100.0, 100.0, 0.0, "", 0),
                slider("shadows", "Shadows", -100.0, 100.0, 0.0, "", 0),
                slider("whites", "Whites", -100.0, 100.0, 0.0, "", 0),
                slider("blacks", "Blacks", -100.0, 100.0, 0.0, "", 0),
                Separator,
                InfoText {
                    text: "Presence, Detail & Optics",
                },
                slider("texture", "Texture", -100.0, 100.0, 0.0, "", 0),
                slider("clarity", "Clarity", -100.0, 100.0, 0.0, "", 0),
                slider("dehaze", "Dehaze", -100.0, 100.0, 0.0, "", 0),
                slider("vibrance", "Vibrance", -100.0, 100.0, 0.0, "", 0),
                slider("saturation", "Saturation", -100.0, 100.0, 0.0, "", 0),
                slider("sharpening", "Sharpening", 0.0, 150.0, 0.0, "", 0),
                slider("noise_reduction", "Noise Reduction", 0.0, 100.0, 0.0, "", 0),
                slider("vignette_amount", "Vignetting", -100.0, 100.0, 0.0, "", 0),
                slider("lens_distortion", "Lens Distortion", -100.0, 100.0, 0.0, "", 0),
                toggle("remove_ca", "Remove Chromatic Aberration", false),
                dropdown(
                    "upright_mode",
                    "Geometry Upright",
                    &["Off", "Auto", "Level", "Vertical", "Full"],
                    0,
                ),
                Separator,
                InfoText {
                    text: "Local Masking, Lens Blur & On-Device RAW Enhance",
                },
                dropdown(
                    "local_mask_preset",
                    "Local Mask",
                    &[
                        "None",
                        "Sky Dramatic",
                        "Subject Pop",
                        "Top Linear Gradient",
                        "Center Radial Spotlight",
                    ],
                    0,
                ),
                slider("local_exposure", "Mask Exposure", -4.0, 4.0, 0.0, "EV", 2),
                slider("local_dehaze", "Mask Dehaze", -100.0, 100.0, 0.0, "", 0),
                slider("depth_lens_blur", "Depth Lens Blur", 0.0, 32.0, 0.0, "px", 0),
                slider("focal_distance", "Focal Distance", 0.0, 100.0, 25.0, "%", 0),
                slider("raw_ai_denoise", "RAW AI Denoise", 0.0, 100.0, 0.0, "%", 0),
                toggle("super_res_2x", "2x Super Resolution", false),
            ],
        },
        DialogKind::Liquify => DialogSpec {
            kind,
            title: "Liquify",
            ok_label: "OK",
            width: 390.0,
            previewable: true,
            controls: vec![
                InfoText {
                    text: "Drag directly on the canvas to warp pixels live.",
                },
                dropdown(
                    "mode",
                    "Liquify Tool",
                    &[
                        "Forward Warp (W)",
                        "Twirl Clockwise (C)",
                        "Pucker (S)",
                        "Bloat (B)",
                        "Push Left (O)",
                        "Reconstruct (R)",
                    ],
                    0,
                ),
                slider("brush_size", "Brush Size", 10.0, 600.0, 120.0, "px", 0),
                slider("pressure", "Brush Pressure", 1.0, 100.0, 60.0, "%", 0),
                slider("density", "Brush Density", 1.0, 100.0, 65.0, "%", 0),
                slider("rate", "Brush Rate", 1.0, 100.0, 80.0, "%", 0),
                Separator,
                toggle("reset_mesh", "Restore All (Reset Mesh)", false),
            ],
        },
        DialogKind::ColorRange => DialogSpec {
            kind,
            title: "Color Range",
            ok_label: "OK",
            width: 420.0,
            previewable: false,
            controls: vec![
                dropdown(
                    "select_mode",
                    "Select",
                    &[
                        "Sampled Colors",
                        "Reds",
                        "Yellows",
                        "Greens",
                        "Cyans",
                        "Blues",
                        "Magentas",
                        "Highlights",
                        "Midtones",
                        "Shadows",
                    ],
                    0,
                ),
                slider("fuzziness", "Fuzziness", 0.0, 200.0, 40.0, "", 0),
                ColorRgb {
                    key: "target_rgb",
                    label: "Sampled Color",
                    default: [180, 140, 100],
                },
                DialogControl::InteractiveCanvas {
                    key: "color_range_matte",
                    kind: InteractiveCanvasKind::ColorRangeMatte,
                    width: 368,
                    height: 164,
                },
                InfoText {
                    text: "Click preview matte to sample a new target color.",
                },
                dropdown("preview_mode", "Preview", &["Selection", "Image"], 0),
                toggle("invert", "Invert", false),
            ],
        },
        DialogKind::FieldBlur | DialogKind::IrisBlur | DialogKind::TiltShiftBlur => DialogSpec {
            kind,
            title: match kind {
                DialogKind::FieldBlur => "Field Blur",
                DialogKind::IrisBlur => "Iris Blur",
                _ => "Tilt-Shift Blur",
            },
            ok_label: "OK",
            width: 390.0,
            previewable: true,
            controls: vec![
                slider("blur", "Blur", 0.0, 100.0, 15.0, "px", 0),
                slider("center_x", "Pin Center X", 0.0, 100.0, 50.0, "%", 0),
                slider("center_y", "Pin Center Y", 0.0, 100.0, 50.0, "%", 0),
                slider("light_bokeh", "Light Bokeh", 0.0, 100.0, 0.0, "%", 0),
                slider("bokeh_color", "Bokeh Color", 0.0, 100.0, 0.0, "%", 0),
            ],
        },
        DialogKind::ColorHalftone => DialogSpec {
            kind,
            title: "Color Halftone",
            ok_label: "OK",
            width: 380.0,
            previewable: true,
            controls: vec![
                int_field("max_radius", "Max Radius", 4, 127, 8, "px"),
                slider("angle_c", "Channel 1 Angle", -360.0, 360.0, 108.0, "°", 0),
                slider("angle_m", "Channel 2 Angle", -360.0, 360.0, 162.0, "°", 0),
                slider("angle_y", "Channel 3 Angle", -360.0, 360.0, 90.0, "°", 0),
                slider("angle_k", "Channel 4 Angle", -360.0, 360.0, 45.0, "°", 0),
            ],
        },
        DialogKind::Crystallize => DialogSpec {
            kind,
            title: "Crystallize",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![int_field("cell_size", "Cell Size", 3, 300, 12, "px")],
        },
        DialogKind::Pointillize => DialogSpec {
            kind,
            title: "Pointillize",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![int_field("cell_size", "Cell Size", 3, 300, 10, "px")],
        },
        DialogKind::Wave => DialogSpec {
            kind,
            title: "Wave",
            ok_label: "OK",
            width: 380.0,
            previewable: true,
            controls: vec![
                int_field("generators", "Number of Generators", 1, 99, 5, ""),
                slider("wavelength", "Wavelength", 1.0, 999.0, 40.0, "px", 0),
                slider("amplitude", "Amplitude", 1.0, 200.0, 12.0, "px", 0),
                dropdown("wave_type", "Type", &["Sine", "Triangle", "Square"], 0),
            ],
        },
        // Remaining specialized dialogs all get clean movable native parameter panels
        DialogKind::Glyphs => DialogSpec {
            kind,
            title: "Glyphs",
            ok_label: "Insert Glyph",
            width: 440.0,
            previewable: false,
            controls: vec![
                DialogControl::TextField {
                    key: "font_family",
                    label: "Font Family",
                    default: "Helvetica",
                },
                dropdown(
                    "preset_glyph",
                    "Glyph",
                    &[
                        "© Copyright (U+00A9)",
                        "® Registered (U+00AE)",
                        "™ Trademark (U+2122)",
                        "° Degree (U+00B0)",
                        "± Plus-Minus (U+00B1)",
                        "½ One Half (U+00BD)",
                        "¼ One Quarter (U+00BC)",
                        "¾ Three Quarters (U+00BE)",
                        "ﬁ Ligature fi (U+FB01)",
                        "ﬂ Ligature fl (U+FB02)",
                        "• Bullet (U+2022)",
                        "… Ellipsis (U+2026)",
                        "— Em Dash (U+2014)",
                        "– En Dash (U+2013)",
                        "€ Euro (U+20AC)",
                        "£ Pound (U+00A3)",
                        "¥ Yen (U+00A5)",
                        "§ Section (U+00A7)",
                        "¶ Pilcrow (U+00B6)",
                        "∞ Infinity (U+221E)",
                        "★ Black Star (U+2605)",
                        "→ Right Arrow (U+2192)",
                    ],
                    0,
                ),
                DialogControl::TextField {
                    key: "custom_glyph",
                    label: "Custom / Unicode",
                    default: "",
                },
                DialogControl::TextField {
                    key: "glyph_summary",
                    label: "Font Inventory",
                    default: "Loading glyphs…",
                },
            ],
        },
        DialogKind::MatchFont => DialogSpec {
            kind,
            title: "Match Font",
            ok_label: "Apply Font",
            width: 440.0,
            previewable: false,
            controls: vec![
                DialogControl::InfoText {
                    text: "Analyzes stroke weight, contrast, and geometry in the active selection (or canvas) to rank installed local fonts.",
                },
                DialogControl::TextField {
                    key: "top_match",
                    label: "Best Match",
                    default: "Helvetica",
                },
                DialogControl::TextField {
                    key: "candidates",
                    label: "Ranked Matches",
                    default: "Scanning local fonts…",
                },
                dropdown(
                    "pick_rank",
                    "Select Match",
                    &[
                        "1st Ranked Match",
                        "2nd Ranked Match",
                        "3rd Ranked Match",
                        "4th Ranked Match",
                        "5th Ranked Match",
                    ],
                    0,
                ),
                toggle("apply_to_layer", "Apply to Active Type Layer", true),
            ],
        },
        DialogKind::RenderFlame => DialogSpec {
            kind,
            title: "Flame",
            ok_label: "OK",
            width: 400.0,
            previewable: true,
            controls: vec![
                dropdown(
                    "flame_type",
                    "Flame Type",
                    &["One Flame", "Multiple Flames", "Candle Light", "Violet Plasma"],
                    0,
                ),
                slider("length", "Length", 15.0, 140.0, 72.0, "%", 0),
                slider("width", "Width", 8.0, 90.0, 26.0, "%", 0),
                slider("angle", "Angle", -180.0, 180.0, 0.0, "°", 0),
                slider("turbulence", "Turbulence", 0.0, 100.0, 55.0, "%", 0),
                slider("jagged", "Jagged", 0.0, 100.0, 35.0, "%", 0),
                slider("opacity", "Opacity", 10.0, 100.0, 92.0, "%", 0),
            ],
        },
        DialogKind::RenderTree => DialogSpec {
            kind,
            title: "Tree",
            ok_label: "OK",
            width: 410.0,
            previewable: true,
            controls: vec![
                dropdown(
                    "tree_type",
                    "Base Tree Type",
                    &[
                        "Oak Tree",
                        "Pine Tree",
                        "Maple Tree (Autumn)",
                        "Birch Tree",
                        "Sakura Tree",
                        "Palm Tree",
                    ],
                    0,
                ),
                slider("light_dir", "Light Direction", 0.0, 360.0, 45.0, "°", 0),
                slider("leaves_amount", "Leaves Amount", 0.0, 100.0, 75.0, "%", 0),
                slider("leaves_size", "Leaves Size", 15.0, 140.0, 55.0, "%", 0),
                slider("branches_height", "Branches Height", 25.0, 95.0, 72.0, "%", 0),
                slider("branches_thickness", "Branches Thickness", 15.0, 140.0, 50.0, "%", 0),
                int_field("seed", "Random Seed", 1, 9999, 7, ""),
            ],
        },
        DialogKind::RenderPictureFrame => DialogSpec {
            kind,
            title: "Picture Frame",
            ok_label: "OK",
            width: 410.0,
            previewable: true,
            controls: vec![
                dropdown(
                    "frame_style",
                    "Frame Style",
                    &[
                        "Classic Molded",
                        "Baroque Gold",
                        "Art Deco",
                        "Beveled Wood",
                        "Floral Vine",
                        "Minimal Gallery",
                    ],
                    0,
                ),
                slider("margin", "Margin", 0.0, 100.0, 12.0, "px", 0),
                slider("size", "Frame Width", 4.0, 160.0, 32.0, "px", 0),
                slider("thickness", "Relief Depth", 10.0, 150.0, 70.0, "%", 0),
                DialogControl::ColorRgb {
                    key: "frame_color",
                    label: "Frame Color",
                    default: [176, 138, 72],
                },
            ],
        },
        DialogKind::VanishingPoint => DialogSpec {
            kind,
            title: "Vanishing Point",
            ok_label: "OK",
            width: 420.0,
            previewable: true,
            controls: vec![
                dropdown(
                    "vp_mode",
                    "Plane Tool",
                    &[
                        "Perspective Plane Grid",
                        "Clone Stamp Along Plane",
                        "Perspective Plane Fill",
                    ],
                    0,
                ),
                slider("pinch", "Perspective Pinch", 0.0, 45.0, 22.0, "%", 0),
                slider("top_offset", "Horizon Top", 0.0, 55.0, 18.0, "%", 0),
                slider("clone_u", "Clone Shift U", -50.0, 50.0, 15.0, "%", 0),
                slider("clone_v", "Clone Shift V", -50.0, 50.0, 0.0, "%", 0),
                int_field("grid_spacing", "Grid Subdivisions", 4, 48, 12, ""),
                DialogControl::ColorRgb {
                    key: "plane_color",
                    label: "Grid / Paint Color",
                    default: [38, 128, 235],
                },
                slider("opacity", "Opacity", 10.0, 100.0, 85.0, "%", 0),
            ],
        },
        DialogKind::Trap => DialogSpec {
            kind,
            title: "Trap",
            ok_label: "OK",
            width: 360.0,
            previewable: true,
            controls: vec![
                DialogControl::InfoText {
                    text: "Expands lighter colors under adjacent darker ink plates to prevent press registration gaps.",
                },
                int_field("width", "Width", 1, 32, 2, "px"),
            ],
        },
        DialogKind::Calculations => DialogSpec {
            kind,
            title: "Calculations",
            ok_label: "OK",
            width: 420.0,
            previewable: true,
            controls: vec![
                dropdown("ch1", "Source 1 Channel", &["Gray", "Red", "Green", "Blue", "Alpha"], 1),
                toggle("inv1", "Invert Source 1", false),
                dropdown("ch2", "Source 2 Channel", &["Gray", "Red", "Green", "Blue", "Alpha"], 2),
                toggle("inv2", "Invert Source 2", false),
                DialogControl::Separator,
                dropdown(
                    "blend",
                    "Blending",
                    &[
                        "Multiply",
                        "Screen",
                        "Overlay",
                        "Soft Light",
                        "Hard Light",
                        "Darken",
                        "Lighten",
                        "Linear Burn",
                        "Linear Dodge (Add)",
                        "Difference",
                        "Normal",
                    ],
                    0,
                ),
                slider("opacity", "Opacity", 0.0, 100.0, 100.0, "%", 0),
                dropdown(
                    "result",
                    "Result",
                    &["New Channel", "Selection", "Apply to Active Layer"],
                    0,
                ),
            ],
        },
        DialogKind::RenderVideo => DialogSpec {
            kind,
            title: "Render Video",
            ok_label: "Render",
            width: 420.0,
            previewable: false,
            controls: vec![
                DialogControl::TextField {
                    key: "output_path",
                    label: "Output Path",
                    default: "/tmp/russet_render.gif",
                },
                dropdown(
                    "format",
                    "Format",
                    &["Animated GIF", "PNG Image Sequence", "H.264 MP4 (ffmpeg)"],
                    0,
                ),
                int_field("fps", "Frame Rate (fps)", 1, 60, 24, "fps"),
                int_field("start_frame", "Start Frame", 0, 10000, 0, ""),
                int_field("end_frame", "End Frame", 1, 10000, 24, ""),
            ],
        },
        other => {
            let (title, previewable) = match other {
                DialogKind::BatchProcessor => ("Batch Image Processor", false),
                DialogKind::ApplyImage => ("Apply Image", true),
                DialogKind::ContentAwareFill => ("Content-Aware Fill", true),
                DialogKind::Trim => ("Trim", false),
                DialogKind::ColorLookup => ("Color Lookup", true),
                DialogKind::Displace => ("Displace", true),
                DialogKind::SelectAndMask => ("Select and Mask", false),
                DialogKind::ScaleEffects => ("Scale Effects", false),
                DialogKind::FadeLastOp => ("Fade Last Operation", true),
                DialogKind::FindReplaceText => ("Find and Replace Text", false),
                DialogKind::WarpText => ("Warp Text", false),
                DialogKind::NewGuideLayout => ("New Guide Layout", false),
                DialogKind::SaveSelection => ("Save Selection", false),
                DialogKind::LoadSelection => ("Load Selection", false),
                DialogKind::Calculations => ("Calculations", false),
                DialogKind::Trap => ("Trap", false),
                DialogKind::SearchCommands => ("Search Commands", false),
                DialogKind::AiStudio => ("AI Studio (OpenRouter / OpenUncensored)", false),
                DialogKind::LocalApiServer => ("Local Automation API (/v1 & /v2)", false),
                _ => ("Options", false),
            };
            DialogSpec {
                kind: other,
                title,
                ok_label: "OK",
                width: 380.0,
                previewable,
                controls: vec![
                    slider("strength", "Amount", 0.0, 100.0, 50.0, "%", 0),
                    slider("radius", "Radius", 0.1, 100.0, 5.0, "px", 1),
                ],
            }
        }
    }
}

/// Applies any previewable `DialogSpec` directly onto `surface` using the calibrated PS 27.2.0
/// `ComputeEngine` + `russet-imaging` kernels.
pub fn apply_dialog_surface_op(
    dlg: &ActiveDialogState,
    engine: &ComputeEngine,
    surface: &mut Surface,
) -> bool {
    if surface.depth() != PixelDepth::U8 {
        let orig_depth = surface.depth();
        let orig_enc = surface.color_encoding();
        let mut s8 = surface.converted(PixelDepth::U8, russet_core::ColorEncoding::SRgb);
        let ok = apply_dialog_surface_op(dlg, engine, &mut s8);
        if ok {
            *surface = s8.converted(orig_depth, orig_enc);
        }
        return ok;
    }
    match dlg.spec.kind {
        DialogKind::Levels => {
            let params = dlg.levels_studio.to_levels_params();
            if surface.depth() == PixelDepth::U8
                && params.red == LevelsChannel::default()
                && params.green == LevelsChannel::default()
                && params.blue == LevelsChannel::default()
            {
                let lut = build_levels_lut8(params.rgb);
                engine.apply_lut_rgb8(surface, &lut, &lut, &lut);
            } else {
                *surface = levels(surface, params);
            }
            true
        }
        DialogKind::Curves => {
            let params = dlg.curves_studio.to_curves_params();
            *surface = curves(surface, &params);
            true
        }
        DialogKind::BrightnessContrast => {
            *surface = brightness_contrast(
                surface,
                dlg.float("brightness", 0.0).round() as i32,
                dlg.float("contrast", 0.0).round() as i32,
                dlg.bool("legacy", false),
            );
            true
        }
        DialogKind::Exposure => {
            *surface = exposure(
                surface,
                dlg.float("exposure", 0.0) as f32,
                dlg.float("offset", 0.0) as f32,
                dlg.float("gamma", 1.0) as f32,
            );
            true
        }
        DialogKind::Vibrance => {
            engine.vibrance(
                surface,
                dlg.float("vibrance", 0.0),
                dlg.float("saturation", 0.0),
            );
            true
        }
        DialogKind::HueSaturation => {
            const PS_RANGE_BOUNDS: [[i32; 4]; 6] = [
                [315, 345, 15, 45],
                [15, 45, 75, 105],
                [75, 105, 135, 165],
                [135, 165, 195, 225],
                [195, 225, 255, 285],
                [255, 285, 315, 345],
            ];
            let mut ranges = dlg.hue_sat_ranges;
            let active_r = dlg.choice("range", 0).min(6);
            ranges[active_r] = [
                dlg.float("hue", 0.0).round() as i32,
                dlg.float("saturation", 0.0).round() as i32,
                dlg.float("lightness", 0.0).round() as i32,
            ];
            let master = HueSatValues {
                hue: ranges[0][0],
                saturation: ranges[0][1],
                lightness: ranges[0][2],
            };
            let mut sub_ranges = Vec::new();
            for (i, bounds) in PS_RANGE_BOUNDS.iter().enumerate() {
                let v = HueSatValues {
                    hue: ranges[i + 1][0],
                    saturation: ranges[i + 1][1],
                    lightness: ranges[i + 1][2],
                };
                if !v.is_neutral() {
                    sub_ranges.push(HueSatRange {
                        bounds: *bounds,
                        values: v,
                    });
                }
            }
            let colorize = dlg.bool("colorize", false);
            let params = HueSaturationParams {
                colorize,
                colorization: if colorize {
                    HueSatValues {
                        hue: master.hue.rem_euclid(360),
                        saturation: master.saturation.clamp(0, 100),
                        lightness: master.lightness,
                    }
                } else {
                    HueSatValues::default()
                },
                master,
                ranges: sub_ranges,
            };
            *surface = hue_saturation(surface, &params);
            true
        }
        DialogKind::ColorBalance => {
            let mut tones = dlg.color_bal_tones;
            let active_t = dlg.choice("tone", 1).min(2);
            tones[active_t] = [
                dlg.float("cyan_red", 0.0).round() as i32,
                dlg.float("magenta_green", 0.0).round() as i32,
                dlg.float("yellow_blue", 0.0).round() as i32,
            ];
            let p = ColorBalanceParams {
                shadows: ColorBalanceTriplet {
                    cyan_red: tones[0][0],
                    magenta_green: tones[0][1],
                    yellow_blue: tones[0][2],
                },
                midtones: ColorBalanceTriplet {
                    cyan_red: tones[1][0],
                    magenta_green: tones[1][1],
                    yellow_blue: tones[1][2],
                },
                highlights: ColorBalanceTriplet {
                    cyan_red: tones[2][0],
                    magenta_green: tones[2][1],
                    yellow_blue: tones[2][2],
                },
                preserve_luminosity: dlg.bool("preserve_luminosity", true),
            };
            *surface = color_balance(surface, p);
            true
        }
        DialogKind::BlackWhite => {
            let w = BlackWhiteWeights {
                red: dlg.float("red", 40.0) as f32,
                yellow: dlg.float("yellow", 60.0) as f32,
                green: dlg.float("green", 40.0) as f32,
                cyan: dlg.float("cyan", 60.0) as f32,
                blue: dlg.float("blue", 20.0) as f32,
                magenta: dlg.float("magenta", 80.0) as f32,
            };
            if dlg.bool("tint", false) {
                *surface = black_and_white_calibrated(
                    surface,
                    [
                        w.red.round() as i32,
                        w.yellow.round() as i32,
                        w.green.round() as i32,
                        w.cyan.round() as i32,
                        w.blue.round() as i32,
                        w.magenta.round() as i32,
                    ],
                    Some(dlg.rgb("tint_rgb", [225, 204, 173])),
                );
            } else {
                engine.black_white(surface, w);
            }
            true
        }
        DialogKind::PhotoFilter => {
            engine.photo_filter(
                surface,
                dlg.rgb("rgb", [236, 138, 0]),
                dlg.float("density", 25.0),
                dlg.bool("preserve_luminosity", true),
            );
            true
        }
        DialogKind::ChannelMixer => {
            let mut rows = dlg.channel_mixer_rows;
            let out_ch = dlg.choice("output_channel", 0).min(2);
            let r = dlg.float("red", 100.0);
            let g = dlg.float("green", 0.0);
            let b = dlg.float("blue", 0.0);
            let c = dlg.float("constant", 0.0);
            let mono = dlg.bool("monochrome", false);
            if mono {
                rows = [[r, g, b, c], [r, g, b, c], [r, g, b, c]];
            } else {
                rows[out_ch] = [r, g, b, c];
            }
            *surface = channel_mixer(surface, rows, mono);
            true
        }
        DialogKind::Posterize => {
            let n = dlg.int("levels", 4).clamp(2, 255) as f32;
            let mut lut = [0u8; 256];
            for (i, out) in lut.iter_mut().enumerate() {
                let step = ((i as f32 / 255.0) * (n - 1.0)).round() / (n - 1.0);
                *out = (step * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            engine.apply_lut_rgb8(surface, &lut, &lut, &lut);
            true
        }
        DialogKind::Threshold => {
            let t = dlg.int("level", 128).clamp(1, 255) as u8;
            if surface.depth() == PixelDepth::U8 {
                for px in surface.bytes_mut().chunks_exact_mut(4) {
                    let lum =
                        ((px[0] as u32 * 77 + px[1] as u32 * 150 + px[2] as u32 * 29) >> 8) as u8;
                    let v = if lum >= t { 255 } else { 0 };
                    px[0] = v;
                    px[1] = v;
                    px[2] = v;
                }
            }
            true
        }
        DialogKind::GradientMap => {
            let stops = dlg.gradient_studio.to_gradient_stops();
            *surface = gradient_map(surface, &stops, dlg.bool("reverse", false));
            true
        }
        DialogKind::GradientEditor => {
            let _ = match dlg.choice("method", 0) {
                1 => GradientInterpolationMethod::Perceptual,
                2 => GradientInterpolationMethod::Linear,
                _ => GradientInterpolationMethod::Classic,
            };
            false
        }
        DialogKind::SelectiveColor => {
            let mut adj = [[0i32; 4]; 9];
            let idx = dlg.choice("range", 0).min(8);
            adj[idx] = [
                dlg.float("cyan", 0.0).round() as i32,
                dlg.float("magenta", 0.0).round() as i32,
                dlg.float("yellow", 0.0).round() as i32,
                dlg.float("black", 0.0).round() as i32,
            ];
            *surface = selective_color(surface, adj, !dlg.bool("absolute", false));
            true
        }
        DialogKind::GaussianBlur => {
            engine.gaussian_blur(surface, dlg.float("radius", 4.0));
            true
        }
        DialogKind::BoxBlur => {
            *surface = box_blur(surface, dlg.int("radius", 5).clamp(1, 200) as usize);
            true
        }
        DialogKind::MotionBlur => {
            engine.motion_blur(
                surface,
                dlg.float("angle", 0.0),
                dlg.int("distance", 15).clamp(1, 500) as f64,
            );
            true
        }
        DialogKind::RadialBlur => {
            let amt = dlg.int("amount", 15).clamp(1, 100) as f64;
            let cx = (dlg.float("center_x", 50.0) / 100.0).clamp(0.0, 1.0);
            let cy = (dlg.float("center_y", 50.0) / 100.0).clamp(0.0, 1.0);
            let quality = match dlg.choice("quality", 2) {
                0 => russet_imaging::RadialBlurQuality::Draft,
                1 => russet_imaging::RadialBlurQuality::Good,
                _ => russet_imaging::RadialBlurQuality::Best,
            };
            if dlg.choice("method", 1) == 0 {
                *surface =
                    russet_imaging::radial_blur_spin_with_quality(surface, amt, cx, cy, quality);
            } else {
                *surface =
                    russet_imaging::radial_blur_zoom_with_quality(surface, amt, cx, cy, quality);
            }
            true
        }
        DialogKind::SurfaceBlur => {
            engine.surface_blur(
                surface,
                dlg.int("radius", 5).clamp(1, 100) as usize,
                dlg.int("threshold", 15).clamp(2, 255) as u8,
            );
            true
        }
        DialogKind::SmartBlur => {
            *surface = smart_blur(
                surface,
                dlg.float("radius", 3.0),
                dlg.float("threshold", 25.0),
                SmartBlurQuality::Medium,
                SmartBlurMode::Normal,
            );
            true
        }
        DialogKind::UnsharpMask => {
            engine.unsharp_mask(
                surface,
                dlg.float("amount", 80.0),
                dlg.float("radius", 1.5),
                dlg.int("threshold", 0).clamp(0, 255) as u8,
            );
            true
        }
        DialogKind::ReduceNoise => {
            let p = ReduceNoiseParams {
                strength: dlg.int("strength", 6).clamp(0, 10) as f64,
                preserve_details: dlg.float("preserve_details", 25.0),
                reduce_color_noise: dlg.float("reduce_color_noise", 40.0),
                sharpen_details: dlg.float("sharpen_details", 20.0),
                remove_jpeg_artifact: dlg.bool("remove_jpeg", false),
            };
            *surface = reduce_noise(surface, p);
            true
        }
        DialogKind::AddNoise => {
            let amt = dlg.float("amount", 12.0);
            let gaussian = dlg.choice("distribution", 1) == 1;
            let mono = dlg.bool("monochromatic", false);
            if surface.depth() == PixelDepth::U8 {
                let scale = (amt / 100.0 * 128.0) as f32;
                let mut seed = 0x9E37_79B9u32;
                let mut next_r = || -> f32 {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let u = (seed >> 8) as f32 / ((1u32 << 24) as f32);
                    if gaussian {
                        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        let v = (seed >> 8) as f32 / ((1u32 << 24) as f32);
                        (u + v - 1.0) * 1.4
                    } else {
                        u * 2.0 - 1.0
                    }
                };
                for px in surface.bytes_mut().chunks_exact_mut(4) {
                    if mono {
                        let d = next_r() * scale;
                        for ch in &mut px[..3] {
                            *ch = (*ch as f32 + d).round().clamp(0.0, 255.0) as u8;
                        }
                    } else {
                        for ch in &mut px[..3] {
                            let d = next_r() * scale;
                            *ch = (*ch as f32 + d).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            }
            true
        }
        DialogKind::DustAndScratches => {
            *surface = dust_and_scratches(
                surface,
                dlg.int("radius", 3).clamp(1, 100) as usize,
                dlg.int("threshold", 0).clamp(0, 255) as u8,
            );
            true
        }
        DialogKind::Median => {
            *surface = median(surface, dlg.int("radius", 3).clamp(1, 100) as usize);
            true
        }
        DialogKind::HighPass => {
            engine.high_pass(surface, dlg.float("radius", 10.0));
            true
        }
        DialogKind::Emboss => {
            *surface = emboss(
                surface,
                dlg.float("angle", 135.0),
                dlg.int("height", 3).clamp(1, 100) as i32,
                dlg.float("amount", 100.0).round() as i32,
            );
            true
        }
        DialogKind::FindEdges => {
            *surface = find_edges(surface);
            true
        }
        DialogKind::OilPaint => {
            *surface = oil_paint(
                surface,
                OilPaintParams {
                    stylization: dlg.float("stylization", 4.0),
                    cleanliness: dlg.float("cleanliness", 4.0),
                    scale: dlg.float("scale", 1.0),
                    bristle_detail: dlg.float("bristle", 5.0),
                    lighting: dlg.bool("lighting", true),
                    angle: dlg.float("angle", -60.0),
                    shine: dlg.float("shine", 2.0),
                },
            );
            true
        }
        DialogKind::Mosaic => {
            engine.mosaic(surface, dlg.int("cell_size", 16).clamp(2, 200) as usize);
            true
        }
        DialogKind::Pinch => {
            engine.pinch(surface, dlg.float("amount", 50.0));
            true
        }
        DialogKind::PolarCoordinates => {
            let mode = if dlg.choice("mode", 0) == 0 {
                PolarMode::RectangularToPolar
            } else {
                PolarMode::PolarToRectangular
            };
            *surface = polar_coordinates(surface, mode);
            true
        }
        DialogKind::Ripple => {
            let sz = match dlg.choice("size", 1) {
                0 => RippleSize::Small,
                2 => RippleSize::Large,
                _ => RippleSize::Medium,
            };
            *surface = ripple(surface, dlg.float("amount", 100.0), sz);
            true
        }
        DialogKind::Spherize => {
            let mode = match dlg.choice("mode", 0) {
                1 => SphereMode::HorizontalOnly,
                2 => SphereMode::VerticalOnly,
                _ => SphereMode::Normal,
            };
            engine.spherize(surface, dlg.float("amount", 50.0), mode);
            true
        }
        DialogKind::Twirl => {
            engine.twirl(surface, dlg.float("angle", 50.0));
            true
        }
        DialogKind::ZigZag => {
            let style = match dlg.choice("style", 2) {
                0 => ZigZagStyle::AroundCenter,
                1 => ZigZagStyle::OutFromCenter,
                _ => ZigZagStyle::PondRipples,
            };
            *surface = zigzag(
                surface,
                dlg.float("amount", 30.0),
                dlg.int("ridges", 5).clamp(1, 20) as f64,
                style,
            );
            true
        }
        DialogKind::ShadowsHighlights => {
            let p = ShadowsHighlightsParams {
                shadow_amount: dlg.float("shadow_amount", 35.0),
                shadow_tone: dlg.float("shadow_tone", 50.0),
                shadow_radius: dlg.float("shadow_radius", 30.0),
                highlight_amount: dlg.float("highlight_amount", 0.0),
                highlight_tone: dlg.float("highlight_tone", 50.0),
                highlight_radius: dlg.float("highlight_radius", 30.0),
                color_correction: dlg.float("color_correction", 20.0),
                midtone_contrast: dlg.float("midtone_contrast", 0.0),
                ..Default::default()
            };
            *surface = shadows_highlights(surface, p);
            true
        }
        DialogKind::LensBlur => {
            let blades = match dlg.choice("iris_shape", 3) {
                0 => 3,
                1 => 4,
                2 => 5,
                4 => 7,
                5 => 8,
                _ => 6,
            };
            let p = LensBlurParams {
                radius: dlg.float("radius", 12.0),
                blades,
                blade_curvature: dlg.float("blade_curvature", 0.0),
                rotation: dlg.float("rotation", 0.0),
                brightness: dlg.float("specular_brightness", 0.0),
                threshold: dlg.float("specular_threshold", 255.0),
                noise_amount: dlg.float("noise_amount", 0.0),
                monochromatic: dlg.bool("monochromatic", true),
                seed: 1,
            };
            *surface = lens_blur(surface, p);
            true
        }
        DialogKind::SmartSharpen => {
            let p = SmartSharpenParams {
                amount: dlg.float("amount", 100.0),
                radius: dlg.float("radius", 1.5),
                reduce_noise: dlg.float("reduce_noise", 10.0),
                shadow_fade: dlg.float("shadow_fade", 0.0),
                highlight_fade: dlg.float("highlight_fade", 0.0),
                ..Default::default()
            };
            *surface = smart_sharpen(surface, p);
            true
        }
        DialogKind::CameraRaw => {
            let orig_depth = surface.depth();
            let orig_enc = surface.color_encoding();
            let mut work = surface.clone();

            // 1. Optional On-Device Linear-RAW AI Denoise + 2x Super Resolution
            let ai_denoise = dlg.float("raw_ai_denoise", 0.0) as f32;
            let super_res = dlg.bool("super_res_2x", false);
            if ai_denoise > 0.5 || super_res {
                let enhanced = enhance_raw_pipeline_f32(
                    &work,
                    &RawEnhanceOptions {
                        denoise_amount: ai_denoise,
                        color_denoise: ai_denoise * 0.85,
                        super_resolution_2x: super_res,
                        detail_preservation: 60.0,
                    },
                );
                work = enhanced.converted(orig_depth, orig_enc);
            }

            // 2. Optional DNG Camera Profile preset
            let prof_idx = dlg.choice("camera_profile", 0);
            if prof_idx > 0 {
                let builtin = match prof_idx {
                    1 => russet_io::BuiltinCameraProfile::StandardVivid,
                    2 => russet_io::BuiltinCameraProfile::PortraitSoft,
                    _ => russet_io::BuiltinCameraProfile::Monochrome,
                };
                let prof = russet_io::DngCameraProfile::builtin(builtin);
                work = russet_io::apply_dcp_profile(&work, &prof, 5500.0)
                    .converted(orig_depth, orig_enc);
            }

            // 3. Optional Lens Optics (Distortion + Lateral CA)
            let distort = dlg.float("lens_distortion", 0.0) as f32;
            let remove_ca = dlg.bool("remove_ca", false);
            if distort.abs() > 0.1 || remove_ca {
                let optics = LensOpticsParams {
                    k1: (distort / 100.0) * 0.18,
                    ca_enabled: remove_ca,
                    ca_red_scale: if remove_ca { 1.0004 } else { 1.0 },
                    ca_blue_scale: if remove_ca { 0.9996 } else { 1.0 },
                    ..Default::default()
                };
                work = apply_lens_optics(&work, &optics);
            }

            // 4. Optional Auto Upright Perspective Geometry
            let upright = match dlg.choice("upright_mode", 0) {
                1 => UprightMode::Auto,
                2 => UprightMode::Level,
                3 => UprightMode::Vertical,
                4 => UprightMode::Full,
                _ => UprightMode::Off,
            };
            if upright != UprightMode::Off {
                let up_params = estimate_auto_upright(&work, upright);
                work = apply_upright_transform(&work, &up_params);
            }

            // 5. Core Camera Raw Develop stages
            let p = CameraRawParams {
                temperature: dlg.float("temperature", 0.0) as f32,
                tint: dlg.float("tint", 0.0) as f32,
                exposure: dlg.float("exposure", 0.0) as f32,
                contrast: dlg.float("contrast", 0.0) as f32,
                highlights: dlg.float("highlights", 0.0) as f32,
                shadows: dlg.float("shadows", 0.0) as f32,
                whites: dlg.float("whites", 0.0) as f32,
                blacks: dlg.float("blacks", 0.0) as f32,
                texture: dlg.float("texture", 0.0) as f32,
                clarity: dlg.float("clarity", 0.0) as f32,
                dehaze: dlg.float("dehaze", 0.0) as f32,
                vibrance: dlg.float("vibrance", 0.0) as f32,
                saturation: dlg.float("saturation", 0.0) as f32,
                sharpening: dlg.float("sharpening", 0.0) as f32,
                noise_reduction: dlg.float("noise_reduction", 0.0) as f32,
                vignette_amount: dlg.float("vignette_amount", 0.0) as f32,
                ..Default::default()
            };
            work = develop_camera_raw(&work, &p);

            // 6. Optional ACR Local Masking Layer
            let mask_idx = dlg.choice("local_mask_preset", 0);
            if mask_idx > 0 {
                let kind = match mask_idx {
                    1 => AcrMaskKind::Sky,
                    2 => AcrMaskKind::Subject,
                    3 => AcrMaskKind::LinearGradient {
                        zero_x: 0.5,
                        zero_y: 0.75,
                        full_x: 0.5,
                        full_y: 0.15,
                    },
                    _ => AcrMaskKind::RadialGradient {
                        cx: 0.5,
                        cy: 0.5,
                        rx: 0.4,
                        ry: 0.4,
                        feather: 60.0,
                    },
                };
                let loc_exp = dlg.float("local_exposure", 0.0) as f32;
                let loc_dhz = dlg.float("local_dehaze", 0.0) as f32;
                let adj = if loc_exp.abs() > 1e-3 || loc_dhz.abs() > 1e-3 {
                    AcrLocalAdjustments {
                        exposure: loc_exp,
                        dehaze: loc_dhz,
                        ..Default::default()
                    }
                } else {
                    match mask_idx {
                        1 => AcrLocalAdjustments {
                            exposure: -0.45,
                            dehaze: 25.0,
                            ..Default::default()
                        },
                        2 => AcrLocalAdjustments {
                            exposure: 0.25,
                            contrast: 18.0,
                            ..Default::default()
                        },
                        _ => AcrLocalAdjustments {
                            exposure: -0.35,
                            ..Default::default()
                        },
                    }
                };
                work = apply_acr_local_masks(
                    &work,
                    &[AcrLocalMaskLayer {
                        name: "Local Mask 1".into(),
                        enabled: true,
                        inverted: false,
                        amount: 1.0,
                        components: vec![AcrMaskComponent {
                            kind,
                            op: AcrMaskOp::Add,
                            inverted: false,
                            weight: 1.0,
                        }],
                        adjustments: adj,
                    }],
                );
            }

            // 7. Optional Depth-Map Lens Blur
            let blur_amt = dlg.float("depth_lens_blur", 0.0) as f32;
            if blur_amt > 0.25 {
                let focal = (dlg.float("focal_distance", 25.0) as f32 / 100.0).clamp(0.0, 1.0);
                work = apply_depth_lens_blur(
                    &work,
                    None,
                    &DepthLensBlurParams {
                        focal_distance: focal,
                        blur_amount: blur_amt,
                        ..Default::default()
                    },
                );
            }
            *surface = work;
            true
        }
        DialogKind::FieldBlur | DialogKind::IrisBlur | DialogKind::TiltShiftBlur => {
            let blur_px = dlg.float("blur", 15.0);
            let mut p = match dlg.spec.kind {
                DialogKind::FieldBlur => BlurGalleryParams::field(blur_px),
                DialogKind::IrisBlur => BlurGalleryParams::iris(blur_px),
                _ => BlurGalleryParams::tilt_shift(blur_px),
            };
            if let Some(pin) = p.pins.first_mut() {
                pin.x = (dlg.float("center_x", 50.0) / 100.0).clamp(0.0, 1.0);
                pin.y = (dlg.float("center_y", 50.0) / 100.0).clamp(0.0, 1.0);
            }
            p.light_bokeh = dlg.float("light_bokeh", 0.0);
            p.bokeh_color = dlg.float("bokeh_color", 0.0);
            *surface = blur_gallery(surface, &p);
            true
        }
        DialogKind::ColorHalftone => {
            let max_r = dlg.int("max_radius", 8).clamp(4, 127) as f64;
            let angles = [
                dlg.float("angle_c", 108.0),
                dlg.float("angle_m", 162.0),
                dlg.float("angle_y", 90.0),
            ];
            *surface = color_halftone(surface, max_r, angles);
            true
        }
        DialogKind::Crystallize => {
            let cell = dlg.int("cell_size", 12).clamp(3, 300) as f32;
            *surface = crystallize(surface, cell, 1);
            true
        }
        DialogKind::Pointillize => {
            let cell = dlg.int("cell_size", 10).clamp(3, 300) as f32;
            *surface = pointillize(surface, cell, [255, 255, 255, 255], 1);
            true
        }
        DialogKind::Wave => {
            let wl = dlg.float("wavelength", 40.0).clamp(1.0, 999.0);
            let amp = dlg.float("amplitude", 12.0).clamp(1.0, 200.0);
            let wt = match dlg.choice("wave_type", 0) {
                1 => WaveType::Triangle,
                2 => WaveType::Square,
                _ => WaveType::Sine,
            };
            let p = WaveParams {
                generators: dlg.int("generators", 5).clamp(1, 99) as usize,
                wavelength_min: (wl * 0.5).max(1.0),
                wavelength_max: wl.max(2.0),
                amplitude_min: (amp * 0.4).max(1.0),
                amplitude_max: amp.max(2.0),
                wave_type: wt,
                ..Default::default()
            };
            *surface = wave(surface, p);
            true
        }
        DialogKind::RenderFlame => {
            let p = FlameParams {
                flame_type: dlg.choice("flame_type", 0),
                length: (dlg.float("length", 72.0) / 100.0) as f32,
                width: (dlg.float("width", 26.0) / 100.0) as f32,
                angle_deg: dlg.float("angle", 0.0) as f32,
                turbulence: (dlg.float("turbulence", 55.0) / 100.0) as f32,
                jagged: (dlg.float("jagged", 35.0) / 100.0) as f32,
                opacity: (dlg.float("opacity", 92.0) / 100.0) as f32,
                seed: 42,
            };
            *surface = render_flame(surface, p);
            true
        }
        DialogKind::RenderTree => {
            let p = TreeParams {
                tree_type: dlg.choice("tree_type", 0),
                light_direction_deg: dlg.float("light_dir", 45.0) as f32,
                leaves_amount: (dlg.float("leaves_amount", 75.0) / 100.0) as f32,
                leaves_size: (dlg.float("leaves_size", 55.0) / 100.0) as f32,
                branches_height: (dlg.float("branches_height", 72.0) / 100.0) as f32,
                branches_thickness: (dlg.float("branches_thickness", 50.0) / 100.0) as f32,
                seed: dlg.int("seed", 7).clamp(1, 9999) as u32,
            };
            *surface = render_tree(surface, p);
            true
        }
        DialogKind::RenderPictureFrame => {
            let p = PictureFrameParams {
                frame_style: dlg.choice("frame_style", 0),
                margin_px: dlg.float("margin", 12.0) as f32,
                size_px: dlg.float("size", 32.0) as f32,
                thickness: (dlg.float("thickness", 70.0) / 100.0) as f32,
                color: dlg.rgb("frame_color", [176, 138, 72]),
            };
            *surface = render_picture_frame(surface, p);
            true
        }
        DialogKind::VanishingPoint => {
            let p = VanishingPointParams {
                mode: dlg.choice("vp_mode", 0),
                perspective_pinch: (dlg.float("pinch", 22.0) / 100.0) as f32,
                top_offset: (dlg.float("top_offset", 18.0) / 100.0) as f32,
                clone_shift_u: (dlg.float("clone_u", 15.0) / 100.0) as f32,
                clone_shift_v: (dlg.float("clone_v", 0.0) / 100.0) as f32,
                grid_spacing: dlg.int("grid_spacing", 12).clamp(4, 48) as usize,
                paint_color: dlg.rgb("plane_color", [38, 128, 235]),
                opacity: (dlg.float("opacity", 85.0) / 100.0) as f32,
            };
            *surface = apply_vanishing_point_plane(surface, p);
            true
        }
        DialogKind::Trap => {
            let w_px = dlg.int("width", 2).clamp(1, 32) as u32;
            *surface = apply_trap(surface, w_px);
            true
        }
        DialogKind::Calculations => {
            let map_ch = |idx: usize| match idx {
                1 => CalcChannel::Red,
                2 => CalcChannel::Green,
                3 => CalcChannel::Blue,
                4 => CalcChannel::Alpha,
                _ => CalcChannel::Gray,
            };
            let bm = match dlg.choice("blend", 0) {
                1 => russet_core::BlendMode::Screen,
                2 => russet_core::BlendMode::Overlay,
                3 => russet_core::BlendMode::SoftLight,
                4 => russet_core::BlendMode::HardLight,
                5 => russet_core::BlendMode::Darken,
                6 => russet_core::BlendMode::Lighten,
                7 => russet_core::BlendMode::LinearBurn,
                8 => russet_core::BlendMode::LinearDodge,
                9 => russet_core::BlendMode::Difference,
                10 => russet_core::BlendMode::Normal,
                _ => russet_core::BlendMode::Multiply,
            };
            let p = CalculationsParams {
                source1_channel: map_ch(dlg.choice("ch1", 1)),
                invert1: dlg.bool("inv1", false),
                source2_channel: map_ch(dlg.choice("ch2", 2)),
                invert2: dlg.bool("inv2", false),
                blend_mode: bm,
                opacity: (dlg.float("opacity", 100.0) / 100.0) as f32,
            };
            let (_, out) = apply_calculations(surface, p);
            *surface = out;
            true
        }
        _ => false,
    }
}
