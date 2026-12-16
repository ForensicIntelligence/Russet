//! Live 2400x1600 (3.84 MP) 15-Op GPU Compute Benchmark suite.

use std::time::Instant;

use russet_core::Surface;
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_imaging::{build_levels_lut8, BlackWhiteWeights, BlendMode, LevelsChannel, SphereMode};

fn synth_2400x1600() -> Surface {
    let (w, h) = (2400u32, 1600u32);
    let mut bytes = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let row = (y * w * 4) as usize;
        let yf = (y * 255 / h) as u8;
        for x in 0..w {
            let i = row + (x * 4) as usize;
            let xf = (x * 255 / w) as u8;
            bytes[i] = xf.wrapping_add((y & 63) as u8);
            bytes[i + 1] = yf.wrapping_add(((x ^ y) & 63) as u8);
            bytes[i + 2] = 255u8.wrapping_sub(xf / 2).wrapping_add(yf / 3);
            bytes[i + 3] = 255;
        }
    }
    Surface::from_rgba8(w, h, bytes).expect("2400x1600 RGBA8 surface")
}

pub fn run_bench(engine: &ComputeEngine) {
    println!(
        "\n=== Russet 2400x1600 (3.84 MP) 15-Op Compute Benchmark [{} — {}] ===",
        engine.kind().label(),
        engine.device_name()
    );
    let src = synth_2400x1600();

    let mut warm = Surface::filled(64, 64, [120, 140, 180, 255]);
    engine.invert(&mut warm);
    engine.gaussian_blur(&mut warm, 4.0);

    let lut = build_levels_lut8(LevelsChannel {
        input_black: 12,
        input_white: 244,
        gamma: 1.15,
        output_black: 0,
        output_white: 255,
    });

    let mut total_ms = 0.0f64;
    let mut run_op = |label: &str, f: &mut dyn FnMut()| {
        let t0 = Instant::now();
        f();
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        total_ms += ms;
        println!("  {:<42} {:8.2} ms", label, ms);
    };

    run_op("01. Invert", &mut || {
        let mut s = src.clone();
        engine.invert(&mut s);
    });
    run_op("02. Black & White (6-Channel)", &mut || {
        let mut s = src.clone();
        engine.black_white(&mut s, BlackWhiteWeights::default());
    });
    run_op("03. Vibrance (+40 / +20)", &mut || {
        let mut s = src.clone();
        engine.vibrance(&mut s, 40.0, 20.0);
    });
    run_op("04. Photo Filter (Warming 85, 25%)", &mut || {
        let mut s = src.clone();
        engine.photo_filter(&mut s, [236, 138, 0], 25.0, true);
    });
    run_op("05. Pixelate: Mosaic (24px)", &mut || {
        let mut s = src.clone();
        engine.mosaic(&mut s, 24);
    });
    run_op("06. Unsharp Mask (150% / 2.0px)", &mut || {
        let mut s = src.clone();
        engine.unsharp_mask(&mut s, 150.0, 2.0, 0);
    });
    run_op("07. Gaussian Blur (15px)", &mut || {
        let mut s = src.clone();
        engine.gaussian_blur(&mut s, 15.0);
    });
    run_op("08. High Pass (12px)", &mut || {
        let mut s = src.clone();
        engine.high_pass(&mut s, 12.0);
    });
    run_op("09. Surface Blur (8px / 25)", &mut || {
        let mut s = src.clone();
        engine.surface_blur(&mut s, 8, 25);
    });
    run_op("10. Angled Motion Blur (30 deg / 40px)", &mut || {
        let mut s = src.clone();
        engine.motion_blur(&mut s, 30.0, 40.0);
    });
    run_op("11. Spherize (+75% Horizontal)", &mut || {
        let mut s = src.clone();
        engine.spherize(&mut s, 75.0, SphereMode::HorizontalOnly);
    });
    run_op("12. Orton Glow Stack (3 ops)", &mut || {
        let mut base = src.clone();
        let mut glow = src.clone();
        engine.gaussian_blur(&mut glow, 12.0);
        engine.blend(&mut base, &glow, BlendMode::Screen, 0.50);
        engine.vibrance(&mut base, 30.0, 10.0);
    });
    run_op("13. 6-Step Editorial Stack", &mut || {
        let mut base = src.clone();
        engine.apply_lut_rgb8(&mut base, &lut, &lut, &lut);
        engine.vibrance(&mut base, 25.0, 10.0);
        engine.unsharp_mask(&mut base, 120.0, 1.5, 2);
        engine.photo_filter(&mut base, [236, 138, 0], 18.0, true);
        let mut hp = base.clone();
        engine.high_pass(&mut hp, 4.0);
        engine.blend(&mut base, &hp, BlendMode::Overlay, 0.35);
    });
    run_op("14. 7-Step VFX Stack", &mut || {
        let mut base = src.clone();
        let mut mb = src.clone();
        engine.motion_blur(&mut mb, 30.0, 20.0);
        engine.blend(&mut base, &mb, BlendMode::Lighten, 0.45);
        engine.twirl(&mut base, 45.0);
        engine.pinch(&mut base, 25.0);
        engine.photo_filter(&mut base, [0, 109, 255], 20.0, true);
        let mut hp = base.clone();
        engine.high_pass(&mut hp, 6.0);
        engine.blend(&mut base, &hp, BlendMode::HardLight, 0.30);
    });
    run_op("15. Capstone (54 Looks / 396 GPU Ops)", &mut || {
        let mut canvas = src.clone();
        let mut aux = src.clone();
        let mut op_count = 0usize;
        for cycle in 0..9usize {
            let warm_rgb = if cycle % 2 == 0 {
                [236, 138, 0]
            } else {
                [0, 109, 255]
            };
            for look in 0..6usize {
                engine.apply_lut_rgb8(&mut canvas, &lut, &lut, &lut);
                engine.vibrance(&mut canvas, 15.0 + (look as f64) * 3.0, 5.0);
                engine.photo_filter(&mut canvas, warm_rgb, 12.0, true);
                engine.unsharp_mask(&mut canvas, 80.0, 1.5, 2);
                engine.high_pass(&mut aux, 4.0 + (look as f64));
                engine.blend(&mut canvas, &aux, BlendMode::SoftLight, 0.25);
                engine.gaussian_blur(&mut aux, 6.0);
                op_count += 7;
                if look < 2 {
                    engine.blend(&mut canvas, &aux, BlendMode::Screen, 0.15);
                    op_count += 1;
                }
            }
        }
        assert_eq!(op_count, 396);
    });

    let total_s = total_ms / 1000.0;
    let ps_baseline_s = 70.93;
    println!("  -------------------------------------------------------");
    println!(
        "  TOTAL 15-Op Suite (incl. 396-op Capstone): {:7.2} s  ({:.2}x vs PS 2026 70.93s)",
        total_s,
        ps_baseline_s / total_s.max(1e-6)
    );
}
