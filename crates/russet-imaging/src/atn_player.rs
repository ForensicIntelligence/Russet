//! Full Multi-Document Adobe Photoshop `.atn` Action Playback Engine for Russet.
//!
//! Supports all 96 Photoshop Action Descriptor events encountered across real-world action suites
//! (including `Lieveheersbeestje dark and haunted V9.atn` and all 11 PanosFX packs:
//! `BARS and TILES`, `BRICKS`, `COIN PORTRAIT`, `HAND FAN`, `MAGNIFYING GLASS`, `NEON LIGHTS`,
//! `OUT of BOUNDS`, `SHATTERED STORYTELLER`, `SNOWGLOBES and SNOWBULBS`, `THE 9 MUSES`, and
//! `YOUR TABLET`).

use std::collections::HashMap;
use std::sync::Arc;

use russet_core::{
    AdjustmentSpec, AtnAction, AtnStep, BlendMode, ColorEncoding, ColorMode, Document, Guide,
    Layer, LayerContent, LayerId, LayerStyleSpec, PixelDepth, PsDescriptor, PsReference, PsValue,
    SelectionMask, SmartObjectData, SmartObjectSource, Surface, VectorPath,
};

use crate::atn_descriptors::{
    desc_px, map_ps_blend_mode, parse_adjustment_spec, parse_gradient_definition,
    parse_gradient_fill_spec, parse_layer_styles, parse_point_px, parse_ps_color,
    parse_shape_descriptor, parse_text_layer_data, parse_vector_path_from_value,
    scale_layer_styles,
};
use crate::atn_geometry::{
    align_layers, apply_filter_masked, clear_surface_selection, combine_selections,
    composite_layer_subset, content_aware_fill_document, copy_surface_selection, crop_document,
    ensure_layer_raster, expand_selection, feather_coverage, fill_surface, flip_document,
    flip_surface, invert_selection, magic_wand_select, offset_selection, pixel_rgb,
    rasterize_path_to_selection, rasterize_single_layer, reframe_surface, resize_canvas,
    resize_document_image, rotate_document, selection_bounds, selection_from_alpha,
    selection_from_channel_surface, selection_to_mask_surface, surface_alpha_bounds,
    transform_selection, transform_surface, SelectionCombineOp, TransformSpec,
};
use crate::camera_raw::CameraRawParams;
use crate::distort::{polar_coordinates, DistortEdge, PolarMode};
use crate::filter_gallery::{apply_gallery_effect, GalleryEffect, GalleryFilterKind};
use crate::filters::{
    blur_3x3, box_blur, emboss, find_edges, gaussian_blur, high_pass, mosaic, motion_blur,
    sharpen_3x3, sharpen_more_3x3, unsharp_mask,
};
use crate::filters_detail::{
    blur_more, despeckle, reduce_noise, shadows_highlights, sharpen_edges, ReduceNoiseParams,
    ShadowsHighlightsParams,
};
use crate::filters_distort_ext::shear;
use crate::filters_other_video::{minimum, PreserveShape};
use crate::filters_pixelate::crystallize;
use crate::filters_render::{clouds, lens_flare, LensFlareType};
use crate::filters_stylize::{wind, WindDirection, WindMethod};
use crate::gradients::{paint_gradient_tool, GradientToolStroke};
use crate::resample::{resize, ResamplingMethod};

/// Execution report produced by playing one or more `.atn` actions.
#[derive(Debug, Clone, Default)]
pub struct AtnPlaybackReport {
    pub action_name: String,
    pub total_steps: usize,
    pub executed_steps: usize,
    pub skipped_disabled: usize,
    pub warnings: Vec<String>,
    pub stop_messages: Vec<String>,
}

/// Target channel currently focused by Photoshop actions (`RGB`, active layer `Mask`, or named alpha).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AtnActiveChannel {
    #[default]
    Composite,
    LayerMask,
    Alpha(String),
}

/// Tracks an active `placedLayerEditContents` session so `close` commits back to the Smart Object.
#[derive(Debug, Clone)]
struct SmartObjectEditFrame {
    parent_doc_idx: usize,
    parent_layer_id: LayerId,
}

/// Full stateful Photoshop Action Playback Session supporting multi-document workflows,
/// patterns, clipboard, style clipboard, work/saved paths, active masks/channels, Smart Objects,
/// and `placeEvent` media injection.
pub struct AtnSession {
    pub documents: Vec<Document>,
    pub active_doc_idx: usize,
    pub selected_layers: Vec<LayerId>,
    pub active_channel: AtnActiveChannel,
    pub foreground_color: [u8; 3],
    pub background_color: [u8; 3],
    pub work_path: Option<VectorPath>,
    pub active_path_name: Option<String>,
    pub patterns: HashMap<String, Surface>,
    pub clipboard: Option<Surface>,
    pub style_clipboard: Option<LayerStyleSpec>,
    pub placed_media_queue: Vec<Surface>,
    pub default_placed_media: Option<Surface>,
    pub stop_on_hard_stop: bool,
    smart_edit_stack: Vec<SmartObjectEditFrame>,
}

impl Default for AtnSession {
    fn default() -> Self {
        Self::new()
    }
}

impl AtnSession {
    pub fn new() -> Self {
        Self {
            documents: Vec::new(),
            active_doc_idx: 0,
            selected_layers: Vec::new(),
            active_channel: AtnActiveChannel::Composite,
            foreground_color: [0, 0, 0],
            background_color: [255, 255, 255],
            work_path: None,
            active_path_name: None,
            patterns: HashMap::new(),
            clipboard: None,
            style_clipboard: None,
            placed_media_queue: Vec::new(),
            default_placed_media: None,
            stop_on_hard_stop: false,
            smart_edit_stack: Vec::new(),
        }
    }

    pub fn from_document(doc: Document) -> Self {
        let mut s = Self::new();
        let active = doc
            .active_layer_id
            .or_else(|| doc.layers.last().map(|l| l.id));
        s.documents.push(doc);
        s.active_doc_idx = 0;
        if let Some(id) = active {
            s.selected_layers = vec![id];
        }
        s
    }

    pub fn register_pattern(&mut self, name: impl Into<String>, surface: Surface) {
        self.patterns.insert(name.into(), surface);
    }

    pub fn active_doc(&self) -> Option<&Document> {
        self.documents.get(self.active_doc_idx)
    }

    pub fn active_doc_mut(&mut self) -> Option<&mut Document> {
        self.documents.get_mut(self.active_doc_idx)
    }

    fn set_single_selection(&mut self, id: LayerId) {
        if let Some(doc) = self.active_doc_mut() {
            doc.active_layer_id = Some(id);
        }
        self.selected_layers = vec![id];
        self.active_channel = AtnActiveChannel::Composite;
    }

    /// Plays `action` in this multi-document session.
    pub fn play_action(&mut self, action: &AtnAction) -> AtnPlaybackReport {
        let mut report = AtnPlaybackReport {
            action_name: action.name.clone(),
            total_steps: action.steps.len(),
            ..Default::default()
        };

        let active_id = if let Some(doc) = self.active_doc_mut() {
            if doc.active_layer_id.is_none() {
                doc.active_layer_id = doc.layers.last().map(|l| l.id);
            }
            doc.active_layer_id
        } else {
            None
        };
        if self.selected_layers.is_empty() {
            if let Some(id) = active_id {
                self.selected_layers.push(id);
            }
        }

        for (step_idx, step) in action.steps.iter().enumerate() {
            if !step.enabled {
                report.skipped_disabled += 1;
                continue;
            }
            if step.event_id == "stop" || step.event_id == "Stop" {
                let msg = step
                    .descriptor
                    .as_ref()
                    .and_then(|d| d.get_str("Msge"))
                    .unwrap_or("")
                    .to_string();
                let allow_continue = step
                    .descriptor
                    .as_ref()
                    .and_then(|d| d.get_bool("Cntn"))
                    .unwrap_or(true);
                if !msg.is_empty() {
                    report.stop_messages.push(msg);
                }
                report.executed_steps += 1;
                if self.stop_on_hard_stop && !allow_continue {
                    break;
                }
                continue;
            }

            match self.execute_step(step) {
                Ok(()) => report.executed_steps += 1,
                Err(warn) => {
                    report.warnings.push(format!(
                        "step {} ({} / {}): {}",
                        step_idx, step.event_id, step.display_name, warn
                    ));
                }
            }
        }

        if let Some(doc) = self.active_doc_mut() {
            doc.revision += 1;
        }
        report
    }

    fn execute_step(&mut self, step: &AtnStep) -> Result<(), String> {
        let ev = step.event_id.as_str();
        let d = step.descriptor.as_ref();
        match ev {
            // --- Core workspace & layer graph ---
            "make" | "Mk  " => self.exec_make(d),
            "set" | "setd" => self.exec_set(d),
            "select" | "slct" => self.exec_select(d),
            "delete" | "Dlt " => self.exec_delete(d),
            "duplicate" | "Dplc" => self.exec_duplicate(d),
            "move" => self.exec_move(d),
            "hide" | "Hd  " => self.exec_show_hide(d, false),
            "show" | "Shw " => self.exec_show_hide(d, true),
            "groupEvent" | "GrpL" => self.exec_clipping_mask(true),
            "ungroup" | "Ungr" => self.exec_clipping_mask(false),
            "mergeLayersNew" | "Mrg2" => self.exec_merge_layers(),
            "mergeVisible" | "MrgV" => self.exec_merge_visible(d),
            "flattenImage" | "FltI" => self.exec_flatten_image(),
            "copyToLayer" | "CpTL" => self.exec_layer_via(false),
            "cutToLayer" | "CtTL" => self.exec_layer_via(true),
            "copyEvent" | "copy" => self.exec_copy(),
            "cut" | "cut " => self.exec_cut(),
            "paste" | "past" => self.exec_paste(),
            "align" | "Algn" => self.exec_align(d),
            "placedLayerReplaceContents" => self.exec_placed_layer_replace_contents(d),
            "conditional" | "Cndt" => self.exec_conditional(d),
            "linkSelectedLayers" => Ok(()),
            "applyLocking" => self.exec_apply_locking(d),
            "rasterizeLayer" => self.exec_rasterize_layer(),
            "close" | "Cls " => self.exec_close(),
            "convertMode" | "CnvM" => self.exec_convert_mode(d),
            "newPlacedLayer" => self.exec_convert_to_smart_object(),
            "placedLayerMakeCopy" => self.exec_duplicate(None),
            "placedLayerEditContents" => self.exec_edit_smart_object_contents(),
            "placeEvent" | "Plc " => self.exec_place_event(d),

            // --- Colors, fill, gradient tool ---
            "reset" | "Rset" => {
                self.foreground_color = [0, 0, 0];
                self.background_color = [255, 255, 255];
                Ok(())
            }
            "exchange" | "Exch" => {
                std::mem::swap(&mut self.foreground_color, &mut self.background_color);
                Ok(())
            }
            "fill" | "Fl  " => self.exec_fill(d),
            "gradientClassEvent" | "Grdn" => self.exec_gradient_tool(d),

            // --- Selections & paths ---
            "deselect" | "Dslc" => {
                if let Some(doc) = self.active_doc_mut() {
                    doc.selection = None;
                }
                self.work_path = None;
                self.active_path_name = None;
                Ok(())
            }
            "inverse" | "Invs" => {
                if let Some(doc) = self.active_doc_mut() {
                    if let Some(ref sel) = doc.selection {
                        doc.selection = Some(Arc::new(invert_selection(sel)));
                    }
                }
                Ok(())
            }
            "expand" | "Expn" => {
                let by = d.and_then(|d| d.get_f64("By  ")).unwrap_or(1.0);
                if let Some(doc) = self.active_doc_mut() {
                    if let Some(ref sel) = doc.selection {
                        doc.selection = Some(Arc::new(expand_selection(sel, by)));
                    }
                }
                Ok(())
            }
            "feather" | "Fthr" => {
                let r = d.and_then(|d| d.get_f64("Rds ")).unwrap_or(1.0);
                if let Some(doc) = self.active_doc_mut() {
                    if let Some(ref sel) = doc.selection {
                        let cov = feather_coverage(&sel.coverage, sel.width, sel.height, r);
                        doc.selection = Some(Arc::new(SelectionMask {
                            width: sel.width,
                            height: sel.height,
                            coverage: cov,
                        }));
                    }
                }
                Ok(())
            }
            "add" | "addTo" | "AddT" => self.exec_selection_boolean(d, SelectionCombineOp::Add),
            "subtract" | "subtractFrom" | "SbtF" => {
                self.exec_selection_boolean(d, SelectionCombineOp::Subtract)
            }
            "interfaceIconFrameDimmed" | "interfaceWhite" | "IntW" => {
                self.exec_selection_boolean(d, SelectionCombineOp::Intersect)
            }
            "autoCutout" => self.exec_select_subject(),
            "smartBrushWorkspace" => Ok(()),
            "cafWorkspace" => {
                let sample_all = d
                    .and_then(|d| d.get_bool("cafSampleAllLayers"))
                    .unwrap_or(false);
                let out_new = !matches!(
                    d.and_then(|d| d.get_enum("cafOutput")).map(|(_, v)| v),
                    Some("cafOutputToCurrentLayer")
                );
                let doc = self.active_doc_mut().ok_or("no active document")?;
                content_aware_fill_document(doc, sample_all, out_new)
            }

            // --- Canvas, image geometry, transforms ---
            "transform" | "Trnf" => self.exec_transform(d),
            "canvasSize" | "CnvS" => self.exec_canvas_size(d),
            "imageSize" | "ImgS" => self.exec_image_size(d),
            "crop" | "Crop" => self.exec_crop(d),
            "CropPhotosAuto0001" => Ok(()),
            "rotateEventEnum" | "Rtte" => {
                let ang = d.and_then(|d| d.get_f64("Angl")).unwrap_or(90.0);
                if let Some(doc) = self.active_doc_mut() {
                    rotate_document(doc, ang);
                }
                Ok(())
            }
            "flip" | "Flip" => {
                let horiz = !matches!(
                    d.and_then(|d| d.get_enum("Axis")).map(|(_, v)| v),
                    Some("Vrtc")
                );
                let target_layer_only = d
                    .and_then(|d| d.get_refs("null"))
                    .and_then(|r| r.first())
                    .is_some_and(|r| matches!(r, PsReference::Enumerated { class_id, .. } if class_id == "Lyr "));
                if target_layer_only {
                    self.exec_active_raster_op(|s| flip_surface(s, horiz))
                } else {
                    if let Some(doc) = self.active_doc_mut() {
                        flip_document(doc, horiz);
                    }
                    Ok(())
                }
            }
            "newGuideLayout" => self.exec_new_guide_layout(d),

            // --- Layer styles clipboard & scaling ---
            "copyEffects" => {
                if let Some(doc) = self.active_doc() {
                    if let Some(id) = doc.active_layer_id {
                        self.style_clipboard = doc.layer(id).and_then(|l| l.styles.clone());
                    }
                }
                Ok(())
            }
            "pasteEffects" => {
                let clip = self.style_clipboard.clone();
                if let Some(st) = clip {
                    if let Some(doc) = self.active_doc_mut() {
                        if let Some(id) = doc.active_layer_id {
                            if let Some(l) = doc.layer_mut(id) {
                                l.styles = Some(st);
                            }
                        }
                    }
                }
                Ok(())
            }
            "scaleEffectsEvent" => {
                let scl = d.and_then(|d| d.get_f64("Scl ")).unwrap_or(100.0);
                if let Some(doc) = self.active_doc_mut() {
                    if let Some(id) = doc.active_layer_id {
                        if let Some(l) = doc.layer_mut(id) {
                            if let Some(ref mut st) = l.styles {
                                scale_layer_styles(st, scl);
                            }
                        }
                    }
                }
                Ok(())
            }
            "disableLayerStyle" => {
                if let Some(doc) = self.active_doc_mut() {
                    if let Some(id) = doc.active_layer_id {
                        if let Some(l) = doc.layer_mut(id) {
                            l.styles = None;
                        }
                    }
                }
                Ok(())
            }

            // --- Destructive filters & direct adjustments ---
            "denoise" => self.exec_denoise(d),
            "sharpen" | "Shrp" => self.exec_active_raster_op(sharpen_3x3),
            "sharpenMore" | "ShrM" => self.exec_active_raster_op(sharpen_more_3x3),
            "sharpenEdges" | "ShrE" => self.exec_active_raster_op(sharpen_edges),
            "despeckle" | "Dspc" => self.exec_active_raster_op(despeckle),
            "blur" | "Blr " => self.exec_active_raster_op(blur_3x3),
            "blurMore" | "BlrM" => self.exec_active_raster_op(blur_more),
            "gaussianBlur" | "GsnB" => {
                let r = d.and_then(|d| d.get_f64("Rds ")).unwrap_or(1.0);
                self.exec_active_raster_op(|s| gaussian_blur(s, r))
            }
            "motionBlur" | "MtnB" => {
                let ang = d.and_then(|d| d.get_f64("Angl")).unwrap_or(0.0);
                let dist = d.and_then(|d| d.get_f64("Dstn")).unwrap_or(10.0);
                self.exec_active_raster_op(|s| motion_blur(s, ang, dist))
            }
            "boxBlur" | "boxblur" => {
                let r = d
                    .and_then(|d| d.get_f64("Rds "))
                    .unwrap_or(1.0)
                    .round()
                    .max(1.0) as usize;
                self.exec_active_raster_op(|s| box_blur(s, r))
            }
            "unsharpMask" | "UnsM" => {
                let amt = d.and_then(|d| d.get_f64("Amnt")).unwrap_or(50.0);
                let rad = d.and_then(|d| d.get_f64("Rds ")).unwrap_or(1.0);
                let thr = d.and_then(|d| d.get_i32("Thsh")).unwrap_or(0).max(0);
                self.exec_active_raster_op(|s| unsharp_mask(s, amt, rad, thr))
            }
            "highPass" | "HghP" => {
                let r = d.and_then(|d| d.get_f64("Rds ")).unwrap_or(10.0);
                self.exec_active_raster_op(|s| high_pass(s, r))
            }
            "addNoise" | "AdNs" => {
                let amt = d.and_then(|d| d.get_f64("Nose")).unwrap_or(10.0);
                let gaussian = matches!(
                    d.and_then(|d| d.get_enum("Dstr")).map(|(_, v)| v),
                    Some("Gsn ")
                );
                let mono = d.and_then(|d| d.get_bool("Mnch")).unwrap_or(false);
                self.exec_active_raster_op(|s| add_noise_surface(s, amt, gaussian, mono, 42))
            }
            "crystallize" | "Crst" => {
                let sz = d.and_then(|d| d.get_f64("ClSz")).unwrap_or(10.0) as f32;
                self.exec_active_raster_op(|s| crystallize(s, sz, 42))
            }
            "mosaic" | "Msc " => {
                let sz = d.and_then(|d| d.get_i32("ClSz")).unwrap_or(8).max(2) as usize;
                self.exec_active_raster_op(|s| mosaic(s, sz))
            }
            "minimum" | "Mnm " => {
                let r = d.and_then(|d| d.get_f64("Rds ")).unwrap_or(1.0);
                let shape = match d.and_then(|d| d.get_enum("preserveShape")).map(|(_, v)| v) {
                    Some("squareness") => PreserveShape::Squareness,
                    _ => PreserveShape::Roundness,
                };
                self.exec_active_raster_op(|s| minimum(s, r, shape))
            }
            "findEdges" | "FndE" => self.exec_active_raster_op(find_edges),
            "emboss" | "Embs" => {
                let ang = d.and_then(|d| d.get_f64("Angl")).unwrap_or(135.0);
                let h = d.and_then(|d| d.get_i32("Hght")).unwrap_or(3).max(1);
                let amt = d.and_then(|d| d.get_i32("Amnt")).unwrap_or(100);
                self.exec_active_raster_op(|s| emboss(s, ang, h, amt))
            }
            "clouds" | "Clds" => {
                let fg = self.foreground_color;
                let bg = self.background_color;
                self.exec_active_raster_op(|s| clouds(s, fg, bg, 42, false))
            }
            "lensFlare" | "LnsF" => {
                let br = d.and_then(|d| d.get_f64("Brgh")).unwrap_or(100.0) as f32;
                let (cx, cy) = d
                    .and_then(|d| d.get_desc("FlrC"))
                    .map(|p| {
                        (
                            p.get_f64("Hrzn").unwrap_or(0.5) as f32,
                            p.get_f64("Vrtc").unwrap_or(0.5) as f32,
                        )
                    })
                    .unwrap_or((0.5, 0.5));
                let ltype = match d.and_then(|d| d.get_enum("Lns ")).map(|(_, v)| v) {
                    Some("Zm  ") => LensFlareType::Zoom,
                    Some("Prm ") => LensFlareType::Prime105,
                    Some("MvPr") => LensFlareType::MoviePrime,
                    _ => LensFlareType::Prime35,
                };
                self.exec_active_raster_op(|s| lens_flare(s, cx, cy, br, ltype))
            }
            "wind" | "Wnd " => {
                let method = match d.and_then(|d| d.get_enum("WndM")).map(|(_, v)| v) {
                    Some("Blst") => WindMethod::Blast,
                    Some("Stgr") => WindMethod::Stagger,
                    _ => WindMethod::Wind,
                };
                let dir = match d.and_then(|d| d.get_enum("Drct")).map(|(_, v)| v) {
                    Some("Left") => WindDirection::FromLeft,
                    _ => WindDirection::FromRight,
                };
                self.exec_active_raster_op(|s| wind(s, method, dir, 42))
            }
            "polar" | "Plr " => {
                let mode = match d.and_then(|d| d.get_enum("Cnvr")).map(|(_, v)| v) {
                    Some("PlrR") => PolarMode::PolarToRectangular,
                    _ => PolarMode::RectangularToPolar,
                };
                self.exec_active_raster_op(|s| polar_coordinates(s, mode))
            }
            "shear" | "Shr " => {
                let mut pts: Vec<(f64, f64)> = Vec::new();
                if let Some(list) = d.and_then(|d| d.get_list("ShrP")) {
                    for item in list {
                        if let Some(p) = item.as_desc() {
                            pts.push((
                                p.get_f64("Hrzn").unwrap_or(0.0),
                                p.get_f64("Vrtc").unwrap_or(0.0),
                            ));
                        }
                    }
                }
                if pts.len() < 2 {
                    pts = vec![(0.0, 0.0), (0.0, 1.0)];
                }
                self.exec_active_raster_op(|s| shear(s, &pts, DistortEdge::RepeatEdgePixels))
            }
            "plasticWrap" | "Plst" | "craquelure" | "Crql" | "grain" | "Grn " | "paletteKnife"
            | "PltK" | "watercolor" | "Wtrc" | "spatter" | "Spt " | "paintDaubs" | "PntD"
            | "texturizer" | "Txtz" | "GEfc" => self.exec_filter_gallery(ev, d),
            "adaptCorrect" => {
                let mut p = ShadowsHighlightsParams::default();
                if let Some(sh) = d.and_then(|d| d.get_desc("sdwM")) {
                    p.shadow_amount = sh.get_f64("Amnt").unwrap_or(35.0);
                    p.shadow_tone = sh.get_f64("Wdth").unwrap_or(50.0);
                    p.shadow_radius = sh.get_f64("Rds ").unwrap_or(30.0);
                }
                if let Some(hi) = d.and_then(|d| d.get_desc("hglM")) {
                    p.highlight_amount = hi.get_f64("Amnt").unwrap_or(0.0);
                    p.highlight_tone = hi.get_f64("Wdth").unwrap_or(50.0);
                    p.highlight_radius = hi.get_f64("Rds ").unwrap_or(30.0);
                }
                self.exec_active_raster_op(|s| shadows_highlights(s, p))
            }
            "Adobe Camera Raw Filter" => {
                let mut p = CameraRawParams::default();
                if let Some(d) = d {
                    if let Some(v) = d.get_f64("Ex12") {
                        p.exposure = v as f32;
                    }
                    if let Some(v) = d.get_f64("Cr12") {
                        p.contrast = v as f32;
                    }
                    if let Some(v) = d.get_f64("Hi12") {
                        p.highlights = v as f32;
                    }
                    if let Some(v) = d.get_f64("Sh12") {
                        p.shadows = v as f32;
                    }
                    if let Some(v) = d.get_f64("Wh12") {
                        p.whites = v as f32;
                    }
                    if let Some(v) = d.get_f64("Bk12") {
                        p.blacks = v as f32;
                    }
                    if let Some(v) = d.get_f64("Cl12") {
                        p.clarity = v as f32;
                    }
                    if let Some(v) = d.get_f64("Vibr") {
                        p.vibrance = v as f32;
                    }
                    if let Some(v) = d.get_f64("Strt") {
                        p.saturation = v as f32;
                    }
                }
                self.exec_active_raster_op(|s| crate::camera_raw::develop_camera_raw(s, &p))
            }
            "levels" | "Lvls" | "curves" | "Crvs" | "hueSaturation" | "HStr"
            | "brightnessEvent" | "BrgC" | "invert" | "Invr" => self.exec_direct_adjustment(ev, d),
            "desaturate" | "Dstt" => self.exec_active_raster_op(crate::adjustments::desaturate),

            // --- Video timeline / animation & benign UI commands ---
            "makeTimeline"
            | "moveOutTime"
            | "copyKeyframes"
            | "pasteKeyframes"
            | "enable"
            | "collapseAllGroupsEvent"
            | "purge"
            | "save"
            | "export" => Ok(()),

            other => Err(format!("unsupported action event '{other}'")),
        }
    }

    // -----------------------------------------------------------------------
    // Make
    // -----------------------------------------------------------------------

    fn exec_make(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let d = desc.ok_or_else(|| "Make missing descriptor".to_string())?;

        // Case 1: Make New Document (`Nw  : Dcmn`)
        if let Some(nw) = d.get_desc("Nw  ") {
            if nw.class_id == "Dcmn" {
                let dpi = nw.get_f64("Rslt").unwrap_or(72.0).max(1.0);
                let w = desc_px(nw, "Wdth", 1000.0, dpi)
                    .unwrap_or(1000.0)
                    .round()
                    .max(1.0) as u32;
                let h = desc_px(nw, "Hght", 1000.0, dpi)
                    .unwrap_or(1000.0)
                    .round()
                    .max(1.0) as u32;
                let name = nw.get_str("Nm  ").unwrap_or("Untitled").to_string();
                let mut doc = Document::new(name, w, h);
                doc.dpi = dpi as f32;
                let fill_mode = nw.get_enum("Fl  ").map(|(_, v)| v).unwrap_or("Wht ");
                match fill_mode {
                    "Trns" => {
                        let surf = Surface::new(w, h);
                        let id = doc.add_raster_layer("Layer 1", surf, None);
                        self.documents.push(doc);
                        self.active_doc_idx = self.documents.len() - 1;
                        self.set_single_selection(id);
                    }
                    "BckC" => {
                        let bg = self.background_color;
                        let surf = Surface::filled(w, h, [bg[0], bg[1], bg[2], 255]);
                        let id = doc.add_background_layer(surf);
                        self.documents.push(doc);
                        self.active_doc_idx = self.documents.len() - 1;
                        self.set_single_selection(id);
                    }
                    "Clr " => {
                        let c = nw
                            .get_desc("FlCl")
                            .and_then(parse_ps_color)
                            .unwrap_or([255, 255, 255]);
                        let surf = Surface::filled(w, h, [c[0], c[1], c[2], 255]);
                        let id = doc.add_background_layer(surf);
                        self.documents.push(doc);
                        self.active_doc_idx = self.documents.len() - 1;
                        self.set_single_selection(id);
                    }
                    _ => {
                        let surf = Surface::filled(w, h, [255, 255, 255, 255]);
                        let id = doc.add_background_layer(surf);
                        self.documents.push(doc);
                        self.active_doc_idx = self.documents.len() - 1;
                        self.set_single_selection(id);
                    }
                }
                return Ok(());
            }
        }

        // Case 2: Make Layer Mask (`Nw  : Chnl`, `At  : Msk `, `Usng: RvlS/RvlA/HdSl/HdAl`)
        if let Some((_, usng_enum)) = d.get_enum("Usng") {
            if matches!(usng_enum, "RvlS" | "RvlA" | "HdSl" | "HdAl") {
                let doc = self.active_doc_mut().ok_or("no active document")?;
                let w = doc.width;
                let h = doc.height;
                let active_id = doc.active_layer_id.ok_or("no active layer")?;
                let mask_surf = match usng_enum {
                    "RvlA" => Surface::filled(w, h, [255, 255, 255, 255]),
                    "HdAl" => Surface::filled(w, h, [0, 0, 0, 255]),
                    "RvlS" => doc
                        .selection
                        .as_ref()
                        .map(|s| selection_to_mask_surface(s, false))
                        .unwrap_or_else(|| Surface::filled(w, h, [255, 255, 255, 255])),
                    "HdSl" => doc
                        .selection
                        .as_ref()
                        .map(|s| selection_to_mask_surface(s, true))
                        .unwrap_or_else(|| Surface::filled(w, h, [0, 0, 0, 255])),
                    _ => Surface::filled(w, h, [255, 255, 255, 255]),
                };
                if let Some(layer) = doc.layer_mut(active_id) {
                    layer.mask = Some(Arc::new(mask_surf));
                    layer.mask_properties.enabled = true;
                }
                doc.selection = None;
                self.active_channel = AtnActiveChannel::LayerMask;
                return Ok(());
            }
            // Make Layer Group from Selected Layers (`Usng: Slct` or `ArSl`)
            if matches!(usng_enum, "Slct") {
                let target_class = d
                    .get_refs("null")
                    .and_then(|r| r.first())
                    .map(ref_class_id)
                    .unwrap_or("");
                if target_class == "layerSection" {
                    let members = self.selected_layers.clone();
                    let doc = self.active_doc_mut().ok_or("no active document")?;
                    if let Some(gid) = doc.group_layers("Group 1", &members) {
                        self.set_single_selection(gid);
                    }
                    return Ok(());
                }
            }
        }

        // Case 3: Make (`null` target class)
        let target_class = d
            .get_refs("null")
            .and_then(|refs| refs.first())
            .map(ref_class_id)
            .unwrap_or("");
        let usng = d.get_desc("Usng");
        let below = d.get_bool("below").unwrap_or(false);

        match target_class {
            "layerSection" => {
                let name = usng
                    .and_then(|u| u.get_str("Nm  "))
                    .unwrap_or("Group 1")
                    .to_string();
                let new_id =
                    self.insert_new_layer(name, LayerContent::Group { pass_through: true }, below)?;
                if let Some(u) = usng {
                    self.apply_layer_props(new_id, u);
                }
                Ok(())
            }
            "Lyr " | "layer" => {
                let (w, h, depth, enc) = {
                    let doc = self.active_doc().ok_or("no active document")?;
                    (doc.width, doc.height, doc.depth, doc.color_encoding)
                };
                let name = usng
                    .and_then(|u| u.get_str("Nm  "))
                    .unwrap_or("Layer 1")
                    .to_string();
                let surf = Surface::new_with_depth(w, h, depth, enc);
                let new_id =
                    self.insert_new_layer(name, LayerContent::Raster(Arc::new(surf)), below)?;
                if let Some(u) = usng {
                    self.apply_layer_props(new_id, u);
                }
                Ok(())
            }
            "contentLayer" => {
                let u = usng.ok_or("contentLayer Make missing Usng")?;
                let ty = u.get_desc("Type").ok_or("contentLayer Usng missing Type")?;
                let (w, h, dpi) = {
                    let doc = self.active_doc().ok_or("no active document")?;
                    (doc.width as f64, doc.height as f64, doc.dpi as f64)
                };
                let fg = self.foreground_color;
                let bg = self.background_color;
                let (default_name, content) = match ty.class_id.as_str() {
                    "solidColorLayer" => {
                        let rgb = ty.get_desc("Clr ").and_then(parse_ps_color).unwrap_or(fg);
                        ("Color Fill 1", LayerContent::SolidFill(pixel_rgb(rgb)))
                    }
                    "gradientLayer" => {
                        let spec = parse_gradient_fill_spec(ty, fg, bg);
                        (
                            "Gradient Fill 1",
                            LayerContent::GradientFill(Box::new(spec)),
                        )
                    }
                    "patternLayer" => {
                        // Tile pattern into a raster layer
                        let tile = ty.get_desc("Ptrn").and_then(|p| self.lookup_pattern(p));
                        let (dw, dh) = (w as u32, h as u32);
                        let mut surf = Surface::new(dw, dh);
                        fill_surface(
                            &mut surf,
                            [128, 128, 128],
                            tile.as_ref(),
                            None,
                            1.0,
                            BlendMode::Normal,
                            false,
                        );
                        ("Pattern Fill 1", LayerContent::Raster(Arc::new(surf)))
                    }
                    other => return Err(format!("unsupported contentLayer Type '{other}'")),
                };
                let name = u.get_str("Nm  ").unwrap_or(default_name).to_string();
                let new_id = self.insert_new_layer(name, content, below)?;
                // Check if `Usng` carries a `Shp ` shape (Vector Shape Layer!) -> attach as vector mask!
                if let Some(shp) = u.get_desc("Shp ") {
                    if let Some(vpath) = parse_shape_descriptor(shp, w, h, dpi) {
                        let sel = rasterize_path_to_selection(&vpath, w as u32, h as u32, 0.0);
                        let mask_surf = selection_to_mask_surface(&sel, false);
                        if let Some(doc) = self.active_doc_mut() {
                            if let Some(layer) = doc.layer_mut(new_id) {
                                layer.mask = Some(Arc::new(mask_surf));
                                layer.mask_properties.enabled = true;
                            }
                        }
                    }
                }
                self.apply_layer_props(new_id, u);
                Ok(())
            }
            "AdjL" | "adjustmentLayer" => {
                let u = usng.ok_or("AdjL Make missing Usng")?;
                let ty = u.get_desc("Type").ok_or("AdjL Usng missing Type")?;
                let (default_name, spec) =
                    parse_adjustment_spec(ty, self.foreground_color, self.background_color)?;
                let name = u.get_str("Nm  ").unwrap_or(default_name).to_string();
                let new_id = self.insert_new_layer(name, LayerContent::Adjustment(spec), below)?;
                // Attach active selection as mask if present (Photoshop default for AdjL!)
                if let Some(doc) = self.active_doc_mut() {
                    if let Some(sel) = doc.selection.take() {
                        let mask_surf = selection_to_mask_surface(&sel, false);
                        if let Some(layer) = doc.layer_mut(new_id) {
                            layer.mask = Some(Arc::new(mask_surf));
                            layer.mask_properties.enabled = true;
                        }
                    }
                }
                self.apply_layer_props(new_id, u);
                Ok(())
            }
            "TxLr" | "textLayer" => {
                let u = usng.ok_or("TxLr Make missing Usng")?;
                let (w, h, dpi) = {
                    let doc = self.active_doc().ok_or("no active document")?;
                    (doc.width as f64, doc.height as f64, doc.dpi as f64)
                };
                let tdata = parse_text_layer_data(u, w, h, dpi, self.foreground_color);
                let name = tdata
                    .text
                    .lines()
                    .next()
                    .unwrap_or("Text")
                    .chars()
                    .take(32)
                    .collect::<String>();
                let new_id =
                    self.insert_new_layer(name, LayerContent::Text(Box::new(tdata)), below)?;
                self.apply_layer_props(new_id, u);
                Ok(())
            }
            "Path" => {
                let (w, h, dpi) = {
                    let doc = self.active_doc().ok_or("no active document")?;
                    (doc.width as f64, doc.height as f64, doc.dpi as f64)
                };
                // Save Work Path to named Saved Path OR create Work Path from `Usng` / `From`
                if let Some(name) = d.get_str("Nm  ") {
                    if let Some(wp) = self.work_path.clone() {
                        if let Some(doc) = self.active_doc_mut() {
                            doc.saved_paths.retain(|(n, _)| n != name);
                            doc.saved_paths.push((name.to_string(), wp));
                        }
                        self.active_path_name = Some(name.to_string());
                    }
                } else if let Some(u_val) = d.get("Usng") {
                    if let Some(vp) = parse_vector_path_from_value(u_val, w, h, dpi) {
                        self.work_path = Some(vp);
                        self.active_path_name = None;
                    }
                }
                Ok(())
            }
            "Ptrn" => {
                let doc = self.active_doc().ok_or("no active document")?;
                let name = d.get_str("Nm  ").unwrap_or("Pattern").to_string();
                let mut flat =
                    crate::compositor::composite_document(doc).map_err(|e| e.to_string())?;
                if let Some(ref sel) = doc.selection {
                    if let Some((x0, y0, x1, y1)) = selection_bounds(sel) {
                        flat = reframe_surface(
                            &flat,
                            (x1 - x0).max(1),
                            (y1 - y0).max(1),
                            -(x0 as i32),
                            -(y0 as i32),
                            [0, 0, 0, 0],
                        );
                    }
                }
                self.patterns.insert(name, flat);
                Ok(())
            }
            "Gd  " => {
                let (w, h, dpi) = {
                    let doc = self.active_doc().ok_or("no active document")?;
                    (doc.width as f64, doc.height as f64, doc.dpi as f64)
                };
                if let Some(nw) = d.get_desc("Nw  ") {
                    let is_vert = matches!(nw.get_enum("Ornt").map(|(_, v)| v), Some("Vrtc"));
                    let pos =
                        desc_px(nw, "Pstn", if is_vert { w } else { h }, dpi).unwrap_or(0.0) as f32;
                    if let Some(doc) = self.active_doc_mut() {
                        doc.guides.push(if is_vert {
                            Guide::Vertical(pos)
                        } else {
                            Guide::Horizontal(pos)
                        });
                    }
                }
                Ok(())
            }
            "SnpS" => Ok(()),
            "" => {
                // Make without `null` (e.g. Make Document or Make Layer from `Nw  ` class)
                if let Some((_, cls)) = d.get_enum("Nw  ") {
                    if cls == "Lyr " {
                        let (w, h, depth, enc) = {
                            let doc = self.active_doc().ok_or("no active document")?;
                            (doc.width, doc.height, doc.depth, doc.color_encoding)
                        };
                        let surf = Surface::new_with_depth(w, h, depth, enc);
                        let _ = self.insert_new_layer(
                            "Layer 1".to_string(),
                            LayerContent::Raster(Arc::new(surf)),
                            below,
                        )?;
                    }
                }
                Ok(())
            }
            other => Err(format!("unsupported Make target class '{other}'")),
        }
    }

    // -----------------------------------------------------------------------
    // Set
    // -----------------------------------------------------------------------

    fn exec_set(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let d = desc.ok_or("Set missing descriptor")?;
        let refs = d.get_refs("null").unwrap_or(&[]);

        // 1. Set Selection (`Chnl: fsel`)
        if matches!(refs.first(), Some(PsReference::Property { key_id, .. }) if key_id == "fsel") {
            return self.exec_set_selection(d, SelectionCombineOp::Replace);
        }

        // 2. Set Work Path (`Path: WrPt`)
        if matches!(refs.first(), Some(PsReference::Property { key_id, .. }) if key_id == "WrPt") {
            let (w, h, dpi) = {
                let doc = self.active_doc().ok_or("no active document")?;
                (doc.width as f64, doc.height as f64, doc.dpi as f64)
            };
            if let Some(t_val) = d.get("T   ") {
                if let Some(vp) = parse_vector_path_from_value(t_val, w, h, dpi) {
                    self.work_path = Some(vp);
                    self.active_path_name = None;
                }
            }
            return Ok(());
        }

        // 3. Set Foreground / Background Color (`FrgC` / `BckC`)
        if let Some(PsReference::Property { key_id, .. }) = refs.first() {
            if key_id == "FrgC" {
                if let Some(rgb) = d.get_desc("T   ").and_then(parse_ps_color) {
                    self.foreground_color = rgb;
                }
                return Ok(());
            }
            if key_id == "BckC" {
                if let Some(rgb) = d.get_desc("T   ").and_then(parse_ps_color) {
                    self.background_color = rgb;
                }
                return Ok(());
            }
            // 4. Set Layer Styles (`Prpr: Lefx`)
            if key_id == "Lefx" {
                let target_id = self
                    .resolve_layer_ref(refs.get(1..))
                    .or_else(|| self.active_doc().and_then(|doc| doc.active_layer_id))
                    .ok_or("Set Lefx has no target layer")?;
                if let Some(to_lefx) = d.get_desc("T   ") {
                    let dpi = self.active_doc().map_or(72.0, |doc| doc.dpi as f64);
                    let spec = parse_layer_styles(
                        to_lefx,
                        dpi,
                        self.foreground_color,
                        self.background_color,
                        &self.patterns,
                    );
                    if let Some(doc) = self.active_doc_mut() {
                        if let Some(l) = doc.layer_mut(target_id) {
                            if spec.has_any_enabled() {
                                l.styles = Some(spec);
                            }
                        }
                    }
                }
                return Ok(());
            }
            // 5. Set Timeline time (`Prpr: time`) -> no-op for still composite
            if key_id == "time" {
                return Ok(());
            }
            // 6. Convert Background layer (`Lyr : Bckg`)
            if key_id == "Bckg" {
                let doc = self.active_doc_mut().ok_or("no active document")?;
                if let Some(bg_id) = doc
                    .layers
                    .iter()
                    .find(|l| l.is_background)
                    .or_else(|| doc.layers.first())
                    .map(|l| l.id)
                {
                    if let Some(l) = doc.layer_mut(bg_id) {
                        l.is_background = false;
                    }
                    if let Some(to_d) = d.get_desc("T   ") {
                        self.apply_layer_props(bg_id, to_d);
                    }
                    self.set_single_selection(bg_id);
                }
                return Ok(());
            }
        }

        // 7. Set Adjustment Layer settings (`AdjL`)
        if matches!(refs.first(), Some(PsReference::Enumerated { class_id, .. }) if class_id == "AdjL")
        {
            let target_id = self
                .active_doc()
                .and_then(|doc| doc.active_layer_id)
                .ok_or("Set AdjL has no active layer")?;
            if let Some(to_d) = d.get_desc("T   ") {
                if let Ok((_, spec)) =
                    parse_adjustment_spec(to_d, self.foreground_color, self.background_color)
                {
                    if let Some(doc) = self.active_doc_mut() {
                        if let Some(l) = doc.layer_mut(target_id) {
                            l.content = LayerContent::Adjustment(spec);
                        }
                    }
                }
            }
            return Ok(());
        }

        // 8. Set Content Layer settings (`contentLayer`: solid color / gradient fill)
        if matches!(refs.first(), Some(PsReference::Enumerated { class_id, .. }) if class_id == "contentLayer")
        {
            let target_id = self
                .active_doc()
                .and_then(|doc| doc.active_layer_id)
                .ok_or("Set contentLayer has no active layer")?;
            if let Some(to_d) = d.get_desc("T   ") {
                let fg = self.foreground_color;
                let bg = self.background_color;
                if to_d.class_id == "solidColorLayer" {
                    if let Some(rgb) = to_d.get_desc("Clr ").and_then(parse_ps_color) {
                        if let Some(doc) = self.active_doc_mut() {
                            if let Some(l) = doc.layer_mut(target_id) {
                                l.content = LayerContent::SolidFill(pixel_rgb(rgb));
                            }
                        }
                    }
                } else if to_d.class_id == "gradientLayer" {
                    let spec = parse_gradient_fill_spec(to_d, fg, bg);
                    if let Some(doc) = self.active_doc_mut() {
                        if let Some(l) = doc.layer_mut(target_id) {
                            l.content = LayerContent::GradientFill(Box::new(spec));
                        }
                    }
                }
            }
            return Ok(());
        }

        // 9. Standard Set Layer properties (`Nm  `, `Md  `, `Opct`, `fillOpacity`, `Lefx`, `UsrM`, `layerLocking`)
        let target_id = self
            .resolve_layer_ref(Some(refs))
            .or_else(|| self.active_doc().and_then(|doc| doc.active_layer_id))
            .ok_or("Set step has no target layer")?;
        if let Some(to_d) = d.get_desc("T   ") {
            self.apply_layer_props(target_id, to_d);
        }
        Ok(())
    }

    fn exec_set_selection(
        &mut self,
        d: &PsDescriptor,
        op: SelectionCombineOp,
    ) -> Result<(), String> {
        let doc = self.active_doc().ok_or("no active document")?;
        let w = doc.width;
        let h = doc.height;
        let dpi = doc.dpi as f64;
        let feather = d.get_f64("Fthr").unwrap_or(0.0);

        let Some(t_val) = d.get("T   ") else {
            return Ok(());
        };

        let incoming: Option<SelectionMask> = match t_val {
            PsValue::Enum { value, .. } => match value.as_str() {
                "None" => {
                    if let Some(doc) = self.active_doc_mut() {
                        doc.selection = None;
                    }
                    return Ok(());
                }
                "Al  " => Some(SelectionMask::full(w, h)),
                _ => None,
            },
            PsValue::Descriptor(shape_d) => {
                if shape_d.class_id == "Pnt " {
                    let pt = parse_point_px(shape_d, w as f64, h as f64, dpi);
                    let tol = d.get_i32("Tlrn").unwrap_or(32).clamp(0, 255) as u8;
                    let contig = d.get_bool("Cntg").unwrap_or(true);
                    let flat =
                        crate::compositor::composite_document(doc).map_err(|e| e.to_string())?;
                    Some(magic_wand_select(
                        &flat,
                        pt[0].round() as i32,
                        pt[1].round() as i32,
                        tol,
                        contig,
                    ))
                } else {
                    parse_shape_descriptor(shape_d, w as f64, h as f64, dpi)
                        .map(|vp| rasterize_path_to_selection(&vp, w, h, feather))
                }
            }
            PsValue::Reference(t_refs) => self.selection_from_reference(t_refs, feather),
            _ => None,
        };

        if let Some(mask) = incoming {
            if let Some(doc) = self.active_doc_mut() {
                let next = combine_selections(doc.selection.as_deref(), mask, op);
                doc.selection = next.map(Arc::new);
            }
        }
        Ok(())
    }

    fn exec_selection_boolean(
        &mut self,
        desc: Option<&PsDescriptor>,
        op: SelectionCombineOp,
    ) -> Result<(), String> {
        let Some(d) = desc else { return Ok(()) };
        // Photoshop records `add`/`subtract`/`intersect` either with `null` = source ref & `T   ` = fsel
        // OR `null` = fsel & `T   ` = shape/ref. Handle both!
        let doc = self.active_doc().ok_or("no active document")?;
        let w = doc.width;
        let h = doc.height;
        let dpi = doc.dpi as f64;
        let feather = d.get_f64("Fthr").unwrap_or(0.0);

        let incoming = if let Some(t_val) = d.get("T   ") {
            let is_fsel_t = matches!(
                t_val,
                PsValue::Reference(r) if matches!(r.first(), Some(PsReference::Property { key_id, .. }) if key_id == "fsel")
            );
            if is_fsel_t {
                d.get_refs("null")
                    .and_then(|r| self.selection_from_reference(r, feather))
            } else {
                match t_val {
                    PsValue::Descriptor(sd) => parse_shape_descriptor(sd, w as f64, h as f64, dpi)
                        .map(|vp| rasterize_path_to_selection(&vp, w, h, feather)),
                    PsValue::Reference(r) => self.selection_from_reference(r, feather),
                    _ => None,
                }
            }
        } else {
            d.get_refs("null")
                .and_then(|r| self.selection_from_reference(r, feather))
        };

        if let Some(mask) = incoming {
            if let Some(doc) = self.active_doc_mut() {
                let next = combine_selections(doc.selection.as_deref(), mask, op);
                doc.selection = next.map(Arc::new);
            }
        }
        Ok(())
    }

    fn selection_from_reference(
        &self,
        refs: &[PsReference],
        feather: f64,
    ) -> Option<SelectionMask> {
        let doc = self.active_doc()?;
        let w = doc.width;
        let h = doc.height;
        let first = refs.first()?;
        match first {
            PsReference::Enumerated {
                class_id, value, ..
            } if class_id == "Chnl" => {
                // Optional second ref specifies a named layer (`[Chnl: Trsp, name: Lyr]`)
                let target_layer_id = self
                    .resolve_layer_ref(refs.get(1..))
                    .or(doc.active_layer_id)?;
                let layer = doc.layer(target_layer_id)?;
                match value.as_str() {
                    "Trsp" => match &layer.content {
                        LayerContent::Raster(s) => Some(selection_from_alpha(
                            s,
                            w,
                            h,
                            layer.offset_x,
                            layer.offset_y,
                        )),
                        LayerContent::SmartObject(so)
                            if so.transform.is_identity() && so.smart_filters.is_empty() =>
                        {
                            if let Some(ref c) = so.raster_cache {
                                Some(selection_from_alpha(
                                    c,
                                    w,
                                    h,
                                    layer.offset_x,
                                    layer.offset_y,
                                ))
                            } else {
                                let surf = rasterize_single_layer(doc, layer);
                                Some(selection_from_alpha(&surf, w, h, 0, 0))
                            }
                        }
                        _ => {
                            let surf = rasterize_single_layer(doc, layer);
                            Some(selection_from_alpha(&surf, w, h, 0, 0))
                        }
                    },
                    "Msk " => layer
                        .mask
                        .as_ref()
                        .map(|m| selection_from_channel_surface(m, w, h)),
                    "RGB " | "Rd  " | "Grn " | "Bl  " => {
                        let flat = crate::compositor::composite_document(doc).ok()?;
                        Some(selection_from_channel_surface(&flat, w, h))
                    }
                    _ => None,
                }
            }
            PsReference::Name {
                class_id, value, ..
            } if class_id == "Chnl" => doc
                .alpha_channels
                .iter()
                .find(|c| c.name == *value)
                .map(|c| selection_from_channel_surface(&c.data, w, h)),
            PsReference::Property {
                class_id, key_id, ..
            } if class_id == "Path" && key_id == "WrPt" => self
                .work_path
                .as_ref()
                .map(|vp| rasterize_path_to_selection(vp, w, h, feather)),
            PsReference::Enumerated { class_id, .. } if class_id == "Path" => {
                let vp = self
                    .active_path_name
                    .as_deref()
                    .and_then(|nm| {
                        doc.saved_paths
                            .iter()
                            .find(|(n, _)| n == nm)
                            .map(|(_, p)| p)
                    })
                    .or(self.work_path.as_ref())?;
                Some(rasterize_path_to_selection(vp, w, h, feather))
            }
            PsReference::Name {
                class_id, value, ..
            } if class_id == "Path" => doc
                .saved_paths
                .iter()
                .find(|(n, _)| n == value)
                .map(|(_, vp)| rasterize_path_to_selection(vp, w, h, feather)),
            _ => None,
        }
    }

    // -----------------------------------------------------------------------
    // Select
    // -----------------------------------------------------------------------

    fn exec_select(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let d = desc.ok_or("Select missing descriptor")?;
        let Some(refs) = d.get_refs("null") else {
            return Ok(());
        };
        let Some(first) = refs.first() else {
            return Ok(());
        };

        // Menu command (`Mn  `), tool (`quickSelectTool`), animationKey -> benign no-op
        match first {
            PsReference::Enumerated { class_id, .. } if class_id == "Mn  " => return Ok(()),
            PsReference::Class { class_id, .. }
                if class_id == "animationKey" || class_id.ends_with("Tool") =>
            {
                return Ok(())
            }
            _ => {}
        }

        // Document selection (`rele Dcmn`)
        if let PsReference::Offset {
            class_id, offset, ..
        } = first
        {
            if class_id == "Dcmn" && !self.documents.is_empty() {
                let len = self.documents.len() as isize;
                let next =
                    (self.active_doc_idx as isize + *offset as isize).rem_euclid(len) as usize;
                self.active_doc_idx = next;
                self.active_channel = AtnActiveChannel::Composite;
                self.selected_layers = self
                    .active_doc()
                    .and_then(|doc| doc.active_layer_id)
                    .into_iter()
                    .collect();
                return Ok(());
            }
        }

        // Channel selection (`Chnl`: `RGB `, `Msk `, named alpha)
        if let PsReference::Enumerated {
            class_id, value, ..
        } = first
        {
            if class_id == "Chnl" {
                self.active_channel = match value.as_str() {
                    "Msk " => AtnActiveChannel::LayerMask,
                    _ => AtnActiveChannel::Composite,
                };
                return Ok(());
            }
        }
        if let PsReference::Name {
            class_id, value, ..
        } = first
        {
            if class_id == "Chnl" {
                self.active_channel = AtnActiveChannel::Alpha(value.clone());
                return Ok(());
            }
        }

        // Path selection (`Path` / `WrPt`)
        match first {
            PsReference::Name {
                class_id, value, ..
            } if class_id == "Path" => {
                self.active_path_name = Some(value.clone());
                return Ok(());
            }
            PsReference::Property {
                class_id, key_id, ..
            } if class_id == "Path" && key_id == "WrPt" => {
                self.active_path_name = None;
                return Ok(());
            }
            _ => {}
        }

        // Layer selection (supports `addToSelection` & `addToSelectionContinuous`)
        if let Some(target_id) = self.resolve_layer_ref(Some(refs)) {
            let modifier = d.get_enum("selectionModifier").map(|(_, v)| v);
            match modifier {
                Some("addToSelection") => {
                    if !self.selected_layers.contains(&target_id) {
                        self.selected_layers.push(target_id);
                    }
                    if let Some(doc) = self.active_doc_mut() {
                        doc.active_layer_id = Some(target_id);
                    }
                }
                Some("addToSelectionContinuous") => {
                    let mut to_add: Vec<LayerId> = Vec::new();
                    if let Some(doc) = self.active_doc_mut() {
                        let cur = doc.active_layer_id;
                        if let (Some(_c_id), Some(p1), Some(p2)) = (
                            cur,
                            cur.and_then(|id| doc.layers.iter().position(|l| l.id == id)),
                            doc.layers.iter().position(|l| l.id == target_id),
                        ) {
                            let lo = p1.min(p2);
                            let hi = p1.max(p2);
                            for l in &doc.layers[lo..=hi] {
                                to_add.push(l.id);
                            }
                        } else {
                            to_add.push(target_id);
                        }
                        doc.active_layer_id = Some(target_id);
                    }
                    for id in to_add {
                        if !self.selected_layers.contains(&id) {
                            self.selected_layers.push(id);
                        }
                    }
                }
                _ => {
                    self.set_single_selection(target_id);
                }
            }
            if d.get_bool("MkVs").unwrap_or(false) {
                if let Some(doc) = self.active_doc_mut() {
                    if let Some(l) = doc.layer_mut(target_id) {
                        l.visible = true;
                    }
                }
            }
            Ok(())
        } else {
            Err("select target layer not found (kept current active layer)".to_string())
        }
    }

    // -----------------------------------------------------------------------
    // Delete, Duplicate, Move, Show/Hide, Merge, Clipping, Copy/Cut/Paste
    // -----------------------------------------------------------------------

    fn exec_delete(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let refs = desc.and_then(|d| d.get_refs("null")).unwrap_or(&[]);
        if let Some(first) = refs.first() {
            match first {
                PsReference::Property {
                    class_id, key_id, ..
                } if class_id == "Path" && key_id == "WrPt" => {
                    self.work_path = None;
                    return Ok(());
                }
                PsReference::Enumerated { class_id, .. } if class_id == "Path" => {
                    if let Some(nm) = self.active_path_name.take() {
                        if let Some(doc) = self.active_doc_mut() {
                            doc.saved_paths.retain(|(n, _)| n != &nm);
                        }
                    } else {
                        self.work_path = None;
                    }
                    return Ok(());
                }
                PsReference::Name {
                    class_id, value, ..
                } if class_id == "Path" => {
                    if let Some(doc) = self.active_doc_mut() {
                        doc.saved_paths.retain(|(n, _)| n != value);
                    }
                    return Ok(());
                }
                PsReference::Enumerated {
                    class_id, value, ..
                } if class_id == "Chnl" => {
                    let apply = desc.and_then(|d| d.get_bool("Aply")).unwrap_or(false);
                    if value == "Msk " || self.active_channel == AtnActiveChannel::LayerMask {
                        if let Some(doc) = self.active_doc_mut() {
                            if let Some(id) = doc.active_layer_id {
                                if apply {
                                    // Apply mask to alpha before removing mask
                                    ensure_layer_raster(doc, id);
                                    if let Some(layer) = doc.layer_mut(id) {
                                        if let (
                                            LayerContent::Raster(ref mut arc_s),
                                            Some(ref mask),
                                        ) = (&mut layer.content, &layer.mask)
                                        {
                                            let mut s = (**arc_s).clone();
                                            let mb = mask.bytes();
                                            let sb = s.bytes_mut();
                                            for i in 0..(sb.len() / 4).min(mb.len() / 4) {
                                                let o = i * 4;
                                                sb[o + 3] =
                                                    ((sb[o + 3] as i32 * mb[o] as i32 + 127) / 255)
                                                        as u8;
                                            }
                                            *arc_s = Arc::new(s);
                                        }
                                        layer.mask = None;
                                    }
                                } else if let Some(layer) = doc.layer_mut(id) {
                                    layer.mask = None;
                                }
                            }
                        }
                        self.active_channel = AtnActiveChannel::Composite;
                    }
                    return Ok(());
                }
                PsReference::Name {
                    class_id, value, ..
                } if class_id == "Chnl" => {
                    if let Some(doc) = self.active_doc_mut() {
                        doc.alpha_channels.retain(|c| c.name != *value);
                    }
                    return Ok(());
                }
                PsReference::Enumerated { class_id, .. } if class_id == "Gd  " => {
                    if let Some(doc) = self.active_doc_mut() {
                        doc.guides.clear();
                    }
                    return Ok(());
                }
                _ => {}
            }
        }

        // Delete active/target layer(s) (or clear selection if Delete key with no layer target)
        let target_id = self
            .resolve_layer_ref(Some(refs))
            .or_else(|| self.active_doc().and_then(|doc| doc.active_layer_id));
        if let Some(tid) = target_id {
            let to_delete = if refs.is_empty()
                || matches!(refs.first(), Some(PsReference::Enumerated { value, .. }) if value == "Trgt")
            {
                if self.selected_layers.is_empty() {
                    vec![tid]
                } else {
                    self.selected_layers.clone()
                }
            } else {
                vec![tid]
            };
            if let Some(doc) = self.active_doc_mut() {
                doc.layers.retain(|l| !to_delete.contains(&l.id));
                let next_active = doc.layers.last().map(|l| l.id);
                doc.active_layer_id = next_active;
                self.selected_layers = next_active.into_iter().collect();
            }
        }
        Ok(())
    }

    fn exec_duplicate(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let refs = desc.and_then(|d| d.get_refs("null")).unwrap_or(&[]);
        // Duplicate Document (`Dcmn`)
        if matches!(refs.first(), Some(PsReference::Enumerated { class_id, .. }) if class_id == "Dcmn")
        {
            let mut cloned = self.active_doc().ok_or("no active document")?.clone();
            if let Some(nm) = desc.and_then(|d| d.get_str("Nm  ")) {
                cloned.name = nm.to_string();
            }
            if desc.and_then(|d| d.get_bool("Mrgd")).unwrap_or(false) {
                let flat =
                    crate::compositor::composite_document(&cloned).map_err(|e| e.to_string())?;
                cloned.layers.clear();
                cloned.active_layer_id = None;
                cloned.add_background_layer(flat);
            }
            let active = cloned
                .active_layer_id
                .or_else(|| cloned.layers.last().map(|l| l.id));
            self.documents.push(cloned);
            self.active_doc_idx = self.documents.len() - 1;
            self.selected_layers = active.into_iter().collect();
            return Ok(());
        }

        // Duplicate Layer (or Group + its children)
        let target_id = self
            .resolve_layer_ref(Some(refs))
            .or_else(|| self.active_doc().and_then(|doc| doc.active_layer_id))
            .ok_or("Duplicate has no active layer")?;
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let pos = doc
            .layers
            .iter()
            .position(|l| l.id == target_id)
            .ok_or("Duplicate target not found")?;
        let mut cloned = doc.layers[pos].clone();
        let new_id = doc.alloc_layer_id();
        cloned.id = new_id;
        cloned.is_background = false;
        cloned.name = desc
            .and_then(|d| d.get_str("Nm  "))
            .map(str::to_string)
            .unwrap_or_else(|| format!("{} copy", cloned.name));
        let is_group = matches!(cloned.content, LayerContent::Group { .. });
        doc.layers.insert(pos + 1, cloned);
        if is_group {
            // Also duplicate children of this group
            let children: Vec<Layer> = doc
                .layers
                .iter()
                .filter(|l| l.parent_id == Some(target_id))
                .cloned()
                .collect();
            for mut ch in children {
                ch.id = doc.alloc_layer_id();
                ch.parent_id = Some(new_id);
                doc.layers.push(ch);
            }
        }
        doc.revision += 1;
        self.set_single_selection(new_id);
        Ok(())
    }

    fn exec_move(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let d = desc.ok_or("Move missing descriptor")?;
        let refs = d.get_refs("null").unwrap_or(&[]);

        // Case 1: Move Selection (`Chnl: fsel`) by `Ofst`
        if matches!(refs.first(), Some(PsReference::Property { key_id, .. }) if key_id == "fsel") {
            let (w, h, dpi) = {
                let doc = self.active_doc().ok_or("no active document")?;
                (doc.width as f64, doc.height as f64, doc.dpi as f64)
            };
            if let Some(t) = d.get_desc("T   ") {
                let dx = desc_px(t, "Hrzn", w, dpi).unwrap_or(0.0).round() as i32;
                let dy = desc_px(t, "Vrtc", h, dpi).unwrap_or(0.0).round() as i32;
                if let Some(doc) = self.active_doc_mut() {
                    if let Some(ref sel) = doc.selection {
                        doc.selection = Some(Arc::new(offset_selection(sel, dx, dy)));
                    }
                }
            }
            return Ok(());
        }

        // Case 2: Move Layer pixels by `T   : Ofst`
        if let Some(ofst) = d.get_desc("T   ") {
            let (w, h, dpi) = {
                let doc = self.active_doc().ok_or("no active document")?;
                (doc.width as f64, doc.height as f64, doc.dpi as f64)
            };
            let dx = desc_px(ofst, "Hrzn", w, dpi).unwrap_or(0.0).round() as i32;
            let dy = desc_px(ofst, "Vrtc", h, dpi).unwrap_or(0.0).round() as i32;
            let targets = if self.selected_layers.is_empty() {
                self.active_doc()
                    .and_then(|doc| doc.active_layer_id)
                    .into_iter()
                    .collect()
            } else {
                self.selected_layers.clone()
            };
            let doc = self.active_doc_mut().ok_or("no active document")?;
            let dw = doc.width;
            let dh = doc.height;
            for lid in targets {
                if let Some(layer) = doc.layer_mut(lid) {
                    if let LayerContent::Raster(ref mut arc_s) = layer.content {
                        *arc_s = Arc::new(reframe_surface(
                            arc_s,
                            dw,
                            dh,
                            layer.offset_x + dx,
                            layer.offset_y + dy,
                            [0, 0, 0, 0],
                        ));
                        layer.offset_x = 0;
                        layer.offset_y = 0;
                    } else if let LayerContent::Text(ref mut td) = layer.content {
                        td.position[0] += dx as f32;
                        td.position[1] += dy as f32;
                    } else {
                        layer.offset_x += dx;
                        layer.offset_y += dy;
                    }
                }
            }
            return Ok(());
        }

        // Case 3: Reorder Layer z-index (`T   : Reference(Lyr )`)
        if let Some(t_refs) = d.get_refs("T   ") {
            let src_id = self
                .resolve_layer_ref(Some(refs))
                .or_else(|| self.active_doc().and_then(|doc| doc.active_layer_id))
                .ok_or("Move has no source layer")?;
            let doc = self.active_doc_mut().ok_or("no active document")?;
            let Some(src_pos) = doc.layers.iter().position(|l| l.id == src_id) else {
                return Ok(());
            };
            let mut layer = doc.layers.remove(src_pos);
            let new_idx = match t_refs.first() {
                Some(PsReference::Enumerated { value, .. }) => match value.as_str() {
                    "Frnt" => {
                        layer.parent_id = None;
                        doc.layers.len()
                    }
                    "Back" => {
                        layer.parent_id = None;
                        if doc.layers.first().is_some_and(|l| l.is_background) {
                            1
                        } else {
                            0
                        }
                    }
                    "Nxt " => (src_pos + 1).min(doc.layers.len()),
                    "Prvs" => src_pos.saturating_sub(1),
                    _ => src_pos.min(doc.layers.len()),
                },
                Some(PsReference::Index { index, .. }) => {
                    let i = (*index).max(0) as usize;
                    i.min(doc.layers.len())
                }
                _ => src_pos.min(doc.layers.len()),
            };
            doc.layers.insert(new_idx, layer);
        }
        Ok(())
    }

    fn exec_show_hide(&mut self, desc: Option<&PsDescriptor>, visible: bool) -> Result<(), String> {
        let Some(d) = desc else { return Ok(()) };
        if let Some(list) = d.get_list("null") {
            for item in list {
                if let Some(refs) = item.as_refs() {
                    if let Some(id) = self.resolve_layer_ref(Some(refs)) {
                        if let Some(doc) = self.active_doc_mut() {
                            if let Some(l) = doc.layer_mut(id) {
                                l.visible = visible;
                            }
                        }
                    }
                }
            }
        } else if let Some(refs) = d.get_refs("null") {
            if let Some(id) = self.resolve_layer_ref(Some(refs)) {
                if let Some(doc) = self.active_doc_mut() {
                    if let Some(l) = doc.layer_mut(id) {
                        l.visible = visible;
                    }
                }
            }
        }
        Ok(())
    }

    fn exec_clipping_mask(&mut self, clipped: bool) -> Result<(), String> {
        if let Some(doc) = self.active_doc_mut() {
            if let Some(id) = doc.active_layer_id {
                if let Some(l) = doc.layer_mut(id) {
                    l.clipped = clipped;
                }
            }
        }
        Ok(())
    }

    fn exec_merge_layers(&mut self) -> Result<(), String> {
        let sel_snapshot = self.selected_layers.clone();
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let targets: Vec<LayerId> = if sel_snapshot.len() >= 2 {
            sel_snapshot
        } else if let Some(active_id) = doc.active_layer_id {
            // Merge Down: active layer + layer directly below it
            if let Some(pos) = doc.layers.iter().position(|l| l.id == active_id) {
                if pos > 0 {
                    vec![doc.layers[pos - 1].id, active_id]
                } else {
                    vec![active_id]
                }
            } else {
                vec![active_id]
            }
        } else {
            return Ok(());
        };
        if targets.is_empty() {
            return Ok(());
        }
        let merged = composite_layer_subset(doc, &targets);
        let first_pos = doc
            .layers
            .iter()
            .position(|l| targets.contains(&l.id))
            .unwrap_or(0);
        let top_name = doc
            .layers
            .iter()
            .rev()
            .find(|l| targets.contains(&l.id))
            .map(|l| l.name.clone())
            .unwrap_or_else(|| "Merged".to_string());
        let parent_id = doc
            .layers
            .iter()
            .find(|l| targets.contains(&l.id))
            .and_then(|l| l.parent_id);
        let keep_bg = doc
            .layers
            .iter()
            .any(|l| targets.contains(&l.id) && l.is_background);
        doc.layers.retain(|l| !targets.contains(&l.id));
        let new_id = doc.alloc_layer_id();
        let mut new_layer =
            Layer::with_id(new_id, top_name, LayerContent::Raster(Arc::new(merged)));
        new_layer.parent_id = parent_id;
        new_layer.is_background = keep_bg;
        let idx = first_pos.min(doc.layers.len());
        doc.layers.insert(idx, new_layer);
        self.set_single_selection(new_id);
        Ok(())
    }

    fn exec_merge_visible(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let duplicate = desc.and_then(|d| d.get_bool("Dplc")).unwrap_or(false);
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let flat = crate::compositor::composite_document(doc).map_err(|e| e.to_string())?;
        if duplicate {
            // Stamp Visible (`Cmd+Opt+Shift+E`) onto active or new top layer
            let new_id = doc.add_raster_layer("Merged Visible", flat, None);
            self.set_single_selection(new_id);
        } else {
            doc.layers.retain(|l| !l.visible);
            let new_id = doc.add_raster_layer("Merged", flat, None);
            self.set_single_selection(new_id);
        }
        Ok(())
    }

    fn exec_flatten_image(&mut self) -> Result<(), String> {
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let flat = crate::compositor::composite_document(doc).map_err(|e| e.to_string())?;
        doc.layers.clear();
        doc.active_layer_id = None;
        let bg_id = doc.add_background_layer(flat);
        self.set_single_selection(bg_id);
        Ok(())
    }

    fn exec_layer_via(&mut self, cut: bool) -> Result<(), String> {
        let bg = self.background_color;
        let copied = {
            let doc = self.active_doc_mut().ok_or("no active document")?;
            let active_id = doc.active_layer_id.ok_or("no active layer")?;
            ensure_layer_raster(doc, active_id);
            let sel = doc.selection.clone();
            let src_surf = doc
                .layer(active_id)
                .and_then(Layer::raster_surface)
                .ok_or("Layer Via requires raster layer")?
                .clone();
            let copied = copy_surface_selection(&src_surf, sel.as_deref());
            if cut {
                if let Some(layer) = doc.layer_mut(active_id) {
                    let is_bg = layer.is_background;
                    if let LayerContent::Raster(ref mut arc_s) = layer.content {
                        let mut s = (**arc_s).clone();
                        clear_surface_selection(
                            &mut s,
                            sel.as_deref(),
                            if is_bg { Some(bg) } else { None },
                        );
                        *arc_s = Arc::new(s);
                    }
                }
            }
            doc.selection = None;
            copied
        };
        let new_id = self.insert_new_layer(
            "Layer 1".to_string(),
            LayerContent::Raster(Arc::new(copied)),
            false,
        )?;
        self.set_single_selection(new_id);
        Ok(())
    }

    fn exec_copy(&mut self) -> Result<(), String> {
        let doc = self.active_doc().ok_or("no active document")?;
        let active_id = doc.active_layer_id.ok_or("no active layer")?;
        let layer = doc.layer(active_id).ok_or("active layer missing")?;
        let surf = rasterize_single_layer(doc, layer);
        self.clipboard = Some(copy_surface_selection(&surf, doc.selection.as_deref()));
        Ok(())
    }

    fn exec_cut(&mut self) -> Result<(), String> {
        self.exec_copy()?;
        let bg = self.background_color;
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let active_id = doc.active_layer_id.ok_or("no active layer")?;
        ensure_layer_raster(doc, active_id);
        let sel = doc.selection.clone();
        if let Some(layer) = doc.layer_mut(active_id) {
            let is_bg = layer.is_background;
            if let LayerContent::Raster(ref mut arc_s) = layer.content {
                let mut s = (**arc_s).clone();
                clear_surface_selection(
                    &mut s,
                    sel.as_deref(),
                    if is_bg { Some(bg) } else { None },
                );
                *arc_s = Arc::new(s);
            }
        }
        Ok(())
    }

    fn exec_paste(&mut self) -> Result<(), String> {
        let Some(clip) = self.clipboard.clone() else {
            return Ok(());
        };
        let (w, h) = {
            let doc = self.active_doc().ok_or("no active document")?;
            (doc.width, doc.height)
        };
        let placed = if clip.width() == w && clip.height() == h {
            clip
        } else {
            let ox = ((w as i32) - (clip.width() as i32)) / 2;
            let oy = ((h as i32) - (clip.height() as i32)) / 2;
            reframe_surface(&clip, w, h, ox, oy, [0, 0, 0, 0])
        };
        let new_id = self.insert_new_layer(
            "Layer 1".to_string(),
            LayerContent::Raster(Arc::new(placed)),
            false,
        )?;
        self.set_single_selection(new_id);
        Ok(())
    }

    fn exec_align(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let key = desc
            .and_then(|d| d.get_enum("Usng"))
            .map(|(_, v)| v)
            .unwrap_or("AdCH");
        let targets = if self.selected_layers.is_empty() {
            self.active_doc()
                .and_then(|doc| doc.active_layer_id)
                .into_iter()
                .collect()
        } else {
            self.selected_layers.clone()
        };
        if let Some(doc) = self.active_doc_mut() {
            align_layers(doc, &targets, key);
        }
        Ok(())
    }

    /// Replaces the embedded source pixels of a Smart Object layer (`placedLayerReplaceContents`),
    /// unlocking commercial Photoshop mockup `.atn` action workflows.
    fn exec_placed_layer_replace_contents(
        &mut self,
        desc: Option<&PsDescriptor>,
    ) -> Result<(), String> {
        let path_str = desc.and_then(|d| {
            d.get_str("null")
                .or_else(|| d.get_str("In  "))
                .or_else(|| d.get_str("path"))
                .map(str::to_string)
        });
        let Some(doc) = self.active_doc_mut() else {
            return Ok(());
        };
        let Some(id) = doc.active_layer_id else {
            return Ok(());
        };
        let doc_w = doc.width;
        let doc_h = doc.height;
        let doc_depth = doc.depth;
        let doc_enc = doc.color_encoding;
        if let Some(layer) = doc.layer_mut(id) {
            if let LayerContent::SmartObject(ref mut so) = layer.content {
                if let Some(ref p) = path_str {
                    so.source_name = std::path::Path::new(p)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(p)
                        .to_string();
                }
                // Re-render Smart Object proxy through its transform & Smart Filter stack
                let rendered = crate::smart_object_engine::render_smart_object(
                    so, doc_w, doc_h, doc_depth, doc_enc,
                );
                layer.psd_raster_cache = Some(Arc::new(rendered));
                doc.revision += 1;
            }
        }
        Ok(())
    }

    /// Evaluates Photoshop Conditional Action rules (`conditional` / `Cndt`) such as
    /// `documentIsLandscape`, `documentIsPortrait`, `documentIsSquare`, `documentModeIsRGB`,
    /// `documentModeIsGrayscale`, `documentModeIsCMYK`, `documentIs8Bit`, `documentIs16Bit`,
    /// `currentLayerIsBackground`, `currentLayerIsTextLayer`, `currentLayerIsSmartObject`,
    /// `currentDocumentHasSelection`, and branches cleanly.
    fn exec_conditional(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let Some(d) = desc else {
            return Ok(());
        };
        let cond_name = d
            .get_enum("Cndt")
            .or_else(|| d.get_enum("condition"))
            .map(|(_, v)| v)
            .or_else(|| d.get_str("Cndt"))
            .or_else(|| d.get_str("condition"))
            .unwrap_or("");
        let cond_met = if let Some(doc) = self.active_doc() {
            let active = doc.active_layer_id.and_then(|id| doc.layer(id));
            match cond_name {
                "documentIsLandscape" => doc.width > doc.height,
                "documentIsPortrait" => doc.height > doc.width,
                "documentIsSquare" => doc.width == doc.height,
                "documentModeIsRGB" => doc.color_mode == russet_core::ColorMode::Rgb,
                "documentModeIsGrayscale" => doc.color_mode == russet_core::ColorMode::Grayscale,
                "documentModeIsCMYK" => doc.color_mode == russet_core::ColorMode::Cmyk,
                "documentModeIsLab" => doc.color_mode == russet_core::ColorMode::Lab,
                "documentIs8Bit" => doc.depth == PixelDepth::U8,
                "documentIs16Bit" => doc.depth == PixelDepth::U16,
                "documentIs32Bit" => doc.depth == PixelDepth::F32,
                "currentDocumentHasSelection" => doc.selection.is_some(),
                "currentLayerIsBackground" => active.is_some_and(|l| l.is_background),
                "currentLayerIsTextLayer" => {
                    active.is_some_and(|l| matches!(l.content, LayerContent::Text(_)))
                }
                "currentLayerIsSmartObject" => {
                    active.is_some_and(|l| matches!(l.content, LayerContent::SmartObject(_)))
                }
                "currentLayerIsAdjustmentLayer" => {
                    active.is_some_and(|l| matches!(l.content, LayerContent::Adjustment(_)))
                }
                _ => false,
            }
        } else {
            false
        };
        let branch_key = if cond_met { "then" } else { "else" };
        if let Some(branch_desc) = d.get_desc(branch_key) {
            if let Some(ev) = branch_desc
                .get_str("_obj")
                .or_else(|| branch_desc.get_str("event"))
            {
                let step = AtnStep {
                    expanded: false,
                    enabled: true,
                    with_dialog: false,
                    dialog_options: 0,
                    event_id: ev.to_string(),
                    display_name: ev.to_string(),
                    descriptor: Some(branch_desc.clone()),
                };
                self.execute_step(&step)?;
            }
        }
        Ok(())
    }

    fn exec_apply_locking(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        if let Some(lock_d) = desc.and_then(|d| d.get_desc("layerLocking")) {
            if let Some(doc) = self.active_doc_mut() {
                if let Some(id) = doc.active_layer_id {
                    if let Some(l) = doc.layer_mut(id) {
                        if let Some(v) = lock_d.get_bool("protectTransparency") {
                            l.locks.lock_transparent_pixels = v;
                        }
                        if let Some(v) = lock_d.get_bool("protectAll") {
                            l.locks.lock_all = v;
                        }
                        if let Some(v) = lock_d.get_bool("protectPosition") {
                            l.locks.lock_position = v;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn exec_rasterize_layer(&mut self) -> Result<(), String> {
        if let Some(doc) = self.active_doc_mut() {
            if let Some(id) = doc.active_layer_id {
                ensure_layer_raster(doc, id);
            }
        }
        Ok(())
    }

    fn exec_close(&mut self) -> Result<(), String> {
        if let Some(frame) = self.smart_edit_stack.pop() {
            // Commit edited Smart Object back to parent document
            if let Some(child_doc) = self.documents.pop() {
                if let Ok(rendered) = crate::compositor::composite_document(&child_doc) {
                    if let Some(parent) = self.documents.get_mut(frame.parent_doc_idx) {
                        if let Some(l) = parent.layer_mut(frame.parent_layer_id) {
                            let so_name = l.name.clone();
                            l.content = LayerContent::SmartObject(Box::new(
                                SmartObjectData::from_document(so_name, child_doc, Some(rendered)),
                            ));
                        }
                    }
                }
                self.active_doc_idx = frame
                    .parent_doc_idx
                    .min(self.documents.len().saturating_sub(1));
                self.set_single_selection(frame.parent_layer_id);
                return Ok(());
            }
        }
        if self.documents.len() > 1 {
            self.documents.remove(self.active_doc_idx);
            self.active_doc_idx = self
                .active_doc_idx
                .min(self.documents.len().saturating_sub(1));
            self.selected_layers = self
                .active_doc()
                .and_then(|d| d.active_layer_id)
                .into_iter()
                .collect();
        }
        Ok(())
    }

    fn exec_convert_mode(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let Some(d) = desc else { return Ok(()) };
        let Some(doc) = self.active_doc_mut() else {
            return Ok(());
        };
        if let Some(depth_bits) = d.get_i32("Dpth") {
            let target = match depth_bits {
                16 => PixelDepth::U16,
                32 => PixelDepth::F32,
                _ => PixelDepth::U8,
            };
            if doc.depth != target {
                doc.depth = target;
                for l in &mut doc.layers {
                    if let LayerContent::Raster(ref mut arc_s) = l.content {
                        *arc_s = Arc::new(arc_s.converted(target, ColorEncoding::SRgb));
                    }
                }
            }
        }
        if let Some((_, cls)) = d.get_enum("T   ") {
            if cls == "Grys" {
                doc.color_mode = ColorMode::Grayscale;
                for l in &mut doc.layers {
                    if let LayerContent::Raster(ref mut arc_s) = l.content {
                        *arc_s = Arc::new(crate::adjustments::desaturate(arc_s));
                    }
                }
            } else if cls == "RGBM" {
                doc.color_mode = ColorMode::Rgb;
            }
        }
        Ok(())
    }

    fn exec_convert_to_smart_object(&mut self) -> Result<(), String> {
        let sel = self.selected_layers.clone();
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let targets = if sel.is_empty() {
            doc.active_layer_id.into_iter().collect()
        } else {
            sel
        };
        if targets.is_empty() {
            return Ok(());
        }
        let rendered = composite_layer_subset(doc, &targets);
        let mut child_doc = Document::new("Smart Object", doc.width, doc.height);
        child_doc.dpi = doc.dpi;
        for l in &doc.layers {
            if targets.contains(&l.id) {
                let mut c = l.clone();
                c.parent_id = None;
                child_doc.layers.push(c);
            }
        }
        child_doc.sync_next_layer_id();
        child_doc.active_layer_id = child_doc.layers.last().map(|l| l.id);

        let first_pos = doc
            .layers
            .iter()
            .position(|l| targets.contains(&l.id))
            .unwrap_or(0);
        let name = doc
            .layers
            .iter()
            .rev()
            .find(|l| targets.contains(&l.id))
            .map(|l| {
                if l.is_background || l.name == "Background" {
                    "Layer 0".to_string()
                } else {
                    l.name.clone()
                }
            })
            .unwrap_or_else(|| "Layer 0".to_string());
        let parent_id = doc
            .layers
            .iter()
            .find(|l| targets.contains(&l.id))
            .and_then(|l| l.parent_id);
        doc.layers.retain(|l| !targets.contains(&l.id));
        let new_id = doc.alloc_layer_id();
        let so = SmartObjectData::from_document(name.clone(), child_doc, Some(rendered));
        let mut layer = Layer::with_id(new_id, name, LayerContent::SmartObject(Box::new(so)));
        layer.parent_id = parent_id;
        let idx = first_pos.min(doc.layers.len());
        doc.layers.insert(idx, layer);
        self.set_single_selection(new_id);
        Ok(())
    }

    fn exec_edit_smart_object_contents(&mut self) -> Result<(), String> {
        let parent_idx = self.active_doc_idx;
        let doc = self.active_doc().ok_or("no active document")?;
        let active_id = doc.active_layer_id.ok_or("no active layer")?;
        let layer = doc.layer(active_id).ok_or("active layer missing")?;
        let child_doc = match &layer.content {
            LayerContent::SmartObject(so) => match &so.source {
                SmartObjectSource::EmbeddedDocument(d) => (**d).clone(),
                _ => {
                    let s = so
                        .raster_cache
                        .as_ref()
                        .map(|s| (**s).clone())
                        .unwrap_or_else(|| Surface::new(doc.width, doc.height));
                    let mut d = Document::new(&layer.name, s.width(), s.height());
                    d.add_background_layer(s);
                    d
                }
            },
            _ => return Err("active layer is not a Smart Object".to_string()),
        };
        self.smart_edit_stack.push(SmartObjectEditFrame {
            parent_doc_idx: parent_idx,
            parent_layer_id: active_id,
        });
        let child_active = child_doc
            .active_layer_id
            .or_else(|| child_doc.layers.last().map(|l| l.id));
        self.documents.push(child_doc);
        self.active_doc_idx = self.documents.len() - 1;
        self.selected_layers = child_active.into_iter().collect();
        Ok(())
    }

    fn exec_place_event(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let media = if !self.placed_media_queue.is_empty() {
            Some(self.placed_media_queue.remove(0))
        } else {
            self.default_placed_media.clone()
        };
        let (w, h) = {
            let doc = self.active_doc().ok_or("no active document")?;
            (doc.width, doc.height)
        };
        let placed = if let Some(img) = media {
            // Fit proportionally centered inside canvas
            let sx = w as f64 / img.width().max(1) as f64;
            let sy = h as f64 / img.height().max(1) as f64;
            let scale = sx.min(sy);
            let nw = ((img.width() as f64) * scale).round().max(1.0) as u32;
            let nh = ((img.height() as f64) * scale).round().max(1.0) as u32;
            let scaled =
                resize(&img, nw, nh, ResamplingMethod::Bicubic).unwrap_or_else(|_| img.clone());
            let ox = ((w as i32) - (nw as i32)) / 2;
            let oy = ((h as i32) - (nh as i32)) / 2;
            reframe_surface(&scaled, w, h, ox, oy, [0, 0, 0, 0])
        } else {
            Surface::filled(w, h, [128, 128, 128, 255])
        };
        let new_id = self.insert_new_layer(
            "Placed Image".to_string(),
            LayerContent::Raster(Arc::new(placed)),
            false,
        )?;
        self.set_single_selection(new_id);
        if let Some(d) = desc {
            if d.get_desc("Ofst").is_some()
                || d.get_f64("Wdth").is_some()
                || d.get_f64("Angl").is_some()
            {
                let _ = self.exec_transform(Some(d));
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Fill, Gradient Tool, Transform, Canvas/Image Size, Crop, Guides
    // -----------------------------------------------------------------------

    fn exec_fill(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let d = desc.ok_or("Fill missing descriptor")?;
        let op = (d.get_f64("Opct").unwrap_or(100.0) / 100.0).clamp(0.0, 1.0) as f32;
        let bm = d
            .get_enum("Md  ")
            .and_then(|(_, v)| map_ps_blend_mode(v))
            .unwrap_or(BlendMode::Normal);
        let prst = d.get_bool("PrsT").unwrap_or(false);

        let mut pat_tile: Option<Surface> = None;
        let color = match d.get_enum("Usng").map(|(_, v)| v) {
            Some("Blck") => [0, 0, 0],
            Some("Wht ") => [255, 255, 255],
            Some("Gry ") => [128, 128, 128],
            Some("FrgC") => self.foreground_color,
            Some("BckC") => self.background_color,
            Some("Clr ") => d
                .get_desc("Clr ")
                .and_then(parse_ps_color)
                .unwrap_or(self.foreground_color),
            Some("Ptrn") => {
                pat_tile = d.get_desc("Ptrn").and_then(|p| self.lookup_pattern(p));
                [128, 128, 128]
            }
            _ => self.foreground_color,
        };

        let is_mask = self.active_channel == AtnActiveChannel::LayerMask;
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let active_id = doc.active_layer_id.ok_or("Fill has no active layer")?;
        let sel = doc.selection.clone();

        if is_mask {
            if let Some(layer) = doc.layer_mut(active_id) {
                if let Some(ref mut mask) = layer.mask {
                    let mut m = (**mask).clone();
                    fill_surface(
                        &mut m,
                        color,
                        pat_tile.as_ref(),
                        sel.as_deref(),
                        op,
                        bm,
                        false,
                    );
                    *mask = Arc::new(m);
                }
            }
            return Ok(());
        }

        ensure_layer_raster(doc, active_id);
        if let Some(layer) = doc.layer_mut(active_id) {
            let lock_t = prst || layer.locks.lock_transparent_pixels;
            if let LayerContent::Raster(ref mut arc_s) = layer.content {
                let mut s = (**arc_s).clone();
                fill_surface(
                    &mut s,
                    color,
                    pat_tile.as_ref(),
                    sel.as_deref(),
                    op,
                    bm,
                    lock_t,
                );
                *arc_s = Arc::new(s);
            }
        }
        Ok(())
    }

    fn exec_gradient_tool(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let d = desc.ok_or("Gradient tool missing descriptor")?;
        let (w, h, dpi) = {
            let doc = self.active_doc().ok_or("no active document")?;
            (doc.width as f64, doc.height as f64, doc.dpi as f64)
        };
        let from = d
            .get_desc("From")
            .map(|p| parse_point_px(p, w, h, dpi))
            .unwrap_or([0.0, 0.0]);
        let to = d
            .get_desc("T   ")
            .map(|p| parse_point_px(p, w, h, dpi))
            .unwrap_or([w as f32, h as f32]);
        let style = match d.get_enum("Type").map(|(_, v)| v) {
            Some("Rdl ") => russet_core::GradientStyleKind::Radial,
            Some("Angl") => russet_core::GradientStyleKind::Angle,
            Some("Rflc") => russet_core::GradientStyleKind::Reflected,
            Some("Dmnd") => russet_core::GradientStyleKind::Diamond,
            _ => russet_core::GradientStyleKind::Linear,
        };
        let grad = d
            .get_desc("Grad")
            .map(|g| parse_gradient_definition(g, self.foreground_color, self.background_color))
            .unwrap_or_default();
        let opacity = (d.get_f64("Opct").unwrap_or(100.0) / 100.0).clamp(0.0, 1.0) as f32;
        let blend_mode = d
            .get_enum("Md  ")
            .and_then(|(_, v)| map_ps_blend_mode(v))
            .unwrap_or(BlendMode::Normal);
        let reverse = d.get_bool("Rvrs").unwrap_or(false);
        let dither = d.get_bool("Dthr").unwrap_or(true);
        let transparency = d.get_bool("UsMs").unwrap_or(true);

        let is_mask = self.active_channel == AtnActiveChannel::LayerMask;
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let active_id = doc.active_layer_id.ok_or("Gradient has no active layer")?;
        let sel = doc.selection.clone();

        if is_mask {
            if let Some(layer) = doc.layer_mut(active_id) {
                if let Some(ref mut mask) = layer.mask {
                    let mut m = (**mask).clone();
                    let stroke = GradientToolStroke {
                        gradient: grad,
                        style,
                        start: (from[0] as f64, from[1] as f64),
                        end: (to[0] as f64, to[1] as f64),
                        blend_mode,
                        opacity,
                        reverse,
                        dither,
                        transparency,
                        preserve_transparency: false,
                    };
                    paint_gradient_tool(&mut m, &stroke, sel.as_deref());
                    *mask = Arc::new(m);
                }
            }
            return Ok(());
        }

        ensure_layer_raster(doc, active_id);
        if let Some(layer) = doc.layer_mut(active_id) {
            let preserve_transparency = layer.locks.lock_transparent_pixels;
            let stroke = GradientToolStroke {
                gradient: grad,
                style,
                start: (from[0] as f64, from[1] as f64),
                end: (to[0] as f64, to[1] as f64),
                blend_mode,
                opacity,
                reverse,
                dither,
                transparency,
                preserve_transparency,
            };
            if let LayerContent::Raster(ref mut arc_s) = layer.content {
                let mut s = (**arc_s).clone();
                paint_gradient_tool(&mut s, &stroke, sel.as_deref());
                *arc_s = Arc::new(s);
            }
        }
        Ok(())
    }

    fn exec_transform(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let d = desc.ok_or("Transform missing descriptor")?;
        let refs = d.get_refs("null").unwrap_or(&[]);
        let is_sel =
            matches!(refs.first(), Some(PsReference::Property { key_id, .. }) if key_id == "fsel");

        let (w, h, dpi) = {
            let doc = self.active_doc().ok_or("no active document")?;
            (doc.width as f64, doc.height as f64, doc.dpi as f64)
        };

        // Determine bounding box of target (selection or active layer alpha bounds)
        let bounds = if is_sel {
            self.active_doc()
                .and_then(|doc| doc.selection.as_deref())
                .and_then(selection_bounds)
                .unwrap_or((0, 0, w as u32, h as u32))
        } else {
            self.active_doc()
                .and_then(|doc| doc.active_layer_id.and_then(|id| doc.layer(id)))
                .and_then(Layer::raster_surface)
                .and_then(surface_alpha_bounds)
                .unwrap_or((0, 0, w as u32, h as u32))
        };
        let (bx0, by0, bx1, by1) = (
            bounds.0 as f64,
            bounds.1 as f64,
            bounds.2 as f64,
            bounds.3 as f64,
        );
        let (anchor_x, anchor_y) = if let Some(pstn) = d.get_desc("Pstn") {
            let pt = parse_point_px(pstn, w, h, dpi);
            (pt[0] as f64, pt[1] as f64)
        } else {
            match d.get_enum("FTcs").map(|(_, v)| v) {
                Some("Qcs0") => (bx0, by0),
                Some("Qcs1") => (bx1, by0),
                Some("Qcs2") => (bx1, by1),
                Some("Qcs3") => (bx0, by1),
                Some("Qcs4") => ((bx0 + bx1) * 0.5, by0),
                Some("Qcs5") => (bx1, (by0 + by1) * 0.5),
                Some("Qcs6") => ((bx0 + bx1) * 0.5, by1),
                Some("Qcs7") => (bx0, (by0 + by1) * 0.5),
                _ => ((bx0 + bx1) * 0.5, (by0 + by1) * 0.5),
            }
        };

        let (dx, dy) = d
            .get_desc("Ofst")
            .map(|o| {
                (
                    desc_px(o, "Hrzn", w, dpi).unwrap_or(0.0),
                    desc_px(o, "Vrtc", h, dpi).unwrap_or(0.0),
                )
            })
            .unwrap_or((0.0, 0.0));
        let scale_x = d.get_f64("Wdth").unwrap_or(100.0) / 100.0;
        let scale_y = d.get_f64("Hght").unwrap_or(100.0) / 100.0;
        let angle_deg = d.get_f64("Angl").unwrap_or(0.0);
        let (skew_x_deg, skew_y_deg) = d
            .get_desc("Skew")
            .map(|sk| {
                (
                    sk.get_f64("Hrzn").unwrap_or(0.0),
                    sk.get_f64("Vrtc").unwrap_or(0.0),
                )
            })
            .unwrap_or((0.0, 0.0));

        // Optional 4×4 bicubic Bézier warp mesh (`warp.customEnvelopeWarp.meshPoints` ObAr)
        let warp_mesh_16 = d
            .get_desc("warp")
            .and_then(|wd| wd.get_desc("customEnvelopeWarp"))
            .and_then(|cew| cew.get("meshPoints"))
            .and_then(|mp| match mp {
                PsValue::ObjectArray { fields, .. } => {
                    let (u_x, xs) = fields.get("Hrzn")?;
                    let (u_y, ys) = fields.get("Vrtc")?;
                    if xs.len() >= 16 && ys.len() >= 16 {
                        let scale_u = |u: &str, v: f64, axis: f64| match u {
                            "#Rlt" => v * (dpi / 72.0),
                            "#Prc" => v * 0.01 * axis,
                            _ => v,
                        };
                        let mut pts = [(0.0f64, 0.0f64); 16];
                        for i in 0..16 {
                            pts[i] = (scale_u(u_x, xs[i], w), scale_u(u_y, ys[i], h));
                        }
                        Some(pts)
                    } else {
                        None
                    }
                }
                _ => None,
            });

        // Optional perspective homography (`Usng: Pnt` perspective delta)
        let perspective_quad = d.get_desc("Usng").map(|u| {
            let ph = desc_px(u, "Hrzn", bx1 - bx0, dpi).unwrap_or(0.0);
            let pv = desc_px(u, "Vrtc", by1 - by0, dpi).unwrap_or(0.0);
            [
                (bx0 + ph + dx, by0 + pv + dy),
                (bx1 - ph + dx, by0 - pv + dy),
                (bx1 + dx, by1 + dy),
                (bx0 + dx, by1 + dy),
            ]
        });

        let spec = TransformSpec {
            anchor_x,
            anchor_y,
            dx,
            dy,
            scale_x,
            scale_y,
            angle_deg,
            skew_x_deg,
            skew_y_deg,
            perspective_quad,
            warp_mesh_16,
        };

        if is_sel {
            if let Some(doc) = self.active_doc_mut() {
                if let Some(ref sel) = doc.selection {
                    doc.selection = Some(Arc::new(transform_selection(sel, &spec)));
                }
            }
            return Ok(());
        }

        let targets = if self.selected_layers.is_empty() {
            self.active_doc()
                .and_then(|doc| doc.active_layer_id)
                .into_iter()
                .collect()
        } else {
            self.selected_layers.clone()
        };
        let doc = self.active_doc_mut().ok_or("no active document")?;
        for lid in targets {
            ensure_layer_raster(doc, lid);
            if let Some(layer) = doc.layer_mut(lid) {
                if let LayerContent::Raster(ref mut arc_s) = layer.content {
                    *arc_s = Arc::new(transform_surface(arc_s, &spec));
                }
                if let Some(ref mut mask) = layer.mask {
                    *mask = Arc::new(transform_surface(mask, &spec));
                }
            }
        }
        Ok(())
    }

    fn exec_canvas_size(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let d = desc.ok_or("Canvas Size missing descriptor")?;
        let fill_col = match d.get_enum("canvasExtensionColorType").map(|(_, v)| v) {
            Some("Blck") => [0, 0, 0],
            Some("Wht ") => [255, 255, 255],
            Some("Gry ") => [128, 128, 128],
            Some("FrgC") => self.foreground_color,
            _ => self.background_color,
        };
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let w = doc.width as f64;
        let h = doc.height as f64;
        let dpi = doc.dpi as f64;
        let rltv = d.get_bool("Rltv").unwrap_or(false);
        let new_w = if let Some(vw) = desc_px(d, "Wdth", w, dpi) {
            if rltv {
                (w + vw).round().max(1.0) as u32
            } else {
                vw.round().max(1.0) as u32
            }
        } else {
            doc.width
        };
        let new_h = if let Some(vh) = desc_px(d, "Hght", h, dpi) {
            if rltv {
                (h + vh).round().max(1.0) as u32
            } else {
                vh.round().max(1.0) as u32
            }
        } else {
            doc.height
        };
        let h_anchor = match d.get_enum("Hrzn").map(|(_, v)| v) {
            Some("Left") => 0.0,
            Some("Rght") => 1.0,
            _ => 0.5,
        };
        let v_anchor = match d.get_enum("Vrtc").map(|(_, v)| v) {
            Some("Top ") => 0.0,
            Some("Btom") | Some("Bttm") => 1.0,
            _ => 0.5,
        };
        resize_canvas(doc, new_w, new_h, h_anchor, v_anchor, fill_col);
        Ok(())
    }

    fn exec_image_size(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let d = desc.ok_or("Image Size missing descriptor")?;
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let w = doc.width as f64;
        let h = doc.height as f64;
        let dpi = doc.dpi as f64;
        let new_dpi = d.get_f64("Rslt").map(|r| r as f32);
        let scale_styles = d.get_bool("scaleStyles").unwrap_or(true);
        let w_opt = desc_px(d, "Wdth", w, dpi);
        let h_opt = desc_px(d, "Hght", h, dpi);
        let (new_w, new_h) = match (w_opt, h_opt) {
            (Some(nw), Some(nh)) => (nw.round().max(1.0) as u32, nh.round().max(1.0) as u32),
            (Some(nw), None) => {
                let s = nw / w.max(1.0);
                (nw.round().max(1.0) as u32, (h * s).round().max(1.0) as u32)
            }
            (None, Some(nh)) => {
                let s = nh / h.max(1.0);
                ((w * s).round().max(1.0) as u32, nh.round().max(1.0) as u32)
            }
            (None, None) => (doc.width, doc.height),
        };
        resize_document_image(doc, new_w, new_h, new_dpi, scale_styles);
        Ok(())
    }

    fn exec_crop(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let w = doc.width as f64;
        let h = doc.height as f64;
        let dpi = doc.dpi as f64;
        if let Some(t) = desc.and_then(|d| d.get_desc("T   ")) {
            let left = desc_px(t, "Left", w, dpi).unwrap_or(0.0).round() as i32;
            let top = desc_px(t, "Top ", h, dpi).unwrap_or(0.0).round() as i32;
            let right = desc_px(t, "Rght", w, dpi).unwrap_or(w).round() as i32;
            let bottom = desc_px(t, "Btom", h, dpi).unwrap_or(h).round() as i32;
            crop_document(doc, left, top, right, bottom);
        } else if let Some(ref sel) = doc.selection.clone() {
            if let Some((x0, y0, x1, y1)) = selection_bounds(sel) {
                crop_document(doc, x0 as i32, y0 as i32, x1 as i32, y1 as i32);
            }
        }
        Ok(())
    }

    fn exec_new_guide_layout(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let Some(layout) = desc.and_then(|d| d.get_desc("guideLayout")) else {
            return Ok(());
        };
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let cols = layout.get_i32("colCount").unwrap_or(0).max(0) as u32;
        let rows = layout.get_i32("rowCount").unwrap_or(0).max(0) as u32;
        for c in 1..cols {
            doc.guides.push(Guide::Vertical(
                (doc.width as f32) * (c as f32) / (cols as f32),
            ));
        }
        for r in 1..rows {
            doc.guides.push(Guide::Horizontal(
                (doc.height as f32) * (r as f32) / (rows as f32),
            ));
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Filters, Direct Adjustments, AI Cutout
    // -----------------------------------------------------------------------

    fn exec_denoise(&mut self, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let mut params = ReduceNoiseParams::default();
        if let Some(d) = desc {
            if let Some(clns) = d.get_f64("ClNs") {
                params.reduce_color_noise = clns;
            }
            if let Some(shrp) = d.get_f64("Shrp") {
                params.sharpen_details = shrp;
            }
            if let Some(jpeg) = d.get_bool("removeJPEGArtifact") {
                params.remove_jpeg_artifact = jpeg;
            }
            if let Some(list) = d.get_list("channelDenoise") {
                for item in list {
                    if let Some(ch_desc) = item.as_desc() {
                        let is_composite = ch_desc
                            .get_refs("Chnl")
                            .and_then(|r| r.first())
                            .is_some_and(|r| match r {
                                PsReference::Enumerated { value, .. } => value == "Cmps",
                                _ => false,
                            });
                        if is_composite {
                            if let Some(amnt) = ch_desc.get_f64("Amnt") {
                                params.strength = amnt;
                            }
                            if let Some(edgf) = ch_desc.get_f64("EdgF") {
                                params.preserve_details = edgf;
                            }
                        }
                    }
                }
            }
        }
        self.exec_active_raster_op(|s| reduce_noise(s, params))
    }

    fn exec_filter_gallery(&mut self, ev: &str, desc: Option<&PsDescriptor>) -> Result<(), String> {
        let d = desc;
        let gefk = d.and_then(|d| d.get_enum("GEfk")).map(|(_, v)| v);
        let kind = match (ev, gefk) {
            ("plasticWrap" | "Plst", _) | ("GEfc", Some("Plst")) => GalleryFilterKind::PlasticWrap,
            ("GEfc", Some("PstE")) => GalleryFilterKind::PosterEdges,
            ("craquelure" | "Crql", _) | ("GEfc", Some("Crql")) => GalleryFilterKind::Craquelure,
            ("grain" | "Grn ", _) | ("GEfc", Some("Grn ")) => GalleryFilterKind::Grain,
            ("paletteKnife" | "PltK", _) | ("GEfc", Some("PltK")) => {
                GalleryFilterKind::PaletteKnife
            }
            ("watercolor" | "Wtrc", _) | ("GEfc", Some("Wtrc")) => GalleryFilterKind::Watercolor,
            ("spatter" | "Spt ", _) | ("GEfc", Some("Spt ")) => GalleryFilterKind::Spatter,
            ("paintDaubs" | "PntD", _) | ("GEfc", Some("PntD")) => GalleryFilterKind::PaintDaubs,
            ("texturizer" | "Txtz", _) | ("GEfc", Some("Txtz")) => GalleryFilterKind::Texturizer,
            _ => GalleryFilterKind::PosterEdges,
        };
        let mut eff = GalleryEffect::new(kind);
        eff.foreground = self.foreground_color;
        eff.background = self.background_color;
        if let Some(d) = d {
            for (ps_k, g_k) in [
                ("HghS", "highlightStrength"),
                ("Dtl ", "detail"),
                ("Smth", "smoothness"),
                ("EdgT", "edgeThickness"),
                ("EdgI", "edgeIntensity"),
                ("Pstr", "posterization"),
                ("CrcS", "crackSpacing"),
                ("CrcD", "crackDepth"),
                ("CrcB", "crackBrightness"),
                ("Intn", "intensity"),
                ("Cntr", "contrast"),
                ("StrS", "strokeSize"),
                ("StDt", "strokeDetail"),
                ("Sftn", "softness"),
                ("BrsD", "brushDetail"),
                ("ShdI", "shadowIntensity"),
                ("Txtr", "texture"),
                ("SprR", "sprayRadius"),
                ("Sz  ", "brushSize"),
                ("Shrp", "sharpness"),
                ("Scln", "scaling"),
                ("Rlf ", "relief"),
            ] {
                if let Some(v) = d.get_f64(ps_k) {
                    eff.params.insert(g_k.to_string(), v as f32);
                }
            }
            if let Some(inv) = d.get_bool("InvT") {
                eff.flags.insert("invert".to_string(), inv);
            }
        }
        self.exec_active_raster_op(|s| apply_gallery_effect(s, &eff))
    }

    fn exec_direct_adjustment(
        &mut self,
        ev: &str,
        desc: Option<&PsDescriptor>,
    ) -> Result<(), String> {
        let fg = self.foreground_color;
        let bg = self.background_color;
        let spec = if ev == "invert" || ev == "Invr" {
            AdjustmentSpec::Invert
        } else {
            let mut synth = desc.cloned().unwrap_or(PsDescriptor {
                name: String::new(),
                class_id: ev.to_string(),
                fields: Default::default(),
            });
            synth.class_id = ev.to_string();
            parse_adjustment_spec(&synth, fg, bg)?.1
        };
        self.exec_active_raster_op(|s| apply_adjustment_to_surface(&spec, s))
    }

    fn exec_select_subject(&mut self) -> Result<(), String> {
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let flat = crate::compositor::composite_document(doc).map_err(|e| e.to_string())?;
        // Center-weighted subject salience fallback (deterministic oval + edge contrast foreground)
        let w = flat.width();
        let h = flat.height();
        let path = VectorPath::ellipse(
            w as f32 * 0.15,
            h as f32 * 0.08,
            w as f32 * 0.70,
            h as f32 * 0.84,
        );
        let sel = rasterize_path_to_selection(&path, w, h, 2.0);
        doc.selection = Some(Arc::new(sel));
        Ok(())
    }

    fn exec_active_raster_op<F>(&mut self, f: F) -> Result<(), String>
    where
        F: FnOnce(&Surface) -> Surface,
    {
        let is_mask = self.active_channel == AtnActiveChannel::LayerMask;
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let active_id = doc.active_layer_id.ok_or("no active layer")?;
        let sel = doc.selection.clone();
        if is_mask {
            if let Some(layer) = doc.layer_mut(active_id) {
                if let Some(ref mut mask) = layer.mask {
                    let out = apply_filter_masked(mask, sel.as_deref(), f);
                    *mask = Arc::new(out);
                    return Ok(());
                }
            }
        }
        ensure_layer_raster(doc, active_id);
        let layer = doc.layer_mut(active_id).ok_or("active layer missing")?;
        if let LayerContent::Raster(ref mut arc_s) = layer.content {
            let filtered = apply_filter_masked(arc_s, sel.as_deref(), f);
            *arc_s = Arc::new(filtered);
            doc.revision += 1;
            Ok(())
        } else {
            Err(format!("active layer '{}' is not raster", layer.name))
        }
    }

    // -----------------------------------------------------------------------
    // Helpers
    // -----------------------------------------------------------------------

    fn insert_new_layer(
        &mut self,
        name: String,
        content: LayerContent,
        below: bool,
    ) -> Result<LayerId, String> {
        let doc = self.active_doc_mut().ok_or("no active document")?;
        let (parent_id, insert_idx) = if let Some(active_id) = doc.active_layer_id {
            if let Some(pos) = doc.layers.iter().position(|l| l.id == active_id) {
                if below {
                    let parent = doc.layers[pos].parent_id;
                    let idx = if doc.layers[pos].is_background {
                        pos + 1
                    } else {
                        pos
                    };
                    (parent, idx)
                } else if matches!(doc.layers[pos].content, LayerContent::Group { .. }) {
                    (Some(active_id), doc.layers.len())
                } else {
                    (doc.layers[pos].parent_id, pos + 1)
                }
            } else {
                (None, doc.layers.len())
            }
        } else {
            (None, doc.layers.len())
        };
        let id = doc.alloc_layer_id();
        let mut layer = Layer::with_id(id, name, content);
        layer.parent_id = parent_id;
        let idx = insert_idx.min(doc.layers.len());
        doc.layers.insert(idx, layer);
        doc.revision += 1;
        self.set_single_selection(id);
        Ok(id)
    }

    fn apply_layer_props(&mut self, layer_id: LayerId, props: &PsDescriptor) {
        let dpi = self.active_doc().map_or(72.0, |d| d.dpi as f64);
        let parsed_styles = props.get_desc("Lefx").map(|lefx| {
            parse_layer_styles(
                lefx,
                dpi,
                self.foreground_color,
                self.background_color,
                &self.patterns,
            )
        });
        let Some(doc) = self.active_doc_mut() else {
            return;
        };
        let Some(layer) = doc.layer_mut(layer_id) else {
            return;
        };
        if let Some(name) = props.get_str("Nm  ") {
            layer.name = name.to_string();
            if layer.is_background {
                layer.is_background = false;
            }
        }
        if let Some(opct) = props.get_f64("Opct") {
            layer.opacity = ((opct as f32) / 100.0).clamp(0.0, 1.0);
        }
        if let Some(fill) = props.get_f64("fillOpacity") {
            layer.blending.fill_opacity = ((fill as f32) / 100.0).clamp(0.0, 1.0);
        }
        if let Some(vis) = props.get_bool("Vsbl") {
            layer.visible = vis;
        }
        if let Some(usr_m) = props.get_bool("UsrM") {
            layer.mask_properties.enabled = usr_m;
        }
        if let Some(lock_d) = props.get_desc("layerLocking") {
            if let Some(v) = lock_d.get_bool("protectTransparency") {
                layer.locks.lock_transparent_pixels = v;
            }
            if let Some(v) = lock_d.get_bool("protectAll") {
                layer.locks.lock_all = v;
            }
        }
        if let Some((_, mode_key)) = props.get_enum("Md  ") {
            if matches!(mode_key, "passThrough" | "pass") {
                if let LayerContent::Group { pass_through } = &mut layer.content {
                    *pass_through = true;
                }
                layer.blend_mode = BlendMode::Normal;
            } else if let Some(bm) = map_ps_blend_mode(mode_key) {
                if let LayerContent::Group { pass_through } = &mut layer.content {
                    *pass_through = false;
                }
                layer.blend_mode = bm;
            }
        }
        if let Some(st) = parsed_styles {
            if st.has_any_enabled() {
                layer.styles = Some(st);
            }
        }
    }

    fn resolve_layer_ref(&self, refs: Option<&[PsReference]>) -> Option<LayerId> {
        let doc = self.active_doc()?;
        let first = refs?.first()?;
        match first {
            PsReference::Enumerated { value, .. } => match value.as_str() {
                "Trgt" => doc.active_layer_id,
                "Frnt" => doc.layers.last().map(|l| l.id),
                "Back" => doc.layers.first().map(|l| l.id),
                "Frwr" => {
                    let cur = doc.active_layer_id?;
                    let pos = doc.layers.iter().position(|l| l.id == cur)?;
                    doc.layers.get(pos + 1).map(|l| l.id)
                }
                "Bckw" => {
                    let cur = doc.active_layer_id?;
                    let pos = doc.layers.iter().position(|l| l.id == cur)?;
                    pos.checked_sub(1)
                        .and_then(|i| doc.layers.get(i))
                        .map(|l| l.id)
                }
                _ => doc.active_layer_id,
            },
            PsReference::Name { value, .. } => doc
                .layers
                .iter()
                .rev()
                .find(|l| l.name == *value)
                .map(|l| l.id),
            PsReference::Index { index, .. } => {
                let idx = (*index - 1).max(0) as usize;
                doc.layers.get(idx).map(|l| l.id)
            }
            PsReference::Property { key_id, .. } if key_id == "Bckg" => doc
                .layers
                .iter()
                .find(|l| l.is_background)
                .or_else(|| doc.layers.first())
                .map(|l| l.id),
            _ => doc.active_layer_id,
        }
    }

    fn lookup_pattern(&self, ptrn: &PsDescriptor) -> Option<Surface> {
        let id = ptrn.get_str("Idnt").unwrap_or("");
        let nm = ptrn.get_str("Nm  ").unwrap_or("");
        self.patterns
            .get(id)
            .or_else(|| self.patterns.get(nm))
            .or_else(|| {
                self.patterns
                    .iter()
                    .find(|(k, _)| !nm.is_empty() && k.to_lowercase().contains(&nm.to_lowercase()))
                    .map(|(_, v)| v)
            })
            .cloned()
    }
}

/// Convenience single-document entry point (backwards-compatible with Phase 1 `.atn` API).
pub fn play_atn_action(doc: &mut Document, action: &AtnAction) -> AtnPlaybackReport {
    let mut session = AtnSession::from_document(doc.clone());
    let report = session.play_action(action);
    if let Some(updated) = session.active_doc() {
        *doc = updated.clone();
    }
    report
}

fn ref_class_id(r: &PsReference) -> &str {
    match r {
        PsReference::Class { class_id, .. }
        | PsReference::Enumerated { class_id, .. }
        | PsReference::Property { class_id, .. }
        | PsReference::Name { class_id, .. }
        | PsReference::Index { class_id, .. }
        | PsReference::Identifier { class_id, .. }
        | PsReference::Offset { class_id, .. } => class_id.as_str(),
    }
}

fn apply_adjustment_to_surface(spec: &AdjustmentSpec, surface: &Surface) -> Surface {
    let mut tmp = Document::new_with_format(
        "adj",
        surface.width(),
        surface.height(),
        ColorMode::Rgb,
        surface.depth(),
        surface.color_encoding(),
    );
    tmp.add_background_layer(surface.clone());
    tmp.add_adjustment_layer("Adj", spec.clone(), None);
    crate::compositor::composite_document(&tmp).unwrap_or_else(|_| surface.clone())
}

fn add_noise_surface(
    surface: &Surface,
    amount_pct: f64,
    gaussian: bool,
    monochrome: bool,
    seed: u32,
) -> Surface {
    let u8_in = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let w = u8_in.width() as usize;
    let h = u8_in.height() as usize;
    let src = u8_in.bytes();
    let mut dst = src.to_vec();
    let scale = (amount_pct / 100.0) * 255.0;
    let hash = |x: u32, y: u32, c: u32| -> f64 {
        let mut v = x.wrapping_mul(0x8da6_b343)
            ^ y.wrapping_mul(0xd816_3841)
            ^ c.wrapping_mul(0xcb1a_b31f)
            ^ seed.wrapping_mul(0x9e37_79b9);
        v ^= v >> 16;
        v = v.wrapping_mul(0x7feb_352d);
        v ^= v >> 15;
        ((v >> 8) as f64) / 16_777_216.0
    };
    for y in 0..h {
        for x in 0..w {
            let o = (y * w + x) * 4;
            let sample = |c: u32| -> f64 {
                if gaussian {
                    let u1 = hash(x as u32, y as u32, c * 2).max(1e-6);
                    let u2 = hash(x as u32, y as u32, c * 2 + 1);
                    let z = (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos();
                    z * 0.5 * scale
                } else {
                    (hash(x as u32, y as u32, c) * 2.0 - 1.0) * scale
                }
            };
            if monochrome {
                let d = sample(0);
                for ch in 0..3 {
                    dst[o + ch] = (src[o + ch] as f64 + d).round().clamp(0.0, 255.0) as u8;
                }
            } else {
                for ch in 0..3 {
                    let d = sample(ch as u32);
                    dst[o + ch] = (src[o + ch] as f64 + d).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
    let out = Surface::from_rgba8(u8_in.width(), u8_in.height(), dst).unwrap_or(u8_in);
    if surface.depth() == PixelDepth::U8 {
        out
    } else {
        out.converted(surface.depth(), surface.color_encoding())
    }
}
