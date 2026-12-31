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

/// Interpolation easing curve between two video timeline keyframes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyframeEasing {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Hold,
}

impl KeyframeEasing {
    pub fn apply(self, t: f32) -> f32 {
        let u = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => u,
            Self::EaseIn => u * u * u,
            Self::EaseOut => {
                let inv = 1.0 - u;
                1.0 - inv * inv * inv
            }
            Self::EaseInOut => u * u * (3.0 - 2.0 * u),
            Self::Hold => 0.0,
        }
    }
}

/// Single keyframe on a video layer track (Position, Opacity, Text Warp Bend).
#[derive(Debug, Clone, PartialEq)]
pub struct LayerKeyframe {
    pub frame: usize,
    pub offset_x: f32,
    pub offset_y: f32,
    pub opacity: f32,
    pub text_warp_bend: f32,
    pub easing: KeyframeEasing,
}

/// Evaluated layer state at a specific video timeline frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvaluatedLayerTrack {
    pub visible: bool,
    pub offset_x: i32,
    pub offset_y: i32,
    pub opacity: f32,
    pub text_warp_bend: f32,
}

/// Per-layer video timeline track with trim In/Out points and sorted keyframes.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoLayerTrack {
    pub layer_id: LayerId,
    pub in_frame: usize,
    pub out_frame: usize,
    pub keyframes: Vec<LayerKeyframe>,
}

impl VideoLayerTrack {
    pub fn set_keyframe(&mut self, kf: LayerKeyframe) {
        if let Some(existing) = self.keyframes.iter_mut().find(|k| k.frame == kf.frame) {
            *existing = kf;
        } else {
            self.keyframes.push(kf);
            self.keyframes.sort_by_key(|k| k.frame);
        }
    }

    pub fn evaluate(&self, frame: usize) -> Option<EvaluatedLayerTrack> {
        let in_range = frame >= self.in_frame && frame <= self.out_frame;
        if self.keyframes.is_empty() {
            return Some(EvaluatedLayerTrack {
                visible: in_range,
                offset_x: 0,
                offset_y: 0,
                opacity: 1.0,
                text_warp_bend: 0.0,
            });
        }
        if frame <= self.keyframes[0].frame {
            let k = &self.keyframes[0];
            return Some(EvaluatedLayerTrack {
                visible: in_range,
                offset_x: k.offset_x.round() as i32,
                offset_y: k.offset_y.round() as i32,
                opacity: k.opacity.clamp(0.0, 1.0),
                text_warp_bend: k.text_warp_bend,
            });
        }
        if let Some(last) = self.keyframes.last() {
            if frame >= last.frame {
                return Some(EvaluatedLayerTrack {
                    visible: in_range,
                    offset_x: last.offset_x.round() as i32,
                    offset_y: last.offset_y.round() as i32,
                    opacity: last.opacity.clamp(0.0, 1.0),
                    text_warp_bend: last.text_warp_bend,
                });
            }
        }
        for pair in self.keyframes.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if frame >= a.frame && frame <= b.frame {
                let span = (b.frame - a.frame).max(1) as f32;
                let t = a.easing.apply((frame - a.frame) as f32 / span);
                return Some(EvaluatedLayerTrack {
                    visible: in_range,
                    offset_x: (a.offset_x + (b.offset_x - a.offset_x) * t).round() as i32,
                    offset_y: (a.offset_y + (b.offset_y - a.offset_y) * t).round() as i32,
                    opacity: (a.opacity + (b.opacity - a.opacity) * t).clamp(0.0, 1.0),
                    text_warp_bend: a.text_warp_bend + (b.text_warp_bend - a.text_warp_bend) * t,
                });
            }
        }
        None
    }
}

/// Transition applied between adjacent clips or frames on a Video Timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VideoTransitionKind {
    #[default]
    Cut,
    CrossFade,
    FadeWithBlack,
    FadeWithWhite,
    FadeWithColor([u8; 3]),
}

/// Transition specification at a timeline cut point (`after_frame`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoTransition {
    pub after_frame: usize,
    pub kind: VideoTransitionKind,
    pub duration_frames: usize,
}

/// Audio track attached to the multi-track Video Timeline (`TimelineAudio`).
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineAudioTrack {
    pub name: String,
    pub path: String,
    pub start_frame: usize,
    pub duration_frames: usize,
    pub volume: f32,
    pub muted: bool,
    pub fade_in_ms: u32,
    pub fade_out_ms: u32,
}

/// Multi-track keyframed Video & Audio Timeline matching Photato's `VideoTimeline`.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoTimeline {
    pub fps: u32,
    pub total_frames: usize,
    pub tracks: Vec<VideoLayerTrack>,
    pub transitions: Vec<VideoTransition>,
    pub audio_tracks: Vec<TimelineAudioTrack>,
}

impl Default for VideoTimeline {
    fn default() -> Self {
        Self {
            fps: 24,
            total_frames: 72,
            tracks: Vec::new(),
            transitions: Vec::new(),
            audio_tracks: Vec::new(),
        }
    }
}

impl VideoTimeline {
    pub fn track_mut(&mut self, layer_id: LayerId) -> &mut VideoLayerTrack {
        if let Some(pos) = self.tracks.iter().position(|t| t.layer_id == layer_id) {
            return &mut self.tracks[pos];
        }
        let out_frame = self.total_frames.saturating_sub(1);
        self.tracks.push(VideoLayerTrack {
            layer_id,
            in_frame: 0,
            out_frame,
            keyframes: Vec::new(),
        });
        self.tracks.last_mut().expect("just pushed")
    }

    pub fn add_keyframe(&mut self, layer_id: LayerId, kf: LayerKeyframe) {
        if kf.frame >= self.total_frames {
            self.total_frames = kf.frame + 1;
        }
        let track = self.track_mut(layer_id);
        if kf.frame > track.out_frame {
            track.out_frame = kf.frame;
        }
        track.set_keyframe(kf);
    }

    pub fn evaluate_layer(&self, layer_id: LayerId, frame: usize) -> Option<EvaluatedLayerTrack> {
        self.tracks
            .iter()
            .find(|t| t.layer_id == layer_id)
            .and_then(|t| t.evaluate(frame))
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
