use russet_core::*;

#[test]
fn text_warp_psd_keys_all_16_round_trip() {
    assert_eq!(TextWarpStyle::ALL.len(), 16);
    for ws in TextWarpStyle::ALL {
        let key = ws.psd_key();
        assert_eq!(TextWarpStyle::from_psd_key(key), ws);
        assert!(!ws.label().is_empty());
    }
}

#[test]
fn text_layer_data_defaults_and_alignment() {
    assert_eq!(TextAlignment::ALL.len(), 4);
    let td = TextLayerData::new("Russet", "Helvetica", 64.0, Pixel::WHITE, [10.0, 20.0]);
    assert_eq!(td.text, "Russet");
    assert_eq!(td.font_size_pt, 64.0);
    assert_eq!(td.position, [10.0, 20.0]);
    assert_eq!(td.alignment, TextAlignment::Left);
}

#[test]
fn vector_path_primitives_bounds_and_translate() {
    let mut r = VectorPath::rect(10.0, 20.0, 100.0, 50.0);
    assert_eq!(r.bounds(), [10.0, 20.0, 100.0, 50.0]);
    r.translate(5.0, -5.0);
    assert_eq!(r.bounds(), [15.0, 15.0, 100.0, 50.0]);

    let rr = VectorPath::rounded_rect(0.0, 0.0, 80.0, 40.0, 10.0);
    assert_eq!(rr.subpaths[0].knots.len(), 8);
    assert!(rr.subpaths[0].closed);

    let el = VectorPath::ellipse(0.0, 0.0, 60.0, 40.0);
    assert_eq!(el.subpaths[0].knots.len(), 4);

    let hex = VectorPath::polygon(50.0, 50.0, 30.0, 30.0, 6, None);
    assert_eq!(hex.subpaths[0].knots.len(), 6);

    let star = VectorPath::polygon(50.0, 50.0, 30.0, 30.0, 5, Some(0.45));
    assert_eq!(star.subpaths[0].knots.len(), 10);

    let line = VectorPath::line(0.0, 0.0, 40.0, 30.0);
    assert!(!line.subpaths[0].closed);
    assert_eq!(line.subpaths[0].knots.len(), 2);
}

#[test]
fn vector_mask_data_defaults() {
    let vm = VectorMaskData::new(VectorPath::ellipse(0.0, 0.0, 32.0, 32.0));
    assert!(vm.enabled);
    assert!(!vm.inverted);
    assert_eq!(vm.density, 1.0);
    assert_eq!(vm.feather, 0.0);
}

#[test]
fn affine_transform_compose_and_invert_exact() {
    let t = AffineTransform::translate(25.0, -10.0)
        .concat(AffineTransform::rotate_deg(30.0))
        .concat(AffineTransform::scale(2.0, 1.5));
    assert!(!t.is_identity());
    let inv = t.invert().expect("invertible");
    let (fx, fy) = t.apply(17.0, 42.0);
    let (bx, by) = inv.apply(fx, fy);
    assert!((bx - 17.0).abs() < 1e-6);
    assert!((by - 42.0).abs() < 1e-6);
    let quad = t.transformed_quad(100.0, 50.0);
    assert_eq!(quad.len(), 4);
}

#[test]
fn smart_object_filters_and_linked_flags() {
    let s = Surface::filled(32, 32, [200, 100, 50, 255]);
    let mut so = SmartObjectData::from_surface("photo.png", s.clone());
    assert!(!so.is_linked());
    assert_eq!(so.original_width, 32);
    let f1 = so.add_smart_filter("Blur", "gaussian_blur", r#"{"radius":2.0}"#);
    let f2 = so.add_smart_filter("Sharpen", "unsharp_mask", r#"{"amount":80}"#);
    assert_eq!(f1, 1);
    assert_eq!(f2, 2);
    assert_eq!(so.smart_filters.len(), 2);

    let linked = SmartObjectData::from_linked_file("ext.png", "/nonexistent/ext.png", 12345, s);
    assert!(linked.is_linked());
    assert_eq!(linked.linked_path(), Some("/nonexistent/ext.png"));
    assert!(!linked.is_link_modified());
}

#[test]
fn document_group_and_ungroup_layers() {
    let mut doc = Document::new("Groups", 32, 32);
    let bg = doc.add_background_layer(Surface::filled(32, 32, [255, 255, 255, 255]));
    let l1 = doc.add_raster_layer("L1", Surface::filled(32, 32, [255, 0, 0, 255]), None);
    let l2 = doc.add_raster_layer("L2", Surface::filled(32, 32, [0, 255, 0, 255]), None);
    let gid = doc.group_layers("MyGroup", &[l1, l2]).expect("grouped");
    assert_eq!(doc.layer(l1).unwrap().parent_id, Some(gid));
    assert_eq!(doc.layer(l2).unwrap().parent_id, Some(gid));
    assert_eq!(doc.layer(bg).unwrap().parent_id, None);
    assert!(doc.ungroup_layer(gid));
    assert_eq!(doc.layer(l1).unwrap().parent_id, None);
    assert_eq!(doc.layer(l2).unwrap().parent_id, None);
    assert!(doc.layer(gid).is_none());
}

#[test]
fn document_layer_comps_capture_and_apply() {
    let mut doc = Document::new("Comps", 16, 16);
    let l1 = doc.add_raster_layer("Hero", Surface::filled(16, 16, [255, 0, 0, 255]), None);
    let c1 = doc.capture_layer_comp("State A", "initial", true, true, true);

    doc.layer_mut(l1).unwrap().visible = false;
    doc.layer_mut(l1).unwrap().offset_x = 12;
    doc.layer_mut(l1).unwrap().opacity = 0.25;
    let c2 = doc.capture_layer_comp("State B", "hidden", true, true, true);
    assert_ne!(c1, c2);

    assert!(doc.apply_layer_comp(c1));
    assert!(doc.layer(l1).unwrap().visible);
    assert_eq!(doc.layer(l1).unwrap().offset_x, 0);
    assert!((doc.layer(l1).unwrap().opacity - 1.0).abs() < 1e-6);

    assert!(doc.apply_layer_comp_by_name("State B"));
    assert!(!doc.layer(l1).unwrap().visible);
    assert_eq!(doc.layer(l1).unwrap().offset_x, 12);
    assert!((doc.layer(l1).unwrap().opacity - 0.25).abs() < 1e-6);
}

#[test]
fn document_animation_frames_capture_and_apply() {
    let mut doc = Document::new("Anim", 16, 16);
    let l1 = doc.add_raster_layer("Ball", Surface::filled(16, 16, [0, 0, 255, 255]), None);
    doc.add_animation_frame(100);
    doc.layer_mut(l1).unwrap().offset_x = 8;
    doc.layer_mut(l1).unwrap().visible = false;
    doc.add_animation_frame(150);

    assert!(doc.apply_animation_frame(0));
    assert!(doc.layer(l1).unwrap().visible);
    assert_eq!(doc.layer(l1).unwrap().offset_x, 0);

    assert!(doc.apply_animation_frame(1));
    assert!(!doc.layer(l1).unwrap().visible);
    assert_eq!(doc.layer(l1).unwrap().offset_x, 8);
}

#[test]
fn layer_style_spec_has_any_enabled_logic() {
    let mut spec = LayerStyleSpec::default();
    assert!(!spec.has_any_enabled());
    spec.drop_shadow = Some(DropShadowStyle {
        enabled: true,
        ..Default::default()
    });
    assert!(spec.has_any_enabled());
    spec.enabled = false;
    assert!(!spec.has_any_enabled());
}

#[test]
fn brush_dynamics_and_symmetry_labels() {
    let d = BrushDynamicsSpec::default();
    assert_eq!(d.symmetry, BrushSymmetryMode::Off);
    assert!(!d.dual_brush_enabled);
    assert!(!d.mixer_enabled);
    assert_eq!(BrushSymmetryMode::Mandala(8).label(), "Mandala");
    assert_eq!(BrushSymmetryMode::Radial(6).label(), "Radial");
}

#[test]
fn path_boolean_ops_all_present() {
    assert_eq!(PathBooleanOp::ALL.len(), 4);
    for op in PathBooleanOp::ALL {
        assert!(!op.label().is_empty());
    }
}
