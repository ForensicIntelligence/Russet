//! Deterministic 30-algorithm benchmark & 0-bit SHA-256 exactness verification harness for Russet.
//!
//! - Run with `RUSSET_CAPTURE_BASELINE=1 cargo test --release -p russet-imaging --test algo_optimization_bench -- --nocapture`
//!   to capture baseline median timings and exact SHA-256 hashes of every algorithm's pixel output.
//! - Run with `RUSSET_VERIFY_BASELINE=1 cargo test --release -p russet-imaging --test algo_optimization_bench -- --nocapture`
//!   to verify 100.000% bit-exactness (0-bit diff) and measure exact speedup percentages.

use std::collections::BTreeMap;
use std::time::Instant;

use russet_core::{AffineTransform, BlendMode, ColorEncoding, Pixel, PixelDepth, Surface};
use russet_imaging::{
    auto_color_calibrated, blend_rgba8, box_blur, channel_mixer, color_halftone, desaturate,
    despeckle, dust_and_scratches, emboss, equalize, find_edges, glowing_edges, gradient_map,
    halftone_pattern_dot, hue_saturation, median, oil_paint, plastic_wrap, polar_coordinates,
    radial_blur_spin, radial_blur_zoom, resample_affine, resize, ripple, selective_color,
    sharpen_3x3, sharpen_edges, smart_blur, GradientStop, HueSatRange, HueSatValues,
    HueSaturationParams, OilPaintParams, PolarMode, ResamplingMethod, RippleSize, SmartBlurMode,
    SmartBlurQuality,
};

const BASELINE_PATH: &str = "/tmp/russet_algo_baseline.json";

/// Pure-Rust FIPS 180-4 SHA-256 (zero external test dependencies).
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

fn make_test_surface(w: u32, h: u32, depth: PixelDepth) -> Surface {
    let wu = w as usize;
    let hu = h as usize;
    if depth == PixelDepth::U8 {
        let mut buf = vec![0u8; wu * hu * 4];
        for y in 0..hu {
            let row = y * wu * 4;
            for x in 0..wu {
                let gx = (x * 255) / (wu.saturating_sub(1)).max(1);
                let gy = (y * 255) / (hu.saturating_sub(1)).max(1);
                let checker = if (((x >> 4) ^ (y >> 4)) & 1) == 0 {
                    40
                } else {
                    0
                };
                let diag = (x * 3 + y * 5) & 255;
                let r = (gx + checker + (diag >> 2)) & 255;
                let g = (gy + ((x ^ y) & 63)) & 255;
                let b = (255 - ((gx + gy) >> 1) + (checker >> 1)) & 255;
                let a = if x > wu / 8 && x < (wu * 7) / 8 && y > hu / 8 && y < (hu * 7) / 8 {
                    255
                } else {
                    128 + ((x + y) & 127)
                };
                let o = row + x * 4;
                buf[o] = r as u8;
                buf[o + 1] = g as u8;
                buf[o + 2] = b as u8;
                buf[o + 3] = a as u8;
            }
        }
        Surface::from_rgba8(w, h, buf).unwrap()
    } else {
        let mut s = Surface::new_with_depth(w, h, PixelDepth::U16, ColorEncoding::SRgb);
        for y in 0..hu {
            for x in 0..wu {
                let r =
                    ((x * 32_768) / (wu.saturating_sub(1)).max(1)).min(32_768) as f32 / 32_768.0;
                let g =
                    ((y * 32_768) / (hu.saturating_sub(1)).max(1)).min(32_768) as f32 / 32_768.0;
                let b = (((x ^ y) * 128) & 32_767) as f32 / 32_768.0;
                s.set_pixel_f32(x as u32, y as u32, Pixel::new(r, g, b, 1.0));
            }
        }
        s
    }
}

fn surface_hash(surface: &Surface) -> String {
    match surface.depth() {
        PixelDepth::U8 => sha256_hex(surface.bytes()),
        PixelDepth::U16 => {
            let w = surface.width();
            let h = surface.height();
            let mut raw = Vec::with_capacity((w as usize) * (h as usize) * 8);
            for y in 0..h {
                for x in 0..w {
                    let p = surface.get_pixel_f32(x, y);
                    let r = (p.r.clamp(0.0, 1.0) * 32_768.0 + 0.5).floor() as u16;
                    let g = (p.g.clamp(0.0, 1.0) * 32_768.0 + 0.5).floor() as u16;
                    let b = (p.b.clamp(0.0, 1.0) * 32_768.0 + 0.5).floor() as u16;
                    let a = (p.a.clamp(0.0, 1.0) * 32_768.0 + 0.5).floor() as u16;
                    raw.extend_from_slice(&r.to_le_bytes());
                    raw.extend_from_slice(&g.to_le_bytes());
                    raw.extend_from_slice(&b.to_le_bytes());
                    raw.extend_from_slice(&a.to_le_bytes());
                }
            }
            sha256_hex(&raw)
        }
        PixelDepth::F32 => sha256_hex(surface.bytes()),
    }
}

#[derive(Debug, Clone)]
struct Entry {
    median_ms: f64,
    sha256: String,
    width: u32,
    height: u32,
}

fn measure_algo<F: Fn() -> Surface>(name: &str, runs: usize, f: F) -> Entry {
    let warm = f();
    let hash = surface_hash(&warm);
    let mut samples = Vec::with_capacity(runs);
    for i in 0..runs {
        let t0 = Instant::now();
        let res = f();
        let dt = t0.elapsed().as_secs_f64() * 1000.0;
        if i == 0 {
            assert_eq!(surface_hash(&res), hash, "{name} is not deterministic!");
        }
        samples.push(dt);
    }
    samples.sort_by(|a, b| a.total_cmp(b));
    Entry {
        median_ms: samples[samples.len() / 2],
        sha256: hash,
        width: warm.width(),
        height: warm.height(),
    }
}

#[test]
fn algo_optimization_benchmark_and_bit_exact_parity() {
    let capture = std::env::var("RUSSET_CAPTURE_BASELINE").as_deref() == Ok("1");
    let verify = std::env::var("RUSSET_VERIFY_BASELINE").as_deref() == Ok("1");

    if !capture && !verify {
        // Lightweight determinism smoke check for normal `cargo test --workspace`
        let small = make_test_surface(64, 64, PixelDepth::U8);
        assert_eq!(
            surface_hash(&box_blur(&small, 3)),
            surface_hash(&box_blur(&small, 3))
        );
        assert_eq!(
            surface_hash(&median(&small, 2)),
            surface_hash(&median(&small, 2))
        );
        return;
    }

    let img1024 = make_test_surface(1024, 1024, PixelDepth::U8);
    let img1024_b = make_test_surface(1024, 1024, PixelDepth::U8);
    let img512 = make_test_surface(512, 512, PixelDepth::U8);
    let img512_u16 = make_test_surface(512, 512, PixelDepth::U16);

    let hs_colorize = HueSaturationParams {
        colorize: true,
        colorization: HueSatValues {
            hue: 210,
            saturation: 45,
            lightness: 10,
        },
        ..Default::default()
    };

    let hs_ranges = HueSaturationParams {
        master: HueSatValues {
            hue: 12,
            saturation: 18,
            lightness: -4,
        },
        colorize: false,
        colorization: HueSatValues::default(),
        ranges: vec![
            HueSatRange {
                bounds: [315, 345, 15, 45],
                values: HueSatValues {
                    hue: -15,
                    saturation: 25,
                    lightness: 5,
                },
            },
            HueSatRange {
                bounds: [195, 225, 255, 285],
                values: HueSatValues {
                    hue: 20,
                    saturation: -15,
                    lightness: 0,
                },
            },
        ],
    };

    let ch_matrix = [
        [110.0, -10.0, 5.0, 0.0],
        [-5.0, 105.0, 5.0, 0.0],
        [5.0, -10.0, 115.0, -2.0],
    ];

    let mut sel_adj = [[0i32; 4]; 9];
    sel_adj[0] = [-20, 15, 10, -5];
    sel_adj[4] = [15, -10, -25, 10];
    sel_adj[7] = [5, -5, 10, -5];

    let grad_stops = [
        GradientStop {
            location: 0.0,
            rgb: [20, 31, 64],
        },
        GradientStop {
            location: 0.5,
            rgb: [217, 115, 46],
        },
        GradientStop {
            location: 1.0,
            rgb: [250, 245, 224],
        },
    ];

    let oil_params = OilPaintParams {
        stylization: 3.0,
        cleanliness: 2.0,
        scale: 1.2,
        bristle_detail: 3.0,
        lighting: true,
        angle: -60.0,
        shine: 1.5,
    };

    let ang = 15.0_f64.to_radians();
    let (ca, sa) = (ang.cos(), ang.sin());
    let rot15 = AffineTransform {
        a: ca,
        b: sa,
        c: -sa,
        d: ca,
        tx: 512.0 - 512.0 * ca + 512.0 * sa,
        ty: 512.0 - 512.0 * sa - 512.0 * ca,
    };

    type BenchCase<'a> = (&'static str, Box<dyn Fn() -> Surface + 'a>);
    let cases: Vec<BenchCase<'_>> = vec![
        ("boxBlur_r6_u8", Box::new(|| box_blur(&img1024, 6))),
        ("boxBlur_r4_u16", Box::new(|| box_blur(&img512_u16, 4))),
        ("median_r3_u8", Box::new(|| median(&img512, 3))),
        (
            "dustAndScratches_r3_u8",
            Box::new(|| dust_and_scratches(&img512, 3, 12)),
        ),
        ("oilPaint_u8", Box::new(|| oil_paint(&img512, oil_params))),
        (
            "colorHalftone_r6_u8",
            Box::new(|| color_halftone(&img512, 6.0, [108.0, 162.0, 90.0])),
        ),
        (
            "radialBlurZoom_u8",
            Box::new(|| radial_blur_zoom(&img512, 35.0, 0.5, 0.5)),
        ),
        (
            "radialBlurSpin_u8",
            Box::new(|| radial_blur_spin(&img512, 25.0, 0.5, 0.5)),
        ),
        ("emboss_u8", Box::new(|| emboss(&img1024, 135.0, 3, 100))),
        ("findEdges_u8", Box::new(|| find_edges(&img1024))),
        ("despeckle_u8", Box::new(|| despeckle(&img1024))),
        (
            "smartBlur_high_u8",
            Box::new(|| {
                smart_blur(
                    &img512,
                    3.0,
                    25.0,
                    SmartBlurQuality::High,
                    SmartBlurMode::Normal,
                )
            }),
        ),
        ("sharpen_u8", Box::new(|| sharpen_3x3(&img1024))),
        ("sharpenEdges_u8", Box::new(|| sharpen_edges(&img1024))),
        (
            "hueSat_colorize_u8",
            Box::new(|| hue_saturation(&img1024, &hs_colorize)),
        ),
        (
            "hueSat_ranges_u8",
            Box::new(|| hue_saturation(&img1024, &hs_ranges)),
        ),
        (
            "channelMixer_u8",
            Box::new(|| channel_mixer(&img1024, ch_matrix, false)),
        ),
        (
            "selectiveColor_rel_u8",
            Box::new(|| selective_color(&img1024, sel_adj, true)),
        ),
        (
            "gradientMap_u8",
            Box::new(|| gradient_map(&img1024, &grad_stops, false)),
        ),
        (
            "autoColor_u8",
            Box::new(|| auto_color_calibrated(&img1024, 0.1)),
        ),
        ("equalize_u8", Box::new(|| equalize(&img1024))),
        ("desaturate_u8", Box::new(|| desaturate(&img1024))),
        (
            "transformAffine_rot15_u8",
            Box::new(|| {
                resample_affine(
                    &img1024,
                    rot15,
                    1024,
                    1024,
                    PixelDepth::U8,
                    ColorEncoding::SRgb,
                )
            }),
        ),
        (
            "resize_bicubic_u8",
            Box::new(|| resize(&img1024, 1440, 1080, ResamplingMethod::Bicubic).unwrap()),
        ),
        (
            "polarCoordinates_u8",
            Box::new(|| polar_coordinates(&img1024, PolarMode::RectangularToPolar)),
        ),
        (
            "ripple_u8",
            Box::new(|| ripple(&img1024, 120.0, RippleSize::Medium)),
        ),
        (
            "composite_overlay_u8",
            Box::new(|| {
                let mut dst = img1024_b.clone();
                blend_rgba8(&mut dst, &img1024, BlendMode::Overlay, 0.85);
                dst
            }),
        ),
        (
            "halftonePatternDot_u8",
            Box::new(|| halftone_pattern_dot(&img1024, 4, 5, [0, 0, 0], [255, 255, 255])),
        ),
        (
            "glowingEdges_u8",
            Box::new(|| glowing_edges(&img512, 2, 10, 5)),
        ),
        (
            "plasticWrap_u8",
            Box::new(|| plastic_wrap(&img512, 15, 9, 7)),
        ),
    ];

    let mut ordered = Vec::with_capacity(cases.len());
    let mut results = BTreeMap::new();
    for (name, f) in &cases {
        let entry = measure_algo(name, 3, f);
        ordered.push(name.to_string());
        results.insert(name.to_string(), entry);
    }

    if capture {
        let mut map = serde_json::Map::new();
        for (k, v) in &results {
            map.insert(
                k.clone(),
                serde_json::json!({
                    "medianMs": v.median_ms,
                    "sha256": v.sha256,
                    "width": v.width,
                    "height": v.height,
                }),
            );
        }
        let json = serde_json::to_string_pretty(&serde_json::Value::Object(map)).unwrap();
        std::fs::write(BASELINE_PATH, json).unwrap();
        println!(
            "=== RUSSET BASELINE CAPTURED ({} ALGORITHMS) ===",
            results.len()
        );
        let mut total = 0.0;
        for name in &ordered {
            let e = &results[name];
            total += e.median_ms;
            println!(
                "{name:<34}  {:8.2} ms  sha={}",
                e.median_ms,
                &e.sha256[..16]
            );
        }
        println!("TOTAL BASELINE MEDIAN: {total:.2} ms");
        return;
    }

    let raw =
        std::fs::read_to_string(BASELINE_PATH).expect("run with RUSSET_CAPTURE_BASELINE=1 first");
    let base: serde_json::Value = serde_json::from_str(&raw).unwrap();
    println!(
        "=== RUSSET OPTIMIZATION VERIFICATION ({} ALGORITHMS) ===",
        results.len()
    );
    println!(
        "Algorithm                           Base(ms)    Opt(ms)   Speedup     Gain%  BitExact"
    );
    let mut mismatched = Vec::new();
    let mut total_base = 0.0;
    let mut total_opt = 0.0;
    for name in &ordered {
        let cur = &results[name];
        let Some(b) = base.get(name) else { continue };
        let b_ms = b["medianMs"].as_f64().unwrap();
        let b_sha = b["sha256"].as_str().unwrap();
        total_base += b_ms;
        total_opt += cur.median_ms;
        let exact = cur.sha256 == b_sha;
        if !exact {
            mismatched.push(name.clone());
        }
        let factor = b_ms / cur.median_ms.max(0.001);
        let gain_pct = (b_ms - cur.median_ms) / b_ms.max(0.001) * 100.0;
        println!(
            "{name:<34}  {:9.2}  {:9.2}  {:7.2}x  {:+7.1}%  {}",
            b_ms,
            cur.median_ms,
            factor,
            gain_pct,
            if exact { "EXACT(0-bit)" } else { "MISMATCH!" }
        );
    }
    let tot_factor = total_base / total_opt.max(0.001);
    let tot_gain = (total_base - total_opt) / total_base.max(0.001) * 100.0;
    println!(
        "{:<34}  {:9.2}  {:9.2}  {:7.2}x  {:+7.1}%",
        "TOTAL (30 ALGOS)", total_base, total_opt, tot_factor, tot_gain
    );
    assert!(
        mismatched.is_empty(),
        "Bit-exact mismatch on: {}",
        mismatched.join(", ")
    );
}
