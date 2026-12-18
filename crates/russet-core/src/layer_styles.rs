//! Photoshop 2026 (27.2.0)-calibrated `lfx2` Layer Styles data model (all 10 styles).
//! Stored directly on `Layer::styles` for live non-destructive compositing and full PSD `lfx2` I/O.

use crate::color::BlendMode;
use crate::surface::Surface;

/// Drop Shadow `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropShadowStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub color: [u8; 3],
    pub opacity: f32,
    pub angle_degrees: f64,
    pub use_global_light: bool,
    pub distance: f64,
    pub spread_percent: f64,
    pub size: f64,
    pub layer_knocks_out_shadow: bool,
}

impl Default for DropShadowStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Multiply,
            color: [0, 0, 0],
            opacity: 0.75,
            angle_degrees: 120.0,
            use_global_light: false,
            distance: 5.0,
            spread_percent: 0.0,
            size: 5.0,
            layer_knocks_out_shadow: true,
        }
    }
}

/// Inner Shadow `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InnerShadowStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub color: [u8; 3],
    pub opacity: f32,
    pub angle_degrees: f64,
    pub use_global_light: bool,
    pub distance: f64,
    pub choke_percent: f64,
    pub size: f64,
}

impl Default for InnerShadowStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Multiply,
            color: [0, 0, 0],
            opacity: 0.75,
            angle_degrees: 120.0,
            use_global_light: false,
            distance: 5.0,
            choke_percent: 0.0,
            size: 5.0,
        }
    }
}

/// Outer Glow `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OuterGlowStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub color: [u8; 3],
    pub opacity: f32,
    pub spread_percent: f64,
    pub size: f64,
    pub precise_technique: bool,
    pub range: f64,
}

impl Default for OuterGlowStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Screen,
            color: [255, 255, 190],
            opacity: 0.75,
            spread_percent: 0.0,
            size: 5.0,
            precise_technique: false,
            range: 0.5,
        }
    }
}

/// Color Overlay `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorOverlayStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub color: [u8; 3],
    pub opacity: f32,
}

impl Default for ColorOverlayStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Normal,
            color: [255, 0, 0],
            opacity: 1.0,
        }
    }
}

/// Stroke position (`Outside`, `Inside`, `Center`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrokePosition {
    Outside,
    Inside,
    Center,
}

/// Stroke `lfx2` effect specification.
#[derive(Debug, Clone, PartialEq)]
pub struct StrokeStyle {
    pub enabled: bool,
    pub size: u32,
    pub position: StrokePosition,
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub color: [u8; 3],
    pub gradient: Option<GradientOverlayStyle>,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            size: 3,
            position: StrokePosition::Outside,
            blend_mode: BlendMode::Normal,
            opacity: 1.0,
            color: [0, 0, 0],
            gradient: None,
        }
    }
}

/// Bevel & Emboss style matching Photoshop `lfx2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BevelStyle {
    OuterBevel,
    InnerBevel,
    Emboss,
    PillowEmboss,
}

/// Bevel & Emboss technique matching Photoshop `lfx2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BevelTechnique {
    Smooth,
    ChiselHard,
    ChiselSoft,
}

/// Bevel & Emboss `lfx2` effect specification (exact PS 27.2.0 8-bit light vector quantization).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BevelEmbossStyle {
    pub enabled: bool,
    pub style: BevelStyle,
    pub technique: BevelTechnique,
    pub depth_percent: f64,
    pub direction_up: bool,
    pub size: f64,
    pub soften: f64,
    pub angle_degrees: f64,
    pub altitude_degrees: f64,
    pub use_global_light: bool,
    pub highlight_mode: BlendMode,
    pub highlight_color: [u8; 3],
    pub highlight_opacity: f32,
    pub shadow_mode: BlendMode,
    pub shadow_color: [u8; 3],
    pub shadow_opacity: f32,
}

impl Default for BevelEmbossStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            style: BevelStyle::InnerBevel,
            technique: BevelTechnique::Smooth,
            depth_percent: 100.0,
            direction_up: true,
            size: 5.0,
            soften: 0.0,
            angle_degrees: 120.0,
            altitude_degrees: 30.0,
            use_global_light: true,
            highlight_mode: BlendMode::Screen,
            highlight_color: [255, 255, 255],
            highlight_opacity: 0.5,
            shadow_mode: BlendMode::Multiply,
            shadow_color: [0, 0, 0],
            shadow_opacity: 0.5,
        }
    }
}

/// Inner Glow `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InnerGlowStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub color: [u8; 3],
    pub opacity: f32,
    pub choke_percent: f64,
    pub size: f64,
    pub source_center: bool,
    pub range: f64,
}

impl Default for InnerGlowStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Screen,
            color: [255, 255, 190],
            opacity: 0.75,
            choke_percent: 0.0,
            size: 5.0,
            source_center: false,
            range: 0.5,
        }
    }
}

/// Satin `lfx2` effect specification.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SatinStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub color: [u8; 3],
    pub opacity: f32,
    pub angle_degrees: f64,
    pub distance: f64,
    pub size: f64,
    pub invert: bool,
}

impl Default for SatinStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Multiply,
            color: [0, 0, 0],
            opacity: 0.5,
            angle_degrees: 19.0,
            distance: 11.0,
            size: 14.0,
            invert: true,
        }
    }
}

/// Gradient Overlay style matching Photoshop `lfx2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientOverlayKind {
    Linear,
    Radial,
    Angle,
    Reflected,
    Diamond,
}

/// Gradient Overlay `lfx2` effect specification.
#[derive(Debug, Clone, PartialEq)]
pub struct GradientOverlayStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub style: GradientOverlayKind,
    pub angle_degrees: f64,
    pub scale_percent: f64,
    pub reverse: bool,
    /// `(position 0..=1, [r, g, b, a])`
    pub stops: Vec<(f64, [u8; 4])>,
}

impl Default for GradientOverlayStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Normal,
            opacity: 1.0,
            style: GradientOverlayKind::Linear,
            angle_degrees: 90.0,
            scale_percent: 100.0,
            reverse: false,
            stops: vec![(0.0, [0, 0, 0, 255]), (1.0, [255, 255, 255, 255])],
        }
    }
}

/// Pattern Overlay `lfx2` effect specification.
#[derive(Debug, Clone, PartialEq)]
pub struct PatternOverlayStyle {
    pub enabled: bool,
    pub blend_mode: BlendMode,
    pub opacity: f32,
    pub scale_percent: f64,
    pub offset_x: i32,
    pub offset_y: i32,
    pub tile: Option<Surface>,
}

impl Default for PatternOverlayStyle {
    fn default() -> Self {
        Self {
            enabled: false,
            blend_mode: BlendMode::Normal,
            opacity: 1.0,
            scale_percent: 100.0,
            offset_x: 0,
            offset_y: 0,
            tile: None,
        }
    }
}

/// Complete `lfx2` Layer Style stack evaluated in canonical Photoshop paint order (all 10 styles):
/// Outer Glow -> Drop Shadow -> Layer Fill -> Pattern Overlay -> Gradient Overlay -> Color Overlay ->
/// Satin -> Inner Glow -> Inner Shadow -> Bevel & Emboss -> Stroke.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerStyleSpec {
    pub enabled: bool,
    pub fill_opacity: f32,
    pub layer_opacity: f32,
    pub layer_blend_mode: BlendMode,
    pub global_light_angle: f64,
    pub global_light_altitude: f64,
    pub blend_interior_as_group: bool,
    pub drop_shadow: Option<DropShadowStyle>,
    pub inner_shadow: Option<InnerShadowStyle>,
    pub outer_glow: Option<OuterGlowStyle>,
    pub inner_glow: Option<InnerGlowStyle>,
    pub bevel_emboss: Option<BevelEmbossStyle>,
    pub satin: Option<SatinStyle>,
    pub color_overlay: Option<ColorOverlayStyle>,
    pub gradient_overlay: Option<GradientOverlayStyle>,
    pub pattern_overlay: Option<PatternOverlayStyle>,
    pub stroke: Option<StrokeStyle>,
}

impl Default for LayerStyleSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            fill_opacity: 1.0,
            layer_opacity: 1.0,
            layer_blend_mode: BlendMode::Normal,
            global_light_angle: 120.0,
            global_light_altitude: 30.0,
            blend_interior_as_group: false,
            drop_shadow: None,
            inner_shadow: None,
            outer_glow: None,
            inner_glow: None,
            bevel_emboss: None,
            satin: None,
            color_overlay: None,
            gradient_overlay: None,
            pattern_overlay: None,
            stroke: None,
        }
    }
}

impl LayerStyleSpec {
    /// Returns `true` if master `enabled` is true and at least one individual effect is enabled.
    pub fn has_any_enabled(&self) -> bool {
        if !self.enabled {
            return false;
        }
        self.drop_shadow.is_some_and(|s| s.enabled)
            || self.inner_shadow.is_some_and(|s| s.enabled)
            || self.outer_glow.is_some_and(|s| s.enabled)
            || self.inner_glow.is_some_and(|s| s.enabled)
            || self.bevel_emboss.is_some_and(|s| s.enabled)
            || self.satin.is_some_and(|s| s.enabled)
            || self.color_overlay.is_some_and(|s| s.enabled)
            || self.gradient_overlay.as_ref().is_some_and(|s| s.enabled)
            || self.pattern_overlay.as_ref().is_some_and(|s| s.enabled)
            || self.stroke.as_ref().is_some_and(|s| s.enabled)
    }
}
