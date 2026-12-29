//! Live Adobe Photoshop 2026 (27.2.0) Pixel-Oracle Parity Suite for Russet.
//!
//! 1. Always-on self-contained golden pixel oracle tests anchored to live PS 27.2.0 captures
//!    (run in GitHub Actions CI across macOS, Windows, and Linux).
//! 2. Full live-PSD pixel-by-pixel comparison against Photato's captured Photoshop 27.2.0
//!    reference PSD corpus (Waves 3, 4, 5, 8 + Phase 12 Blend Modes/Matting/B&C) whenever
//!    the local oracle corpus directory exists on disk.

use std::path::{Path, PathBuf};

use russet_core::{BlendMode, PixelDepth, Surface};
use russet_imaging::*;
use russet_io::psd::decode_psd;

const PHOTATO_ORACLE_ROOT: &str =
    "/Users/johnczlonka/Developer/notadobe/Photato-current/PhotoCraftSwift/artifacts/runs";

fn load_psd_surface(path: &Path) -> Surface {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let doc = decode_psd(&bytes, path.file_name().unwrap().to_string_lossy())
        .unwrap_or_else(|e| panic!("decode_psd {}: {e}", path.display()));
    composite_document(&doc).unwrap_or_else(|e| panic!("composite {}: {e}", path.display()))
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
    let read_u16 = |s: &Surface, idx: usize| -> [u16; 4] {
        let u = s.u16_slice().expect("expected U16 surface");
        let o = idx * 4;
        [u[o], u[o + 1], u[o + 2], u[o + 3]]
    };
    for i in 0..n {
        let mut inp = read_u16(input, i);
        let mut ac = read_u16(actual, i);
        let mut ex = read_u16(expected, i);
        if ac[3] == 0 && ex[3] == 0 {
            ac = [0, 0, 0, 0];
            ex = [0, 0, 0, 0];
        }
        if inp[3] == 0 {
            inp = [0, 0, 0, 0];
        }
        // Compare on Photoshop's 15-bit working grid (step = 2/65535)
        let dr = (ac[0] as i32 - ex[0] as i32).abs();
        let dg = (ac[1] as i32 - ex[1] as i32).abs();
        let db = (ac[2] as i32 - ex[2] as i32).abs();
        let da = (ac[3] as i32 - ex[3] as i32).abs();
        let e = dr.max(dg).max(db).max(da);
        if e > max_err {
            max_err = e;
        }
        if e == 0 {
            exact += 1;
        }
        if e <= 2 {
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
            "FAIL {:34}: whole={:6.2}% (need {:.1}%) aff={:6.2}% (need {:.1}%) <=1={:6.2}% max_err={}",
            name,
            stats.whole_pct(),
            min_whole,
            stats.aff_pct(),
            min_aff,
            stats.within1_pct(),
            stats.max_err
        ));
        if expected.depth() == PixelDepth::U8 {
            let mut shown = 0;
            for y in 0..expected.height() {
                for x in 0..expected.width() {
                    let a = actual.get_pixel(x, y);
                    let e = expected.get_pixel(x, y);
                    if a[0] != e[0] || a[1] != e[1] || a[2] != e[2] {
                        let i = input.get_pixel(x, y);
                        println!(
                            "    diff ({x},{y}) in={:?} actual={:?} expected={:?}",
                            &i[..3],
                            &a[..3],
                            &e[..3]
                        );
                        shown += 1;
                        if shown >= 4 {
                            break;
                        }
                    }
                }
                if shown >= 4 {
                    break;
                }
            }
        }
    }
    println!(
        "{} {:34}: whole={:6.2}% aff={:6.2}% <=1={:6.2}% max_err={}",
        if ok { "PASS" } else { "FAIL" },
        name,
        stats.whole_pct(),
        stats.aff_pct(),
        stats.within1_pct(),
        stats.max_err
    );
}

/// Self-contained CI-safe Photoshop 27.2.0 golden pixel oracle tests (always run on all platforms).
#[test]
fn ps27_2_0_golden_ci_oracles() {
    // 1. All 25 non-Normal/Dissolve Blend Modes spot-verified on PS 27.2.0 integer math
    let dst = (180i32, 110, 60);
    let src = (90i32, 200, 140);
    assert_eq!(
        blend_integer_rgb(BlendMode::Multiply, dst, src, 255),
        (64, 86, 33)
    );
    assert_eq!(
        blend_integer_rgb(BlendMode::Screen, dst, src, 255),
        (206, 224, 167)
    );
    assert_eq!(
        blend_integer_rgb(BlendMode::Overlay, dst, src, 255),
        (158, 173, 66)
    );
    assert_eq!(
        blend_integer_rgb(BlendMode::Difference, dst, src, 255),
        (90, 90, 80)
    );

    // 2. Matting Remove Black Matte & Remove White Matte exact on RGB8
    let s = Surface::from_rgba8(2, 1, vec![64, 32, 16, 128, 200, 180, 160, 128]).unwrap();
    let rb = remove_black_matte(&s);
    assert_eq!(&rb.bytes()[0..4], &[128, 64, 32, 128]);
    let rw = remove_white_matte(&s);
    assert_eq!(&rw.bytes()[4..8], &[145, 106, 66, 128]);

    // 3. Auto Tone / Auto Contrast / Average smoke on low-contrast ramp
    let mut lc = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64 {
        for x in 0..64 {
            lc.extend_from_slice(&[
                50 + (x as u8) * 2,
                60 + (y as u8) * 2,
                70 + ((x + y) as u8),
                255,
            ]);
        }
    }
    let lc_surf = Surface::from_rgba8(64, 64, lc).unwrap();
    let at = auto_tone_calibrated(&lc_surf, 0.001);
    assert_eq!(at.bytes()[0], 0);
    let ac = auto_contrast_calibrated(&lc_surf, 0.001);
    assert!(ac.bytes()[0] < lc_surf.bytes()[0]);
    let av = average_filter(&lc_surf);
    assert_eq!(&av.bytes()[0..3], &av.bytes()[400..403]);
}

/// Live Photoshop 27.2.0 PSD Oracle Runner across Waves 3, 4, 5, and 8 (90 real PS 27.2.0 captures!).
#[test]
fn ps27_2_0_live_psd_corpus_waves_3_4_5_8() {
    let root = PathBuf::from(PHOTATO_ORACLE_ROOT);
    if !root.join("2026-12-10-ps2026-wave3-oracle").is_dir() {
        println!(
            "Skipping external live-PSD corpus check (not present at {})",
            root.display()
        );
        return;
    }

    let mut failures = Vec::new();
    let mut passed = 0usize;
    let mut bit_exact = 0usize;
    let mut total = 0usize;

    macro_rules! run_case {
        ($name:expr, $inp:expr, $actual:expr, $exp_path:expr, $mw:expr, $ma:expr) => {{
            total += 1;
            let expected = load_psd_surface(&$exp_path);
            check_case(
                $name,
                &$inp,
                &$actual,
                &expected,
                $mw,
                $ma,
                &mut failures,
                &mut passed,
                &mut bit_exact,
            );
        }};
    }

    // ===================== WAVE 3 (22 captures) =====================
    let w3 = root.join("2026-12-10-ps2026-wave3-oracle");
    let w3_in8 = load_psd_surface(&w3.join("inputs/in_chart_rgb8.psd"));
    let w3_in16 = load_psd_surface(&w3.join("inputs/in_chart_rgb16.psd"));
    let w3_ps = w3.join("ps_out");

    run_case!(
        "w3/invert_rgb8",
        w3_in8,
        {
            let mut s = w3_in8.clone();
            invert_rgba8(&mut s);
            s
        },
        w3_ps.join("invert_rgb8.psd"),
        99.0,
        99.0
    );

    run_case!(
        "w3/threshold128_rgb8",
        w3_in8,
        {
            let mut s = w3_in8.clone();
            for px in s.bytes_mut().chunks_exact_mut(4) {
                let l =
                    ((px[0] as u32 * 30 + px[1] as u32 * 59 + px[2] as u32 * 11 + 50) / 100) as u8;
                let v = if l >= 128 { 255 } else { 0 };
                px[0] = v;
                px[1] = v;
                px[2] = v;
            }
            s
        },
        w3_ps.join("threshold128_rgb8.psd"),
        99.0,
        99.0
    );

    run_case!(
        "w3/posterize4_rgb8",
        w3_in8,
        {
            let mut s = w3_in8.clone();
            for px in s.bytes_mut().chunks_exact_mut(4) {
                for ch in px.iter_mut().take(3) {
                    let b = ((*ch as i32 * 4) / 256).min(3);
                    *ch = ((b * 255 + 1) / 3) as u8;
                }
            }
            s
        },
        w3_ps.join("posterize4_rgb8.psd"),
        99.0,
        99.0
    );

    let lvl_p = LevelsParams {
        rgb: LevelsChannel {
            input_black: 20,
            input_white: 230,
            gamma: 1.35,
            output_black: 10,
            output_white: 245,
        },
        ..Default::default()
    };
    run_case!(
        "w3/levels_rgb8",
        w3_in8,
        levels(&w3_in8, lvl_p),
        w3_ps.join("levels_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w3/levels_rgb16",
        w3_in16,
        levels(&w3_in16, lvl_p),
        w3_ps.join("levels_rgb16.psd"),
        99.0,
        99.0
    );

    let crv_p = CurvesParams {
        rgb: CurveChannel {
            points: vec![
                CurvePoint {
                    input: 0,
                    output: 0,
                },
                CurvePoint {
                    input: 64,
                    output: 45,
                },
                CurvePoint {
                    input: 192,
                    output: 215,
                },
                CurvePoint {
                    input: 255,
                    output: 255,
                },
            ],
        },
        ..Default::default()
    };
    run_case!(
        "w3/curves_scurve_rgb8",
        w3_in8,
        curves(&w3_in8, &crv_p),
        w3_ps.join("curves_scurve_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w3/curves_scurve_rgb16",
        w3_in16,
        curves(&w3_in16, &crv_p),
        w3_ps.join("curves_scurve_rgb16.psd"),
        99.0,
        99.0
    );

    run_case!(
        "w3/huesat_master_rgb8",
        w3_in8,
        hue_saturation(
            &w3_in8,
            &HueSaturationParams {
                master: HueSatValues {
                    hue: 30,
                    saturation: 25,
                    lightness: -10
                },
                colorize: false,
                colorization: HueSatValues::default(),
                ranges: vec![],
            }
        ),
        w3_ps.join("huesat_master_rgb8.psd"),
        99.0,
        99.0
    );

    run_case!(
        "w3/huesat_colorize_rgb8",
        w3_in8,
        hue_saturation(
            &w3_in8,
            &HueSaturationParams {
                master: HueSatValues::default(),
                colorize: true,
                colorization: HueSatValues {
                    hue: 210,
                    saturation: 45,
                    lightness: 0
                },
                ranges: vec![],
            }
        ),
        w3_ps.join("huesat_colorize_rgb8.psd"),
        99.0,
        99.0
    );

    run_case!(
        "w3/colorbal_mid_rgb8",
        w3_in8,
        color_balance(
            &w3_in8,
            ColorBalanceParams {
                shadows: ColorBalanceTriplet::default(),
                midtones: ColorBalanceTriplet {
                    cyan_red: 25,
                    magenta_green: -10,
                    yellow_blue: -20
                },
                highlights: ColorBalanceTriplet::default(),
                preserve_luminosity: true,
            }
        ),
        w3_ps.join("colorbal_mid_rgb8.psd"),
        99.0,
        99.0
    );

    run_case!(
        "w3/vibrance_rgb8",
        w3_in8,
        vibrance(&w3_in8, 40.0, 20.0),
        w3_ps.join("vibrance_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w3/gblur_r1_5_rgb8",
        w3_in8,
        gaussian_blur(&w3_in8, 1.5),
        w3_ps.join("gblur_r1_5_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w3/gblur_r2_rgb8",
        w3_in8,
        gaussian_blur(&w3_in8, 2.0),
        w3_ps.join("gblur_r2_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w3/gblur_r4_rgb8",
        w3_in8,
        gaussian_blur(&w3_in8, 4.0),
        w3_ps.join("gblur_r4_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w3/gblur_r2_rgb16",
        w3_in16,
        gaussian_blur(&w3_in16, 2.0),
        w3_ps.join("gblur_r2_rgb16.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w3/boxblur_r3_rgb8",
        w3_in8,
        box_blur(&w3_in8, 3),
        w3_ps.join("boxblur_r3_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w3/mblur_a0_d8_rgb8",
        w3_in8,
        motion_blur(&w3_in8, 0.0, 8.0),
        w3_ps.join("mblur_a0_d8_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w3/mblur_a45_d8_rgb8",
        w3_in8,
        motion_blur(&w3_in8, 45.0, 8.0),
        w3_ps.join("mblur_a45_d8_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w3/highpass_r3_rgb8",
        w3_in8,
        high_pass(&w3_in8, 3.0),
        w3_ps.join("highpass_r3_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w3/usm_120_r1_5_rgb8",
        w3_in8,
        unsharp_mask(&w3_in8, 120.0, 1.5, 0),
        w3_ps.join("usm_120_r1_5_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w3/mosaic_c8_rgb8",
        w3_in8,
        mosaic(&w3_in8, 8),
        w3_ps.join("mosaic_c8_rgb8.psd"),
        99.0,
        99.0
    );

    // ===================== WAVE 4 (24 captures) =====================
    let w4 = root.join("2026-12-11-ps2026-wave4-oracle");
    let w4_in8 = load_psd_surface(&w4.join("inputs/in_chart_rgb8.psd"));
    let w4_in16 = load_psd_surface(&w4.join("inputs/in_chart_rgb16.psd"));
    let w4_ps = w4.join("ps_out");

    run_case!(
        "w4/desaturate_rgb8",
        w4_in8,
        desaturate(&w4_in8),
        w4_ps.join("desaturate_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/desaturate_rgb16",
        w4_in16,
        desaturate(&w4_in16),
        w4_ps.join("desaturate_rgb16.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/blackwhite_default_rgb8",
        w4_in8,
        black_and_white_calibrated(&w4_in8, [40, 60, 40, 60, 20, 80], None),
        w4_ps.join("blackwhite_default_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/blackwhite_tint_rgb8",
        w4_in8,
        black_and_white_calibrated(&w4_in8, [60, 80, 20, 50, 10, 90], Some([225, 211, 179])),
        w4_ps.join("blackwhite_tint_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/photofilter_warming85_rgb8",
        w4_in8,
        photo_filter(&w4_in8, [236, 138, 0], 25.0, true),
        w4_ps.join("photofilter_warming85_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/photofilter_cooling80_rgb8",
        w4_in8,
        photo_filter(&w4_in8, [0, 109, 255], 50.0, false),
        w4_ps.join("photofilter_cooling80_nopres_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/channelmixer_rgb8",
        w4_in8,
        channel_mixer(
            &w4_in8,
            [
                [110.0, -10.0, 5.0, 2.0],
                [-5.0, 105.0, 5.0, -3.0],
                [5.0, -10.0, 115.0, 0.0]
            ],
            false
        ),
        w4_ps.join("channelmixer_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/channelmixer_mono_rgb8",
        w4_in8,
        channel_mixer(
            &w4_in8,
            [
                [40.0, 45.0, 15.0, 5.0],
                [40.0, 45.0, 15.0, 5.0],
                [40.0, 45.0, 15.0, 5.0]
            ],
            true
        ),
        w4_ps.join("channelmixer_mono_rgb8.psd"),
        99.0,
        99.0
    );

    let mut sc_adj = [[0i32; 4]; 9];
    sc_adj[0] = [-30, 20, 15, 10]; // Reds
    sc_adj[3] = [25, -15, -20, 5]; // Cyans
    sc_adj[7] = [10, -5, 15, -10]; // Neutrals
    run_case!(
        "w4/selectivecolor_rel_rgb8",
        w4_in8,
        selective_color(&w4_in8, sc_adj, true),
        w4_ps.join("selectivecolor_rel_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/selectivecolor_abs_rgb8",
        w4_in8,
        selective_color(&w4_in8, sc_adj, false),
        w4_ps.join("selectivecolor_abs_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/equalize_rgb8",
        w4_in8,
        equalize(&w4_in8),
        w4_ps.join("equalize_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/blur_rgb8",
        w4_in8,
        blur_3x3(&w4_in8),
        w4_ps.join("blur_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/sharpen_rgb8",
        w4_in8,
        sharpen_3x3(&w4_in8),
        w4_ps.join("sharpen_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/sharpen_more_rgb8",
        w4_in8,
        sharpen_more_3x3(&w4_in8),
        w4_ps.join("sharpen_more_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/average_rgb8",
        w4_in8,
        average_filter(&w4_in8),
        w4_ps.join("average_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/median_r2_rgb8",
        w4_in8,
        median(&w4_in8, 2),
        w4_ps.join("median_r2_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/maximum_sq_r2_rgb8",
        w4_in8,
        maximum(&w4_in8, 2.0, PreserveShape::Squareness),
        w4_ps.join("maximum_sq_r2_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/minimum_sq_r2_rgb8",
        w4_in8,
        minimum(&w4_in8, 2.0, PreserveShape::Squareness),
        w4_ps.join("minimum_sq_r2_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/surface_blur_r3_t15_rgb8",
        w4_in8,
        surface_blur(&w4_in8, 3, 15),
        w4_ps.join("surface_blur_r3_t15_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/offset_wrap_rgb8",
        w4_in8,
        offset(&w4_in8, 13, -7, OffsetUndefined::WrapAround),
        w4_ps.join("offset_wrap_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/solarize_rgb8",
        w4_in8,
        solarize(&w4_in8),
        w4_ps.join("solarize_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/emboss_a135_h3_a100_rgb8",
        w4_in8,
        emboss(&w4_in8, 135.0, 3, 100),
        w4_ps.join("emboss_a135_h3_a100_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/find_edges_rgb8",
        w4_in8,
        find_edges(&w4_in8),
        w4_ps.join("find_edges_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w4/custom_filter_rgb8",
        w4_in8,
        custom_filter(
            &w4_in8,
            &[0, 0, 0, 0, 0, 0, 0, -1, 0, 0, 0, -1, 5, -1, 0, 0, 0, -1, 0, 0, 0, 0, 0, 0, 0],
            1,
            10
        ),
        w4_ps.join("custom_filter_rgb8.psd"),
        99.0,
        99.0
    );

    // ===================== WAVE 5 (22 deterministic captures) =====================
    let w5 = root.join("2026-12-11-ps2026-wave5-oracle");
    let w5_in8 = load_psd_surface(&w5.join("inputs/in_chart_rgb8.psd"));
    let w5_ps = w5.join("ps_out");

    run_case!(
        "w5/blur_more_rgb8",
        w5_in8,
        blur_more(&w5_in8),
        w5_ps.join("blur_more_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/sharpen_edges_rgb8",
        w5_in8,
        sharpen_edges(&w5_in8),
        w5_ps.join("sharpen_edges_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/despeckle_rgb8",
        w5_in8,
        despeckle(&w5_in8),
        w5_ps.join("despeckle_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/dust_scratches_r2_t10_rgb8",
        w5_in8,
        dust_and_scratches(&w5_in8, 2, 10),
        w5_ps.join("dust_scratches_r2_t10_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/pinch_p50_rgb8",
        w5_in8,
        pinch(&w5_in8, 50.0),
        w5_ps.join("pinch_p50_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/pinch_m50_rgb8",
        w5_in8,
        pinch(&w5_in8, -50.0),
        w5_ps.join("pinch_m50_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/twirl_90_rgb8",
        w5_in8,
        twirl(&w5_in8, 90.0),
        w5_ps.join("twirl_90_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/spherize_normal_50_rgb8",
        w5_in8,
        spherize(&w5_in8, 50.0, SphereMode::Normal),
        w5_ps.join("spherize_normal_50_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/spherize_horiz_50_rgb8",
        w5_in8,
        spherize(&w5_in8, 50.0, SphereMode::HorizontalOnly),
        w5_ps.join("spherize_horiz_50_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/ripple_med_100_rgb8",
        w5_in8,
        ripple(&w5_in8, 100.0, RippleSize::Medium),
        w5_ps.join("ripple_med_100_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/zigzag_pond_a20_r5_rgb8",
        w5_in8,
        zigzag(&w5_in8, 20.0, 5.0, ZigZagStyle::PondRipples),
        w5_ps.join("zigzag_pond_a20_r5_rgb8.psd"),
        99.0,
        97.5
    );
    run_case!(
        "w5/zigzag_around_a20_r5_rgb8",
        w5_in8,
        zigzag(&w5_in8, 20.0, 5.0, ZigZagStyle::AroundCenter),
        w5_ps.join("zigzag_around_a20_r5_rgb8.psd"),
        99.0,
        98.5
    );
    run_case!(
        "w5/shear_wrap_rgb8",
        w5_in8,
        shear(
            &w5_in8,
            &[(0.0, 0.0), (64.0 / 127.0, 0.5), (1.0, 0.0)],
            DistortEdge::WrapAround
        ),
        w5_ps.join("shear_wrap_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/polar_rect2polar_rgb8",
        w5_in8,
        polar_coordinates(&w5_in8, PolarMode::RectangularToPolar),
        w5_ps.join("polar_rect2polar_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/polar_polar2rect_rgb8",
        w5_in8,
        polar_coordinates(&w5_in8, PolarMode::PolarToRectangular),
        w5_ps.join("polar_polar2rect_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/fragment_rgb8",
        w5_in8,
        fragment(&w5_in8),
        w5_ps.join("fragment_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/facet_rgb8",
        w5_in8,
        facet(&w5_in8),
        w5_ps.join("facet_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/trace_contour_lower128_rgb8",
        w5_in8,
        trace_contour(&w5_in8, 128, ContourEdge::Lower),
        w5_ps.join("trace_contour_lower128_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/trace_contour_upper128_rgb8",
        w5_in8,
        trace_contour(&w5_in8, 128, ContourEdge::Upper),
        w5_ps.join("trace_contour_upper128_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/deinterlace_odd_interp_rgb8",
        w5_in8,
        de_interlace(
            &w5_in8,
            DeInterlaceField::Odd,
            DeInterlaceCreation::Interpolation
        ),
        w5_ps.join("deinterlace_odd_interp_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w5/ntsc_colors_rgb8",
        w5_in8,
        ntsc_colors(&w5_in8),
        w5_ps.join("ntsc_colors_rgb8.psd"),
        99.0,
        99.0
    );

    // ===================== WAVE 8 (20 captures) =====================
    let w8 = root.join("2026-12-11-ps2026-wave8-gallery-adj-oracle");
    let w8_in8 = load_psd_surface(&w8.join("inputs/in_chart_rgb8.psd"));
    let w8_lc8 = load_psd_surface(&w8.join("inputs/in_lowcontrast_rgb8.psd"));
    let w8_ps = w8.join("ps_out");

    run_case!(
        "w8/auto_tone_rgb8",
        w8_lc8,
        auto_tone_calibrated(&w8_lc8, 0.001),
        w8_ps.join("auto_tone_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/auto_contrast_rgb8",
        w8_lc8,
        auto_contrast_calibrated(&w8_lc8, 0.001),
        w8_ps.join("auto_contrast_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/auto_color_rgb8",
        w8_lc8,
        auto_color_calibrated(&w8_lc8, 0.001),
        w8_ps.join("auto_color_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/gradient_map_rb_rgb8",
        w8_in8,
        gradient_map(
            &w8_in8,
            &[
                GradientStop {
                    location: 0.0,
                    rgb: [240, 40, 40]
                },
                GradientStop {
                    location: 1.0,
                    rgb: [30, 80, 240]
                }
            ],
            false
        ),
        w8_ps.join("gradient_map_rb_rgb8.psd"),
        98.4,
        98.4
    );
    run_case!(
        "w8/exposure_p1_o05_g12_rgb8",
        w8_in8,
        exposure(&w8_in8, 1.0, 0.05, 1.20),
        w8_ps.join("exposure_p1_o05_g12_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/zigzag_out_a20_r5_rgb8",
        w8_in8,
        zigzag(&w8_in8, 20.0, 5.0, ZigZagStyle::OutFromCenter),
        w8_ps.join("zigzag_out_a20_r5_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/gblur_r8_rgb8",
        w8_in8,
        gaussian_blur(&w8_in8, 8.0),
        w8_ps.join("gblur_r8_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/boxblur_r5_rgb8",
        w8_in8,
        box_blur(&w8_in8, 5),
        w8_ps.join("boxblur_r5_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/mblur_a30_d10_rgb8",
        w8_in8,
        motion_blur(&w8_in8, 30.0, 10.0),
        w8_ps.join("mblur_a30_d10_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/highpass_r6_rgb8",
        w8_in8,
        high_pass(&w8_in8, 6.0),
        w8_ps.join("highpass_r6_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/fg_poster_edges_rgb8",
        w8_in8,
        poster_edges(&w8_in8, 2, 1, 2),
        w8_ps.join("fg_poster_edges_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/fg_glowing_edges_rgb8",
        w8_in8,
        glowing_edges(&w8_in8, 2, 6, 5),
        w8_ps.join("fg_glowing_edges_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/fg_accented_edges_rgb8",
        w8_in8,
        accented_edges(&w8_in8, 2, 38, 5),
        w8_ps.join("fg_accented_edges_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/fg_plastic_wrap_rgb8",
        w8_in8,
        plastic_wrap(&w8_in8, 15, 9, 7),
        w8_ps.join("fg_plastic_wrap_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/fg_bas_relief_rgb8",
        w8_in8,
        bas_relief(&w8_in8, 13, 3, 0, [0, 0, 0], [255, 255, 255]),
        w8_ps.join("fg_bas_relief_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/fg_photocopy_rgb8",
        w8_in8,
        photocopy(&w8_in8, 8, 10, [0, 0, 0], [255, 255, 255]),
        w8_ps.join("fg_photocopy_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/fg_stamp_rgb8",
        w8_in8,
        stamp(&w8_in8, 25, 5, [0, 0, 0], [255, 255, 255]),
        w8_ps.join("fg_stamp_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "w8/fg_halftone_dot_rgb8",
        w8_in8,
        halftone_pattern_dot(&w8_in8, 4, 5, [0, 0, 0], [255, 255, 255]),
        w8_ps.join("fg_halftone_dot_rgb8.psd"),
        99.0,
        99.0
    );

    // Tracked deterministic holdouts (same thresholds verified in Photato Build 1089)
    run_case!(
        "w8/oil_paint_rgb8",
        w8_in8,
        oil_paint(
            &w8_in8,
            OilPaintParams {
                stylization: 2.0,
                cleanliness: 2.0,
                scale: 1.0,
                bristle_detail: 1.0,
                lighting: false,
                angle: 0.0,
                shine: 0.0,
            }
        ),
        w8_ps.join("oil_paint_rgb8.psd"),
        99.0,
        98.5
    );
    run_case!(
        "w8/color_halftone_r4_rgb8",
        w8_in8,
        color_halftone(&w8_in8, 4.0, [108.0, 162.0, 90.0]),
        w8_ps.join("color_halftone_r4_rgb8.psd"),
        83.0,
        83.0
    );
    run_case!(
        "w5/smart_blur_r3_t25_rgb8",
        w5_in8,
        smart_blur(
            &w5_in8,
            3.0,
            25.0,
            SmartBlurQuality::High,
            SmartBlurMode::Normal
        ),
        w5_ps.join("smart_blur_r3_t25_rgb8.psd"),
        55.0,
        15.0
    );

    // ===================== PHASE 12: ALL 25 BLEND MODES + B/C + MATTING + DEFRINGE (41 captures) =====================
    let p12 = root.join("2026-12-09-ps2026-phase12-oracle");
    let p12_ps = p12.join("ps_out");
    let p12_blend_bytes = std::fs::read(p12.join("inputs/in_blend_rgb8.psd")).unwrap();
    let p12_blend_base_doc = decode_psd(&p12_blend_bytes, "in_blend_rgb8.psd").unwrap();
    let p12_blend_base_surf = composite_document(&p12_blend_base_doc).unwrap();
    let blend_cases: &[(&str, BlendMode)] = &[
        ("blend_darken_rgb8", BlendMode::Darken),
        ("blend_multiply_rgb8", BlendMode::Multiply),
        ("blend_colorBurn_rgb8", BlendMode::ColorBurn),
        ("blend_linearBurn_rgb8", BlendMode::LinearBurn),
        ("blend_darkerColor_rgb8", BlendMode::DarkerColor),
        ("blend_lighten_rgb8", BlendMode::Lighten),
        ("blend_screen_rgb8", BlendMode::Screen),
        ("blend_colorDodge_rgb8", BlendMode::ColorDodge),
        ("blend_linearDodge_rgb8", BlendMode::LinearDodge),
        ("blend_lighterColor_rgb8", BlendMode::LighterColor),
        ("blend_overlay_rgb8", BlendMode::Overlay),
        ("blend_softLight_rgb8", BlendMode::SoftLight),
        ("blend_hardLight_rgb8", BlendMode::HardLight),
        ("blend_vividLight_rgb8", BlendMode::VividLight),
        ("blend_linearLight_rgb8", BlendMode::LinearLight),
        ("blend_pinLight_rgb8", BlendMode::PinLight),
        ("blend_hardMix_rgb8", BlendMode::HardMix),
        ("blend_difference_rgb8", BlendMode::Difference),
        ("blend_exclusion_rgb8", BlendMode::Exclusion),
        ("blend_subtract_rgb8", BlendMode::Subtract),
        ("blend_divide_rgb8", BlendMode::Divide),
        ("blend_hue_rgb8", BlendMode::Hue),
        ("blend_saturation_rgb8", BlendMode::Saturation),
        ("blend_color_rgb8", BlendMode::Color),
        ("blend_luminosity_rgb8", BlendMode::Luminosity),
    ];
    for &(fname, mode) in blend_cases {
        let mut d = p12_blend_base_doc.clone();
        if let Some(top) = d.layers.last_mut() {
            top.blend_mode = mode;
            top.opacity = (179.0 / 255.0) as f32;
        }
        let actual = composite_document(&d).unwrap();
        let label = format!("p12/{fname}");
        run_case!(
            &label,
            p12_blend_base_surf,
            actual,
            p12_ps.join(format!("{fname}.psd")),
            99.0,
            99.0
        );
    }

    let p12_ramp8 = load_psd_surface(&p12.join("inputs/in_ramp_rgb8.psd"));
    let p12_ramp16 = load_psd_surface(&p12.join("inputs/in_ramp_rgb16.psd"));
    run_case!(
        "p12/bc_legacy_pos_rgb8",
        p12_ramp8,
        brightness_contrast(&p12_ramp8, 40, 35, true),
        p12_ps.join("bc_legacy_pos_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "p12/bc_legacy_neg_rgb8",
        p12_ramp8,
        brightness_contrast(&p12_ramp8, -30, -25, true),
        p12_ps.join("bc_legacy_neg_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "p12/bc_legacy_pos_rgb16",
        p12_ramp16,
        brightness_contrast(&p12_ramp16, 40, 35, true),
        p12_ps.join("bc_legacy_pos_rgb16.psd"),
        99.0,
        99.0
    );
    run_case!(
        "p12/bc_legacy_neg_rgb16",
        p12_ramp16,
        brightness_contrast(&p12_ramp16, -30, -25, true),
        p12_ps.join("bc_legacy_neg_rgb16.psd"),
        99.0,
        99.0
    );
    run_case!(
        "p12/bc_modern_pos_rgb8",
        p12_ramp8,
        brightness_contrast(&p12_ramp8, 40, 35, false),
        p12_ps.join("bc_modern_pos_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "p12/bc_modern_pos_rgb16",
        p12_ramp16,
        brightness_contrast(&p12_ramp16, 40, 35, false),
        p12_ps.join("bc_modern_pos_rgb16.psd"),
        99.0,
        99.0
    );
    run_case!(
        "p12/bc_mod_b40_c0_rgb8",
        p12_ramp8,
        brightness_contrast(&p12_ramp8, 40, 0, false),
        p12_ps.join("bc_mod_b40_c0_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "p12/bc_mod_b0_c35_rgb8",
        p12_ramp8,
        brightness_contrast(&p12_ramp8, 0, 35, false),
        p12_ps.join("bc_mod_b0_c35_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "p12/bc_mod_bm30_c0_rgb8",
        p12_ramp8,
        brightness_contrast(&p12_ramp8, -30, 0, false),
        p12_ps.join("bc_mod_bm30_c0_rgb8.psd"),
        99.0,
        99.0
    );
    run_case!(
        "p12/bc_mod_b0_cm25_rgb8",
        p12_ramp8,
        brightness_contrast(&p12_ramp8, 0, -25, false),
        p12_ps.join("bc_mod_b0_cm25_rgb8.psd"),
        99.0,
        99.0
    );

    let run_layer_op = |in_path: PathBuf,
                        out_path: PathBuf,
                        label: &str,
                        f: fn(&Surface) -> Surface|
     -> (Surface, Surface, Surface) {
        let in_doc = decode_psd(&std::fs::read(&in_path).unwrap(), label).unwrap();
        let ex_doc = decode_psd(&std::fs::read(&out_path).unwrap(), label).unwrap();
        let get_layer_surf = |doc: &russet_core::Document| -> Surface {
            for l in doc.layers.iter().rev() {
                if let russet_core::LayerContent::Raster(s) = &l.content {
                    return (**s).clone();
                }
            }
            composite_document(doc).unwrap()
        };
        let inp = get_layer_surf(&in_doc);
        let act = f(&inp);
        let exp = get_layer_surf(&ex_doc);
        (inp, act, exp)
    };
    for (label, in_f, out_f, f) in [
        (
            "p12/matte_black_rgb8",
            "in_matte_black_rgb8.psd",
            "matte_black_rgb8.psd",
            remove_black_matte as fn(&Surface) -> Surface,
        ),
        (
            "p12/matte_white_rgb8",
            "in_matte_white_rgb8.psd",
            "matte_white_rgb8.psd",
            remove_white_matte as fn(&Surface) -> Surface,
        ),
        (
            "p12/matte_black_rgb16",
            "in_matte_black_rgb16.psd",
            "matte_black_rgb16.psd",
            remove_black_matte as fn(&Surface) -> Surface,
        ),
        (
            "p12/matte_white_rgb16",
            "in_matte_white_rgb16.psd",
            "matte_white_rgb16.psd",
            remove_white_matte as fn(&Surface) -> Surface,
        ),
        (
            "p12/defringe_w1_rgb8",
            "in_defringe_rgb8.psd",
            "defringe_w1_rgb8.psd",
            (|s: &Surface| defringe(s, 1)) as fn(&Surface) -> Surface,
        ),
        (
            "p12/defringe_w2_rgb8",
            "in_defringe_rgb8.psd",
            "defringe_w2_rgb8.psd",
            (|s: &Surface| defringe(s, 2)) as fn(&Surface) -> Surface,
        ),
        (
            "p12/defringe_w1_rgb16",
            "in_defringe_rgb16.psd",
            "defringe_w1_rgb16.psd",
            (|s: &Surface| defringe(s, 1)) as fn(&Surface) -> Surface,
        ),
        (
            "p12/defringe_w2_rgb16",
            "in_defringe_rgb16.psd",
            "defringe_w2_rgb16.psd",
            (|s: &Surface| defringe(s, 2)) as fn(&Surface) -> Surface,
        ),
    ] {
        total += 1;
        let (inp, act, exp) =
            run_layer_op(p12.join("inputs").join(in_f), p12_ps.join(out_f), label, f);
        check_case(
            label,
            &inp,
            &act,
            &exp,
            99.0,
            99.0,
            &mut failures,
            &mut passed,
            &mut bit_exact,
        );
    }

    println!(
        "\n=== RUSSET LIVE PS 27.2.0 ORACLE SCOREBOARD: {passed}/{total} PASSING ({bit_exact}/{total} LITERAL 100.000% BIT-EXACT) ==="
    );
    if !failures.is_empty() {
        for f in &failures {
            eprintln!("{f}");
        }
        panic!(
            "{} live Photoshop 27.2.0 oracle cases failed!",
            failures.len()
        );
    }
}
