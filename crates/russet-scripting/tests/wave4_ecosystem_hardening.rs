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

#[test]
fn extendscript_jsx_full_photoshop_parity() {
    use russet_scripting::{ScriptHostCallbacks, ScriptUiResult, ScriptUiWidget};
    use std::path::PathBuf;
    use std::sync::Arc;

    struct MockHost;
    impl ScriptHostCallbacks for MockHost {
        fn on_show_script_ui(&self, _title: &str, widgets: &[ScriptUiWidget]) -> ScriptUiResult {
            let mut res = ScriptUiResult {
                code: 1,
                ..Default::default()
            };
            fn visit(list: &[ScriptUiWidget], res: &mut ScriptUiResult) {
                for w in list {
                    match w.kind.as_str() {
                        "edittext" => {
                            res.text_values.insert(w.id.clone(), "NeonRusset".into());
                        }
                        "checkbox" => {
                            res.bool_values.insert(w.id.clone(), true);
                        }
                        "slider" => {
                            res.num_values.insert(w.id.clone(), 84.0);
                        }
                        "dropdownlist" => {
                            res.selection_indices.insert(w.id.clone(), 2);
                        }
                        _ => {}
                    }
                    visit(&w.children, res);
                }
            }
            visit(widgets, &mut res);
            res
        }
    }

    let tmp_dir = std::env::temp_dir().join(format!("russet_jsx_parity_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // Helper files for #include and $.evalFile
    std::fs::write(
        tmp_dir.join("helper_inc.jsx"),
        "var INC_TAG = 'INCLUDED_OK';\nfunction triple(n) { return n * 3; }\n",
    )
    .unwrap();
    std::fs::write(
        tmp_dir.join("helper_eval.jsx"),
        "var EVAL_TAG = 'EVALFILE_OK';\n",
    )
    .unwrap();

    let main_script_path = tmp_dir.join("main.jsx");
    let png_out = tmp_dir.join("saved_by_jsx.png");
    let txt_out = tmp_dir.join("disk_io.txt");

    let script = format!(
        r#"
        #include "helper_inc.jsx"
        $.evalFile("helper_eval.jsx");

        // 1. Real File & Folder disk I/O + glob getFiles
        var f = new File("{txt}");
        f.open("w");
        f.writeln(INC_TAG + ":" + triple(7));
        f.writeln(EVAL_TAG);
        f.close();
        var fExists = f.exists;
        f.open("r");
        var line1 = f.readln();
        var line2 = f.readln();
        f.close();

        var dir = new Folder("{dir}");
        var jsxFiles = dir.getFiles("*.jsx");

        // 2. Interactive ScriptUI dialog with nested panel & live value sync
        var dlg = new Window("dialog", "Export Setup");
        var grp = dlg.add("panel", undefined, "Options");
        var nameInput = grp.add("edittext", undefined, "Initial");
        var invertChk = grp.add("checkbox", undefined, "Invert");
        var qualitySl = grp.add("slider", undefined, 50, 0, 100);
        var modeDrop = grp.add("dropdownlist", undefined, ["Low", "Med", "High"]);
        var ok = dlg.show();

        // 3. Multi-document app.documents.add + resize + invert + saveAs + app.open
        var d = app.documents.add(24, 16, 72, nameInput.text);
        d.resizeImage(12, 8);
        if (invertChk.value) {{
            d.activeLayer.invert();
        }}
        d.saveAs(new File("{png}"));
        var reopened = app.open(new File("{png}"));
        var reopenedW = reopened.width;
        var reopenedH = reopened.height;
        var docCount = app.documents.length;

        alert(line1 + "|" + line2 + "|" + fExists + "|" + jsxFiles.length + "|" + ok + "|" + nameInput.text + "|" + qualitySl.value + "|" + modeDrop.selection.index + ":" + modeDrop.selection.text + "|" + reopenedW + "x" + reopenedH + "|" + docCount);
        "#,
        txt = txt_out.to_string_lossy().replace('\\', "/"),
        dir = tmp_dir.to_string_lossy().replace('\\', "/"),
        png = png_out.to_string_lossy().replace('\\', "/"),
    );

    let mut docs: Vec<Document> = Vec::new();
    let mut ctx = ScriptContext::new(&mut docs, 0);
    ctx.script_path = Some(main_script_path);
    ctx.host = Some(Arc::new(MockHost));

    let rep = run_extendscript(&script, &mut ctx);
    assert!(rep.error.is_none(), "ExtendScript error: {:?}", rep.error);
    assert_eq!(
        rep.alerts,
        vec!["INCLUDED_OK:21|EVALFILE_OK|true|2|1|NeonRusset|84|2:High|12x8|2"]
    );
    assert!(png_out.exists(), "doc.saveAs must write PNG to disk");
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[0].name, "NeonRusset");
    assert_eq!(docs[1].width, 12);
    assert_eq!(docs[1].height, 8);

    let _ = std::fs::remove_dir_all(&tmp_dir);
    let _ = PathBuf::new();
}

#[test]
#[ignore]
fn live_run_desktop_psb_benchmark_1_2() {
    let jsx_path =
        std::path::Path::new("/Users/johnczlonka/Desktop/psb/Photoshoo_Benchmark_1.2.jsx");
    let raw = std::fs::read_to_string(jsx_path).expect("read Photoshoo_Benchmark_1.2.jsx");
    // Remap the hardcoded ~/Desktop/Photoshop_Speed_Benchmark/ hex-encoded path to ~/Desktop/psb/
    // without touching the user's original file!
    let orig_hex = "\\x7E\\x2F\\x44\\x65\\x73\\x6B\\x74\\x6F\\x70\\x2F\\x50\\x68\\x6F\\x74\\x6F\\x73\\x68\\x6F\\x70\\x5F\\x53\\x70\\x65\\x65\\x64\\x5F\\x42\\x65\\x6E\\x63\\x68\\x6D\\x61\\x72\\x6B\\x2F";
    let psb_hex = "\\x7E\\x2F\\x44\\x65\\x73\\x6B\\x74\\x6F\\x70\\x2F\\x70\\x73\\x62\\x2F";
    let patched = raw.replace(orig_hex, psb_hex);
    assert_ne!(patched, raw, "hex path substitution must match both images");
    // Also probe final document dimensions & layer names right before the close loop
    let probe_patched = patched.replace(
        "while(app[_0xa20f[15]][_0xa20f[14]]> 0)",
        "$.writeln('FINAL_DOC=' + app.activeDocument.width + 'x' + app.activeDocument.height + ' layers=' + app.activeDocument.layers.length + ' top=' + app.activeDocument.layers[0].name); while(app[_0xa20f[15]][_0xa20f[14]]> 0)",
    );

    let t0 = std::time::Instant::now();
    let mut docs: Vec<Document> = Vec::new();
    let mut ctx = ScriptContext::new(&mut docs, 0);
    ctx.script_path = Some(jsx_path.to_path_buf());
    let rep = run_extendscript(&probe_patched, &mut ctx);
    let wall = t0.elapsed().as_secs_f64();
    println!("=== RUSSET Photoshoo_Benchmark_1.2.jsx RESULT (wall: {wall:.3}s) ===");
    println!("error: {:?}", rep.error);
    println!("actions_executed: {}", rep.actions_executed);
    println!("stdout: {:?}", rep.stdout);
    for a in &rep.alerts {
        println!("{a}");
    }
    assert!(
        rep.error.is_none(),
        "Benchmark script error: {:?}",
        rep.error
    );
    assert!(
        !rep.alerts.is_empty(),
        "Expected final alert() timing summary"
    );
    assert!(
        !rep.alerts
            .iter()
            .any(|a| a.contains("ERROR") || a.contains("needs a selection")),
        "Benchmark hit an internal error alert: {:?}",
        rep.alerts
    );
}
