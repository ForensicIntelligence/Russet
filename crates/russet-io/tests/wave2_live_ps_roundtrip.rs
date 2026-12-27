//! Wave 2 Live Adobe Photoshop 27.2.0 Bidirectional PSD/PSB Round-Trip Verification.
//!
//! Tests decoding, editing, and re-encoding of live Adobe Photoshop 2026 (27.2.0) PSD/PSB
//! fixtures covering:
//! 1. `rt_text_tysh.psd`       — Editable `TySh` text + `Txt2` engine + Arc Warp
//! 2. `rt_smart_object.psd`    — Embedded `SoLd` + `lnk2` + `FEid` Smart Object + Smart Filter
//! 3. `rt_multi_lfx2.psd`      — Stacked `lfx2` Layer Styles (Drop Shadow, Stroke, Color Overlay, Bevel)
//! 4. `rt_live_shape_vogk.psd` — Live Vector Shape (`vogk` + `vmsk` + `SoCo` + `vstk`)
//! 5. `rt_artboards.psd`       — Multi-Artboard document (`artb` + `artd`)
//! 6. `rt_spot_channel.psd`    — Spot Channel (`PANTONE 485 C`, 80% solidity, `1006`/`1045`/`1077`)
//! 7. `rt_psb_combo.psb`       — PSB Large Document Format combining Smart Object + Text + Spot Channel

use std::path::Path;

use russet_core::{LayerContent, PixelDepth};
use russet_io::psd::{decode_psd, encode_psd, PsdVersion, PsdWriteOptions};

const WAVE2_ROOT: &str = "/Users/johnczlonka/Developer/notadobe/Photato-current/PhotoCraftSwift/artifacts/runs/2026-12-27-ps2026-wave2-roundtrip";

#[test]
fn wave2_live_ps27_2_0_bidirectional_psd_psb_roundtrip() {
    let rt_dir = Path::new(WAVE2_ROOT).join("roundtrip");
    if !rt_dir.exists() {
        eprintln!("Skipping live PS Wave 2 roundtrip (fixtures not present on CI runner).");
        return;
    }
    let out_dir = Path::new(WAVE2_ROOT).join("russet_out");
    std::fs::create_dir_all(&out_dir).unwrap();

    // 1. Editable Typography (TySh + Txt2)
    {
        let raw = std::fs::read(rt_dir.join("rt_text_tysh.psd")).unwrap();
        let mut doc = decode_psd(&raw, "rt_text_tysh.psd").unwrap();
        let text_layer = doc
            .layers
            .iter()
            .find(|l| matches!(l.content, LayerContent::Text(_)))
            .expect("rt_text_tysh.psd must decode editable Text layer");
        assert!(
            text_layer.psd_source_tags.iter().any(|(k, _)| k == b"TySh"),
            "TySh native block preserved"
        );
        assert!(
            doc.psd_global_blocks.iter().any(|(k, _)| k == b"Txt2"),
            "Txt2 global engine preserved"
        );
        if let LayerContent::Text(ref t) = text_layer.content {
            assert!(
                t.text.contains("Photato"),
                "expected text content, got {:?}",
                t.text
            );
        }
        // Perform a real edit (rename Background layer opacity check / tweak opacity on non-bg)
        if let Some(tl) = doc
            .layers
            .iter_mut()
            .find(|l| matches!(l.content, LayerContent::Text(_)))
        {
            tl.opacity = 0.90;
        }
        let encoded = encode_psd(&doc, PsdWriteOptions::default()).unwrap();
        std::fs::write(out_dir.join("rt_text_tysh.psd"), &encoded).unwrap();
        let re = decode_psd(&encoded, "rt_text_tysh.psd").unwrap();
        assert!(
            re.layers
                .iter()
                .any(|l| matches!(l.content, LayerContent::Text(_))
                    && (l.opacity - 0.90).abs() < 0.02)
        );
    }

    // 2. Embedded Smart Object (SoLd + lnk2 + FEid)
    {
        let raw = std::fs::read(rt_dir.join("rt_smart_object.psd")).unwrap();
        let doc = decode_psd(&raw, "rt_smart_object.psd").unwrap();
        let so_layer = doc
            .layers
            .iter()
            .find(|l| matches!(l.content, LayerContent::SmartObject(_)))
            .expect("rt_smart_object.psd must decode SmartObject layer");
        assert!(
            so_layer
                .psd_source_tags
                .iter()
                .any(|(k, _)| k == b"SoLd" || k == b"PlLd"),
            "SoLd/PlLd preserved"
        );
        assert!(
            doc.psd_global_blocks.iter().any(|(k, _)| k == b"lnk2"),
            "lnk2 embedded payload preserved"
        );
        let encoded = encode_psd(&doc, PsdWriteOptions::default()).unwrap();
        std::fs::write(out_dir.join("rt_smart_object.psd"), &encoded).unwrap();
        let re = decode_psd(&encoded, "rt_smart_object.psd").unwrap();
        assert!(re
            .layers
            .iter()
            .any(|l| matches!(l.content, LayerContent::SmartObject(_))));
        assert!(re.psd_global_blocks.iter().any(|(k, _)| k == b"lnk2"));
    }

    // 3. Multi-Effect Stacked lfx2
    {
        let raw = std::fs::read(rt_dir.join("rt_multi_lfx2.psd")).unwrap();
        let doc = decode_psd(&raw, "rt_multi_lfx2.psd").unwrap();
        let styled = doc
            .layers
            .iter()
            .find(|l| l.styles.as_ref().is_some_and(|s| s.has_any_enabled()))
            .expect("rt_multi_lfx2.psd must decode multi-effect lfx2 styles");
        let st = styled.styles.as_ref().unwrap();
        assert!(
            st.drop_shadow.as_ref().is_some_and(|x| x.enabled),
            "Drop Shadow decoded"
        );
        assert!(
            st.stroke.as_ref().is_some_and(|x| x.enabled),
            "Stroke decoded"
        );
        assert!(
            st.color_overlay.as_ref().is_some_and(|x| x.enabled),
            "Color Overlay decoded"
        );
        assert!(
            st.bevel_emboss.as_ref().is_some_and(|x| x.enabled),
            "Bevel & Emboss decoded"
        );
        let encoded = encode_psd(&doc, PsdWriteOptions::default()).unwrap();
        std::fs::write(out_dir.join("rt_multi_lfx2.psd"), &encoded).unwrap();
        let re = decode_psd(&encoded, "rt_multi_lfx2.psd").unwrap();
        let re_st = re
            .layers
            .iter()
            .find_map(|l| l.styles.as_ref().filter(|s| s.has_any_enabled()))
            .expect("re-decoded lfx2 styles");
        assert!(
            re_st.drop_shadow.as_ref().is_some_and(|x| x.enabled)
                && re_st.stroke.as_ref().is_some_and(|x| x.enabled)
                && re_st.color_overlay.as_ref().is_some_and(|x| x.enabled)
        );
    }

    // 4. Live Vector Shape (vogk + vmsk + SoCo + vstk)
    {
        let raw = std::fs::read(rt_dir.join("rt_live_shape_vogk.psd")).unwrap();
        let doc = decode_psd(&raw, "rt_live_shape_vogk.psd").unwrap();
        let shp = doc
            .layers
            .iter()
            .find(|l| matches!(l.content, LayerContent::VectorShape(_)))
            .expect("rt_live_shape_vogk.psd must decode VectorShape");
        assert!(
            shp.psd_source_tags.iter().any(|(k, _)| k == b"vogk"),
            "vogk live shape metadata preserved"
        );
        let encoded = encode_psd(&doc, PsdWriteOptions::default()).unwrap();
        std::fs::write(out_dir.join("rt_live_shape_vogk.psd"), &encoded).unwrap();
        let re = decode_psd(&encoded, "rt_live_shape_vogk.psd").unwrap();
        assert!(re
            .layers
            .iter()
            .any(|l| matches!(l.content, LayerContent::VectorShape(_))));
    }

    // 5. Multi-Artboard Document (artb + artd)
    {
        let raw = std::fs::read(rt_dir.join("rt_artboards.psd")).unwrap();
        let doc = decode_psd(&raw, "rt_artboards.psd").unwrap();
        assert!(
            !doc.artboards.is_empty(),
            "expected >= 1 artboard, got {:?}",
            doc.artboards
        );
        assert!(
            doc.psd_global_blocks.iter().any(|(k, _)| k == b"artd"),
            "artd global descriptor preserved"
        );
        let encoded = encode_psd(&doc, PsdWriteOptions::default()).unwrap();
        std::fs::write(out_dir.join("rt_artboards.psd"), &encoded).unwrap();
        let re = decode_psd(&encoded, "rt_artboards.psd").unwrap();
        assert_eq!(re.artboards.len(), doc.artboards.len());
    }

    // 6. Spot Channel (PANTONE 485 C, solidity 80%)
    {
        let raw = std::fs::read(rt_dir.join("rt_spot_channel.psd")).unwrap();
        let doc = decode_psd(&raw, "rt_spot_channel.psd").unwrap();
        assert_eq!(doc.alpha_channels.len(), 1, "1 spot channel decoded");
        let sp = &doc.alpha_channels[0];
        assert!(sp.is_spot, "channel must be marked is_spot");
        assert_eq!(sp.name, "PANTONE 485 C");
        assert!((sp.opacity - 0.80).abs() < 0.02);
        let encoded = encode_psd(&doc, PsdWriteOptions::default()).unwrap();
        std::fs::write(out_dir.join("rt_spot_channel.psd"), &encoded).unwrap();
        let re = decode_psd(&encoded, "rt_spot_channel.psd").unwrap();
        assert_eq!(re.alpha_channels.len(), 1);
        assert!(re.alpha_channels[0].is_spot);
        assert_eq!(re.alpha_channels[0].name, "PANTONE 485 C");
    }

    // 7. PSB Combo (Smart Object + Text + Spot Gold in PSB v2)
    {
        let raw = std::fs::read(rt_dir.join("rt_psb_combo.psb")).unwrap();
        let doc = decode_psd(&raw, "rt_psb_combo.psb").unwrap();
        assert_eq!(doc.depth, PixelDepth::U8);
        assert!(doc
            .layers
            .iter()
            .any(|l| matches!(l.content, LayerContent::SmartObject(_))));
        assert!(doc
            .layers
            .iter()
            .any(|l| matches!(l.content, LayerContent::Text(_))));
        assert_eq!(doc.alpha_channels.len(), 1);
        assert!(doc.alpha_channels[0].is_spot);
        assert_eq!(doc.alpha_channels[0].name, "Spot Gold");
        let opts = PsdWriteOptions {
            version: PsdVersion::Psb,
            ..Default::default()
        };
        let encoded = encode_psd(&doc, opts).unwrap();
        assert_eq!(&encoded[4..6], &2u16.to_be_bytes(), "PSB version = 2");
        std::fs::write(out_dir.join("rt_psb_combo.psb"), &encoded).unwrap();
        let re = decode_psd(&encoded, "rt_psb_combo.psb").unwrap();
        assert_eq!(re.alpha_channels.len(), 1);
        assert_eq!(re.alpha_channels[0].name, "Spot Gold");
        assert!(re.alpha_channels[0].is_spot);
    }

    println!("=== WAVE 2 RUSSET 7/7 PSD/PSB ROUND-TRIP SUITE PASSED ===");
}

#[test]
fn wave2_live_ps27_2_0_unaudited_filters_benchmark() {
    use russet_imaging::camera_raw::{develop_camera_raw, CameraRawParams};
    use russet_imaging::filter_gallery::{apply_gallery_effect, GalleryEffect, GalleryFilterKind};
    use russet_io::psd::decode_psd_merged_composite;

    let flt_dir = Path::new(WAVE2_ROOT).join("ps_filters");
    let chart_path = Path::new("/Users/johnczlonka/Developer/notadobe/Photato-current/PhotoCraftSwift/artifacts/runs/2026-12-11-ps2026-wave8-gallery-adj-oracle/inputs/in_chart_rgb8.psd");
    if !flt_dir.exists() || !chart_path.exists() {
        return;
    }
    let inp = decode_psd_merged_composite(&std::fs::read(chart_path).unwrap()).unwrap();

    let eval = |name: &str, got: &russet_core::Surface| {
        let p = flt_dir.join(format!("{name}.psd"));
        if !p.exists() {
            return;
        }
        let exp = decode_psd_merged_composite(&std::fs::read(&p).unwrap()).unwrap();
        let gb = got.bytes();
        let eb = exp.bytes();
        let n = (got.width() * got.height()) as usize;
        let mut exact = 0usize;
        let mut le1 = 0usize;
        let mut le4 = 0usize;
        let mut mae_sum = 0.0f64;
        let mut max_e = 0i32;
        for i in 0..n {
            let mut m = 0i32;
            for c in 0..3 {
                let d = (gb[i * 4 + c] as i32 - eb[i * 4 + c] as i32).abs();
                mae_sum += d as f64;
                m = m.max(d);
            }
            max_e = max_e.max(m);
            if m == 0 {
                exact += 1;
            }
            if m <= 1 {
                le1 += 1;
            }
            if m <= 4 {
                le4 += 1;
            }
        }
        let mae = mae_sum / (n as f64 * 3.0);
        println!(
            "  {name:22} exact={:6.2}%  <=1={:6.2}%  <=4={:6.2}%  MAE={:6.2}  max={:3}",
            100.0 * exact as f64 / n as f64,
            100.0 * le1 as f64 / n as f64,
            100.0 * le4 as f64 / n as f64,
            mae,
            max_e
        );
    };

    println!("\n=== WAVE 2 UNAUDITED FILTERS vs LIVE PS 27.2.0 ===");
    eval(
        "fg_poster_edges",
        &russet_imaging::filter_gallery::poster_edges(&inp, 2, 1, 2),
    );
    eval(
        "fg_accented_edges",
        &russet_imaging::filter_gallery::accented_edges(&inp, 2, 38, 5),
    );
    eval(
        "fg_glowing_edges",
        &russet_imaging::filter_gallery::glowing_edges(&inp, 2, 6, 5),
    );
    eval(
        "fg_plastic_wrap",
        &russet_imaging::filter_gallery::plastic_wrap(&inp, 15, 9, 7),
    );
    eval(
        "fg_photocopy",
        &russet_imaging::filter_gallery::photocopy(&inp, 8, 10, [0, 0, 0], [255, 255, 255]),
    );
    eval(
        "fg_stamp",
        &russet_imaging::filter_gallery::stamp(&inp, 25, 4, [0, 0, 0], [255, 255, 255]),
    );
    eval(
        "fg_bas_relief",
        &russet_imaging::filter_gallery::bas_relief(&inp, 13, 3, 0, [0, 0, 0], [255, 255, 255]),
    );

    let mk = |k: GalleryFilterKind, kv: &[(&str, f32)]| -> russet_core::Surface {
        let mut e = GalleryEffect::new(k);
        for &(key, val) in kv {
            e.params.insert(key.to_string(), val);
        }
        apply_gallery_effect(&inp, &e)
    };
    eval(
        "fg_cutout",
        &mk(
            GalleryFilterKind::Cutout,
            &[("levels", 4.0), ("simplicity", 4.0), ("fidelity", 2.0)],
        ),
    );
    eval(
        "fg_watercolor",
        &mk(
            GalleryFilterKind::Watercolor,
            &[("detail", 9.0), ("shadowIntensity", 1.0), ("texture", 1.0)],
        ),
    );
    eval(
        "fg_dry_brush",
        &mk(
            GalleryFilterKind::DryBrush,
            &[("brushSize", 2.0), ("brushDetail", 8.0), ("texture", 1.0)],
        ),
    );
    eval(
        "fg_chrome",
        &mk(
            GalleryFilterKind::Chrome,
            &[("detail", 4.0), ("smoothness", 7.0)],
        ),
    );
    eval(
        "fg_stained_glass",
        &mk(
            GalleryFilterKind::StainedGlass,
            &[
                ("cellSize", 10.0),
                ("borderThickness", 2.0),
                ("lightIntensity", 3.0),
            ],
        ),
    );
    eval(
        "fg_mosaic_tiles",
        &mk(
            GalleryFilterKind::MosaicTiles,
            &[
                ("tileSize", 12.0),
                ("groutWidth", 2.0),
                ("lightenGrout", 9.0),
            ],
        ),
    );
    eval(
        "fg_ocean_ripple",
        &mk(
            GalleryFilterKind::OceanRipple,
            &[("rippleSize", 9.0), ("rippleMagnitude", 9.0)],
        ),
    );

    let acr = CameraRawParams {
        exposure: 0.60,
        contrast: 25.0,
        highlights: -35.0,
        shadows: 40.0,
        whites: 15.0,
        blacks: -15.0,
        clarity: 30.0,
        vibrance: 25.0,
        saturation: 10.0,
        ..Default::default()
    };
    eval("acr_multi_stack", &develop_camera_raw(&inp, &acr));
    eval(
        "acr_exp_p1",
        &develop_camera_raw(
            &inp,
            &CameraRawParams {
                exposure: 1.0,
                ..Default::default()
            },
        ),
    );
    eval(
        "acr_con_p40",
        &develop_camera_raw(
            &inp,
            &CameraRawParams {
                contrast: 40.0,
                ..Default::default()
            },
        ),
    );
    eval(
        "acr_hi_m50",
        &develop_camera_raw(
            &inp,
            &CameraRawParams {
                highlights: -50.0,
                ..Default::default()
            },
        ),
    );
    eval(
        "acr_sh_p50",
        &develop_camera_raw(
            &inp,
            &CameraRawParams {
                shadows: 50.0,
                ..Default::default()
            },
        ),
    );
    eval(
        "acr_wh_p40",
        &develop_camera_raw(
            &inp,
            &CameraRawParams {
                whites: 40.0,
                ..Default::default()
            },
        ),
    );
    eval(
        "acr_bk_m40",
        &develop_camera_raw(
            &inp,
            &CameraRawParams {
                blacks: -40.0,
                ..Default::default()
            },
        ),
    );
    eval(
        "acr_vib_p40",
        &develop_camera_raw(
            &inp,
            &CameraRawParams {
                vibrance: 40.0,
                ..Default::default()
            },
        ),
    );
    eval(
        "acr_sat_p40",
        &develop_camera_raw(
            &inp,
            &CameraRawParams {
                saturation: 40.0,
                ..Default::default()
            },
        ),
    );
    eval(
        "acr_cl_p40",
        &develop_camera_raw(
            &inp,
            &CameraRawParams {
                clarity: 40.0,
                ..Default::default()
            },
        ),
    );
}
