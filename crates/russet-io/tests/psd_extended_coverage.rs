use russet_core::*;
use russet_io::*;

#[test]
fn psd_all_10_lfx2_layer_styles_round_trip() {
    let mut doc = Document::new("All10Styles", 48, 48);
    let lid = doc.add_raster_layer(
        "Styled",
        Surface::filled(48, 48, [100, 150, 200, 255]),
        None,
    );
    doc.layer_mut(lid).unwrap().styles = Some(LayerStyleSpec {
        enabled: true,
        global_light_angle: 135.0,
        global_light_altitude: 40.0,
        drop_shadow: Some(DropShadowStyle {
            enabled: true,
            ..Default::default()
        }),
        inner_shadow: Some(InnerShadowStyle {
            enabled: true,
            ..Default::default()
        }),
        outer_glow: Some(OuterGlowStyle {
            enabled: true,
            ..Default::default()
        }),
        inner_glow: Some(InnerGlowStyle {
            enabled: true,
            ..Default::default()
        }),
        bevel_emboss: Some(BevelEmbossStyle {
            enabled: true,
            ..Default::default()
        }),
        satin: Some(SatinStyle {
            enabled: true,
            ..Default::default()
        }),
        color_overlay: Some(ColorOverlayStyle {
            enabled: true,
            ..Default::default()
        }),
        gradient_overlay: Some(GradientOverlayStyle {
            enabled: true,
            ..Default::default()
        }),
        pattern_overlay: Some(PatternOverlayStyle {
            enabled: true,
            ..Default::default()
        }),
        stroke: Some(StrokeStyle {
            enabled: true,
            size: 4,
            ..Default::default()
        }),
        ..Default::default()
    });
    let bytes = encode_psd(&doc, PsdWriteOptions::default()).expect("encode");
    let dec = decode_psd(&bytes, "All10Styles").expect("decode");
    let fx = dec.layers[0].styles.as_ref().expect("lfx2");
    assert!(fx.drop_shadow.unwrap().enabled);
    assert!(fx.inner_shadow.unwrap().enabled);
    assert!(fx.outer_glow.unwrap().enabled);
    assert!(fx.inner_glow.unwrap().enabled);
    assert!(fx.bevel_emboss.unwrap().enabled);
    assert!(fx.satin.unwrap().enabled);
    assert!(fx.color_overlay.unwrap().enabled);
    assert!(fx.gradient_overlay.as_ref().unwrap().enabled);
    assert!(fx.pattern_overlay.as_ref().unwrap().enabled);
    assert_eq!(fx.stroke.as_ref().unwrap().size, 4);
}

#[test]
fn psd_all_adjustment_tags_round_trip() {
    let mut doc = Document::new("AllAdj", 32, 32);
    doc.add_background_layer(Surface::filled(32, 32, [128, 128, 128, 255]));
    let specs = vec![
        AdjustmentSpec::Invert,
        AdjustmentSpec::BlackWhite {
            red: 40.0,
            yellow: 60.0,
            green: 40.0,
            cyan: 60.0,
            blue: 20.0,
            magenta: 80.0,
        },
        AdjustmentSpec::BrightnessContrast {
            brightness: 15.0,
            contrast: 20.0,
            legacy: false,
        },
        AdjustmentSpec::Exposure {
            exposure: 0.5,
            offset: 0.01,
            gamma: 1.1,
        },
        AdjustmentSpec::Vibrance {
            vibrance: 30.0,
            saturation: 10.0,
        },
        AdjustmentSpec::PhotoFilter {
            rgb: [1.0, 0.5, 0.1],
            density: 0.25,
            preserve_luminosity: true,
        },
        AdjustmentSpec::Posterize { levels: 6 },
        AdjustmentSpec::Threshold { level: 120 },
        AdjustmentSpec::Levels {
            in_black: 0.05,
            in_white: 0.95,
            gamma: 1.2,
            out_black: 0.0,
            out_white: 1.0,
        },
        AdjustmentSpec::Curves {
            points: vec![(0.0, 0.0), (0.5, 0.6), (1.0, 1.0)],
        },
        AdjustmentSpec::HueSaturation {
            hue: 25.0,
            saturation: 15.0,
            lightness: -5.0,
            colorize: false,
        },
        AdjustmentSpec::ColorBalance {
            shadows: [5.0, 0.0, -5.0],
            midtones: [0.0, 2.0, 0.0],
            highlights: [-2.0, 0.0, 4.0],
            preserve_luminosity: true,
        },
        AdjustmentSpec::ChannelMixer {
            red: [1.0, 0.0, 0.0, 0.0],
            green: [0.0, 1.0, 0.0, 0.0],
            blue: [0.0, 0.0, 1.0, 0.0],
            monochrome: false,
        },
        AdjustmentSpec::GradientMap {
            stops: vec![(0.0, [0, 0, 0]), (1.0, [255, 255, 255])],
            reverse: false,
        },
    ];
    for (i, sp) in specs.iter().cloned().enumerate() {
        doc.add_adjustment_layer(format!("Adj{i}"), sp, None);
    }
    let bytes = encode_psd(&doc, PsdWriteOptions::default()).expect("encode");
    let dec = decode_psd(&bytes, "AllAdj").expect("decode");
    assert_eq!(dec.layers.len(), 1 + specs.len());
    for (i, expected) in specs.iter().enumerate() {
        assert_eq!(
            dec.layers[i + 1].content,
            LayerContent::Adjustment(expected.clone())
        );
    }
}

#[test]
fn psb_64bit_round_trip_with_smart_object_and_text() {
    let mut doc = Document::new("LargePsb", 64, 64);
    doc.add_text_layer(
        "PSB TEXT",
        TextLayerData::new("PSB", "Helvetica", 20.0, Pixel::BLACK, [4.0, 4.0]),
        None,
    );
    let so = SmartObjectData::from_linked_file(
        "link.png",
        "/tmp/link.png",
        999,
        Surface::filled(32, 32, [255, 0, 0, 255]),
    );
    doc.add_smart_object_layer("LinkedSO", so, None);
    let bytes = encode_psd(
        &doc,
        PsdWriteOptions {
            version: PsdVersion::Psb,
            compression: PsdCompression::Zip,
        },
    )
    .expect("encode PSB");
    let dec = decode_psd(&bytes, "LargePsb").expect("decode PSB");
    assert_eq!(dec.layers.len(), 2);
    assert!(matches!(dec.layers[0].content, LayerContent::Text(_)));
    if let LayerContent::SmartObject(rso) = &dec.layers[1].content {
        assert!(rso.is_linked());
        assert_eq!(rso.linked_path(), Some("/tmp/link.png"));
    } else {
        panic!("expected linked SmartObject");
    }
}

#[test]
fn psd_cmyk_and_lab_layered_round_trip() {
    for mode in [ColorMode::Cmyk, ColorMode::Lab] {
        let mut doc =
            Document::new_with_format("ModeDoc", 24, 24, mode, PixelDepth::U8, ColorEncoding::SRgb);
        doc.add_background_layer(Surface::filled(24, 24, [180, 90, 40, 255]));
        doc.add_raster_layer(
            "Overlay",
            Surface::filled(24, 24, [40, 120, 200, 180]),
            None,
        );
        let bytes = encode_psd(&doc, PsdWriteOptions::default()).expect("encode");
        let dec = decode_psd(&bytes, "ModeDoc").expect("decode");
        assert_eq!(dec.color_mode, mode);
        assert_eq!(dec.layers.len(), 2);
    }
}
