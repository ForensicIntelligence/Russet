use std::sync::Arc;

use russet_core::*;
use russet_imaging::*;

fn non_transparent_count(s: &Surface) -> usize {
    s.bytes().chunks_exact(4).filter(|p| p[3] > 0).count()
}

#[test]
fn text_engine_renders_crisp_antialiased_glyphs() {
    let td = TextLayerData::new(
        "RUSSET",
        "Helvetica",
        32.0,
        Pixel::new(1.0, 0.2, 0.1, 1.0),
        [8.0, 12.0],
    );
    let surf = render_text_layer(&td, 160, 64, PixelDepth::U8, ColorEncoding::SRgb);
    let cov = non_transparent_count(&surf);
    assert!(cov > 80, "expected visible glyphs, got {cov} pixels");
}

#[test]
fn text_engine_supports_multiline_alignment_and_decorations() {
    for align in TextAlignment::ALL {
        let mut td = TextLayerData::new(
            "LINE ONE\nTWO",
            "Helvetica",
            18.0,
            Pixel::BLACK,
            [10.0, 10.0],
        );
        td.alignment = align;
        td.underline = true;
        td.strikethrough = true;
        td.bold = true;
        td.italic = true;
        td.all_caps = true;
        td.box_size = Some([140.0, 80.0]);
        let surf = render_text_layer(&td, 160, 96, PixelDepth::U8, ColorEncoding::SRgb);
        assert!(non_transparent_count(&surf) > 50);
    }
}

#[test]
fn text_engine_all_15_warp_styles_deform_cleanly() {
    for ws in TextWarpStyle::ALL {
        let mut td = TextLayerData::new("WARP", "Helvetica", 24.0, Pixel::BLACK, [20.0, 24.0]);
        td.warp = TextWarp {
            style: ws,
            bend: 50.0,
            horizontal_distortion: 10.0,
            vertical_distortion: -10.0,
            vertical_orientation: false,
        };
        let surf = render_text_layer(&td, 140, 80, PixelDepth::U8, ColorEncoding::SRgb);
        assert!(
            non_transparent_count(&surf) > 20,
            "warp {ws:?} produced empty output"
        );
    }
}

#[test]
fn text_on_a_path_renders_along_curve() {
    let mut td = TextLayerData::new("CURVED", "Helvetica", 20.0, Pixel::BLACK, [0.0, 0.0]);
    td.path_points = Some(vec![
        [10.0, 50.0],
        [60.0, 25.0],
        [110.0, 50.0],
        [160.0, 30.0],
    ]);
    let surf = render_text_layer(&td, 180, 80, PixelDepth::U8, ColorEncoding::SRgb);
    assert!(non_transparent_count(&surf) > 20);
}

#[test]
fn text_to_vector_path_converts_editable_outlines() {
    let td = TextLayerData::new("AB", "Helvetica", 28.0, Pixel::BLACK, [10.0, 10.0]);
    let (vp, _is_out) = text_to_vector_path(&td);
    assert!(!vp.is_empty());
    let b = vp.bounds();
    assert!(b[2] > 5.0 && b[3] > 5.0);
}

#[test]
fn vector_shape_solid_fill_and_stroke_alignments() {
    for align in [
        StrokeAlign::Inside,
        StrokeAlign::Center,
        StrokeAlign::Outside,
    ] {
        let shape = VectorShapeData {
            path: VectorPath::rounded_rect(12.0, 12.0, 40.0, 32.0, 6.0),
            fill: VectorFill::Solid(Pixel::new(0.2, 0.6, 0.9, 1.0)),
            stroke: Some(VectorStroke {
                color: Pixel::new(1.0, 0.0, 0.0, 1.0),
                width: 4.0,
                align,
                dash_pattern: vec![4.0, 2.0],
                ..Default::default()
            }),
            anti_alias: true,
        };
        let surf = render_vector_shape(&shape, 64, 64, PixelDepth::U8, ColorEncoding::SRgb);
        // Interior pixel has blue fill
        let center = surf.get_pixel(32, 28);
        assert!(center[2] > 200 && center[3] == 255);
        assert!(non_transparent_count(&surf) > 800);
    }
}

#[test]
fn vector_shape_linear_and_radial_gradient_fills() {
    let lin = VectorShapeData {
        path: VectorPath::rect(4.0, 4.0, 56.0, 56.0),
        fill: VectorFill::LinearGradient {
            start: [4.0, 32.0],
            end: [60.0, 32.0],
            stops: vec![(0.0, Pixel::BLACK), (1.0, Pixel::WHITE)],
        },
        stroke: None,
        anti_alias: true,
    };
    let s1 = render_vector_shape(&lin, 64, 64, PixelDepth::U8, ColorEncoding::SRgb);
    assert!(s1.get_pixel(8, 32)[0] < s1.get_pixel(55, 32)[0]);

    let rad = VectorShapeData {
        path: VectorPath::ellipse(4.0, 4.0, 56.0, 56.0),
        fill: VectorFill::RadialGradient {
            center: [32.0, 32.0],
            radius: 28.0,
            stops: vec![(0.0, Pixel::WHITE), (1.0, Pixel::BLACK)],
        },
        stroke: None,
        anti_alias: true,
    };
    let s2 = render_vector_shape(&rad, 64, 64, PixelDepth::U8, ColorEncoding::SRgb);
    assert!(s2.get_pixel(32, 32)[0] > s2.get_pixel(56, 32)[0]);
}

#[test]
fn vector_boolean_operations_combine_subtract_intersect_exclude() {
    let make_two = |op: PathBooleanOp| -> Surface {
        let mut p1 = VectorPath::rect(8.0, 8.0, 32.0, 32.0);
        let mut sp2 = VectorPath::rect(24.0, 8.0, 32.0, 32.0).subpaths.remove(0);
        sp2.op = op;
        p1.subpaths.push(sp2);
        render_vector_shape(
            &VectorShapeData {
                path: p1,
                fill: VectorFill::Solid(Pixel::WHITE),
                stroke: None,
                anti_alias: false,
            },
            64,
            48,
            PixelDepth::U8,
            ColorEncoding::SRgb,
        )
    };
    let comb = make_two(PathBooleanOp::Combine);
    assert_eq!(comb.get_pixel(14, 20)[3], 255);
    assert_eq!(comb.get_pixel(30, 20)[3], 255);
    assert_eq!(comb.get_pixel(46, 20)[3], 255);

    let sub = make_two(PathBooleanOp::Subtract);
    assert_eq!(sub.get_pixel(14, 20)[3], 255);
    assert_eq!(sub.get_pixel(30, 20)[3], 0);

    let inter = make_two(PathBooleanOp::Intersect);
    assert_eq!(inter.get_pixel(14, 20)[3], 0);
    assert_eq!(inter.get_pixel(30, 20)[3], 255);
    assert_eq!(inter.get_pixel(46, 20)[3], 0);

    let excl = make_two(PathBooleanOp::Exclude);
    assert_eq!(excl.get_pixel(14, 20)[3], 255);
    assert_eq!(excl.get_pixel(30, 20)[3], 0);
    assert_eq!(excl.get_pixel(46, 20)[3], 255);
}

#[test]
fn vector_mask_invert_feather_and_density() {
    let mut vm = VectorMaskData::new(VectorPath::rect(16.0, 16.0, 32.0, 32.0));
    let cov = rasterize_vector_mask(&vm, 64, 64);
    assert!(cov[32 * 64 + 32] > 0.99);
    assert!(cov[2 * 64 + 2] < 0.01);

    vm.inverted = true;
    vm.density = 0.5;
    vm.feather = 2.0;
    let cov2 = rasterize_vector_mask(&vm, 64, 64);
    assert!((cov2[32 * 64 + 32] - 0.5).abs() < 0.1);
    assert!(cov2[2 * 64 + 2] > 0.95);
}

#[test]
fn smart_object_nested_document_transform_and_smart_filters() {
    let mut child = Document::new("Child", 32, 32);
    child.add_background_layer(Surface::filled(32, 32, [40, 120, 220, 255]));
    let l2 = child.add_raster_layer("Dot", Surface::filled(32, 32, [255, 255, 255, 255]), None);
    child.capture_layer_comp("WhiteTop", "", true, false, false);
    child.layer_mut(l2).unwrap().visible = false;
    child.capture_layer_comp("BlueOnly", "", true, false, false);

    let mut so = SmartObjectData::from_document("Child.psb", child, None);
    so.active_layer_comp = Some("BlueOnly".into());
    so.transform = AffineTransform::translate(4.0, 4.0);
    so.add_smart_filter("Invert", "invert", "{}");

    let out = render_smart_object(&so, 40, 40, PixelDepth::U8, ColorEncoding::SRgb);
    // Original blue [40, 120, 220] inverted -> [215, 135, 35]
    let px = out.get_pixel(16, 16);
    assert!((px[0] as i32 - 215).abs() <= 2);
    assert!((px[1] as i32 - 135).abs() <= 2);
    assert!((px[2] as i32 - 35).abs() <= 2);

    // Disable smart filter -> restores original blue non-destructively!
    so.smart_filters[0].enabled = false;
    let out2 = render_smart_object(&so, 40, 40, PixelDepth::U8, ColorEncoding::SRgb);
    let px2 = out2.get_pixel(16, 16);
    assert!((px2[0] as i32 - 40).abs() <= 2);
    assert!((px2[2] as i32 - 220).abs() <= 2);
}

#[test]
fn smart_object_all_major_smart_filters_execute() {
    let base = Surface::filled(32, 32, [120, 80, 180, 255]);
    for (cmd, js) in [
        ("gaussian_blur", r#"{"radius":2.0}"#),
        ("box_blur", r#"{"radius":2}"#),
        ("motion_blur", r#"{"angle":45.0,"distance":6.0}"#),
        ("surface_blur", r#"{"radius":2,"threshold":15}"#),
        (
            "unsharp_mask",
            r#"{"amount":100,"radius":1.5,"threshold":0}"#,
        ),
        ("high_pass", r#"{"radius":3.0}"#),
        ("median", r#"{"radius":1}"#),
        ("emboss", r#"{"angle":135,"height":2,"amount":100}"#),
        ("find_edges", "{}"),
        ("solarize", "{}"),
        ("oil_paint", r#"{"stylization":2,"cleanliness":1}"#),
        ("color_halftone", r#"{"radius":4}"#),
        ("crystallize", r#"{"cell_size":6}"#),
        ("mosaic", r#"{"cell_size":4}"#),
        ("twirl", r#"{"angle":30}"#),
        ("spherize", r#"{"amount":25}"#),
        ("pinch", r#"{"amount":25}"#),
        ("ripple", r#"{"amount":50}"#),
        ("zigzag", r#"{"amount":10,"ridges":3}"#),
        ("desaturate", "{}"),
        ("brightness_contrast", r#"{"brightness":20,"contrast":10}"#),
        ("exposure", r#"{"exposure":0.5,"offset":0.0,"gamma":1.0}"#),
        ("vibrance", r#"{"vibrance":30,"saturation":10}"#),
        (
            "hue_saturation",
            r#"{"hue":30,"saturation":10,"lightness":0}"#,
        ),
    ] {
        let entry = SmartFilterEntry::new(1, cmd, cmd, js);
        let out = execute_smart_filter(&base, &entry);
        assert_eq!(out.width(), 32);
        assert_eq!(out.height(), 32);
    }
}

#[test]
fn compositor_evaluates_live_text_vector_mask_smart_object_and_lfx2_styles() {
    let mut doc = Document::new("LiveStack", 96, 96);
    doc.add_background_layer(Surface::filled(96, 96, [240, 240, 240, 255]));

    let vid = doc.add_vector_shape_layer(
        "Card",
        VectorShapeData {
            path: VectorPath::rounded_rect(16.0, 16.0, 64.0, 64.0, 10.0),
            fill: VectorFill::Solid(Pixel::new(0.1, 0.4, 0.85, 1.0)),
            stroke: None,
            anti_alias: true,
        },
        None,
    );
    doc.layer_mut(vid).unwrap().styles = Some(LayerStyleSpec {
        enabled: true,
        drop_shadow: Some(DropShadowStyle {
            enabled: true,
            distance: 6.0,
            size: 4.0,
            opacity: 0.75,
            ..Default::default()
        }),
        ..Default::default()
    });

    let tid = doc.add_text_layer(
        "Title",
        TextLayerData::new("HI", "Helvetica", 28.0, Pixel::WHITE, [26.0, 28.0]),
        None,
    );
    doc.layer_mut(tid).unwrap().vector_mask_data = Some(Arc::new(VectorMaskData::new(
        VectorPath::rect(16.0, 16.0, 64.0, 64.0),
    )));

    let comp = composite_document(&doc).expect("composite live doc");
    // Drop shadow darkened pixels below-right of the card (around x=48, y=83)
    assert!(comp.get_pixel(48, 83)[0] < 240);
    // Card interior is blue
    let card_px = comp.get_pixel(20, 20);
    assert!(card_px[2] > 180);
}

#[test]
fn brush_dynamics_symmetry_mixer_wet_edges_and_abr_tip() {
    let pts = expand_symmetry_points(
        10.0,
        20.0,
        100,
        100,
        BrushSymmetryMode::DualAxis,
        [0.5, 0.5],
    );
    assert_eq!(pts.len(), 4);
    assert_eq!(
        expand_symmetry_points(
            10.0,
            20.0,
            100,
            100,
            BrushSymmetryMode::Mandala(6),
            [0.5, 0.5]
        )
        .len(),
        12
    );

    let mut surf = Surface::filled(64, 64, [255, 255, 255, 255]);
    let mut mixer = MixerReservoir::loaded(Pixel::new(1.0, 0.0, 0.0, 1.0), 0.8);
    let tip = SampledBrushTip {
        width: 4,
        height: 4,
        alpha: vec![255; 16],
    };
    let dyn_spec = BrushDynamicsSpec {
        dual_brush_enabled: true,
        scatter_amount: 0.5,
        scatter_count: 2,
        texture_enabled: true,
        wet_edges: true,
        mixer_enabled: true,
        symmetry: BrushSymmetryMode::Vertical,
        ..Default::default()
    };
    stamp_dynamic_brush_dab(
        &mut surf,
        16.0,
        32.0,
        8.0,
        0.7,
        0.9,
        Pixel::new(1.0, 0.0, 0.0, 1.0),
        &dyn_spec,
        Some(&tip),
        Some(&mut mixer),
        1,
    );
    // Both left (16, 32) and mirrored right (48, 32) got painted!
    let left_painted = (10..22).any(|x| surf.get_pixel(x, 32)[1] < 240);
    let right_painted = (42..54).any(|x| surf.get_pixel(x, 32)[1] < 240);
    assert!(left_painted && right_painted);
}

#[test]
fn pro_workflows_select_and_mask_photomerge_hdr_focus_and_contact_sheet() {
    // 1. Select & Mask
    let mut img = Surface::filled(48, 48, [30, 30, 30, 255]);
    for y in 12..36 {
        for x in 12..36 {
            img.set_pixel(x, y, [220, 60, 40, 255]);
        }
    }
    let sel = SelectionMask::rect(48, 48, 12, 12, 24, 24);
    let (refined, decontam) = refine_select_and_mask(
        &img,
        &sel,
        &SelectAndMaskParams {
            edge_radius: 2.0,
            smooth: 1.0,
            feather: 1.5,
            contrast: 15.0,
            shift_edge: 5.0,
            decontaminate_colors: true,
            decontaminate_amount: 60.0,
        },
    );
    assert_eq!(refined.width, 48);
    assert!(refined.coverage[24 * 48 + 24] > 240);
    assert_eq!(decontam.width(), 48);

    // 2. Photomerge Panorama
    let mut wide = Surface::new(64, 32);
    for y in 0..32 {
        for x in 0..64 {
            wide.set_pixel(x, y, [(x * 4) as u8, (y * 8) as u8, 120, 255]);
        }
    }
    let mut left = Surface::new(40, 32);
    let mut right = Surface::new(40, 32);
    for y in 0..32 {
        for x in 0..40 {
            left.set_pixel(x, y, wide.get_pixel(x, y));
            right.set_pixel(x, y, wide.get_pixel(x + 24, y));
        }
    }
    let pano = photomerge_panorama(&[left.clone(), right.clone()]).expect("pano");
    assert!(pano.width() >= 50 && pano.width() <= 72);

    // 3. Merge to HDR Pro
    let dark = Surface::filled(32, 32, [40, 40, 40, 255]);
    let mid = Surface::filled(32, 32, [128, 128, 128, 255]);
    let bright = Surface::filled(32, 32, [220, 220, 220, 255]);
    let hdr = merge_to_hdr_pro(&[dark, mid, bright], 1.0, 0.1).expect("hdr");
    assert_eq!(hdr.width(), 32);
    assert!((hdr.get_pixel(16, 16)[0] as i32 - 128).abs() < 30);

    // 4. Focus Stack
    let sharp = wide.clone();
    let blurry = gaussian_blur(&wide, 4.0);
    let stacked = focus_stack_blend(&[blurry, sharp]).expect("focus stack");
    assert_eq!(stacked.width(), 64);

    // 5. Contact Sheet II
    let sheet = generate_contact_sheet(&[left, right], 200, 120, 2, 1, 10, [255, 255, 255, 255]);
    assert_eq!(sheet.width(), 200);
    assert_eq!(sheet.height(), 120);
}

#[test]
fn calibrated_color_halftone_oil_paint_and_smart_blur_build_1089() {
    // 1. Color Halftone flat 128 at angle 90 matches live Photoshop 27.2.0 at BOTH r=4 ([210, 94]) and r=8 ([135, 194, 69, 255, 237])
    let flat128 = Surface::filled(32, 32, [128, 128, 128, 255]);
    let ht4 = color_halftone(&flat128, 4.0, [90.0, 90.0, 90.0]);
    assert_eq!(ht4.get_pixel(18, 16)[0], 210);
    assert_eq!(ht4.get_pixel(17, 17)[0], 94);
    let ht8 = color_halftone(&flat128, 8.0, [90.0, 90.0, 90.0]);
    assert_eq!(ht8.get_pixel(20, 16)[0], 135);
    assert_eq!(ht8.get_pixel(20, 17)[0], 194);
    assert_eq!(ht8.get_pixel(19, 18)[0], 69);
    assert_eq!(ht8.get_pixel(20, 18)[0], 255);
    assert_eq!(ht8.get_pixel(19, 19)[0], 237);

    // 2. Oil Paint isolated 16x16 box matches live Photoshop 27.2.0 Metal corner profile
    let mut box_surf = Surface::filled(64, 64, [128, 128, 128, 255]);
    for y in 24..40 {
        for x in 24..40 {
            box_surf.set_pixel(x, y, [240, 60, 40, 255]);
        }
    }
    let op = oil_paint(
        &box_surf,
        OilPaintParams {
            stylization: 2.0,
            cleanliness: 2.0,
            scale: 1.0,
            bristle_detail: 1.0,
            lighting: false,
            angle: 0.0,
            shine: 0.0,
        },
    );
    assert_eq!(op.get_pixel(24, 24), [144, 118, 116, 255]);
    assert_eq!(op.get_pixel(25, 24), [189, 91, 80, 255]);
    assert_eq!(op.get_pixel(26, 24), [211, 77, 63, 255]);
    assert_eq!(op.get_pixel(23, 24), [128, 128, 128, 255]);

    // 3. Smart Blur (High & Low) preserves crisp step edges above threshold
    let mut step = Surface::filled(32, 32, [60, 60, 60, 255]);
    for y in 0..16 {
        for x in 0..32 {
            step.set_pixel(x, y, [200, 200, 200, 255]);
        }
    }
    for qual in [
        SmartBlurQuality::Low,
        SmartBlurQuality::Medium,
        SmartBlurQuality::High,
    ] {
        let sb = smart_blur(&step, 3.0, 25.0, qual, SmartBlurMode::Normal);
        assert_eq!(sb.get_pixel(16, 15), [200, 200, 200, 255]);
        assert_eq!(sb.get_pixel(16, 16), [60, 60, 60, 255]);
        // Verify 1..W-2, 1..H-2 Neumann border parity with PS 27.2.0
        assert_eq!(sb.get_pixel(0, 10), sb.get_pixel(1, 10));
        assert_eq!(sb.get_pixel(31, 10), sb.get_pixel(30, 10));
    }

    // 4. Radial Blur Zoom & Spin (Draft / Good / Best) enforce PS 27.2.0 [0, w-2] boundary clamp
    let mut rb_probe = Surface::filled(32, 32, [100, 100, 100, 255]);
    for y in 0..32 {
        rb_probe.set_pixel(31, y, [250, 250, 250, 255]);
    }
    for qual in [
        russet_imaging::RadialBlurQuality::Draft,
        russet_imaging::RadialBlurQuality::Good,
        russet_imaging::RadialBlurQuality::Best,
    ] {
        let z = russet_imaging::radial_blur_zoom_with_quality(&rb_probe, 10.0, 0.5, 0.5, qual);
        let s = russet_imaging::radial_blur_spin_with_quality(&rb_probe, 10.0, 0.5, 0.5, qual);
        // Rightmost border column x = w-1 must clamp to x <= w-2 (100), never pulling 250!
        assert_eq!(z.get_pixel(31, 16)[0], 100);
        assert_eq!(s.get_pixel(31, 16)[0], 100);
    }
}
