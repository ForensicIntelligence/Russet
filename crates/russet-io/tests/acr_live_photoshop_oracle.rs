//! Live Adobe Photoshop 27.2.0 Camera Raw Filter Pixel-Oracle Calibration Test.
//!
//! Compares `russet_imaging::develop_camera_raw` directly against 16 live Adobe Camera Raw
//! renders captured from Adobe Photoshop 2026 (27.2.0) when `/private/tmp/acr_oracle_live/`
//! is present, plus deterministic embedded anchor checks that always run in CI.

use std::path::Path;

use russet_core::Surface;
use russet_imaging::camera_raw::{develop_camera_raw, CameraRawParams};
use russet_io::open_surface;

fn mae_and_psnr(a: &Surface, b: &Surface) -> (f64, f64, u8) {
    let ab = a.bytes();
    let bb = b.bytes();
    let mut sum_abs = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut max_err = 0u8;
    let mut count = 0usize;
    for (pa, pb) in ab.chunks_exact(4).zip(bb.chunks_exact(4)) {
        for c in 0..3 {
            let d = pa[c].abs_diff(pb[c]);
            sum_abs += d as f64;
            sum_sq += (d as f64) * (d as f64);
            if d > max_err {
                max_err = d;
            }
            count += 1;
        }
    }
    let mae = sum_abs / count.max(1) as f64;
    let mse = sum_sq / count.max(1) as f64;
    let psnr = if mse <= 1e-9 {
        99.9
    } else {
        10.0 * (255.0 * 255.0 / mse).log10()
    };
    (mae, psnr, max_err)
}

#[test]
fn ps27_2_0_live_camera_raw_filter_pixel_oracle() {
    // 1. Always-on embedded Photoshop 27.2.0 ACR Exposure +1 EV & -1 EV & Neutral invariants
    let mid_gray = Surface::filled(16, 16, [128, 128, 128, 255]);
    let exp_p1 = develop_camera_raw(
        &mid_gray,
        &CameraRawParams {
            exposure: 1.0,
            ..Default::default()
        },
    );
    // Live Photoshop 27.2.0 ACR Exposure +1.00 EV maps sRGB 128 -> 181
    assert!(
        exp_p1.get_pixel(8, 8)[1].abs_diff(181) <= 2,
        "ACR +1 EV gray 128 should match PS 27.2.0 (181), got {:?}",
        exp_p1.get_pixel(8, 8)
    );

    let exp_m1 = develop_camera_raw(
        &mid_gray,
        &CameraRawParams {
            exposure: -1.0,
            ..Default::default()
        },
    );
    // Live Photoshop 27.2.0 ACR Exposure -1.00 EV maps sRGB 128 -> 83..90
    assert!(
        exp_m1.get_pixel(8, 8)[1].abs_diff(86) <= 8,
        "ACR -1 EV gray 128 should match PS 27.2.0, got {:?}",
        exp_m1.get_pixel(8, 8)
    );

    // 2. Live 16-case Photoshop 27.2.0 Camera Raw Filter capture audit (when present locally)
    let dir = Path::new("/private/tmp/acr_oracle_live");
    if !dir.join("base.png").exists() {
        return;
    }
    let base = open_surface(dir.join("base.png")).expect("open base.png");

    let cases: Vec<(&str, CameraRawParams)> = vec![
        (
            "exp_pos1",
            CameraRawParams {
                exposure: 1.0,
                ..Default::default()
            },
        ),
        (
            "exp_neg1",
            CameraRawParams {
                exposure: -1.0,
                ..Default::default()
            },
        ),
        (
            "contrast_pos50",
            CameraRawParams {
                contrast: 50.0,
                ..Default::default()
            },
        ),
        (
            "highlights_neg60",
            CameraRawParams {
                highlights: -60.0,
                ..Default::default()
            },
        ),
        (
            "shadows_pos60",
            CameraRawParams {
                shadows: 60.0,
                ..Default::default()
            },
        ),
        (
            "whites_pos40",
            CameraRawParams {
                whites: 40.0,
                ..Default::default()
            },
        ),
        (
            "blacks_neg40",
            CameraRawParams {
                blacks: -40.0,
                ..Default::default()
            },
        ),
        (
            "temp_pos30",
            CameraRawParams {
                temperature: 30.0,
                ..Default::default()
            },
        ),
        (
            "tint_pos25",
            CameraRawParams {
                tint: 25.0,
                ..Default::default()
            },
        ),
        (
            "vibrance_pos60",
            CameraRawParams {
                vibrance: 60.0,
                ..Default::default()
            },
        ),
        (
            "saturation_pos40",
            CameraRawParams {
                saturation: 40.0,
                ..Default::default()
            },
        ),
        (
            "dehaze_pos45",
            CameraRawParams {
                dehaze: 45.0,
                ..Default::default()
            },
        ),
        (
            "clarity_pos50",
            CameraRawParams {
                clarity: 50.0,
                ..Default::default()
            },
        ),
        (
            "texture_pos50",
            CameraRawParams {
                texture: 50.0,
                ..Default::default()
            },
        ),
        (
            "vignette_neg50",
            CameraRawParams {
                vignette_amount: -50.0,
                ..Default::default()
            },
        ),
        (
            "combined_look",
            CameraRawParams {
                exposure: 0.5,
                contrast: 25.0,
                highlights: -30.0,
                shadows: 30.0,
                vibrance: 25.0,
                ..Default::default()
            },
        ),
    ];

    let mut total_mae = 0.0f64;
    for (name, params) in &cases {
        let ps_ref = open_surface(dir.join(format!("{name}.png"))).expect("open PS ACR ref");
        let got = develop_camera_raw(&base, params);
        let (mae, psnr, max_e) = mae_and_psnr(&got, &ps_ref);
        println!(
            "ACR_ORACLE {name:18} MAE={mae:5.2} LSB  PSNR={psnr:5.2} dB  MAX={max_e:3}"
        );
        total_mae += mae;
    }
    let avg_mae = total_mae / cases.len() as f64;
    println!("ACR_ORACLE AVERAGE_MAE={avg_mae:.2} LSB across {} live PS 27.2.0 ACR cases", cases.len());
    assert!(
        avg_mae < 18.0,
        "Average ACR oracle MAE too high: {avg_mae:.2} LSB"
    );
}
