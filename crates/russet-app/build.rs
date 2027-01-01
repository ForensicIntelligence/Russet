use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=src/platform_macos/voice_bridge.m");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "macos" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let obj_path = out_dir.join("voice_bridge.o");
    let lib_path = out_dir.join("librusset_voice_bridge.a");

    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_else(|_| "aarch64".to_string());
    let clang_arch = if arch == "x86_64" { "x86_64" } else { "arm64" };

    let status = Command::new("clang")
        .args([
            "-c",
            "-fobjc-arc",
            "-O2",
            "-arch",
            clang_arch,
            "-mmacosx-version-min=14.0",
            "src/platform_macos/voice_bridge.m",
            "-o",
        ])
        .arg(&obj_path)
        .status()
        .expect("failed to invoke clang for voice_bridge.m");
    assert!(status.success(), "clang failed compiling voice_bridge.m");

    let ar_status = Command::new("ar")
        .args(["rcs"])
        .arg(&lib_path)
        .arg(&obj_path)
        .status()
        .expect("failed to invoke ar for librusset_voice_bridge.a");
    assert!(ar_status.success(), "ar failed archiving voice_bridge.o");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=russet_voice_bridge");
    println!("cargo:rustc-link-lib=framework=Speech");
    println!("cargo:rustc-link-lib=framework=AVFoundation");
    println!("cargo:rustc-link-lib=framework=Foundation");
}
