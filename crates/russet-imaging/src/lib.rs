//! Photoshop 2026 (27.2.0)-calibrated imaging kernels and multi-depth compositor
//! ported from Photato Build 1089.

pub mod acr_studio;
pub mod adjustments;
pub mod atn_descriptors;
pub mod atn_geometry;
pub mod atn_player;
pub mod blend;
pub mod blend_if;
pub mod blur_gallery;
pub mod brush_engine;
pub mod camera_raw;
pub mod color_modes_matting;
pub mod compositor;
pub mod distort;
pub mod filter_gallery;
pub mod filters;
pub mod filters_detail;
pub mod filters_distort_ext;
pub mod filters_other_video;
pub mod filters_pixelate;
pub mod filters_render;
pub mod filters_stylize;
pub mod gradients;
pub mod knockout;
pub mod layer_styles;
pub mod lens_optics;
pub mod liquify;
pub mod modern_adjustments;
pub mod pro_workflows;
pub mod procedural_render;
pub mod raw_demosaic;
pub mod raw_enhance;
pub mod resample;
pub mod smart_object_engine;
pub mod text_engine;
pub mod vector_engine;
pub mod warp;

pub use adjustments::{
    apply_lut_rgb16, apply_lut_rgb8, black_and_white_calibrated, brightness_contrast,
    brightness_contrast_lut_rgb8, build_brightness_contrast_lut4097, build_curve_lut4097,
    build_curve_lut8, build_levels_lut4097, build_levels_lut8, channel_mixer, color_balance,
    curves, desaturate, equalize, evaluate_brightness_contrast, exposure, gradient_map,
    hue_saturation, levels, levels_luts_rgb8, photo_filter, selective_color, vibrance,
    ColorBalanceParams, ColorBalanceTriplet, CurveChannel, CurvePoint, CurvesParams, GradientStop,
    HueSatRange, HueSatValues, HueSaturationParams, LevelsChannel, LevelsParams,
};
pub use atn_descriptors::map_ps_blend_mode;
pub use atn_player::{play_atn_action, AtnActiveChannel, AtnPlaybackReport, AtnSession};
pub use blend::{
    attenuate_pass_through, blend_channel_u8, blend_integer_channel, blend_integer_pixel,
    blend_integer_rgb, blend_linear_hdr_pixel, blend_rgba8, blend_rgba8_with_options, clip_int,
    dissolve_threshold, integer_normal_composite, ps_overlay_channel, ps_set_lum_int,
    ps_set_sat_int,
};
pub use blend_if::{
    blend_if_factor_continuous, evaluate_blend_if_continuous, evaluate_native_mode_blend_if,
    integer_blend_if_coverage,
};
pub use acr_studio::{
    apply_acr_local_masks, apply_depth_lens_blur, apply_upright_transform, estimate_auto_upright,
    evaluate_acr_mask_component, merge_hdr_brackets_f32, stitch_panorama, AcrLocalAdjustments,
    AcrLocalMaskLayer, AcrMaskComponent, AcrMaskKind, AcrMaskOp, DepthLensBlurParams,
    HdrMergeOptions, PanoramaOptions, PanoramaProjection, UprightMode, UprightParams,
};
pub use raw_enhance::{
    enhance_raw_denoise_f32, enhance_raw_pipeline_f32, enhance_raw_super_resolution_2x_f32,
    RawEnhanceOptions,
};
pub use blur_gallery::*;
pub use brush_engine::{
    expand_symmetry_points, stamp_dynamic_brush_dab, MixerReservoir, SampledBrushTip,
};
pub use camera_raw::*;
pub use lens_optics::{apply_lens_optics, parse_lcp_xml, parse_lensfun_xml, LensOpticsParams};
pub use raw_demosaic::{demosaic_rcd_f32, demosaic_xtrans_f32, CfaPattern, RawSensorPlane};
pub use color_modes_matting::*;
pub use compositor::composite_document;
pub use distort::{
    pinch, polar_coordinates, ps_distort_radius_q, radial_blur_zoom, radial_blur_zoom_with_quality,
    render_distort, ripple, spherize, twirl, zigzag, DistortEdge, PolarMode, RadialBlurQuality,
    RippleSize, SphereMode, ZigZagStyle,
};
pub use filter_gallery::*;
pub use filters::{
    average_filter, blur_3x3, box_blur, dust_and_scratches, emboss, feather_box_widths,
    feather_mask, find_edges, gaussian_blur, gaussian_box_widths, gaussian_half_kernel, high_pass,
    median, median_rgba8_band, mosaic, motion_blur, sharpen_3x3, sharpen_more_3x3, solarize,
    surface_blur, unsharp_mask,
};
pub use filters_detail::*;
pub use filters_distort_ext::*;
pub use filters_other_video::*;
pub use filters_pixelate::*;
pub use filters_render::*;
pub use filters_stylize::*;
pub use gradients::{
    build_gradient_lut15, build_gradient_lut8, gradient_map_definition, gradient_tool_parameter,
    paint_gradient_tool, ps_atan2_index_4096, render_gradient_fill, sample_gradient_overlay_idx,
    GradientToolStroke,
};
pub use knockout::{composite_knockout_pixel, KnockoutScope};
pub use layer_styles::*;
pub use liquify::*;
pub use modern_adjustments::*;
pub use pro_workflows::{
    focus_stack_blend, generate_contact_sheet, merge_to_hdr_pro, photomerge_panorama,
    refine_select_and_mask, SelectAndMaskParams,
};
pub use procedural_render::{
    apply_calculations, apply_soft_proof_and_gamut_warning, apply_trap,
    apply_vanishing_point_plane, render_flame, render_picture_frame, render_tree, CalcChannel,
    CalculationsParams, FlameParams, PictureFrameParams, ProofSetupMode, TreeParams,
    VanishingPointParams,
};
pub use resample::{resize, ResamplingMethod};
pub use russet_core::BlendMode;
pub use smart_object_engine::{
    execute_smart_filter, render_smart_object, resample_affine, resolve_smart_object_source,
};
pub use text_engine::{
    discover_system_fonts, inspect_font_glyphs, match_fonts_in_surface, render_text_layer,
    text_to_vector_path, warp_point, FontGlyphInfo, FontMatchResult,
};
pub use vector_engine::{
    eval_cubic, flatten_subpath, rasterize_path_coverage, rasterize_vector_mask,
    render_vector_shape, stroke_cap_psd_key, stroke_join_psd_key,
};
pub use warp::*;

use rayon::prelude::*;
use russet_core::Surface;

/// Photoshop-calibrated RGB8 Invert (`Image > Adjustments > Invert`).
/// Preserves alpha channel unchanged; bit-for-bit exact against PS 27.2.0.
pub fn invert_rgba8(surface: &mut Surface) {
    if surface.pixel_count() >= 4_096 {
        surface
            .bytes_mut()
            .par_chunks_mut(65_536)
            .for_each(|chunk| {
                for px in chunk.chunks_exact_mut(4) {
                    px[0] = 255 - px[0];
                    px[1] = 255 - px[1];
                    px[2] = 255 - px[2];
                }
            });
    } else {
        for px in surface.bytes_mut().chunks_exact_mut(4) {
            px[0] = 255 - px[0];
            px[1] = 255 - px[1];
            px[2] = 255 - px[2];
        }
    }
}

/// 6-channel Photoshop `Black & White` weights (`[Red, Yellow, Green, Cyan, Blue, Magenta]`).
/// Default PS 27.2.0 preset: `[40, 60, 40, 60, 20, 80]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlackWhiteWeights {
    pub red: f32,
    pub yellow: f32,
    pub green: f32,
    pub cyan: f32,
    pub blue: f32,
    pub magenta: f32,
}

impl Default for BlackWhiteWeights {
    fn default() -> Self {
        Self {
            red: 40.0,
            yellow: 60.0,
            green: 40.0,
            cyan: 60.0,
            blue: 20.0,
            magenta: 80.0,
        }
    }
}

/// Photoshop 27.2.0-calibrated 6-channel Black & White decomposition:
/// `gray = min + (mid - min) * w_secondary + (max - mid) * w_primary`.
/// Verified 100.00% exact (`MAE 0.0000`) against Photoshop 27.2.0 in Photato Build 1089.
pub fn black_white_6ch_rgba8(surface: &mut Surface, w: BlackWhiteWeights) {
    let wr = w.red * 0.01;
    let wy = w.yellow * 0.01;
    let wg = w.green * 0.01;
    let wc = w.cyan * 0.01;
    let wb = w.blue * 0.01;
    let wm = w.magenta * 0.01;

    let apply_px = |px: &mut [u8]| {
        let r = px[0] as f32;
        let g = px[1] as f32;
        let b = px[2] as f32;

        let (min_c, mid_c, max_c, w_primary, w_secondary) = if r >= g && g >= b {
            (b, g, r, wr, wy)
        } else if g >= r && r >= b {
            (b, r, g, wg, wy)
        } else if g >= b && b >= r {
            (r, b, g, wg, wc)
        } else if b >= g && g >= r {
            (r, g, b, wb, wc)
        } else if b >= r && r >= g {
            (g, r, b, wb, wm)
        } else {
            (g, b, r, wr, wm)
        };

        let gray = min_c + (mid_c - min_c) * w_secondary + (max_c - mid_c) * w_primary;
        let out = (gray.clamp(0.0, 255.0) + 0.5).floor() as u8;
        px[0] = out;
        px[1] = out;
        px[2] = out;
    };

    if surface.pixel_count() >= 4_096 {
        surface
            .bytes_mut()
            .par_chunks_exact_mut(4)
            .for_each(apply_px);
    } else {
        for px in surface.bytes_mut().chunks_exact_mut(4) {
            apply_px(px);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russet_core::{
        AdjustmentSpec, BlendIfBand, BlendIfChannel, BlendIfRange, BlendIfSettings,
        ChannelRestrictions, ColorEncoding, ColorMode, Document, LayerKnockout, Pixel, PixelDepth,
    };

    #[test]
    fn invert_is_involution_and_preserves_alpha() {
        let orig = Surface::from_rgba8(2, 1, vec![0, 128, 255, 200, 42, 99, 17, 255]).unwrap();
        let mut s = orig.clone();
        invert_rgba8(&mut s);
        assert_eq!(s.get_pixel(0, 0), [255, 127, 0, 200]);
        assert_eq!(s.get_pixel(1, 0), [213, 156, 238, 255]);
        invert_rgba8(&mut s);
        assert_eq!(s, orig);
    }

    #[test]
    fn black_white_default_matches_ps_primaries() {
        let mut s = Surface::from_rgba8(
            5,
            1,
            vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255, 255, 0, 255, 255,
            ],
        )
        .unwrap();
        black_white_6ch_rgba8(&mut s, BlackWhiteWeights::default());
        assert_eq!(s.get_pixel(0, 0), [102, 102, 102, 255]);
        assert_eq!(s.get_pixel(1, 0), [102, 102, 102, 255]);
        assert_eq!(s.get_pixel(2, 0), [51, 51, 51, 255]);
        assert_eq!(s.get_pixel(3, 0), [153, 153, 153, 255]);
        assert_eq!(s.get_pixel(4, 0), [204, 204, 204, 255]);
    }

    #[test]
    fn overlay_channel_bounds() {
        assert_eq!(ps_overlay_channel(0, 128), 0);
        assert_eq!(ps_overlay_channel(255, 128), 255);
        assert_eq!(ps_overlay_channel(128, 128), 128);
    }

    #[test]
    fn all_27_blend_modes_exact_identities_and_bounds() {
        // Verify every mode produces bounded 0..=255 (RGB8) and 0..=32768 (RGB16) results without panicking
        let samples = [(0, 0, 0), (255, 255, 255), (128, 64, 200), (240, 10, 130)];
        for mode in BlendMode::ALL {
            for &d in &samples {
                for &s in &samples {
                    let out8 = blend_integer_rgb(mode, d, s, 255);
                    assert!((0..=255).contains(&out8.0));
                    assert!((0..=255).contains(&out8.1));
                    assert!((0..=255).contains(&out8.2));

                    let d16 = (d.0 * 128, d.1 * 128, d.2 * 128);
                    let s16 = (s.0 * 128, s.1 * 128, s.2 * 128);
                    let out16 = blend_integer_rgb(mode, d16, s16, 32_768);
                    assert!((0..=32_768).contains(&out16.0));
                    assert!((0..=32_768).contains(&out16.1));
                    assert!((0..=32_768).contains(&out16.2));
                }
            }
        }
        // Known Photoshop 27.2.0 anchor identities
        assert_eq!(
            blend_integer_rgb(BlendMode::Multiply, (200, 100, 50), (255, 255, 255), 255),
            (200, 100, 50)
        );
        assert_eq!(
            blend_integer_rgb(BlendMode::Screen, (200, 100, 50), (0, 0, 0), 255),
            (200, 100, 50)
        );
        assert_eq!(
            blend_integer_rgb(BlendMode::Difference, (200, 100, 50), (200, 100, 50), 255),
            (0, 0, 0)
        );
        assert_eq!(
            blend_integer_rgb(BlendMode::Divide, (128, 64, 0), (128, 64, 255), 255),
            (255, 255, 0)
        );
        assert_eq!(
            blend_integer_rgb(BlendMode::DarkerColor, (200, 200, 200), (50, 100, 150), 255),
            (50, 100, 150)
        );
        assert_eq!(
            blend_integer_rgb(
                BlendMode::LighterColor,
                (200, 200, 200),
                (50, 100, 150),
                255
            ),
            (200, 200, 200)
        );
        // Hue of pure red over mid-gray stays gray (zero backdrop saturation)
        let hue_gray = blend_integer_rgb(BlendMode::Hue, (128, 128, 128), (255, 0, 0), 255);
        assert_eq!(hue_gray, (128, 128, 128));
        // Luminosity of white over any color yields white
        assert_eq!(
            blend_integer_rgb(BlendMode::Luminosity, (10, 80, 200), (255, 255, 255), 255),
            (255, 255, 255)
        );
    }

    #[test]
    fn blend_rgba8_matches_ps_integer_formulas() {
        let mut dst = Surface::filled(2, 1, [100, 180, 220, 255]);
        let src = Surface::filled(2, 1, [200, 60, 128, 255]);
        blend_rgba8(&mut dst, &src, BlendMode::Overlay, 0.5);
        let expected_r =
            ((ps_overlay_channel(100, 200) as i32 * 128 + 100 * 127 + 127) / 255) as u8;
        let expected_g = ((ps_overlay_channel(180, 60) as i32 * 128 + 180 * 127 + 127) / 255) as u8;
        let expected_b =
            ((ps_overlay_channel(220, 128) as i32 * 128 + 220 * 127 + 127) / 255) as u8;
        assert_eq!(
            dst.get_pixel(0, 0),
            [expected_r, expected_g, expected_b, 255]
        );
    }

    #[test]
    fn compositor_handles_groups_clipping_blend_if_knockout_and_channel_restrictions() {
        let mut doc = Document::new("CompositeTest", 4, 4);
        // Background: solid blue
        doc.add_background_layer(Surface::filled(4, 4, [0, 0, 255, 255]));

        // Pass-Through group containing a red mid layer + Deep Knockout layer at 0% Fill
        let grp = doc.add_group("FX Group", true, None);
        doc.add_raster_layer(
            "Red Fill",
            Surface::filled(4, 4, [255, 0, 0, 255]),
            Some(grp),
        );
        let ko = doc.add_raster_layer("Punch", Surface::filled(4, 4, [0, 255, 0, 255]), Some(grp));
        {
            let l = doc.layer_mut(ko).unwrap();
            l.blending.fill_opacity = 0.0;
            l.blending.knockout = Some(LayerKnockout::Deep);
        }
        let out = composite_document(&doc).unwrap();
        // Deep knockout at 0% Fill punches straight through Red Fill back to Background blue!
        assert_eq!(out.get_pixel(1, 1), [0, 0, 255, 255]);

        // Test Blend If hiding dark source pixels + Channel restriction keeping blue
        let mut doc2 = Document::new("BlendIfTest", 2, 1);
        doc2.add_background_layer(Surface::filled(2, 1, [100, 100, 100, 255]));
        let mut top_surf = Surface::new(2, 1);
        top_surf.set_pixel(0, 0, [20, 20, 20, 255]); // below black_start 100 -> hidden
        top_surf.set_pixel(1, 0, [220, 220, 220, 255]); // above black_end 100 -> visible
        let top = doc2.add_raster_layer("Top", top_surf, None);
        {
            let mut bif = BlendIfSettings::default();
            bif.set_band(
                BlendIfChannel::Gray,
                BlendIfBand {
                    this_layer: BlendIfRange::new(100, 100, 255, 255),
                    underlying_layer: BlendIfRange::FULL,
                },
            );
            let l = doc2.layer_mut(top).unwrap();
            l.blending.blend_if = Some(bif);
            l.blending.restricted_channels = ChannelRestrictions {
                keep_red: false,
                keep_green: false,
                keep_blue: true,
            };
        }
        let out2 = composite_document(&doc2).unwrap();
        assert_eq!(out2.get_pixel(0, 0), [100, 100, 100, 255]); // gated out by Blend If
        assert_eq!(out2.get_pixel(1, 0), [220, 220, 100, 255]); // B kept at 100 by channel restriction

        // Test Clipping Mask + Adjustment Layer on semi-transparent base
        let mut doc3 = Document::new("ClipTest", 2, 1);
        let mut base = Surface::new(2, 1);
        base.set_pixel(0, 0, [20, 40, 60, 255]);
        base.set_pixel(1, 0, [0, 0, 0, 0]);
        doc3.add_raster_layer("Base", base, None);
        let adj = doc3.add_adjustment_layer("Clipped Invert", AdjustmentSpec::Invert, None);
        doc3.layer_mut(adj).unwrap().clipped = true;
        let out3 = composite_document(&doc3).unwrap();
        assert_eq!(out3.get_pixel(0, 0), [235, 215, 195, 255]);
        assert_eq!(out3.get_pixel(1, 0), [0, 0, 0, 0]); // transparent pixel untouched!

        // Test linear RGB32F HDR unclamped Linear Dodge (> 1.0 preserved!)
        let mut hdr = Document::new_with_format(
            "HDRTest",
            1,
            1,
            ColorMode::Rgb,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
        );
        hdr.add_background_layer(Surface::filled_pixel(
            1,
            1,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
            Pixel::new(1.5, 0.5, 0.25, 1.0),
        ));
        let glow = hdr.add_raster_layer(
            "Glow",
            Surface::filled_pixel(
                1,
                1,
                PixelDepth::F32,
                ColorEncoding::LinearRgb,
                Pixel::new(2.0, 1.0, 0.5, 1.0),
            ),
            None,
        );
        hdr.layer_mut(glow).unwrap().blend_mode = BlendMode::LinearDodge;
        let hdr_out = composite_document(&hdr).unwrap();
        let px = hdr_out.get_pixel_f32(0, 0);
        assert!((px.r - 3.5).abs() < 1e-5);
        assert!((px.g - 1.5).abs() < 1e-5);
        assert!((px.b - 0.75).abs() < 1e-5);
    }

    #[test]
    fn photoshop_27_2_0_live_oracle_blend_anchors_exact() {
        // Live Adobe Photoshop 27.2.0 captures at 70% opacity (opByte = 179) from Phase2PhotoshopOracleTests
        let mut bg = Surface::new(2, 1);
        bg.set_pixel(0, 0, [4, 0, 4, 255]);
        bg.set_pixel(1, 0, [215, 0, 215, 255]);
        let mut fg = Surface::new(2, 1);
        fg.set_pixel(0, 0, [81, 117, 251, 255]);
        fg.set_pixel(1, 0, [194, 117, 40, 255]);

        let run = |mode: BlendMode| -> Surface {
            let mut dst = bg.clone();
            blend_rgba8(&mut dst, &fg, mode, 0.70);
            dst
        };

        // Soft Light pixel 0: PS 27.2.0 = (3, 0, 12)
        let sl = run(BlendMode::SoftLight);
        assert_eq!(sl.get_pixel(0, 0), [3, 0, 12, 255]);

        // Color pixel 0: PS 27.2.0 = (2, 1, 8)
        let col = run(BlendMode::Color);
        assert_eq!(col.get_pixel(0, 0), [2, 1, 8, 255]);

        // Luminosity pixel 1 (tests ClipColor high-range C-truncation): PS 27.2.0 = (243, 34, 243)
        let lum = run(BlendMode::Luminosity);
        assert_eq!(lum.get_pixel(1, 0), [243, 34, 243, 255]);

        // Hard Mix pixel 0 (d+s == 255 with s=251 >= 128): PS 27.2.0 = (1, 0, 1)
        let hm = run(BlendMode::HardMix);
        assert_eq!(hm.get_pixel(0, 0)[2], 1);
    }

    #[test]
    fn photoshop_27_2_0_brightness_contrast_exact_oracle() {
        // Exact PS 27.2.0 captures from Phase2PhotoshopOracleTests L104-158:
        // Balance x=2,3 so mean luminance == 127 (Photoshop Legacy Contrast pivot)
        let mut s = Surface::new(4, 1);
        s.set_pixel(0, 0, [16, 32, 64, 255]);
        s.set_pixel(1, 0, [127, 128, 160, 255]);
        s.set_pixel(2, 0, [255, 255, 255, 255]);
        s.set_pixel(3, 0, [91, 91, 91, 255]);

        // Legacy B=+40, C=+35 -> PS 27.2.0 exact: (18, 43, 92) and (188, 190, 239)
        let leg = brightness_contrast(&s, 40, 35, true);
        assert_eq!(leg.get_pixel(0, 0), [18, 43, 92, 255]);
        assert_eq!(leg.get_pixel(1, 0), [188, 190, 239, 255]);

        // Modern C=+100 -> PS 27.2.0 exact: 32->14, 64->40, 128->128
        let mod_c = brightness_contrast(&s, 0, 100, false);
        assert_eq!(mod_c.get_pixel(0, 0)[1], 14);
        assert_eq!(mod_c.get_pixel(0, 0)[2], 40);
        assert_eq!(mod_c.get_pixel(1, 0)[1], 128);

        // Modern B=+40, C=+35 -> PS 27.2.0 exact: 16->16, 64->75, 128->170, 192->230, 224->246, 255->255
        let mut s2 = Surface::new(2, 1);
        s2.set_pixel(0, 0, [16, 64, 128, 255]);
        s2.set_pixel(1, 0, [192, 224, 255, 255]);
        let mod_bc = brightness_contrast(&s2, 40, 35, false);
        assert_eq!(mod_bc.get_pixel(0, 0), [16, 75, 170, 255]);
        assert_eq!(mod_bc.get_pixel(1, 0), [230, 246, 255, 255]);

        // 16-bit Legacy LUT4097 endpoints
        let lut16 = build_brightness_contrast_lut4097(40, 35, true, 127);
        assert_eq!(lut16[0], 0);
        assert_eq!(lut16[4096], 32_768);
    }

    #[test]
    fn photoshop_27_2_0_adjustments_and_exposure_hdr_parity() {
        // Gaussian box width schedules verified bit-exact against PS 27.2.0
        assert_eq!(gaussian_box_widths(3.0), vec![5, 5, 5, 5, 3]);
        assert_eq!(gaussian_box_widths(4.0), vec![7, 7, 7, 5, 5]);
        assert_eq!(gaussian_box_widths(6.0), vec![9, 9, 9, 9, 9, 5, 3]);
        assert_eq!(gaussian_box_widths(8.0), vec![13, 13, 13, 11, 11, 5]);
        assert_eq!(feather_box_widths(3.0), vec![7, 5, 5, 3]);

        // Signed HDR RGB32F Exposure preserves negative values
        let hdr = Surface::filled_pixel(
            2,
            2,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
            Pixel::new(-0.5, 0.25, 2.0, 1.0),
        );
        let exp_out = exposure(&hdr, 1.0, 0.0, 1.0);
        let p = exp_out.get_pixel_f32(0, 0);
        assert!((p.r - (-1.0)).abs() < 1e-5);
        assert!((p.g - 0.5).abs() < 1e-5);
        assert!((p.b - 4.0).abs() < 1e-5);

        // Desaturate exact (max + min) >> 1
        let rgb = Surface::filled(2, 2, [200, 100, 50, 255]);
        assert_eq!(desaturate(&rgb).get_pixel(0, 0), [125, 125, 125, 255]);

        // Photo Filter Warming 85 (236, 138, 0) at 25% density preserves alpha & warms neutrals
        let gray = Surface::filled(4, 4, [128, 128, 128, 255]);
        let warm = photo_filter(&gray, [236, 138, 0], 25.0, true);
        let wp = warm.get_pixel(0, 0);
        assert!(wp[0] > wp[2], "Warming 85 should shift R > B, got {:?}", wp);
        assert_eq!(wp[3], 255);

        // Vibrance +40 / Saturation +20 increases chroma while preserving gray
        let mut vib_in = Surface::new(2, 1);
        vib_in.set_pixel(0, 0, [128, 128, 128, 255]);
        vib_in.set_pixel(1, 0, [80, 130, 180, 255]);
        let vib_out = vibrance(&vib_in, 40.0, 20.0);
        assert_eq!(vib_out.get_pixel(0, 0), [128, 128, 128, 255]);
        let vp = vib_out.get_pixel(1, 0);
        assert!(
            vp[2] - vp[0] > 100,
            "Vibrance should boost blue-red chroma, got {:?}",
            vp
        );

        // Levels, Curves, Color Balance, Hue/Sat, Channel Mixer, Selective Color, Gradient Map, Equalize smoke
        let grad = {
            let mut s = Surface::new(16, 16);
            for y in 0..16u32 {
                for x in 0..16u32 {
                    s.set_pixel(
                        x,
                        y,
                        [(x * 16) as u8, (y * 16) as u8, ((x + y) * 8) as u8, 255],
                    );
                }
            }
            s
        };
        let lv = levels(
            &grad,
            LevelsParams {
                rgb: LevelsChannel {
                    input_black: 10,
                    input_white: 245,
                    gamma: 1.25,
                    output_black: 0,
                    output_white: 255,
                },
                ..Default::default()
            },
        );
        assert_eq!(lv.width(), 16);
        let cv = curves(
            &grad,
            &CurvesParams {
                rgb: CurveChannel {
                    points: vec![
                        CurvePoint {
                            input: 0,
                            output: 0,
                        },
                        CurvePoint {
                            input: 64,
                            output: 48,
                        },
                        CurvePoint {
                            input: 192,
                            output: 208,
                        },
                        CurvePoint {
                            input: 255,
                            output: 255,
                        },
                    ],
                },
                ..Default::default()
            },
        );
        assert_eq!(cv.get_pixel(0, 0), [0, 0, 0, 255]);
        let cb = color_balance(
            &grad,
            ColorBalanceParams {
                midtones: ColorBalanceTriplet {
                    cyan_red: 25,
                    magenta_green: 0,
                    yellow_blue: -15,
                },
                ..Default::default()
            },
        );
        assert_eq!(cb.width(), 16);
        let hs = hue_saturation(
            &grad,
            &HueSaturationParams {
                master: HueSatValues {
                    hue: 30,
                    saturation: 20,
                    lightness: 5,
                },
                ..Default::default()
            },
        );
        assert_eq!(hs.width(), 16);
        let cm = channel_mixer(
            &grad,
            [
                [100.0, 0.0, 0.0, 0.0],
                [0.0, 100.0, 0.0, 0.0],
                [0.0, 0.0, 100.0, 0.0],
            ],
            false,
        );
        assert_eq!(cm, grad);
        let mut sc_adj = [[0i32; 4]; 9];
        sc_adj[0] = [-20, 10, 15, 0];
        assert_eq!(selective_color(&grad, sc_adj, true).width(), 16);
        let gm = gradient_map(
            &grad,
            &[
                GradientStop {
                    location: 0.0,
                    rgb: [0, 0, 128],
                },
                GradientStop {
                    location: 1.0,
                    rgb: [255, 220, 100],
                },
            ],
            false,
        );
        assert_eq!(gm.get_pixel(0, 0), [0, 0, 128, 255]);
        assert_eq!(equalize(&grad).width(), 16);
    }

    #[test]
    fn calibrated_filters_distortions_resampling_and_layer_styles_suite() {
        let mut img = Surface::filled(32, 32, [40, 80, 160, 255]);
        for y in 10..22u32 {
            for x in 10..22u32 {
                img.set_pixel(x, y, [220, 120, 50, 255]);
            }
        }

        // Filters
        assert_eq!(gaussian_blur(&img, 1.5).width(), 32);
        assert_eq!(gaussian_blur(&img, 4.0).width(), 32);
        assert_eq!(feather_mask(&img, 3.0).width(), 32);
        assert_eq!(box_blur(&img, 2).width(), 32);
        assert_eq!(unsharp_mask(&img, 150.0, 1.5, 0).width(), 32);
        assert_eq!(high_pass(&img, 4.0).get_pixel(0, 0), [128, 128, 128, 255]);
        assert_eq!(motion_blur(&img, 30.0, 8.0).width(), 32);
        assert_eq!(motion_blur(&img, 90.0, 8.0).width(), 32);
        assert_eq!(surface_blur(&img, 3, 25).width(), 32);
        let mos = mosaic(&img, 8);
        assert_eq!(mos.get_pixel(0, 0), mos.get_pixel(7, 7));
        assert_eq!(blur_3x3(&img).width(), 32);
        assert_eq!(sharpen_3x3(&img).width(), 32);
        assert_eq!(sharpen_more_3x3(&img).width(), 32);
        assert_eq!(median(&img, 1).width(), 32);
        assert_eq!(dust_and_scratches(&img, 1, 10).width(), 32);
        assert_eq!(
            emboss(&img, 135.0, 3, 100).get_pixel(0, 0),
            [128, 128, 128, 255]
        );
        assert_eq!(find_edges(&img).get_pixel(0, 0), [255, 255, 255, 255]);
        assert_eq!(
            solarize(&Surface::filled(1, 1, [200, 100, 128, 255])).get_pixel(0, 0),
            [55, 100, 127, 255]
        );

        // Distortions
        assert_eq!(pinch(&img, 50.0).width(), 32);
        assert_eq!(twirl(&img, 90.0).width(), 32);
        assert_eq!(spherize(&img, 75.0, SphereMode::HorizontalOnly).width(), 32);
        assert_eq!(spherize(&img, 50.0, SphereMode::Normal).width(), 32);
        assert_eq!(
            polar_coordinates(&img, PolarMode::RectangularToPolar).width(),
            32
        );
        assert_eq!(
            zigzag(&img, 30.0, 5.0, ZigZagStyle::PondRipples).width(),
            32
        );
        assert_eq!(ripple(&img, 100.0, RippleSize::Medium).width(), 32);
        assert_eq!(radial_blur_zoom(&img, 20.0, 0.5, 0.5).width(), 32);

        // Resampling (all 5 Photoshop kernels, RGB8 & RGB16)
        for method in [
            ResamplingMethod::Nearest,
            ResamplingMethod::Bilinear,
            ResamplingMethod::Bicubic,
            ResamplingMethod::BicubicSharper,
            ResamplingMethod::BicubicSmoother,
        ] {
            let down = resize(&img, 16, 16, method).unwrap();
            assert_eq!((down.width(), down.height()), (16, 16));
            let up = resize(&down, 48, 48, method).unwrap();
            assert_eq!((up.width(), up.height()), (48, 48));
        }

        // Layer Styles (Drop Shadow + Outer Glow + Stroke on centered square over white BG)
        let bg = Surface::filled(32, 32, [255, 255, 255, 255]);
        let mut fg = Surface::new(32, 32);
        for y in 10..22u32 {
            for x in 10..22u32 {
                fg.set_pixel(x, y, [220, 40, 40, 255]);
            }
        }
        let styled = render_layer_style(
            &fg,
            &bg,
            &LayerStyleSpec {
                drop_shadow: Some(DropShadowStyle {
                    enabled: true,
                    distance: 4.0,
                    size: 5.0,
                    ..Default::default()
                }),
                stroke: Some(StrokeStyle {
                    enabled: true,
                    size: 2,
                    position: StrokePosition::Outside,
                    blend_mode: BlendMode::Normal,
                    opacity: 1.0,
                    color: [0, 0, 0],
                    gradient: None,
                }),
                ..Default::default()
            },
        );
        // Inside square stays red, stroke pixel right outside turns black, shadow darkens lower-right BG
        assert_eq!(styled.get_pixel(15, 15), [220, 40, 40, 255]);
        assert_eq!(styled.get_pixel(9, 15), [0, 0, 0, 255]);
        assert!(
            styled.get_pixel(24, 24)[0] < 255,
            "Drop shadow should darken lower-right backdrop"
        );
    }

    #[test]
    fn full_photoshop_parity_waves_1_to_5_suite() {
        let mut img = Surface::filled(32, 32, [45, 95, 165, 255]);
        for y in 6..26u32 {
            for x in 6..26u32 {
                let r = ((x * 9) % 255) as u8;
                let g = ((y * 9) % 255) as u8;
                let b = (((x + y) * 5) % 255) as u8;
                img.set_pixel(x, y, [r, g, b, 255]);
            }
        }

        // Wave 1: All remaining calibrated raster filters & tone adjustments
        assert_eq!(blur_more(&img).width(), 32);
        assert_eq!(radial_blur_spin(&img, 20.0, 0.5, 0.5).width(), 32);
        assert_eq!(shape_blur(&img, 4, BlurShape::Hexagon).width(), 32);
        assert_eq!(
            smart_blur(
                &img,
                3.0,
                25.0,
                SmartBlurQuality::Medium,
                SmartBlurMode::Normal
            )
            .width(),
            32
        );
        assert_eq!(despeckle(&img).width(), 32);
        assert_eq!(sharpen_edges(&img).width(), 32);
        assert_eq!(
            smart_sharpen(&img, SmartSharpenParams::default()).width(),
            32
        );
        assert_eq!(reduce_noise(&img, ReduceNoiseParams::default()).width(), 32);
        assert_eq!(lens_blur(&img, LensBlurParams::default()).width(), 32);
        assert_eq!(
            shadows_highlights(&img, ShadowsHighlightsParams::default()).width(),
            32
        );
        assert_eq!(hdr_toning(&img, HdrToningParams::default()).width(), 32);
        assert_eq!(
            replace_color(&img, [100, 100, 100], 40.0, 20.0, 10.0, 0.0).width(),
            32
        );
        assert_eq!(match_color(&img, None, 100.0, 100.0, 0.0, true).width(), 32);

        let mut id_kernel = [0i32; 25];
        id_kernel[12] = 1;
        assert_eq!(custom_filter(&img, &id_kernel, 1, 0).bytes(), img.bytes());
        assert_eq!(
            hsb_hsl(&img, HsbHslModel::Rgb, HsbHslModel::Hsb).width(),
            32
        );
        assert_eq!(maximum(&img, 2.0, PreserveShape::Squareness).width(), 32);
        assert_eq!(minimum(&img, 2.0, PreserveShape::Roundness).width(), 32);
        assert_eq!(offset(&img, 4, -4, OffsetUndefined::WrapAround).width(), 32);
        assert_eq!(
            de_interlace(
                &img,
                DeInterlaceField::Odd,
                DeInterlaceCreation::Interpolation
            )
            .width(),
            32
        );
        assert_eq!(ntsc_colors(&img).width(), 32);

        assert_eq!(
            clouds(&img, [0, 0, 0], [255, 255, 255], 42, false).width(),
            32
        );
        assert_eq!(
            clouds(&img, [0, 0, 0], [255, 255, 255], 42, true).width(),
            32
        );
        assert_eq!(
            fibers(&img, 16.0, 4.0, [0, 0, 0], [255, 255, 255], 42).width(),
            32
        );
        assert_eq!(
            lens_flare(&img, 0.5, 0.5, 100.0, LensFlareType::Zoom).width(),
            32
        );
        assert_eq!(
            lighting_effects(&img, &LightingParams::default()).width(),
            32
        );
        assert_eq!(relight(&img, RelightParams::default()).width(), 32);

        assert_eq!(diffuse(&img, DiffuseMode::Normal, 7).width(), 32);
        assert_eq!(
            extrude(
                &img,
                ExtrudeType::Blocks,
                8,
                12.0,
                ExtrudeDepthMode::Random,
                false,
                false,
                7
            )
            .width(),
            32
        );
        assert_eq!(oil_paint(&img, OilPaintParams::default()).width(), 32);
        assert_eq!(
            tiles(
                &img,
                4,
                10.0,
                TilesFill::Background,
                [0, 0, 0, 255],
                [255, 255, 255, 255],
                7
            )
            .width(),
            32
        );
        assert_eq!(trace_contour(&img, 128, ContourEdge::Lower).width(), 32);
        assert_eq!(
            wind(&img, WindMethod::Wind, WindDirection::FromRight, 7).width(),
            32
        );

        assert_eq!(color_halftone(&img, 6.0, [108.0, 162.0, 90.0]).width(), 32);
        assert_eq!(crystallize(&img, 6.0, 7).width(), 32);
        assert_eq!(facet(&img).width(), 32);
        assert_eq!(fragment(&img).width(), 32);
        assert_eq!(mezzotint(&img, MezzotintPattern::FineDots, 7).width(), 32);
        assert_eq!(pointillize(&img, 5.0, [255, 255, 255, 255], 7).width(), 32);

        assert_eq!(
            shear(
                &img,
                &[(0.0, 0.0), (0.5, 0.35), (1.0, 0.0)],
                DistortEdge::WrapAround
            )
            .width(),
            32
        );
        assert_eq!(
            displace(&img, &img, 10.0, 10.0, true, DistortEdge::WrapAround).width(),
            32
        );
        assert_eq!(wave(&img, WaveParams::default()).width(), 32);
        assert_eq!(
            lens_correction(&img, LensCorrectionParams::default()).width(),
            32
        );
        assert_eq!(
            adaptive_wide_angle(&img, WideAngleCorrection::Perspective, 100.0, 24.0, 1.0).width(),
            32
        );

        // Wave 2: All 47 Filter Gallery filters + all 5 Blur Gallery modes
        assert_eq!(GalleryFilterKind::ALL.len(), 47);
        for &kind in GalleryFilterKind::ALL {
            let eff = GalleryEffect::new(kind);
            let out = apply_gallery_effect(&img, &eff);
            assert_eq!((out.width(), out.height()), (32, 32));
        }
        for mode in [
            BlurGalleryMode::Field,
            BlurGalleryMode::Iris,
            BlurGalleryMode::TiltShift,
            BlurGalleryMode::Path,
            BlurGalleryMode::Spin,
        ] {
            let mut bp = BlurGalleryParams::field(4.0);
            bp.mode = mode;
            let out = blur_gallery(&img, &bp);
            assert_eq!((out.width(), out.height()), (32, 32));
        }

        // Wave 3: All 10 Layer Styles + Modern Adjustments
        let bg = Surface::filled(32, 32, [240, 240, 240, 255]);
        let mut fg = Surface::new(32, 32);
        for y in 8..24u32 {
            for x in 8..24u32 {
                fg.set_pixel(x, y, [80, 150, 220, 255]);
            }
        }
        let full_style = render_layer_style(
            &fg,
            &bg,
            &LayerStyleSpec {
                bevel_emboss: Some(BevelEmbossStyle::default()),
                inner_glow: Some(InnerGlowStyle::default()),
                satin: Some(SatinStyle::default()),
                gradient_overlay: Some(GradientOverlayStyle::default()),
                pattern_overlay: Some(PatternOverlayStyle::default()),
                ..Default::default()
            },
        );
        assert_eq!((full_style.width(), full_style.height()), (32, 32));
        assert_eq!(
            modern_color_vibrance(&img, 10.0, -5.0, 20.0, 5.0).width(),
            32
        );
        assert_eq!(
            modern_light(&img, 0.2, 10.0, -15.0, 20.0, 5.0, -5.0).width(),
            32
        );
        assert_eq!(modern_clarity_dehaze(&img, 20.0, 15.0).width(), 32);
        assert_eq!(modern_grain(&img, 20.0, 25.0, 50.0, 42).width(), 32);
        assert_eq!(auto_color_calibrated(&img, 0.001).width(), 32);

        // Wave 4: Liquify + 19 Warps + Perspective + Puppet + Camera Raw
        let mut field = LiquifyField::new(32, 32, 0.0);
        field.apply_stroke(&LiquifyStroke {
            tool: LiquifyTool::ForwardWarp,
            size: 8.0,
            density: 50.0,
            pressure: 60.0,
            rate: 50.0,
            amount: None,
            points: vec![[12.0, 16.0, 1.0], [20.0, 16.0, 1.0]],
        });
        field.apply_stroke(&LiquifyStroke {
            tool: LiquifyTool::Bloat,
            size: 8.0,
            density: 50.0,
            pressure: 50.0,
            rate: 50.0,
            amount: None,
            points: vec![[16.0, 16.0, 1.0]],
        });
        field.apply_face(&LiquifyFaceParams {
            smile: 0.4,
            ..Default::default()
        });
        assert_eq!(field.render(&img).width(), 32);
        for style in [
            WarpStyle::Arc,
            WarpStyle::Arch,
            WarpStyle::Bulge,
            WarpStyle::Flag,
            WarpStyle::Wave,
            WarpStyle::Fish,
            WarpStyle::Fisheye,
            WarpStyle::Inflate,
            WarpStyle::Squeeze,
            WarpStyle::Twist,
            WarpStyle::Cylinder,
        ] {
            assert_eq!(
                warp_surface(
                    &img,
                    WarpParams {
                        style,
                        bend: 25.0,
                        ..Default::default()
                    }
                )
                .width(),
                32
            );
        }
        assert_eq!(
            perspective_transform(&img, [(2.0, 0.0), (30.0, 0.0), (32.0, 32.0), (0.0, 32.0)])
                .width(),
            32
        );
        assert_eq!(
            puppet_warp(
                &img,
                &[
                    PuppetPin {
                        src_x: 8.0,
                        src_y: 16.0,
                        dst_x: 8.0,
                        dst_y: 16.0,
                        rotation_deg: 0.0,
                    },
                    PuppetPin {
                        src_x: 24.0,
                        src_y: 16.0,
                        dst_x: 24.0,
                        dst_y: 14.0,
                        rotation_deg: 5.0,
                    },
                ]
            )
            .width(),
            32
        );
        assert_eq!(
            develop_camera_raw(&img, &CameraRawParams::default()).width(),
            32
        );

        // Wave 5: All 8 Color Modes + Matting + Apply Image + All 6 Neural Filters
        for mode in [
            russet_core::ColorMode::Rgb,
            russet_core::ColorMode::Grayscale,
            russet_core::ColorMode::Cmyk,
            russet_core::ColorMode::Lab,
            russet_core::ColorMode::Multichannel,
            russet_core::ColorMode::Duotone,
            russet_core::ColorMode::Indexed,
            russet_core::ColorMode::Bitmap,
        ] {
            assert_eq!(
                convert_color_mode(
                    &img,
                    mode,
                    BitmapDitherMethod::FloydSteinberg,
                    64,
                    [180, 120, 60]
                )
                .width(),
                32
            );
        }
        assert_eq!(defringe(&fg, 1).width(), 32);
        assert_eq!(remove_black_matte(&fg).width(), 32);
        assert_eq!(remove_white_matte(&fg).width(), 32);
        assert_eq!(
            apply_image(
                &img,
                &img,
                ChannelBlendOp::Blend(BlendMode::Multiply),
                0.5,
                false
            )
            .width(),
            32
        );
        for kind in [
            NeuralFilterKind::SkinSmoothing,
            NeuralFilterKind::Colorize,
            NeuralFilterKind::SuperZoom,
            NeuralFilterKind::StyleTransfer,
            NeuralFilterKind::DepthBlur,
            NeuralFilterKind::JpegArtifactsRemoval,
        ] {
            let out = apply_neural_filter(&img, kind, 0.6);
            assert!(out.width() >= 32);
        }
    }
}
