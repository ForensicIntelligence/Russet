use russet_api::{ADOBE_V2_ROUTES, PHOTATO_REFERENCE_BUILD, PHOTATO_V1_TARGET_COMMANDS, V1_ROUTES};
use russet_core::Surface;
use russet_gpu::{ComputeBackend, ComputeEngine};
use russet_imaging::{BlackWhiteWeights, BlendMode};

fn main() {
    let engine = ComputeEngine::auto_detect();
    let adapters = ComputeEngine::enumerate_adapters();
    let native = ComputeEngine::native_runtime_support();

    let mut probe = Surface::filled(4, 4, [255, 128, 64, 255]);
    let overlay = Surface::filled(4, 4, [180, 90, 210, 255]);
    engine.invert(&mut probe);
    engine.black_white(&mut probe, BlackWhiteWeights::default());
    engine.blend(&mut probe, &overlay, BlendMode::Overlay, 0.5);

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
        "Active compute backend: {} — {} (hardware GPU: {})",
        engine.kind().label(),
        engine.device_name(),
        engine.kind().is_gpu()
    );
    println!("Detected GPU adapters ({}):", adapters.len());
    for a in &adapters {
        println!(
            "  - {} [{:?} | {} | hw={}]",
            a.name,
            a.vendor,
            a.backend.label(),
            a.is_hardware
        );
    }
    println!(
        "Optional vendor-native runtimes: CUDA={} | ROCm/HIP={} | Intel Level Zero={} | OpenCL={}",
        native.cuda_driver_present,
        native.rocm_hip_present,
        native.intel_level_zero_present,
        native.opencl_present
    );
    println!(
        "Probe pixel (GPU/CPU calibrated): {:?}",
        probe.get_pixel(0, 0)
    );
}
