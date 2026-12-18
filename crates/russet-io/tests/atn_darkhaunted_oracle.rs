//! Live Adobe Photoshop 27.2.0 Action (`.atn`) Compatibility Oracle for Russet.
//!
//! Parses and plays all 8 executable actions from `Lieveheersbeestje dark and haunted V9.atn`
//! on the identical 512×512 portrait input and compares Russet's composited output pixel-by-pixel
//! against Adobe Photoshop 27.2.0's saved ground-truth renders in `/tmp/darkhaunted_ps_oracle/`.

use std::path::Path;
use std::time::Instant;

use russet_core::{AtnActionSet, Document, Surface};
use russet_imaging::{composite_document, play_atn_action};

const ATN_PATH: &str =
    "/Users/johnczlonka/Developer/notadobe/darkhaunted action/Lieveheersbeestje dark and haunted V9.atn";
const ORACLE_DIR: &str = "/tmp/darkhaunted_ps_oracle";

fn load_rgba8_png(path: &Path) -> Surface {
    let img = image::open(path)
        .unwrap_or_else(|e| panic!("failed to open {}: {e}", path.display()))
        .to_rgba8();
    let (w, h) = img.dimensions();
    Surface::from_rgba8(w, h, img.into_raw()).expect("valid rgba8 surface")
}

fn save_rgba8_png(path: &Path, surface: &Surface) {
    image::save_buffer(
        path,
        surface.bytes(),
        surface.width(),
        surface.height(),
        image::ColorType::Rgba8,
    )
    .unwrap_or_else(|e| panic!("failed to save {}: {e}", path.display()));
}

struct DiffMetrics {
    exact_pct: f64,
    le1_pct: f64,
    le2_pct: f64,
    mae: f64,
    max_err: u8,
}

fn diff_rgb(a: &Surface, b: &Surface) -> DiffMetrics {
    assert_eq!(a.width(), b.width());
    assert_eq!(a.height(), b.height());
    let ab = a.bytes();
    let bb = b.bytes();
    let n = (a.width() as usize) * (a.height() as usize);
    let mut exact = 0usize;
    let mut le1 = 0usize;
    let mut le2 = 0usize;
    let mut sum_err = 0u64;
    let mut max_err = 0u8;

    for i in 0..n {
        let o = i * 4;
        let dr = ab[o].abs_diff(bb[o]);
        let dg = ab[o + 1].abs_diff(bb[o + 1]);
        let db = ab[o + 2].abs_diff(bb[o + 2]);
        let m = dr.max(dg).max(db);
        if m == 0 {
            exact += 1;
        }
        if m <= 1 {
            le1 += 1;
        }
        if m <= 2 {
            le2 += 1;
        }
        sum_err += (dr as u64) + (dg as u64) + (db as u64);
        if m > max_err {
            max_err = m;
        }
    }

    DiffMetrics {
        exact_pct: (exact as f64) * 100.0 / (n as f64),
        le1_pct: (le1 as f64) * 100.0 / (n as f64),
        le2_pct: (le2 as f64) * 100.0 / (n as f64),
        mae: (sum_err as f64) / ((n * 3) as f64),
        max_err,
    }
}

#[test]
fn atn_darkhaunted_live_photoshop_27_2_oracle() {
    let atn_path = Path::new(ATN_PATH);
    let input_path = Path::new(ORACLE_DIR).join("input_portrait_512.png");
    if !atn_path.exists() || !input_path.exists() {
        eprintln!(
            "Skipping live Photoshop .atn oracle (missing {} or {})",
            atn_path.display(),
            input_path.display()
        );
        return;
    }

    let bytes = std::fs::read(atn_path).expect("read .atn file");
    let set = AtnActionSet::parse(&bytes).expect("parse v16 .atn file");
    assert_eq!(set.version, 16);
    assert_eq!(set.actions.len(), 10);

    let input = load_rgba8_png(&input_path);

    let cases = [
        ("Dark vintage action", "dark_vintage"),
        ("Dark night action", "dark_night"),
        ("Dark action", "dark_action"),
        ("Darker effect action", "darker_effect"),
        ("Ghost action", "ghost"),
        ("Mysterious dark action", "mysterious_dark"),
        ("Reduce noise [select original layer first]", "reduce_noise"),
        ("Sharpness [select original layer first]", "sharpness"),
    ];

    println!("\n=== RUSSET vs ADOBE PHOTOSHOP 27.2.0 — Dark & Haunted V9.atn ===");
    println!(
        "{:<44} | {:>5} | {:>7} | {:>7} | {:>7} | {:>7} | {:>6} | {:>4}",
        "Action", "Lyrs", "Time", "Exact%", "<=1%", "<=2%", "MAE", "Max"
    );
    println!("{}", "-".repeat(106));

    for (action_name, slug) in cases {
        let action = set
            .find_action(action_name)
            .unwrap_or_else(|| panic!("action '{action_name}' not found in .atn"));

        let mut doc = Document::new(slug, input.width(), input.height());
        doc.add_background_layer(input.clone());

        let t0 = Instant::now();
        let report = play_atn_action(&mut doc, action);
        let rendered = composite_document(&doc).expect("composite_document");
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

        let out_path = Path::new(ORACLE_DIR).join(format!("russet_{slug}.png"));
        save_rgba8_png(&out_path, &rendered);

        let ps_path = Path::new(ORACLE_DIR).join(format!("ps_{slug}.png"));
        let ps_img = load_rgba8_png(&ps_path);
        let m = diff_rgb(&rendered, &ps_img);

        println!(
            "{:<44} | {:>5} | {:>5.1}ms | {:>6.2}% | {:>6.2}% | {:>6.2}% | {:>6.3} | {:>4}",
            action_name,
            doc.layers.len(),
            elapsed_ms,
            m.exact_pct,
            m.le1_pct,
            m.le2_pct,
            m.mae,
            m.max_err
        );
        if !report.warnings.is_empty() {
            println!("   warnings: {:?}", report.warnings);
        }
    }
}

#[test]
fn atn_parser_rejects_invalid_version_and_empty_buffer() {
    assert!(AtnActionSet::parse(&[]).is_err());
    let mut bad_ver = Vec::new();
    bad_ver.extend_from_slice(&15u32.to_be_bytes());
    assert!(AtnActionSet::parse(&bad_ver).is_err());
}
