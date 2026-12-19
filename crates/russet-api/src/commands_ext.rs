//! Extended Photoshop 2026 `/v1` command dispatcher covering Waves 1–5:
//! - All 45 remaining Raster Filters (Blur, Noise, Sharpen, Distort, Pixelate, Render, Stylize, Other, Video)
//! - All 47 Filter Gallery & 5 Blur Gallery filters
//! - All 10 Layer Styles (including Bevel & Emboss, Inner Glow, Satin, Gradient/Pattern Overlay)
//! - Liquify (15 tools + Face-Aware), 19 Warp presets, Perspective Transform, Puppet Warp
//! - Camera Raw Develop Engine
//! - All 8 Color Modes, 8/16/32-bit depth conversion, Layer Matting, Apply Image, and 6 Neural Filters.

use std::sync::Arc;

use russet_core::{
    BlendMode, ColorEncoding, ColorMode, Document, LayerContent, LayerId, PixelDepth, Surface,
};
use russet_imaging::{
    blur_gallery::{blur_gallery, BlurGalleryMode, BlurGalleryParams, BlurPin, MotionBlurPath},
    camera_raw::{develop_camera_raw, CameraRawParams},
    color_modes_matting::{
        apply_image, apply_neural_filter, convert_color_mode, defringe, remove_black_matte,
        remove_white_matte, BitmapDitherMethod, ChannelBlendOp, NeuralFilterKind,
    },
    distort::DistortEdge,
    filter_gallery::{apply_gallery_effect, GalleryEffect, GalleryFilterKind},
    filters_detail::{
        blur_more, despeckle, hdr_toning, lens_blur, match_color, radial_blur_spin_with_quality,
        reduce_noise, replace_color, shadows_highlights, shape_blur, sharpen_edges, smart_blur,
        smart_sharpen, BlurShape, HdrToningParams, LensBlurParams, ReduceNoiseParams,
        ShadowsHighlightsParams, SmartBlurMode, SmartBlurQuality, SmartSharpenParams,
    },
    filters_distort_ext::{
        adaptive_wide_angle, displace, lens_correction, shear, wave, LensCorrectionParams,
        WaveParams, WaveType, WideAngleCorrection,
    },
    filters_other_video::{
        custom_filter, de_interlace, hsb_hsl, maximum, minimum, ntsc_colors, offset,
        DeInterlaceCreation, DeInterlaceField, HsbHslModel, OffsetUndefined, PreserveShape,
    },
    filters_pixelate::{
        color_halftone, crystallize, facet, fragment, mezzotint, pointillize, MezzotintPattern,
    },
    filters_render::{
        clouds, fibers, lens_flare, lighting_effects, relight, LensFlareType, LightingParams,
        RelightParams,
    },
    filters_stylize::{
        diffuse, extrude, oil_paint, tiles, trace_contour, wind, ContourEdge, DiffuseMode,
        ExtrudeDepthMode, ExtrudeType, OilPaintParams, TilesFill, WindDirection, WindMethod,
    },
    liquify::{LiquifyFaceParams, LiquifyField, LiquifyStroke, LiquifyTool},
    modern_adjustments::{
        auto_color_calibrated, modern_clarity_dehaze, modern_color_vibrance, modern_grain,
        modern_light,
    },
    warp::{perspective_transform, puppet_warp, warp_surface, PuppetPin, WarpParams, WarpStyle},
};

/// Canonical extended `/v1` commands exported in `/v1/capabilities`.
pub const EXTENDED_V1_COMMANDS: &[&str] = &[
    // Remaining Blur / Noise / Sharpen / Detail
    "blur_more",
    "radial_blur_spin",
    "shape_blur",
    "smart_blur",
    "despeckle",
    "sharpen_edges",
    "smart_sharpen",
    "reduce_noise",
    "lens_blur",
    "add_noise",
    "average",
    // Other & Video
    "custom_filter",
    "hsb_hsl",
    "maximum",
    "minimum",
    "offset",
    "de_interlace",
    "ntsc_colors",
    // Render & Lighting
    "clouds",
    "difference_clouds",
    "fibers",
    "lens_flare",
    "lighting_effects",
    "relight",
    // Stylize
    "diffuse",
    "extrude",
    "oil_paint",
    "tiles",
    "trace_contour",
    "wind",
    // Pixelate
    "color_halftone",
    "crystallize",
    "facet",
    "fragment",
    "mezzotint",
    "pointillize",
    // Distort & Lens
    "shear",
    "displace",
    "wave",
    "lens_correction",
    "adaptive_wide_angle",
    // Filter Gallery (all 47 + direct calibrated shorthands)
    "filter_gallery",
    "glowing_edges",
    "accented_edges",
    "poster_edges",
    "halftone_pattern",
    "bas_relief",
    "photocopy",
    "plastic_wrap",
    "stamp",
    // Blur Gallery (Field, Iris, Tilt-Shift, Path, Spin)
    "blur_gallery",
    // Tone & Modern Adjustments
    "shadows_highlights",
    "hdr_toning",
    "replace_color",
    "match_color",
    "auto_color",
    "modern_color_vibrance",
    "modern_light",
    "modern_clarity_dehaze",
    "modern_grain",
    // Liquify, Warp, Transform & Camera Raw
    "liquify",
    "warp",
    "perspective_transform",
    "puppet_warp",
    "camera_raw",
    // Color Modes, Bit Depth, Matting, Channel Arithmetic & Neural Filters
    "convert_color_mode",
    "convert_depth",
    "defringe",
    "remove_black_matte",
    "remove_white_matte",
    "apply_image",
    "neural_filter",
];

fn mutate_raster<F>(doc: &mut Document, layer_id: Option<u64>, f: F) -> Result<(), String>
where
    F: FnOnce(&mut Surface),
{
    let target = layer_id.map(LayerId).or(doc.active_layer_id);
    let idx = target
        .and_then(|id| doc.layers.iter().position(|l| l.id == id))
        .or_else(|| {
            doc.layers
                .iter()
                .position(|l| matches!(l.content, LayerContent::Raster(_)))
        })
        .ok_or_else(|| "no raster layer available".to_string())?;
    let LayerContent::Raster(arc) = &mut doc.layers[idx].content else {
        return Err("target layer is not a raster layer".into());
    };
    let s = Arc::make_mut(arc);
    f(s);
    Ok(())
}

fn p_f64(p: &serde_json::Value, key: &str, def: f64) -> f64 {
    p.get(key).and_then(|v| v.as_f64()).unwrap_or(def)
}

fn p_i32(p: &serde_json::Value, key: &str, def: i32) -> i32 {
    p.get(key)
        .and_then(|v| v.as_i64())
        .map(|n| n as i32)
        .unwrap_or(def)
}

fn p_str<'a>(p: &'a serde_json::Value, key: &str, def: &'a str) -> &'a str {
    p.get(key).and_then(|v| v.as_str()).unwrap_or(def)
}

fn p_rgb(p: &serde_json::Value, key: &str, def: [u8; 3]) -> [u8; 3] {
    p.get(key)
        .and_then(|v| v.as_array())
        .map(|a| {
            [
                a.first().and_then(|v| v.as_u64()).unwrap_or(def[0] as u64) as u8,
                a.get(1).and_then(|v| v.as_u64()).unwrap_or(def[1] as u64) as u8,
                a.get(2).and_then(|v| v.as_u64()).unwrap_or(def[2] as u64) as u8,
            ]
        })
        .unwrap_or(def)
}

/// Attempts to dispatch an extended Photoshop 2026 command.
/// Returns `Ok(true)` if handled, `Ok(false)` if not an extended command.
pub fn try_execute_extended(
    cmd: &str,
    doc: &mut Document,
    layer_id: Option<u64>,
    p: &serde_json::Value,
) -> Result<bool, String> {
    match cmd {
        "blur_more" => mutate_raster(doc, layer_id, |s| *s = blur_more(s))?,
        "radial_blur_spin" => {
            let amt = p_f64(p, "amount", 10.0);
            let cx = p_f64(p, "centerX", 0.5);
            let cy = p_f64(p, "centerY", 0.5);
            let quality = match p_str(p, "quality", "good").to_ascii_lowercase().as_str() {
                "draft" => russet_imaging::RadialBlurQuality::Draft,
                "best" => russet_imaging::RadialBlurQuality::Best,
                _ => russet_imaging::RadialBlurQuality::Good,
            };
            mutate_raster(doc, layer_id, |s| {
                *s = radial_blur_spin_with_quality(s, amt, cx, cy, quality)
            })?;
        }
        "shape_blur" => {
            let rad = p_i32(p, "radius", 8);
            let shape = match p_str(p, "shape", "hexagon").to_ascii_lowercase().as_str() {
                "circle" => BlurShape::Circle,
                "ring" => BlurShape::Ring,
                "square" => BlurShape::Square,
                "diamond" => BlurShape::Diamond,
                "triangle" => BlurShape::Triangle,
                "heart" => BlurShape::Heart,
                "cross" => BlurShape::Cross,
                "star" => BlurShape::Star,
                _ => BlurShape::Hexagon,
            };
            mutate_raster(doc, layer_id, |s| *s = shape_blur(s, rad, shape))?;
        }
        "smart_blur" => {
            let rad = p_f64(p, "radius", 3.0);
            let thr = p_f64(p, "threshold", 25.0);
            let qual = match p_str(p, "quality", "low").to_ascii_lowercase().as_str() {
                "medium" => SmartBlurQuality::Medium,
                "high" => SmartBlurQuality::High,
                _ => SmartBlurQuality::Low,
            };
            let mode = match p_str(p, "mode", "normal").to_ascii_lowercase().as_str() {
                "edgeonly" | "edge_only" => SmartBlurMode::EdgeOnly,
                "overlayedge" | "overlay_edge" => SmartBlurMode::OverlayEdge,
                _ => SmartBlurMode::Normal,
            };
            mutate_raster(doc, layer_id, |s| *s = smart_blur(s, rad, thr, qual, mode))?;
        }
        "despeckle" => mutate_raster(doc, layer_id, |s| *s = despeckle(s))?,
        "sharpen_edges" => mutate_raster(doc, layer_id, |s| *s = sharpen_edges(s))?,
        "smart_sharpen" => {
            let params = SmartSharpenParams {
                amount: p_f64(p, "amount", 100.0),
                radius: p_f64(p, "radius", 1.5),
                reduce_noise: p_f64(p, "reduceNoise", 10.0),
                ..Default::default()
            };
            mutate_raster(doc, layer_id, |s| *s = smart_sharpen(s, params))?;
        }
        "reduce_noise" => {
            let params = ReduceNoiseParams {
                strength: p_f64(p, "strength", 6.0),
                preserve_details: p_f64(p, "preserveDetails", 50.0),
                reduce_color_noise: p_f64(p, "reduceColorNoise", 35.0),
                sharpen_details: p_f64(p, "sharpenDetails", 25.0),
                remove_jpeg_artifact: p
                    .get("removeJpegArtifact")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            };
            mutate_raster(doc, layer_id, |s| *s = reduce_noise(s, params))?;
        }
        "lens_blur" => {
            let params = LensBlurParams {
                radius: p_f64(p, "radius", 12.0),
                blades: p_i32(p, "blades", 6).clamp(3, 8) as usize,
                blade_curvature: p_f64(p, "bladeCurvature", 0.0),
                rotation: p_f64(p, "rotation", 0.0),
                brightness: p_f64(p, "brightness", 0.0),
                threshold: p_f64(p, "threshold", 255.0),
                noise_amount: p_f64(p, "noiseAmount", 0.0),
                monochromatic: p
                    .get("monochromatic")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                seed: p_i32(p, "seed", 1) as u32,
            };
            mutate_raster(doc, layer_id, |s| *s = lens_blur(s, params))?;
        }
        "add_noise" => {
            let amt = p_f64(p, "amount", 10.0) / 100.0;
            let mono = p
                .get("monochromatic")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let gaussian = p_str(p, "distribution", "uniform").eq_ignore_ascii_case("gaussian");
            let mut state = p_i32(p, "seed", 1) as u64;
            mutate_raster(doc, layer_id, |s| {
                let mut next_u = || {
                    state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
                    let mut z = state;
                    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                    z ^= z >> 31;
                    ((z >> 11) as f64 + 0.5) / 9_007_199_254_740_992.0
                };
                let mut next_n = || {
                    if gaussian {
                        let u = next_u().max(1e-12);
                        let v = next_u();
                        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos() / 3.0
                    } else {
                        next_u() * 2.0 - 1.0
                    }
                };
                for px in s.bytes_mut().chunks_exact_mut(4) {
                    let n0 = next_n() * amt * 255.0;
                    let n1 = if mono { n0 } else { next_n() * amt * 255.0 };
                    let n2 = if mono { n0 } else { next_n() * amt * 255.0 };
                    px[0] = (px[0] as f64 + n0).round().clamp(0.0, 255.0) as u8;
                    px[1] = (px[1] as f64 + n1).round().clamp(0.0, 255.0) as u8;
                    px[2] = (px[2] as f64 + n2).round().clamp(0.0, 255.0) as u8;
                }
            })?;
        }
        "average" => {
            mutate_raster(doc, layer_id, |s| {
                let bytes = s.bytes();
                let mut sum = [0u64; 3];
                let mut cnt = 0u64;
                for px in bytes.chunks_exact(4) {
                    if px[3] > 0 {
                        sum[0] += px[0] as u64;
                        sum[1] += px[1] as u64;
                        sum[2] += px[2] as u64;
                        cnt += 1;
                    }
                }
                if let Some(d) = std::num::NonZeroU64::new(cnt) {
                    let avg = [(sum[0] / d) as u8, (sum[1] / d) as u8, (sum[2] / d) as u8];
                    for px in s.bytes_mut().chunks_exact_mut(4) {
                        px[0] = avg[0];
                        px[1] = avg[1];
                        px[2] = avg[2];
                    }
                }
            })?;
        }
        "custom_filter" => {
            let mut k = [0i32; 25];
            k[12] = 1;
            if let Some(arr) = p.get("kernel").and_then(|v| v.as_array()) {
                for (i, v) in arr.iter().take(25).enumerate() {
                    k[i] = v.as_i64().unwrap_or(0) as i32;
                }
            }
            let scale = p_i32(p, "scale", 1).max(1);
            let off = p_i32(p, "offset", 0);
            mutate_raster(doc, layer_id, |s| *s = custom_filter(s, &k, scale, off))?;
        }
        "hsb_hsl" => {
            let parse_m =
                |key: &str, def: &str| match p_str(p, key, def).to_ascii_lowercase().as_str() {
                    "hsb" => HsbHslModel::Hsb,
                    "hsl" => HsbHslModel::Hsl,
                    _ => HsbHslModel::Rgb,
                };
            let inp = parse_m("inputMode", "rgb");
            let out = parse_m("outputMode", "hsl");
            mutate_raster(doc, layer_id, |s| *s = hsb_hsl(s, inp, out))?;
        }
        "maximum" | "minimum" => {
            let rad = p_f64(p, "radius", 2.0);
            let pres = if p_str(p, "preserve", "roundness").eq_ignore_ascii_case("squareness") {
                PreserveShape::Squareness
            } else {
                PreserveShape::Roundness
            };
            let is_max = cmd == "maximum";
            mutate_raster(doc, layer_id, |s| {
                *s = if is_max {
                    maximum(s, rad, pres)
                } else {
                    minimum(s, rad, pres)
                }
            })?;
        }
        "offset" => {
            let hx = p_i32(p, "horizontal", 0);
            let vy = p_i32(p, "vertical", 0);
            let edge = match p_str(p, "undefinedAreas", "wrap")
                .to_ascii_lowercase()
                .as_str()
            {
                "transparent" => OffsetUndefined::Transparent,
                "repeatedge" | "repeat_edge" => OffsetUndefined::RepeatEdge,
                _ => OffsetUndefined::WrapAround,
            };
            mutate_raster(doc, layer_id, |s| *s = offset(s, hx, vy, edge))?;
        }
        "de_interlace" => {
            let field = if p_str(p, "eliminate", "odd").eq_ignore_ascii_case("even") {
                DeInterlaceField::Even
            } else {
                DeInterlaceField::Odd
            };
            let create =
                if p_str(p, "createBy", "interpolation").eq_ignore_ascii_case("duplication") {
                    DeInterlaceCreation::Duplication
                } else {
                    DeInterlaceCreation::Interpolation
                };
            mutate_raster(doc, layer_id, |s| *s = de_interlace(s, field, create))?;
        }
        "ntsc_colors" => mutate_raster(doc, layer_id, |s| *s = ntsc_colors(s))?,
        "clouds" | "difference_clouds" => {
            let fg = p_rgb(p, "foreground", [0, 0, 0]);
            let bg = p_rgb(p, "background", [255, 255, 255]);
            let seed = p_i32(p, "seed", 1) as u32;
            let diff = cmd == "difference_clouds";
            mutate_raster(doc, layer_id, |s| *s = clouds(s, fg, bg, seed, diff))?;
        }
        "fibers" => {
            let var = p_f64(p, "variance", 16.0) as f32;
            let strn = p_f64(p, "strength", 4.0) as f32;
            let fg = p_rgb(p, "foreground", [0, 0, 0]);
            let bg = p_rgb(p, "background", [255, 255, 255]);
            let seed = p_i32(p, "seed", 1) as u32;
            mutate_raster(doc, layer_id, |s| *s = fibers(s, var, strn, fg, bg, seed))?;
        }
        "lens_flare" => {
            let cx = p_f64(p, "centerX", 0.5) as f32;
            let cy = p_f64(p, "centerY", 0.5) as f32;
            let br = p_f64(p, "brightness", 100.0) as f32;
            let lens = match p_str(p, "lens", "zoom").to_ascii_lowercase().as_str() {
                "prime35" | "35mm" => LensFlareType::Prime35,
                "prime105" | "105mm" => LensFlareType::Prime105,
                "movieprime" | "movie" => LensFlareType::MoviePrime,
                _ => LensFlareType::Zoom,
            };
            mutate_raster(doc, layer_id, |s| *s = lens_flare(s, cx, cy, br, lens))?;
        }
        "lighting_effects" => {
            let lp = LightingParams {
                gloss: p_f64(p, "gloss", 20.0) as f32,
                metallic: p_f64(p, "metallic", 0.0) as f32,
                exposure: p_f64(p, "exposure", 0.0) as f32,
                ambience: p_f64(p, "ambience", 15.0) as f32,
                bump_height: p_f64(p, "bumpHeight", 0.0) as f32,
                use_luma_bump: p
                    .get("useLumaBump")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                ..Default::default()
            };
            mutate_raster(doc, layer_id, |s| *s = lighting_effects(s, &lp))?;
        }
        "relight" => {
            let rp = RelightParams {
                angle: p_f64(p, "angle", 135.0) as f32,
                elevation: p_f64(p, "elevation", 45.0) as f32,
                intensity: p_f64(p, "intensity", 60.0) as f32,
                ambient: p_f64(p, "ambient", 50.0) as f32,
                softness: p_f64(p, "softness", 40.0) as f32,
                warmth: p_f64(p, "warmth", 10.0) as f32,
            };
            mutate_raster(doc, layer_id, |s| *s = relight(s, rp))?;
        }
        "diffuse" => {
            let mode = match p_str(p, "mode", "normal").to_ascii_lowercase().as_str() {
                "darkenonly" | "darken_only" => DiffuseMode::DarkenOnly,
                "lightenonly" | "lighten_only" => DiffuseMode::LightenOnly,
                "anisotropic" => DiffuseMode::Anisotropic,
                _ => DiffuseMode::Normal,
            };
            let seed = p_i32(p, "seed", 1) as u32;
            mutate_raster(doc, layer_id, |s| *s = diffuse(s, mode, seed))?;
        }
        "extrude" => {
            let kind = if p_str(p, "type", "blocks").eq_ignore_ascii_case("pyramids") {
                ExtrudeType::Pyramids
            } else {
                ExtrudeType::Blocks
            };
            let size = p_i32(p, "size", 30).max(2) as usize;
            let depth = p_f64(p, "depth", 30.0) as f32;
            let dm = if p_str(p, "depthMode", "random").eq_ignore_ascii_case("levelbased") {
                ExtrudeDepthMode::LevelBased
            } else {
                ExtrudeDepthMode::Random
            };
            let solid = p
                .get("solidFrontFaces")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let mask = p
                .get("maskIncompleteBlocks")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let seed = p_i32(p, "seed", 1) as u32;
            mutate_raster(doc, layer_id, |s| {
                *s = extrude(s, kind, size, depth, dm, solid, mask, seed)
            })?;
        }
        "oil_paint" => {
            let op = OilPaintParams {
                stylization: p_f64(p, "stylization", 4.0),
                cleanliness: p_f64(p, "cleanliness", 3.0),
                scale: p_f64(p, "scale", 1.0),
                bristle_detail: p_f64(p, "bristleDetail", 0.0),
                lighting: p.get("lighting").and_then(|v| v.as_bool()).unwrap_or(false),
                angle: p_f64(p, "angle", -60.0),
                shine: p_f64(p, "shine", 0.0),
            };
            mutate_raster(doc, layer_id, |s| *s = oil_paint(s, op))?;
        }
        "tiles" => {
            let count = p_i32(p, "count", 10).max(1) as usize;
            let max_off = p_f64(p, "maxOffset", 10.0) as f32;
            let fill = match p_str(p, "fill", "background").to_ascii_lowercase().as_str() {
                "foreground" => TilesFill::Foreground,
                "inverse" => TilesFill::Inverse,
                "unaltered" => TilesFill::Unaltered,
                _ => TilesFill::Background,
            };
            let fg = p_rgb(p, "foreground", [0, 0, 0]);
            let bg = p_rgb(p, "background", [255, 255, 255]);
            let seed = p_i32(p, "seed", 1) as u32;
            mutate_raster(doc, layer_id, |s| {
                *s = tiles(
                    s,
                    count,
                    max_off,
                    fill,
                    [fg[0], fg[1], fg[2], 255],
                    [bg[0], bg[1], bg[2], 255],
                    seed,
                )
            })?;
        }
        "trace_contour" => {
            let level = p_i32(p, "level", 128);
            let edge = if p_str(p, "edge", "lower").eq_ignore_ascii_case("upper") {
                ContourEdge::Upper
            } else {
                ContourEdge::Lower
            };
            mutate_raster(doc, layer_id, |s| *s = trace_contour(s, level, edge))?;
        }
        "wind" => {
            let method = match p_str(p, "method", "wind").to_ascii_lowercase().as_str() {
                "blast" => WindMethod::Blast,
                "stagger" => WindMethod::Stagger,
                _ => WindMethod::Wind,
            };
            let dir = if p_str(p, "direction", "fromRight").eq_ignore_ascii_case("fromleft") {
                WindDirection::FromLeft
            } else {
                WindDirection::FromRight
            };
            let seed = p_i32(p, "seed", 1) as u32;
            mutate_raster(doc, layer_id, |s| *s = wind(s, method, dir, seed))?;
        }
        "color_halftone" => {
            let max_r = p_f64(p, "maxRadius", 8.0);
            let angles = p
                .get("angles")
                .and_then(|v| v.as_array())
                .map(|a| {
                    [
                        a.first().and_then(|v| v.as_f64()).unwrap_or(108.0),
                        a.get(1).and_then(|v| v.as_f64()).unwrap_or(162.0),
                        a.get(2).and_then(|v| v.as_f64()).unwrap_or(90.0),
                    ]
                })
                .unwrap_or([108.0, 162.0, 90.0]);
            mutate_raster(doc, layer_id, |s| *s = color_halftone(s, max_r, angles))?;
        }
        "crystallize" => {
            let cell = p_f64(p, "cellSize", 10.0) as f32;
            let seed = p_i32(p, "seed", 1) as u32;
            mutate_raster(doc, layer_id, |s| *s = crystallize(s, cell, seed))?;
        }
        "facet" => mutate_raster(doc, layer_id, |s| *s = facet(s))?,
        "fragment" => mutate_raster(doc, layer_id, |s| *s = fragment(s))?,
        "mezzotint" => {
            let pat = match p_str(p, "pattern", "fineDots")
                .to_ascii_lowercase()
                .as_str()
            {
                "mediumdots" => MezzotintPattern::MediumDots,
                "grainydots" => MezzotintPattern::GrainyDots,
                "coarsedots" => MezzotintPattern::CoarseDots,
                "shortlines" => MezzotintPattern::ShortLines,
                "mediumlines" => MezzotintPattern::MediumLines,
                "longlines" => MezzotintPattern::LongLines,
                "shortstrokes" => MezzotintPattern::ShortStrokes,
                "mediumstrokes" => MezzotintPattern::MediumStrokes,
                "longstrokes" => MezzotintPattern::LongStrokes,
                _ => MezzotintPattern::FineDots,
            };
            let seed = p_i32(p, "seed", 1) as u32;
            mutate_raster(doc, layer_id, |s| *s = mezzotint(s, pat, seed))?;
        }
        "pointillize" => {
            let cell = p_f64(p, "cellSize", 10.0) as f32;
            let bg = p_rgb(p, "background", [255, 255, 255]);
            let seed = p_i32(p, "seed", 1) as u32;
            mutate_raster(doc, layer_id, |s| {
                *s = pointillize(s, cell, [bg[0], bg[1], bg[2], 255], seed)
            })?;
        }
        "shear" => {
            let pts: Vec<(f64, f64)> = p
                .get("points")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|it| {
                            let pos = it.get("position").and_then(|v| v.as_f64())?;
                            let off = it.get("offset").and_then(|v| v.as_f64())?;
                            Some((pos, off))
                        })
                        .collect()
                })
                .filter(|v: &Vec<_>| v.len() >= 2)
                .unwrap_or_else(|| vec![(0.0, 0.0), (0.5, 0.35), (1.0, 0.0)]);
            let edge = match p_str(p, "edge", "repeatEdgePixels")
                .to_ascii_lowercase()
                .as_str()
            {
                "wraparound" | "wrap_around" => DistortEdge::WrapAround,
                "transparent" => DistortEdge::Transparent,
                _ => DistortEdge::RepeatEdgePixels,
            };
            mutate_raster(doc, layer_id, |s| *s = shear(s, &pts, edge))?;
        }
        "displace" => {
            let hs = p_f64(p, "horizontalScale", 10.0);
            let vs = p_f64(p, "verticalScale", 10.0);
            let stretch = !p_str(p, "fit", "stretchToFit").eq_ignore_ascii_case("tile");
            mutate_raster(doc, layer_id, |s| {
                let map = s.clone();
                *s = displace(s, &map, hs, vs, stretch, DistortEdge::RepeatEdgePixels);
            })?;
        }
        "wave" => {
            let wp = WaveParams {
                generators: p_i32(p, "generators", 5).max(1) as usize,
                wavelength_min: p_f64(p, "wavelengthMin", 10.0),
                wavelength_max: p_f64(p, "wavelengthMax", 120.0),
                amplitude_min: p_f64(p, "amplitudeMin", 5.0),
                amplitude_max: p_f64(p, "amplitudeMax", 35.0),
                horizontal_scale: p_f64(p, "horizontalScale", 100.0),
                vertical_scale: p_f64(p, "verticalScale", 100.0),
                wave_type: match p_str(p, "waveType", "sine").to_ascii_lowercase().as_str() {
                    "triangle" => WaveType::Triangle,
                    "square" => WaveType::Square,
                    _ => WaveType::Sine,
                },
                edge: DistortEdge::RepeatEdgePixels,
                seed: p_i32(p, "seed", 1) as u32,
            };
            mutate_raster(doc, layer_id, |s| *s = wave(s, wp))?;
        }
        "lens_correction" => {
            let lp = LensCorrectionParams {
                distortion: p_f64(p, "distortion", 0.0),
                red_cyan: p_f64(p, "redCyan", 0.0),
                blue_yellow: p_f64(p, "blueYellow", 0.0),
                vignette_amount: p_f64(p, "vignetteAmount", 0.0),
                vignette_midpoint: p_f64(p, "vignetteMidpoint", 50.0),
                vertical_perspective: p_f64(p, "verticalPerspective", 0.0),
                horizontal_perspective: p_f64(p, "horizontalPerspective", 0.0),
                angle: p_f64(p, "angle", 0.0),
                scale: p_f64(p, "scale", 100.0),
                edge_extension: p
                    .get("edgeExtension")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
            };
            mutate_raster(doc, layer_id, |s| *s = lens_correction(s, lp))?;
        }
        "adaptive_wide_angle" => {
            let corr = match p_str(p, "correction", "fisheye")
                .to_ascii_lowercase()
                .as_str()
            {
                "perspective" => WideAngleCorrection::Perspective,
                "fullspherical" => WideAngleCorrection::FullSpherical,
                "auto" => WideAngleCorrection::Auto,
                _ => WideAngleCorrection::Fisheye,
            };
            let fl = p_f64(p, "focalLength", 16.0);
            let cf = p_f64(p, "cropFactor", 1.0);
            let sc = p_f64(p, "scale", 100.0);
            mutate_raster(doc, layer_id, |s| {
                *s = adaptive_wide_angle(s, corr, fl, cf, sc)
            })?;
        }
        "filter_gallery" | "glowing_edges" | "accented_edges" | "poster_edges"
        | "halftone_pattern" | "bas_relief" | "photocopy" | "plastic_wrap" | "stamp" => {
            let filter_name = if cmd == "filter_gallery" {
                p_str(p, "filter", "glowingEdges")
            } else {
                cmd
            };
            let kind = GalleryFilterKind::from_name(filter_name)
                .ok_or_else(|| format!("unknown Filter Gallery effect '{filter_name}'"))?;
            let mut eff = GalleryEffect::new(kind);
            eff.foreground = p_rgb(p, "foreground", [0, 0, 0]);
            eff.background = p_rgb(p, "background", [255, 255, 255]);
            eff.glow_color = p_rgb(p, "glowColor", [0, 128, 255]);
            if let Some(obj) = p.as_object() {
                for (k, v) in obj {
                    if let Some(n) = v.as_f64() {
                        eff.params.insert(k.clone(), n as f32);
                    } else if let Some(s) = v.as_str() {
                        eff.choices.insert(k.clone(), s.to_string());
                    } else if let Some(b) = v.as_bool() {
                        eff.flags.insert(k.clone(), b);
                    }
                }
            }
            mutate_raster(doc, layer_id, |s| *s = apply_gallery_effect(s, &eff))?;
        }
        "blur_gallery" => {
            let mode_str = p_str(p, "mode", "iris").to_ascii_lowercase();
            let blur_amt = p_f64(p, "blur", 15.0);
            let mut bp = match mode_str.as_str() {
                "field" => BlurGalleryParams::field(blur_amt),
                "tiltshift" | "tilt_shift" => BlurGalleryParams::tilt_shift(blur_amt),
                "spin" => BlurGalleryParams::spin(p_f64(p, "blurAngle", 15.0)),
                "path" => BlurGalleryParams {
                    mode: BlurGalleryMode::Path,
                    paths: vec![MotionBlurPath {
                        points: vec![(0.25, 0.5), (0.75, 0.5)],
                        speed: p_f64(p, "speed", 25.0),
                        taper: p_f64(p, "taper", 0.0),
                        centered: true,
                    }],
                    ..BlurGalleryParams::field(0.0)
                },
                _ => BlurGalleryParams {
                    mode: BlurGalleryMode::Iris,
                    pins: vec![BlurPin {
                        blur: blur_amt,
                        x: p_f64(p, "x", 0.5),
                        y: p_f64(p, "y", 0.5),
                        radius_x: p_f64(p, "radiusX", 0.35),
                        radius_y: p_f64(p, "radiusY", 0.35),
                        feather: p_f64(p, "feather", 0.4),
                        ..Default::default()
                    }],
                    ..BlurGalleryParams::field(blur_amt)
                },
            };
            bp.light_bokeh = p_f64(p, "lightBokeh", 0.0);
            bp.bokeh_color = p_f64(p, "bokehColor", 0.0);
            mutate_raster(doc, layer_id, |s| *s = blur_gallery(s, &bp))?;
        }
        "shadows_highlights" => {
            let sh = ShadowsHighlightsParams {
                shadow_amount: p_f64(p, "shadowAmount", 35.0),
                shadow_tone: p_f64(p, "shadowTone", 50.0),
                shadow_radius: p_f64(p, "shadowRadius", 30.0),
                highlight_amount: p_f64(p, "highlightAmount", 0.0),
                highlight_tone: p_f64(p, "highlightTone", 50.0),
                highlight_radius: p_f64(p, "highlightRadius", 30.0),
                color_correction: p_f64(p, "colorCorrection", 20.0),
                midtone_contrast: p_f64(p, "midtoneContrast", 0.0),
                black_clip: p_f64(p, "blackClip", 0.01),
                white_clip: p_f64(p, "whiteClip", 0.01),
            };
            mutate_raster(doc, layer_id, |s| *s = shadows_highlights(s, sh))?;
        }
        "hdr_toning" => {
            let hp = HdrToningParams {
                radius: p_f64(p, "radius", 16.0),
                strength: p_f64(p, "strength", 0.5),
                gamma: p_f64(p, "gamma", 1.0),
                exposure: p_f64(p, "exposure", 0.0),
                detail: p_f64(p, "detail", 50.0),
                shadow: p_f64(p, "shadow", 0.0),
                highlight: p_f64(p, "highlight", 0.0),
                vibrance: p_f64(p, "vibrance", 20.0),
                saturation: p_f64(p, "saturation", 0.0),
            };
            mutate_raster(doc, layer_id, |s| *s = hdr_toning(s, hp))?;
        }
        "replace_color" => {
            let target = p_rgb(p, "targetRgb", [128, 128, 128]);
            let fuzz = p_f64(p, "fuzziness", 40.0);
            let h = p_f64(p, "hue", 0.0);
            let s_val = p_f64(p, "saturation", 0.0);
            let l = p_f64(p, "lightness", 0.0);
            mutate_raster(doc, layer_id, |s| {
                *s = replace_color(s, target, fuzz, h, s_val, l)
            })?;
        }
        "match_color" => {
            let lum = p_f64(p, "luminance", 100.0);
            let int = p_f64(p, "intensity", 100.0);
            let fade = p_f64(p, "fade", 0.0);
            let neut = p
                .get("neutralize")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            mutate_raster(doc, layer_id, |s| {
                *s = match_color(s, None, lum, int, fade, neut)
            })?;
        }
        "auto_color" => {
            let clip = p_f64(p, "clipPercent", 0.001);
            mutate_raster(doc, layer_id, |s| *s = auto_color_calibrated(s, clip))?;
        }
        "modern_color_vibrance" => {
            let temp = p_f64(p, "temperature", 0.0) as f32;
            let tint = p_f64(p, "tint", 0.0) as f32;
            let vib = p_f64(p, "vibrance", 0.0) as f32;
            let sat = p_f64(p, "saturation", 0.0) as f32;
            mutate_raster(doc, layer_id, |s| {
                *s = modern_color_vibrance(s, temp, tint, vib, sat)
            })?;
        }
        "modern_light" => {
            let exp = p_f64(p, "exposure", 0.0) as f32;
            let con = p_f64(p, "contrast", 0.0) as f32;
            let hi = p_f64(p, "highlights", 0.0) as f32;
            let sh = p_f64(p, "shadows", 0.0) as f32;
            let wh = p_f64(p, "whites", 0.0) as f32;
            let bl = p_f64(p, "blacks", 0.0) as f32;
            mutate_raster(doc, layer_id, |s| {
                *s = modern_light(s, exp, con, hi, sh, wh, bl)
            })?;
        }
        "modern_clarity_dehaze" => {
            let cl = p_f64(p, "clarity", 0.0) as f32;
            let dh = p_f64(p, "dehaze", 0.0) as f32;
            mutate_raster(doc, layer_id, |s| *s = modern_clarity_dehaze(s, cl, dh))?;
        }
        "modern_grain" => {
            let amt = p_f64(p, "amount", 25.0) as f32;
            let sz = p_f64(p, "size", 25.0) as f32;
            let rgh = p_f64(p, "roughness", 50.0) as f32;
            let seed = p_i32(p, "seed", 1) as u32;
            mutate_raster(doc, layer_id, |s| *s = modern_grain(s, amt, sz, rgh, seed))?;
        }
        "liquify" => {
            mutate_raster(doc, layer_id, |s| {
                let mut field = LiquifyField::new(s.width() as usize, s.height() as usize, 0.0);
                if let Some(strokes) = p.get("strokes").and_then(|v| v.as_array()) {
                    for st in strokes {
                        let tool = match p_str(st, "tool", "forwardWarp")
                            .to_ascii_lowercase()
                            .as_str()
                        {
                            "reconstruct" => LiquifyTool::Reconstruct,
                            "smooth" => LiquifyTool::Smooth,
                            "twirlcw" => LiquifyTool::TwirlCw,
                            "twirlccw" => LiquifyTool::TwirlCcw,
                            "pucker" => LiquifyTool::Pucker,
                            "bloat" => LiquifyTool::Bloat,
                            "pushleft" => LiquifyTool::PushLeft,
                            "freeze" => LiquifyTool::Freeze,
                            "thaw" => LiquifyTool::Thaw,
                            "lassomask" => LiquifyTool::LassoMask,
                            "reconstructall" => LiquifyTool::ReconstructAll,
                            "freezeall" => LiquifyTool::FreezeAll,
                            "thawall" => LiquifyTool::ThawAll,
                            "invertfreeze" => LiquifyTool::InvertFreeze,
                            _ => LiquifyTool::ForwardWarp,
                        };
                        let pts: Vec<[f64; 3]> = st
                            .get("points")
                            .and_then(|v| v.as_array())
                            .map(|a| {
                                a.iter()
                                    .filter_map(|pt| {
                                        let arr = pt.as_array()?;
                                        Some([
                                            arr.first()?.as_f64()?,
                                            arr.get(1)?.as_f64()?,
                                            arr.get(2).and_then(|v| v.as_f64()).unwrap_or(1.0),
                                        ])
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        field.apply_stroke(&LiquifyStroke {
                            tool,
                            size: p_f64(st, "size", 100.0),
                            density: p_f64(st, "density", 50.0),
                            pressure: p_f64(st, "pressure", 100.0),
                            rate: p_f64(st, "rate", 80.0),
                            amount: st.get("amount").and_then(|v| v.as_f64()),
                            points: pts,
                        });
                    }
                }
                if let Some(face) = p.get("face") {
                    field.apply_face(&LiquifyFaceParams {
                        face_rect: [0.25, 0.15, 0.5, 0.65],
                        eye_size: p_f64(face, "eyeSize", 0.0),
                        smile: p_f64(face, "smile", 0.0),
                        jawline: p_f64(face, "jawline", 0.0),
                        face_width: p_f64(face, "faceWidth", 0.0),
                        nose_width: p_f64(face, "noseWidth", 0.0),
                        ..Default::default()
                    });
                }
                *s = field.render(s);
            })?;
        }
        "warp" => {
            let style = WarpStyle::from_name(p_str(p, "style", "arc")).unwrap_or(WarpStyle::Arc);
            let wp = WarpParams {
                style,
                bend: p_f64(p, "bend", 50.0),
                horizontal_distortion: p_f64(p, "horizontalDistortion", 0.0),
                vertical_distortion: p_f64(p, "verticalDistortion", 0.0),
                vertical: p.get("vertical").and_then(|v| v.as_bool()).unwrap_or(false),
            };
            mutate_raster(doc, layer_id, |s| *s = warp_surface(s, wp))?;
        }
        "perspective_transform" => {
            let w = doc.width as f64;
            let h = doc.height as f64;
            let quad = p
                .get("quad")
                .and_then(|v| v.as_array())
                .filter(|a| a.len() == 4)
                .map(|a| {
                    let pt = |i: usize, def: (f64, f64)| {
                        a[i].as_array()
                            .and_then(|c| Some((c.first()?.as_f64()?, c.get(1)?.as_f64()?)))
                            .unwrap_or(def)
                    };
                    [
                        pt(0, (w * 0.1, 0.0)),
                        pt(1, (w * 0.9, 0.0)),
                        pt(2, (w, h)),
                        pt(3, (0.0, h)),
                    ]
                })
                .unwrap_or([(w * 0.1, 0.0), (w * 0.9, 0.0), (w, h), (0.0, h)]);
            mutate_raster(doc, layer_id, |s| *s = perspective_transform(s, quad))?;
        }
        "puppet_warp" => {
            let pins: Vec<PuppetPin> = p
                .get("pins")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .map(|pin| PuppetPin {
                            src_x: p_f64(pin, "srcX", 0.0),
                            src_y: p_f64(pin, "srcY", 0.0),
                            dst_x: p_f64(pin, "dstX", 0.0),
                            dst_y: p_f64(pin, "dstY", 0.0),
                            rotation_deg: p_f64(pin, "rotation", 0.0),
                        })
                        .collect()
                })
                .unwrap_or_default();
            mutate_raster(doc, layer_id, |s| *s = puppet_warp(s, &pins))?;
        }
        "camera_raw" => {
            let cr = CameraRawParams {
                temperature: p_f64(p, "temperature", 0.0) as f32,
                tint: p_f64(p, "tint", 0.0) as f32,
                exposure: p_f64(p, "exposure", 0.0) as f32,
                contrast: p_f64(p, "contrast", 0.0) as f32,
                highlights: p_f64(p, "highlights", 0.0) as f32,
                shadows: p_f64(p, "shadows", 0.0) as f32,
                whites: p_f64(p, "whites", 0.0) as f32,
                blacks: p_f64(p, "blacks", 0.0) as f32,
                texture: p_f64(p, "texture", 0.0) as f32,
                clarity: p_f64(p, "clarity", 0.0) as f32,
                dehaze: p_f64(p, "dehaze", 0.0) as f32,
                vibrance: p_f64(p, "vibrance", 0.0) as f32,
                saturation: p_f64(p, "saturation", 0.0) as f32,
                sharpening: p_f64(p, "sharpening", 0.0) as f32,
                noise_reduction: p_f64(p, "noiseReduction", 0.0) as f32,
                vignette_amount: p_f64(p, "vignetteAmount", 0.0) as f32,
                grain_amount: p_f64(p, "grainAmount", 0.0) as f32,
                ..Default::default()
            };
            mutate_raster(doc, layer_id, |s| *s = develop_camera_raw(s, &cr))?;
        }
        "convert_color_mode" => {
            let mode = match p_str(p, "mode", "rgb").to_ascii_lowercase().as_str() {
                "grayscale" | "gray" => ColorMode::Grayscale,
                "cmyk" => ColorMode::Cmyk,
                "lab" => ColorMode::Lab,
                "multichannel" => ColorMode::Multichannel,
                "duotone" => ColorMode::Duotone,
                "indexed" => ColorMode::Indexed,
                "bitmap" => ColorMode::Bitmap,
                _ => ColorMode::Rgb,
            };
            let dither = match p_str(p, "dither", "floydSteinberg")
                .to_ascii_lowercase()
                .as_str()
            {
                "threshold" => BitmapDitherMethod::Threshold50,
                "pattern" => BitmapDitherMethod::PatternDither,
                _ => BitmapDitherMethod::FloydSteinberg,
            };
            let colors = p_i32(p, "colors", 64).clamp(2, 256) as usize;
            let ink = p_rgb(p, "duotoneInk", [112, 66, 20]);
            doc.color_mode = mode;
            for layer in &mut doc.layers {
                if let LayerContent::Raster(arc) = &mut layer.content {
                    let s = Arc::make_mut(arc);
                    *s = convert_color_mode(s, mode, dither, colors, ink);
                }
            }
        }
        "convert_depth" => {
            let (depth, enc) = match p_i32(p, "bits", 8) {
                16 => (PixelDepth::U16, ColorEncoding::SRgb),
                32 => (PixelDepth::F32, ColorEncoding::LinearRgb),
                _ => (PixelDepth::U8, ColorEncoding::SRgb),
            };
            doc.depth = depth;
            doc.color_encoding = enc;
            for layer in &mut doc.layers {
                if let LayerContent::Raster(arc) = &mut layer.content {
                    let s = Arc::make_mut(arc);
                    *s = s.converted(depth, enc);
                }
            }
        }
        "defringe" => {
            let width = p_i32(p, "width", 1).max(1) as usize;
            mutate_raster(doc, layer_id, |s| *s = defringe(s, width))?;
        }
        "remove_black_matte" => mutate_raster(doc, layer_id, |s| *s = remove_black_matte(s))?,
        "remove_white_matte" => mutate_raster(doc, layer_id, |s| *s = remove_white_matte(s))?,
        "apply_image" => {
            let op_str = p_str(p, "blending", "multiply").to_ascii_lowercase();
            let op = match op_str.as_str() {
                "add" => ChannelBlendOp::Add {
                    scale: p_i32(p, "scale", 2),
                    offset: p_i32(p, "offset", 0),
                },
                "subtract" => ChannelBlendOp::Subtract {
                    scale: p_i32(p, "scale", 2),
                    offset: p_i32(p, "offset", 128),
                },
                "screen" => ChannelBlendOp::Blend(BlendMode::Screen),
                "overlay" => ChannelBlendOp::Blend(BlendMode::Overlay),
                "softlight" => ChannelBlendOp::Blend(BlendMode::SoftLight),
                _ => ChannelBlendOp::Blend(BlendMode::Multiply),
            };
            let opacity = (p_f64(p, "opacity", 100.0) / 100.0) as f32;
            let inv = p.get("invert").and_then(|v| v.as_bool()).unwrap_or(false);
            mutate_raster(doc, layer_id, |s| {
                let src_copy = s.clone();
                *s = apply_image(s, &src_copy, op, opacity, inv);
            })?;
        }
        "neural_filter" => {
            let kind = match p_str(p, "kind", "skinSmoothing")
                .to_ascii_lowercase()
                .as_str()
            {
                "colorize" => NeuralFilterKind::Colorize,
                "superzoom" | "super_zoom" => NeuralFilterKind::SuperZoom,
                "styletransfer" | "style_transfer" => NeuralFilterKind::StyleTransfer,
                "depthblur" | "depth_blur" => NeuralFilterKind::DepthBlur,
                "jpegartifactsremoval" | "jpeg_artifacts_removal" => {
                    NeuralFilterKind::JpegArtifactsRemoval
                }
                _ => NeuralFilterKind::SkinSmoothing,
            };
            let strn = (p_f64(p, "strength", 65.0) / 100.0) as f32;
            mutate_raster(doc, layer_id, |s| *s = apply_neural_filter(s, kind, strn))?;
        }
        // -------------------------------------------------------------------
        // Wave 7: Live Typography, Vector Shapes/Masks, Smart Objects/Filters,
        // Live Layer Styles, Layer Comps, Timeline & Pro Workflows
        // -------------------------------------------------------------------
        "text_create" => {
            let text = p_str(p, "text", "Hello Russet").to_string();
            let font = p_str(p, "font", "Helvetica").to_string();
            let size = p_f64(p, "size", 48.0) as f32;
            let rgb = p_rgb(p, "color", [0, 0, 0]);
            let x = p_f64(p, "x", 24.0) as f32;
            let y = p_f64(p, "y", 48.0) as f32;
            let mut td = russet_core::TextLayerData::new(
                text.clone(),
                font,
                size,
                russet_core::Pixel::new(
                    rgb[0] as f32 / 255.0,
                    rgb[1] as f32 / 255.0,
                    rgb[2] as f32 / 255.0,
                    1.0,
                ),
                [x, y],
            );
            td.bold = p.get("bold").and_then(|v| v.as_bool()).unwrap_or(false);
            td.italic = p.get("italic").and_then(|v| v.as_bool()).unwrap_or(false);
            td.tracking = p_f64(p, "tracking", 0.0) as f32;
            if let Some(ws) = p.get("warpStyle").and_then(|v| v.as_str()) {
                td.warp.style = russet_core::TextWarpStyle::from_psd_key(ws);
                td.warp.bend = p_f64(p, "warpBend", 50.0) as f32;
            }
            doc.add_text_layer(format!("T: {text}"), td, None);
        }
        "text_convert_to_shape" => {
            let tid = layer_id
                .map(russet_core::LayerId)
                .or(doc.active_layer_id)
                .ok_or("no active layer")?;
            if let Some(l) = doc.layer_mut(tid) {
                if let LayerContent::Text(td) = &l.content {
                    let (vp, is_out) = russet_imaging::text_to_vector_path(td);
                    l.content = LayerContent::VectorShape(Box::new(russet_core::VectorShapeData {
                        path: vp,
                        fill: if is_out {
                            russet_core::VectorFill::Solid(td.color)
                        } else {
                            russet_core::VectorFill::None
                        },
                        stroke: None,
                        anti_alias: td.anti_alias,
                    }));
                }
            }
        }
        "vector_create_shape" => {
            let shape_kind = p_str(p, "shape", "rect").to_ascii_lowercase();
            let x = p_f64(p, "x", 20.0) as f32;
            let y = p_f64(p, "y", 20.0) as f32;
            let w = p_f64(p, "width", 120.0) as f32;
            let h = p_f64(p, "height", 80.0) as f32;
            let rgb = p_rgb(p, "fill", [40, 120, 230]);
            let vpath = match shape_kind.as_str() {
                "ellipse" | "circle" => russet_core::VectorPath::ellipse(x, y, w, h),
                "rounded_rect" => russet_core::VectorPath::rounded_rect(
                    x,
                    y,
                    w,
                    h,
                    p_f64(p, "radius", 16.0) as f32,
                ),
                "polygon" => russet_core::VectorPath::polygon(
                    x + w * 0.5,
                    y + h * 0.5,
                    w * 0.5,
                    h * 0.5,
                    p_i32(p, "sides", 6).max(3) as u32,
                    None,
                ),
                "star" => russet_core::VectorPath::polygon(
                    x + w * 0.5,
                    y + h * 0.5,
                    w * 0.5,
                    h * 0.5,
                    p_i32(p, "sides", 5).max(3) as u32,
                    Some(0.42),
                ),
                _ => russet_core::VectorPath::rect(x, y, w, h),
            };
            let stroke_w = p_f64(p, "strokeWidth", 0.0) as f32;
            let srgb = p_rgb(p, "stroke", [0, 0, 0]);
            let stroke = if stroke_w > 0.0 {
                Some(russet_core::VectorStroke {
                    color: russet_core::Pixel::new(
                        srgb[0] as f32 / 255.0,
                        srgb[1] as f32 / 255.0,
                        srgb[2] as f32 / 255.0,
                        1.0,
                    ),
                    width: stroke_w,
                    ..Default::default()
                })
            } else {
                None
            };
            let data = russet_core::VectorShapeData {
                path: vpath,
                fill: russet_core::VectorFill::Solid(russet_core::Pixel::new(
                    rgb[0] as f32 / 255.0,
                    rgb[1] as f32 / 255.0,
                    rgb[2] as f32 / 255.0,
                    1.0,
                )),
                stroke,
                anti_alias: true,
            };
            doc.add_vector_shape_layer(format!("Vector {shape_kind}"), data, None);
        }
        "vector_add_mask" => {
            let tid = layer_id
                .map(russet_core::LayerId)
                .or(doc.active_layer_id)
                .ok_or("no active layer")?;
            let x = p_f64(p, "x", 10.0) as f32;
            let y = p_f64(p, "y", 10.0) as f32;
            let w = p_f64(p, "width", (doc.width as f64 - 20.0).max(8.0)) as f32;
            let h = p_f64(p, "height", (doc.height as f64 - 20.0).max(8.0)) as f32;
            let vpath = if p_str(p, "shape", "rect") == "ellipse" {
                russet_core::VectorPath::ellipse(x, y, w, h)
            } else {
                russet_core::VectorPath::rect(x, y, w, h)
            };
            let mut vm = russet_core::VectorMaskData::new(vpath);
            vm.feather = p_f64(p, "feather", 0.0) as f32;
            vm.density = p_f64(p, "density", 1.0) as f32;
            vm.inverted = p.get("inverted").and_then(|v| v.as_bool()).unwrap_or(false);
            if let Some(l) = doc.layer_mut(tid) {
                l.vector_mask_data = Some(Arc::new(vm));
            }
        }
        "smart_object_convert" => {
            let tid = layer_id
                .map(russet_core::LayerId)
                .or(doc.active_layer_id)
                .ok_or("no active layer")?;
            let (dw, dh, depth, enc) = (doc.width, doc.height, doc.depth, doc.color_encoding);
            if let Some(l) = doc.layer_mut(tid) {
                let mut child = Document::new_with_format(
                    format!("{}.psb", l.name),
                    dw,
                    dh,
                    ColorMode::Rgb,
                    depth,
                    enc,
                );
                let cid = child.alloc_layer_id();
                child.layers.push(russet_core::Layer::with_id(
                    cid,
                    l.name.clone(),
                    l.content.clone(),
                ));
                child.active_layer_id = Some(cid);
                let rendered = russet_imaging::composite_document(&child).ok();
                let so = russet_core::SmartObjectData::from_document(
                    format!("{}.psb", l.name),
                    child,
                    rendered,
                );
                l.content = LayerContent::SmartObject(Box::new(so));
            }
        }
        "smart_object_add_filter" => {
            let tid = layer_id
                .map(russet_core::LayerId)
                .or(doc.active_layer_id)
                .ok_or("no active layer")?;
            let fname = p_str(p, "name", "Gaussian Blur").to_string();
            let fcmd = p_str(p, "filter", "gaussian_blur").to_string();
            let fparams = p
                .get("params")
                .map(|v| v.to_string())
                .unwrap_or_else(|| "{}".into());
            if let Some(l) = doc.layer_mut(tid) {
                if let LayerContent::SmartObject(so) = &mut l.content {
                    so.add_smart_filter(fname, fcmd, fparams);
                }
            }
        }
        "smart_object_transform" => {
            let tid = layer_id
                .map(russet_core::LayerId)
                .or(doc.active_layer_id)
                .ok_or("no active layer")?;
            let sx = p_f64(p, "scaleX", 1.0);
            let sy = p_f64(p, "scaleY", 1.0);
            let rot = p_f64(p, "rotateDeg", 0.0);
            let tx = p_f64(p, "tx", 0.0);
            let ty = p_f64(p, "ty", 0.0);
            if let Some(l) = doc.layer_mut(tid) {
                if let LayerContent::SmartObject(so) = &mut l.content {
                    so.transform = russet_core::AffineTransform::translate(tx, ty)
                        .concat(russet_core::AffineTransform::rotate_deg(rot))
                        .concat(russet_core::AffineTransform::scale(sx, sy));
                }
            }
        }
        "layer_group" => {
            let tid = layer_id
                .map(russet_core::LayerId)
                .or(doc.active_layer_id)
                .ok_or("no active layer")?;
            let gname = p_str(p, "name", "Group").to_string();
            doc.group_layers(gname, &[tid]);
        }
        "layer_ungroup" => {
            let tid = layer_id
                .map(russet_core::LayerId)
                .or(doc.active_layer_id)
                .ok_or("no active layer")?;
            doc.ungroup_layer(tid);
        }
        "layer_comp_capture" => {
            let cname = p_str(p, "name", "Comp 1").to_string();
            doc.capture_layer_comp(cname, "", true, true, true);
        }
        "layer_comp_apply" => {
            let cname = p_str(p, "name", "");
            if !cname.is_empty() {
                doc.apply_layer_comp_by_name(cname);
            } else {
                let cid = p_i32(p, "id", 1).max(1) as u64;
                doc.apply_layer_comp(cid);
            }
        }
        "timeline_add_frame" => {
            let delay = p_i32(p, "delayMs", 100).max(20) as u32;
            doc.add_animation_frame(delay);
        }
        "select_and_mask" => {
            let params = russet_imaging::SelectAndMaskParams {
                edge_radius: p_f64(p, "edgeRadius", 2.0) as f32,
                smooth: p_f64(p, "smooth", 2.0) as f32,
                feather: p_f64(p, "feather", 1.0) as f32,
                contrast: p_f64(p, "contrast", 10.0) as f32,
                shift_edge: p_f64(p, "shiftEdge", 0.0) as f32,
                decontaminate_colors: p
                    .get("decontaminate")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                decontaminate_amount: p_f64(p, "decontaminateAmount", 50.0) as f32,
            };
            let flat = russet_imaging::composite_document(doc).map_err(|e| e.to_string())?;
            let sel = doc
                .selection
                .as_deref()
                .cloned()
                .unwrap_or_else(|| russet_core::SelectionMask::full(doc.width, doc.height));
            let (refined, _) = russet_imaging::refine_select_and_mask(&flat, &sel, &params);
            doc.selection = Some(Arc::new(refined));
        }
        "automate_photomerge" => {
            let imgs: Vec<Surface> = doc
                .layers
                .iter()
                .filter(|l| l.visible)
                .filter_map(|l| l.raster_surface().cloned())
                .collect();
            let stitched = russet_imaging::photomerge_panorama(&imgs).map_err(|e| e.to_string())?;
            doc.add_raster_layer("Photomerge Panorama", stitched, None);
        }
        "automate_hdr_merge" => {
            let imgs: Vec<Surface> = doc
                .layers
                .iter()
                .filter(|l| l.visible)
                .filter_map(|l| l.raster_surface().cloned())
                .collect();
            let hdr = russet_imaging::merge_to_hdr_pro(
                &imgs,
                p_f64(p, "gamma", 1.0) as f32,
                p_f64(p, "detail", 0.2) as f32,
            )
            .map_err(|e| e.to_string())?;
            doc.add_raster_layer("HDR Pro Merged", hdr, None);
        }
        "automate_focus_stack" => {
            let imgs: Vec<Surface> = doc
                .layers
                .iter()
                .filter(|l| l.visible)
                .filter_map(|l| l.raster_surface().cloned())
                .collect();
            let stacked = russet_imaging::focus_stack_blend(&imgs).map_err(|e| e.to_string())?;
            doc.add_raster_layer("Focus Stacked", stacked, None);
        }
        "automate_contact_sheet" => {
            let imgs: Vec<Surface> = doc
                .layers
                .iter()
                .filter_map(|l| l.raster_surface().cloned())
                .collect();
            let cols = p_i32(p, "cols", 2).max(1) as u32;
            let rows = p_i32(p, "rows", 2).max(1) as u32;
            let sheet = russet_imaging::generate_contact_sheet(
                &imgs,
                doc.width,
                doc.height,
                cols,
                rows,
                16,
                [255, 255, 255, 255],
            );
            doc.add_raster_layer("Contact Sheet II", sheet, None);
        }
        other => {
            return crate::commands_wave_p1::try_execute_wave_p1(other, doc, layer_id, p);
        }
    }
    Ok(true)
}
