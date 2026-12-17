use russet_api::commands_ext::try_execute_extended;
use russet_core::{Document, LayerContent, Surface};
use serde_json::json;

#[test]
fn api_text_create_and_convert_to_shape() {
    let mut doc = Document::new("ApiText", 64, 64);
    doc.add_background_layer(Surface::filled(64, 64, [200, 210, 220, 255]));
    assert!(try_execute_extended(
        "text_create",
        &mut doc,
        None,
        &json!({"text": "API", "size": 24, "warpStyle": "warpArc", "warpBend": 40})
    )
    .unwrap());
    assert!(matches!(
        doc.layers.last().unwrap().content,
        LayerContent::Text(_)
    ));
    assert!(try_execute_extended("text_convert_to_shape", &mut doc, None, &json!({})).unwrap());
    assert!(matches!(
        doc.layers.last().unwrap().content,
        LayerContent::VectorShape(_)
    ));
}

#[test]
fn api_vector_shapes_and_vector_masks() {
    let mut doc = Document::new("ApiVec", 64, 64);
    doc.add_background_layer(Surface::filled(64, 64, [255, 255, 255, 255]));
    for shape in ["rect", "ellipse", "rounded_rect", "polygon", "star"] {
        assert!(try_execute_extended(
            "vector_create_shape",
            &mut doc,
            None,
            &json!({"shape": shape, "x": 8, "y": 8, "width": 48, "height": 48, "strokeWidth": 2})
        )
        .unwrap());
        assert!(matches!(
            doc.layers.last().unwrap().content,
            LayerContent::VectorShape(_)
        ));
    }
    assert!(try_execute_extended(
        "vector_add_mask",
        &mut doc,
        None,
        &json!({"shape": "ellipse", "feather": 2.0})
    )
    .unwrap());
    assert!(doc.layers.last().unwrap().vector_mask_data.is_some());
}

#[test]
fn api_smart_object_convert_filter_and_transform() {
    let mut doc = Document::new("ApiSO", 64, 64);
    doc.add_background_layer(Surface::filled(64, 64, [120, 140, 160, 255]));
    assert!(try_execute_extended("smart_object_convert", &mut doc, None, &json!({})).unwrap());
    assert!(try_execute_extended(
        "smart_object_add_filter",
        &mut doc,
        None,
        &json!({"name": "Blur", "filter": "gaussian_blur", "params": {"radius": 2.0}})
    )
    .unwrap());
    assert!(try_execute_extended(
        "smart_object_transform",
        &mut doc,
        None,
        &json!({"scaleX": 0.9, "scaleY": 0.9, "rotateDeg": 15.0})
    )
    .unwrap());
    if let LayerContent::SmartObject(so) = &doc.layers.last().unwrap().content {
        assert_eq!(so.smart_filters.len(), 1);
        assert!(!so.transform.is_identity());
    } else {
        panic!("expected SmartObject");
    }
}

#[test]
fn api_layer_group_ungroup_comps_timeline_select_mask() {
    let mut doc = Document::new("ApiGroups", 64, 64);
    doc.add_background_layer(Surface::filled(64, 64, [255, 255, 255, 255]));
    doc.add_raster_layer("Top", Surface::filled(64, 64, [255, 0, 0, 255]), None);
    assert!(try_execute_extended("layer_group", &mut doc, None, &json!({"name": "G1"})).unwrap());
    assert!(matches!(
        doc.layers.last().unwrap().content,
        LayerContent::Group { .. }
    ));
    assert!(try_execute_extended("layer_ungroup", &mut doc, None, &json!({})).unwrap());

    assert!(
        try_execute_extended("layer_comp_capture", &mut doc, None, &json!({"name": "C1"})).unwrap()
    );
    assert!(
        try_execute_extended("layer_comp_apply", &mut doc, None, &json!({"name": "C1"})).unwrap()
    );
    assert!(try_execute_extended(
        "timeline_add_frame",
        &mut doc,
        None,
        &json!({"delayMs": 100})
    )
    .unwrap());
    assert!(
        try_execute_extended("select_and_mask", &mut doc, None, &json!({"feather": 1.0})).unwrap()
    );
    assert!(doc.selection.is_some());
}

#[test]
fn api_pro_automation_photomerge_hdr_focus_contact_sheet() {
    let mut doc = Document::new("ApiAuto", 64, 64);
    doc.add_raster_layer("E1", Surface::filled(64, 64, [80, 80, 80, 255]), None);
    doc.add_raster_layer("E2", Surface::filled(64, 64, [180, 180, 180, 255]), None);
    assert!(try_execute_extended("automate_photomerge", &mut doc, None, &json!({})).unwrap());
    assert!(try_execute_extended("automate_hdr_merge", &mut doc, None, &json!({})).unwrap());
    assert!(try_execute_extended("automate_focus_stack", &mut doc, None, &json!({})).unwrap());
    assert!(try_execute_extended(
        "automate_contact_sheet",
        &mut doc,
        None,
        &json!({"cols": 2, "rows": 2})
    )
    .unwrap());
}
