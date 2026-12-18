//! Declarative schema for all 61+ Adobe Photoshop 27.2.0 & Russet dialogs.
//!
//! Each native OS shell (macOS AppKit `NSPanel`, Windows Win32 modeless `HWND`, Linux GTK4
//! `GtkWindow`) implements ONE generic `DialogRenderer` that reads `DialogSpec` and produces
//! genuine, movable, non-blocking native OS controls with live canvas preview.

use std::collections::BTreeMap;

use crate::interactive_studios::{
    CurvesStudioState, GradientEditorState, Histogram256, InteractiveCanvasKind, LevelsStudioState,
};
use russet_core::{GradientInterpolationMethod, PixelDepth, Surface};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_imaging::{
    black_and_white_calibrated, box_blur, brightness_contrast, build_levels_lut8, channel_mixer,
    color_balance, curves, dust_and_scratches, emboss, exposure, find_edges, gradient_map,
    hue_saturation, levels, median, oil_paint, polar_coordinates, radial_blur_zoom, reduce_noise,
    ripple, selective_color, smart_blur, zigzag, BlackWhiteWeights, ColorBalanceParams,
    ColorBalanceTriplet, HueSatValues, HueSaturationParams, LevelsChannel, OilPaintParams,
    PolarMode, ReduceNoiseParams, RippleSize, SmartBlurMode, SmartBlurQuality, SphereMode,
    ZigZagStyle,
};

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
    WorkflowGuide,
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
        Self::WorkflowGuide,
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
}

impl ActiveDialogState {
    pub fn open(kind: DialogKind) -> Self {
        let spec = build_dialog_spec(kind);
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
        Self {
            preview_enabled: spec.previewable,
            spec,
            values,
            curves_studio: CurvesStudioState::default(),
            levels_studio: LevelsStudioState::default(),
            gradient_studio: GradientEditorState::default(),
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
            width: 380.0,
            previewable: false,
            controls: vec![
                int_field("width", "Width", 1, 30000, 1920, "px"),
                int_field("height", "Height", 1, 30000, 1080, "px"),
                toggle("constrain", "Constrain Proportions", true),
                dropdown(
                    "resample",
                    "Resample",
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
            width: 380.0,
            previewable: false,
            controls: vec![
                int_field("width", "Width", 1, 30000, 1920, "px"),
                int_field("height", "Height", 1, 30000, 1080, "px"),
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
            width: 360.0,
            previewable: true,
            controls: vec![
                slider("brightness", "Brightness", -150.0, 150.0, 0.0, "", 0),
                slider("contrast", "Contrast", -50.0, 100.0, 0.0, "", 0),
                toggle("legacy", "Use Legacy", false),
            ],
        },
        DialogKind::Exposure => DialogSpec {
            kind,
            title: "Exposure",
            ok_label: "OK",
            width: 360.0,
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
            width: 360.0,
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
            width: 380.0,
            previewable: true,
            controls: vec![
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
            width: 380.0,
            previewable: true,
            controls: vec![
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
            width: 380.0,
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
            width: 360.0,
            previewable: true,
            controls: vec![
                ColorRgb {
                    key: "rgb",
                    label: "Filter Color",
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
            width: 380.0,
            previewable: true,
            controls: vec![
                slider("red", "Red", -200.0, 200.0, 40.0, "%", 0),
                slider("green", "Green", -200.0, 200.0, 40.0, "%", 0),
                slider("blue", "Blue", -200.0, 200.0, 20.0, "%", 0),
                slider("constant", "Constant", -200.0, 200.0, 0.0, "%", 0),
                toggle("monochrome", "Monochrome", true),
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
            width: 360.0,
            previewable: true,
            controls: vec![
                int_field("amount", "Amount", 1, 100, 15, ""),
                dropdown("method", "Blur Method", &["Spin", "Zoom"], 1),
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
            width: 440.0,
            previewable: false,
            controls: vec![
                dropdown(
                    "engine_mode",
                    "Imaging Engine Mode",
                    &["Photoshop 27.2 Calibrated", "Native / Legacy"],
                    0,
                ),
                toggle("show_global_menu", "Show Global OS Menu Bar", true),
                toggle("show_in_app_menu", "Show In-App Menu Bar", false),
                toggle("scrubby_zoom", "Scrubby Zoom", true),
                toggle("open_as_tabs", "Open Documents as Tabs", true),
                int_field("history_states", "History States", 10, 1000, 50, ""),
                int_field("grid_spacing", "Gridline Every", 8, 512, 64, "px"),
            ],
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
                    &["PNG", "JPEG", "TIFF", "WebP", "PSD"],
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
            title: "Russet Help Center (Offline)",
            ok_label: "Close",
            width: 520.0,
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
                        "Native OS Workspace & Dual Menu Bars",
                        "Adobe Photoshop 27.2 Modifier Keys, Cursors & Marching Ants",
                        "Work with Layers, Blend Modes & Layer Styles",
                        "Selections, Quick Mask & Select and Mask",
                        "Calibrated Reduce Noise & Solid/Noise Gradients",
                        "Adobe Photoshop .atn Actions & Automation APIs",
                        "File Formats, Camera RAW & Photato Interchange",
                        "Movable About Card & Diagnostics",
                    ],
                    default: 0,
                },
                DialogControl::Separator,
                DialogControl::InfoText {
                    text: "Hold Space to pan, Space+Cmd/Ctrl for Scrubby Zoom, Option/Alt while painting for Eyedropper, [ / ] for brush size, Shift+[ / ] for hardness.",
                },
                DialogControl::InfoText {
                    text: "Use Window > Menu Bars to toggle Global OS Menu Bar and/or In-App Menu Bar (at least one always stays active).",
                },
                DialogControl::InfoText {
                    text: "All 718 Photoshop 27.2.0 local commands, 65 tools, .atn Actions, Camera RAW, and .photato/.psd/.psb interchange are built in.",
                },
            ],
        },
        DialogKind::WorkflowGuide => DialogSpec {
            kind,
            title: "Workflow Guide (Interactive Lessons)",
            ok_label: "Done",
            width: 500.0,
            previewable: false,
            controls: vec![
                DialogControl::Dropdown {
                    key: "lesson",
                    label: "Guided Lesson",
                    options: &[
                        "1. Non-Destructive Retouch & Color Grade",
                        "2. Precision Selection & Marching Ants",
                        "3. Multi-Document Floating Workspace",
                        "4. Photoshop .atn Actions & Batch Processing",
                    ],
                    default: 0,
                },
                DialogControl::Separator,
                DialogControl::InfoText {
                    text: "Step 1: Duplicate base layer (Cmd/Ctrl+J) so original pixels stay untouched.",
                },
                DialogControl::InfoText {
                    text: "Step 2: Apply calibrated Reduce Noise, Levels/Curves, or Unsharp Mask with live Preview.",
                },
                DialogControl::InfoText {
                    text: "Step 3: Press \\ for Quick Compare or save as .photato / .psd for lossless interchange.",
                },
            ],
        },
        DialogKind::WelcomeTour => DialogSpec {
            kind,
            title: "Welcome to Russet - Onboarding Tour",
            ok_label: "Start Editing",
            width: 520.0,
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
                    text: "Native OS UI: macOS AppKit, Windows Win32/Fluent Dark, Linux GTK4/libadwaita (zero Electron, zero WebView).",
                },
                DialogControl::InfoText {
                    text: "Every tool updates its cursor on hover and acts on the very first click with 60fps marching ants.",
                },
                DialogControl::InfoText {
                    text: "Press Cmd/Ctrl+N for New Document or Cmd/Ctrl+O to open PSD, PSB, Camera RAW, PNG, JPEG, TIFF, JXL, EXR, or .photato.",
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
                        "Browse & Run Plugin (.8bf / .plugin / UXP manifest.json / .jsx)",
                        "Rescan Standard Plugin Folders",
                    ],
                    default: 0,
                },
                DialogControl::InfoText {
                    text: "Standard folders: ~/Library/Application Support/Russet/Plugins, ~/.russet/plugins, %APPDATA%/Russet/Plugins.",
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
        // Remaining specialized dialogs all get clean movable native parameter panels
        other => {
            let (title, previewable) = match other {
                DialogKind::BatchProcessor => ("Batch Image Processor", false),
                DialogKind::ApplyImage => ("Apply Image", true),
                DialogKind::ContentAwareFill => ("Content-Aware Fill", true),
                DialogKind::Trim => ("Trim", false),
                DialogKind::ColorLookup => ("Color Lookup", true),
                DialogKind::ShadowsHighlights => ("Shadows/Highlights", true),
                DialogKind::LensBlur => ("Lens Blur", true),
                DialogKind::FieldBlur => ("Field Blur", true),
                DialogKind::IrisBlur => ("Iris Blur", true),
                DialogKind::TiltShiftBlur => ("Tilt-Shift Blur", true),
                DialogKind::SmartSharpen => ("Smart Sharpen", true),
                DialogKind::ColorHalftone => ("Color Halftone", true),
                DialogKind::Crystallize => ("Crystallize", true),
                DialogKind::Pointillize => ("Pointillize", true),
                DialogKind::Wave => ("Wave", true),
                DialogKind::Displace => ("Displace", true),
                DialogKind::Liquify => ("Liquify", true),
                DialogKind::ColorRange => ("Color Range", false),
                DialogKind::SelectAndMask => ("Select and Mask", false),
                DialogKind::LayerStyle => ("Layer Style", true),
                DialogKind::ScaleEffects => ("Scale Effects", false),
                DialogKind::FadeLastOp => ("Fade Last Operation", true),
                DialogKind::FindReplaceText => ("Find and Replace Text", false),
                DialogKind::WarpText => ("Warp Text", false),
                DialogKind::NewGuideLayout => ("New Guide Layout", false),
                DialogKind::SaveSelection => ("Save Selection", false),
                DialogKind::LoadSelection => ("Load Selection", false),
                DialogKind::Calculations => ("Calculations", false),
                DialogKind::Trap => ("Trap", false),
                DialogKind::CameraRaw => ("Camera Raw Filter", true),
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
            let params = HueSaturationParams {
                colorize: dlg.bool("colorize", false),
                master: HueSatValues {
                    hue: dlg.float("hue", 0.0).round() as i32,
                    saturation: dlg.float("saturation", 0.0).round() as i32,
                    lightness: dlg.float("lightness", 0.0).round() as i32,
                },
                ..Default::default()
            };
            *surface = hue_saturation(surface, &params);
            true
        }
        DialogKind::ColorBalance => {
            let p = ColorBalanceParams {
                midtones: ColorBalanceTriplet {
                    cyan_red: dlg.float("cyan_red", 0.0).round() as i32,
                    magenta_green: dlg.float("magenta_green", 0.0).round() as i32,
                    yellow_blue: dlg.float("yellow_blue", 0.0).round() as i32,
                },
                preserve_luminosity: dlg.bool("preserve_luminosity", true),
                ..Default::default()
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
            let r = dlg.float("red", 40.0);
            let g = dlg.float("green", 40.0);
            let b = dlg.float("blue", 20.0);
            let c = dlg.float("constant", 0.0);
            *surface = channel_mixer(
                surface,
                [[r, g, b, c], [r, g, b, c], [r, g, b, c]],
                dlg.bool("monochrome", true),
            );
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
            *surface = radial_blur_zoom(
                surface,
                dlg.int("amount", 15).clamp(1, 100) as f64,
                0.5,
                0.5,
            );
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
        _ => false,
    }
}
