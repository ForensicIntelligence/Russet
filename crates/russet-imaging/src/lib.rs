//! Photoshop 2026 (27.2.0)-calibrated imaging kernels and multi-depth compositor
//! ported from Photato Build 1089.

pub mod blend;
pub mod blend_if;
pub mod compositor;
pub mod knockout;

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
pub use compositor::composite_document;
pub use knockout::{composite_knockout_pixel, KnockoutScope};
pub use russet_core::BlendMode;

use rayon::prelude::*;
use russet_core::Surface;

/// Photoshop-calibrated RGB8 Invert (`Image > Adjustments > Invert`).
/// Preserves alpha channel unchanged; bit-for-bit exact against PS 27.2.0.
pub fn invert_rgba8(surface: &mut Surface) {
    if surface.pixel_count() >= 4_096 {
        surface.bytes_mut().par_chunks_exact_mut(4).for_each(|px| {
            px[0] = 255 - px[0];
            px[1] = 255 - px[1];
            px[2] = 255 - px[2];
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
}
