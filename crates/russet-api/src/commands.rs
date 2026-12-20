//! Typed `/v1` Interactive Command Engine & Actions Recorder/Playback.
//!
//! Dispatches GPU-accelerated operations directly onto `russet_gpu::ComputeEngine`
//! (Metal / Vulkan / DX12 / CPU) and Photoshop 27.2.0-calibrated engines in `russet_imaging`.

use std::sync::Arc;

use russet_core::{
    AdjustmentSpec, BlendIfBand, BlendIfChannel, BlendIfRange, BlendIfSettings, BlendMode,
    ColorEncoding, Document, EngineMode, Guide, Layer, LayerContent, LayerId, LayerKnockout, Pixel,
    PixelDepth, SelectionMask, Surface,
};
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_imaging::{
    black_and_white_calibrated, blur_3x3, box_blur, brightness_contrast, build_levels_lut8,
    channel_mixer, color_balance, composite_document, curves, desaturate, dust_and_scratches,
    emboss, equalize, exposure, feather_mask, find_edges, gradient_map, hue_saturation, levels,
    median, polar_coordinates, radial_blur_zoom_with_quality, render_layer_style, resize, ripple,
    selective_color, sharpen_3x3, sharpen_more_3x3, solarize, zigzag, BlackWhiteWeights,
    ColorBalanceParams, ColorBalanceTriplet, ColorOverlayStyle, CurveChannel, CurvePoint,
    CurvesParams, DropShadowStyle, GradientStop, HueSatValues, HueSaturationParams,
    InnerShadowStyle, LayerStyleSpec, LevelsChannel, LevelsParams, OuterGlowStyle, PolarMode,
    ResamplingMethod, RippleSize, SphereMode, StrokePosition, StrokeStyle, ZigZagStyle,
};
use russet_io::{convert_surface_profile, RenderingIntent, WorkingSpace};
use serde::{Deserialize, Serialize};

use crate::state::ManagedDocument;

/// Typed `/v1/documents/{id}/commands` request envelope.
///
/// Accepts both Photato's `"parameters"` key and Russet's `"params"` key, plus optional
/// `"revision"` for optimistic concurrency / wire parity with Photato clients.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandRequest {
    pub command: String,
    #[serde(default)]
    pub layer_id: Option<u64>,
    #[serde(default, alias = "parameters")]
    pub params: serde_json::Value,
    #[serde(default)]
    pub revision: Option<serde_json::Value>,
}

/// Response returned after executing a `/v1` command.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandResponse {
    pub ok: bool,
    pub command: String,
    pub document_id: String,
    pub revision: u64,
    pub engine_mode: String,
    pub backend: String,
    pub active_layer_id: Option<u64>,
    pub layer_count: usize,
    pub can_undo: bool,
    pub can_redo: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

/// Canonical list of implemented interactive `/v1` command names.
pub const IMPLEMENTED_V1_COMMANDS: &[&str] = &[
    // Layer & Document Graph
    "create_layer",
    "delete_layer",
    "duplicate_layer",
    "rename_layer",
    "set_layer_visibility",
    "set_layer_opacity",
    "set_layer_fill_opacity",
    "set_layer_blend_mode",
    "set_layer_clipped",
    "set_layer_knockout",
    "set_layer_blend_if",
    "set_layer_offset",
    "create_group",
    "add_solid_fill_layer",
    "add_adjustment_layer",
    "add_layer_mask",
    "flatten_image",
    "merge_visible",
    // Canvas & Geometry
    "resize_image",
    "resize_canvas",
    "crop",
    "flip_horizontal",
    "flip_vertical",
    "rotate_90_cw",
    "rotate_90_ccw",
    "rotate_180",
    // Selections & Guides
    "select_all",
    "deselect",
    "select_rect",
    "invert_selection",
    "feather_selection",
    "add_guide",
    "clear_guides",
    // Tone & Color Adjustments (GPU + Calibrated CPU)
    "invert",
    "black_white",
    "brightness_contrast",
    "levels",
    "curves",
    "exposure",
    "color_balance",
    "hue_saturation",
    "vibrance",
    "desaturate",
    "photo_filter",
    "channel_mixer",
    "selective_color",
    "gradient_map",
    "equalize",
    "posterize",
    "threshold",
    // Filters (GPU + Calibrated CPU)
    "gaussian_blur",
    "box_blur",
    "unsharp_mask",
    "high_pass",
    "motion_blur",
    "surface_blur",
    "mosaic",
    "blur_3x3",
    "sharpen_3x3",
    "sharpen_more_3x3",
    "median",
    "dust_and_scratches",
    "emboss",
    "find_edges",
    "solarize",
    // Distortions (GPU + Calibrated CPU)
    "pinch",
    "twirl",
    "spherize",
    "polar_coordinates",
    "zigzag",
    "ripple",
    "radial_blur_zoom",
    // Layer Styles & Color Management
    "apply_layer_style",
    "convert_profile",
    // History & Actions
    "undo",
    "redo",
    "revert",
    "focus",
    "start_recording_action",
    "stop_recording_action",
    "batch",
];

fn parse_blend_mode(s: &str) -> Option<BlendMode> {
    let norm = s.trim().to_ascii_lowercase().replace([' ', '-', '_'], "");
    match norm.as_str() {
        "normal" | "norm" => Some(BlendMode::Normal),
        "dissolve" | "diss" => Some(BlendMode::Dissolve),
        "darken" | "dark" => Some(BlendMode::Darken),
        "multiply" | "mul" => Some(BlendMode::Multiply),
        "colorburn" | "idiv" => Some(BlendMode::ColorBurn),
        "linearburn" | "lbrn" => Some(BlendMode::LinearBurn),
        "darkercolor" | "dkcl" => Some(BlendMode::DarkerColor),
        "lighten" | "lite" => Some(BlendMode::Lighten),
        "screen" | "scrn" => Some(BlendMode::Screen),
        "colordodge" | "div" => Some(BlendMode::ColorDodge),
        "lineardodge" | "lineardodgeadd" | "lddg" => Some(BlendMode::LinearDodge),
        "lightercolor" | "lgcl" => Some(BlendMode::LighterColor),
        "overlay" | "over" => Some(BlendMode::Overlay),
        "softlight" | "slit" => Some(BlendMode::SoftLight),
        "hardlight" | "hlit" => Some(BlendMode::HardLight),
        "vividlight" | "vlit" => Some(BlendMode::VividLight),
        "linearlight" | "llit" => Some(BlendMode::LinearLight),
        "pinlight" | "plit" => Some(BlendMode::PinLight),
        "hardmix" | "hmix" => Some(BlendMode::HardMix),
        "difference" | "diff" => Some(BlendMode::Difference),
        "exclusion" | "smud" => Some(BlendMode::Exclusion),
        "subtract" | "fsub" => Some(BlendMode::Subtract),
        "divide" | "fdiv" => Some(BlendMode::Divide),
        "hue" => Some(BlendMode::Hue),
        "saturation" | "sat" => Some(BlendMode::Saturation),
        "color" | "colr" => Some(BlendMode::Color),
        "luminosity" | "lum" => Some(BlendMode::Luminosity),
        _ => None,
    }
}

fn parse_working_space(s: &str) -> WorkingSpace {
    let lower = s.to_ascii_lowercase();
    if lower.contains("p3") {
        WorkingSpace::DisplayP3
    } else if lower.contains("adobe") {
        WorkingSpace::AdobeRgb1998
    } else if lower.contains("prophoto") {
        WorkingSpace::ProPhotoRgb
    } else if lower.contains("linear") {
        WorkingSpace::LinearSrgb
    } else if lower.contains("dot") {
        WorkingSpace::DotGain20
    } else if lower.contains("gray") {
        WorkingSpace::GrayGamma22
    } else if lower.contains("cmyk") || lower.contains("swop") {
        WorkingSpace::SwopCmykV2
    } else {
        WorkingSpace::SRgb
    }
}

fn parse_resampling(s: &str) -> ResamplingMethod {
    match s.to_ascii_lowercase().as_str() {
        "nearest" | "nearest_neighbor" => ResamplingMethod::Nearest,
        "bilinear" => ResamplingMethod::Bilinear,
        "bicubic_sharper" | "bicubicsharper" => ResamplingMethod::BicubicSharper,
        "bicubic_smoother" | "bicubicsmoother" => ResamplingMethod::BicubicSmoother,
        _ => ResamplingMethod::Bicubic,
    }
}

fn resolve_target_layer_id(doc: &Document, requested: Option<u64>) -> Result<LayerId, String> {
    if let Some(id) = requested {
        let lid = LayerId(id);
        if doc.layer(lid).is_some() {
            return Ok(lid);
        }
        return Err(format!("layer {id} not found"));
    }
    if let Some(active) = doc.active_layer_id {
        if doc.layer(active).is_some() {
            return Ok(active);
        }
    }
    doc.layers
        .last()
        .map(|l| l.id)
        .ok_or_else(|| "document has no layers".to_string())
}

fn mutate_target_raster<F>(doc: &mut Document, layer_id: Option<u64>, f: F) -> Result<(), String>
where
    F: FnOnce(&mut Surface),
{
    let lid = resolve_target_layer_id(doc, layer_id)?;
    let sel = doc.selection.clone();
    let layer = doc
        .layer_mut(lid)
        .ok_or_else(|| format!("layer {} not found", lid.0))?;
    let surf = layer
        .raster_surface_mut()
        .ok_or_else(|| "target layer is not a raster layer".to_string())?;

    if let Some(mask) = sel {
        let orig = surf.clone();
        f(surf);
        // Apply selection coverage mask if dimensions match
        if orig.depth() == PixelDepth::U8
            && surf.depth() == PixelDepth::U8
            && orig.width() == mask.width
            && orig.height() == mask.height
        {
            let ob = orig.bytes();
            let nb = surf.bytes_mut();
            for (idx, &cov) in mask.coverage.iter().enumerate() {
                if cov == 255 {
                    continue;
                }
                let p = idx * 4;
                if cov == 0 {
                    nb[p..p + 4].copy_from_slice(&ob[p..p + 4]);
                } else {
                    let c = cov as u32;
                    let inv = 255 - c;
                    for ch in 0..4 {
                        nb[p + ch] =
                            ((nb[p + ch] as u32 * c + ob[p + ch] as u32 * inv + 127) / 255) as u8;
                    }
                }
            }
        }
    } else {
        f(surf);
    }
    Ok(())
}

/// Applies a `/v1` command to `managed` using `engine` and pushes an Undo history entry.
/// Returns `(message, optional_data)` where `optional_data` carries structured JSON results for
/// Photato query commands (such as `tone.statistics`, `color.sample`, `layer.info`, etc.).
pub fn execute_v1_command_with_data(
    managed: &mut ManagedDocument,
    req: &CommandRequest,
    engine: &ComputeEngine,
    engine_mode: EngineMode,
) -> Result<(Option<String>, Option<serde_json::Value>), String> {
    if let Some(res) =
        crate::commands_photato_v1::try_execute_photato_v1(managed, req, engine, engine_mode)?
    {
        return Ok(res);
    }
    let msg = execute_v1_command(managed, req, engine, engine_mode)?;
    Ok((msg, None))
}

/// Applies a `/v1` command to `managed` using `engine` and pushes an Undo history entry.
pub fn execute_v1_command(
    managed: &mut ManagedDocument,
    req: &CommandRequest,
    engine: &ComputeEngine,
    engine_mode: EngineMode,
) -> Result<Option<String>, String> {
    if req.command.trim().contains('.') {
        if let Some((msg, _)) =
            crate::commands_photato_v1::try_execute_photato_v1(managed, req, engine, engine_mode)?
        {
            return Ok(msg);
        }
    }
    managed.doc.engine_mode = engine_mode;
    let cmd = req.command.trim();
    let p = &req.params;

    // History commands do not push new snapshots
    if cmd == "undo" {
        if let Some(prev) = managed.history.undo() {
            managed.doc = prev.clone();
            return Ok(Some("Undid last edit".into()));
        }
        return Ok(Some("Nothing to undo".into()));
    }
    if cmd == "redo" {
        if let Some(next) = managed.history.redo() {
            managed.doc = next.clone();
            return Ok(Some("Redid edit".into()));
        }
        return Ok(Some("Nothing to redo".into()));
    }
    if cmd == "revert" {
        let next_rev = managed.doc.revision + 1;
        if let Some(init) = managed.history.jump_to(0) {
            let mut restored = init.clone();
            restored.revision = next_rev;
            managed.doc = restored;
            return Ok(Some("Reverted document to initial state".into()));
        }
        return Ok(Some("Already at initial state".into()));
    }
    if cmd == "focus" {
        return Ok(Some("Focused document tab".into()));
    }
    if cmd == "start_recording_action" {
        let name = p
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Action 1")
            .to_string();
        managed.recording_action = Some(name.clone());
        managed.recorded_steps.clear();
        return Ok(Some(format!("Recording action '{name}'")));
    }
    if cmd == "stop_recording_action" {
        let name = managed.recording_action.take();
        return Ok(Some(
            format!(
                "Stopped recording action ({} steps)",
                managed.recorded_steps.len()
            ) + &name.map(|n| format!(": {n}")).unwrap_or_default(),
        ));
    }
    if cmd == "batch" {
        let steps: Vec<CommandRequest> = serde_json::from_value(
            p.get("commands")
                .cloned()
                .ok_or_else(|| "batch requires 'commands' array".to_string())?,
        )
        .map_err(|e| format!("invalid batch commands: {e}"))?;
        for step in &steps {
            execute_single_mutation(&mut managed.doc, step, engine)?;
        }
        managed.doc.revision += 1;
        managed
            .history
            .push(format!("Batch ({} ops)", steps.len()), managed.doc.clone());
        return Ok(Some(format!("Executed {} batch commands", steps.len())));
    }

    if managed.recording_action.is_some() {
        managed.recorded_steps.push(req.clone());
    }

    let msg = execute_single_mutation(&mut managed.doc, req, engine)?;
    managed.doc.revision += 1;
    managed.history.push(cmd.to_string(), managed.doc.clone());
    Ok(msg)
}

/// Core single-mutation dispatcher (used by `/v1` commands, batching, and `/v2` execute-actions!).
pub fn execute_single_mutation(
    doc: &mut Document,
    req: &CommandRequest,
    engine: &ComputeEngine,
) -> Result<Option<String>, String> {
    let cmd = req.command.trim();
    let p = &req.params;

    match cmd {
        // ---- Layer Graph ----
        "create_layer" => {
            let name = p
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Layer")
                .to_string();
            let fill = p.get("color").and_then(|v| v.as_array()).map(|a| {
                [
                    a.first().and_then(|v| v.as_u64()).unwrap_or(0) as u8,
                    a.get(1).and_then(|v| v.as_u64()).unwrap_or(0) as u8,
                    a.get(2).and_then(|v| v.as_u64()).unwrap_or(0) as u8,
                    a.get(3).and_then(|v| v.as_u64()).unwrap_or(255) as u8,
                ]
            });
            let surf = match fill {
                Some(rgba) => Surface::filled(doc.width, doc.height, rgba),
                None => {
                    Surface::new_with_depth(doc.width, doc.height, doc.depth, doc.color_encoding)
                }
            };
            let parent = p.get("parentId").and_then(|v| v.as_u64()).map(LayerId);
            doc.add_raster_layer(name, surf, parent);
        }
        "delete_layer" => {
            let lid = resolve_target_layer_id(doc, req.layer_id)?;
            doc.layers
                .retain(|l| l.id != lid && l.parent_id != Some(lid));
            doc.active_layer_id = doc.layers.last().map(|l| l.id);
        }
        "duplicate_layer" => {
            let lid = resolve_target_layer_id(doc, req.layer_id)?;
            let mut copy = doc
                .layer(lid)
                .ok_or_else(|| format!("layer {} not found", lid.0))?
                .clone();
            copy.id = doc.alloc_layer_id();
            copy.name = p
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("{} copy", copy.name));
            copy.is_background = false;
            let new_id = copy.id;
            doc.layers.push(copy);
            doc.active_layer_id = Some(new_id);
        }
        "rename_layer" => {
            let lid = resolve_target_layer_id(doc, req.layer_id)?;
            let name = p
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "rename_layer requires 'name'".to_string())?;
            doc.layer_mut(lid).unwrap().name = name.to_string();
        }
        "set_layer_visibility" => {
            let lid = resolve_target_layer_id(doc, req.layer_id)?;
            let vis = p.get("visible").and_then(|v| v.as_bool()).unwrap_or(true);
            doc.layer_mut(lid).unwrap().visible = vis;
        }
        "set_layer_opacity" => {
            let lid = resolve_target_layer_id(doc, req.layer_id)?;
            let raw = p.get("opacity").and_then(|v| v.as_f64()).unwrap_or(1.0);
            let op = if raw > 1.0 {
                (raw / 100.0) as f32
            } else {
                raw as f32
            };
            doc.layer_mut(lid).unwrap().opacity = op.clamp(0.0, 1.0);
        }
        "set_layer_fill_opacity" => {
            let lid = resolve_target_layer_id(doc, req.layer_id)?;
            let raw = p.get("fillOpacity").and_then(|v| v.as_f64()).unwrap_or(1.0);
            let op = if raw > 1.0 {
                (raw / 100.0) as f32
            } else {
                raw as f32
            };
            doc.layer_mut(lid).unwrap().blending.fill_opacity = op.clamp(0.0, 1.0);
        }
        "set_layer_blend_mode" => {
            let lid = resolve_target_layer_id(doc, req.layer_id)?;
            let key = p
                .get("blendMode")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "set_layer_blend_mode requires 'blendMode'".to_string())?;
            let bm = parse_blend_mode(key).ok_or_else(|| format!("unknown blend mode '{key}'"))?;
            doc.layer_mut(lid).unwrap().blend_mode = bm;
        }
        "set_layer_clipped" => {
            let lid = resolve_target_layer_id(doc, req.layer_id)?;
            doc.layer_mut(lid).unwrap().clipped =
                p.get("clipped").and_then(|v| v.as_bool()).unwrap_or(true);
        }
        "set_layer_knockout" => {
            let lid = resolve_target_layer_id(doc, req.layer_id)?;
            let ko = match p.get("knockout").and_then(|v| v.as_str()) {
                Some("shallow") => Some(LayerKnockout::Shallow),
                Some("deep") => Some(LayerKnockout::Deep),
                _ => None,
            };
            doc.layer_mut(lid).unwrap().blending.knockout = ko;
        }
        "set_layer_blend_if" => {
            let lid = resolve_target_layer_id(doc, req.layer_id)?;
            let mut bif = BlendIfSettings::default();
            let this_b0 = p
                .get("thisBlackStart")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u8;
            let this_b1 = p.get("thisBlackEnd").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
            let this_w0 = p
                .get("thisWhiteStart")
                .and_then(|v| v.as_u64())
                .unwrap_or(255) as u8;
            let this_w1 = p
                .get("thisWhiteEnd")
                .and_then(|v| v.as_u64())
                .unwrap_or(255) as u8;
            let und_b0 = p
                .get("underBlackStart")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u8;
            let und_b1 = p.get("underBlackEnd").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
            let und_w0 = p
                .get("underWhiteStart")
                .and_then(|v| v.as_u64())
                .unwrap_or(255) as u8;
            let und_w1 = p
                .get("underWhiteEnd")
                .and_then(|v| v.as_u64())
                .unwrap_or(255) as u8;
            bif.set_band(
                BlendIfChannel::Gray,
                BlendIfBand {
                    this_layer: BlendIfRange::new(this_b0, this_b1, this_w0, this_w1),
                    underlying_layer: BlendIfRange::new(und_b0, und_b1, und_w0, und_w1),
                },
            );
            doc.layer_mut(lid).unwrap().blending.blend_if = Some(bif);
        }
        "set_layer_offset" => {
            let lid = resolve_target_layer_id(doc, req.layer_id)?;
            let ox = p.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let oy = p.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let l = doc.layer_mut(lid).unwrap();
            l.offset_x = ox;
            l.offset_y = oy;
        }
        "create_group" => {
            let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("Group");
            let pt = p
                .get("passThrough")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let parent = p.get("parentId").and_then(|v| v.as_u64()).map(LayerId);
            doc.add_group(name, pt, parent);
        }
        "add_solid_fill_layer" => {
            let name = p
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Color Fill");
            let r = p.get("r").and_then(|v| v.as_f64()).unwrap_or(255.0) as f32 / 255.0;
            let g = p.get("g").and_then(|v| v.as_f64()).unwrap_or(255.0) as f32 / 255.0;
            let b = p.get("b").and_then(|v| v.as_f64()).unwrap_or(255.0) as f32 / 255.0;
            let id = doc.alloc_layer_id();
            let layer = Layer::with_id(id, name, LayerContent::SolidFill(Pixel::new(r, g, b, 1.0)));
            doc.layers.push(layer);
            doc.active_layer_id = Some(id);
        }
        "add_adjustment_layer" => {
            let kind = p.get("kind").and_then(|v| v.as_str()).unwrap_or("invert");
            let spec = match kind {
                "vibrance" => AdjustmentSpec::Vibrance {
                    vibrance: p.get("vibrance").and_then(|v| v.as_f64()).unwrap_or(25.0) as f32,
                    saturation: p.get("saturation").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                },
                "brightness_contrast" => AdjustmentSpec::BrightnessContrast {
                    brightness: p.get("brightness").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                    contrast: p.get("contrast").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32,
                    legacy: p.get("legacy").and_then(|v| v.as_bool()).unwrap_or(false),
                },
                "threshold" => AdjustmentSpec::Threshold {
                    level: p.get("level").and_then(|v| v.as_u64()).unwrap_or(128) as u8,
                },
                "posterize" => AdjustmentSpec::Posterize {
                    levels: p.get("levels").and_then(|v| v.as_u64()).unwrap_or(4) as u16,
                },
                _ => AdjustmentSpec::Invert,
            };
            doc.add_adjustment_layer(format!("Adjustment ({kind})"), spec, None);
        }
        "add_layer_mask" => {
            let lid = resolve_target_layer_id(doc, req.layer_id)?;
            let fill = if p.get("hideAll").and_then(|v| v.as_bool()).unwrap_or(false) {
                0u8
            } else {
                255u8
            };
            let mask = Surface::filled(doc.width, doc.height, [fill, fill, fill, 255]);
            doc.layer_mut(lid).unwrap().mask = Some(Arc::new(mask));
        }
        "flatten_image" | "merge_visible" => {
            let flat = composite_document(doc).map_err(|e| e.to_string())?;
            doc.layers.clear();
            doc.add_background_layer(flat);
        }

        // ---- Canvas & Transform ----
        "resize_image" => {
            let nw = p
                .get("width")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "resize_image requires 'width'".to_string())?
                as u32;
            let nh = p
                .get("height")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "resize_image requires 'height'".to_string())?
                as u32;
            let method = parse_resampling(
                p.get("method")
                    .and_then(|v| v.as_str())
                    .unwrap_or("bicubic"),
            );
            for layer in &mut doc.layers {
                if let LayerContent::Raster(s) = &mut layer.content {
                    let resized = resize(s, nw, nh, method).map_err(|e| e.to_string())?;
                    *s = Arc::new(resized);
                }
            }
            doc.width = nw;
            doc.height = nh;
            doc.selection = None;
        }
        "resize_canvas" => {
            let nw = p
                .get("width")
                .and_then(|v| v.as_u64())
                .unwrap_or(doc.width as u64) as u32;
            let nh = p
                .get("height")
                .and_then(|v| v.as_u64())
                .unwrap_or(doc.height as u64) as u32;
            let dx = ((nw as i32) - (doc.width as i32)) / 2;
            let dy = ((nh as i32) - (doc.height as i32)) / 2;
            for layer in &mut doc.layers {
                if let LayerContent::Raster(s) = &mut layer.content {
                    let mut canvas = Surface::new_with_depth(nw, nh, s.depth(), s.color_encoding());
                    for y in 0..s.height() {
                        let ty = y as i32 + dy;
                        if ty < 0 || ty >= nh as i32 {
                            continue;
                        }
                        for x in 0..s.width() {
                            let tx = x as i32 + dx;
                            if tx < 0 || tx >= nw as i32 {
                                continue;
                            }
                            canvas.set_pixel_f32(tx as u32, ty as u32, s.get_pixel_f32(x, y));
                        }
                    }
                    *s = Arc::new(canvas);
                }
            }
            doc.width = nw;
            doc.height = nh;
            doc.selection = None;
        }
        "crop" => {
            let x0 = p.get("x").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let y0 = p.get("y").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let cw = p
                .get("width")
                .and_then(|v| v.as_u64())
                .unwrap_or(doc.width as u64) as u32;
            let ch = p
                .get("height")
                .and_then(|v| v.as_u64())
                .unwrap_or(doc.height as u64) as u32;
            for layer in &mut doc.layers {
                if let LayerContent::Raster(s) = &mut layer.content {
                    let mut cropped =
                        Surface::new_with_depth(cw, ch, s.depth(), s.color_encoding());
                    for y in 0..ch {
                        let sy = y0 + y;
                        if sy >= s.height() {
                            continue;
                        }
                        for x in 0..cw {
                            let sx = x0 + x;
                            if sx >= s.width() {
                                continue;
                            }
                            cropped.set_pixel_f32(x, y, s.get_pixel_f32(sx, sy));
                        }
                    }
                    *s = Arc::new(cropped);
                }
            }
            doc.width = cw;
            doc.height = ch;
            doc.selection = None;
        }
        "flip_horizontal" => {
            for layer in &mut doc.layers {
                if let LayerContent::Raster(s) = &mut layer.content {
                    let (w, h) = (s.width(), s.height());
                    let mut out = Surface::new_with_depth(w, h, s.depth(), s.color_encoding());
                    for y in 0..h {
                        for x in 0..w {
                            out.set_pixel_f32(w - 1 - x, y, s.get_pixel_f32(x, y));
                        }
                    }
                    *s = Arc::new(out);
                }
            }
        }
        "flip_vertical" => {
            for layer in &mut doc.layers {
                if let LayerContent::Raster(s) = &mut layer.content {
                    let (w, h) = (s.width(), s.height());
                    let mut out = Surface::new_with_depth(w, h, s.depth(), s.color_encoding());
                    for y in 0..h {
                        for x in 0..w {
                            out.set_pixel_f32(x, h - 1 - y, s.get_pixel_f32(x, y));
                        }
                    }
                    *s = Arc::new(out);
                }
            }
        }
        "rotate_90_cw" | "rotate_90_ccw" | "rotate_180" => {
            let (ow, oh) = (doc.width, doc.height);
            let (nw, nh) = if cmd == "rotate_180" {
                (ow, oh)
            } else {
                (oh, ow)
            };
            for layer in &mut doc.layers {
                if let LayerContent::Raster(s) = &mut layer.content {
                    let mut out = Surface::new_with_depth(nw, nh, s.depth(), s.color_encoding());
                    for y in 0..s.height() {
                        for x in 0..s.width() {
                            let (nx, ny) = match cmd {
                                "rotate_90_cw" => (s.height() - 1 - y, x),
                                "rotate_90_ccw" => (y, s.width() - 1 - x),
                                _ => (s.width() - 1 - x, s.height() - 1 - y),
                            };
                            if nx < nw && ny < nh {
                                out.set_pixel_f32(nx, ny, s.get_pixel_f32(x, y));
                            }
                        }
                    }
                    *s = Arc::new(out);
                }
            }
            doc.width = nw;
            doc.height = nh;
            doc.selection = None;
        }

        // ---- Selections & Guides ----
        "select_all" => doc.selection = Some(Arc::new(SelectionMask::full(doc.width, doc.height))),
        "deselect" => doc.selection = None,
        "select_rect" => {
            let x = p.get("x").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let y = p.get("y").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            let w = p
                .get("width")
                .and_then(|v| v.as_u64())
                .unwrap_or(doc.width as u64) as u32;
            let h = p
                .get("height")
                .and_then(|v| v.as_u64())
                .unwrap_or(doc.height as u64) as u32;
            doc.selection = Some(Arc::new(SelectionMask::rect(
                doc.width, doc.height, x, y, w, h,
            )));
        }
        "invert_selection" => {
            if let Some(sel) = &doc.selection {
                let cov: Vec<u8> = sel.coverage.iter().map(|&v| 255 - v).collect();
                doc.selection = Some(Arc::new(SelectionMask {
                    width: sel.width,
                    height: sel.height,
                    coverage: cov,
                }));
            }
        }
        "feather_selection" => {
            let rad = p.get("radius").and_then(|v| v.as_f64()).unwrap_or(2.0);
            if let Some(sel) = &doc.selection {
                let mut surf = Surface::new(sel.width, sel.height);
                for (i, &c) in sel.coverage.iter().enumerate() {
                    let b = surf.bytes_mut();
                    b[i * 4] = c;
                    b[i * 4 + 1] = c;
                    b[i * 4 + 2] = c;
                    b[i * 4 + 3] = 255;
                }
                let feathered = feather_mask(&surf, rad);
                let cov: Vec<u8> = feathered.bytes().chunks_exact(4).map(|px| px[0]).collect();
                doc.selection = Some(Arc::new(SelectionMask {
                    width: sel.width,
                    height: sel.height,
                    coverage: cov,
                }));
            }
        }
        "add_guide" => {
            let pos = p.get("position").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let horiz = p.get("orientation").and_then(|v| v.as_str()) != Some("vertical");
            doc.guides.push(if horiz {
                Guide::Horizontal(pos)
            } else {
                Guide::Vertical(pos)
            });
        }
        "clear_guides" => doc.guides.clear(),

        // ---- GPU-Accelerated & Calibrated Tone/Color Adjustments ----
        "invert" => mutate_target_raster(doc, req.layer_id, |s| engine.invert(s))?,
        "black_white" => {
            let w = BlackWhiteWeights {
                red: p.get("red").and_then(|v| v.as_f64()).unwrap_or(40.0) as f32,
                yellow: p.get("yellow").and_then(|v| v.as_f64()).unwrap_or(60.0) as f32,
                green: p.get("green").and_then(|v| v.as_f64()).unwrap_or(40.0) as f32,
                cyan: p.get("cyan").and_then(|v| v.as_f64()).unwrap_or(60.0) as f32,
                blue: p.get("blue").and_then(|v| v.as_f64()).unwrap_or(20.0) as f32,
                magenta: p.get("magenta").and_then(|v| v.as_f64()).unwrap_or(80.0) as f32,
            };
            let tint = p.get("tint").and_then(|v| v.as_array()).map(|a| {
                [
                    a.first().and_then(|v| v.as_u64()).unwrap_or(225) as u8,
                    a.get(1).and_then(|v| v.as_u64()).unwrap_or(211) as u8,
                    a.get(2).and_then(|v| v.as_u64()).unwrap_or(179) as u8,
                ]
            });
            mutate_target_raster(doc, req.layer_id, |s| {
                if tint.is_some() || s.depth() != PixelDepth::U8 {
                    *s = black_and_white_calibrated(
                        s,
                        [
                            w.red.round() as i32,
                            w.yellow.round() as i32,
                            w.green.round() as i32,
                            w.cyan.round() as i32,
                            w.blue.round() as i32,
                            w.magenta.round() as i32,
                        ],
                        tint,
                    );
                } else {
                    engine.black_white(s, w);
                }
            })?;
        }
        "brightness_contrast" => {
            let b = p.get("brightness").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let c = p.get("contrast").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
            let legacy = p.get("legacy").and_then(|v| v.as_bool()).unwrap_or(false);
            mutate_target_raster(doc, req.layer_id, |s| {
                *s = brightness_contrast(s, b, c, legacy)
            })?;
        }
        "levels" => {
            let ch = LevelsChannel {
                input_black: p.get("inputBlack").and_then(|v| v.as_u64()).unwrap_or(0) as u8,
                input_white: p.get("inputWhite").and_then(|v| v.as_u64()).unwrap_or(255) as u8,
                gamma: p.get("gamma").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32,
                output_black: p.get("outputBlack").and_then(|v| v.as_u64()).unwrap_or(0) as u8,
                output_white: p.get("outputWhite").and_then(|v| v.as_u64()).unwrap_or(255) as u8,
            };
            mutate_target_raster(doc, req.layer_id, |s| {
                if s.depth() == PixelDepth::U8 {
                    let lut = build_levels_lut8(ch);
                    engine.apply_lut_rgb8(s, &lut, &lut, &lut);
                } else {
                    *s = levels(
                        s,
                        LevelsParams {
                            rgb: ch,
                            ..Default::default()
                        },
                    );
                }
            })?;
        }
        "curves" => {
            let pts: Vec<CurvePoint> = p
                .get("points")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|pt| {
                            let arr = pt.as_array()?;
                            Some(CurvePoint {
                                input: arr.first()?.as_u64()? as u8,
                                output: arr.get(1)?.as_u64()? as u8,
                            })
                        })
                        .collect()
                })
                .unwrap_or_else(|| {
                    vec![
                        CurvePoint {
                            input: 0,
                            output: 0,
                        },
                        CurvePoint {
                            input: 255,
                            output: 255,
                        },
                    ]
                });
            let cp = CurvesParams {
                rgb: CurveChannel { points: pts },
                ..Default::default()
            };
            mutate_target_raster(doc, req.layer_id, |s| *s = curves(s, &cp))?;
        }
        "exposure" => {
            let exp = p.get("exposure").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let off = p.get("offset").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let gam = p.get("gamma").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
            mutate_target_raster(doc, req.layer_id, |s| *s = exposure(s, exp, off, gam))?;
        }
        "color_balance" => {
            let cb = ColorBalanceParams {
                midtones: ColorBalanceTriplet {
                    cyan_red: p.get("cyanRed").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                    magenta_green: p.get("magentaGreen").and_then(|v| v.as_i64()).unwrap_or(0)
                        as i32,
                    yellow_blue: p.get("yellowBlue").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                },
                preserve_luminosity: p
                    .get("preserveLuminosity")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                ..Default::default()
            };
            mutate_target_raster(doc, req.layer_id, |s| *s = color_balance(s, cb))?;
        }
        "hue_saturation" => {
            let hs = HueSaturationParams {
                master: HueSatValues {
                    hue: p.get("hue").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                    saturation: p.get("saturation").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                    lightness: p.get("lightness").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                },
                colorize: p.get("colorize").and_then(|v| v.as_bool()).unwrap_or(false),
                ..Default::default()
            };
            mutate_target_raster(doc, req.layer_id, |s| *s = hue_saturation(s, &hs))?;
        }
        "vibrance" => {
            let vib = p.get("vibrance").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let sat = p.get("saturation").and_then(|v| v.as_f64()).unwrap_or(0.0);
            mutate_target_raster(doc, req.layer_id, |s| engine.vibrance(s, vib, sat))?;
        }
        "desaturate" => mutate_target_raster(doc, req.layer_id, |s| *s = desaturate(s))?,
        "photo_filter" => {
            let rgb = [
                p.get("r").and_then(|v| v.as_u64()).unwrap_or(236) as u8,
                p.get("g").and_then(|v| v.as_u64()).unwrap_or(138) as u8,
                p.get("b").and_then(|v| v.as_u64()).unwrap_or(0) as u8,
            ];
            let density = p.get("density").and_then(|v| v.as_f64()).unwrap_or(25.0);
            let pres = p
                .get("preserveLuminosity")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            mutate_target_raster(doc, req.layer_id, |s| {
                engine.photo_filter(s, rgb, density, pres)
            })?;
        }
        "channel_mixer" => {
            let mono = p
                .get("monochrome")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mat = [
                [
                    p.get("rr").and_then(|v| v.as_f64()).unwrap_or(100.0),
                    p.get("rg").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    p.get("rb").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    0.0,
                ],
                [
                    p.get("gr").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    p.get("gg").and_then(|v| v.as_f64()).unwrap_or(100.0),
                    p.get("gb").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    0.0,
                ],
                [
                    p.get("br").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    p.get("bg").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    p.get("bb").and_then(|v| v.as_f64()).unwrap_or(100.0),
                    0.0,
                ],
            ];
            mutate_target_raster(doc, req.layer_id, |s| *s = channel_mixer(s, mat, mono))?;
        }
        "selective_color" => {
            let mut adj = [[0i32; 4]; 9];
            let range = (p.get("range").and_then(|v| v.as_u64()).unwrap_or(0) as usize).min(8);
            adj[range] = [
                p.get("cyan").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                p.get("magenta").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                p.get("yellow").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
                p.get("black").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            ];
            let rel = p.get("relative").and_then(|v| v.as_bool()).unwrap_or(true);
            mutate_target_raster(doc, req.layer_id, |s| *s = selective_color(s, adj, rel))?;
        }
        "gradient_map" => {
            let stops = vec![
                GradientStop {
                    location: 0.0,
                    rgb: [
                        p.get("r0").and_then(|v| v.as_u64()).unwrap_or(15) as u8,
                        p.get("g0").and_then(|v| v.as_u64()).unwrap_or(20) as u8,
                        p.get("b0").and_then(|v| v.as_u64()).unwrap_or(60) as u8,
                    ],
                },
                GradientStop {
                    location: 1.0,
                    rgb: [
                        p.get("r1").and_then(|v| v.as_u64()).unwrap_or(250) as u8,
                        p.get("g1").and_then(|v| v.as_u64()).unwrap_or(220) as u8,
                        p.get("b1").and_then(|v| v.as_u64()).unwrap_or(140) as u8,
                    ],
                },
            ];
            let rev = p.get("reverse").and_then(|v| v.as_bool()).unwrap_or(false);
            mutate_target_raster(doc, req.layer_id, |s| *s = gradient_map(s, &stops, rev))?;
        }
        "equalize" => mutate_target_raster(doc, req.layer_id, |s| *s = equalize(s))?,
        "posterize" => {
            let lv = p
                .get("levels")
                .and_then(|v| v.as_u64())
                .unwrap_or(4)
                .clamp(2, 255) as i32;
            let mut lut = [0u8; 256];
            for (i, slot) in lut.iter_mut().enumerate() {
                let q = (((i as i32) * (lv - 1) + 127) / 255) * 255 / (lv - 1);
                *slot = q.clamp(0, 255) as u8;
            }
            mutate_target_raster(doc, req.layer_id, |s| {
                engine.apply_lut_rgb8(s, &lut, &lut, &lut)
            })?;
        }
        "threshold" => {
            let th = p
                .get("level")
                .and_then(|v| v.as_u64())
                .unwrap_or(128)
                .clamp(1, 255) as i32;
            mutate_target_raster(doc, req.layer_id, |s| {
                if s.depth() == PixelDepth::U8 {
                    for px in s.bytes_mut().chunks_exact_mut(4) {
                        let l = (px[0] as i32 * 9830
                            + px[1] as i32 * 19334
                            + px[2] as i32 * 3604
                            + 16384)
                            >> 15;
                        let v = if l >= th { 255 } else { 0 };
                        px[0] = v;
                        px[1] = v;
                        px[2] = v;
                    }
                }
            })?;
        }

        // ---- GPU-Accelerated & Calibrated Filters ----
        "gaussian_blur" => {
            let r = p.get("radius").and_then(|v| v.as_f64()).unwrap_or(4.0);
            mutate_target_raster(doc, req.layer_id, |s| engine.gaussian_blur(s, r))?;
        }
        "box_blur" => {
            let r = p.get("radius").and_then(|v| v.as_u64()).unwrap_or(3) as usize;
            mutate_target_raster(doc, req.layer_id, |s| *s = box_blur(s, r))?;
        }
        "unsharp_mask" => {
            let amt = p.get("amount").and_then(|v| v.as_f64()).unwrap_or(150.0);
            let rad = p.get("radius").and_then(|v| v.as_f64()).unwrap_or(2.0);
            let thr = p.get("threshold").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
            mutate_target_raster(doc, req.layer_id, |s| engine.unsharp_mask(s, amt, rad, thr))?;
        }
        "high_pass" => {
            let r = p.get("radius").and_then(|v| v.as_f64()).unwrap_or(6.0);
            mutate_target_raster(doc, req.layer_id, |s| engine.high_pass(s, r))?;
        }
        "motion_blur" => {
            let ang = p.get("angle").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let dist = p.get("distance").and_then(|v| v.as_f64()).unwrap_or(20.0);
            mutate_target_raster(doc, req.layer_id, |s| engine.motion_blur(s, ang, dist))?;
        }
        "surface_blur" => {
            let rad = p.get("radius").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
            let thr = p.get("threshold").and_then(|v| v.as_u64()).unwrap_or(25) as u8;
            mutate_target_raster(doc, req.layer_id, |s| engine.surface_blur(s, rad, thr))?;
        }
        "mosaic" => {
            let cell = p.get("cellSize").and_then(|v| v.as_u64()).unwrap_or(16) as usize;
            mutate_target_raster(doc, req.layer_id, |s| engine.mosaic(s, cell))?;
        }
        "blur_3x3" => mutate_target_raster(doc, req.layer_id, |s| *s = blur_3x3(s))?,
        "sharpen_3x3" => mutate_target_raster(doc, req.layer_id, |s| *s = sharpen_3x3(s))?,
        "sharpen_more_3x3" => {
            mutate_target_raster(doc, req.layer_id, |s| *s = sharpen_more_3x3(s))?
        }
        "median" => {
            let r = p.get("radius").and_then(|v| v.as_u64()).unwrap_or(2) as usize;
            mutate_target_raster(doc, req.layer_id, |s| *s = median(s, r))?;
        }
        "dust_and_scratches" => {
            let r = p.get("radius").and_then(|v| v.as_u64()).unwrap_or(2) as usize;
            let thr = p.get("threshold").and_then(|v| v.as_u64()).unwrap_or(10) as u8;
            mutate_target_raster(doc, req.layer_id, |s| *s = dust_and_scratches(s, r, thr))?;
        }
        "emboss" => {
            let ang = p.get("angle").and_then(|v| v.as_f64()).unwrap_or(135.0);
            let h = p.get("height").and_then(|v| v.as_i64()).unwrap_or(3) as i32;
            let amt = p.get("amount").and_then(|v| v.as_u64()).unwrap_or(100) as i32;
            mutate_target_raster(doc, req.layer_id, |s| *s = emboss(s, ang, h, amt))?;
        }
        "find_edges" => mutate_target_raster(doc, req.layer_id, |s| *s = find_edges(s))?,
        "solarize" => mutate_target_raster(doc, req.layer_id, |s| *s = solarize(s))?,

        // ---- GPU-Accelerated & Calibrated Distortions ----
        "pinch" => {
            let amt = p.get("amount").and_then(|v| v.as_f64()).unwrap_or(50.0);
            mutate_target_raster(doc, req.layer_id, |s| engine.pinch(s, amt))?;
        }
        "twirl" => {
            let ang = p.get("angle").and_then(|v| v.as_f64()).unwrap_or(90.0);
            mutate_target_raster(doc, req.layer_id, |s| engine.twirl(s, ang))?;
        }
        "spherize" => {
            let amt = p.get("amount").and_then(|v| v.as_f64()).unwrap_or(75.0);
            let mode = match p.get("mode").and_then(|v| v.as_str()).unwrap_or("normal") {
                "horizontal" | "horizontalOnly" => SphereMode::HorizontalOnly,
                "vertical" | "verticalOnly" => SphereMode::VerticalOnly,
                _ => SphereMode::Normal,
            };
            mutate_target_raster(doc, req.layer_id, |s| engine.spherize(s, amt, mode))?;
        }
        "polar_coordinates" => {
            let mode = match p.get("mode").and_then(|v| v.as_str()).unwrap_or("") {
                "polarToRectangular" | "polar_to_rect" => PolarMode::PolarToRectangular,
                _ => PolarMode::RectangularToPolar,
            };
            mutate_target_raster(doc, req.layer_id, |s| *s = polar_coordinates(s, mode))?;
        }
        "zigzag" => {
            let amt = p.get("amount").and_then(|v| v.as_f64()).unwrap_or(30.0);
            let ridges = p.get("ridges").and_then(|v| v.as_f64()).unwrap_or(5.0);
            let style = match p
                .get("style")
                .and_then(|v| v.as_str())
                .unwrap_or("pondRipples")
            {
                "aroundCenter" | "around_center" => ZigZagStyle::AroundCenter,
                "outFromCenter" | "out_from_center" => ZigZagStyle::OutFromCenter,
                _ => ZigZagStyle::PondRipples,
            };
            mutate_target_raster(doc, req.layer_id, |s| *s = zigzag(s, amt, ridges, style))?;
        }
        "ripple" => {
            let amt = p.get("amount").and_then(|v| v.as_f64()).unwrap_or(100.0);
            let sz = match p.get("size").and_then(|v| v.as_str()).unwrap_or("medium") {
                "small" => RippleSize::Small,
                "large" => RippleSize::Large,
                _ => RippleSize::Medium,
            };
            mutate_target_raster(doc, req.layer_id, |s| *s = ripple(s, amt, sz))?;
        }
        "radial_blur_zoom" => {
            let amt = p.get("amount").and_then(|v| v.as_f64()).unwrap_or(20.0);
            let cx = p.get("centerX").and_then(|v| v.as_f64()).unwrap_or(0.5);
            let cy = p.get("centerY").and_then(|v| v.as_f64()).unwrap_or(0.5);
            let quality = match p
                .get("quality")
                .and_then(|v| v.as_str())
                .unwrap_or("good")
                .to_ascii_lowercase()
                .as_str()
            {
                "draft" => russet_imaging::RadialBlurQuality::Draft,
                "best" => russet_imaging::RadialBlurQuality::Best,
                _ => russet_imaging::RadialBlurQuality::Good,
            };
            mutate_target_raster(doc, req.layer_id, |s| {
                *s = radial_blur_zoom_with_quality(s, amt, cx, cy, quality)
            })?;
        }

        // ---- Layer Styles (`lfx2`) & Color Management ----
        "apply_layer_style" => {
            let bg =
                Surface::new_with_depth(doc.width, doc.height, PixelDepth::U8, ColorEncoding::SRgb);
            let spec = LayerStyleSpec {
                drop_shadow: p
                    .get("dropShadow")
                    .and_then(|v| v.as_bool())
                    .filter(|&b| b)
                    .map(|_| DropShadowStyle {
                        enabled: true,
                        distance: p.get("distance").and_then(|v| v.as_f64()).unwrap_or(5.0),
                        size: p.get("size").and_then(|v| v.as_f64()).unwrap_or(5.0),
                        ..Default::default()
                    }),
                inner_shadow: p
                    .get("innerShadow")
                    .and_then(|v| v.as_bool())
                    .filter(|&b| b)
                    .map(|_| InnerShadowStyle {
                        enabled: true,
                        blend_mode: BlendMode::Multiply,
                        color: [0, 0, 0],
                        opacity: 0.75,
                        angle_degrees: 120.0,
                        distance: 5.0,
                        choke_percent: 0.0,
                        size: 5.0,
                        ..Default::default()
                    }),
                outer_glow: p
                    .get("outerGlow")
                    .and_then(|v| v.as_bool())
                    .filter(|&b| b)
                    .map(|_| OuterGlowStyle {
                        enabled: true,
                        blend_mode: BlendMode::Screen,
                        color: [255, 255, 190],
                        opacity: 0.75,
                        spread_percent: 0.0,
                        size: 5.0,
                        ..Default::default()
                    }),
                color_overlay: p.get("colorOverlay").and_then(|v| v.as_array()).map(|a| {
                    ColorOverlayStyle {
                        enabled: true,
                        blend_mode: BlendMode::Normal,
                        opacity: 1.0,
                        color: [
                            a.first().and_then(|v| v.as_u64()).unwrap_or(255) as u8,
                            a.get(1).and_then(|v| v.as_u64()).unwrap_or(0) as u8,
                            a.get(2).and_then(|v| v.as_u64()).unwrap_or(0) as u8,
                        ],
                    }
                }),
                bevel_emboss: p
                    .get("bevelEmboss")
                    .and_then(|v| v.as_bool())
                    .filter(|&b| b)
                    .map(|_| russet_imaging::layer_styles::BevelEmbossStyle {
                        enabled: true,
                        size: p.get("bevelSize").and_then(|v| v.as_f64()).unwrap_or(5.0),
                        depth_percent: p
                            .get("bevelDepth")
                            .and_then(|v| v.as_f64())
                            .unwrap_or(100.0),
                        ..Default::default()
                    }),
                inner_glow: p
                    .get("innerGlow")
                    .and_then(|v| v.as_bool())
                    .filter(|&b| b)
                    .map(|_| russet_imaging::layer_styles::InnerGlowStyle {
                        enabled: true,
                        size: p
                            .get("innerGlowSize")
                            .and_then(|v| v.as_f64())
                            .unwrap_or(5.0),
                        ..Default::default()
                    }),
                satin: p
                    .get("satin")
                    .and_then(|v| v.as_bool())
                    .filter(|&b| b)
                    .map(|_| russet_imaging::layer_styles::SatinStyle {
                        enabled: true,
                        ..Default::default()
                    }),
                gradient_overlay: p
                    .get("gradientOverlay")
                    .and_then(|v| v.as_bool())
                    .filter(|&b| b)
                    .map(|_| russet_imaging::layer_styles::GradientOverlayStyle {
                        enabled: true,
                        ..Default::default()
                    }),
                stroke: p
                    .get("strokeSize")
                    .and_then(|v| v.as_u64())
                    .map(|sz| StrokeStyle {
                        enabled: true,
                        size: sz as u32,
                        position: StrokePosition::Outside,
                        blend_mode: BlendMode::Normal,
                        opacity: 1.0,
                        color: [0, 0, 0],
                        gradient: None,
                    }),
                ..Default::default()
            };
            mutate_target_raster(doc, req.layer_id, |s| {
                *s = render_layer_style(s, &bg, &spec)
            })?;
        }
        "convert_profile" => {
            let src =
                parse_working_space(p.get("source").and_then(|v| v.as_str()).unwrap_or("srgb"));
            let dst = parse_working_space(p.get("target").and_then(|v| v.as_str()).unwrap_or("p3"));
            for layer in &mut doc.layers {
                if let LayerContent::Raster(s) = &mut layer.content {
                    let converted =
                        convert_surface_profile(s, src, dst, RenderingIntent::RelativeColorimetric);
                    *s = Arc::new(converted);
                }
            }
            doc.icc_profile = Some(Arc::new(dst.to_icc_bytes()));
        }

        other => {
            if !crate::commands_ext::try_execute_extended(other, doc, req.layer_id, p)? {
                return Err(format!("unknown command '{other}'"));
            }
        }
    }
    Ok(None)
}
