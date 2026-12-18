use std::sync::Arc;

use russet_core::*;
use russet_io::*;

#[test]
fn psd_round_trip_tysh_vmsk_vstk_sold_lfx2_lsct_and_paths() {
    let mut doc = Document::new("FullPsdRoundTrip", 128, 96);
    doc.add_background_layer(Surface::filled(128, 96, [250, 250, 250, 255]));

    // 1. Live Text (`TySh`) with Warp
    let mut td = TextLayerData::new(
        "HELLO PSD",
        "Georgia",
        36.0,
        Pixel::new(0.1, 0.2, 0.8, 1.0),
        [16.0, 24.0],
    );
    td.bold = true;
    td.italic = true;
    td.tracking = 40.0;
    td.alignment = TextAlignment::Center;
    td.warp = TextWarp {
        style: TextWarpStyle::Arc,
        bend: 35.0,
        ..Default::default()
    };
    let tid = doc.add_text_layer("Headline", td.clone(), None);
    doc.layer_mut(tid).unwrap().color_label = 3;
    doc.layer_mut(tid).unwrap().styles = Some(LayerStyleSpec {
        enabled: true,
        drop_shadow: Some(DropShadowStyle {
            enabled: true,
            distance: 8.0,
            size: 6.0,
            opacity: 0.65,
            ..Default::default()
        }),
        stroke: Some(StrokeStyle {
            enabled: true,
            size: 2,
            position: StrokePosition::Outside,
            blend_mode: BlendMode::Normal,
            opacity: 1.0,
            color: [255, 0, 0],
            gradient: None,
        }),
        ..Default::default()
    });

    // 2. Live Vector Shape (`vmsk` + `vstk`)
    let shape = VectorShapeData {
        path: VectorPath::ellipse(20.0, 20.0, 80.0, 50.0),
        fill: VectorFill::Solid(Pixel::new(0.9, 0.3, 0.2, 1.0)),
        stroke: Some(VectorStroke {
            color: Pixel::BLACK,
            width: 3.0,
            align: StrokeAlign::Inside,
            dash_pattern: vec![6.0, 3.0],
            ..Default::default()
        }),
        anti_alias: true,
    };
    doc.add_vector_shape_layer("Badge", shape, None);

    // 3. Smart Object (`SoLd`) with Transform & Smart Filters + Live Vector Mask
    let mut so =
        SmartObjectData::from_surface("badge.png", Surface::filled(64, 64, [40, 180, 90, 255]));
    so.transform =
        AffineTransform::translate(10.0, 12.0).concat(AffineTransform::scale(1.25, 1.25));
    so.add_smart_filter("Gaussian Blur", "gaussian_blur", r#"{"radius":2.5}"#);
    so.add_smart_filter(
        "Unsharp Mask",
        "unsharp_mask",
        r#"{"amount":90,"radius":1.0,"threshold":0}"#,
    );
    let so_id = doc.add_smart_object_layer("SmartBadge", so, None);
    doc.layer_mut(so_id).unwrap().vector_mask_data = Some(Arc::new(VectorMaskData::new(
        VectorPath::rect(8.0, 8.0, 100.0, 80.0),
    )));

    // 4. Closed Group (`lsct = 2`) with Adjustment Layer (`levl`)
    let gid = doc.add_group("Grade", true, None);
    doc.layer_mut(gid).unwrap().group_expanded = false;
    doc.add_adjustment_layer(
        "Levels 1",
        AdjustmentSpec::Levels {
            in_black: 0.05,
            in_white: 0.95,
            gamma: 1.1,
            out_black: 0.0,
            out_white: 1.0,
        },
        Some(gid),
    );

    // 5. Saved Path Resource (2000)
    doc.saved_paths.push((
        "Cutout Path".into(),
        VectorPath::rounded_rect(10.0, 10.0, 100.0, 70.0, 8.0),
    ));

    let bytes = encode_psd(&doc, PsdWriteOptions::default()).expect("encode PSD");
    let decoded = decode_psd(&bytes, "FullPsdRoundTrip").expect("decode PSD");

    // Verify Text (`TySh`) + `lfx2` + `lclr`
    let tlayer = decoded
        .layers
        .iter()
        .find(|l| l.name == "Headline")
        .expect("text layer");
    assert_eq!(tlayer.color_label, 3);
    if let LayerContent::Text(rt) = &tlayer.content {
        assert_eq!(rt.text, "HELLO PSD");
        assert_eq!(rt.font_family, "Georgia");
        assert!(rt.bold && rt.italic);
        assert_eq!(rt.warp.style, TextWarpStyle::Arc);
    } else {
        panic!("expected LayerContent::Text");
    }
    let fx = tlayer.styles.as_ref().expect("lfx2 styles");
    assert!(fx.drop_shadow.unwrap().enabled);
    assert_eq!(fx.stroke.as_ref().unwrap().size, 2);

    // Verify Vector Shape (`vmsk` + `vstk`)
    let vlayer = decoded
        .layers
        .iter()
        .find(|l| l.name == "Badge")
        .expect("vector layer");
    if let LayerContent::VectorShape(vs) = &vlayer.content {
        assert_eq!(vs.path.subpaths.len(), 1);
        assert_eq!(vs.path.subpaths[0].knots.len(), 4);
        assert_eq!(vs.stroke.as_ref().unwrap().align, StrokeAlign::Inside);
        assert_eq!(vs.stroke.as_ref().unwrap().dash_pattern, vec![6.0, 3.0]);
    } else {
        panic!("expected LayerContent::VectorShape");
    }

    // Verify Smart Object (`SoLd`) + Smart Filters + Vector Mask
    let slayer = decoded
        .layers
        .iter()
        .find(|l| l.name == "SmartBadge")
        .expect("smart object");
    if let LayerContent::SmartObject(rso) = &slayer.content {
        assert_eq!(rso.smart_filters.len(), 2);
        assert_eq!(rso.smart_filters[0].command, "gaussian_blur");
        assert!((rso.transform.a - 1.25).abs() < 1e-6);
    } else {
        panic!("expected LayerContent::SmartObject");
    }
    assert!(slayer.vector_mask_data.is_some());

    // Verify Closed Group (`lsct = 2`) & Levels Adjustment (`levl`)
    let glayer = decoded
        .layers
        .iter()
        .find(|l| l.name == "Grade")
        .expect("group");
    assert!(!glayer.group_expanded);
    let alayer = decoded
        .layers
        .iter()
        .find(|l| l.name == "Levels 1")
        .expect("levels");
    assert_eq!(alayer.parent_id, Some(glayer.id));
    assert!(matches!(
        alayer.content,
        LayerContent::Adjustment(AdjustmentSpec::Levels { .. })
    ));

    // Verify Saved Path Image Resource
    assert_eq!(decoded.saved_paths.len(), 1);
    assert_eq!(decoded.saved_paths[0].0, "Cutout Path");
}

#[test]
fn photato_archive_round_trip_nested_smart_doc_comps_timeline_styles_and_vectors() {
    let mut child = Document::new("NestedChild", 32, 32);
    child.add_background_layer(Surface::filled(32, 32, [10, 200, 120, 255]));
    child.add_text_layer(
        "Inner",
        TextLayerData::new("IN", "Helvetica", 16.0, Pixel::BLACK, [4.0, 4.0]),
        None,
    );

    let mut doc = Document::new("MasterArchive", 64, 64);
    let bg = doc.add_background_layer(Surface::filled(64, 64, [255, 255, 255, 255]));
    let mut so = SmartObjectData::from_document("NestedChild.psb", child, None);
    so.add_smart_filter("Blur", "gaussian_blur", r#"{"radius":1.5}"#);
    so.filter_mask = Some(Arc::new(Surface::filled(64, 64, [180, 180, 180, 255])));
    let so_id = doc.add_smart_object_layer("EmbeddedSO", so, None);
    doc.layer_mut(so_id).unwrap().styles = Some(LayerStyleSpec {
        enabled: true,
        outer_glow: Some(OuterGlowStyle {
            enabled: true,
            ..Default::default()
        }),
        ..Default::default()
    });
    doc.capture_layer_comp("HeroComp", "demo", true, true, true);
    doc.add_animation_frame(120);
    doc.layer_mut(bg).unwrap().visible = false;
    doc.add_animation_frame(180);
    doc.saved_paths
        .push(("MaskPath".into(), VectorPath::ellipse(4.0, 4.0, 56.0, 56.0)));

    let bytes = encode_photato(&doc).expect("encode .photato");
    let dec = decode_photato(&bytes).expect("decode .photato");

    assert_eq!(dec.layer_comps.len(), 1);
    assert_eq!(dec.layer_comps[0].name, "HeroComp");
    assert_eq!(dec.animation_frames.len(), 2);
    assert_eq!(dec.animation_frames[1].delay_ms, 180);
    assert_eq!(dec.saved_paths.len(), 1);

    let rso_layer = dec
        .layers
        .iter()
        .find(|l| l.name == "EmbeddedSO")
        .expect("so");
    assert!(
        rso_layer
            .styles
            .as_ref()
            .unwrap()
            .outer_glow
            .unwrap()
            .enabled
    );
    if let LayerContent::SmartObject(rso) = &rso_layer.content {
        assert_eq!(rso.smart_filters.len(), 1);
        assert!(rso.filter_mask.is_some());
        if let SmartObjectSource::EmbeddedDocument(inner) = &rso.source {
            assert_eq!(inner.layers.len(), 2);
            assert!(inner
                .layers
                .iter()
                .any(|l| matches!(l.content, LayerContent::Text(_))));
        } else {
            panic!("expected EmbeddedDocument to survive .photato round-trip");
        }
    } else {
        panic!("expected SmartObject");
    }
}

#[test]
fn animated_gif_encoder_writes_valid_multiframe_gif89a() {
    let f1 = Surface::filled(24, 24, [255, 0, 0, 255]);
    let f2 = Surface::filled(24, 24, [0, 255, 0, 255]);
    let f3 = Surface::filled(24, 24, [0, 0, 255, 255]);
    let gif_bytes = encode_animated_gif(&[(f1, 100), (f2, 120), (f3, 150)], true).expect("gif");
    assert!(gif_bytes.starts_with(b"GIF89a"));
    assert!(gif_bytes.len() > 100);
}
