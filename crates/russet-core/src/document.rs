//! Full non-destructive document graph, layer hierarchy, masks, selections, guides, and artboards.

use std::sync::Arc;

use crate::blend_options::{LayerBlendingOptions, MaskProperties};
use crate::color::{BlendMode, ColorEncoding, ColorMode, EngineMode, Pixel, PixelDepth};
use crate::comps_timeline::{AnimationFrame, LayerComp, LayerCompEntry};
use crate::gradient::GradientFillSpec;
use crate::layer_styles::LayerStyleSpec;
use crate::smart_object::SmartObjectData;
use crate::surface::{PagedSurface, Surface};
use crate::text::TextLayerData;
use crate::vector::{VectorMaskData, VectorPath, VectorShapeData};

/// Stable unique identifier for layers, channels, and artboards within a `Document`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayerId(pub u64);

/// Non-destructive adjustment payload (expanded across Phase 2 calibrated engines).
#[derive(Debug, Clone, PartialEq)]
pub enum AdjustmentSpec {
    Invert,
    BlackWhite {
        red: f32,
        yellow: f32,
        green: f32,
        cyan: f32,
        blue: f32,
        magenta: f32,
    },
    BrightnessContrast {
        brightness: f32,
        contrast: f32,
        legacy: bool,
    },
    Exposure {
        exposure: f32,
        offset: f32,
        gamma: f32,
    },
    Vibrance {
        vibrance: f32,
        saturation: f32,
    },
    PhotoFilter {
        rgb: [f32; 3],
        density: f32,
        preserve_luminosity: bool,
    },
    Posterize {
        levels: u16,
    },
    Threshold {
        level: u8,
    },
    Levels {
        in_black: f32,
        in_white: f32,
        gamma: f32,
        out_black: f32,
        out_white: f32,
    },
    Curves {
        points: Vec<(f32, f32)>,
    },
    /// Multi-channel Photoshop Curves (`RGB` + optional per-channel `Red`/`Green`/`Blue` control points).
    CurvesMulti {
        rgb: Vec<(f32, f32)>,
        red: Vec<(f32, f32)>,
        green: Vec<(f32, f32)>,
        blue: Vec<(f32, f32)>,
    },
    /// Non-destructive Selective Color adjustment (`9` color ranges × `[C%, M%, Y%, K%]`, Relative or Absolute).
    SelectiveColor {
        adjustments: [[i32; 4]; 9],
        relative: bool,
    },
    HueSaturation {
        hue: f32,
        saturation: f32,
        lightness: f32,
        colorize: bool,
    },
    ColorBalance {
        shadows: [f32; 3],
        midtones: [f32; 3],
        highlights: [f32; 3],
        preserve_luminosity: bool,
    },
    ChannelMixer {
        red: [f32; 4],
        green: [f32; 4],
        blue: [f32; 4],
        monochrome: bool,
    },
    GradientMap {
        stops: Vec<(f32, [u8; 3])>,
        reverse: bool,
    },
    ModernColorVibrance {
        temperature: f32,
        tint: f32,
        vibrance: f32,
        saturation: f32,
    },
    ModernLight {
        exposure: f32,
        contrast: f32,
        highlights: f32,
        shadows: f32,
        whites: f32,
        blacks: f32,
    },
    ModernClarityDehaze {
        clarity: f32,
        dehaze: f32,
    },
    ModernGrain {
        amount: f32,
        size: f32,
        roughness: f32,
        seed: u32,
    },
    /// Photoshop 3D Color Lookup Table adjustment layer (`clrL` / `.cube`).
    ColorLookup {
        name: String,
        size: usize,
        domain_min: [f32; 3],
        domain_max: [f32; 3],
        /// Stored in `.cube` order (R fastest, then G, then B): `idx = (b * size + g) * size + r`.
        table: Vec<[f32; 3]>,
    },
}

/// Content carried by a layer node in the document tree.
/// Heavy pixel surfaces are `Arc`-wrapped so unchanged layers cost zero bytes across Undo states.
#[derive(Debug, Clone, PartialEq)]
pub enum LayerContent {
    /// Dense straight-alpha raster surface (`Arc` copy-on-write for O(1) Undo snapshots).
    Raster(Arc<Surface>),
    /// Sparse `256×256` tiled raster surface for gigapixel canvases up to `300,000 × 300,000`.
    PagedRaster(Arc<PagedSurface>),
    /// Solid color fill layer.
    SolidFill(Pixel),
    /// Non-destructive calibrated Photoshop Gradient Fill layer (`GdFl`).
    GradientFill(Box<GradientFillSpec>),
    /// Non-destructive adjustment layer.
    Adjustment(AdjustmentSpec),
    /// Layer group (`pass_through = true` blends children directly onto backdrop; `false` isolates).
    Group { pass_through: bool },
    /// Live editable cubic Bézier vector shape layer (rendered non-destructively in compositor).
    VectorShape(Box<VectorShapeData>),
    /// Live editable typography layer with font shaping, alignment, warp & path-text.
    Text(Box<TextLayerData>),
    /// Full non-destructive Smart Object (nested document, linked file, affine transform, Smart Filters).
    SmartObject(Box<SmartObjectData>),
}

impl LayerContent {
    /// Estimated memory size in bytes for resident Undo accounting.
    pub fn byte_size(&self) -> usize {
        match self {
            Self::Raster(s) => s.byte_size(),
            Self::PagedRaster(p) => p.byte_size(),
            Self::SmartObject(so) => so.byte_size(),
            _ => 128,
        }
    }
}

/// Layer lock flags matching Photoshop's Layers panel lock controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LayerLocks {
    pub lock_transparent_pixels: bool,
    pub lock_image_pixels: bool,
    pub lock_position: bool,
    pub lock_all: bool,
}

/// A single layer node in a `Document`.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub id: LayerId,
    pub parent_id: Option<LayerId>,
    pub name: String,
    pub visible: bool,
    pub opacity: f32,
    pub blend_mode: BlendMode,
    pub is_background: bool,
    pub clipped: bool,
    pub offset_x: i32,
    pub offset_y: i32,
    pub locks: LayerLocks,
    pub content: LayerContent,
    /// Optional single-channel raster mask (stored in `Surface`, red channel = coverage).
    pub mask: Option<Arc<Surface>>,
    pub mask_properties: MaskProperties,
    /// Optional pre-rasterized vector mask coverage (`0.0..=1.0`, canvas-sized).
    pub vector_mask: Option<Arc<Vec<f32>>>,
    /// Optional live editable Bézier Vector Mask (matching PSD `vmsk`).
    pub vector_mask_data: Option<Arc<VectorMaskData>>,
    /// Optional live non-destructive `lfx2` Layer Styles stack.
    pub styles: Option<LayerStyleSpec>,
    /// PSD `lclr` layer color label (`0` = None, `1`..`7` = Red/Orange/Yellow/Green/Blue/Violet/Gray).
    pub color_label: u8,
    /// UI folder expansion state for `LayerContent::Group` (persisted to PSD `lsct`).
    pub group_expanded: bool,
    /// Optional untouched Photoshop AGM raster preview cached from PSD decode (invalidated on edit).
    pub psd_raster_cache: Option<Arc<Surface>>,
    /// Preserved native Adobe PSD/PSB per-layer tagged blocks (`TySh`, `SoLd`, `lfx2`, `vogk`,
    /// `artb`, `SoCo`, `vstk`, `lyid`, `lnsr`, etc.) for lossless bidirectional Photoshop round-trips.
    pub psd_source_tags: Vec<([u8; 4], Vec<u8>)>,
    pub blending: LayerBlendingOptions,
}

impl Layer {
    /// Creates a visible top-level raster layer (`Normal`, `100%` opacity).
    pub fn new(name: impl Into<String>, surface: Surface) -> Self {
        Self::with_id(LayerId(1), name, LayerContent::Raster(Arc::new(surface)))
    }

    /// Creates a layer with explicit `LayerId` and `LayerContent`.
    pub fn with_id(id: LayerId, name: impl Into<String>, content: LayerContent) -> Self {
        Self {
            id,
            parent_id: None,
            name: name.into(),
            visible: true,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            is_background: false,
            clipped: false,
            offset_x: 0,
            offset_y: 0,
            locks: LayerLocks::default(),
            content,
            mask: None,
            mask_properties: MaskProperties::default(),
            vector_mask: None,
            vector_mask_data: None,
            styles: None,
            color_label: 0,
            group_expanded: true,
            psd_raster_cache: None,
            psd_source_tags: Vec::new(),
            blending: LayerBlendingOptions::default(),
        }
    }

    /// Convenience accessor for dense raster layers.
    pub fn raster_surface(&self) -> Option<&Surface> {
        match &self.content {
            LayerContent::Raster(s) => Some(s.as_ref()),
            _ => None,
        }
    }

    /// Copy-on-write mutable access to a dense raster layer's pixels.
    pub fn raster_surface_mut(&mut self) -> Option<&mut Surface> {
        match &mut self.content {
            LayerContent::Raster(s) => Some(Arc::make_mut(s)),
            _ => None,
        }
    }

    /// Estimated RAM footprint of this layer's pixel payloads.
    pub fn byte_size(&self) -> usize {
        let content_bytes = self.content.byte_size();
        let mask_bytes = self.mask.as_ref().map_or(0, |m| m.byte_size());
        let vmask_bytes = self
            .vector_mask
            .as_ref()
            .map_or(0, |v| v.len() * std::mem::size_of::<f32>());
        content_bytes + mask_bytes + vmask_bytes
    }
}

/// Guide orientation for canvas rulers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Guide {
    Horizontal(f32),
    Vertical(f32),
}

/// Named Artboard rectangle on the canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct Artboard {
    pub id: LayerId,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub background: Pixel,
}

/// Active selection mask (`0..=255` coverage per pixel; `None` means no active selection).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionMask {
    pub width: u32,
    pub height: u32,
    pub coverage: Vec<u8>,
}

impl SelectionMask {
    pub fn full(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            coverage: vec![255u8; (width as usize) * (height as usize)],
        }
    }

    pub fn rect(width: u32, height: u32, x0: u32, y0: u32, rw: u32, rh: u32) -> Self {
        let mut coverage = vec![0u8; (width as usize) * (height as usize)];
        let x_end = (x0.saturating_add(rw)).min(width);
        let y_end = (y0.saturating_add(rh)).min(height);
        for y in y0..y_end {
            let row = (y as usize) * (width as usize);
            for x in x0..x_end {
                coverage[row + x as usize] = 255;
            }
        }
        Self {
            width,
            height,
            coverage,
        }
    }
}

/// Named extra Alpha or Spot channel.
#[derive(Debug, Clone, PartialEq)]
pub struct AlphaChannel {
    pub name: String,
    pub is_spot: bool,
    pub color: Pixel,
    pub opacity: f32,
    pub data: Arc<Surface>,
}

/// Complete Russet document graph supporting layers, groups, clipping, masks, artboards,
/// guides, selections, and monotonic revision tracking for the `/v1` API.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub dpi: f32,
    pub color_mode: ColorMode,
    pub depth: PixelDepth,
    pub color_encoding: ColorEncoding,
    pub engine_mode: EngineMode,
    pub revision: u64,
    next_layer_id: u64,
    pub layers: Vec<Layer>,
    pub active_layer_id: Option<LayerId>,
    pub artboards: Vec<Artboard>,
    pub guides: Vec<Guide>,
    pub selection: Option<Arc<SelectionMask>>,
    pub alpha_channels: Vec<AlphaChannel>,
    /// Optional embedded ICC color profile bytes (v2/v4, validated by `russet-io`).
    pub icc_profile: Option<Arc<Vec<u8>>>,
    /// Saved Layer Comps capturing Visibility, Position, and Appearance snapshots.
    pub layer_comps: Vec<LayerComp>,
    /// Currently active Layer Comp ID (if any).
    pub active_layer_comp_id: Option<u64>,
    /// Frame Animation Timeline frames (for Timeline playback & Animated GIF export).
    pub animation_frames: Vec<AnimationFrame>,
    /// Multi-track keyframed Video & Audio Timeline (Position, Opacity, Text Warp, Audio).
    pub video_timeline: crate::comps_timeline::VideoTimeline,
    /// Named vector paths / Work Path stored in the document (Paths panel + PSD Path Resources).
    pub saved_paths: Vec<(String, VectorPath)>,
    /// Preserved global Additional Layer Information blocks (`lnk2`, `lnkE`, `FEid`, `Txt2`,
    /// `artd`, `Patt`, `FMsk`, `cinf`, etc.) for lossless Adobe Photoshop PSD/PSB round-tripping.
    pub psd_global_blocks: Vec<([u8; 4], Vec<u8>)>,
    /// Preserved native Adobe PSD Image Resource Blocks (beyond DPI/Guides/ICC/Paths/Alpha).
    pub psd_extra_resources: Vec<(u16, String, Vec<u8>)>,
}

impl Document {
    /// Creates an empty RGB8 sRGB document in `Photoshop2026Calibrated` mode.
    pub fn new(name: impl Into<String>, width: u32, height: u32) -> Self {
        Self::new_with_format(
            name,
            width,
            height,
            ColorMode::Rgb,
            PixelDepth::U8,
            ColorEncoding::SRgb,
        )
    }

    /// Creates an empty document with explicit color mode, bit depth, and transfer encoding.
    pub fn new_with_format(
        name: impl Into<String>,
        width: u32,
        height: u32,
        color_mode: ColorMode,
        depth: PixelDepth,
        color_encoding: ColorEncoding,
    ) -> Self {
        Self {
            name: name.into(),
            width,
            height,
            dpi: 72.0,
            color_mode,
            depth,
            color_encoding,
            engine_mode: EngineMode::Photoshop2026Calibrated,
            revision: 1,
            next_layer_id: 1,
            layers: Vec::new(),
            active_layer_id: None,
            artboards: Vec::new(),
            guides: Vec::new(),
            selection: None,
            alpha_channels: Vec::new(),
            icc_profile: None,
            layer_comps: Vec::new(),
            active_layer_comp_id: None,
            animation_frames: Vec::new(),
            video_timeline: crate::comps_timeline::VideoTimeline::default(),
            saved_paths: Vec::new(),
            psd_global_blocks: Vec::new(),
            psd_extra_resources: Vec::new(),
        }
    }

    /// Synchronizes internal `next_layer_id` above all existing layer and artboard IDs
    /// (called after deserializing a document from PSD/PSB or `.photato`).
    pub fn sync_next_layer_id(&mut self) {
        let max_layer = self.layers.iter().map(|l| l.id.0).max().unwrap_or(0);
        let max_artboard = self.artboards.iter().map(|a| a.id.0).max().unwrap_or(0);
        self.next_layer_id = max_layer.max(max_artboard).saturating_add(1).max(1);
    }

    /// Allocates a fresh unique `LayerId`.
    pub fn alloc_layer_id(&mut self) -> LayerId {
        let id = LayerId(self.next_layer_id);
        self.next_layer_id += 1;
        id
    }

    /// Appends a new raster layer at the top of the root stack (or inside `parent_id`).
    pub fn add_raster_layer(
        &mut self,
        name: impl Into<String>,
        surface: Surface,
        parent_id: Option<LayerId>,
    ) -> LayerId {
        let id = self.alloc_layer_id();
        let mut layer = Layer::with_id(id, name, LayerContent::Raster(Arc::new(surface)));
        layer.parent_id = parent_id;
        self.layers.push(layer);
        self.active_layer_id = Some(id);
        self.revision += 1;
        id
    }

    /// Appends a locked Background raster layer at the bottom of the stack.
    pub fn add_background_layer(&mut self, surface: Surface) -> LayerId {
        let id = self.alloc_layer_id();
        let mut layer = Layer::with_id(id, "Background", LayerContent::Raster(Arc::new(surface)));
        layer.is_background = true;
        self.layers.insert(0, layer);
        if self.active_layer_id.is_none() {
            self.active_layer_id = Some(id);
        }
        self.revision += 1;
        id
    }

    /// Appends a layer group (`pass_through = true` by default, matching Photoshop).
    pub fn add_group(
        &mut self,
        name: impl Into<String>,
        pass_through: bool,
        parent_id: Option<LayerId>,
    ) -> LayerId {
        let id = self.alloc_layer_id();
        let mut layer = Layer::with_id(id, name, LayerContent::Group { pass_through });
        layer.parent_id = parent_id;
        self.layers.push(layer);
        self.active_layer_id = Some(id);
        self.revision += 1;
        id
    }

    /// Appends a non-destructive adjustment layer.
    pub fn add_adjustment_layer(
        &mut self,
        name: impl Into<String>,
        spec: AdjustmentSpec,
        parent_id: Option<LayerId>,
    ) -> LayerId {
        let id = self.alloc_layer_id();
        let mut layer = Layer::with_id(id, name, LayerContent::Adjustment(spec));
        layer.parent_id = parent_id;
        self.layers.push(layer);
        self.active_layer_id = Some(id);
        self.revision += 1;
        id
    }

    /// Appends a non-destructive Solid Color Fill layer (`solidColorLayer`).
    pub fn add_solid_fill_layer(
        &mut self,
        name: impl Into<String>,
        color: Pixel,
        parent_id: Option<LayerId>,
    ) -> LayerId {
        let id = self.alloc_layer_id();
        let mut layer = Layer::with_id(id, name, LayerContent::SolidFill(color));
        layer.parent_id = parent_id;
        self.layers.push(layer);
        self.active_layer_id = Some(id);
        self.revision += 1;
        id
    }

    /// Appends a non-destructive Gradient Fill layer (`gradientLayer`).
    pub fn add_gradient_fill_layer(
        &mut self,
        name: impl Into<String>,
        spec: GradientFillSpec,
        parent_id: Option<LayerId>,
    ) -> LayerId {
        let id = self.alloc_layer_id();
        let mut layer = Layer::with_id(id, name, LayerContent::GradientFill(Box::new(spec)));
        layer.parent_id = parent_id;
        self.layers.push(layer);
        self.active_layer_id = Some(id);
        self.revision += 1;
        id
    }

    /// Appends a live editable typography layer (`LayerContent::Text`).
    pub fn add_text_layer(
        &mut self,
        name: impl Into<String>,
        data: TextLayerData,
        parent_id: Option<LayerId>,
    ) -> LayerId {
        let id = self.alloc_layer_id();
        let mut layer = Layer::with_id(id, name, LayerContent::Text(Box::new(data)));
        layer.parent_id = parent_id;
        self.layers.push(layer);
        self.active_layer_id = Some(id);
        self.revision += 1;
        id
    }

    /// Appends a live editable vector shape layer (`LayerContent::VectorShape`).
    pub fn add_vector_shape_layer(
        &mut self,
        name: impl Into<String>,
        data: VectorShapeData,
        parent_id: Option<LayerId>,
    ) -> LayerId {
        let id = self.alloc_layer_id();
        let mut layer = Layer::with_id(id, name, LayerContent::VectorShape(Box::new(data)));
        layer.parent_id = parent_id;
        self.layers.push(layer);
        self.active_layer_id = Some(id);
        self.revision += 1;
        id
    }

    /// Appends a non-destructive Smart Object layer (`LayerContent::SmartObject`).
    pub fn add_smart_object_layer(
        &mut self,
        name: impl Into<String>,
        data: SmartObjectData,
        parent_id: Option<LayerId>,
    ) -> LayerId {
        let id = self.alloc_layer_id();
        let mut layer = Layer::with_id(id, name, LayerContent::SmartObject(Box::new(data)));
        layer.parent_id = parent_id;
        self.layers.push(layer);
        self.active_layer_id = Some(id);
        self.revision += 1;
        id
    }

    /// Groups the specified layer IDs into a newly created `Pass Through` Layer Group.
    pub fn group_layers(
        &mut self,
        name: impl Into<String>,
        member_ids: &[LayerId],
    ) -> Option<LayerId> {
        if member_ids.is_empty() {
            return None;
        }
        let parent_id = self
            .layers
            .iter()
            .find(|l| member_ids.contains(&l.id))
            .and_then(|l| l.parent_id);
        let group_id = self.add_group(name, true, parent_id);
        for l in &mut self.layers {
            if member_ids.contains(&l.id) && l.id != group_id && !l.is_background {
                l.parent_id = Some(group_id);
            }
        }
        self.revision += 1;
        Some(group_id)
    }

    /// Ungroups `group_id`, promoting all its direct children to its parent and removing the group node.
    pub fn ungroup_layer(&mut self, group_id: LayerId) -> bool {
        let Some(pos) = self
            .layers
            .iter()
            .position(|l| l.id == group_id && matches!(l.content, LayerContent::Group { .. }))
        else {
            return false;
        };
        let grandparent = self.layers[pos].parent_id;
        for l in &mut self.layers {
            if l.parent_id == Some(group_id) {
                l.parent_id = grandparent;
            }
        }
        self.layers.remove(pos);
        if self.active_layer_id == Some(group_id) {
            self.active_layer_id = self.layers.last().map(|l| l.id);
        }
        self.revision += 1;
        true
    }

    /// Captures the current document layer state into a new `LayerComp`.
    pub fn capture_layer_comp(
        &mut self,
        name: impl Into<String>,
        comment: impl Into<String>,
        capture_visibility: bool,
        capture_position: bool,
        capture_appearance: bool,
    ) -> u64 {
        let next_id = self
            .layer_comps
            .iter()
            .map(|c| c.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let entries = self
            .layers
            .iter()
            .map(|l| LayerCompEntry {
                layer_id: l.id,
                visible: l.visible,
                offset_x: l.offset_x,
                offset_y: l.offset_y,
                opacity: l.opacity,
                blend_mode: l.blend_mode,
                styles_enabled: l.styles.as_ref().is_some_and(|s| s.enabled),
            })
            .collect();
        self.layer_comps.push(LayerComp {
            id: next_id,
            name: name.into(),
            comment: comment.into(),
            capture_visibility,
            capture_position,
            capture_appearance,
            entries,
        });
        self.active_layer_comp_id = Some(next_id);
        self.revision += 1;
        next_id
    }

    /// Applies a saved `LayerComp` by ID (or by name when called via Smart Objects).
    pub fn apply_layer_comp(&mut self, comp_id: u64) -> bool {
        let Some(comp) = self.layer_comps.iter().find(|c| c.id == comp_id).cloned() else {
            return false;
        };
        for entry in &comp.entries {
            if let Some(layer) = self.layer_mut(entry.layer_id) {
                if comp.capture_visibility {
                    layer.visible = entry.visible;
                }
                if comp.capture_position {
                    layer.offset_x = entry.offset_x;
                    layer.offset_y = entry.offset_y;
                }
                if comp.capture_appearance {
                    layer.opacity = entry.opacity;
                    layer.blend_mode = entry.blend_mode;
                    if let Some(styles) = &mut layer.styles {
                        styles.enabled = entry.styles_enabled;
                    }
                }
            }
        }
        self.active_layer_comp_id = Some(comp_id);
        self.revision += 1;
        true
    }

    /// Applies a saved `LayerComp` by name.
    pub fn apply_layer_comp_by_name(&mut self, name: &str) -> bool {
        if let Some(id) = self
            .layer_comps
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.id)
        {
            self.apply_layer_comp(id)
        } else {
            false
        }
    }

    /// Captures the current layer visibility and offsets into a new `AnimationFrame`.
    pub fn add_animation_frame(&mut self, delay_ms: u32) -> u64 {
        let next_id = self
            .animation_frames
            .iter()
            .map(|f| f.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let frame = AnimationFrame {
            id: next_id,
            delay_ms: delay_ms.max(10),
            layer_visibility: self.layers.iter().map(|l| (l.id, l.visible)).collect(),
            layer_offsets: self
                .layers
                .iter()
                .map(|l| (l.id, l.offset_x, l.offset_y))
                .collect(),
        };
        self.animation_frames.push(frame);
        self.revision += 1;
        next_id
    }

    /// Applies an `AnimationFrame` by index to the document's live layer stack.
    pub fn apply_animation_frame(&mut self, frame_index: usize) -> bool {
        let Some(frame) = self.animation_frames.get(frame_index).cloned() else {
            return false;
        };
        for (lid, vis) in &frame.layer_visibility {
            if let Some(l) = self.layer_mut(*lid) {
                l.visible = *vis;
            }
        }
        for (lid, ox, oy) in &frame.layer_offsets {
            if let Some(l) = self.layer_mut(*lid) {
                l.offset_x = *ox;
                l.offset_y = *oy;
            }
        }
        self.revision += 1;
        true
    }

    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    pub fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }

    /// Returns all direct children of `parent_id` (`None` = top-level root layers) in bottom-to-top order.
    pub fn children_of(&self, parent_id: Option<LayerId>) -> Vec<&Layer> {
        self.layers
            .iter()
            .filter(|l| l.parent_id == parent_id)
            .collect()
    }

    /// Estimated RAM footprint of all layer payloads in this document snapshot.
    pub fn estimated_byte_size(&self) -> usize {
        self.layers.iter().map(Layer::byte_size).sum::<usize>()
            + self.selection.as_ref().map_or(0, |s| s.coverage.len())
            + self
                .alpha_channels
                .iter()
                .map(|c| c.data.byte_size())
                .sum::<usize>()
    }
}
