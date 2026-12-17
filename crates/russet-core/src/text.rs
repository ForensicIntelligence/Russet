//! Non-destructive editable typography data model (`LayerContent::Text`) matching Photoshop `TySh`.

use crate::color::Pixel;

/// Horizontal paragraph alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlignment {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

impl TextAlignment {
    pub const ALL: [Self; 4] = [Self::Left, Self::Center, Self::Right, Self::Justify];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Center => "Center",
            Self::Right => "Right",
            Self::Justify => "Justify",
        }
    }
}

/// Photoshop Warp Text preset styles matching `TySh` `warpStyle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextWarpStyle {
    #[default]
    None,
    Arc,
    ArcLower,
    ArcUpper,
    Arch,
    Bulge,
    ShellLower,
    ShellUpper,
    Flag,
    Wave,
    Fish,
    Rise,
    Fisheye,
    Inflate,
    Squeeze,
    Twist,
}

impl TextWarpStyle {
    pub const ALL: [Self; 16] = [
        Self::None,
        Self::Arc,
        Self::ArcLower,
        Self::ArcUpper,
        Self::Arch,
        Self::Bulge,
        Self::ShellLower,
        Self::ShellUpper,
        Self::Flag,
        Self::Wave,
        Self::Fish,
        Self::Rise,
        Self::Fisheye,
        Self::Inflate,
        Self::Squeeze,
        Self::Twist,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Arc => "Arc",
            Self::ArcLower => "Arc Lower",
            Self::ArcUpper => "Arc Upper",
            Self::Arch => "Arch",
            Self::Bulge => "Bulge",
            Self::ShellLower => "Shell Lower",
            Self::ShellUpper => "Shell Upper",
            Self::Flag => "Flag",
            Self::Wave => "Wave",
            Self::Fish => "Fish",
            Self::Rise => "Rise",
            Self::Fisheye => "Fisheye",
            Self::Inflate => "Inflate",
            Self::Squeeze => "Squeeze",
            Self::Twist => "Twist",
        }
    }

    pub const fn psd_key(self) -> &'static str {
        match self {
            Self::None => "warpNone",
            Self::Arc => "warpArc",
            Self::ArcLower => "warpArcLower",
            Self::ArcUpper => "warpArcUpper",
            Self::Arch => "warpArch",
            Self::Bulge => "warpBulge",
            Self::ShellLower => "warpShellLower",
            Self::ShellUpper => "warpShellUpper",
            Self::Flag => "warpFlag",
            Self::Wave => "warpWave",
            Self::Fish => "warpFish",
            Self::Rise => "warpRise",
            Self::Fisheye => "warpFisheye",
            Self::Inflate => "warpInflate",
            Self::Squeeze => "warpSqueeze",
            Self::Twist => "warpTwist",
        }
    }

    pub fn from_psd_key(k: &str) -> Self {
        match k {
            "warpArc" => Self::Arc,
            "warpArcLower" => Self::ArcLower,
            "warpArcUpper" => Self::ArcUpper,
            "warpArch" => Self::Arch,
            "warpBulge" => Self::Bulge,
            "warpShellLower" => Self::ShellLower,
            "warpShellUpper" => Self::ShellUpper,
            "warpFlag" => Self::Flag,
            "warpWave" => Self::Wave,
            "warpFish" => Self::Fish,
            "warpRise" => Self::Rise,
            "warpFisheye" => Self::Fisheye,
            "warpInflate" => Self::Inflate,
            "warpSqueeze" => Self::Squeeze,
            "warpTwist" => Self::Twist,
            _ => Self::None,
        }
    }
}

/// Non-destructive warp envelope applied to a text layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextWarp {
    pub style: TextWarpStyle,
    /// `-100.0..=100.0` (percentage).
    pub bend: f32,
    /// `-100.0..=100.0` (percentage).
    pub horizontal_distortion: f32,
    /// `-100.0..=100.0` (percentage).
    pub vertical_distortion: f32,
    pub vertical_orientation: bool,
}

impl Default for TextWarp {
    fn default() -> Self {
        Self {
            style: TextWarpStyle::None,
            bend: 50.0,
            horizontal_distortion: 0.0,
            vertical_distortion: 0.0,
            vertical_orientation: false,
        }
    }
}

/// Complete editable typography payload for a live `LayerContent::Text` layer.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayerData {
    pub text: String,
    pub font_family: String,
    pub font_size_pt: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub all_caps: bool,
    pub color: Pixel,
    /// Letter tracking in 1/1000 em units (Photoshop Character panel `VA`).
    pub tracking: f32,
    /// Explicit line height in points (`None` = Auto `1.2 × font_size_pt`).
    pub leading: Option<f32>,
    /// Baseline shift in points.
    pub baseline_shift: f32,
    /// Horizontal scale factor (`1.0` = 100%).
    pub horizontal_scale: f32,
    /// Vertical scale factor (`1.0` = 100%).
    pub vertical_scale: f32,
    pub alignment: TextAlignment,
    /// Top-left anchor (or baseline anchor) in canvas coordinates.
    pub position: [f32; 2],
    /// Optional paragraph box size `[width, height]` (`None` = Point Text; `Some` = Area Text).
    pub box_size: Option<[f32; 2]>,
    pub warp: TextWarp,
    /// Optional polyline / flattened path to render text along a curve (`Type on a Path`).
    pub path_points: Option<Vec<[f32; 2]>>,
    pub anti_alias: bool,
}

impl Default for TextLayerData {
    fn default() -> Self {
        Self {
            text: "Lorem Ipsum".to_string(),
            font_family: "Helvetica".to_string(),
            font_size_pt: 48.0,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            all_caps: false,
            color: Pixel::BLACK,
            tracking: 0.0,
            leading: None,
            baseline_shift: 0.0,
            horizontal_scale: 1.0,
            vertical_scale: 1.0,
            alignment: TextAlignment::Left,
            position: [40.0, 80.0],
            box_size: None,
            warp: TextWarp::default(),
            path_points: None,
            anti_alias: true,
        }
    }
}

impl TextLayerData {
    pub fn new(
        text: impl Into<String>,
        font_family: impl Into<String>,
        font_size_pt: f32,
        color: Pixel,
        position: [f32; 2],
    ) -> Self {
        Self {
            text: text.into(),
            font_family: font_family.into(),
            font_size_pt: font_size_pt.max(1.0),
            color,
            position,
            ..Self::default()
        }
    }
}
