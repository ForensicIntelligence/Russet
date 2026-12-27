//! Wave 4 Ecosystem Hardening Integration Tests:
//! - Binary Photoshop v16 `.atn` encoding + round-trip parsing + live PS 27.2.0 export artifact
//! - Conditional Actions (`conditional` / `Cndt`) & Smart Object Mockup (`placedLayerReplaceContents`)
//! - ExtendScript `ScriptUI` (`new Window("dialog", ...)`), UXP `photoshop.imaging`, and `uxp.storage.localFileSystem`

use russet_core::{
    AtnAction, AtnActionSet, AtnStep, Document, Layer, LayerContent, PsDescriptor, PsValue,
    SmartObjectData, Surface,
};
use russet_imaging::atn_player::AtnSession;
use russet_scripting::{run_extendscript, ScriptContext};
use std::collections::BTreeMap;

#[test]
fn wave4_atn_v16_binary_export_conditional_and_smart_object_replace() {
    // 1. Build a Photoshop v16 Action Set and encode to binary `.atn`
    let set = AtnActionSet {
        version: 16,
        name: "Russet Wave4 Export".into(),
        expanded: true,
        actions: vec![AtnAction {
            name: "Russet Wave4 Invert".into(),
            function_key: 0,
            shift_key: false,
            command_key: false,
            color_index: 0,
            expanded: true,
            steps: vec![AtnStep {
                expanded: false,
                enabled: true,
                with_dialog: false,
                dialog_options: 0,
                event_id: "Invr".into(),
                display_name: "Invert".into(),
                descriptor: None,
            }],
        }],
    };
    let bytes = set.encode();
    let parsed = AtnActionSet::parse(&bytes).expect("round-trip binary v16 .atn");
    assert_eq!(parsed.name, "Russet Wave4 Export");
    assert_eq!(parsed.actions.len(), 1);
    assert_eq!(parsed.actions[0].steps[0].event_id, "Invr");
    // Export to /private/tmp for live Adobe Photoshop 27.2.0 load & playback verification
    let _ = std::fs::write("/private/tmp/russet_wave4_exported.atn", &bytes);

    // 2. Test Conditional Action branching (`documentIsLandscape` -> Invert!)
    let mut doc = Document::new("cond_test", 32, 16); // landscape (32 > 16)
    doc.add_background_layer(Surface::filled(32, 16, [40, 80, 120, 255]));
    let mut then_fields = BTreeMap::new();
    then_fields.insert("_obj".into(), PsValue::String("Invr".into()));
    let mut cond_fields = BTreeMap::new();
    cond_fields.insert(
        "Cndt".into(),
        PsValue::Enum {
            type_id: "Cndt".into(),
            value: "documentIsLandscape".into(),
        },
    );
    cond_fields.insert(
        "then".into(),
        PsValue::Descriptor(PsDescriptor {
            name: String::new(),
            class_id: "Invr".into(),
            fields: then_fields,
        }),
    );
    let cond_action = AtnAction {
        name: "Conditional Invert".into(),
        function_key: 0,
        shift_key: false,
        command_key: false,
        color_index: 0,
        expanded: true,
        steps: vec![AtnStep {
            expanded: false,
            enabled: true,
            with_dialog: false,
            dialog_options: 0,
            event_id: "conditional".into(),
            display_name: "Conditional".into(),
            descriptor: Some(PsDescriptor {
                name: String::new(),
                class_id: "Cndt".into(),
                fields: cond_fields,
            }),
        }],
    };
    let mut sess = AtnSession::from_document(doc);
    let rep = sess.play_action(&cond_action);
    assert_eq!(rep.executed_steps, 1);
    let px = sess.active_doc().unwrap().layers[0]
        .raster_surface()
        .unwrap()
        .get_pixel(0, 0);
    assert_eq!(
        px,
        [215, 175, 135, 255],
        "landscape condition triggered Invert!"
    );

    // 3. Test Smart Object `placedLayerReplaceContents` mockup verb
    let mut so_doc = Document::new("mockup", 32, 32);
    let so_surf = Surface::filled(32, 32, [10, 20, 30, 255]);
    let so = SmartObjectData::from_surface("Artwork.png", so_surf);
    let lid = so_doc.alloc_layer_id();
    so_doc.layers.push(Layer::with_id(
        lid,
        "Mockup Screen",
        LayerContent::SmartObject(Box::new(so)),
    ));
    so_doc.active_layer_id = Some(lid);
    let mut rep_fields = BTreeMap::new();
    rep_fields.insert("null".into(), PsValue::String("/tmp/new_poster.png".into()));
    let replace_action = AtnAction {
        name: "Replace Mockup".into(),
        function_key: 0,
        shift_key: false,
        command_key: false,
        color_index: 0,
        expanded: true,
        steps: vec![AtnStep {
            expanded: false,
            enabled: true,
            with_dialog: false,
            dialog_options: 0,
            event_id: "placedLayerReplaceContents".into(),
            display_name: "Replace Contents".into(),
            descriptor: Some(PsDescriptor {
                name: String::new(),
                class_id: "placedLayerReplaceContents".into(),
                fields: rep_fields,
            }),
        }],
    };
    let mut so_sess = AtnSession::from_document(so_doc);
    let so_rep = so_sess.play_action(&replace_action);
    assert_eq!(so_rep.executed_steps, 1);
    if let LayerContent::SmartObject(ref updated) = so_sess.active_doc().unwrap().layers[0].content
    {
        assert_eq!(updated.source_name, "new_poster.png");
    } else {
        panic!("expected SmartObject layer");
    }
}

#[test]
fn wave4_scriptui_and_uxp_imaging_storage_apis() {
    let mut doc = Document::new("scriptui_uxp", 32, 24);
    doc.add_background_layer(Surface::filled(32, 24, [100, 150, 200, 255]));
    let script = r#"
        var dlg = new Window("dialog", "Wave4 Settings");
        var chk = dlg.add("checkbox", undefined, "Apply Invert");
        var res = dlg.show();
        const ps = require("photoshop");
        const uxp = require("uxp");
        var px = ps.imaging.getPixels();
        var tmp = uxp.storage.localFileSystem.getTemporaryFolder();
        var f = tmp.createFile("russet_uxp_wave4_probe.txt");
        f.write("OK:" + res + ":" + px.imageData.width + "x" + px.imageData.height);
        var back = f.read();
        alert(back);
    "#;
    let mut docs = vec![doc];
    let mut ctx = ScriptContext::new(&mut docs, 0);
    let rep = run_extendscript(script, &mut ctx);
    assert!(rep.error.is_none(), "script error: {:?}", rep.error);
    assert_eq!(rep.alerts, vec!["OK:1:32x24"]);
}
