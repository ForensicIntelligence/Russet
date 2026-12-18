//! Complete Adobe Photoshop 27.2.0 65-tool enum, 21 tool groups, input/modifier events,
//! cursor/badge descriptors, and shared tool option structs.

use russet_core::{BlendMode, GradientInterpolationMethod};
use serde::{Deserialize, Serialize};

/// All 65 Adobe Photoshop 27.2.0 tools grouped identically to Photato & PS 27.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ActiveTool {
    // 1. Move / Artboard (V)
    Move,
    Artboard,
    // 2. Marquee (M)
    Marquee,
    EllipticalMarquee,
    RowMarquee,
    ColumnMarquee,
    // 3. Lasso (L)
    Lasso,
    PolygonLasso,
    MagneticLasso,
    // 4. Smart Selection (W)
    ObjectSelection,
    QuickSelection,
    MagicWand,
    // 5. Crop / Slice (C)
    Crop,
    PerspectiveCrop,
    Slice,
    SliceSelect,
    // 6. Frame (K)
    Frame,
    // 7. Eyedropper / Measurement (I)
    Eyedropper,
    ColorSampler,
    Ruler,
    Note,
    Count,
    // 8. Healing / Retouch (J)
    SpotHealing,
    Remove,
    HealingBrush,
    Patch,
    ContentAwareMove,
    RedEye,
    // 9. Painting (B)
    Brush,
    Pencil,
    ColorReplacement,
    MixerBrush,
    // 10. Clone / Stamp (S)
    CloneStamp,
    PatternStamp,
    // 11. History Brush (Y)
    HistoryBrush,
    ArtHistoryBrush,
    // 12. Erasers (E)
    Eraser,
    BackgroundEraser,
    MagicEraser,
    // 13. Gradient / Fill (G)
    Gradient,
    PaintBucket,
    // 14. Focus
    BlurBrush,
    SharpenBrush,
    SmudgeBrush,
    // 15. Toning (O)
    Dodge,
    Burn,
    Sponge,
    // 16. Pen (P)
    Pen,
    FreeformPen,
    CurvaturePen,
    // 17. Type (T)
    HorizontalType,
    VerticalType,
    TypeMask,
    // 18. Path Selection (A)
    PathSelection,
    DirectSelection,
    // 19. Shapes (U)
    Rectangle,
    Ellipse,
    Triangle,
    Polygon,
    Star,
    Line,
    CustomShape,
    // 20. Navigation (H / R)
    Hand,
    RotateView,
    // 21. Zoom (Z)
    Zoom,
}

impl ActiveTool {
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

    /// Short SF Symbol name for native macOS AppKit toolbar rendering (plus ASCII glyph fallback).
    pub fn sf_symbol(self) -> &'static str {
        match self {
            Self::Move => "arrow.up.and.down.and.arrow.left.and.right",
            Self::Artboard => "rectangle.dashed.and.paperclip",
            Self::Marquee => "rectangle.dashed",
            Self::EllipticalMarquee => "circle.dashed",
            Self::RowMarquee => "minus",
            Self::ColumnMarquee => "line.diagonal",
            Self::Lasso | Self::PolygonLasso | Self::MagneticLasso => "lasso",
            Self::ObjectSelection | Self::QuickSelection | Self::MagicWand => "wand.and.stars",
            Self::Crop | Self::PerspectiveCrop => "crop",
            Self::Slice | Self::SliceSelect => "scissors",
            Self::Frame => "viewfinder",
            Self::Eyedropper | Self::ColorSampler => "eyedropper",
            Self::Ruler => "ruler",
            Self::Note => "note.text",
            Self::Count => "number.circle",
            Self::SpotHealing
            | Self::Remove
            | Self::HealingBrush
            | Self::Patch
            | Self::ContentAwareMove => "bandage",
            Self::RedEye => "eye",
            Self::Brush | Self::ColorReplacement | Self::MixerBrush => "paintbrush.pointed",
            Self::Pencil => "pencil",
            Self::CloneStamp | Self::PatternStamp => "stamp",
            Self::HistoryBrush | Self::ArtHistoryBrush => "clock.arrow.circlepath",
            Self::Eraser | Self::BackgroundEraser | Self::MagicEraser => "eraser",
            Self::Gradient => "square.righthalf.filled",
            Self::PaintBucket => "drop.fill",
            Self::BlurBrush => "drop",
            Self::SharpenBrush => "triangle",
            Self::SmudgeBrush => "hand.point.up.left",
            Self::Dodge => "sun.max",
            Self::Burn => "flame",
            Self::Sponge => "circle.lefthalf.filled",
            Self::Pen | Self::FreeformPen | Self::CurvaturePen => "pencil.tip",
            Self::HorizontalType | Self::VerticalType | Self::TypeMask => "textformat",
            Self::PathSelection | Self::DirectSelection => "cursorarrow",
            Self::Rectangle => "rectangle",
            Self::Ellipse => "circle",
            Self::Triangle => "triangle",
            Self::Polygon => "hexagon",
            Self::Star => "star",
            Self::Line => "line.diagonal",
            Self::CustomShape => "sparkle",
            Self::Hand => "hand.raised",
            Self::RotateView => "arrow.clockwise",
            Self::Zoom => "magnifyingglass",
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            Self::Move | Self::Artboard => "V",
            Self::Marquee | Self::EllipticalMarquee => "M",
            Self::RowMarquee | Self::ColumnMarquee => "",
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
            Self::BlurBrush | Self::SharpenBrush | Self::SmudgeBrush => "",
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
        }
    }

    pub fn is_brush_tool(self) -> bool {
        matches!(
            self,
            Self::Brush
                | Self::Pencil
                | Self::ColorReplacement
                | Self::MixerBrush
                | Self::Eraser
                | Self::BackgroundEraser
                | Self::CloneStamp
                | Self::PatternStamp
                | Self::HistoryBrush
                | Self::ArtHistoryBrush
                | Self::SpotHealing
                | Self::Remove
                | Self::HealingBrush
                | Self::RedEye
                | Self::BlurBrush
                | Self::SharpenBrush
                | Self::SmudgeBrush
                | Self::Dodge
                | Self::Burn
                | Self::Sponge
        )
    }

    pub fn is_selection_tool(self) -> bool {
        matches!(
            self,
            Self::Marquee
                | Self::EllipticalMarquee
                | Self::RowMarquee
                | Self::ColumnMarquee
                | Self::Lasso
                | Self::PolygonLasso
                | Self::MagneticLasso
                | Self::ObjectSelection
                | Self::QuickSelection
                | Self::MagicWand
        )
    }

    pub fn supports_temp_eyedropper(self) -> bool {
        matches!(
            self,
            Self::Brush
                | Self::Pencil
                | Self::ColorReplacement
                | Self::MixerBrush
                | Self::Gradient
                | Self::PaintBucket
        )
    }
}

/// Platform-independent modifier state (mapped from NSEvent, Win32 GetKeyState, or GdkModifierType).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub alt: bool,
    pub cmd: bool,
    pub ctrl: bool,
    pub space: bool,
    pub caps_lock: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
}

/// Platform-independent key codes for Adobe Photoshop shortcuts & tool modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyCode {
    Char(char),
    Enter,
    Escape,
    Tab,
    Space,
    Backspace,
    Delete,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    OpenBracket,
    CloseBracket,
    Plus,
    Minus,
    Semicolon,
    Quote,
}

/// Semantic Adobe Photoshop 27.2 cursor requested by `RussetSession` for native OS shells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CursorKind {
    #[default]
    Default,
    /// Iconic Photoshop open-center high-contrast precision gunsight (Marquee, Shapes, Gradient, CapsLock Brush).
    Crosshair,
    /// Move Tool black/white pointer + 4-way cross badge.
    Move,
    /// Move Tool + Option/Alt (or Cmd+Option): Photoshop double-arrow duplicate cursor.
    MoveDuplicate,
    /// Hovering inside an existing selection with Marquee/Lasso: arrow + dashed selection box.
    SelectionMove,
    /// Cmd + hovering inside a selection: arrow + scissors (cut & move pixels).
    SelectionCutMove,
    /// Lasso rope cursor.
    Lasso,
    /// Polygonal / Magnetic Lasso cursor.
    PolygonLasso,
    /// Polygonal Lasso hovering near starting vertex (`○` close loop).
    PolygonLassoClose,
    /// Magic Wand with sparkle tip.
    MagicWand,
    /// Quick Selection brush with `+` center.
    QuickSelectPlus,
    /// Quick Selection brush with `−` center (Option/Alt).
    QuickSelectMinus,
    /// Crop interlocking brackets.
    Crop,
    /// Curved double-arrow rotate outside crop/transform corners.
    CropRotate,
    /// Open grabbing hand (Hand tool / Space hold).
    OpenHand,
    /// Closed grabbing hand (dragging pan / Space-reposition).
    ClosedHand,
    /// Magnifying glass with `+` inside lens.
    ZoomIn,
    /// Magnifying glass with `−` inside lens (Option/Alt).
    ZoomOut,
    /// I-Beam text cursor.
    Text,
    /// Eyedropper pipette (foreground).
    Eyedropper,
    /// Eyedropper pipette + BG swatch (Option/Alt).
    EyedropperBg,
    /// Color Sampler pipette + crosshair.
    ColorSampler,
    /// Ruler measurement tool.
    Ruler,
    /// Clone Stamp / Healing Brush Option-hold target gunsight (`⊕`).
    CloneTarget,
    /// Paint Bucket tilted bucket.
    PaintBucket,
    /// Pen / Curvature Pen fountain nib.
    Pen,
    /// Rotate View compass cursor.
    Rotate,
    ResizeNWSE,
    ResizeNESW,
    ResizeEW,
    ResizeNS,
}

/// Small Adobe Photoshop modifier badge rendered next to the pointer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CursorBadge {
    #[default]
    None,
    Add,
    Subtract,
    Intersect,
    Duplicate,
    SampleColor,
    CloneSource,
    CloseLoop,
    Constrain,
    Center,
    Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionCombineMode {
    New,
    Add,
    Subtract,
    Intersect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenMode {
    Standard,
    FullWithMenuBar,
    FullScreen,
}

impl ScreenMode {
    pub fn next(self) -> Self {
        match self {
            Self::Standard => Self::FullWithMenuBar,
            Self::FullWithMenuBar => Self::FullScreen,
            Self::FullScreen => Self::Standard,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard Screen Mode",
            Self::FullWithMenuBar => "Full Screen Mode With Menu Bar",
            Self::FullScreen => "Full Screen Mode",
        }
    }
}

#[derive(Debug, Clone)]
pub struct BrushOptions {
    pub size: f32,
    pub hardness: f32,
    pub opacity: f32,
    pub flow: f32,
    pub spacing: f32,
    pub blend_mode: BlendMode,
    /// `0` = Point Sample, `1` = 3×3, `2` = 5×5, `3` = 11×11, `4` = 31×31, `5` = 51×51, `6` = 101×101.
    pub eyedropper_sample_size: usize,
    /// Brush stroke smoothing `0.0..=1.0`.
    pub smoothing: f32,
    /// Brush tip angle in degrees `-180..=180`.
    pub angle_deg: f32,
    /// Live Brush Symmetry: `0` = Off, `1` = Vertical, `2` = Horizontal, `3` = Dual Axis, `4` = Radial 4.
    pub symmetry_mode: u8,
    /// Clone / Healing Stamp Aligned sampling.
    pub clone_aligned: bool,
    /// Sample All Layers (Clone/Healing/Wand/Eyedropper).
    pub sample_all_layers: bool,
    /// Dodge/Burn tonal range: `0` = Shadows, `1` = Midtones, `2` = Highlights.
    pub dodge_burn_range: u8,
    /// Dodge/Burn exposure `0.01..=1.0`.
    pub dodge_burn_exposure: f32,
}

impl Default for BrushOptions {
    fn default() -> Self {
        Self {
            size: 24.0,
            hardness: 0.85,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.25,
            blend_mode: BlendMode::Normal,
            eyedropper_sample_size: 0,
            smoothing: 0.0,
            angle_deg: 0.0,
            symmetry_mode: 0,
            clone_aligned: true,
            sample_all_layers: false,
            dodge_burn_range: 1,
            dodge_burn_exposure: 0.5,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SelectionOptions {
    pub combine: SelectionCombineMode,
    pub feather_px: f32,
    pub anti_alias: bool,
    pub tolerance: u8,
    pub contiguous: bool,
    pub sample_all_layers: bool,
    /// Marquee style: `0` = Normal, `1` = Fixed Ratio, `2` = Fixed Size.
    pub marquee_style: u8,
    pub fixed_w: f32,
    pub fixed_h: f32,
}

impl Default for SelectionOptions {
    fn default() -> Self {
        Self {
            combine: SelectionCombineMode::New,
            feather_px: 0.0,
            anti_alias: true,
            tolerance: 32,
            contiguous: true,
            sample_all_layers: false,
            marquee_style: 0,
            fixed_w: 1.0,
            fixed_h: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientStyleUi {
    Linear,
    Radial,
    Angle,
    Reflected,
    Diamond,
}

#[derive(Debug, Clone)]
pub struct GradientOptions {
    pub style: GradientStyleUi,
    pub method: GradientInterpolationMethod,
    pub reverse: bool,
    pub dither: bool,
    pub transparency: bool,
    pub foreground_to_transparent: bool,
    pub opacity: f32,
    pub smoothness: f64,
    pub blend_mode: BlendMode,
}

impl Default for GradientOptions {
    fn default() -> Self {
        Self {
            style: GradientStyleUi::Linear,
            method: GradientInterpolationMethod::Perceptual,
            reverse: false,
            dither: true,
            transparency: true,
            foreground_to_transparent: false,
            opacity: 1.0,
            smoothness: 1.0,
            blend_mode: BlendMode::Normal,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ShapeOptions {
    pub fill_enabled: bool,
    pub stroke_enabled: bool,
    pub stroke_color: [u8; 3],
    pub stroke_width: f32,
    pub polygon_sides: usize,
}

impl Default for ShapeOptions {
    fn default() -> Self {
        Self {
            fill_enabled: true,
            stroke_enabled: false,
            stroke_color: [255, 255, 255],
            stroke_width: 2.0,
            polygon_sides: 5,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TypeOptions {
    pub text: String,
    pub font_family: String,
    pub size_pt: f32,
    pub bold: bool,
    pub italic: bool,
    /// `0` = Left, `1` = Center, `2` = Right.
    pub align: u8,
}

impl Default for TypeOptions {
    fn default() -> Self {
        Self {
            text: "Russet".to_string(),
            font_family: "Helvetica Neue".to_string(),
            size_pt: 48.0,
            bold: false,
            italic: false,
            align: 0,
        }
    }
}
