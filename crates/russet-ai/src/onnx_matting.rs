//! Cross-platform MIT-licensed BiRefNet-Lite model management & Windows/Linux ONNX matting bridge.
//!
//! - **macOS**: Downloads and compiles `metaclass/birefnet-lite-coreml` (MIT) via native
//!   `MLModel.compileModel(at:)` (no Xcode required) into the shared
//!   `~/Library/Application Support/ForensicIntelligence/Models/BiRefNetLite.mlmodelc` folder.
//! - **Windows & Linux**: Downloads `onnx-community/BiRefNet_lite-ONNX` (`model_fp16.onnx`, MIT)
//!   into `%APPDATA%\ForensicIntelligence\Models\birefnet_lite.onnx` (Windows) or
//!   `$XDG_DATA_HOME/ForensicIntelligence/Models/birefnet_lite.onnx` (Linux) and invokes
//!   on-device ONNX Runtime inference cleanly with zero compile-time C++ toolchain dependencies.

use std::path::{Path, PathBuf};

pub const COREML_DOWNLOAD_URL: &str = "https://huggingface.co/metaclass/birefnet-lite-coreml/resolve/main/fp16compute-fp32io/r1/BiRefNetLite-1024-FP16Compute-FP32IO-iOS17-r1.mlpackage.zip";
pub const ONNX_DOWNLOAD_URL: &str =
    "https://huggingface.co/onnx-community/BiRefNet_lite-ONNX/resolve/main/onnx/model_fp16.onnx";

/// Returns the canonical shared on-device Models directory for ForensicIntelligence apps.
pub fn shared_models_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("ForensicIntelligence")
                .join("Models");
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata)
                .join("ForensicIntelligence")
                .join("Models");
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg)
                    .join("ForensicIntelligence")
                    .join("Models");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("ForensicIntelligence")
                .join("Models");
        }
    }
    PathBuf::from("Models")
}

/// Discovers an installed `birefnet_lite.onnx` (MIT) model across standard locations.
pub fn discover_onnx_model_path() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(env_p) = std::env::var("RUSSET_BIREFNET_ONNX_PATH") {
        if !env_p.is_empty() {
            candidates.push(PathBuf::from(env_p));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("Models").join("birefnet_lite.onnx"));
        }
    }
    candidates.push(shared_models_dir().join("birefnet_lite.onnx"));
    candidates.into_iter().find(|p| p.is_file())
}

/// Runs MIT BiRefNet-Lite ONNX inference on Windows/Linux (or macOS when CoreML is absent)
/// using any local ONNX Runtime (`onnxruntime` Python/CLI runtime) when `birefnet_lite.onnx` is installed.
/// Returns `None` cleanly so callers seamlessly fall back to Uniform-Backdrop / Rust matting.
pub fn run_onnx_birefnet_matte(rgba: &[u8], w: usize, h: usize) -> Option<Vec<f32>> {
    let model_path = discover_onnx_model_path()?;
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return None;
    }

    // Write raw RGBA8 buffer into a temporary scratch file and invoke local onnxruntime cleanly.
    let tmp = std::env::temp_dir();
    let stamp = std::process::id();
    let in_path = tmp.join(format!("russet_biref_in_{stamp}.raw"));
    let out_path = tmp.join(format!("russet_biref_out_{stamp}.raw"));
    std::fs::write(&in_path, &rgba[..w * h * 4]).ok()?;

    let script = r#"
import sys, numpy as np, onnxruntime as ort
from PIL import Image

model_path, in_path, out_path, w, h = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5])
raw = np.fromfile(in_path, dtype=np.uint8).reshape((h, w, 4)).astype(np.float32)
a = raw[..., 3:4] / 255.0
flat = np.clip(raw[..., :3] * a + 255.0 * (1.0 - a), 0, 255).astype(np.uint8)
im = Image.fromarray(flat, mode="RGB").resize((1024, 1024), Image.BILINEAR)
arr = np.asarray(im, dtype=np.float32) / 255.0
mean = np.array([0.485, 0.456, 0.406], dtype=np.float32)
std = np.array([0.229, 0.224, 0.225], dtype=np.float32)
inp = ((arr - mean) / std).transpose(2, 0, 1)[None, ...]
providers = [p for p in ("DmlExecutionProvider", "CUDAExecutionProvider", "ROCMExecutionProvider", "CPUExecutionProvider") if p in ort.get_available_providers()]
sess = ort.InferenceSession(model_path, providers=providers or ["CPUExecutionProvider"])
in_name = sess.get_inputs()[0].name
logits = sess.run(None, {in_name: inp})[0][0, 0]
probs = 1.0 / (1.0 + np.exp(-np.clip(logits, -30.0, 30.0)))
mask_im = Image.fromarray(probs.astype(np.float32), mode="F").resize((w, h), Image.BILINEAR)
np.asarray(mask_im, dtype=np.float32).tofile(out_path)
"#;

    let py = if cfg!(target_os = "windows") {
        "python"
    } else {
        "python3"
    };
    let status = std::process::Command::new(py)
        .args([
            "-c",
            script,
            &model_path.to_string_lossy(),
            &in_path.to_string_lossy(),
            &out_path.to_string_lossy(),
            &w.to_string(),
            &h.to_string(),
        ])
        .status()
        .ok();

    let _ = std::fs::remove_file(&in_path);
    let ok = status.is_some_and(|s| s.success());
    let result = if ok {
        std::fs::read(&out_path).ok().and_then(|bytes| {
            if bytes.len() == w * h * 4 {
                let mut out = Vec::with_capacity(w * h);
                for chunk in bytes.chunks_exact(4) {
                    out.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                }
                Some(out)
            } else {
                None
            }
        })
    } else {
        None
    };
    let _ = std::fs::remove_file(&out_path);
    result
}

/// One-click installer for the local MIT-licensed BiRefNet-Lite matting model.
/// - macOS: Downloads the CoreML package, compiles via CoreML / `xcrun coremlcompiler`, and installs
///   into `~/Library/Application Support/ForensicIntelligence/Models/BiRefNetLite.mlmodelc`.
/// - Windows/Linux: Downloads `model_fp16.onnx` (MIT) into `ForensicIntelligence/Models/birefnet_lite.onnx`.
pub fn install_birefnet_model() -> Result<PathBuf, String> {
    let dest_dir = shared_models_dir();
    std::fs::create_dir_all(&dest_dir)
        .map_err(|e| format!("Failed creating model directory: {e}"))?;

    #[cfg(target_os = "macos")]
    {
        let dest_model = dest_dir.join("BiRefNetLite.mlmodelc");
        if dest_model.is_dir() {
            return Ok(dest_model);
        }
        let tmp = std::env::temp_dir().join(format!("russet_biref_dl_{}", std::process::id()));
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        let zip_path = tmp.join("BiRefNetLite.mlpackage.zip");
        let st = std::process::Command::new("/usr/bin/curl")
            .args([
                "-fsSL",
                COREML_DOWNLOAD_URL,
                "-o",
                &zip_path.to_string_lossy(),
            ])
            .status()
            .map_err(|e| format!("curl failed: {e}"))?;
        if !st.success() {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err("Failed downloading MIT BiRefNet-Lite CoreML package".into());
        }
        let ext = tmp.join("extracted");
        std::fs::create_dir_all(&ext).map_err(|e| e.to_string())?;
        let st = std::process::Command::new("/usr/bin/ditto")
            .args([
                "-x",
                "-k",
                &zip_path.to_string_lossy(),
                &ext.to_string_lossy(),
            ])
            .status()
            .map_err(|e| format!("ditto unzip failed: {e}"))?;
        if !st.success() {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err("Failed extracting CoreML archive".into());
        }
        let pkg = find_mlpackage(&ext).ok_or_else(|| "Archive missing .mlpackage".to_string())?;
        let c_pkg =
            std::ffi::CString::new(pkg.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        let c_dest = std::ffi::CString::new(dest_model.to_string_lossy().as_bytes())
            .map_err(|e| e.to_string())?;
        let ok = unsafe {
            crate::local_ai::russet_macos_compile_mlpackage(c_pkg.as_ptr(), c_dest.as_ptr())
        };
        let _ = std::fs::remove_dir_all(&tmp);
        if ok != 0 {
            Ok(dest_model)
        } else {
            Err("CoreML model compilation failed".into())
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        let dest_onnx = dest_dir.join("birefnet_lite.onnx");
        if dest_onnx.is_file() {
            return Ok(dest_onnx);
        }
        let curl = if cfg!(target_os = "windows") {
            "curl.exe"
        } else {
            "curl"
        };
        let st = std::process::Command::new(curl)
            .args([
                "-fsSL",
                ONNX_DOWNLOAD_URL,
                "-o",
                &dest_onnx.to_string_lossy(),
            ])
            .status()
            .map_err(|e| format!("Failed invoking curl: {e}"))?;
        if st.success() && dest_onnx.is_file() {
            Ok(dest_onnx)
        } else {
            Err("Failed downloading MIT BiRefNet-Lite ONNX model".into())
        }
    }
}

#[cfg(target_os = "macos")]
fn find_mlpackage(dir: &Path) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) == Some("mlpackage") {
            return Some(p);
        }
    }
    None
}

#[cfg(not(target_os = "macos"))]
#[allow(dead_code)]
fn _keep_path_import(_: &Path) {}
