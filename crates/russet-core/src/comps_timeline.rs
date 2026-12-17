//! Layer Comps, Frame Animation Timeline, and Deep Brush Dynamics data models.

use crate::color::BlendMode;
use crate::document::LayerId;

/// Snapshot of a single layer's state inside a `LayerComp`.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerCompEntry {
    pub layer_id: LayerId,
    pub visible: bool,
    pub offset_x: i32,
    pub offset_y: i32,
    pub opacity: f32,
    pub blend_mode: BlendMode,
    pub styles_enabled: bool,
}

/// Photoshop Layer Comp capturing Visibility, Position, and/or Appearance (Layer Styles & Blending).
#[derive(Debug, Clone, PartialEq)]
pub struct LayerComp {
    pub id: u64,
    pub name: String,
    pub comment: String,
    pub capture_visibility: bool,
    pub capture_position: bool,
    pub capture_appearance: bool,
    pub entries: Vec<LayerCompEntry>,
}

/// Single frame in the Frame Animation Timeline (Photoshop Timeline panel / Animated GIF export).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationFrame {
    pub id: u64,
    /// Frame display duration in milliseconds (e.g. `100` ms = 10 fps).
    pub delay_ms: u32,
    pub layer_visibility: Vec<(LayerId, bool)>,
    pub layer_offsets: Vec<(LayerId, i32, i32)>,
}

impl AnimationFrame {
    pub fn new(id: u64, delay_ms: u32) -> Self {
        Self {
            id,
            delay_ms: delay_ms.max(10),
            layer_visibility: Vec::new(),
            layer_offsets: Vec::new(),
        }
    }
}

/// Paint symmetry axis mode matching Photoshop's Paint Symmetry butterfly toolbar icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrushSymmetryMode {
    #[default]
    Off,
    Vertical,
    Horizontal,
    DualAxis,
    Diagonal,
    Radial(u32),
    Mandala(u32),
}

impl BrushSymmetryMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Symmetry Off",
            Self::Vertical => "Vertical",
            Self::Horizontal => "Horizontal",
            Self::DualAxis => "Dual Axis",
            Self::Diagonal => "Diagonal",
            Self::Radial(_) => "Radial",
            Self::Mandala(_) => "Mandala",
        }
    }
}

/// Deep Photoshop Brush Dynamics parameters (Dual Brush, Scattering, Texture, Wet Edges,
/// Mixer Brush reservoir, and Paint Symmetry).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrushDynamicsSpec {
    pub dual_brush_enabled: bool,
    pub dual_size_ratio: f32,
    pub dual_spacing: f32,
    pub scatter_amount: f32,
    pub scatter_both_axes: bool,
    pub scatter_count: u32,
    pub scatter_count_jitter: f32,
    pub texture_enabled: bool,
    pub texture_scale: f32,
    pub texture_depth: f32,
    pub wet_edges: bool,
    pub mixer_enabled: bool,
    /// `0.0..=1.0` — how much canvas paint is picked up into the brush reservoir.
    pub mixer_wet: f32,
    /// `0.0..=1.0` — amount of paint loaded on the brush.
    pub mixer_load: f32,
    /// `0.0..=1.0` — ratio of canvas paint vs reservoir paint.
    pub mixer_mix: f32,
    /// `0.0..=1.0` — rate at which paint flows onto the canvas.
    pub mixer_flow: f32,
    pub symmetry: BrushSymmetryMode,
    /// Normalized `[0.0..=1.0, 0.0..=1.0]` symmetry center on canvas (default `[0.5, 0.5]`).
    pub symmetry_center: [f32; 2],
}

impl Default for BrushDynamicsSpec {
    fn default() -> Self {
        Self {
            dual_brush_enabled: false,
            dual_size_ratio: 0.6,
            dual_spacing: 0.35,
            scatter_amount: 0.0,
            scatter_both_axes: true,
            scatter_count: 1,
            scatter_count_jitter: 0.0,
            texture_enabled: false,
            texture_scale: 1.0,
            texture_depth: 0.5,
            wet_edges: false,
            mixer_enabled: false,
            mixer_wet: 0.5,
            mixer_load: 0.5,
            mixer_mix: 0.5,
            mixer_flow: 0.5,
            symmetry: BrushSymmetryMode::Off,
            symmetry_center: [0.5, 0.5],
        }
    }
}
