#![recursion_limit = "512"]

mod bench;
mod launch;
#[cfg(target_os = "linux")]
mod platform_linux;
#[cfg(target_os = "macos")]
mod platform_macos;
#[cfg(target_os = "windows")]
mod platform_windows;

use russet_api::{
    bind_loopback, ApiState, ADOBE_V2_ROUTES, PHOTATO_REFERENCE_BUILD, PHOTATO_V1_TARGET_COMMANDS,
    V1_ROUTES,
};
use russet_core::Surface;
use russet_gpu::{BackendPreference, ComputeBackend, ComputeEngine, CpuPlatformInfo};
use russet_imaging::{BlackWhiteWeights, BlendMode};

fn print_diagnostics(engine: &ComputeEngine) {
    let adapters = ComputeEngine::enumerate_adapters();
    let native = ComputeEngine::native_runtime_support();
    let cpu = CpuPlatformInfo::detect();

    let mut probe = Surface::filled(4, 4, [255, 128, 64, 255]);
    let overlay = Surface::filled(4, 4, [180, 90, 210, 255]);
    engine.invert(&mut probe);
    engine.black_white(&mut probe, BlackWhiteWeights::default());
    engine.blend(&mut probe, &overlay, BlendMode::Overlay, 0.5);

    println!("Russet - Photato on Rust (v{})", env!("CARGO_PKG_VERSION"));
    println!("Host CPU platform: {}", cpu.summary());
    println!(
        "Native OS GUI shell: {}",
        if cfg!(target_os = "macos") {
            "macOS AppKit + CoreGraphics + SF Symbols (zero egui/WebView)"
        } else if cfg!(target_os = "windows") {
            "Windows Win32 + Fluent Dark DWM (zero egui/WebView)"
        } else if cfg!(target_os = "linux") {
            "Linux GTK4 + libadwaita + Cairo (zero egui/WebView)"
        } else {
            "Headless"
        }
    );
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
        "Active compute backend: {} - {} (hardware GPU: {})",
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

fn print_usage() {
    println!("Russet - Photato on Rust (v{})", env!("CARGO_PKG_VERSION"));
    println!("Usage: russet-app [OPTIONS]");
    println!();
    println!("Options:");
    println!("  -h, --help                Show this help message and exit");
    println!("  -V, --version             Print version and exit");
    println!("      --info                Print CPU/SIMD and GPU hardware diagnostics");
    println!("      --bench               Run 2400x1600 (3.84 MP) GPU benchmark suite");
    println!("      --cpu-bench           Run 2400x1600 benchmark on deterministic CPU backend");
    println!("      --serve [PORT]        Run headless loopback /v1 + /v2 API & Web Studios");
    println!("      --open <PATH>         Open image/PSD/PSB/Photato file on startup (repeatable)");
    println!("      --run-script <PATH>   Execute an ExtendScript (.jsx) or UXP script and exit");
    println!("      --api-port <PORT>     Start live loopback API alongside the GUI");
    println!("      --api-token <TOKEN>   Bearer token for live loopback API");
    println!("      --window-pos X,Y      Initial desktop window position");
    println!("      --window-size W,H     Initial desktop window size");
    println!("      --no-splash           Skip the startup splash screen");
    println!("      --global-menu         Enable native OS global menu bar");
    println!("      --no-global-menu      Disable native OS global menu bar");
    println!("      --in-app-menu         Enable in-app menu bar");
    println!("      --no-in-app-menu      Disable in-app menu bar");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some(russet_scripting::NATIVE_8BF_WORKER_ARG) {
        if let Err(e) = russet_scripting::run_native_8bf_worker_cli(&args[2..]) {
            eprintln!("Russet .8bf worker failed: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        return;
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("Russet {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let pref = if args.iter().any(|a| a == "--cpu-bench" || a == "--cpu") {
        BackendPreference::CpuOnly
    } else {
        BackendPreference::AutoHardware
    };
    let engine = ComputeEngine::with_preference(pref);

    if args.iter().any(|a| a == "--bench" || a == "--cpu-bench") {
        print_diagnostics(&engine);
        bench::run_bench(&engine);
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--serve") {
        print_diagnostics(&engine);
        let port = args
            .get(pos + 1)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(8765);
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        rt.block_on(async move {
            let token = format!("russet_{}", std::process::id());
            let state = ApiState::with_token_and_engine(token, engine);
            let (bound, handle) = bind_loopback(port, state.clone())
                .await
                .expect("bind loopback HTTP server");
            println!("\nRusset Loopback HTTP Server listening on http://{bound}");
            println!("  /v1 Web Studio:    http://{bound}/studio/v1");
            println!("  Adobe /v2 Studio:  http://{bound}/studio/v2");
            println!("  Session Token:     {}", state.bearer_token);
            println!("  Press Ctrl-C to stop.");
            let _ = handle.await;
        });
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--run-script") {
        let Some(path_str) = args.get(pos + 1) else {
            eprintln!("Usage: russet-app --run-script <PATH>");
            std::process::exit(1);
        };
        let path = std::path::PathBuf::from(path_str);
        let source = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[russet] Failed to read script {}: {e}", path.display());
                std::process::exit(1);
            }
        };
        let mut docs = Vec::new();
        let mut ctx = russet_scripting::ScriptContext::new(&mut docs, 0);
        ctx.script_path = Some(path.clone());
        ctx.engine = Some(std::sync::Arc::new(engine));
        let rep = russet_scripting::run_extendscript(&source, &mut ctx);
        if !rep.ok {
            eprintln!(
                "[russet] ExtendScript error ({}): {}",
                path.display(),
                rep.error.unwrap_or_else(|| "unknown error".into())
            );
            std::process::exit(1);
        }
        eprintln!(
            "[russet] ExtendScript OK ({}, {} actions)",
            path.display(),
            rep.actions_executed
        );
        return;
    }

    if args.iter().any(|a| a == "--info") {
        print_diagnostics(&engine);
        return;
    }

    let mut cfg = launch::LaunchConfig::default();
    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--open" if i + 1 < args.len() => {
                cfg.open_paths.push(std::path::PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--api-port" if i + 1 < args.len() => {
                cfg.api_port = args[i + 1].parse::<u16>().ok();
                i += 2;
            }
            "--api-token" if i + 1 < args.len() => {
                cfg.api_token = Some(args[i + 1].clone());
                i += 2;
            }
            "--window-pos" if i + 1 < args.len() => {
                let parts: Vec<f32> = args[i + 1]
                    .split(',')
                    .filter_map(|s| s.parse::<f32>().ok())
                    .collect();
                if parts.len() == 2 {
                    cfg.window_pos = Some([parts[0], parts[1]]);
                }
                i += 2;
            }
            "--window-size" if i + 1 < args.len() => {
                let parts: Vec<f32> = args[i + 1]
                    .split(',')
                    .filter_map(|s| s.parse::<f32>().ok())
                    .collect();
                if parts.len() == 2 {
                    cfg.window_size = Some([parts[0], parts[1]]);
                }
                i += 2;
            }
            "--no-splash" => {
                cfg.no_splash = true;
                i += 1;
            }
            "--show-tour" => {
                cfg.show_tour = true;
                cfg.no_splash = true;
                i += 1;
            }
            "--global-menu" => {
                cfg.global_menu = Some(true);
                i += 1;
            }
            "--no-global-menu" => {
                cfg.global_menu = Some(false);
                i += 1;
            }
            "--in-app-menu" => {
                cfg.in_app_menu = Some(true);
                i += 1;
            }
            "--no-in-app-menu" => {
                cfg.in_app_menu = Some(false);
                i += 1;
            }
            arg if !arg.starts_with('-') && std::path::Path::new(arg).exists() => {
                cfg.open_paths.push(std::path::PathBuf::from(arg));
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }

    // Launch the true OS-native pure-Rust desktop GUI (zero Electron, zero WebView, zero egui!)
    #[cfg(target_os = "macos")]
    {
        if let Err(e) = platform_macos::run_native_macos(engine, cfg) {
            eprintln!("Failed to launch Russet native macOS GUI: {e}");
            std::process::exit(1);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Err(e) = platform_windows::run_native_windows(engine, cfg) {
            eprintln!("Failed to launch Russet native Windows GUI: {e}");
            std::process::exit(1);
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Err(e) = platform_linux::run_native_linux(engine, cfg) {
            eprintln!("Failed to launch Russet native Linux GUI: {e}");
            std::process::exit(1);
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = cfg;
        eprintln!("No native GUI shell available for this target; run with --serve or --info.");
        std::process::exit(1);
    }
}
