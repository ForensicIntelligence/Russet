//! Photoshop 2026 (`27.2.0`) calibrated gradient data structures shared across
//! Gradient Tool, Gradient Fill layers (`GdFl`), Gradient Overlay layer styles (`GrFl`),
//! Gradient Map adjustments (`GdMp`), and Vector Shape gradient fills.

/// All 5 Photoshop gradient geometry styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GradientStyleKind {
    #[default]
    Linear,
    Radial,
    Angle,
    Reflected,
    Diamond,
}

impl GradientStyleKind {
    pub const ALL: [Self; 5] = [
        Self::Linear,
        Self::Radial,
        Self::Angle,
        Self::Reflected,
        Self::Diamond,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Radial => "Radial",
            Self::Angle => "Angle",
            Self::Reflected => "Reflected",
            Self::Diamond => "Diamond",
        }
    }
}

/// Photoshop 2026 gradient interpolation method (`Classic`, `Perceptual`, `Linear`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GradientInterpolationMethod {
    /// Classic Photoshop `Intr = 4096` cubic Hermite Smoothness in working RGB.
    #[default]
    Classic,
    /// Perceptual Oklab interpolation for smooth luminance-preserving ramps.
    Perceptual,
    /// Physically linear-sRGB light interpolation.
    Linear,
}

impl GradientInterpolationMethod {
    pub const ALL: [Self; 3] = [Self::Classic, Self::Perceptual, Self::Linear];

    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic",
            Self::Perceptual => "Perceptual",
            Self::Linear => "Linear",
        }
    }
}

/// Single RGB color stop in a Photoshop gradient ramp.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientColorStop {
    /// Stop location in `0.0..=1.0` (corresponding to Photoshop `0..=4096`).
    pub location: f32,
    /// Midpoint bias in `0.05..=0.95` (Photoshop `5%..=95%`, default `0.50`).
    pub midpoint: f32,
    /// 8-bit sRGB color `[R, G, B]`.
    pub rgb: [u8; 3],
}

impl GradientColorStop {
    pub fn new(location: f32, rgb: [u8; 3]) -> Self {
        Self {
            location: location.clamp(0.0, 1.0),
            midpoint: 0.5,
            rgb,
        }
    }

    pub fn with_midpoint(location: f32, midpoint: f32, rgb: [u8; 3]) -> Self {
        Self {
            location: location.clamp(0.0, 1.0),
            midpoint: midpoint.clamp(0.05, 0.95),
            rgb,
        }
    }
}

/// Single opacity stop in a Photoshop gradient ramp.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientOpacityStop {
    /// Stop location in `0.0..=1.0`.
    pub location: f32,
    /// Midpoint bias in `0.05..=0.95` (default `0.50`).
    pub midpoint: f32,
    /// Opacity in `0.0..=1.0`.
    pub opacity: f32,
}

impl GradientOpacityStop {
    pub fn new(location: f32, opacity: f32) -> Self {
        Self {
            location: location.clamp(0.0, 1.0),
            midpoint: 0.5,
            opacity: opacity.clamp(0.0, 1.0),
        }
    }
}

/// Color model for Photoshop Noise-type Gradients (`RGB`, `HSB`, `Lab`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum NoiseColorModel {
    #[default]
    Rgb,
    Hsb,
    Lab,
}

/// Photoshop Noise-type Gradient specification (`Roughness`, `Color Model`, channel bounds,
/// `Restrict Colors`, `Add Transparency`, deterministic `seed`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseGradientSpec {
    /// Roughness percentage `0.0..=100.0` (controls frequency / detail of color bands).
    pub roughness: f32,
    pub color_model: NoiseColorModel,
    /// Lower channel bounds in `0.0..=1.0` for `[C0, C1, C2]`.
    pub min_channels: [f32; 3],
    /// Upper channel bounds in `0.0..=1.0` for `[C0, C1, C2]`.
    pub max_channels: [f32; 3],
    /// When `true`, limits oversaturated colors to preserve soft perceptual harmony.
    pub restrict_colors: bool,
    /// When `true`, adds a 4th independent noise channel modulating alpha transparency.
    pub add_transparency: bool,
    pub seed: u32,
}

impl Default for NoiseGradientSpec {
    fn default() -> Self {
        Self {
            roughness: 50.0,
            color_model: NoiseColorModel::Rgb,
            min_channels: [0.0, 0.0, 0.0],
            max_channels: [1.0, 1.0, 1.0],
            restrict_colors: false,
            add_transparency: false,
            seed: 42,
        }
    }
}

/// Complete Photoshop gradient ramp definition (multi-stop Solid OR procedural Noise gradient).
#[derive(Debug, Clone, PartialEq)]
pub struct GradientDefinition {
    pub name: String,
    pub color_stops: Vec<GradientColorStop>,
    pub opacity_stops: Vec<GradientOpacityStop>,
    /// Photoshop `Intr / 4096.0` smoothness (`1.0` = 100% default Photoshop cubic Hermite).
    pub smoothness: f32,
    pub method: GradientInterpolationMethod,
    /// When `Some`, renders as a Photoshop Noise-type Gradient instead of Solid stop ramp.
    pub noise: Option<NoiseGradientSpec>,
}

impl Default for GradientDefinition {
    fn default() -> Self {
        Self::two_color("Foreground to Background", [0, 0, 0], [255, 255, 255])
    }
}

impl GradientDefinition {
    pub fn two_color(name: impl Into<String>, start: [u8; 3], end: [u8; 3]) -> Self {
        Self {
            name: name.into(),
            color_stops: vec![
                GradientColorStop::new(0.0, start),
                GradientColorStop::new(1.0, end),
            ],
            opacity_stops: vec![
                GradientOpacityStop::new(0.0, 1.0),
                GradientOpacityStop::new(1.0, 1.0),
            ],
            smoothness: 1.0,
            method: GradientInterpolationMethod::Classic,
            noise: None,
        }
    }

    pub fn foreground_to_transparent(name: impl Into<String>, fg: [u8; 3]) -> Self {
        Self {
            name: name.into(),
            color_stops: vec![
                GradientColorStop::new(0.0, fg),
                GradientColorStop::new(1.0, fg),
            ],
            opacity_stops: vec![
                GradientOpacityStop::new(0.0, 1.0),
                GradientOpacityStop::new(1.0, 0.0),
            ],
            smoothness: 1.0,
            method: GradientInterpolationMethod::Classic,
            noise: None,
        }
    }

    pub fn noise(name: impl Into<String>, spec: NoiseGradientSpec) -> Self {
        Self {
            name: name.into(),
            color_stops: vec![
                GradientColorStop::new(0.0, [0, 0, 0]),
                GradientColorStop::new(1.0, [255, 255, 255]),
            ],
            opacity_stops: vec![
                GradientOpacityStop::new(0.0, 1.0),
                GradientOpacityStop::new(1.0, 1.0),
            ],
            smoothness: 1.0,
            method: GradientInterpolationMethod::Classic,
            noise: Some(spec),
        }
    }

    pub fn from_rgb_stops(name: impl Into<String>, stops: &[(f32, [u8; 3])]) -> Self {
        let color_stops = if stops.is_empty() {
            vec![
                GradientColorStop::new(0.0, [0, 0, 0]),
                GradientColorStop::new(1.0, [255, 255, 255]),
            ]
        } else {
            stops
                .iter()
                .map(|&(loc, rgb)| GradientColorStop::new(loc, rgb))
                .collect()
        };
        Self {
            name: name.into(),
            color_stops,
            opacity_stops: vec![
                GradientOpacityStop::new(0.0, 1.0),
                GradientOpacityStop::new(1.0, 1.0),
            ],
            smoothness: 1.0,
            method: GradientInterpolationMethod::Classic,
            noise: None,
        }
    }
}

/// Non-destructive Gradient Fill layer (`GdFl`) specification matching Photoshop 2026 & Photato.
#[derive(Debug, Clone, PartialEq)]
pub struct GradientFillSpec {
    pub gradient: GradientDefinition,
    pub style: GradientStyleKind,
    /// Counterclockwise angle in degrees from +X axis (Photoshop default `90°`).
    pub angle_degrees: f32,
    /// Scale percentage (`10.0..=150.0+`, default `100.0`).
    pub scale_percent: f32,
    /// Center offset X as a fraction of reference frame width (`0.0` = centered).
    pub offset_x: f32,
    /// Center offset Y as a fraction of reference frame height (`0.0` = centered).
    pub offset_y: f32,
    pub reverse: bool,
    pub dither: bool,
    pub align_with_layer: bool,
}

impl Default for GradientFillSpec {
    fn default() -> Self {
        Self {
            gradient: GradientDefinition::default(),
            style: GradientStyleKind::Linear,
            angle_degrees: 90.0,
            scale_percent: 100.0,
            offset_x: 0.0,
            offset_y: 0.0,
            reverse: false,
            dither: false,
            align_with_layer: true,
        }
    }
}
