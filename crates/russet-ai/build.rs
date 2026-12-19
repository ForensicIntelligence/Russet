fn main() {
    println!("cargo:rerun-if-changed=src/macos_vision_matting.m");

    #[cfg(target_os = "macos")]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
            cc::Build::new()
                .file("src/macos_vision_matting.m")
                .flag("-fobjc-arc")
                .flag("-Wno-deprecated-declarations")
                .compile("russet_macos_vision_matting");

            println!("cargo:rustc-link-lib=framework=Foundation");
            println!("cargo:rustc-link-lib=framework=CoreGraphics");
            println!("cargo:rustc-link-lib=framework=CoreVideo");
            println!("cargo:rustc-link-lib=framework=CoreML");
            println!("cargo:rustc-link-lib=framework=Vision");
        }
    }
}
