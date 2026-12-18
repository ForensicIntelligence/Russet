//! Audit & integration verification for all 11 PanosFX Photoshop `.atn` action packs
//! in `/Users/johnczlonka/Developer/notadobe/moreactions`.

use std::collections::BTreeMap;
use std::path::Path;

use russet_core::{AtnActionSet, Document, PixelDepth, Surface};
use russet_imaging::play_atn_action;

const MOREACTIONS_PACKS: &[(&str, &str)] = &[
    ("BARS-TILES", "/Users/johnczlonka/Developer/notadobe/moreactions/PanosFX-BARS-TILES/Actions - Photoshop/English/BARS and TILES by PanosFX.atn"),
    ("BRICKS", "/Users/johnczlonka/Developer/notadobe/moreactions/PanosFX-BRICKS/Actions - Photoshop/English/BRICKS by PanosFX.atn"),
    ("COIN-PORTRAIT", "/Users/johnczlonka/Developer/notadobe/moreactions/PanosFX-COIN-PORTRAIT/Actions - Photoshop 2026+/English/COIN PORTRAIT by PanosFX.atn"),
    ("FAN", "/Users/johnczlonka/Developer/notadobe/moreactions/PanosFX-FAN/Actions - Photoshop/English/HAND FAN by PanosFX.atn"),
    ("MAGNIFYING-GLASS", "/Users/johnczlonka/Developer/notadobe/moreactions/PanosFX-MAGNIFYING-GLASS/Actions - Photoshop/English/MAGNIFYING GLASS by PanosFX.atn"),
    ("NEON", "/Users/johnczlonka/Developer/notadobe/moreactions/PanosFX-NEON/Actions/Actions - Photoshop/English/NEON LIGHTS by PanosFX.atn"),
    ("OUT-OF-BOUNDS", "/Users/johnczlonka/Developer/notadobe/moreactions/PanosFX-OUT-OF-BOUNDS/Actions - Photoshop/English/OUT of BOUNDS by PanosFX.atn"),
    ("SHATTERED-STORYTELLER", "/Users/johnczlonka/Developer/notadobe/moreactions/PanosFX-SHATTERED-STORYTELLER/Actions - Photoshop/SHATTERED STORYTELLER PAGE by PanosFX.atn"),
    ("SNOWGLOBES", "/Users/johnczlonka/Developer/notadobe/moreactions/PanosFX-SNOWGLOBES-and-SNOWBULBS/Actions - Photoshop/SNOWGLOBES and SNOWBULBS by PanosFX.atn"),
    ("THE-9-MUSES", "/Users/johnczlonka/Developer/notadobe/moreactions/PanosFX-THE-9-MUSES/Actions -Photoshop and PS Elements/THE 9 MUSES by PanosFX.atn"),
    ("YOUR-TABLET", "/Users/johnczlonka/Developer/notadobe/moreactions/PanosFX-YOUR-TABLET/Actions - Photoshop/YOUR TABLET by PanosFX.atn"),
];

fn make_test_photo(w: u32, h: u32) -> Document {
    let mut surf = Surface::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let r = ((x * 255) / w.max(1)) as u8;
            let g = ((y * 255) / h.max(1)) as u8;
            let b = (((x + y) * 127) / (w + h).max(1)) as u8;
            surf.set_pixel(x, y, [r, g, b, 255]);
        }
    }
    let mut doc = Document::new("TestPhoto", w, h);
    doc.depth = PixelDepth::U8;
    let id = doc.alloc_layer_id();
    let mut bg = russet_core::Layer::new("Background", surf);
    bg.id = id;
    bg.is_background = true;
    doc.layers.push(bg);
    doc.active_layer_id = Some(id);
    doc
}

#[test]
fn moreactions_all_11_packs_parse_cleanly() {
    let mut parsed_packs = 0usize;
    let mut total_actions = 0usize;
    let mut total_steps = 0usize;
    for &(pack_name, path_str) in MOREACTIONS_PACKS {
        let p = Path::new(path_str);
        if !p.exists() {
            continue;
        }
        let bytes = std::fs::read(p).expect("read atn");
        let set = AtnActionSet::parse(&bytes)
            .unwrap_or_else(|e| panic!("AtnActionSet::parse failed on {pack_name}: {e}"));
        parsed_packs += 1;
        total_actions += set.actions.len();
        total_steps += set.actions.iter().map(|a| a.steps.len()).sum::<usize>();
    }
    if parsed_packs > 0 {
        assert_eq!(parsed_packs, 11);
        assert!(total_actions >= 132);
        assert!(total_steps >= 7000);
    }
}

#[test]
#[ignore = "full 132-action 7,109-step sweep (run with --release -- --ignored --nocapture)"]
fn moreactions_all_11_packs_parse_and_execute() {
    let mut missing_events: BTreeMap<String, usize> = BTreeMap::new();
    let mut parsed_packs = 0usize;
    let mut total_actions = 0usize;
    let mut total_steps = 0usize;
    let mut total_executed = 0usize;
    let mut total_warnings = 0usize;

    for &(pack_name, path_str) in MOREACTIONS_PACKS {
        let p = Path::new(path_str);
        if !p.exists() {
            println!("[SKIP] {pack_name}: not present on disk");
            continue;
        }
        let bytes = std::fs::read(p).expect("read atn");
        let set = AtnActionSet::parse(&bytes)
            .unwrap_or_else(|e| panic!("AtnActionSet::parse failed on {pack_name}: {e}"));
        parsed_packs += 1;
        let mut pack_exec = 0usize;
        let mut pack_steps = 0usize;
        let mut pack_warns = 0usize;
        for action in &set.actions {
            total_actions += 1;
            let mut doc = make_test_photo(240, 160);
            let rep = play_atn_action(&mut doc, action);
            pack_steps += rep.total_steps;
            pack_exec += rep.executed_steps;
            pack_warns += rep.warnings.len();
            total_steps += rep.total_steps;
            total_executed += rep.executed_steps;
            total_warnings += rep.warnings.len();
            for w in &rep.warnings {
                let key = w.split(':').nth(1).unwrap_or(w).trim().to_string();
                *missing_events.entry(key).or_insert(0) += 1;
            }
        }
        println!(
            "[PACK] {:22} | actions={:2} | steps={:4} | executed={:4} | warnings={:3}",
            pack_name,
            set.actions.len(),
            pack_steps,
            pack_exec,
            pack_warns
        );
    }

    println!(
        "\n=== SUMMARY: packs={parsed_packs}/11 | actions={total_actions} | steps={total_steps} | executed={total_executed} | warnings={total_warnings} ==="
    );
    let mut sorted: Vec<_> = missing_events.into_iter().collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.1));
    for (msg, cnt) in sorted.iter().take(25) {
        println!("  [{cnt:4}x] {msg}");
    }
    if parsed_packs > 0 {
        assert_eq!(parsed_packs, 11, "Expected all 11 moreactions packs parsed");
    }
}
