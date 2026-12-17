//! Color models, bit depths, pixel types, and all 27 Photoshop 2026 (27.2.0) blend modes.

/// Document color mode matching Photoshop 2026 & Photato Build 1089 (all 8 modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorMode {
    Rgb,
    Grayscale,
    Cmyk,
    Lab,
    Multichannel,
    Duotone,
    Indexed,
    Bitmap,
}

impl ColorMode {
    /// Number of color (non-alpha) channels stored in native mode buffers.
    #[inline]
    pub const fn color_channels(self) -> usize {
        match self {
            Self::Rgb | Self::Lab | Self::Multichannel => 3,
            Self::Grayscale | Self::Duotone | Self::Indexed | Self::Bitmap => 1,
            Self::Cmyk => 4,
        }
    }
}

/// Bit depth per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelDepth {
    /// 8-bit unsigned integer (`0..=255`).
    U8,
    /// 16-bit unsigned integer (`0..=65535` stored; Photoshop working grid is `0..=32768`).
    U16,
    /// 32-bit IEEE 754 float (unclamped linear HDR or sRGB).
    F32,
}

impl PixelDepth {
    /// Working-grid integer maximum for `U8` (`255`) and `U16` (`32768`).
    #[inline]
    pub const fn working_max(self) -> i32 {
        match self {
            Self::U8 => 255,
            Self::U16 => 32_768,
            Self::F32 => 1,
        }
    }

    /// Bytes per single channel sample.
    #[inline]
    pub const fn bytes_per_sample(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::U16 => 2,
            Self::F32 => 4,
        }
    }
}

/// Transfer encoding for RGB surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorEncoding {
    SRgb,
    LinearRgb,
}

/// Photato/Russet calibration mode matching `X-Photato-Engine-Mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EngineMode {
    Photoshop2026Calibrated,
    Native,
}

/// Straight-alpha RGBA floating-point pixel (`0.0..=1.0` for bounded depths, unclamped for HDR `F32`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pixel {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Pixel {
    pub const CLEAR: Self = Self::new(0.0, 0.0, 0.0, 0.0);
    pub const TRANSPARENT_WHITE: Self = Self::new(1.0, 1.0, 1.0, 0.0);
    pub const WHITE: Self = Self::new(1.0, 1.0, 1.0, 1.0);
    pub const BLACK: Self = Self::new(0.0, 0.0, 0.0, 1.0);

    #[inline]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub fn from_rgba8(px: [u8; 4]) -> Self {
        Self {
            r: px[0] as f32 / 255.0,
            g: px[1] as f32 / 255.0,
            b: px[2] as f32 / 255.0,
            a: px[3] as f32 / 255.0,
        }
    }

    #[inline]
    pub fn to_rgba8(self) -> [u8; 4] {
        [
            (unit(self.r) * 255.0).round() as u8,
            (unit(self.g) * 255.0).round() as u8,
            (unit(self.b) * 255.0).round() as u8,
            (unit(self.a) * 255.0).round() as u8,
        ]
    }

    #[inline]
    pub fn from_rgba16(px: [u16; 4]) -> Self {
        Self {
            r: px[0] as f32 / 65_535.0,
            g: px[1] as f32 / 65_535.0,
            b: px[2] as f32 / 65_535.0,
            a: px[3] as f32 / 65_535.0,
        }
    }

    #[inline]
    pub fn to_rgba16(self) -> [u16; 4] {
        [
            (unit(self.r) * 65_535.0).round() as u16,
            (unit(self.g) * 65_535.0).round() as u16,
            (unit(self.b) * 65_535.0).round() as u16,
            (unit(self.a) * 65_535.0).round() as u16,
        ]
    }

    #[inline]
    pub fn is_finite(self) -> bool {
        self.r.is_finite() && self.g.is_finite() && self.b.is_finite() && self.a.is_finite()
    }

    #[inline]
    pub fn has_same_bits(self, other: Self) -> bool {
        self.r.to_bits() == other.r.to_bits()
            && self.g.to_bits() == other.g.to_bits()
            && self.b.to_bits() == other.b.to_bits()
            && self.a.to_bits() == other.a.to_bits()
    }
}

/// Clamps `v` into `0.0..=1.0`, mapping `NaN` to `0.0`.
#[inline]
pub fn unit(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, 1.0)
    }
}

/// Photoshop 27.2.0 integer working luma (`0.30 R + 0.59 G + 0.11 B` in Q15 fixed-point).
/// Verified bit-exact against `NormalLayerComposite.workingLuma`.
#[inline]
pub const fn ps_working_luma_int(r: i32, g: i32, b: i32) -> i32 {
    (r * 9_830 + g * 19_334 + b * 3_604 + 16_384) >> 15
}

/// Photoshop 27.2.0 HDR RGB32 working luma preserving negative and >1.0 values via FMA.
#[inline]
pub fn ps_working_luma_f32(p: Pixel) -> f32 {
    (p.g * 0.59f32)
        .mul_add(1.0, p.r * 0.30f32)
        .mul_add(1.0, p.b * 0.11f32)
}

/// Exact FMA luma matching Swift `(pixel.g * 0.59).addingProduct(pixel.r, 0.3).addingProduct(pixel.b, 0.11)`.
#[inline]
pub fn ps_working_luma_f32_exact(p: Pixel) -> f32 {
    let t = p.r.mul_add(0.3f32, p.g * 0.59f32);
    p.b.mul_add(0.11f32, t)
}

/// Converts normalized `0.0..=1.0` sample to Photoshop's integer working grid (`0..=255` for `U8`, `0..=32768` for `U16`).
#[inline]
pub fn ps_working_from_f32(value: f32, depth: PixelDepth) -> i32 {
    match depth {
        PixelDepth::U8 => (unit(value) * 255.0).round() as i32,
        PixelDepth::U16 => {
            let stored = (unit(value) * 65_535.0).round() as i32;
            (stored * 32_768 + 32_767) / 65_535
        }
        PixelDepth::F32 => (unit(value) * 255.0).round() as i32,
    }
}

/// Converts stored 16-bit integer sample (`0..=65535`) to Photoshop's 15-bit+1 working grid (`0..=32768`).
#[inline]
pub const fn ps_working_from_u16(stored: u16) -> i32 {
    ((stored as i32) * 32_768 + 32_767) / 65_535
}

/// Converts Photoshop's working-grid sample (`0..=32768`) back to stored 16-bit (`0..=65535`).
#[inline]
pub const fn ps_u16_from_working(work: i32) -> u16 {
    let clamped = if work < 0 {
        0
    } else if work > 32_768 {
        32_768
    } else {
        work
    };
    ((clamped * 65_535 + 16_384) / 32_768) as u16
}

/// Converts integer working-grid sample back to normalized `0.0..=1.0` float.
#[inline]
pub fn ps_normalized_from_working(value: i32, depth: PixelDepth) -> f32 {
    match depth {
        PixelDepth::U8 => (value.clamp(0, 255) as f32) / 255.0,
        PixelDepth::U16 => (ps_u16_from_working(value) as f32) / 65_535.0,
        PixelDepth::F32 => (value as f32) / 255.0,
    }
}

/// Converts opacity (`0.0..=1.0`) to Photoshop working-grid integer (`0..=255` for `U8`, `0..=32768` for `U16`).
#[inline]
pub fn ps_opacity_working(opacity: f32, depth: PixelDepth) -> i32 {
    let op8 = (((unit(opacity) as f64) * 255.0 + 0.5 + 1e-5).floor() as i32).clamp(0, 255);
    match depth {
        PixelDepth::U8 => op8,
        PixelDepth::U16 => (op8 * 32_768 + 127) / 255,
        PixelDepth::F32 => op8,
    }
}

/// Converts linear RGB component to sRGB transfer encoding.
#[inline]
pub fn linear_to_srgb(v: f32) -> f32 {
    let c = unit(v);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Converts sRGB-encoded component to linear RGB.
#[inline]
pub fn srgb_to_linear(v: f32) -> f32 {
    let c = unit(v);
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// All 27 Photoshop 2026 (27.2.0) blend modes in canonical Photoshop panel order.
/// Discriminant values (`0..=26`) are shared directly with `russet-gpu`'s WGSL shaders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum BlendMode {
    Normal = 0,
    Dissolve = 1,
    Darken = 2,
    Multiply = 3,
    ColorBurn = 4,
    LinearBurn = 5,
    DarkerColor = 6,
    Lighten = 7,
    Screen = 8,
    ColorDodge = 9,
    LinearDodge = 10,
    LighterColor = 11,
    Overlay = 12,
    SoftLight = 13,
    HardLight = 14,
    VividLight = 15,
    LinearLight = 16,
    PinLight = 17,
    HardMix = 18,
    Difference = 19,
    Exclusion = 20,
    Subtract = 21,
    Divide = 22,
    Hue = 23,
    Saturation = 24,
    Color = 25,
    Luminosity = 26,
}

impl BlendMode {
    /// Complete ordered list of all 27 Photoshop 2026 blend modes.
    pub const ALL: [Self; 27] = [
        Self::Normal,
        Self::Dissolve,
        Self::Darken,
        Self::Multiply,
        Self::ColorBurn,
        Self::LinearBurn,
        Self::DarkerColor,
        Self::Lighten,
        Self::Screen,
        Self::ColorDodge,
        Self::LinearDodge,
        Self::LighterColor,
        Self::Overlay,
        Self::SoftLight,
        Self::HardLight,
        Self::VividLight,
        Self::LinearLight,
        Self::PinLight,
        Self::HardMix,
        Self::Difference,
        Self::Exclusion,
        Self::Subtract,
        Self::Divide,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
    ];

    /// Canonical Photoshop UI display name.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Dissolve => "Dissolve",
            Self::Darken => "Darken",
            Self::Multiply => "Multiply",
            Self::ColorBurn => "Color Burn",
            Self::LinearBurn => "Linear Burn",
            Self::DarkerColor => "Darker Color",
            Self::Lighten => "Lighten",
            Self::Screen => "Screen",
            Self::ColorDodge => "Color Dodge",
            Self::LinearDodge => "Linear Dodge",
            Self::LighterColor => "Lighter Color",
            Self::Overlay => "Overlay",
            Self::SoftLight => "Soft Light",
            Self::HardLight => "Hard Light",
            Self::VividLight => "Vivid Light",
            Self::LinearLight => "Linear Light",
            Self::PinLight => "Pin Light",
            Self::HardMix => "Hard Mix",
            Self::Difference => "Difference",
            Self::Exclusion => "Exclusion",
            Self::Subtract => "Subtract",
            Self::Divide => "Divide",
            Self::Hue => "Hue",
            Self::Saturation => "Saturation",
            Self::Color => "Color",
            Self::Luminosity => "Luminosity",
        }
    }

    /// PSD 4-byte blend mode signature (`norm`, `mul `, `scrn`, etc.).
    pub const fn psd_key(self) -> [u8; 4] {
        match self {
            Self::Normal => *b"norm",
            Self::Dissolve => *b"diss",
            Self::Darken => *b"dark",
            Self::Multiply => *b"mul ",
            Self::ColorBurn => *b"idiv",
            Self::LinearBurn => *b"lbrn",
            Self::DarkerColor => *b"dkCl",
            Self::Lighten => *b"lite",
            Self::Screen => *b"scrn",
            Self::ColorDodge => *b"div ",
            Self::LinearDodge => *b"lddg",
            Self::LighterColor => *b"lgCl",
            Self::Overlay => *b"over",
            Self::SoftLight => *b"sLit",
            Self::HardLight => *b"hLit",
            Self::VividLight => *b"vLit",
            Self::LinearLight => *b"lLit",
            Self::PinLight => *b"pLit",
            Self::HardMix => *b"hMix",
            Self::Difference => *b"diff",
            Self::Exclusion => *b"smud",
            Self::Subtract => *b"fsub",
            Self::Divide => *b"fdiv",
            Self::Hue => *b"hue ",
            Self::Saturation => *b"sat ",
            Self::Color => *b"colr",
            Self::Luminosity => *b"lum ",
        }
    }

    /// Parses a PSD 4-byte blend key into a `BlendMode`.
    pub fn from_psd_key(key: [u8; 4]) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.psd_key() == key)
    }

    /// Parses a numeric WGSL discriminant (`0..=26`).
    pub fn from_u32(v: u32) -> Option<Self> {
        Self::ALL.get(v as usize).copied()
    }
}
