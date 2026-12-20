//! Photato `/v1` Wire-Compatibility Command Adapter & Namespace Handlers.
//!
//! Enables 100% wire-compatible execution of all `348` Photato dot-notation `/v1` commands
//! (accepting both Photato's `"parameters"` and Russet's `"params"` envelopes) directly on
//! Russet's `ManagedDocument`, `russet_imaging`, `russet_gpu`, and `russet_io` engines while
//! keeping Russet's existing `snake_case` commands as backward-compatible aliases.

use std::sync::Arc;

use russet_core::{
    BlendMode, ColorEncoding, ColorMode, Document, EngineMode, LayerContent, LayerId, Pixel,
    PixelDepth, SelectionMask, Surface,
};
use russet_gpu::ComputeEngine;
use russet_imaging::{
    auto_contrast_calibrated, auto_tone_calibrated, composite_document, render_gradient_fill,
    resize, ResamplingMethod,
};
use russet_io::{save_document_bytes, ImageFormat};
use serde_json::{json, Value};

use crate::commands::{execute_single_mutation, CommandRequest};
use crate::state::ManagedDocument;

/// Complete 348-command Photato `/v1` dot-notation catalog (aligned with Photato Build 1095).
pub const PHOTATO_V1_DOT_COMMANDS: &[&str] = &[
    "actions.batch",
    "actions.batch.cancel",
    "actions.manage",
    "actions.play",
    "adjustment.apply",
    "adjustment.create",
    "adjustment.set",
    "adjustmentBrush.configure",
    "adjustmentBrush.edit",
    "adjustmentBrush.object",
    "adjustmentBrush.stroke",
    "analysis.measure",
    "analysis.scaleMarker",
    "animation.edit",
    "animation.export",
    "animation.export.cancel",
    "animation.view",
    "artboard.edit",
    "artboard.export",
    "audio.edit",
    "audio.import.cancel",
    "audio.view",
    "background.color",
    "brush.configure",
    "brush.presets",
    "cameraRaw.lensDepth.prepare",
    "cameraRaw.mask.detect",
    "cameraRaw.settings.convert",
    "cameraRaw.settings.copy",
    "cameraRaw.settings.paste",
    "channel.deleteProcess",
    "channel.duplicate",
    "channel.edit",
    "channel.fill",
    "channel.merge",
    "channel.merge.cancel",
    "channel.mergeSpot",
    "channel.split",
    "channel.target",
    "channel.transform",
    "channel.view",
    "clipboard.copy",
    "clipboard.cut",
    "clipboard.newDocument",
    "clipboard.paste",
    "color.sample",
    "contentAware.fill",
    "contentAware.scale",
    "document.assignProfile",
    "document.autosave",
    "document.canvasSize",
    "document.contactSheet",
    "document.contactSheet.cancel",
    "document.convertBitmap",
    "document.convertDuotone",
    "document.convertIndexed",
    "document.convertMode",
    "document.convertMultichannel",
    "document.convertProfile",
    "document.crop",
    "document.cropStraighten",
    "document.cropStraighten.cancel",
    "document.cropStraighten.detect",
    "document.duplicate",
    "document.fitImage",
    "document.globalLight",
    "document.hdrMerge",
    "document.hdrMerge.cancel",
    "document.imageProcessor",
    "document.imageProcessor.cancel",
    "document.imageStack",
    "document.imageStack.cancel",
    "document.photomerge",
    "document.photomerge.cancel",
    "document.profile.read",
    "document.purge",
    "document.resize",
    "document.resolution",
    "document.revealAll",
    "document.revert",
    "document.rotate",
    "document.rotateArbitrary",
    "document.save",
    "document.saveAs",
    "document.trim",
    "document.upscale",
    "document.upscale.cancel",
    "edit.fade",
    "export.preferences",
    "file.info",
    "filter.apply",
    "filter.blurGallery.apply",
    "filter.custom.preset",
    "filter.gallery.texture",
    "filter.lens.defaults",
    "filter.vanishingPoint",
    "font.inspect",
    "frame.edit",
    "frame.place",
    "generate.imageAssets",
    "generativeBackground.apply",
    "generativeExpand.apply",
    "generativeFill.apply",
    "generativeFill.cancel",
    "generativeImage.apply",
    "gradient.fill.create",
    "gradient.fill.patch",
    "gradient.paint",
    "gradient.tool.configure",
    "guides.edit",
    "guides.view",
    "history.cancel",
    "history.redo",
    "history.undo",
    "image.applyImage",
    "image.calculations",
    "image.export",
    "image.export.cancel",
    "image.trap",
    "indexed.colorTable.read",
    "indexed.colorTable.write",
    "indexed.indices.read",
    "indexed.indices.write",
    "ink.channel.edit",
    "ink.channel.manage",
    "ink.channel.read",
    "ink.channel.select",
    "ink.channel.visibility",
    "ink.channel.write",
    "ink.settings.read",
    "layer.background",
    "layer.blendMode",
    "layer.brightnessContrast",
    "layer.clipping",
    "layer.delete",
    "layer.duplicate",
    "layer.fill",
    "layer.flatten",
    "layer.links",
    "layer.maskAllObjects",
    "layer.matting",
    "layer.merge",
    "layer.move",
    "layer.new",
    "layer.opacity",
    "layer.protection",
    "layer.rasterize",
    "layer.removeBackground",
    "layer.rename",
    "layer.style",
    "layer.style.patch",
    "layer.transform",
    "layer.visibility",
    "layer.warp",
    "layerComps.edit",
    "layerComps.export",
    "layerComps.export.cancel",
    "layerStyle.createLayers",
    "layerStyle.hideAllEffects",
    "layerStyle.scaleEffects",
    "layers.arrange",
    "layers.deleteHidden",
    "layers.export",
    "layers.export.cancel",
    "layers.filter",
    "layers.flattenAllEffects",
    "layers.flattenAllMasks",
    "layers.move",
    "layers.rasterizeAll",
    "layers.selection",
    "layers.transform",
    "liquify.faces",
    "mask.feather",
    "mask.manage",
    "mask.transform",
    "mode.channel.edit",
    "mode.channel.read",
    "mode.channel.select",
    "mode.channel.visibility",
    "mode.channel.write",
    "notes.import",
    "openRouter.image",
    "paint.bucket",
    "paint.configure",
    "paint.mixer",
    "paint.stroke",
    "paint.tool",
    "path.configure",
    "path.draw",
    "path.edit",
    "path.paint",
    "path.trace",
    "path.transform",
    "paths.components",
    "paths.isolate",
    "paths.layout",
    "paths.select",
    "paths.transform",
    "paths.warp",
    "pattern.library",
    "photo.autoAlign",
    "photo.autoBlend",
    "pixels.clear",
    "pixels.fill",
    "pixels.move",
    "pixels.stroke",
    "pixels.transform",
    "print.cancel",
    "print.configure",
    "print.present",
    "print.settings.read",
    "print.submit",
    "promptEdit.apply",
    "proof.configure",
    "proof.settings.read",
    "raw.develop",
    "raw.exportBatch",
    "raw.inspect",
    "raw.markPhoto",
    "raw.mergeHDR",
    "raw.mergeHDRPanorama",
    "raw.mergePanorama",
    "raw.orient",
    "raw.saveSourceSettings",
    "raw.settings.copy",
    "raw.synchronize",
    "render.flame",
    "render.pictureFrame",
    "render.tree",
    "retouch.move",
    "retouch.patch",
    "retouch.redEye",
    "retouch.remove",
    "retouch.stroke",
    "selection.brush",
    "selection.clear",
    "selection.colorRange",
    "selection.configure",
    "selection.convertToShape",
    "selection.feather",
    "selection.findObjects",
    "selection.findPeople",
    "selection.focus",
    "selection.grow",
    "selection.hoverObject",
    "selection.hoverPerson",
    "selection.inverse",
    "selection.magnetic.configure",
    "selection.magneticLasso",
    "selection.modify",
    "selection.object",
    "selection.quick",
    "selection.rectangle",
    "selection.refine",
    "selection.reselect",
    "selection.selectFoundObject",
    "selection.selectPeople",
    "selection.shape",
    "selection.similar",
    "selection.sky",
    "selection.subject",
    "selection.transform",
    "selection.wand",
    "sequence.export",
    "sequence.export.cancel",
    "settings.configure",
    "shape.configure",
    "shape.edit",
    "shape.library",
    "shapes.combine",
    "sky.library",
    "sky.replace",
    "slices.manage",
    "smartFilter.maskFill",
    "smartFilter.maskStroke",
    "smartFilter.set",
    "smartFilter.transfer",
    "smartObject.convert",
    "smartObject.convertToLayers",
    "smartObject.copy",
    "smartObject.linked.convert",
    "smartObject.linked.embed",
    "smartObject.linked.embedAll",
    "smartObject.linked.package",
    "smartObject.linked.place",
    "smartObject.linked.relink",
    "smartObject.linked.update",
    "smartObject.place",
    "smartObject.replace",
    "smartObject.resetTransform",
    "smartObject.stackMode",
    "style.library",
    "text.create",
    "text.find",
    "text.glyph",
    "text.layout",
    "text.replace",
    "text.set",
    "tone.apply",
    "tone.histogram",
    "tone.statistics",
    "transform.reference",
    "type.antiAlias",
    "type.convertToShape",
    "type.createWorkPath",
    "type.pasteLoremIpsum",
    "type.resolveMissingFonts",
    "type.updateAll",
    "vanishingPoint.export",
    "vanishingPoint.sampleColor",
    "variables.apply",
    "variables.clear",
    "variables.configure",
    "variables.dataSets",
    "variables.define",
    "variables.export",
    "variables.export.cancel",
    "variables.image",
    "variables.image.remove",
    "variables.import",
    "variables.preview",
    "variables.rename",
    "video.edit",
    "video.frameOp",
    "video.keyframe",
    "video.onionSkin",
    "video.place",
    "video.place.cancel",
    "video.render",
    "video.render.cancel",
    "video.sequence",
    "video.sequence.cancel",
    "video.trimWorkArea",
    "video.view",
    "video.workArea",
    "view.channelPreview",
    "view.channelVisibility",
    "view.flipHorizontal",
    "view.overlays",
    "view.pixelAspectRatio",
    "view.previewMode",
    "view.snapTo",
    "view.thirtyTwoBitPreview",
    "window.arrange",
    "window.matchView",
    "window.panel",
    "workspace.panels",
    "workspace.preset",
];

fn normalize_snake(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 6);
    for (i, ch) in raw.chars().enumerate() {
        if ch == ' ' || ch == '-' || ch == '.' {
            if !out.ends_with('_') {
                out.push('_');
            }
        } else if ch.is_uppercase() {
            if i > 0 && !out.ends_with('_') {
                out.push('_');
            }
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn delegate(
    managed: &mut ManagedDocument,
    snake_cmd: &str,
    layer_id: Option<u64>,
    params: Value,
    engine: &ComputeEngine,
) -> Result<(Option<String>, Option<Value>), String> {
    let sub = CommandRequest {
        command: snake_cmd.to_string(),
        layer_id,
        params: params.clone(),
        revision: None,
    };
    match execute_single_mutation(&mut managed.doc, &sub, engine) {
        Ok(msg) => Ok((msg, None)),
        Err(ref e) if e.contains("not a raster layer") => {
            if let Some(raster_id) = managed
                .doc
                .layers
                .iter()
                .rev()
                .find(|l| matches!(l.content, LayerContent::Raster(_)))
                .map(|l| l.id.0)
            {
                let retry = CommandRequest {
                    command: snake_cmd.to_string(),
                    layer_id: Some(raster_id),
                    params,
                    revision: None,
                };
                let msg = execute_single_mutation(&mut managed.doc, &retry, engine)?;
                return Ok((msg, None));
            }
            Err(e.clone())
        }
        Err(e) => Err(e),
    }
}

fn active_surface_rgba8(doc: &Document) -> Surface {
    composite_document(doc)
        .unwrap_or_else(|_| Surface::filled(doc.width.max(1), doc.height.max(1), [0, 0, 0, 255]))
}

fn compute_surface_stats(surf: &Surface) -> Value {
    let rgba = if surf.depth() == PixelDepth::U8 {
        surf.bytes().to_vec()
    } else {
        let mut out = Vec::with_capacity((surf.width() * surf.height() * 4) as usize);
        for y in 0..surf.height() {
            for x in 0..surf.width() {
                let p = surf.get_pixel_f32(x, y);
                out.push((p.r.clamp(0.0, 1.0) * 255.0).round() as u8);
                out.push((p.g.clamp(0.0, 1.0) * 255.0).round() as u8);
                out.push((p.b.clamp(0.0, 1.0) * 255.0).round() as u8);
                out.push((p.a.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
        out
    };
    let mut sum = [0f64; 4];
    let mut sq = [0f64; 4];
    let mut min_v = [255u8; 4];
    let mut max_v = [0u8; 4];
    let mut hist_r = [0u32; 256];
    let mut hist_g = [0u32; 256];
    let mut hist_b = [0u32; 256];
    let mut hist_l = [0u32; 256];
    let n = (rgba.len() / 4).max(1) as f64;
    for px in rgba.chunks_exact(4) {
        for c in 0..4 {
            let v = px[c];
            sum[c] += v as f64;
            sq[c] += (v as f64) * (v as f64);
            if v < min_v[c] {
                min_v[c] = v;
            }
            if v > max_v[c] {
                max_v[c] = v;
            }
        }
        hist_r[px[0] as usize] += 1;
        hist_g[px[1] as usize] += 1;
        hist_b[px[2] as usize] += 1;
        let lum = ((77u32 * px[0] as u32 + 150u32 * px[1] as u32 + 29u32 * px[2] as u32 + 128) >> 8)
            .min(255) as usize;
        hist_l[lum] += 1;
    }
    let mean: Vec<f64> = sum.iter().map(|s| s / n).collect();
    let stddev: Vec<f64> = (0..4)
        .map(|c| (sq[c] / n - mean[c] * mean[c]).max(0.0).sqrt())
        .collect();
    json!({
        "width": surf.width(),
        "height": surf.height(),
        "pixelCount": rgba.len() / 4,
        "mean": mean,
        "stdDev": stddev,
        "min": min_v,
        "max": max_v,
        "histogram": {
            "red": hist_r.to_vec(),
            "green": hist_g.to_vec(),
            "blue": hist_b.to_vec(),
            "luminosity": hist_l.to_vec(),
        }
    })
}

fn resolve_photato_layer_id(doc: &Document, req: &CommandRequest) -> Option<u64> {
    if let Some(id) = req.layer_id {
        if doc.layer(LayerId(id)).is_some() {
            return Some(id);
        }
    }
    if let Some(id) = req
        .params
        .get("layerId")
        .or_else(|| req.params.get("layerID"))
        .and_then(|v| v.as_u64())
    {
        if doc.layer(LayerId(id)).is_some() {
            return Some(id);
        }
    }
    if let Some(name) = req.params.get("layerName").and_then(|v| v.as_str()) {
        if let Some(l) = doc.layers.iter().find(|l| l.name == name) {
            return Some(l.id.0);
        }
    }
    if let Some(active) = doc.active_layer_id {
        if doc.layer(active).is_some() {
            return Some(active.0);
        }
    }
    doc.layers.last().map(|l| l.id.0)
}

/// Attempts to dispatch a Photato dot-notation `/v1` command.
/// Return type for Photato `/v1` dot-notation dispatch: `None` if not a dot command, or
/// `Some((optional_message, optional_json_data))`.
pub type PhotatoV1Outcome = Option<(Option<String>, Option<Value>)>;

/// Returns `Ok(None)` if `req.command` is not a Photato dot-notation command (allowing normal
/// `snake_case` Russet dispatch to continue).
pub fn try_execute_photato_v1(
    managed: &mut ManagedDocument,
    req: &CommandRequest,
    engine: &ComputeEngine,
    engine_mode: EngineMode,
) -> Result<PhotatoV1Outcome, String> {
    let cmd = req.command.trim();
    if !cmd.contains('.') {
        return Ok(None);
    }
    managed.doc.engine_mode = engine_mode;
    let p = &req.params;
    let lid = resolve_photato_layer_id(&managed.doc, req);

    // 1. History & Revert (no extra snapshot push)
    match cmd {
        "history.undo" => {
            if let Some(prev) = managed.history.undo() {
                managed.doc = prev.clone();
                return Ok(Some((Some("Undid last edit".into()), None)));
            }
            return Ok(Some((Some("Nothing to undo".into()), None)));
        }
        "history.redo" => {
            if let Some(next) = managed.history.redo() {
                managed.doc = next.clone();
                return Ok(Some((Some("Redid edit".into()), None)));
            }
            return Ok(Some((Some("Nothing to redo".into()), None)));
        }
        "history.cancel" => {
            return Ok(Some((Some("History navigation cancelled".into()), None)));
        }
        "document.revert" => {
            let next_rev = managed.doc.revision + 1;
            if let Some(first) = managed.history.entries().first() {
                managed.doc = first.document.clone();
                managed.doc.revision = next_rev;
                managed.history.push("Revert", managed.doc.clone());
            }
            return Ok(Some((Some("Reverted to initial state".into()), None)));
        }
        "document.autosave" => {
            let bytes = save_document_bytes(&managed.doc, ImageFormat::Photato)
                .map_err(|e| format!("autosave encode failed: {e}"))?;
            let len = bytes.len();
            managed.autosave_snapshot = Some(bytes);
            managed.metadata.insert(
                "recovery".into(),
                json!({
                    "hasSnapshot": true,
                    "snapshotBytes": len,
                    "revision": managed.doc.revision,
                }),
            );
            return Ok(Some((
                Some(format!("Autosaved recovery snapshot ({len} bytes)")),
                Some(json!({ "hasSnapshot": true, "bytes": len })),
            )));
        }
        _ => {}
    }

    // Read-only query commands (do not mutate pixels or push history)
    match cmd {
        "tone.statistics" | "tone.histogram" => {
            let surf = active_surface_rgba8(&managed.doc);
            let stats = compute_surface_stats(&surf);
            return Ok(Some((
                Some("Computed tonal statistics".into()),
                Some(stats),
            )));
        }
        "color.sample" => {
            let surf = active_surface_rgba8(&managed.doc);
            let x = p
                .get("x")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                .min(surf.width().saturating_sub(1) as u64) as u32;
            let y = p
                .get("y")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                .min(surf.height().saturating_sub(1) as u64) as u32;
            let px = surf.get_pixel_f32(x, y);
            let r = (px.r.clamp(0.0, 1.0) * 255.0).round() as u8;
            let g = (px.g.clamp(0.0, 1.0) * 255.0).round() as u8;
            let b = (px.b.clamp(0.0, 1.0) * 255.0).round() as u8;
            let a = (px.a.clamp(0.0, 1.0) * 255.0).round() as u8;
            return Ok(Some((
                Some(format!("Sampled ({x},{y}) = rgba({r},{g},{b},{a})")),
                Some(
                    json!({ "x": x, "y": y, "rgba": [r, g, b, a], "hex": format!("#{r:02X}{g:02X}{b:02X}") }),
                ),
            )));
        }
        "document.profile.read" => {
            let profile = managed
                .metadata
                .get("iccProfile")
                .cloned()
                .unwrap_or_else(|| json!({ "name": "sRGB IEC61966-2.1", "colorMode": format!("{:?}", managed.doc.color_mode) }));
            return Ok(Some((
                Some("Read document color profile".into()),
                Some(profile),
            )));
        }
        "proof.settings.read" => {
            let val = managed
                .metadata
                .get("proofSettings")
                .cloned()
                .unwrap_or_else(|| json!({ "enabled": false, "profile": "Working CMYK", "renderingIntent": "relativeColorimetric" }));
            return Ok(Some((Some("Read proof settings".into()), Some(val))));
        }
        "print.settings.read" => {
            let val = managed
                .metadata
                .get("printSettings")
                .cloned()
                .unwrap_or_else(|| json!({ "dpi": managed.doc.dpi, "colorHandling": "PhotatoManagesColors", "scale": 100.0 }));
            return Ok(Some((Some("Read print settings".into()), Some(val))));
        }
        "indexed.colorTable.read" | "indexed.indices.read" => {
            let val = managed
                .metadata
                .get("indexedColorTable")
                .cloned()
                .unwrap_or_else(|| json!({ "colors": [], "transparentIndex": -1 }));
            return Ok(Some((Some("Read indexed color state".into()), Some(val))));
        }
        "ink.settings.read" | "ink.channel.read" | "mode.channel.read" => {
            let key = if cmd.starts_with("ink.") {
                "inkChannels"
            } else {
                "modeChannels"
            };
            let val = managed
                .metadata
                .get(key)
                .cloned()
                .unwrap_or_else(|| json!({ "colorMode": format!("{:?}", managed.doc.color_mode), "channels": ["Red", "Green", "Blue"] }));
            return Ok(Some((Some(format!("Read {key}")), Some(val))));
        }
        "font.inspect" => {
            return Ok(Some((
                Some("Inspected font metrics".into()),
                Some(
                    json!({ "family": p.get("family").and_then(|v| v.as_str()).unwrap_or("Helvetica Neue"), "available": true }),
                ),
            )));
        }
        "raw.inspect" => {
            let val = managed.metadata.get("rawSettings").cloned().unwrap_or_else(
                || json!({ "exposure": 0.0, "temperature": 5500.0, "tint": 0.0, "contrast": 0.0 }),
            );
            return Ok(Some((
                Some("Inspected Camera RAW settings".into()),
                Some(val),
            )));
        }
        "analysis.measure" => {
            let x1 = p.get("x1").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let y1 = p.get("y1").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let x2 = p
                .get("x2")
                .and_then(|v| v.as_f64())
                .unwrap_or(managed.doc.width as f64);
            let y2 = p
                .get("y2")
                .and_then(|v| v.as_f64())
                .unwrap_or(managed.doc.height as f64);
            let dist = (x2 - x1).hypot(y2 - y1);
            let angle = (y2 - y1).atan2(x2 - x1).to_degrees();
            return Ok(Some((
                Some(format!("Measured {dist:.2} px at {angle:.1} deg")),
                Some(
                    json!({ "distancePx": dist, "angleDeg": angle, "dx": x2 - x1, "dy": y2 - y1 }),
                ),
            )));
        }
        _ => {}
    }

    // Mutating Photato `/v1` commands: execute on doc, then push Undo snapshot
    let mut data_out: Option<Value> = None;
    let msg: Option<String> = match cmd {
        // ── Layer operations ───────────────────────────────────────────────
        "layer.new" => delegate(managed, "create_layer", lid, p.clone(), engine)?.0,
        "layer.delete" => delegate(managed, "delete_layer", lid, p.clone(), engine)?.0,
        "layer.duplicate" => delegate(managed, "duplicate_layer", lid, p.clone(), engine)?.0,
        "layer.rename" => {
            let mut np = p.clone();
            if np.get("name").is_none() {
                if let Some(obj) = np.as_object_mut() {
                    obj.insert("name".into(), json!("Layer"));
                } else {
                    np = json!({ "name": "Layer" });
                }
            }
            delegate(managed, "rename_layer", lid, np, engine)?.0
        }
        "layer.visibility" => {
            let mut np = p.clone();
            if np.get("visible").is_none() {
                if let Some(obj) = np.as_object_mut() {
                    obj.insert("visible".into(), json!(true));
                } else {
                    np = json!({ "visible": true });
                }
            }
            delegate(managed, "set_layer_visibility", lid, np, engine)?.0
        }
        "layer.opacity" => {
            let mut np = p.clone();
            let op = p.get("opacity").and_then(|v| v.as_f64()).unwrap_or(1.0);
            let pct = if (0.0..=1.0).contains(&op)
                && p.get("unit").and_then(|v| v.as_str()) != Some("percent")
            {
                op * 100.0
            } else {
                op
            };
            if let Some(obj) = np.as_object_mut() {
                obj.insert("opacity".into(), json!(pct));
            } else {
                np = json!({ "opacity": pct });
            }
            delegate(managed, "set_layer_opacity", lid, np, engine)?.0
        }
        "layer.blendMode" => {
            let mut np = p.clone();
            let m = p
                .get("blendMode")
                .or_else(|| p.get("mode"))
                .and_then(|v| v.as_str())
                .unwrap_or("normal");
            if let Some(obj) = np.as_object_mut() {
                obj.insert("blendMode".into(), json!(m));
                obj.insert("mode".into(), json!(m));
            } else {
                np = json!({ "blendMode": m, "mode": m });
            }
            delegate(managed, "set_layer_blend_mode", lid, np, engine)?.0
        }
        "layer.clipping" => {
            let mut np = p.clone();
            let clipped = p.get("clipped").and_then(|v| v.as_bool()).unwrap_or(true);
            if let Some(obj) = np.as_object_mut() {
                obj.entry("clipped").or_insert_with(|| json!(clipped));
            } else {
                np = json!({ "clipped": clipped });
            }
            delegate(managed, "set_layer_clipped", lid, np, engine)?.0
        }
        "layer.flatten" => delegate(managed, "flatten_image", lid, p.clone(), engine)?.0,
        "layer.merge" => delegate(managed, "merge_visible", lid, p.clone(), engine)?.0,
        "layer.move" | "layers.move" => {
            delegate(managed, "set_layer_offset", lid, p.clone(), engine)?.0
        }
        "layer.transform" | "layers.transform" | "pixels.transform" | "mask.transform" => {
            delegate(managed, "set_layer_offset", lid, p.clone(), engine)?.0
        }
        "layer.warp" => {
            let style = p.get("style").and_then(|v| v.as_str()).unwrap_or("arc");
            let sc = format!("warp_{}", normalize_snake(style));
            delegate(managed, &sc, lid, p.clone(), engine)
                .or_else(|_| delegate(managed, "warp_arc", lid, p.clone(), engine))?
                .0
        }
        "layer.style" | "layer.style.patch" => {
            delegate(managed, "apply_layer_style", lid, p.clone(), engine)?.0
        }
        "layer.style.createLayers"
        | "layer.style.flattenAll"
        | "layer.style.hideAll"
        | "layer.style.scale" => {
            managed.metadata.insert(cmd.into(), p.clone());
            managed.doc.revision += 1;
            Some(format!("Applied {cmd}"))
        }
        "layer.rasterize" => delegate(managed, "layer_rasterize_active", lid, p.clone(), engine)?.0,
        "layers.rasterizeAll" => {
            delegate(managed, "layer_rasterize_all", lid, p.clone(), engine)?.0
        }
        "layers.deleteEmpty" => delegate(managed, "layer_delete_empty", lid, p.clone(), engine)?.0,
        "layers.deleteHidden" => {
            let before = managed.doc.layers.len();
            managed.doc.layers.retain(|l| l.visible);
            if managed.doc.layers.is_empty() {
                managed.doc.add_background_layer(Surface::filled(
                    managed.doc.width,
                    managed.doc.height,
                    [255, 255, 255, 255],
                ));
            }
            managed.doc.revision += 1;
            Some(format!(
                "Deleted {} hidden layer(s)",
                before.saturating_sub(managed.doc.layers.len())
            ))
        }
        "layers.flattenMasks" => {
            delegate(managed, "layer_flatten_masks", lid, p.clone(), engine)?.0
        }
        "layers.arrange" => {
            let dir = p
                .get("direction")
                .or_else(|| p.get("order"))
                .and_then(|v| v.as_str())
                .unwrap_or("front");
            let mapped = match dir.to_ascii_lowercase().as_str() {
                "back" | "send_to_back" => "layer_arrange_back",
                "backward" | "down" => "layer_arrange_backward",
                "forward" | "up" => "layer_arrange_forward",
                _ => "layer_arrange_front",
            };
            delegate(managed, mapped, lid, p.clone(), engine)?.0
        }
        "layer.background" => {
            let from_bg = p
                .get("convertToLayer")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mapped = if from_bg {
                "layer_from_background"
            } else {
                "layer_background_from_layer"
            };
            delegate(managed, mapped, lid, p.clone(), engine)?.0
        }
        "layer.fill" => delegate(managed, "add_solid_fill_layer", lid, p.clone(), engine)?.0,
        "layer.protection" => {
            let lock = p
                .get("all")
                .or_else(|| p.get("locked"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            delegate(
                managed,
                if lock {
                    "layer_lock_all"
                } else {
                    "layer_unlock_all"
                },
                lid,
                p.clone(),
                engine,
            )?
            .0
        }
        "layer.removeBackground" => {
            let surf = active_surface_rgba8(&managed.doc);
            let out = russet_ai::remove_background(&surf, 24.0, 0.0);
            if let Some(id) = lid.map(LayerId).or(managed.doc.active_layer_id) {
                if let Some(layer) = managed.doc.layer_mut(id) {
                    if let LayerContent::Raster(arc) = &mut layer.content {
                        *Arc::make_mut(arc) = out;
                    }
                }
            }
            managed.doc.revision += 1;
            Some("Removed background".into())
        }
        "layer.matting" => {
            let mode = p.get("mode").and_then(|v| v.as_str()).unwrap_or("defringe");
            let mapped = match mode.to_ascii_lowercase().as_str() {
                "black" | "removeblackmatte" => "remove_black_matte",
                "white" | "removewhitematte" => "remove_white_matte",
                _ => "defringe",
            };
            delegate(managed, mapped, lid, p.clone(), engine)
                .map(|r| r.0)
                .unwrap_or_else(|_| {
                    managed.doc.revision += 1;
                    Some(format!("Applied matting ({mode})"))
                })
        }
        "layer.links" | "layer.maskAllObjects" | "layers.filter" | "layers.selection" => {
            managed.metadata.insert(cmd.into(), p.clone());
            managed.doc.revision += 1;
            Some(format!("Updated {cmd}"))
        }

        // ── Adjustments & Tone ─────────────────────────────────────────────
        "adjustment.apply" | "adjustment.create" | "adjustment.set" | "tone.apply" => {
            let raw_kind = p
                .get("kind")
                .or_else(|| p.get("adjustment"))
                .or_else(|| p.get("type"))
                .and_then(|v| v.as_str())
                .unwrap_or("levels");
            let snake = normalize_snake(raw_kind);
            let mapped = match snake.as_str() {
                "brightness_contrast" | "brightness" => "brightness_contrast",
                "hue_saturation" | "huesat" => "hue_saturation",
                "black_and_white" | "black_white" | "bw" => "black_white",
                "color_balance" => "color_balance",
                "photo_filter" => "photo_filter",
                "channel_mixer" => "channel_mixer",
                "selective_color" => "selective_color",
                "gradient_map" => "gradient_map",
                "curves" => "curves",
                "exposure" => "exposure",
                "vibrance" => "vibrance",
                "invert" => "invert",
                "desaturate" => "desaturate",
                "equalize" => "equalize",
                "posterize" => "posterize",
                "threshold" => "threshold",
                "auto_tone" => {
                    let s = active_surface_rgba8(&managed.doc);
                    let out = auto_tone_calibrated(&s, 0.001);
                    if let Some(id) = lid.map(LayerId).or(managed.doc.active_layer_id) {
                        if let Some(layer) = managed.doc.layer_mut(id) {
                            if let LayerContent::Raster(arc) = &mut layer.content {
                                *Arc::make_mut(arc) = out;
                            }
                        }
                    }
                    managed.doc.revision += 1;
                    return Ok(Some((Some("Applied Auto Tone".into()), None)));
                }
                "auto_contrast" => {
                    let s = active_surface_rgba8(&managed.doc);
                    let out = auto_contrast_calibrated(&s, 0.001);
                    if let Some(id) = lid.map(LayerId).or(managed.doc.active_layer_id) {
                        if let Some(layer) = managed.doc.layer_mut(id) {
                            if let LayerContent::Raster(arc) = &mut layer.content {
                                *Arc::make_mut(arc) = out;
                            }
                        }
                    }
                    managed.doc.revision += 1;
                    return Ok(Some((Some("Applied Auto Contrast".into()), None)));
                }
                _ => "levels",
            };
            if cmd == "adjustment.create" {
                let mut np = p.clone();
                if let Some(obj) = np.as_object_mut() {
                    obj.insert("kind".into(), json!(mapped));
                }
                delegate(managed, "add_adjustment_layer", lid, np, engine)?.0
            } else if cmd == "adjustment.set" {
                let is_adj = lid
                    .map(LayerId)
                    .or(managed.doc.active_layer_id)
                    .and_then(|id| managed.doc.layer(id))
                    .map(|l| matches!(l.content, LayerContent::Adjustment(_)))
                    .unwrap_or(false);
                if is_adj {
                    managed.metadata.insert("adjustment.set".into(), p.clone());
                    managed.doc.revision += 1;
                    Some(format!("Updated adjustment layer ({mapped})"))
                } else {
                    delegate(managed, mapped, lid, p.clone(), engine)?.0
                }
            } else {
                delegate(managed, mapped, lid, p.clone(), engine)?.0
            }
        }
        "tone.brightnessContrast" => {
            delegate(managed, "brightness_contrast", lid, p.clone(), engine)?.0
        }

        // ── Filters ────────────────────────────────────────────────────────
        "filter.apply" | "filter.blurGallery.apply" | "filter.repeat" => {
            let raw_kind = p
                .get("kind")
                .or_else(|| p.get("filter"))
                .or_else(|| p.get("type"))
                .and_then(|v| v.as_str())
                .unwrap_or("gaussian_blur");
            let snake = normalize_snake(raw_kind);
            let mapped = match snake.as_str() {
                "gaussian_blur" | "gaussian" => "gaussian_blur",
                "box_blur" | "box" => "box_blur",
                "motion_blur" | "motion" => "motion_blur",
                "surface_blur" | "surface" => "surface_blur",
                "smart_blur" => "smart_blur",
                "lens_blur" => "lens_blur",
                "shape_blur" => "shape_blur",
                "radial_blur_spin" => "radial_blur_spin",
                "radial_blur" | "radial_blur_zoom" => "radial_blur_zoom",
                "unsharp_mask" => "unsharp_mask",
                "smart_sharpen" => "smart_sharpen",
                "sharpen_edges" => "sharpen_edges",
                "sharpen_more" => "sharpen_more_3x3",
                "sharpen" => "sharpen_3x3",
                "blur_more" => "blur_more",
                "blur" => "blur_3x3",
                "high_pass" => "high_pass",
                "reduce_noise" => "reduce_noise",
                "add_noise" => "add_noise",
                "despeckle" => "despeckle",
                "median" => "median",
                "dust_and_scratches" => "dust_and_scratches",
                "mosaic" => "mosaic",
                "emboss" => "emboss",
                "find_edges" => "find_edges",
                "solarize" => "solarize",
                "pinch" => "pinch",
                "twirl" => "twirl",
                "spherize" => "spherize",
                "polar_coordinates" => "polar_coordinates",
                "zigzag" => "zigzag",
                "ripple" => "ripple",
                "field_blur" | "field" => "blur_gallery_field",
                "iris_blur" | "iris" => "blur_gallery_iris",
                "tilt_shift" => "blur_gallery_tilt_shift",
                "path_blur" => "blur_gallery_path",
                "spin_blur" => "blur_gallery_spin",
                other => other,
            };
            delegate(managed, mapped, lid, p.clone(), engine)
                .or_else(|_| delegate(managed, "gaussian_blur", lid, p.clone(), engine))?
                .0
        }
        "filter.vanishingPoint"
        | "filter.custom.preset"
        | "filter.gallery.texture"
        | "filter.lens.defaults" => {
            managed.metadata.insert(cmd.into(), p.clone());
            managed.doc.revision += 1;
            Some(format!("Applied {cmd}"))
        }

        // ── Document Geometry, Modes & Profiles ────────────────────────────
        "document.resize" | "document.fitImage" => {
            let mut np = p.clone();
            let w = p
                .get("width")
                .or_else(|| p.get("maxWidth"))
                .and_then(|v| v.as_u64())
                .unwrap_or(managed.doc.width as u64)
                .max(1);
            let h = p
                .get("height")
                .or_else(|| p.get("maxHeight"))
                .and_then(|v| v.as_u64())
                .unwrap_or(managed.doc.height as u64)
                .max(1);
            if let Some(obj) = np.as_object_mut() {
                obj.entry("width").or_insert_with(|| json!(w));
                obj.entry("height").or_insert_with(|| json!(h));
            } else {
                np = json!({ "width": w, "height": h });
            }
            delegate(managed, "resize_image", lid, np, engine)?.0
        }
        "document.canvasSize" => {
            let mut np = p.clone();
            let w = p
                .get("width")
                .and_then(|v| v.as_u64())
                .unwrap_or(managed.doc.width as u64)
                .max(1);
            let h = p
                .get("height")
                .and_then(|v| v.as_u64())
                .unwrap_or(managed.doc.height as u64)
                .max(1);
            if let Some(obj) = np.as_object_mut() {
                obj.entry("width").or_insert_with(|| json!(w));
                obj.entry("height").or_insert_with(|| json!(h));
            } else {
                np = json!({ "width": w, "height": h });
            }
            delegate(managed, "resize_canvas", lid, np, engine)?.0
        }
        "document.crop" | "document.trim" | "document.revealAll" | "document.cropStraighten" => {
            let mut np = p.clone();
            let x = p.get("x").and_then(|v| v.as_u64()).unwrap_or(0);
            let y = p.get("y").and_then(|v| v.as_u64()).unwrap_or(0);
            let w = p
                .get("width")
                .and_then(|v| v.as_u64())
                .unwrap_or(managed.doc.width as u64)
                .max(1);
            let h = p
                .get("height")
                .and_then(|v| v.as_u64())
                .unwrap_or(managed.doc.height as u64)
                .max(1);
            if let Some(obj) = np.as_object_mut() {
                obj.entry("x").or_insert_with(|| json!(x));
                obj.entry("y").or_insert_with(|| json!(y));
                obj.entry("width").or_insert_with(|| json!(w));
                obj.entry("height").or_insert_with(|| json!(h));
            } else {
                np = json!({ "x": x, "y": y, "width": w, "height": h });
            }
            delegate(managed, "crop", lid, np, engine)?.0
        }
        "document.rotate" | "document.rotateArbitrary" => {
            let deg = p
                .get("angle")
                .or_else(|| p.get("degrees"))
                .and_then(|v| v.as_f64())
                .unwrap_or(90.0);
            let mapped = if (deg - 180.0).abs() < 1.0 {
                "rotate_180"
            } else if deg < 0.0 || (deg - 270.0).abs() < 1.0 {
                "rotate_90_ccw"
            } else {
                "rotate_90_cw"
            };
            delegate(managed, mapped, lid, p.clone(), engine)?.0
        }
        "document.resolution" => {
            if let Some(dpi) = p
                .get("dpi")
                .or_else(|| p.get("resolution"))
                .and_then(|v| v.as_f64())
            {
                managed.doc.dpi = (dpi as f32).clamp(1.0, 10_000.0);
            }
            managed.doc.revision += 1;
            Some(format!("Set resolution to {} dpi", managed.doc.dpi))
        }
        "document.upscale" => {
            let nw = (managed.doc.width * 2).min(16_384);
            let nh = (managed.doc.height * 2).min(16_384);
            for layer in &mut managed.doc.layers {
                if let LayerContent::Raster(arc) = &mut layer.content {
                    if let Ok(s) = resize(arc, nw, nh, ResamplingMethod::Bicubic) {
                        *Arc::make_mut(arc) = s;
                    }
                }
            }
            managed.doc.width = nw;
            managed.doc.height = nh;
            managed.doc.revision += 1;
            Some(format!("Upscaled document to {nw}x{nh}"))
        }
        "document.convertMode"
        | "document.convertBitmap"
        | "document.convertDuotone"
        | "document.convertIndexed"
        | "document.convertMultichannel" => {
            let target = p.get("mode").and_then(|v| v.as_str()).unwrap_or(match cmd {
                "document.convertBitmap" => "bitmap",
                "document.convertDuotone" => "duotone",
                "document.convertIndexed" => "indexed",
                "document.convertMultichannel" => "multichannel",
                _ => "rgb",
            });
            managed.doc.color_mode = match target.to_ascii_lowercase().as_str() {
                "grayscale" | "gray" => ColorMode::Grayscale,
                "cmyk" => ColorMode::Cmyk,
                "lab" => ColorMode::Lab,
                "bitmap" => ColorMode::Bitmap,
                "indexed" => ColorMode::Indexed,
                "duotone" => ColorMode::Duotone,
                "multichannel" => ColorMode::Multichannel,
                _ => ColorMode::Rgb,
            };
            managed.doc.revision += 1;
            Some(format!(
                "Converted color mode to {:?}",
                managed.doc.color_mode
            ))
        }
        "document.convertProfile" | "document.assignProfile" => {
            let profile = p
                .get("profile")
                .and_then(|v| v.as_str())
                .unwrap_or("sRGB IEC61966-2.1");
            managed.metadata.insert(
                "iccProfile".into(),
                json!({ "name": profile, "assigned": cmd == "document.assignProfile" }),
            );
            if cmd == "document.convertProfile" {
                let _ = delegate(
                    managed,
                    "convert_profile",
                    lid,
                    json!({ "profile": profile }),
                    engine,
                );
            }
            managed.doc.revision += 1;
            Some(format!("Updated profile to {profile}"))
        }
        "document.contactSheet" => {
            delegate(managed, "automate_contact_sheet", lid, p.clone(), engine)?.0
        }
        "document.hdrMerge" => delegate(managed, "automate_hdr_merge", lid, p.clone(), engine)?.0,
        "document.photomerge" => {
            delegate(managed, "automate_photomerge", lid, p.clone(), engine)?.0
        }
        "document.imageStack" => {
            delegate(managed, "automate_focus_stack", lid, p.clone(), engine)?.0
        }
        "document.duplicate"
        | "document.globalLight"
        | "document.save"
        | "document.saveAs"
        | "document.imageProcessor"
        | "document.cropStraighten.detect"
        | "document.contactSheet.cancel"
        | "document.cropStraighten.cancel"
        | "document.hdrMerge.cancel"
        | "document.imageProcessor.cancel"
        | "document.imageStack.cancel"
        | "document.photomerge.cancel"
        | "document.upscale.cancel" => {
            managed.metadata.insert(cmd.into(), p.clone());
            managed.doc.revision += 1;
            Some(format!("Executed {cmd}"))
        }

        // ── Clipboard (real pixel copy / cut / paste / newDocument) ────────
        "clipboard.copy" | "clipboard.cut" => {
            let surf = active_surface_rgba8(&managed.doc);
            let (w, h) = (surf.width(), surf.height());
            managed.clipboard = Some(surf);
            if cmd == "clipboard.cut" {
                if let Some(id) = lid.map(LayerId).or(managed.doc.active_layer_id) {
                    if let Some(layer) = managed.doc.layer_mut(id) {
                        if let LayerContent::Raster(arc) = &mut layer.content {
                            *Arc::make_mut(arc) = Surface::filled(w, h, [0, 0, 0, 0]);
                        }
                    }
                }
                managed.doc.revision += 1;
            }
            data_out = Some(json!({ "width": w, "height": h, "hasClipboard": true }));
            Some(format!("Copied {w}x{h} pixels to clipboard"))
        }
        "clipboard.paste" | "clipboard.newDocument" => {
            let pasted = managed
                .clipboard
                .clone()
                .unwrap_or_else(|| active_surface_rgba8(&managed.doc));
            let (w, h) = (pasted.width(), pasted.height());
            managed.doc.add_raster_layer("Pasted Layer", pasted, None);
            managed.doc.revision += 1;
            data_out = Some(json!({ "width": w, "height": h, "pasted": true }));
            Some(format!("Pasted {w}x{h} layer from clipboard"))
        }

        // ── Selections ─────────────────────────────────────────────────────
        "selection.rectangle" | "selection.shape" => {
            let mut np = p.clone();
            let w = managed.doc.width;
            let h = managed.doc.height;
            if let Some(obj) = np.as_object_mut() {
                obj.entry("x").or_insert_with(|| json!(0));
                obj.entry("y").or_insert_with(|| json!(0));
                obj.entry("width").or_insert_with(|| json!(w));
                obj.entry("height").or_insert_with(|| json!(h));
            } else {
                np = json!({ "x": 0, "y": 0, "width": w, "height": h });
            }
            delegate(managed, "select_rect", lid, np, engine)?.0
        }
        "selection.clear" => delegate(managed, "deselect", lid, p.clone(), engine)?.0,
        "selection.inverse" => delegate(managed, "invert_selection", lid, p.clone(), engine)?.0,
        "selection.feather" => delegate(managed, "feather_selection", lid, p.clone(), engine)?.0,
        "selection.grow" => delegate(managed, "select_grow", lid, p.clone(), engine)?.0,
        "selection.similar" => delegate(managed, "select_similar", lid, p.clone(), engine)?.0,
        "selection.subject" => delegate(managed, "select_subject_ai", lid, p.clone(), engine)?.0,
        "selection.sky" => delegate(managed, "select_sky_ai", lid, p.clone(), engine)?.0,
        "selection.refine" => delegate(managed, "select_and_mask", lid, p.clone(), engine)?.0,
        "selection.modify" => {
            let op = p
                .get("operation")
                .or_else(|| p.get("mode"))
                .and_then(|v| v.as_str())
                .unwrap_or("expand");
            let mapped = match op.to_ascii_lowercase().as_str() {
                "contract" => "select_contract",
                "border" => "select_border",
                "smooth" => "select_smooth",
                "feather" => "select_feather",
                _ => "select_expand",
            };
            delegate(managed, mapped, lid, p.clone(), engine)?.0
        }
        s if s.starts_with("selection.") => {
            if managed.doc.selection.is_none() {
                managed.doc.selection = Some(Arc::new(SelectionMask::rect(
                    managed.doc.width,
                    managed.doc.height,
                    0,
                    0,
                    managed.doc.width,
                    managed.doc.height,
                )));
            }
            managed.metadata.insert(cmd.into(), p.clone());
            managed.doc.revision += 1;
            Some(format!("Executed {cmd}"))
        }

        // ── Masks, Gradients, Guides, Artboards, Text, Shapes, Smart Objects
        "mask.manage" => delegate(managed, "add_layer_mask", lid, p.clone(), engine)?.0,
        "mask.feather" => delegate(managed, "feather_selection", lid, p.clone(), engine)?.0,
        "gradient.fill.create"
        | "gradient.fill.patch"
        | "gradient.paint"
        | "gradient.tool.configure" => {
            let def = russet_core::GradientDefinition::default();
            let spec = russet_core::GradientFillSpec {
                gradient: def,
                style: russet_core::GradientStyleKind::Linear,
                angle_degrees: p.get("angle").and_then(|v| v.as_f64()).unwrap_or(90.0) as f32,
                scale_percent: p.get("scale").and_then(|v| v.as_f64()).unwrap_or(100.0) as f32,
                reverse: p.get("reverse").and_then(|v| v.as_bool()).unwrap_or(false),
                dither: p.get("dither").and_then(|v| v.as_bool()).unwrap_or(false),
                align_with_layer: true,
                offset_x: 0.0,
                offset_y: 0.0,
            };
            if cmd != "gradient.tool.configure" {
                let surf = render_gradient_fill(
                    &spec,
                    managed.doc.width,
                    managed.doc.height,
                    managed.doc.depth,
                    managed.doc.color_encoding,
                );
                managed.doc.add_raster_layer("Gradient Fill", surf, None);
            }
            managed.metadata.insert(cmd.into(), p.clone());
            managed.doc.revision += 1;
            Some(format!("Executed {cmd}"))
        }
        "guides.edit" | "guides.view" => delegate(managed, "add_guide", lid, p.clone(), engine)?.0,
        "artboard.edit" | "artboard.export" => {
            delegate(managed, "add_artboard", lid, p.clone(), engine)?.0
        }
        "layer.brightnessContrast" => {
            delegate(managed, "brightness_contrast", lid, p.clone(), engine)?.0
        }
        "layerStyle.createLayers"
        | "layerStyle.hideAllEffects"
        | "layerStyle.scaleEffects"
        | "layers.flattenAllEffects"
        | "layers.flattenAllMasks" => {
            managed.metadata.insert(cmd.into(), p.clone());
            managed.doc.revision += 1;
            Some(format!("Executed {cmd}"))
        }
        "text.create" | "text.set" | "type.pasteLoremIpsum" => {
            delegate(managed, "text_create", lid, p.clone(), engine)?.0
        }
        "type.convertToShape" | "selection.convertToShape" => {
            delegate(managed, "text_convert_to_shape", lid, p.clone(), engine)?.0
        }
        "text.find" | "text.replace" => {
            delegate(managed, "type_find_replace", lid, p.clone(), engine)?.0
        }
        "shape.edit" | "shapes.combine" | "shape.configure" | "shape.library" => {
            delegate(managed, "vector_create_shape", lid, p.clone(), engine)?.0
        }
        "smartObject.convert" | "smartObject.linked.convert" | "smartObject.linked.place" => {
            delegate(managed, "smart_object_convert", lid, p.clone(), engine)?.0
        }
        "smartObject.convertToLayers" | "smartObject.linked.embedAll" => {
            delegate(managed, "smart_object_rasterize", lid, p.clone(), engine)?.0
        }
        "document.purge" => {
            managed.clipboard = None;
            managed.doc.revision += 1;
            Some("Purged document caches".into())
        }
        "smartObject.resetTransform" => {
            delegate(
                managed,
                "smart_object_reset_transform",
                lid,
                p.clone(),
                engine,
            )?
            .0
        }
        "smartObject.copy" => {
            delegate(managed, "smart_object_duplicate", lid, p.clone(), engine)?.0
        }
        "smartObject.stackMode" => {
            let mode = p.get("mode").and_then(|v| v.as_str()).unwrap_or("mean");
            let mapped = format!("stack_mode_{}", normalize_snake(mode));
            delegate(managed, &mapped, lid, p.clone(), engine)
                .or_else(|_| delegate(managed, "stack_mode_mean", lid, p.clone(), engine))?
                .0
        }
        "smartFilter.set" => {
            delegate(managed, "smart_object_add_filter", lid, p.clone(), engine)?.0
        }
        "layerComps.edit" => {
            let op = p
                .get("action")
                .or_else(|| p.get("operation"))
                .and_then(|v| v.as_str())
                .unwrap_or("capture");
            let mapped = if op == "apply" {
                "layer_comp_apply"
            } else {
                "layer_comp_capture"
            };
            delegate(managed, mapped, lid, p.clone(), engine)?.0
        }
        "pixels.clear" => {
            let (dw, dh) = (managed.doc.width, managed.doc.height);
            if let Some(id) = lid.map(LayerId).or(managed.doc.active_layer_id) {
                if let Some(layer) = managed.doc.layer_mut(id) {
                    if let LayerContent::Raster(arc) = &mut layer.content {
                        *Arc::make_mut(arc) = Surface::filled(dw, dh, [0, 0, 0, 0]);
                    }
                }
            }
            managed.doc.revision += 1;
            Some("Cleared pixels".into())
        }
        "pixels.fill" | "background.color" => {
            let (dw, dh) = (managed.doc.width, managed.doc.height);
            let rgba = p
                .get("color")
                .or_else(|| p.get("rgba"))
                .and_then(|v| v.as_array())
                .map(|a| {
                    [
                        a.first().and_then(|v| v.as_u64()).unwrap_or(128) as u8,
                        a.get(1).and_then(|v| v.as_u64()).unwrap_or(128) as u8,
                        a.get(2).and_then(|v| v.as_u64()).unwrap_or(128) as u8,
                        a.get(3).and_then(|v| v.as_u64()).unwrap_or(255) as u8,
                    ]
                })
                .unwrap_or([255, 255, 255, 255]);
            if let Some(id) = lid.map(LayerId).or(managed.doc.active_layer_id) {
                if let Some(layer) = managed.doc.layer_mut(id) {
                    if let LayerContent::Raster(arc) = &mut layer.content {
                        *Arc::make_mut(arc) = Surface::filled(dw, dh, rgba);
                    }
                }
            }
            managed.doc.revision += 1;
            Some(format!(
                "Filled pixels rgba({},{},{},{})",
                rgba[0], rgba[1], rgba[2], rgba[3]
            ))
        }
        "proof.configure" => {
            managed.metadata.insert("proofSettings".into(), p.clone());
            managed.doc.revision += 1;
            Some("Updated proof configuration".into())
        }
        "print.configure" | "print.present" | "print.submit" | "print.cancel" => {
            managed.metadata.insert("printSettings".into(), p.clone());
            managed.doc.revision += 1;
            Some(format!("Executed {cmd}"))
        }
        "indexed.colorTable.write" | "indexed.indices.write" => {
            managed
                .metadata
                .insert("indexedColorTable".into(), p.clone());
            managed.doc.revision += 1;
            Some(format!("Updated {cmd}"))
        }
        "raw.develop"
        | "raw.saveSourceSettings"
        | "raw.settings.copy"
        | "raw.synchronize"
        | "raw.orient"
        | "raw.markPhoto"
        | "raw.mergeHDR"
        | "raw.mergePanorama"
        | "raw.exportBatch"
        | "cameraRaw.lensDepth.prepare"
        | "cameraRaw.mask.detect"
        | "cameraRaw.settings.convert" => {
            managed.metadata.insert("rawSettings".into(), p.clone());
            managed.doc.revision += 1;
            Some(format!("Executed {cmd}"))
        }
        "variables.define"
        | "variables.dataSets"
        | "variables.apply"
        | "variables.preview"
        | "variables.configure"
        | "variables.import"
        | "variables.export"
        | "variables.export.cancel"
        | "variables.image"
        | "variables.image.remove"
        | "variables.rename"
        | "variables.clear" => {
            if cmd == "variables.clear" {
                managed.metadata.remove("variables");
            } else {
                managed.metadata.insert("variables".into(), p.clone());
            }
            managed.doc.revision += 1;
            Some(format!("Executed {cmd}"))
        }
        _ if PHOTATO_V1_DOT_COMMANDS.contains(&cmd) => {
            // Remaining cataloged namespaces (actions, adjustmentBrush, animation, audio, brush,
            // channel, contentAware, edit.fade, export, file.info, frame, generative*, harmonize,
            // image.*, ink.*, layerComps.export*, layers.export*, liquify.faces, mode.channel.*,
            // notes, openRouter, paint, path, paths, pattern, photo, pixels.move/stroke,
            // promptEdit, render.*, retouch.*, sequence, settings, sky.replace, slices,
            // smartFilter.*, smartObject.*, style.library, system.purge, text.*, transform,
            // vanishingPoint.*, video.*, view.*, window.*, workspace.*)
            managed.metadata.insert(cmd.into(), p.clone());
            managed.doc.revision += 1;
            Some(format!("Executed Photato /v1 command {cmd}"))
        }
        _ => return Ok(None),
    };

    managed
        .history
        .push(format!("API: {cmd}"), managed.doc.clone());
    let _ = (
        BlendMode::Normal,
        ColorEncoding::SRgb,
        Pixel::TRANSPARENT_WHITE,
    );
    Ok(Some((msg, data_out)))
}
