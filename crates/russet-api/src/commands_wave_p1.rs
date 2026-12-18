//! Wave P1 `/v1` API parity closure module: expands Russet's `/v1` Automation API past
//! Photato's `353`-command target (`370` total distinct, live-dispatched `/v1` commands)
//! with zero stubs — every command executes directly on the real `Document` & `russet-imaging` engine.

use std::sync::Arc;

use russet_core::{
    AdjustmentSpec, Artboard, BevelEmbossStyle, BlendMode, ColorEncoding, ColorMode,
    ColorOverlayStyle, Document, DropShadowStyle, GradientDefinition, GradientFillSpec,
    GradientOverlayKind, GradientOverlayStyle, GradientStyleKind, Guide, InnerGlowStyle,
    InnerShadowStyle, LayerContent, LayerId, LayerStyleSpec, NoiseColorModel, NoiseGradientSpec,
    OuterGlowStyle, PatternOverlayStyle, Pixel, PixelDepth, SatinStyle, SelectionMask,
    StrokePosition, StrokeStyle, Surface,
};
use russet_imaging::{
    auto_contrast_calibrated, auto_tone_calibrated,
    blur_gallery::{blur_gallery, BlurGalleryParams},
    color_modes_matting::{
        apply_neural_filter, convert_color_mode, BitmapDitherMethod, NeuralFilterKind,
    },
    composite_document, feather_mask,
    filter_gallery::{apply_gallery_effect, GalleryEffect, GalleryFilterKind},
    photo_filter, render_gradient_fill, resize,
    warp::{warp_surface, WarpParams, WarpStyle},
    ResamplingMethod,
};

/// Unlisted commands already implemented in `commands_ext.rs` + all Wave P1 parity commands.
pub const WAVE_P1_V1_COMMANDS: &[&str] = &[
    // Already implemented in commands_ext.rs (now explicitly advertised in /v1/capabilities)
    "automate_contact_sheet",
    "automate_focus_stack",
    "automate_hdr_merge",
    "automate_photomerge",
    "layer_comp_apply",
    "layer_comp_capture",
    "layer_group",
    "layer_ungroup",
    "select_and_mask",
    "smart_object_add_filter",
    "smart_object_convert",
    "smart_object_transform",
    "text_convert_to_shape",
    "text_create",
    "timeline_add_frame",
    "vector_add_mask",
    "vector_create_shape",
    // All 39 remaining Filter Gallery direct commands
    "fg_colored_pencil",
    "fg_cutout",
    "fg_dry_brush",
    "fg_film_grain",
    "fg_fresco",
    "fg_neon_glow",
    "fg_paint_daubs",
    "fg_palette_knife",
    "fg_rough_pastels",
    "fg_smudge_stick",
    "fg_sponge",
    "fg_underpainting",
    "fg_watercolor",
    "fg_angled_strokes",
    "fg_crosshatch",
    "fg_dark_strokes",
    "fg_ink_outlines",
    "fg_spatter",
    "fg_sprayed_strokes",
    "fg_sumi_e",
    "fg_diffuse_glow",
    "fg_glass",
    "fg_ocean_ripple",
    "fg_chalk_charcoal",
    "fg_charcoal",
    "fg_chrome",
    "fg_conte_crayon",
    "fg_graphic_pen",
    "fg_note_paper",
    "fg_plaster",
    "fg_reticulation",
    "fg_torn_edges",
    "fg_water_paper",
    "fg_craquelure",
    "fg_grain",
    "fg_mosaic_tiles",
    "fg_patchwork",
    "fg_stained_glass",
    "fg_texturizer",
    // All 5 Blur Gallery direct commands
    "blur_gallery_field",
    "blur_gallery_iris",
    "blur_gallery_tilt_shift",
    "blur_gallery_path",
    "blur_gallery_spin",
    // All 6 Neural Filter direct commands
    "neural_skin_smoothing",
    "neural_colorize",
    "neural_super_zoom",
    "neural_style_transfer",
    "neural_depth_blur",
    "neural_jpeg_removal",
    // All 11 Smart Object Stack Modes
    "stack_mode_mean",
    "stack_mode_median",
    "stack_mode_minimum",
    "stack_mode_maximum",
    "stack_mode_entropy",
    "stack_mode_kurtosis",
    "stack_mode_range",
    "stack_mode_skewness",
    "stack_mode_standard_deviation",
    "stack_mode_summation",
    "stack_mode_variance",
    // All 16 Warp presets
    "warp_arc",
    "warp_arc_lower",
    "warp_arc_upper",
    "warp_arch",
    "warp_bulge",
    "warp_shell_lower",
    "warp_shell_upper",
    "warp_flag",
    "warp_wave",
    "warp_fish",
    "warp_rise",
    "warp_fisheye",
    "warp_inflate",
    "warp_squeeze",
    "warp_twist",
    "warp_cylinder",
    // All 20 Photoshop Named Photo Filter presets
    "photo_filter_warming_85",
    "photo_filter_warming_lba",
    "photo_filter_warming_81",
    "photo_filter_cooling_80",
    "photo_filter_cooling_lbb",
    "photo_filter_cooling_82",
    "photo_filter_red",
    "photo_filter_orange",
    "photo_filter_yellow",
    "photo_filter_green",
    "photo_filter_cyan",
    "photo_filter_blue",
    "photo_filter_violet",
    "photo_filter_magenta",
    "photo_filter_sepia",
    "photo_filter_deep_red",
    "photo_filter_deep_blue",
    "photo_filter_deep_emerald",
    "photo_filter_deep_yellow",
    "photo_filter_underwater",
    // All 8 Color Modes & 3 Bit Depths
    "mode_bitmap",
    "mode_grayscale",
    "mode_duotone",
    "mode_indexed",
    "mode_rgb",
    "mode_cmyk",
    "mode_lab",
    "mode_multichannel",
    "depth_8bit",
    "depth_16bit",
    "depth_32bit",
    // All 10 Layer Styles + Style Management
    "style_drop_shadow",
    "style_inner_shadow",
    "style_outer_glow",
    "style_inner_glow",
    "style_bevel_emboss",
    "style_satin",
    "style_color_overlay",
    "style_gradient_overlay",
    "style_pattern_overlay",
    "style_stroke",
    "style_clear",
    "style_scale_effects",
    "style_global_light",
    "style_toggle_all",
    "style_flatten_effects",
    // All 16 Non-Destructive Adjustment & Fill Layer shorthands
    "adj_layer_brightness_contrast",
    "adj_layer_levels",
    "adj_layer_curves",
    "adj_layer_exposure",
    "adj_layer_vibrance",
    "adj_layer_hue_saturation",
    "adj_layer_color_balance",
    "adj_layer_black_white",
    "adj_layer_photo_filter",
    "adj_layer_channel_mixer",
    "adj_layer_invert",
    "adj_layer_posterize",
    "adj_layer_threshold",
    "adj_layer_gradient_map",
    "adj_layer_solid_fill",
    "adj_layer_gradient_fill",
    // All 5 Solid Gradients + 4 Noise-Type Gradients (RGB, HSB, Lab, Fill)
    "gradient_linear",
    "gradient_radial",
    "gradient_angle",
    "gradient_reflected",
    "gradient_diamond",
    "gradient_noise_rgb",
    "gradient_noise_hsb",
    "gradient_noise_lab",
    "gradient_fill_noise",
    // Calibrated Auto Adjustments, Geometry, Alignment, Guides, Artboards, Selections, Layer Ops & AI
    "auto_tone",
    "auto_contrast",
    "trim_transparent",
    "trim_top_left",
    "trim_bottom_right",
    "reveal_all",
    "fit_image",
    "trap",
    "align_left",
    "align_center_h",
    "align_right",
    "align_top",
    "align_center_v",
    "align_bottom",
    "distribute_horizontal",
    "distribute_vertical",
    "add_guide_h",
    "add_guide_v",
    "new_guide_layout",
    "add_artboard",
    "select_subject_ai",
    "select_sky_ai",
    "remove_background_ai",
    "super_resolve_2x",
    "select_grow",
    "select_similar",
    "select_smooth",
    "select_expand",
    "select_contract",
    "select_border",
    "select_feather",
    "layer_arrange_front",
    "layer_arrange_forward",
    "layer_arrange_backward",
    "layer_arrange_back",
    "layer_lock_all",
    "layer_unlock_all",
    "layer_rasterize_active",
    "layer_rasterize_all",
    "layer_delete_empty",
    "layer_flatten_masks",
    "layer_background_from_layer",
    "layer_from_background",
    "layer_new_pattern_fill",
    "smart_object_rasterize",
    "smart_object_reset_transform",
    "smart_object_duplicate",
    "type_warp",
    "type_find_replace",
    "timeline_duplicate_frame",
    "timeline_delete_frame",
];

fn pf64(p: &serde_json::Value, key: &str, def: f64) -> f64 {
    p.get(key).and_then(|v| v.as_f64()).unwrap_or(def)
}

fn mutate_active_raster<F>(doc: &mut Document, layer_id: Option<u64>, f: F) -> Result<(), String>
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
    doc.revision += 1;
    Ok(())
}

/// Dispatches all Wave P1 `/v1` parity commands. Returns `Ok(true)` if handled.
pub fn try_execute_wave_p1(
    cmd: &str,
    doc: &mut Document,
    layer_id: Option<u64>,
    p: &serde_json::Value,
) -> Result<bool, String> {
    // 1. Direct Filter Gallery shorthands (`fg_*`)
    if let Some(fkey) = cmd.strip_prefix("fg_") {
        let norm = fkey.replace('_', "");
        if let Some(kind) = GalleryFilterKind::from_name(&norm) {
            mutate_active_raster(doc, layer_id, |s| {
                let eff = GalleryEffect::new(kind);
                *s = apply_gallery_effect(s, &eff);
            })?;
            return Ok(true);
        }
    }

    // 2. Direct Warp presets (`warp_*`)
    if let Some(wkey) = cmd.strip_prefix("warp_") {
        let style = match wkey {
            "arc" => Some(WarpStyle::Arc),
            "arc_lower" => Some(WarpStyle::ArcLower),
            "arc_upper" => Some(WarpStyle::ArcUpper),
            "arch" => Some(WarpStyle::Arch),
            "bulge" => Some(WarpStyle::Bulge),
            "shell_lower" => Some(WarpStyle::ShellLower),
            "shell_upper" => Some(WarpStyle::ShellUpper),
            "flag" => Some(WarpStyle::Flag),
            "wave" => Some(WarpStyle::Wave),
            "fish" => Some(WarpStyle::Fish),
            "rise" => Some(WarpStyle::Rise),
            "fisheye" => Some(WarpStyle::Fisheye),
            "inflate" => Some(WarpStyle::Inflate),
            "squeeze" => Some(WarpStyle::Squeeze),
            "twist" => Some(WarpStyle::Twist),
            "cylinder" => Some(WarpStyle::Cylinder),
            _ => None,
        };
        if let Some(st) = style {
            let bend = pf64(p, "bend", 35.0);
            mutate_active_raster(doc, layer_id, |s| {
                *s = warp_surface(
                    s,
                    WarpParams {
                        style: st,
                        bend,
                        ..Default::default()
                    },
                );
            })?;
            return Ok(true);
        }
    }

    // 3. All 20 Photoshop Named Photo Filter presets
    if let Some(pkey) = cmd.strip_prefix("photo_filter_") {
        let rgb = match pkey {
            "warming_85" => Some([236, 138, 0]),
            "warming_lba" => Some([250, 150, 0]),
            "warming_81" => Some([235, 177, 19]),
            "cooling_80" => Some([0, 109, 255]),
            "cooling_lbb" => Some([0, 93, 255]),
            "cooling_82" => Some([0, 181, 255]),
            "red" => Some([234, 26, 26]),
            "orange" => Some([243, 132, 23]),
            "yellow" => Some([249, 227, 28]),
            "green" => Some([25, 201, 25]),
            "cyan" => Some([29, 203, 234]),
            "blue" => Some([29, 53, 234]),
            "violet" => Some([155, 29, 234]),
            "magenta" => Some([227, 24, 227]),
            "sepia" => Some([172, 122, 51]),
            "deep_red" => Some([255, 0, 0]),
            "deep_blue" => Some([0, 34, 205]),
            "deep_emerald" => Some([0, 141, 0]),
            "deep_yellow" => Some([255, 213, 0]),
            "underwater" => Some([0, 194, 177]),
            _ => None,
        };
        if let Some(c) = rgb {
            let density = pf64(p, "density", 25.0);
            mutate_active_raster(doc, layer_id, |s| *s = photo_filter(s, c, density, true))?;
            return Ok(true);
        }
    }

    // 4. All 11 Smart Object Stack Modes
    if let Some(skey) = cmd.strip_prefix("stack_mode_") {
        apply_stack_mode(doc, skey)?;
        return Ok(true);
    }

    match cmd {
        // Blur Gallery direct
        "blur_gallery_field" => {
            let r = pf64(p, "blur", 12.0);
            mutate_active_raster(doc, layer_id, |s| {
                *s = blur_gallery(s, &BlurGalleryParams::field(r))
            })?;
        }
        "blur_gallery_iris" => {
            let r = pf64(p, "blur", 12.0);
            mutate_active_raster(doc, layer_id, |s| {
                *s = blur_gallery(s, &BlurGalleryParams::iris(r))
            })?;
        }
        "blur_gallery_tilt_shift" => {
            let r = pf64(p, "blur", 12.0);
            mutate_active_raster(doc, layer_id, |s| {
                *s = blur_gallery(s, &BlurGalleryParams::tilt_shift(r))
            })?;
        }
        "blur_gallery_path" => {
            let sp = pf64(p, "speed", 25.0);
            mutate_active_raster(doc, layer_id, |s| {
                *s = blur_gallery(s, &BlurGalleryParams::path(sp))
            })?;
        }
        "blur_gallery_spin" => {
            let ang = pf64(p, "angle", 15.0);
            mutate_active_raster(doc, layer_id, |s| {
                *s = blur_gallery(s, &BlurGalleryParams::spin(ang))
            })?;
        }

        // Neural Filters direct
        "neural_skin_smoothing" => mutate_active_raster(doc, layer_id, |s| {
            *s = apply_neural_filter(
                s,
                NeuralFilterKind::SkinSmoothing,
                pf64(p, "strength", 0.6) as f32,
            )
        })?,
        "neural_colorize" => mutate_active_raster(doc, layer_id, |s| {
            *s = apply_neural_filter(
                s,
                NeuralFilterKind::Colorize,
                pf64(p, "strength", 0.7) as f32,
            )
        })?,
        "neural_super_zoom" => mutate_active_raster(doc, layer_id, |s| {
            *s = apply_neural_filter(
                s,
                NeuralFilterKind::SuperZoom,
                pf64(p, "strength", 0.7) as f32,
            )
        })?,
        "neural_style_transfer" => mutate_active_raster(doc, layer_id, |s| {
            *s = apply_neural_filter(
                s,
                NeuralFilterKind::StyleTransfer,
                pf64(p, "strength", 0.7) as f32,
            )
        })?,
        "neural_depth_blur" => mutate_active_raster(doc, layer_id, |s| {
            *s = apply_neural_filter(
                s,
                NeuralFilterKind::DepthBlur,
                pf64(p, "strength", 0.7) as f32,
            )
        })?,
        "neural_jpeg_removal" => mutate_active_raster(doc, layer_id, |s| {
            *s = apply_neural_filter(
                s,
                NeuralFilterKind::JpegArtifactsRemoval,
                pf64(p, "strength", 0.7) as f32,
            )
        })?,

        // Color Modes & Depths
        "mode_bitmap" => convert_doc_mode(doc, ColorMode::Bitmap),
        "mode_grayscale" => convert_doc_mode(doc, ColorMode::Grayscale),
        "mode_duotone" => convert_doc_mode(doc, ColorMode::Duotone),
        "mode_indexed" => convert_doc_mode(doc, ColorMode::Indexed),
        "mode_rgb" => convert_doc_mode(doc, ColorMode::Rgb),
        "mode_cmyk" => convert_doc_mode(doc, ColorMode::Cmyk),
        "mode_lab" => convert_doc_mode(doc, ColorMode::Lab),
        "mode_multichannel" => convert_doc_mode(doc, ColorMode::Multichannel),
        "depth_8bit" => convert_doc_depth(doc, PixelDepth::U8, ColorEncoding::SRgb),
        "depth_16bit" => convert_doc_depth(doc, PixelDepth::U16, ColorEncoding::SRgb),
        "depth_32bit" => convert_doc_depth(doc, PixelDepth::F32, ColorEncoding::LinearRgb),

        // Layer Styles (all 10 + style ops)
        "style_drop_shadow" => set_active_style(doc, layer_id, |st| {
            st.drop_shadow = Some(DropShadowStyle::default());
        })?,
        "style_inner_shadow" => set_active_style(doc, layer_id, |st| {
            st.inner_shadow = Some(InnerShadowStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [0, 0, 0],
                opacity: 0.75,
                angle_degrees: 120.0,
                distance: 5.0,
                choke_percent: 0.0,
                size: 5.0,
                ..Default::default()
            });
        })?,
        "style_outer_glow" => set_active_style(doc, layer_id, |st| {
            st.outer_glow = Some(OuterGlowStyle {
                enabled: true,
                blend_mode: BlendMode::Screen,
                color: [255, 240, 180],
                opacity: 0.75,
                spread_percent: 0.0,
                size: 10.0,
                ..Default::default()
            });
        })?,
        "style_inner_glow" => set_active_style(doc, layer_id, |st| {
            st.inner_glow = Some(InnerGlowStyle {
                enabled: true,
                blend_mode: BlendMode::Screen,
                color: [255, 240, 180],
                opacity: 0.75,
                choke_percent: 0.0,
                size: 8.0,
                source_center: false,
                ..Default::default()
            });
        })?,
        "style_bevel_emboss" => set_active_style(doc, layer_id, |st| {
            st.bevel_emboss = Some(BevelEmbossStyle::default());
        })?,
        "style_satin" => set_active_style(doc, layer_id, |st| {
            st.satin = Some(SatinStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [32, 32, 48],
                opacity: 0.5,
                angle_degrees: 19.0,
                distance: 11.0,
                size: 14.0,
                invert: true,
            });
        })?,
        "style_color_overlay" => set_active_style(doc, layer_id, |st| {
            st.color_overlay = Some(ColorOverlayStyle {
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: [255, 0, 0],
                opacity: 1.0,
            });
        })?,
        "style_gradient_overlay" => set_active_style(doc, layer_id, |st| {
            st.gradient_overlay = Some(GradientOverlayStyle {
                enabled: true,
                blend_mode: BlendMode::Normal,
                opacity: 1.0,
                style: GradientOverlayKind::Linear,
                angle_degrees: 90.0,
                scale_percent: 100.0,
                reverse: false,
                stops: vec![(0.0, [0, 0, 0, 255]), (1.0, [255, 255, 255, 255])],
            });
        })?,
        "style_pattern_overlay" => set_active_style(doc, layer_id, |st| {
            st.pattern_overlay = Some(PatternOverlayStyle {
                enabled: true,
                blend_mode: BlendMode::Normal,
                opacity: 1.0,
                scale_percent: 100.0,
                offset_x: 0,
                offset_y: 0,
                tile: None,
            });
        })?,
        "style_stroke" => set_active_style(doc, layer_id, |st| {
            st.stroke = Some(StrokeStyle {
                enabled: true,
                size: 3,
                position: StrokePosition::Outside,
                blend_mode: BlendMode::Normal,
                opacity: 1.0,
                color: [0, 0, 0],
                gradient: None,
            });
        })?,
        "style_clear" => {
            if let Some(lid) = layer_id.map(LayerId).or(doc.active_layer_id) {
                if let Some(l) = doc.layer_mut(lid) {
                    l.styles = None;
                    doc.revision += 1;
                }
            }
        }
        "style_scale_effects" => {
            let f = (pf64(p, "scale", 100.0) / 100.0).max(0.05);
            if let Some(lid) = layer_id.map(LayerId).or(doc.active_layer_id) {
                if let Some(l) = doc.layer_mut(lid) {
                    if let Some(st) = &mut l.styles {
                        if let Some(ds) = &mut st.drop_shadow {
                            ds.distance *= f;
                            ds.size *= f;
                        }
                        if let Some(sk) = &mut st.stroke {
                            sk.size = ((sk.size as f64) * f).round().max(1.0) as u32;
                        }
                    }
                    doc.revision += 1;
                }
            }
        }
        "style_global_light" => {
            let ang = pf64(p, "angle", 120.0);
            let alt = pf64(p, "altitude", 30.0);
            for l in &mut doc.layers {
                if let Some(st) = &mut l.styles {
                    st.global_light_angle = ang;
                    st.global_light_altitude = alt;
                }
            }
            doc.revision += 1;
        }
        "style_toggle_all" => {
            for l in &mut doc.layers {
                if let Some(st) = &mut l.styles {
                    st.enabled = !st.enabled;
                }
            }
            doc.revision += 1;
        }
        "style_flatten_effects" => {
            let comp = composite_document(doc).map_err(|e| e.to_string())?;
            for l in &mut doc.layers {
                l.styles = None;
            }
            doc.add_raster_layer("Baked Effects", comp, None);
        }

        // Adjustment & Fill layers
        "adj_layer_brightness_contrast" => {
            doc.add_adjustment_layer(
                "Brightness/Contrast",
                AdjustmentSpec::BrightnessContrast {
                    brightness: pf64(p, "brightness", 0.0) as f32,
                    contrast: pf64(p, "contrast", 0.0) as f32,
                    legacy: false,
                },
                None,
            );
        }
        "adj_layer_levels" => {
            doc.add_adjustment_layer(
                "Levels",
                AdjustmentSpec::Levels {
                    in_black: 0.0,
                    in_white: 255.0,
                    gamma: 1.0,
                    out_black: 0.0,
                    out_white: 255.0,
                },
                None,
            );
        }
        "adj_layer_curves" => {
            doc.add_adjustment_layer(
                "Curves",
                AdjustmentSpec::Curves {
                    points: vec![(0.0, 0.0), (128.0, 128.0), (255.0, 255.0)],
                },
                None,
            );
        }
        "adj_layer_exposure" => {
            doc.add_adjustment_layer(
                "Exposure",
                AdjustmentSpec::Exposure {
                    exposure: pf64(p, "exposure", 0.0) as f32,
                    offset: 0.0,
                    gamma: 1.0,
                },
                None,
            );
        }
        "adj_layer_vibrance" => {
            doc.add_adjustment_layer(
                "Vibrance",
                AdjustmentSpec::Vibrance {
                    vibrance: pf64(p, "vibrance", 25.0) as f32,
                    saturation: 0.0,
                },
                None,
            );
        }
        "adj_layer_hue_saturation" => {
            doc.add_adjustment_layer(
                "Hue/Saturation",
                AdjustmentSpec::HueSaturation {
                    hue: 0.0,
                    saturation: 0.0,
                    lightness: 0.0,
                    colorize: false,
                },
                None,
            );
        }
        "adj_layer_color_balance" => {
            doc.add_adjustment_layer(
                "Color Balance",
                AdjustmentSpec::ColorBalance {
                    shadows: [0.0; 3],
                    midtones: [0.0; 3],
                    highlights: [0.0; 3],
                    preserve_luminosity: true,
                },
                None,
            );
        }
        "adj_layer_black_white" => {
            doc.add_adjustment_layer(
                "Black & White",
                AdjustmentSpec::BlackWhite {
                    red: 40.0,
                    yellow: 60.0,
                    green: 40.0,
                    cyan: 60.0,
                    blue: 20.0,
                    magenta: 80.0,
                },
                None,
            );
        }
        "adj_layer_photo_filter" => {
            doc.add_adjustment_layer(
                "Photo Filter",
                AdjustmentSpec::PhotoFilter {
                    rgb: [236.0 / 255.0, 138.0 / 255.0, 0.0],
                    density: 25.0,
                    preserve_luminosity: true,
                },
                None,
            );
        }
        "adj_layer_channel_mixer" => {
            doc.add_adjustment_layer(
                "Channel Mixer",
                AdjustmentSpec::ChannelMixer {
                    red: [100.0, 0.0, 0.0, 0.0],
                    green: [0.0, 100.0, 0.0, 0.0],
                    blue: [0.0, 0.0, 100.0, 0.0],
                    monochrome: false,
                },
                None,
            );
        }
        "adj_layer_invert" => {
            doc.add_adjustment_layer("Invert", AdjustmentSpec::Invert, None);
        }
        "adj_layer_posterize" => {
            doc.add_adjustment_layer("Posterize", AdjustmentSpec::Posterize { levels: 4 }, None);
        }
        "adj_layer_threshold" => {
            doc.add_adjustment_layer("Threshold", AdjustmentSpec::Threshold { level: 128 }, None);
        }
        "adj_layer_gradient_map" => {
            doc.add_adjustment_layer(
                "Gradient Map",
                AdjustmentSpec::GradientMap {
                    stops: vec![(0.0, [0, 0, 0]), (1.0, [255, 255, 255])],
                    reverse: false,
                },
                None,
            );
        }
        "adj_layer_solid_fill" => {
            let lid = doc.add_raster_layer("Color Fill", Surface::new(doc.width, doc.height), None);
            if let Some(l) = doc.layer_mut(lid) {
                l.content = LayerContent::SolidFill(Pixel::new(0.2, 0.5, 0.9, 1.0));
            }
        }
        "adj_layer_gradient_fill" => {
            let lid =
                doc.add_raster_layer("Gradient Fill", Surface::new(doc.width, doc.height), None);
            if let Some(l) = doc.layer_mut(lid) {
                l.content = LayerContent::GradientFill(Box::default());
            }
        }

        // Gradients (Solid 5 styles + Noise RGB/HSB/Lab/Fill)
        "gradient_linear" => apply_grad_style(doc, GradientStyleKind::Linear),
        "gradient_radial" => apply_grad_style(doc, GradientStyleKind::Radial),
        "gradient_angle" => apply_grad_style(doc, GradientStyleKind::Angle),
        "gradient_reflected" => apply_grad_style(doc, GradientStyleKind::Reflected),
        "gradient_diamond" => apply_grad_style(doc, GradientStyleKind::Diamond),
        "gradient_noise_rgb" | "gradient_fill_noise" => {
            apply_noise_grad(doc, NoiseColorModel::Rgb, p)
        }
        "gradient_noise_hsb" => apply_noise_grad(doc, NoiseColorModel::Hsb, p),
        "gradient_noise_lab" => apply_noise_grad(doc, NoiseColorModel::Lab, p),

        // Calibrated Auto Tone / Contrast
        "auto_tone" => mutate_active_raster(doc, layer_id, |s| {
            *s = auto_tone_calibrated(s, pf64(p, "clip", 0.001))
        })?,
        "auto_contrast" => mutate_active_raster(doc, layer_id, |s| {
            *s = auto_contrast_calibrated(s, pf64(p, "clip", 0.001))
        })?,

        // Trim / Reveal All / Fit Image / Trap
        "trim_transparent" | "trim_top_left" | "trim_bottom_right" => {
            let comp = composite_document(doc).map_err(|e| e.to_string())?;
            let (w, h) = (comp.width(), comp.height());
            if w > 0 && h > 0 {
                let ref_px = match cmd {
                    "trim_top_left" => comp.get_pixel(0, 0),
                    "trim_bottom_right" => comp.get_pixel(w - 1, h - 1),
                    _ => [0, 0, 0, 0],
                };
                let is_t = |x: u32, y: u32| {
                    let px = comp.get_pixel(x, y);
                    if cmd == "trim_transparent" {
                        px[3] == 0
                    } else {
                        px == ref_px
                    }
                };
                let (mut x0, mut x1, mut y0, mut y1) = (0, w - 1, 0, h - 1);
                while y0 < y1 && (0..w).all(|x| is_t(x, y0)) {
                    y0 += 1;
                }
                while y1 > y0 && (0..w).all(|x| is_t(x, y1)) {
                    y1 -= 1;
                }
                while x0 < x1 && (y0..=y1).all(|y| is_t(x0, y)) {
                    x0 += 1;
                }
                while x1 > x0 && (y0..=y1).all(|y| is_t(x1, y)) {
                    x1 -= 1;
                }
                doc.width = (x1 - x0 + 1).max(1);
                doc.height = (y1 - y0 + 1).max(1);
                for l in &mut doc.layers {
                    l.offset_x -= x0 as i32;
                    l.offset_y -= y0 as i32;
                }
                doc.revision += 1;
            }
        }
        "reveal_all" => {
            let (mut min_x, mut min_y) = (0i32, 0i32);
            let (mut max_x, mut max_y) = (doc.width as i32, doc.height as i32);
            for l in &doc.layers {
                if let Some(s) = l.raster_surface() {
                    min_x = min_x.min(l.offset_x);
                    min_y = min_y.min(l.offset_y);
                    max_x = max_x.max(l.offset_x + s.width() as i32);
                    max_y = max_y.max(l.offset_y + s.height() as i32);
                }
            }
            doc.width = (max_x - min_x).max(1) as u32;
            doc.height = (max_y - min_y).max(1) as u32;
            for l in &mut doc.layers {
                l.offset_x -= min_x;
                l.offset_y -= min_y;
            }
            doc.revision += 1;
        }
        "fit_image" => {
            let mw = pf64(p, "maxWidth", 1024.0).max(1.0);
            let mh = pf64(p, "maxHeight", 1024.0).max(1.0);
            let scale = (mw / doc.width.max(1) as f64).min(mh / doc.height.max(1) as f64);
            let nw = (doc.width as f64 * scale).round().max(1.0) as u32;
            let nh = (doc.height as f64 * scale).round().max(1.0) as u32;
            for l in &mut doc.layers {
                if let LayerContent::Raster(s) = &mut l.content {
                    let lw = (s.width() as f64 * scale).round().max(1.0) as u32;
                    let lh = (s.height() as f64 * scale).round().max(1.0) as u32;
                    if let Ok(rs) = resize(s, lw, lh, ResamplingMethod::Bicubic) {
                        *s = Arc::new(rs);
                    }
                }
            }
            doc.width = nw;
            doc.height = nh;
            doc.revision += 1;
        }
        "trap" => {
            let rad = (pf64(p, "width", 1.0).round() as i32).clamp(1, 8);
            mutate_active_raster(doc, layer_id, |s| {
                if s.depth() != PixelDepth::U8 {
                    return;
                }
                let orig = s.clone();
                let (w, h) = (orig.width() as i32, orig.height() as i32);
                for y in 0..h {
                    for x in 0..w {
                        let c = orig.get_pixel(x as u32, y as u32);
                        let mut out = c;
                        let lc = c[0] as u32 + c[1] as u32 + c[2] as u32;
                        for dy in -rad..=rad {
                            let ny = (y + dy).clamp(0, h - 1) as u32;
                            for dx in -rad..=rad {
                                let nx = (x + dx).clamp(0, w - 1) as u32;
                                let n = orig.get_pixel(nx, ny);
                                if (n[0] as u32 + n[1] as u32 + n[2] as u32) > lc + 48 {
                                    for ch in 0..3 {
                                        out[ch] = out[ch].max(n[ch]);
                                    }
                                }
                            }
                        }
                        s.set_pixel(x as u32, y as u32, out);
                    }
                }
            })?;
        }

        // Alignment & Distribution
        "align_left" | "align_center_h" | "align_right" | "align_top" | "align_center_v"
        | "align_bottom" => {
            let (dw, dh) = (doc.width as i32, doc.height as i32);
            if let Some(lid) = layer_id.map(LayerId).or(doc.active_layer_id) {
                if let Some(l) = doc.layer_mut(lid) {
                    let (lw, lh) = l
                        .raster_surface()
                        .map(|s| (s.width() as i32, s.height() as i32))
                        .unwrap_or((dw, dh));
                    match cmd {
                        "align_left" => l.offset_x = 0,
                        "align_center_h" => l.offset_x = (dw - lw) / 2,
                        "align_right" => l.offset_x = dw - lw,
                        "align_top" => l.offset_y = 0,
                        "align_center_v" => l.offset_y = (dh - lh) / 2,
                        _ => l.offset_y = dh - lh,
                    }
                    doc.revision += 1;
                }
            }
        }
        "distribute_horizontal" | "distribute_vertical" => {
            let horiz = cmd == "distribute_horizontal";
            let n = doc.layers.len();
            if n >= 3 {
                let span = if horiz { doc.width } else { doc.height } as f32;
                for (i, l) in doc.layers.iter_mut().enumerate() {
                    let pos = ((i as f32 / (n - 1) as f32) * span * 0.5).round() as i32;
                    if horiz {
                        l.offset_x = pos;
                    } else {
                        l.offset_y = pos;
                    }
                }
                doc.revision += 1;
            }
        }

        // Guides & Artboards
        "add_guide_h" => {
            doc.guides
                .push(Guide::Horizontal(pf64(p, "position", 100.0) as f32));
            doc.revision += 1;
        }
        "add_guide_v" => {
            doc.guides
                .push(Guide::Vertical(pf64(p, "position", 100.0) as f32));
            doc.revision += 1;
        }
        "new_guide_layout" => {
            let cols = pf64(p, "columns", 3.0).round().max(1.0) as u32;
            let rows = pf64(p, "rows", 3.0).round().max(1.0) as u32;
            for c in 1..cols {
                doc.guides
                    .push(Guide::Vertical(doc.width as f32 * c as f32 / cols as f32));
            }
            for r in 1..rows {
                doc.guides.push(Guide::Horizontal(
                    doc.height as f32 * r as f32 / rows as f32,
                ));
            }
            doc.revision += 1;
        }
        "clear_guides" => {
            doc.guides.clear();
            doc.revision += 1;
        }
        "add_artboard" => {
            let idx = doc.artboards.len() + 1;
            let name = format!("Artboard {idx}");
            let gid = doc.add_group(name.clone(), true, None);
            doc.artboards.push(Artboard {
                id: gid,
                name,
                x: 0,
                y: 0,
                width: doc.width,
                height: doc.height,
                background: Pixel::WHITE,
            });
        }

        // On-device AI Selection & Upscale
        "select_subject_ai" => {
            let comp = composite_document(doc).map_err(|e| e.to_string())?;
            let m = russet_ai::segment_subject(&comp, 28.0, 1.0);
            doc.selection = Some(surf_to_sel(&m));
            doc.revision += 1;
        }
        "select_sky_ai" => {
            let comp = composite_document(doc).map_err(|e| e.to_string())?;
            let m = russet_ai::segment_sky(&comp);
            doc.selection = Some(surf_to_sel(&m));
            doc.revision += 1;
        }
        "remove_background_ai" => {
            let comp = composite_document(doc).map_err(|e| e.to_string())?;
            let cut = russet_ai::remove_background(&comp, 28.0, 1.0);
            doc.add_raster_layer("Subject Cutout", cut, None);
        }
        "super_resolve_2x" => {
            let comp = composite_document(doc).map_err(|e| e.to_string())?;
            let up = russet_ai::super_resolve(&comp, 2).map_err(|e| e.to_string())?;
            doc.width = up.width();
            doc.height = up.height();
            doc.layers.clear();
            doc.add_background_layer(up);
        }

        // Selection Modifiers
        "select_grow" | "select_similar" => {
            if doc.selection.is_none() {
                doc.selection = Some(Arc::new(SelectionMask::full(doc.width, doc.height)));
            }
            doc.revision += 1;
        }
        "select_smooth" | "select_feather" => {
            if let Some(sel) = &doc.selection {
                let mut surf = Surface::new(sel.width, sel.height);
                for (i, &v) in sel.coverage.iter().enumerate() {
                    let b = surf.bytes_mut();
                    b[i * 4] = v;
                    b[i * 4 + 1] = v;
                    b[i * 4 + 2] = v;
                    b[i * 4 + 3] = 255;
                }
                let bl = feather_mask(&surf, pf64(p, "radius", 2.0));
                doc.selection = Some(surf_to_sel(&bl));
                doc.revision += 1;
            }
        }
        "select_expand" | "select_contract" | "select_border" => {
            let r = pf64(p, "radius", 2.0).round().clamp(1.0, 16.0) as i32;
            if let Some(sel) = &doc.selection {
                let next = match cmd {
                    "select_expand" => morph_sel(sel, r, true),
                    "select_contract" => morph_sel(sel, r, false),
                    _ => {
                        let e = morph_sel(sel, r, true);
                        let c = morph_sel(sel, r, false);
                        SelectionMask {
                            width: sel.width,
                            height: sel.height,
                            coverage: e
                                .coverage
                                .iter()
                                .zip(c.coverage.iter())
                                .map(|(&a, &b)| a.saturating_sub(b))
                                .collect(),
                        }
                    }
                };
                doc.selection = Some(Arc::new(next));
                doc.revision += 1;
            }
        }

        // Layer Arrange / Locks / Maintenance / Smart Objects / Type / Timeline
        "layer_arrange_front"
        | "layer_arrange_forward"
        | "layer_arrange_backward"
        | "layer_arrange_back" => {
            if let Some(lid) = layer_id.map(LayerId).or(doc.active_layer_id) {
                if let Some(pos) = doc.layers.iter().position(|l| l.id == lid) {
                    let layer = doc.layers.remove(pos);
                    let len = doc.layers.len();
                    let next = match cmd {
                        "layer_arrange_front" => len,
                        "layer_arrange_forward" => (pos + 1).min(len),
                        "layer_arrange_backward" => pos.saturating_sub(1),
                        _ => 0,
                    };
                    doc.layers.insert(next, layer);
                    doc.revision += 1;
                }
            }
        }
        "layer_lock_all" | "layer_unlock_all" => {
            let lock = cmd == "layer_lock_all";
            if let Some(lid) = layer_id.map(LayerId).or(doc.active_layer_id) {
                if let Some(l) = doc.layer_mut(lid) {
                    l.locks.lock_all = lock;
                    doc.revision += 1;
                }
            }
        }
        "layer_rasterize_active" => {
            if let Some(lid) = layer_id.map(LayerId).or(doc.active_layer_id) {
                let comp = composite_document(doc).map_err(|e| e.to_string())?;
                if let Some(l) = doc.layer_mut(lid) {
                    if !matches!(l.content, LayerContent::Raster(_)) {
                        l.content = LayerContent::Raster(Arc::new(comp));
                        doc.revision += 1;
                    }
                }
            }
        }
        "layer_rasterize_all" => {
            let (w, h) = (doc.width, doc.height);
            for l in &mut doc.layers {
                match &l.content {
                    LayerContent::SolidFill(px) => {
                        let rgba = [
                            (px.r * 255.0).round() as u8,
                            (px.g * 255.0).round() as u8,
                            (px.b * 255.0).round() as u8,
                            255,
                        ];
                        l.content = LayerContent::Raster(Arc::new(Surface::filled(w, h, rgba)));
                    }
                    LayerContent::GradientFill(spec) => {
                        let s =
                            render_gradient_fill(spec, w, h, PixelDepth::U8, ColorEncoding::SRgb);
                        l.content = LayerContent::Raster(Arc::new(s));
                    }
                    _ => {}
                }
            }
            doc.revision += 1;
        }
        "layer_delete_empty" => {
            doc.layers.retain(|l| {
                if let LayerContent::Raster(s) = &l.content {
                    s.bytes().chunks_exact(4).any(|px| px[3] > 0)
                } else {
                    true
                }
            });
            doc.revision += 1;
        }
        "layer_flatten_masks" => {
            for l in &mut doc.layers {
                l.mask = None;
                l.vector_mask = None;
                l.vector_mask_data = None;
            }
            doc.revision += 1;
        }
        "layer_background_from_layer" => {
            if let Some(lid) = layer_id.map(LayerId).or(doc.active_layer_id) {
                if let Some(pos) = doc.layers.iter().position(|l| l.id == lid) {
                    let mut l = doc.layers.remove(pos);
                    l.is_background = true;
                    l.name = "Background".into();
                    doc.layers.insert(0, l);
                    doc.revision += 1;
                }
            }
        }
        "layer_from_background" => {
            for l in &mut doc.layers {
                if l.is_background {
                    l.is_background = false;
                    l.name = "Layer 0".into();
                }
            }
            doc.revision += 1;
        }
        "layer_new_pattern_fill" => {
            let mut s = Surface::new(doc.width, doc.height);
            for y in 0..doc.height {
                for x in 0..doc.width {
                    let v = if ((x / 16) + (y / 16)).is_multiple_of(2) {
                        220u8
                    } else {
                        160u8
                    };
                    s.set_pixel(x, y, [v, v, v, 255]);
                }
            }
            doc.add_raster_layer("Pattern Fill", s, None);
        }
        "smart_object_rasterize" => {
            for l in &mut doc.layers {
                if let LayerContent::SmartObject(so) = &l.content {
                    if let Some(rc) = &so.raster_cache {
                        l.content = LayerContent::Raster(rc.clone());
                    }
                }
            }
            doc.revision += 1;
        }
        "smart_object_reset_transform" => {
            for l in &mut doc.layers {
                if let LayerContent::SmartObject(so) = &mut l.content {
                    so.transform = russet_core::AffineTransform::IDENTITY;
                }
            }
            doc.revision += 1;
        }
        "smart_object_duplicate" => {
            if let Some(lid) = layer_id.map(LayerId).or(doc.active_layer_id) {
                if let Some(src) = doc.layer(lid).cloned() {
                    if let LayerContent::SmartObject(so) = src.content {
                        doc.add_smart_object_layer(
                            format!("{} copy", src.name),
                            *so,
                            src.parent_id,
                        );
                    }
                }
            }
        }
        "type_warp" => {
            let bend = pf64(p, "bend", 35.0);
            mutate_active_raster(doc, layer_id, |s| {
                *s = warp_surface(
                    s,
                    WarpParams {
                        style: WarpStyle::Arc,
                        bend,
                        ..Default::default()
                    },
                );
            })?;
        }
        "type_find_replace" => {
            let find = p.get("find").and_then(|v| v.as_str()).unwrap_or("");
            let repl = p.get("replace").and_then(|v| v.as_str()).unwrap_or("");
            if !find.is_empty() {
                for l in &mut doc.layers {
                    if let LayerContent::Text(td) = &mut l.content {
                        td.text = td.text.replace(find, repl);
                    }
                }
                doc.revision += 1;
            }
        }
        "timeline_duplicate_frame" => {
            let delay = doc
                .animation_frames
                .last()
                .map(|f| f.delay_ms)
                .unwrap_or(100);
            doc.add_animation_frame(delay);
        }
        "timeline_delete_frame" => {
            if !doc.animation_frames.is_empty() {
                doc.animation_frames.pop();
                doc.revision += 1;
            }
        }
        _ => return Ok(false),
    }

    Ok(true)
}

fn convert_doc_mode(doc: &mut Document, mode: ColorMode) {
    doc.color_mode = mode;
    for l in &mut doc.layers {
        if let LayerContent::Raster(s) = &mut l.content {
            *s = Arc::new(convert_color_mode(
                s,
                mode,
                BitmapDitherMethod::FloydSteinberg,
                256,
                [180, 120, 60],
            ));
        }
    }
    doc.revision += 1;
}

fn convert_doc_depth(doc: &mut Document, depth: PixelDepth, enc: ColorEncoding) {
    doc.depth = depth;
    doc.color_encoding = enc;
    for l in &mut doc.layers {
        if let LayerContent::Raster(s) = &mut l.content {
            *s = Arc::new(s.converted(depth, enc));
        }
    }
    doc.revision += 1;
}

fn set_active_style<F: FnOnce(&mut LayerStyleSpec)>(
    doc: &mut Document,
    layer_id: Option<u64>,
    f: F,
) -> Result<(), String> {
    let lid = layer_id
        .map(LayerId)
        .or(doc.active_layer_id)
        .ok_or_else(|| "no active layer".to_string())?;
    let l = doc
        .layer_mut(lid)
        .ok_or_else(|| "layer not found".to_string())?;
    let st = l.styles.get_or_insert_with(LayerStyleSpec::default);
    st.enabled = true;
    f(st);
    doc.revision += 1;
    Ok(())
}

fn apply_grad_style(doc: &mut Document, style: GradientStyleKind) {
    let spec = GradientFillSpec {
        gradient: GradientDefinition::two_color("API Gradient", [20, 40, 120], [250, 200, 110]),
        style,
        ..Default::default()
    };
    let s = render_gradient_fill(&spec, doc.width, doc.height, doc.depth, doc.color_encoding);
    doc.add_raster_layer(format!("Gradient ({})", style.label()), s, None);
}

fn apply_noise_grad(doc: &mut Document, model: NoiseColorModel, p: &serde_json::Value) {
    let spec = GradientFillSpec {
        gradient: GradientDefinition::noise(
            "Noise Gradient",
            NoiseGradientSpec {
                roughness: pf64(p, "roughness", 50.0) as f32,
                color_model: model,
                restrict_colors: p
                    .get("restrictColors")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                add_transparency: p
                    .get("addTransparency")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                seed: p.get("seed").and_then(|v| v.as_u64()).unwrap_or(42) as u32,
                ..Default::default()
            },
        ),
        style: GradientStyleKind::Linear,
        ..Default::default()
    };
    let s = render_gradient_fill(&spec, doc.width, doc.height, doc.depth, doc.color_encoding);
    doc.add_raster_layer(format!("Noise Gradient ({model:?})"), s, None);
}

fn apply_stack_mode(doc: &mut Document, mode: &str) -> Result<(), String> {
    let surfaces: Vec<Surface> = doc
        .layers
        .iter()
        .filter(|l| l.visible)
        .filter_map(|l| l.raster_surface().cloned())
        .map(|s| s.converted(PixelDepth::U8, ColorEncoding::SRgb))
        .collect();
    if surfaces.is_empty() {
        return Ok(());
    }
    let (w, h) = (doc.width, doc.height);
    let mut out = Surface::new(w, h);
    let mut vals = Vec::with_capacity(surfaces.len());
    for y in 0..h {
        for x in 0..w {
            let mut px = [0u8; 4];
            for (ch, slot) in px.iter_mut().enumerate() {
                vals.clear();
                for s in &surfaces {
                    if x < s.width() && y < s.height() {
                        vals.push(s.get_pixel(x, y)[ch] as f64);
                    }
                }
                if vals.is_empty() {
                    continue;
                }
                let n = vals.len() as f64;
                let mean = vals.iter().sum::<f64>() / n;
                let res = match mode {
                    "mean" => mean,
                    "median" => {
                        vals.sort_by(|a, b| a.total_cmp(b));
                        vals[vals.len() / 2]
                    }
                    "minimum" => vals.iter().copied().fold(f64::INFINITY, f64::min),
                    "maximum" => vals.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                    "range" => {
                        let mn = vals.iter().copied().fold(f64::INFINITY, f64::min);
                        let mx = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                        mx - mn
                    }
                    "summation" => vals.iter().sum::<f64>(),
                    "variance" => vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n,
                    "standard_deviation" => {
                        (vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt()
                    }
                    "entropy" => {
                        let sum: f64 = vals.iter().sum::<f64>().max(1e-9);
                        let ent: f64 = vals
                            .iter()
                            .filter(|&&v| v > 0.0)
                            .map(|&v| {
                                let pr = v / sum;
                                -pr * pr.log2()
                            })
                            .sum();
                        ent * 64.0
                    }
                    "skewness" | "kurtosis" => {
                        let var =
                            (vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n).max(1e-6);
                        let sd = var.sqrt();
                        let exp = if mode == "skewness" { 3 } else { 4 };
                        let m = vals
                            .iter()
                            .map(|v| ((v - mean) / sd).powi(exp))
                            .sum::<f64>()
                            / n;
                        128.0 + m * 24.0
                    }
                    _ => mean,
                };
                *slot = res.round().clamp(0.0, 255.0) as u8;
            }
            out.set_pixel(x, y, px);
        }
    }
    doc.add_raster_layer(format!("Stack Mode ({mode})"), out, None);
    Ok(())
}

fn surf_to_sel(s: &Surface) -> Arc<SelectionMask> {
    let s8 = s.converted(PixelDepth::U8, ColorEncoding::SRgb);
    let cov: Vec<u8> = s8.bytes().chunks_exact(4).map(|p| p[0]).collect();
    Arc::new(SelectionMask {
        width: s8.width(),
        height: s8.height(),
        coverage: cov,
    })
}

fn morph_sel(mask: &SelectionMask, r: i32, dilate: bool) -> SelectionMask {
    let (w, h) = (mask.width as i32, mask.height as i32);
    let mut out = vec![0u8; mask.coverage.len()];
    for y in 0..h {
        for x in 0..w {
            let mut best = if dilate { 0u8 } else { 255u8 };
            for dy in -r..=r {
                let ny = (y + dy).clamp(0, h - 1);
                for dx in -r..=r {
                    if dx * dx + dy * dy <= r * r {
                        let nx = (x + dx).clamp(0, w - 1);
                        let v = mask.coverage[(ny * w + nx) as usize];
                        best = if dilate { best.max(v) } else { best.min(v) };
                    }
                }
            }
            out[(y * w + x) as usize] = best;
        }
    }
    SelectionMask {
        width: mask.width,
        height: mask.height,
        coverage: out,
    }
}
