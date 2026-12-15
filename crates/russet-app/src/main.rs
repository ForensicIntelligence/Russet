use russet_api::{ADOBE_V2_ROUTES, PHOTATO_REFERENCE_BUILD, PHOTATO_V1_TARGET_COMMANDS, V1_ROUTES};
use russet_core::Surface;
use russet_gpu::{ComputeBackend, CpuBackend};
use russet_imaging::BlackWhiteWeights;

fn main() {
    let backend = CpuBackend;
    let mut probe = Surface::filled(4, 4, [255, 128, 64, 255]);
    backend.invert(&mut probe);
    backend.black_white(&mut probe, BlackWhiteWeights::default());

    println!("Russet — Photato on Rust (v{})", env!("CARGO_PKG_VERSION"));
    println!(
        "Target parity baseline: Photato Build {} (410/415 = 98.8% PS 27.2.0 oracle parity)",
        PHOTATO_REFERENCE_BUILD
    );
    println!(
        "API target surface: {} /v1 commands ({} core routes) + {} Adobe /v2 routes",
        PHOTATO_V1_TARGET_COMMANDS,
        V1_ROUTES.len(),
        ADOBE_V2_ROUTES.len()
    );
    println!(
        "Compute backend active: {:?} (probe pixel: {:?})",
        backend.kind(),
        probe.get_pixel(0, 0)
    );
}
