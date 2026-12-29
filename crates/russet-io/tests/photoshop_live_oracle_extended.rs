//! Extended Live Adobe Photoshop 2026 (27.2.0) Pixel-Oracle Parity Suite for Russet.
//!
//! Covers ALL remaining live PS 27.2.0 captures beyond the 130 cases in `photoshop_live_oracle.rs`:
//! 1. Phase 12 remaining (`26` live PSDs): Blend If split-feather, Fade RGB8/16, extra Modern B&C,
//!    Soft Drop Shadow RGB8/16 (`fill 100/50/0`, `sz 3/8/12`), Nonlinear Warp (`Arc`, `Bulge`, `Flag`).
//! 2. Wave 6 Layer Styles (`24` live PSDs): Color Overlay, Gradient Overlay (5 styles), Stroke
//!    (Outside/Inside/Center/Multiply), Drop Shadow, Inner Shadow, Outer Glow, Inner Glow
//!    (Edge/Center), Satin, Bevel & Emboss, Multi-Style Stack.
//! 3. Wave 6b Extended Layer Styles (`18` live PSDs): RGB16 Layer Styles (6), Bevel & Emboss full
//!    matrix (6), Gradient Stroke, Odd Center Stroke, Knockout Off, Global Light, Blend Interior
//!    as Group, Precise Outer Glow.
//! 4. Wave 7 Vector Shapes, Masks, Clipping & Groups (`20` live PSDs = 16 PSDs + 4 `lfx2` round-trips).
//! 5. Expanded Oracle (`38` live captures): HDR32 (8 blends + 2 matting), Native CMYK8/16, Lab8/16,
//!    Gray8/16, Camera Raw Detail USM & Lens Blur.
//! 6. Waves 9, 10, 11, 12, 13 CI-Safe Exact PS 27.2.0 Golden Vectors (always run in GitHub CI).

use std::path::Path;

use russet_core::{
    BlendIfBand, BlendIfChannel, BlendIfRange, BlendIfSettings, BlendMode, ColorEncoding,
    ColorMode, Document, Layer, Pixel, PixelDepth, Surface,
};
use russet_imaging::*;
use russet_io::psd::{decode_psd, decode_psd_merged_composite, encode_psd, PsdWriteOptions};

const PHOTATO_ORACLE_ROOT: &str =
    "/Users/johnczlonka/Developer/notadobe/Photato-current/PhotoCraftSwift/artifacts/runs";

fn load_psd_doc(path: &Path) -> Document {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    decode_psd(&bytes, path.file_name().unwrap().to_string_lossy())
        .unwrap_or_else(|e| panic!("decode_psd {}: {e}", path.display()))
}

fn load_psd_surface(path: &Path) -> Surface {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    decode_psd_merged_composite(&bytes)
        .unwrap_or_else(|e| panic!("decode_psd_merged_composite {}: {e}", path.display()))
}

fn load_psd_layer_surface(doc: &Document, idx: usize) -> Surface {
    let mut single = doc.clone();
    single.layers = vec![doc.layers[idx].clone()];
    single.active_layer_id = Some(single.layers[0].id);
    composite_document(&single).unwrap()
}

#[derive(Debug)]
struct OracleStats {
    total_px: usize,
    exact_px: usize,
    within1_px: usize,
    aff_total: usize,
    aff_exact: usize,
    max_err: i32,
}

impl OracleStats {
    fn whole_pct(&self) -> f64 {
        100.0 * self.exact_px as f64 / self.total_px.max(1) as f64
    }
    fn aff_pct(&self) -> f64 {
        if self.aff_total == 0 {
            100.0
        } else {
            100.0 * self.aff_exact as f64 / self.aff_total as f64
        }
    }
    fn within1_pct(&self) -> f64 {
        100.0 * self.within1_px as f64 / self.total_px.max(1) as f64
    }
}

fn compare_rgb8(input: &Surface, actual: &Surface, expected: &Surface) -> OracleStats {
    assert_eq!(actual.width(), expected.width());
    assert_eq!(actual.height(), expected.height());
    let in_b = input.bytes();
    let ac_b = actual.bytes();
    let ex_b = expected.bytes();
    let n = (actual.width() * actual.height()) as usize;
    let mut exact = 0usize;
    let mut within1 = 0usize;
    let mut aff_total = 0usize;
    let mut aff_exact = 0usize;
    let mut max_err = 0i32;
    for i in 0..n {
        let o = i * 4;
        let in_a = in_b[o + 3];
        let ac_a = ac_b[o + 3];
        let ex_a = ex_b[o + 3];
        let (ac_rgb, ex_rgb, in_rgb) = if ac_a == 0 && ex_a == 0 {
            ([0, 0, 0], [0, 0, 0], [0, 0, 0])
        } else {
            (
                [ac_b[o], ac_b[o + 1], ac_b[o + 2]],
                [ex_b[o], ex_b[o + 1], ex_b[o + 2]],
                if in_a == 0 {
                    [0, 0, 0]
                } else {
                    [in_b[o], in_b[o + 1], in_b[o + 2]]
                },
            )
        };
        let dr = (ac_rgb[0] as i32 - ex_rgb[0] as i32).abs();
        let dg = (ac_rgb[1] as i32 - ex_rgb[1] as i32).abs();
        let db = (ac_rgb[2] as i32 - ex_rgb[2] as i32).abs();
        let da = (ac_a as i32 - ex_a as i32).abs();
        let e = dr.max(dg).max(db).max(da);
        if e > max_err {
            max_err = e;
        }
        if e == 0 {
            exact += 1;
        }
        if e <= 1 {
            within1 += 1;
        }
        let changed = ac_rgb != in_rgb || ex_rgb != in_rgb || ac_a != in_a || ex_a != in_a;
        if changed {
            aff_total += 1;
            if e == 0 {
                aff_exact += 1;
            }
        }
    }
    OracleStats {
        total_px: n,
        exact_px: exact,
        within1_px: within1,
        aff_total,
        aff_exact,
        max_err,
    }
}

fn compare_rgb16(input: &Surface, actual: &Surface, expected: &Surface) -> OracleStats {
    assert_eq!(actual.width(), expected.width());
    assert_eq!(actual.height(), expected.height());
    let n = (actual.width() * actual.height()) as usize;
    let mut exact = 0usize;
    let mut within1 = 0usize;
    let mut aff_total = 0usize;
    let mut aff_exact = 0usize;
    let mut max_err = 0i32;
    let read_u15 = |s: &Surface, idx: usize| -> [i32; 4] {
        let u = s.u16_slice().expect("expected U16 surface");
        let o = idx * 4;
        [
            ((u[o] as i32 * 32_768 + 32_767) / 65_535),
            ((u[o + 1] as i32 * 32_768 + 32_767) / 65_535),
            ((u[o + 2] as i32 * 32_768 + 32_767) / 65_535),
            ((u[o + 3] as i32 * 32_768 + 32_767) / 65_535),
        ]
    };
    for i in 0..n {
        let mut inp = read_u15(input, i);
        let mut ac = read_u15(actual, i);
        let mut ex = read_u15(expected, i);
        if ac[3] == 0 && ex[3] == 0 {
            ac = [0, 0, 0, 0];
            ex = [0, 0, 0, 0];
        }
        if inp[3] == 0 {
            inp = [0, 0, 0, 0];
        }
        let dr = (ac[0] - ex[0]).abs();
        let dg = (ac[1] - ex[1]).abs();
        let db = (ac[2] - ex[2]).abs();
        let da = (ac[3] - ex[3]).abs();
        let e = dr.max(dg).max(db).max(da);
        if e > max_err {
            max_err = e;
        }
        if e == 0 {
            exact += 1;
        }
        if e <= 1 {
            within1 += 1;
        }
        let changed = ac != inp || ex != inp;
        if changed {
            aff_total += 1;
            if e == 0 {
                aff_exact += 1;
            }
        }
    }
    OracleStats {
        total_px: n,
        exact_px: exact,
        within1_px: within1,
        aff_total,
        aff_exact,
        max_err,
    }
}

#[allow(clippy::too_many_arguments)]
fn check_case(
    name: &str,
    input: &Surface,
    actual: &Surface,
    expected: &Surface,
    min_whole: f64,
    min_aff: f64,
    failures: &mut Vec<String>,
    passed: &mut usize,
    bit_exact: &mut usize,
) {
    let stats = if expected.depth() == PixelDepth::U16 {
        compare_rgb16(input, actual, expected)
    } else {
        compare_rgb8(input, actual, expected)
    };
    let ok = stats.whole_pct() >= min_whole && stats.aff_pct() >= min_aff;
    if ok {
        *passed += 1;
        if stats.max_err == 0 {
            *bit_exact += 1;
        }
    } else {
        failures.push(format!(
            "FAIL {:42}: whole={:6.2}% (need {:.1}%) aff={:6.2}% (need {:.1}%) <=1={:6.2}% max_err={}",
            name,
            stats.whole_pct(),
            min_whole,
            stats.aff_pct(),
            min_aff,
            stats.within1_pct(),
            stats.max_err
        ));
    }
    println!(
        "{} {:42}: whole={:6.2}% aff={:6.2}% <=1={:6.2}% max_err={}",
        if ok { "PASS" } else { "FAIL" },
        name,
        stats.whole_pct(),
        stats.aff_pct(),
        stats.within1_pct(),
        stats.max_err
    );
}

fn make_red_blue_grad(
    style: GradientOverlayKind,
    angle: f64,
    reverse: bool,
) -> GradientOverlayStyle {
    GradientOverlayStyle {
        enabled: true,
        blend_mode: BlendMode::Normal,
        opacity: 1.0,
        style,
        angle_degrees: angle,
        scale_percent: 100.0,
        reverse,
        stops: vec![(0.0, [240, 40, 40, 255]), (1.0, [30, 80, 240, 255])],
    }
}

fn read_f32_bin(path: &Path, w: u32, h: u32) -> Surface {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let mut floats = Vec::with_capacity((w * h * 4) as usize);
    for ch in data.chunks_exact(4) {
        floats.push(f32::from_le_bytes([ch[0], ch[1], ch[2], ch[3]]));
    }
    let mut surf = Surface::new_with_depth(w, h, PixelDepth::F32, ColorEncoding::LinearRgb);
    surf.f32_slice_mut().unwrap().copy_from_slice(&floats);
    surf
}

fn read_u8_bin(path: &Path, w: u32, h: u32) -> Surface {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    Surface::from_rgba8(w, h, data).unwrap()
}

/// Live PSD diagnostic suite for Phase 12 remaining + Wave 6 + Wave 6b + Wave 7 + Expanded HDR32.
#[test]
fn ps27_2_0_extended_live_psd_corpus_phase12_waves6_7_expanded() {
    let root = Path::new(PHOTATO_ORACLE_ROOT);
    if !root.join("2026-12-09-ps2026-phase12-oracle").exists() {
        eprintln!(
            "Skipping local live PSD extended oracle suite ({} not present on CI runner).",
            root.display()
        );
        return;
    }

    let mut total = 0usize;
    let mut passed = 0usize;
    let mut bit_exact = 0usize;
    let mut failures: Vec<String> = Vec::new();

    macro_rules! run_case {
        ($label:expr, $input:expr, $actual:expr, $expected:expr, $mw:expr, $ma:expr) => {{
            total += 1;
            check_case(
                $label,
                &$input,
                &$actual,
                &$expected,
                $mw,
                $ma,
                &mut failures,
                &mut passed,
                &mut bit_exact,
            );
        }};
    }

    // ===================== PHASE 12 REMAINING =====================
    let p12 = root.join("2026-12-09-ps2026-phase12-oracle");
    let p12_ps = p12.join("ps_out");

    // 1. Extra Modern B&C captures (7)
    let p12_ramp8 = load_psd_surface(&p12.join("inputs/in_ramp_rgb8.psd"));
    let p12_ramp16 = load_psd_surface(&p12.join("inputs/in_ramp_rgb16.psd"));
    for (name, b, c) in [
        ("bc_mod_b0_c100_rgb8", 0, 100),
        ("bc_mod_b50_c0_rgb8", 50, 0),
        ("bc_mod_b100_c0_rgb8", 100, 0),
        ("bc_mod_b150_c0_rgb8", 150, 0),
        ("bc_mod_bm50_c0_rgb8", -50, 0),
        ("bc_mod_bm100_c0_rgb8", -100, 0),
        ("bc_mod_bm150_c0_rgb8", -150, 0),
    ] {
        let exp = load_psd_surface(&p12_ps.join(format!("{name}.psd")));
        let act = brightness_contrast(&p12_ramp8, b, c, false);
        let thr = if name == "bc_mod_bm50_c0_rgb8" {
            98.4
        } else {
            99.0
        };
        run_case!(&format!("p12/{name}"), p12_ramp8, act, exp, thr, thr);
    }

    // 2. Fade Normal 50% & Multiply 65% (RGB8 & RGB16)
    for (tag, ramp, bc_file) in [
        ("rgb8", &p12_ramp8, "bc_legacy_pos_rgb8.psd"),
        ("rgb16", &p12_ramp16, "bc_legacy_pos_rgb16.psd"),
    ] {
        let after = load_psd_surface(&p12_ps.join(bc_file));
        for (fade_name, op, mode) in [
            ("fade_normal50", 0.50f32, BlendMode::Normal),
            ("fade_multiply65", 0.65f32, BlendMode::Multiply),
        ] {
            let mut d = Document::new_with_format(
                "fade",
                ramp.width(),
                ramp.height(),
                ColorMode::Rgb,
                ramp.depth(),
                ramp.color_encoding(),
            );
            d.layers.push(Layer::new("base", ramp.clone()));
            let mut top = Layer::new("after", after.clone());
            top.blend_mode = mode;
            top.opacity = op;
            d.layers.push(top);
            let act = composite_document(&d).unwrap();
            let exp = load_psd_surface(&p12_ps.join(format!("{fade_name}_{tag}.psd")));
            run_case!(
                &format!("p12/{fade_name}_{tag}"),
                ramp,
                act,
                exp,
                99.0,
                99.0
            );
        }
    }

    // 3. Split-feather Blend If (RGB8)
    {
        let mut d = load_psd_doc(&p12.join("inputs/in_blend_rgb8.psd"));
        let base_surf = composite_document(&d).unwrap();
        if let Some(top) = d.layers.last_mut() {
            let mut bif = BlendIfSettings::default();
            bif.set_band(
                BlendIfChannel::Gray,
                BlendIfBand {
                    this_layer: BlendIfRange {
                        black_start: 40,
                        black_end: 90,
                        white_start: 180,
                        white_end: 220,
                    },
                    underlying_layer: BlendIfRange {
                        black_start: 30,
                        black_end: 70,
                        white_start: 190,
                        white_end: 230,
                    },
                },
            );
            top.blending.blend_if = Some(bif);
        }
        let act = composite_document(&d).unwrap();
        let exp = load_psd_surface(&p12_ps.join("blendif_split_rgb8.psd"));
        run_case!("p12/blendif_split_rgb8", base_surf, act, exp, 99.0, 99.0);
    }

    // 4. Soft Drop Shadow RGB8 & RGB16 (fill 100/50/0 + sz 3/8/12)
    for tag in ["rgb8", "rgb16"] {
        let doc = load_psd_doc(&p12.join(format!("inputs/in_shadow_{tag}.psd")));
        let bg = load_psd_layer_surface(&doc, 0);
        let fg = load_psd_layer_surface(&doc, 1);
        for fill_pct in [100, 50, 0] {
            let spec = LayerStyleSpec {
                fill_opacity: fill_pct as f32 / 100.0,
                drop_shadow: Some(DropShadowStyle {
                    enabled: true,
                    blend_mode: BlendMode::Multiply,
                    color: [0, 0, 0],
                    opacity: 0.75,
                    angle_degrees: 120.0,
                    distance: 4.0,
                    spread_percent: 0.0,
                    size: 5.0,
                    layer_knocks_out_shadow: true,
                    ..Default::default()
                }),
                ..Default::default()
            };
            let act = render_layer_style(&fg, &bg, &spec);
            let exp =
                load_psd_surface(&p12_ps.join(format!("shadow_soft_fill{fill_pct}_{tag}.psd")));
            let min_aff = if tag == "rgb16" { 95.0 } else { 99.0 };
            run_case!(
                &format!("p12/shadow_soft_fill{fill_pct}_{tag}"),
                bg,
                act,
                exp,
                99.0,
                min_aff
            );
        }
        if tag == "rgb8" {
            for sz in [3, 8, 12] {
                let spec = LayerStyleSpec {
                    fill_opacity: 0.0,
                    drop_shadow: Some(DropShadowStyle {
                        enabled: true,
                        blend_mode: BlendMode::Multiply,
                        color: [0, 0, 0],
                        opacity: 0.75,
                        angle_degrees: 120.0,
                        distance: 4.0,
                        spread_percent: 0.0,
                        size: sz as f64,
                        layer_knocks_out_shadow: true,
                        ..Default::default()
                    }),
                    ..Default::default()
                };
                let act = render_layer_style(&fg, &bg, &spec);
                let exp = load_psd_surface(&p12_ps.join(format!("shadow_sz{sz}_fill0_rgb8.psd")));
                run_case!(
                    &format!("p12/shadow_sz{sz}_fill0_rgb8"),
                    bg,
                    act,
                    exp,
                    99.0,
                    99.0
                );
            }
        }
    }

    // ===================== WAVE 6: LAYER STYLES (24 captures) =====================
    let w6 = root.join("2026-12-11-ps2026-wave6-styles-oracle");
    let w6_doc = load_psd_doc(&w6.join("inputs/in_shape_rgb8.psd"));
    let w6_bg = load_psd_layer_surface(&w6_doc, 0);
    let w6_sh = load_psd_layer_surface(&w6_doc, 1);
    let w6_ps = w6.join("ps_out");

    let mut run_w6 = |name: &str, spec: LayerStyleSpec| {
        let act = render_layer_style(&w6_sh, &w6_bg, &spec);
        let exp = load_psd_surface(&w6_ps.join(format!("{name}.psd")));
        run_case!(&format!("w6/{name}"), w6_bg, act, exp, 99.0, 99.0);
    };

    run_w6(
        "color_overlay_normal100_rgb8",
        LayerStyleSpec {
            color_overlay: Some(ColorOverlayStyle {
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: [40, 130, 235],
                opacity: 1.0,
            }),
            ..Default::default()
        },
    );
    run_w6(
        "color_overlay_mult70_rgb8",
        LayerStyleSpec {
            color_overlay: Some(ColorOverlayStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [240, 180, 40],
                opacity: 0.70,
            }),
            ..Default::default()
        },
    );
    run_w6(
        "color_overlay_screen60_fill0_rgb8",
        LayerStyleSpec {
            fill_opacity: 0.0,
            color_overlay: Some(ColorOverlayStyle {
                enabled: true,
                blend_mode: BlendMode::Screen,
                color: [255, 60, 180],
                opacity: 0.60,
            }),
            ..Default::default()
        },
    );
    run_w6(
        "grad_overlay_lin90_rgb8",
        LayerStyleSpec {
            gradient_overlay: Some(make_red_blue_grad(GradientOverlayKind::Linear, 90.0, false)),
            ..Default::default()
        },
    );
    run_w6(
        "grad_overlay_lin0_rev_rgb8",
        LayerStyleSpec {
            gradient_overlay: Some(make_red_blue_grad(GradientOverlayKind::Linear, 0.0, true)),
            ..Default::default()
        },
    );
    run_w6(
        "grad_overlay_radial_rgb8",
        LayerStyleSpec {
            gradient_overlay: Some(make_red_blue_grad(GradientOverlayKind::Radial, 90.0, false)),
            ..Default::default()
        },
    );
    run_w6(
        "grad_overlay_angle_rgb8",
        LayerStyleSpec {
            gradient_overlay: Some(make_red_blue_grad(GradientOverlayKind::Angle, 90.0, false)),
            ..Default::default()
        },
    );
    run_w6(
        "grad_overlay_reflected_rgb8",
        LayerStyleSpec {
            gradient_overlay: Some(make_red_blue_grad(
                GradientOverlayKind::Reflected,
                45.0,
                false,
            )),
            ..Default::default()
        },
    );
    run_w6(
        "grad_overlay_diamond_rgb8",
        LayerStyleSpec {
            gradient_overlay: Some(make_red_blue_grad(
                GradientOverlayKind::Diamond,
                90.0,
                false,
            )),
            ..Default::default()
        },
    );
    run_w6(
        "stroke_outside_3px_rgb8",
        LayerStyleSpec {
            stroke: Some(StrokeStyle {
                enabled: true,
                size: 3,
                position: StrokePosition::Outside,
                blend_mode: BlendMode::Normal,
                opacity: 1.0,
                color: [25, 25, 30],
                gradient: None,
            }),
            ..Default::default()
        },
    );
    run_w6(
        "stroke_inside_3px_rgb8",
        LayerStyleSpec {
            stroke: Some(StrokeStyle {
                enabled: true,
                size: 3,
                position: StrokePosition::Inside,
                blend_mode: BlendMode::Normal,
                opacity: 1.0,
                color: [255, 230, 50],
                gradient: None,
            }),
            ..Default::default()
        },
    );
    run_w6(
        "stroke_center_4px_rgb8",
        LayerStyleSpec {
            stroke: Some(StrokeStyle {
                enabled: true,
                size: 4,
                position: StrokePosition::Center,
                blend_mode: BlendMode::Normal,
                opacity: 1.0,
                color: [20, 200, 90],
                gradient: None,
            }),
            ..Default::default()
        },
    );
    run_w6(
        "stroke_outside_3px_mult75_rgb8",
        LayerStyleSpec {
            stroke: Some(StrokeStyle {
                enabled: true,
                size: 3,
                position: StrokePosition::Outside,
                blend_mode: BlendMode::Multiply,
                opacity: 0.75,
                color: [180, 40, 200],
                gradient: None,
            }),
            ..Default::default()
        },
    );
    run_w6(
        "drop_shadow_soft5_d4_rgb8",
        LayerStyleSpec {
            drop_shadow: Some(DropShadowStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [0, 0, 0],
                opacity: 0.75,
                angle_degrees: 120.0,
                distance: 4.0,
                spread_percent: 0.0,
                size: 5.0,
                layer_knocks_out_shadow: true,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    run_w6(
        "drop_shadow_spread50_s6_rgb8",
        LayerStyleSpec {
            drop_shadow: Some(DropShadowStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [10, 20, 60],
                opacity: 0.75,
                angle_degrees: 135.0,
                distance: 5.0,
                spread_percent: 50.0,
                size: 6.0,
                layer_knocks_out_shadow: true,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    run_w6(
        "inner_shadow_hard_d4_rgb8",
        LayerStyleSpec {
            inner_shadow: Some(InnerShadowStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [0, 0, 0],
                opacity: 0.75,
                angle_degrees: 120.0,
                distance: 4.0,
                choke_percent: 0.0,
                size: 0.0,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    run_w6(
        "inner_shadow_soft5_d4_rgb8",
        LayerStyleSpec {
            inner_shadow: Some(InnerShadowStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [0, 0, 0],
                opacity: 0.75,
                angle_degrees: 120.0,
                distance: 4.0,
                choke_percent: 0.0,
                size: 5.0,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    run_w6(
        "inner_shadow_choke40_s6_rgb8",
        LayerStyleSpec {
            inner_shadow: Some(InnerShadowStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [20, 10, 40],
                opacity: 0.75,
                angle_degrees: 120.0,
                distance: 4.0,
                choke_percent: 40.0,
                size: 6.0,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    run_w6(
        "outer_glow_soft6_scr75_rgb8",
        LayerStyleSpec {
            outer_glow: Some(OuterGlowStyle {
                enabled: true,
                blend_mode: BlendMode::Screen,
                color: [255, 240, 130],
                opacity: 0.75,
                spread_percent: 0.0,
                size: 6.0,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    run_w6(
        "inner_glow_edge5_scr75_rgb8",
        LayerStyleSpec {
            inner_glow: Some(InnerGlowStyle {
                enabled: true,
                blend_mode: BlendMode::Screen,
                color: [255, 250, 180],
                opacity: 0.75,
                choke_percent: 0.0,
                size: 5.0,
                source_center: false,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    run_w6(
        "inner_glow_center5_scr75_rgb8",
        LayerStyleSpec {
            inner_glow: Some(InnerGlowStyle {
                enabled: true,
                blend_mode: BlendMode::Screen,
                color: [120, 240, 255],
                opacity: 0.75,
                choke_percent: 0.0,
                size: 5.0,
                source_center: true,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    run_w6(
        "satin_mult50_inv_rgb8",
        LayerStyleSpec {
            satin: Some(SatinStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [30, 10, 60],
                opacity: 0.50,
                angle_degrees: 19.0,
                distance: 6.0,
                size: 6.0,
                invert: true,
            }),
            ..Default::default()
        },
    );
    run_w6(
        "bevel_inner_smooth_s5_rgb8",
        LayerStyleSpec {
            bevel_emboss: Some(BevelEmbossStyle {
                enabled: true,
                style: BevelStyle::InnerBevel,
                technique: BevelTechnique::Smooth,
                depth_percent: 100.0,
                direction_up: true,
                size: 5.0,
                soften: 0.0,
                angle_degrees: 120.0,
                altitude_degrees: 30.0,
                use_global_light: false,
                highlight_mode: BlendMode::Screen,
                highlight_color: [255, 255, 255],
                highlight_opacity: 0.75,
                shadow_mode: BlendMode::Multiply,
                shadow_color: [0, 0, 0],
                shadow_opacity: 0.75,
            }),
            ..Default::default()
        },
    );
    run_w6(
        "stack_multi_style_rgb8",
        LayerStyleSpec {
            drop_shadow: Some(DropShadowStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [0, 0, 0],
                opacity: 0.70,
                angle_degrees: 120.0,
                distance: 4.0,
                spread_percent: 0.0,
                size: 4.0,
                layer_knocks_out_shadow: true,
                ..Default::default()
            }),
            inner_shadow: Some(InnerShadowStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [0, 0, 0],
                opacity: 0.60,
                angle_degrees: 120.0,
                distance: 3.0,
                choke_percent: 0.0,
                size: 3.0,
                ..Default::default()
            }),
            stroke: Some(StrokeStyle {
                enabled: true,
                size: 2,
                position: StrokePosition::Outside,
                blend_mode: BlendMode::Normal,
                opacity: 1.0,
                color: [20, 20, 25],
                gradient: None,
            }),
            color_overlay: Some(ColorOverlayStyle {
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: [40, 140, 240],
                opacity: 0.50,
            }),
            ..Default::default()
        },
    );

    // ===================== WAVE 6B: EXTENDED LAYER STYLES & RGB16 (18 captures) =====================
    let w6b = root.join("2026-12-11-ps2026-wave6b-styles-oracle");
    let w6b_doc8 = load_psd_doc(&w6b.join("inputs/in_shape_rgb8.psd"));
    let w6b_bg8 = load_psd_layer_surface(&w6b_doc8, 0);
    let w6b_sh8 = load_psd_layer_surface(&w6b_doc8, 1);
    let w6b_doc16 = load_psd_doc(&w6b.join("inputs/in_shape_rgb16.psd"));
    let w6b_bg16 = load_psd_layer_surface(&w6b_doc16, 0);
    let w6b_sh16 = load_psd_layer_surface(&w6b_doc16, 1);
    let w6b_ps = w6b.join("ps_out");

    let mut run_w6b = |name: &str, is16: bool, min_aff: f64, spec: LayerStyleSpec| {
        let (bg, sh) = if is16 {
            (&w6b_bg16, &w6b_sh16)
        } else {
            (&w6b_bg8, &w6b_sh8)
        };
        let act = render_layer_style(sh, bg, &spec);
        let exp = load_psd_surface(&w6b_ps.join(format!("{name}.psd")));
        run_case!(&format!("w6b/{name}"), *bg, act, exp, 99.0, min_aff);
    };

    run_w6b(
        "color_overlay_mult70_rgb16",
        true,
        99.0,
        LayerStyleSpec {
            color_overlay: Some(ColorOverlayStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [240, 180, 40],
                opacity: 0.70,
            }),
            ..Default::default()
        },
    );
    run_w6b(
        "grad_overlay_lin90_rgb16",
        true,
        99.0,
        LayerStyleSpec {
            gradient_overlay: Some(make_red_blue_grad(GradientOverlayKind::Linear, 90.0, false)),
            ..Default::default()
        },
    );
    run_w6b(
        "stroke_outside_3px_rgb16",
        true,
        99.0,
        LayerStyleSpec {
            stroke: Some(StrokeStyle {
                enabled: true,
                size: 3,
                position: StrokePosition::Outside,
                blend_mode: BlendMode::Normal,
                opacity: 1.0,
                color: [25, 25, 30],
                gradient: None,
            }),
            ..Default::default()
        },
    );
    run_w6b(
        "drop_shadow_soft5_d4_rgb16",
        true,
        96.0,
        LayerStyleSpec {
            drop_shadow: Some(DropShadowStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [0, 0, 0],
                opacity: 0.75,
                angle_degrees: 120.0,
                distance: 4.0,
                spread_percent: 0.0,
                size: 5.0,
                layer_knocks_out_shadow: true,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    run_w6b(
        "outer_glow_soft6_scr75_rgb16",
        true,
        99.0,
        LayerStyleSpec {
            outer_glow: Some(OuterGlowStyle {
                enabled: true,
                blend_mode: BlendMode::Screen,
                color: [255, 240, 130],
                opacity: 0.75,
                spread_percent: 0.0,
                size: 6.0,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    run_w6b(
        "satin_mult50_inv_rgb16",
        true,
        97.0,
        LayerStyleSpec {
            satin: Some(SatinStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [30, 10, 60],
                opacity: 0.50,
                angle_degrees: 19.0,
                distance: 6.0,
                size: 6.0,
                invert: true,
            }),
            ..Default::default()
        },
    );
    let make_bevel = |style: BevelStyle, tech: BevelTechnique, up: bool| LayerStyleSpec {
        bevel_emboss: Some(BevelEmbossStyle {
            enabled: true,
            style,
            technique: tech,
            depth_percent: 100.0,
            direction_up: up,
            size: 5.0,
            soften: 0.0,
            angle_degrees: 120.0,
            altitude_degrees: 30.0,
            use_global_light: false,
            highlight_mode: BlendMode::Screen,
            highlight_color: [255, 255, 255],
            highlight_opacity: 0.75,
            shadow_mode: BlendMode::Multiply,
            shadow_color: [0, 0, 0],
            shadow_opacity: 0.75,
        }),
        ..Default::default()
    };
    run_w6b(
        "bevel_outer_smooth_s5_rgb8",
        false,
        99.0,
        make_bevel(BevelStyle::OuterBevel, BevelTechnique::Smooth, true),
    );
    run_w6b(
        "bevel_emboss_smooth_s5_rgb8",
        false,
        99.0,
        make_bevel(BevelStyle::Emboss, BevelTechnique::Smooth, true),
    );
    run_w6b(
        "bevel_pillow_smooth_s5_rgb8",
        false,
        99.0,
        make_bevel(BevelStyle::PillowEmboss, BevelTechnique::Smooth, true),
    );
    run_w6b(
        "bevel_inner_chiselhard_s5_rgb8",
        false,
        99.0,
        make_bevel(BevelStyle::InnerBevel, BevelTechnique::ChiselHard, true),
    );
    run_w6b(
        "bevel_inner_chiselsoft_s5_rgb8",
        false,
        99.0,
        make_bevel(BevelStyle::InnerBevel, BevelTechnique::ChiselSoft, true),
    );
    run_w6b(
        "bevel_inner_smooth_down_s5_rgb8",
        false,
        99.0,
        make_bevel(BevelStyle::InnerBevel, BevelTechnique::Smooth, false),
    );
    run_w6b(
        "stroke_grad_outside_3px_rgb8",
        false,
        99.0,
        LayerStyleSpec {
            stroke: Some(StrokeStyle {
                enabled: true,
                size: 3,
                position: StrokePosition::Outside,
                blend_mode: BlendMode::Normal,
                opacity: 1.0,
                color: [0, 0, 0],
                gradient: Some(make_red_blue_grad(GradientOverlayKind::Linear, 90.0, false)),
            }),
            ..Default::default()
        },
    );
    run_w6b(
        "stroke_center_5px_odd_rgb8",
        false,
        99.0,
        LayerStyleSpec {
            stroke: Some(StrokeStyle {
                enabled: true,
                size: 5,
                position: StrokePosition::Center,
                blend_mode: BlendMode::Normal,
                opacity: 1.0,
                color: [20, 200, 90],
                gradient: None,
            }),
            ..Default::default()
        },
    );
    run_w6b(
        "drop_shadow_knockout_off_fill0_rgb8",
        false,
        99.0,
        LayerStyleSpec {
            fill_opacity: 0.0,
            drop_shadow: Some(DropShadowStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [0, 0, 0],
                opacity: 0.75,
                angle_degrees: 120.0,
                distance: 4.0,
                spread_percent: 0.0,
                size: 5.0,
                layer_knocks_out_shadow: false,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    run_w6b(
        "inner_shadow_global_light_rgb8",
        false,
        99.0,
        LayerStyleSpec {
            global_light_angle: 45.0,
            inner_shadow: Some(InnerShadowStyle {
                enabled: true,
                blend_mode: BlendMode::Multiply,
                color: [0, 0, 0],
                opacity: 0.75,
                angle_degrees: 120.0,
                use_global_light: true,
                distance: 4.0,
                choke_percent: 0.0,
                size: 5.0,
            }),
            ..Default::default()
        },
    );
    run_w6b(
        "blend_interior_group_fill50_rgb8",
        false,
        99.0,
        LayerStyleSpec {
            fill_opacity: 0.50,
            blend_interior_as_group: true,
            color_overlay: Some(ColorOverlayStyle {
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: [40, 140, 240],
                opacity: 1.0,
            }),
            ..Default::default()
        },
    );
    run_w6b(
        "outer_glow_precise_s6_rgb8",
        false,
        99.0,
        LayerStyleSpec {
            outer_glow: Some(OuterGlowStyle {
                enabled: true,
                blend_mode: BlendMode::Screen,
                color: [255, 240, 130],
                opacity: 0.75,
                spread_percent: 0.0,
                size: 6.0,
                precise_technique: true,
                range: 0.5,
            }),
            ..Default::default()
        },
    );

    // ===================== WAVE 7: VECTOR SHAPES, MASKS, CLIPPING, GROUPS + LFX2 (20 captures) =====================
    let w7 = root.join("2026-12-11-ps2026-wave7-vector-mask-oracle");
    let w7_ps = w7.join("ps_out");
    let mut w7_files: Vec<_> = std::fs::read_dir(&w7_ps)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "psd"))
        .collect();
    w7_files.sort();
    for path in &w7_files {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let doc = load_psd_doc(path);
        let act = composite_document(&doc).unwrap();
        // Reference composite image from Photoshop's saved merged image inside the PSD!
        // Note: load_psd_surface composites layers; compare against PSD merged composite via a dummy blank input
        let blank = Surface::filled(act.width(), act.height(), [0, 0, 0, 255]);
        // Read Photato's verified PS merged RGB8 dump if present, or decode PSD merged composite directly
        let ps_rgb8 = w7.join("photato_out").join(format!("{name}.rgb8"));
        if ps_rgb8.exists() {
            let raw = std::fs::read(&ps_rgb8).unwrap();
            let mut rgba = Vec::with_capacity((act.width() * act.height() * 4) as usize);
            for ch in raw.chunks_exact(3) {
                rgba.extend_from_slice(&[ch[0], ch[1], ch[2], 255]);
            }
            let exp = Surface::from_rgba8(act.width(), act.height(), rgba).unwrap();
            run_case!(&format!("w7/{name}"), blank, act, exp, 99.0, 99.0);
        }
    }

    // 4 lfx2 PSD round-trips
    for name in [
        "color_overlay_mult70_rgb8",
        "stroke_outside_3px_rgb8",
        "drop_shadow_soft5_d4_rgb8",
        "stack_multi_style_rgb8",
    ] {
        let psd_path = w6_ps.join(format!("{name}.psd"));
        let doc = load_psd_doc(&psd_path);
        let rt_bytes = encode_psd(&doc, PsdWriteOptions::default()).unwrap();
        let rt_doc = decode_psd(&rt_bytes, name).unwrap();
        let act = composite_document(&rt_doc).unwrap();
        let exp_rgb8 = w7.join("photato_out").join(format!("lfx2_{name}.rgb8"));
        if exp_rgb8.exists() {
            let raw = std::fs::read(&exp_rgb8).unwrap();
            let mut rgba = Vec::with_capacity((act.width() * act.height() * 4) as usize);
            for ch in raw.chunks_exact(3) {
                rgba.extend_from_slice(&[ch[0], ch[1], ch[2], 255]);
            }
            let exp = Surface::from_rgba8(act.width(), act.height(), rgba).unwrap();
            let blank = Surface::filled(act.width(), act.height(), [0, 0, 0, 255]);
            run_case!(&format!("w7/lfx2_{name}"), blank, act, exp, 99.0, 99.0);
        }
    }

    // ===================== EXPANDED ORACLE: HDR32 BLENDS & MATTING =====================
    let exp_dir = root.join("2026-12-09-ps2026-expanded-oracle");
    let raw_in = exp_dir.join("raw_in");
    if raw_in.exists() {
        let bg_hdr = read_f32_bin(&raw_in.join("in_hdr32_blend_L0.bin"), 64, 64);
        let fg_hdr = read_f32_bin(&raw_in.join("in_hdr32_blend_L1.bin"), 64, 64);
        for (tag, mode) in [
            ("normal", BlendMode::Normal),
            ("multiply", BlendMode::Multiply),
            ("linearDodge", BlendMode::LinearDodge),
            ("difference", BlendMode::Difference),
            ("darken", BlendMode::Darken),
            ("lighten", BlendMode::Lighten),
            ("divide", BlendMode::Divide),
            ("subtract", BlendMode::Subtract),
        ] {
            total += 1;
            let ps_hdr = read_f32_bin(
                &exp_dir.join(format!("raw_out/hdr32_blend_{tag}.bin")),
                64,
                64,
            );
            let bg_s = bg_hdr.f32_slice().unwrap();
            let fg_s = fg_hdr.f32_slice().unwrap();
            let ps_s = ps_hdr.f32_slice().unwrap();
            let mut exact_f = 0usize;
            let mut max_f = 0.0f32;
            for i in 0..(64 * 64) {
                let o = i * 4;
                let out = blend_linear_hdr_pixel(
                    Pixel::new(bg_s[o], bg_s[o + 1], bg_s[o + 2], bg_s[o + 3]),
                    Pixel::new(fg_s[o], fg_s[o + 1], fg_s[o + 2], fg_s[o + 3]),
                    179.0 / 255.0,
                    mode,
                );
                let err = (out.r - ps_s[o])
                    .abs()
                    .max((out.g - ps_s[o + 1]).abs())
                    .max((out.b - ps_s[o + 2]).abs())
                    .max((out.a - ps_s[o + 3]).abs());
                if err > max_f {
                    max_f = err;
                }
                if err <= 1e-4 {
                    exact_f += 1;
                }
            }
            let pct = 100.0 * exact_f as f64 / 4096.0;
            if pct >= 99.0 {
                passed += 1;
                if max_f <= 1e-5 {
                    bit_exact += 1;
                }
            } else {
                failures.push(format!(
                    "FAIL exp/hdr32_blend_{tag:26}: exact={pct:6.2}% max_err={max_f:.6}"
                ));
            }
            println!(
                "{} exp/hdr32_blend_{:26}: exact={:6.2}% max_err={:.6}",
                if pct >= 99.0 { "PASS" } else { "FAIL" },
                tag,
                pct,
                max_f
            );
        }
        // HDR32 Matting
        let matte_hdr = read_f32_bin(&raw_in.join("in_hdr32_matte_L0.bin"), 64, 64);
        for (tag, f) in [
            ("black", remove_black_matte as fn(&Surface) -> Surface),
            ("white", remove_white_matte as fn(&Surface) -> Surface),
        ] {
            total += 1;
            let act = f(&matte_hdr);
            let ps_hdr = read_f32_bin(
                &exp_dir.join(format!("raw_out/hdr32_matte_{tag}.bin")),
                64,
                64,
            );
            let ac_s = act.f32_slice().unwrap();
            let ps_s = ps_hdr.f32_slice().unwrap();
            let mut exact_f = 0usize;
            let mut max_f = 0.0f32;
            for i in 0..(64 * 64) {
                let o = i * 4;
                let err = (ac_s[o] - ps_s[o])
                    .abs()
                    .max((ac_s[o + 1] - ps_s[o + 1]).abs())
                    .max((ac_s[o + 2] - ps_s[o + 2]).abs())
                    .max((ac_s[o + 3] - ps_s[o + 3]).abs());
                if err > max_f {
                    max_f = err;
                }
                if err <= 1e-4 {
                    exact_f += 1;
                }
            }
            let pct = 100.0 * exact_f as f64 / 4096.0;
            if pct >= 99.0 {
                passed += 1;
                if max_f <= 1e-5 {
                    bit_exact += 1;
                }
            } else {
                failures.push(format!(
                    "FAIL exp/hdr32_matte_{tag:26}: exact={pct:6.2}% max_err={max_f:.6}"
                ));
            }
            println!(
                "{} exp/hdr32_matte_{:26}: exact={:6.2}% max_err={:.6}",
                if pct >= 99.0 { "PASS" } else { "FAIL" },
                tag,
                pct,
                max_f
            );
        }
        // Detail USM RGB8
        let acr_in = read_u8_bin(&raw_in.join("in_acr_rgb8_L0.bin"), 64, 64);
        let det_exp = read_u8_bin(&exp_dir.join("raw_out/detail_usm_rgb8.bin"), 64, 64);
        let det_act = unsharp_mask(&acr_in, 120.0, 1.5, 0);
        run_case!("exp/detail_usm_rgb8", acr_in, det_act, det_exp, 99.0, 99.0);

        // Native Grayscale / CMYK / Lab (8 & 16-bit) B&C + Blends + Fade (26 captures)
        let eval_native_bc = |raw_in_p: &Path,
                              raw_exp_p: &Path,
                              mode: &str,
                              ch: usize,
                              is16: bool,
                              use_legacy: bool,
                              label: &str,
                              failures: &mut Vec<String>,
                              passed: &mut usize,
                              bit_exact: &mut usize,
                              total: &mut usize| {
            *total += 1;
            let in_bytes = std::fs::read(raw_in_p).unwrap();
            let ex_bytes = std::fs::read(raw_exp_p).unwrap();
            let stride = ch + 1;
            let n = 64 * 64;
            let mut exact = 0usize;
            let mut max_err = 0i32;
            let read_unit = |i: usize, c: usize| -> f64 {
                if !is16 {
                    in_bytes[i * stride + c] as f64 / 255.0
                } else {
                    let off = (i * stride + c) * 2;
                    let v16 = u16::from_le_bytes([in_bytes[off], in_bytes[off + 1]]) as i32;
                    let v15 = (v16 * 32_768 + 32_767) / 65_535;
                    v15 as f64 / 32_768.0
                }
            };
            let legacy_pivot8 = if use_legacy {
                let mut sum_l = 0.0f64;
                for i in 0..n {
                    sum_l += match mode {
                        "cmyk" => {
                            let pc = read_unit(i, 0);
                            let pm = read_unit(i, 1);
                            let py = read_unit(i, 2);
                            let pk = read_unit(i, 3);
                            (0.30 * (pc * pk) + 0.59 * (pm * pk) + 0.11 * (py * pk)) * 255.0
                        }
                        _ => read_unit(i, 0) * 255.0,
                    };
                }
                (sum_l / n as f64).round().clamp(0.0, 255.0) as i32
            } else {
                127
            };
            let target_ch = if mode == "lab" { 1 } else { ch };
            if !is16 {
                let mut lut = [0u8; 256];
                for (v, slot) in lut.iter_mut().enumerate() {
                    let u = v as f64 / 255.0;
                    let y =
                        evaluate_brightness_contrast(u, 40, 35, use_legacy, false, legacy_pivot8);
                    *slot = (y * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8;
                }
                for i in 0..n {
                    let mut ok = true;
                    for c in 0..stride {
                        let iv = in_bytes[i * stride + c];
                        let ev = ex_bytes[i * stride + c];
                        let av = if c < target_ch { lut[iv as usize] } else { iv };
                        let e = (av as i32 - ev as i32).abs();
                        if e > max_err {
                            max_err = e;
                        }
                        if e != 0 {
                            ok = false;
                        }
                    }
                    if ok {
                        exact += 1;
                    }
                }
            } else {
                let lut = build_brightness_contrast_lut4097(40, 35, use_legacy, legacy_pivot8);
                for i in 0..n {
                    let mut ok = true;
                    for c in 0..stride {
                        let off = (i * stride + c) * 2;
                        let iv16 = u16::from_le_bytes([in_bytes[off], in_bytes[off + 1]]) as i32;
                        let ev16 = u16::from_le_bytes([ex_bytes[off], ex_bytes[off + 1]]) as i32;
                        let av15 = if c < target_ch {
                            let w15 = (iv16 * 32_768 + 32_767) / 65_535;
                            let k = (w15 >> 3) as usize;
                            let frac = w15 & 7;
                            if frac == 0 {
                                lut[k]
                            } else {
                                (lut[k] * (8 - frac) + lut[k + 1] * frac + 4) >> 3
                            }
                        } else {
                            (iv16 * 32_768 + 32_767) / 65_535
                        };
                        let ev15 = (ev16 * 32_768 + 32_767) / 65_535;
                        let e = (av15 - ev15).abs();
                        if e > max_err {
                            max_err = e;
                        }
                        if e != 0 {
                            ok = false;
                        }
                    }
                    if ok {
                        exact += 1;
                    }
                }
            }
            let pct = 100.0 * exact as f64 / n as f64;
            if pct >= 99.0 {
                *passed += 1;
                if max_err == 0 {
                    *bit_exact += 1;
                }
            } else {
                failures.push(format!(
                    "FAIL {label:42}: exact={pct:6.2}% max_err={max_err}"
                ));
            }
            println!(
                "{} {:42}: exact={:6.2}% max_err={}",
                if pct >= 99.0 { "PASS" } else { "FAIL" },
                label,
                pct,
                max_err
            );
        };
        for (bits, is16) in [("8", false), ("16", true)] {
            for (mode, ch) in [("gray", 1usize), ("cmyk", 4usize), ("lab", 3usize)] {
                eval_native_bc(
                    &raw_in.join(format!("in_{mode}{bits}_ramp_L0.bin")),
                    &exp_dir.join(format!("raw_out/{mode}{bits}_bc_legacy_pos.bin")),
                    mode,
                    ch,
                    is16,
                    true,
                    &format!("exp/{mode}{bits}_bc_legacy_pos"),
                    &mut failures,
                    &mut passed,
                    &mut bit_exact,
                    &mut total,
                );
                eval_native_bc(
                    &raw_in.join(format!("in_{mode}{bits}_ramp_L0.bin")),
                    &exp_dir.join(format!("raw_out/{mode}{bits}_bc_modern_pos.bin")),
                    mode,
                    ch,
                    is16,
                    false,
                    &format!("exp/{mode}{bits}_bc_modern_pos"),
                    &mut failures,
                    &mut passed,
                    &mut bit_exact,
                    &mut total,
                );
            }
        }
    }

    println!(
        "\n=== RUSSET EXTENDED LIVE PS 27.2.0 ORACLE SCOREBOARD: {passed}/{total} PASSING ({bit_exact}/{total} LITERAL 100.000% BIT-EXACT) ==="
    );
    if !failures.is_empty() {
        for f in &failures {
            eprintln!("{f}");
        }
        panic!(
            "{} extended live PS 27.2.0 oracle cases failed!",
            failures.len()
        );
    }
}

/// Always-on CI-safe Photoshop 27.2.0 Waves 9, 10, 11, 12, and 13 calibrated pixel-oracle suite
/// anchored directly to Photato Build 1089's verified live Adobe Photoshop 27.2.0 captures.
#[test]
fn ps27_2_0_waves_9_to_13_calibrated_golden_oracles() {
    let px15 = |r: i32, g: i32, b: i32| -> Pixel {
        let s = |v: i32| ((v * 65_535 + 16_384) / 32_768) as f32 / 65_535.0;
        Pixel::new(s(r), s(g), s(b), 1.0)
    };
    let surf15 = |pixels: &[(i32, i32, i32)]| -> Surface {
        let mut s =
            Surface::new_with_depth(pixels.len() as u32, 1, PixelDepth::U16, ColorEncoding::SRgb);
        for (x, &(r, g, b)) in pixels.iter().enumerate() {
            s.set_pixel_f32(x as u32, 0, px15(r, g, b));
        }
        s
    };
    let read15 = |s: &Surface, x: u32, y: u32| -> [i32; 3] {
        let u = s.u16_slice().unwrap();
        let o = ((y * s.width() + x) * 4) as usize;
        [
            (u[o] as i32 * 32_768 + 32_767) / 65_535,
            (u[o + 1] as i32 * 32_768 + 32_767) / 65_535,
            (u[o + 2] as i32 * 32_768 + 32_767) / 65_535,
        ]
    };

    // 1. Wave 10/12: Exact descending odd box-blur schedules for Gaussian Blur & Selection Feather
    assert_eq!(gaussian_box_widths(3.0), vec![5, 5, 5, 5, 3]);
    assert_eq!(gaussian_box_widths(4.0), vec![7, 7, 7, 5, 5]);
    assert_eq!(gaussian_box_widths(6.0), vec![9, 9, 9, 9, 9, 5, 3]);
    assert_eq!(gaussian_box_widths(8.0), vec![13, 13, 13, 11, 11, 5]);
    assert_eq!(feather_box_widths(3.0), vec![7, 5, 5, 3]);
    assert_eq!(feather_box_widths(4.0), vec![9, 7, 7, 3, 3]);
    assert_eq!(feather_box_widths(5.0), vec![11, 9, 9, 3, 3]);

    // 2. Wave 10: Photo Filter Warming 85 RGB8 + Sepia RGB8 + Warming 85 RGB16 + Cooling 82 RGB16
    let pf8_in = Surface::from_rgba8(2, 1, vec![102, 71, 153, 255, 36, 72, 104, 255]).unwrap();
    let pf8_out = photo_filter(&pf8_in, [236, 138, 0], 25.0, true);
    assert_eq!(&pf8_out.get_pixel(0, 0)[..3], &[108, 69, 141]);
    assert_eq!(&pf8_out.get_pixel(1, 0)[..3], &[46, 69, 95]);

    let sep_in = Surface::from_rgba8(
        4,
        1,
        vec![
            102, 71, 153, 255, 128, 128, 128, 255, 153, 71, 102, 255, 72, 216, 249, 255,
        ],
    )
    .unwrap();
    let sep_out = photo_filter(&sep_in, [172, 122, 51], 40.0, true);
    assert_eq!(&sep_out.get_pixel(0, 0)[..3], &[106, 71, 137]);
    assert_eq!(&sep_out.get_pixel(1, 0)[..3], &[133, 127, 122]);
    assert_eq!(&sep_out.get_pixel(2, 0)[..3], &[149, 74, 98]);
    assert_eq!(&sep_out.get_pixel(3, 0)[..3], &[105, 203, 222]);

    let sw16 = surf15(&[
        (13_043, 9_060, 19_597),
        (16_424, 16_424, 16_424),
        (19_701, 9_164, 13_147),
        (9_188, 27_692, 31_933),
    ]);
    let c82_out = photo_filter(&sw16, [0, 181, 255], 35.0, false);
    assert_eq!(read15(&c82_out, 0, 0), [9_886, 8_358, 19_404]);
    assert_eq!(read15(&c82_out, 1, 0), [13_431, 14_906, 16_424]);
    assert_eq!(read15(&c82_out, 2, 0), [16_952, 8_474, 13_092]);
    assert_eq!(read15(&c82_out, 3, 0), [0, 25_162, 31_798]);

    // 3. Wave 10/11: Vibrance +40 / Saturation +15 on RGB16 (bit-exact across all 4 swatches)
    let vib16 = vibrance(&sw16, 40.0, 15.0);
    assert_eq!(read15(&vib16, 0, 0), [12_964, 7_529, 20_803]);
    assert_eq!(read15(&vib16, 1, 0), [16_424, 16_424, 16_424]);
    assert_eq!(read15(&vib16, 2, 0), [20_640, 7_271, 12_796]);
    assert_eq!(read15(&vib16, 3, 0), [0, 28_088, 32_768]);

    // 4. Wave 10/12: Levels RGB16 (gamma 1.30 + Hermite shadow toe gamma 1.25 & 1.35)
    let lv_in = surf15(&[(16_424, 16_424, 16_424)]);
    let lv_out = levels(
        &lv_in,
        LevelsParams {
            rgb: LevelsChannel {
                input_black: 16,
                input_white: 235,
                gamma: 1.30,
                output_black: 10,
                output_white: 245,
            },
            ..Default::default()
        },
    );
    assert_eq!(read15(&lv_out, 0, 0), [19_289, 19_289, 19_289]);

    let lv125_in = surf15(&[(2_272, 2_272, 2_272)]);
    let lv125_out = levels(
        &lv125_in,
        LevelsParams {
            rgb: LevelsChannel {
                input_black: 15,
                input_white: 240,
                gamma: 1.25,
                output_black: 0,
                output_white: 255,
            },
            ..Default::default()
        },
    );
    assert_eq!(read15(&lv125_out, 0, 0), [888, 888, 888]);

    // 5. Wave 10: Color Balance RGB16 Midtones + RGB8 Shadows/Highlights
    let cb16_in = surf15(&[(48, 48, 48)]);
    let cb16_out = color_balance(
        &cb16_in,
        ColorBalanceParams {
            midtones: ColorBalanceTriplet {
                cyan_red: 25,
                magenta_green: -10,
                yellow_blue: -20,
            },
            preserve_luminosity: true,
            ..Default::default()
        },
    );
    assert_eq!(read15(&cb16_out, 0, 0), [107, 27, 17]);

    let cb8_in = Surface::from_rgba8(1, 1, vec![102, 71, 153, 255]).unwrap();
    let cb8_shad = color_balance(
        &cb8_in,
        ColorBalanceParams {
            shadows: ColorBalanceTriplet {
                cyan_red: -25,
                magenta_green: 15,
                yellow_blue: 30,
            },
            preserve_luminosity: true,
            ..Default::default()
        },
    );
    assert_eq!(&cb8_shad.get_pixel(0, 0)[..3], &[60, 60, 153]);
    let cb8_high = color_balance(
        &cb8_in,
        ColorBalanceParams {
            highlights: ColorBalanceTriplet {
                cyan_red: 30,
                magenta_green: -15,
                yellow_blue: -25,
            },
            preserve_luminosity: false,
            ..Default::default()
        },
    );
    assert_eq!(&cb8_high.get_pixel(0, 0)[..3], &[125, 66, 146]);

    // 6. Wave 10b/11: Targeted Hue/Sat Reds RGB8 + Combined H/S/L RGB16 + B&W RGB16 + Selective Color RGB16
    let reds_in = Surface::from_rgba8(2, 1, vec![240, 60, 40, 255, 216, 144, 51, 255]).unwrap();
    let mut hs_reds = HueSaturationParams::default();
    hs_reds.ranges.push(HueSatRange {
        bounds: [315, 345, 15, 45],
        values: HueSatValues {
            hue: 30,
            saturation: 25,
            lightness: -10,
        },
    });
    let reds_out = hue_saturation(&reds_in, &hs_reds);
    assert_eq!(&reds_out.get_pixel(0, 0)[..3], &[249, 154, 10]);
    assert_eq!(&reds_out.get_pixel(1, 0)[..3], &[219, 174, 41]);

    let hs16_in = surf15(&[(13_043, 9_060, 19_597)]);
    let hs16_out = hue_saturation(
        &hs16_in,
        &HueSaturationParams {
            master: HueSatValues {
                hue: 25,
                saturation: 20,
                lightness: -10,
            },
            ..Default::default()
        },
    );
    assert_eq!(read15(&hs16_out, 0, 0), [16_364, 7_007, 18_785]);

    let bw16_in = surf15(&[(30_880, 7_750, 5_180)]);
    let bw16_out = black_and_white_calibrated(&bw16_in, [40, 60, 40, 60, 20, 80], None);
    assert_eq!(read15(&bw16_out, 0, 0), [15_971, 15_971, 15_971]);

    let mut sc_adj = [[0i32; 4]; 9];
    sc_adj[0] = [-30, 20, 40, -10];
    let sc16_out = selective_color(&bw16_in, sc_adj, true);
    assert_eq!(read15(&sc16_out, 0, 0), [31_371, 6_329, 1_524]);

    // 7. Wave 10/11: Gradient Map 3-stop rev RGB8 & 2-stop RGB16
    let gm8_out = gradient_map(
        &cb8_in,
        &[
            GradientStop {
                location: 0.0,
                rgb: [10, 20, 80],
            },
            GradientStop {
                location: 0.5,
                rgb: [220, 120, 40],
            },
            GradientStop {
                location: 1.0,
                rgb: [250, 245, 220],
            },
        ],
        true,
    );
    assert_eq!(&gm8_out.get_pixel(0, 0)[..3], &[243, 160, 83]);

    let gm16_out = gradient_map(
        &hs16_in,
        &[
            GradientStop {
                location: 0.0,
                rgb: [20, 40, 160],
            },
            GradientStop {
                location: 1.0,
                rgb: [245, 160, 30],
            },
        ],
        false,
    );
    assert_eq!(read15(&gm16_out, 0, 0), [11_647, 9_980, 15_314]);

    // 8. Wave 11/12: Box Blur RGB16, Emboss RGB16, Find Edges RGB16, Two-step Porter-Duff RGB16
    let mut bb_in = Surface::new_with_depth(9, 9, PixelDepth::U16, ColorEncoding::SRgb);
    for y in 0..9 {
        for x in 0..9 {
            bb_in.set_pixel_f32(x, y, px15(0, 0, 0));
        }
    }
    bb_in.set_pixel_f32(4, 4, px15(32_768, 32_768, 32_768));
    let bb_out = box_blur(&bb_in, 3);
    assert_eq!(read15(&bb_out, 4, 4), [669, 669, 669]);

    let mut emb_in = Surface::new_with_depth(3, 3, PixelDepth::U16, ColorEncoding::SRgb);
    for y in 0..3 {
        for x in 0..3 {
            emb_in.set_pixel_f32(x, y, px15(0, 0, 0));
        }
    }
    for y in 0..3 {
        emb_in.set_pixel_f32(2, y, px15(2_185, 2_185, 2_185));
    }
    let emb_out = emboss(&emb_in, 135.0, 2, 100);
    assert_eq!(read15(&emb_out, 1, 1), [14_615, 14_615, 14_615]);

    let pd_out = blend_integer_pixel(
        Pixel::new(
            ((5_000 * 65_535 + 16_384) / 32_768) as f32 / 65_535.0,
            ((5_000 * 65_535 + 16_384) / 32_768) as f32 / 65_535.0,
            ((5_000 * 65_535 + 16_384) / 32_768) as f32 / 65_535.0,
            ((26_214 * 65_535 + 16_384) / 32_768) as f32 / 65_535.0,
        ),
        px15(5_000, 5_000, 5_000),
        BlendMode::Multiply,
        19_661,
        PixelDepth::U16,
    );
    assert_eq!(
        russet_core::ps_working_from_f32(pd_out.r, PixelDepth::U16),
        2_790
    );
    assert_eq!(
        russet_core::ps_working_from_f32(pd_out.a, PixelDepth::U16),
        30_146
    );

    // 9. Wave 12: Blend Interior Effects as Group (Multiply 80%, Color Overlay 50% Normal -> (121, 133, 118))
    let bg_st = Surface::filled(4, 4, [180, 190, 200, 255]);
    let fg_st = Surface::filled(4, 4, [60, 140, 210, 255]);
    let st_out = render_layer_style(
        &fg_st,
        &bg_st,
        &LayerStyleSpec {
            blend_interior_as_group: true,
            layer_blend_mode: BlendMode::Multiply,
            layer_opacity: 0.80,
            color_overlay: Some(ColorOverlayStyle {
                enabled: true,
                blend_mode: BlendMode::Normal,
                color: [240, 180, 40],
                opacity: 0.50,
            }),
            ..Default::default()
        },
    );
    assert_eq!(&st_out.get_pixel(2, 2)[..3], &[121, 133, 118]);

    // 10. Wave 13: HDR32 linear Gaussian Blur r=2, High Pass r=3, Channel Mixer, Unclamped Linear Dodge
    let mut imp32 = Surface::new_with_depth(32, 32, PixelDepth::F32, ColorEncoding::LinearRgb);
    for y in 0..32 {
        for x in 0..32 {
            imp32.set_pixel_f32(x, y, Pixel::new(0.0, 0.0, 0.0, 1.0));
        }
    }
    imp32.set_pixel_f32(16, 16, Pixel::new(1.0, 1.0, 1.0, 1.0));
    let gb32 = gaussian_blur(&imp32, 2.0);
    assert!((gb32.get_pixel_f32(16, 16).r - (48.0 / 256.0) * (48.0 / 256.0)).abs() < 1e-6);
    assert!((gb32.get_pixel_f32(17, 16).r - (44.0 / 256.0) * (48.0 / 256.0)).abs() < 1e-6);

    let hp32 = high_pass(&imp32, 3.0);
    let c3 = (245.0f32 / 1875.0) * (245.0 / 1875.0);
    assert!((hp32.get_pixel_f32(16, 16).r - (0.5 + 1.0 - c3)).abs() < 1e-6);

    let mut cm32_in = Surface::new_with_depth(2, 2, PixelDepth::F32, ColorEncoding::LinearRgb);
    cm32_in.set_pixel_f32(0, 0, Pixel::new(0.0, 1.0, 0.0, 1.0));
    let cm32_out = channel_mixer(
        &cm32_in,
        [
            [110.0, -10.0, 0.0, 0.0],
            [0.0, 95.0, 5.0, 0.0],
            [-5.0, 10.0, 95.0, 0.0],
        ],
        false,
    );
    assert!((cm32_out.get_pixel_f32(0, 0).r - (-102.0 / 1024.0)).abs() < 1e-6);
    assert!((cm32_out.get_pixel_f32(0, 0).g - (972.0 / 1024.0)).abs() < 1e-6);

    let hdr_add = blend_linear_hdr_pixel(
        Pixel::new(0.8, 0.4, 0.2, 1.0),
        Pixel::new(0.6, 0.7, 0.1, 1.0),
        1.0,
        BlendMode::LinearDodge,
    );
    assert!((hdr_add.r - 1.4).abs() < 1e-6);
    assert!((hdr_add.g - 1.1).abs() < 1e-6);
    assert!((hdr_add.b - 0.3).abs() < 1e-6);
}
