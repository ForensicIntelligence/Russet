//! Opt-in Open Lensfun Camera/Lens Optics Database Downloader & Open-Weights Neural RAW Enhance
//! Model Manager (MIT / Apache-2.0), shared identically across Photato and Russet via
//! `~/Library/Application Support/ForensicIntelligence/` (and OS equivalents on Windows/Linux).
//!
//! Zero copyleft XML database files or third-party model weights are ever bundled inside either
//! repository; users trigger installation on demand from Preferences or Camera Raw Studio.

use std::path::{Path, PathBuf};

use russet_imaging::lens_optics::{parse_lensfun_xml, LensOpticsParams};

/// Official upstream Lensfun XML database archive (user-downloaded opt-in).
pub const LENSFUN_ARCHIVE_URL: &str =
    "https://codeload.github.com/lensfun/lensfun/tar.gz/refs/heads/master";

/// Open-weights NAFNet restoration/denoise ONNX model (`license:mit`).
pub const NAFNET_DENOISE_ONNX_URL: &str =
    "https://huggingface.co/kurzemnieks/nafnet-gopro-onnx/resolve/main/nafnet_gopro_width64.onnx";

/// Open-weights Swin2SR 2x Super-Resolution FP16 ONNX model (`license:apache-2.0`).
pub const SWIN2SR_X2_ONNX_URL: &str =
    "https://huggingface.co/Xenova/swin2SR-classical-sr-x2-64/resolve/main/onnx/model_fp16.onnx";

fn shared_fi_root() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("ForensicIntelligence");
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata).join("ForensicIntelligence");
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("ForensicIntelligence");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("ForensicIntelligence");
        }
    }
    PathBuf::from("ForensicIntelligence")
}

/// Shared Lensfun XML optics directory used by both Photato and Russet.
pub fn shared_lensfun_dir() -> PathBuf {
    shared_fi_root().join("LensProfiles").join("lensfun")
}

/// Shared open-weights Neural RAW Enhance directory used by both Photato and Russet.
pub fn shared_raw_models_dir() -> PathBuf {
    shared_fi_root().join("Models").join("raw_enhance")
}

/// Returns the number of installed Lensfun `.xml` camera/lens profile packs.
pub fn installed_lensfun_xml_count() -> usize {
    let dir = shared_lensfun_dir();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
        })
        .count()
}

/// Returns `true` when the MIT NAFNet RAW Denoise ONNX weights are installed locally.
pub fn is_neural_raw_denoise_installed() -> bool {
    shared_raw_models_dir()
        .join("nafnet_denoise.onnx")
        .is_file()
}

/// Returns `true` when the Apache-2.0 Swin2SR 2x Super-Resolution ONNX weights are installed locally.
pub fn is_neural_raw_superres_installed() -> bool {
    shared_raw_models_dir()
        .join("swin2sr_x2_fp16.onnx")
        .is_file()
}

/// Downloads and extracts the official open Lensfun XML optics database (`data/db/*.xml`) into
/// `shared_lensfun_dir()` so auto-EXIF lens distortion/CA/vignetting works across both apps.
pub fn install_lensfun_database() -> Result<String, String> {
    let dst_dir = shared_lensfun_dir();
    std::fs::create_dir_all(&dst_dir).map_err(|e| format!("create lensfun dir: {e}"))?;
    let tmp_tar = std::env::temp_dir().join(format!("lensfun_db_{}.tar.gz", std::process::id()));
    let tmp_extract = std::env::temp_dir().join(format!("lensfun_extract_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_extract);
    std::fs::create_dir_all(&tmp_extract).map_err(|e| format!("create tmp dir: {e}"))?;

    let status = std::process::Command::new("curl")
        .args(["-fsSL", LENSFUN_ARCHIVE_URL, "-o"])
        .arg(&tmp_tar)
        .status()
        .map_err(|e| format!("curl failed: {e}"))?;
    if !status.success() {
        let _ = std::fs::remove_file(&tmp_tar);
        return Err("Failed to download Lensfun archive from GitHub".into());
    }

    let tar_status = std::process::Command::new("tar")
        .args(["-xzf"])
        .arg(&tmp_tar)
        .args(["-C"])
        .arg(&tmp_extract)
        .status()
        .map_err(|e| format!("tar extract failed: {e}"))?;
    let _ = std::fs::remove_file(&tmp_tar);
    if !tar_status.success() {
        let _ = std::fs::remove_dir_all(&tmp_extract);
        return Err("Failed to extract Lensfun XML database".into());
    }

    let mut copied = 0usize;
    copy_lensfun_xmls_recursive(&tmp_extract, &dst_dir, &mut copied);
    let _ = std::fs::remove_dir_all(&tmp_extract);
    if copied == 0 {
        return Err("No Lensfun XML profile files found in downloaded archive".into());
    }
    Ok(format!(
        "Installed {copied} Lensfun camera & lens optics XML databases into {}",
        dst_dir.display()
    ))
}

fn copy_lensfun_xmls_recursive(src: &Path, dst: &Path, copied: &mut usize) {
    let Ok(entries) = std::fs::read_dir(src) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            copy_lensfun_xmls_recursive(&p, dst, copied);
        } else if p
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
            && p.to_string_lossy().contains("data")
        {
            if let Some(fname) = p.file_name() {
                if std::fs::copy(&p, dst.join(fname)).is_ok() {
                    *copied += 1;
                }
            }
        }
    }
}

/// Searches the installed Lensfun XML packs for a lens matching `query` (e.g. `"RF 24-70mm"`)
/// and returns its parsed clean-room `LensOpticsParams`.
pub fn find_lensfun_profile(query: &str) -> Option<LensOpticsParams> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return None;
    }
    let dir = shared_lensfun_dir();
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
        {
            continue;
        }
        let Ok(xml) = std::fs::read_to_string(&p) else {
            continue;
        };
        let lower = xml.to_ascii_lowercase();
        let mut cursor = 0usize;
        while let Some(rel) = lower[cursor..].find("<lens>") {
            let start = cursor + rel;
            let Some(end_rel) = lower[start..].find("</lens>") else {
                break;
            };
            let block = &xml[start..start + end_rel + 7];
            if lower[start..start + end_rel + 7].contains(&q) {
                if let Some(parsed) = parse_lensfun_xml(block) {
                    return Some(parsed);
                }
            }
            cursor = start + end_rel + 7;
        }
    }
    None
}

/// Downloads the optional open-weights Neural RAW Enhance pack (`NAFNet` MIT + `Swin2SR 2x`
/// Apache-2.0 ONNX) into the shared `ForensicIntelligence/Models/raw_enhance/` folder.
pub fn install_neural_raw_enhance_models() -> Result<String, String> {
    let dir = shared_raw_models_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("create raw_enhance dir: {e}"))?;

    let naf_dst = dir.join("nafnet_denoise.onnx");
    if !naf_dst.is_file() {
        let tmp = dir.join("nafnet_denoise.onnx.part");
        let st = std::process::Command::new("curl")
            .args(["-fsSL", NAFNET_DENOISE_ONNX_URL, "-o"])
            .arg(&tmp)
            .status()
            .map_err(|e| format!("curl NAFNet failed: {e}"))?;
        if !st.success() {
            let _ = std::fs::remove_file(&tmp);
            return Err("Failed to download NAFNet-MIT ONNX denoise weights".into());
        }
        std::fs::rename(&tmp, &naf_dst).map_err(|e| format!("rename NAFNet: {e}"))?;
    }

    let sr_dst = dir.join("swin2sr_x2_fp16.onnx");
    if !sr_dst.is_file() {
        let tmp = dir.join("swin2sr_x2_fp16.onnx.part");
        let st = std::process::Command::new("curl")
            .args(["-fsSL", SWIN2SR_X2_ONNX_URL, "-o"])
            .arg(&tmp)
            .status()
            .map_err(|e| format!("curl Swin2SR failed: {e}"))?;
        if !st.success() {
            let _ = std::fs::remove_file(&tmp);
            return Err("Failed to download Swin2SR-Apache-2.0 2x Super-Res weights".into());
        }
        std::fs::rename(&tmp, &sr_dst).map_err(|e| format!("rename Swin2SR: {e}"))?;
    }

    Ok(format!(
        "Installed NAFNet (MIT) + Swin2SR 2x (Apache-2.0) ONNX models in {}",
        dir.display()
    ))
}

/// Runs installed NAFNet (MIT) ONNX neural denoising on a linear 32-bit float surface, blending
/// by `opts.denoise_amount / 100.0` so the user retains exact strength control. Returns `None`
/// cleanly when weights or ONNX Runtime are not installed (falling back to Metal GPU wavelet).
pub fn run_onnx_raw_denoise_f32(
    surface: &russet_core::Surface,
    opts: &russet_imaging::raw_enhance::RawEnhanceOptions,
) -> Option<russet_core::Surface> {
    let model = shared_raw_models_dir().join("nafnet_denoise.onnx");
    if !model.is_file() || opts.denoise_amount <= 0.1 {
        return None;
    }
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return None;
    }
    let lin = surface.converted(
        russet_core::PixelDepth::F32,
        russet_core::ColorEncoding::LinearRgb,
    );
    let src = lin.f32_slice()?;
    let tmp = std::env::temp_dir();
    let stamp = std::process::id();
    let in_p = tmp.join(format!("russet_naf_in_{stamp}.f32"));
    let out_p = tmp.join(format!("russet_naf_out_{stamp}.f32"));
    let raw_bytes: Vec<u8> = src.iter().flat_map(|f| f.to_le_bytes()).collect();
    std::fs::write(&in_p, &raw_bytes).ok()?;

    let py_script = r#"
import sys, numpy as np, onnxruntime as ort
model_p, in_p, out_p, w, h, mix = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5]), float(sys.argv[6])
arr = np.fromfile(in_p, dtype=np.float32).reshape((h, w, 4))
lin = np.clip(arr[..., :3], 0.0, 1.0)
srgb = np.where(lin <= 0.0031308, lin * 12.92, 1.055 * np.power(np.maximum(lin, 1e-8), 1.0/2.4) - 0.055).astype(np.float32)
# Pad to multiple of 16 for NAFNet encoder-decoder strides
ph = (16 - (h % 16)) % 16
pw = (16 - (w % 16)) % 16
pad = np.pad(srgb, ((0, ph), (0, pw), (0, 0)), mode="reflect")
inp = pad.transpose(2, 0, 1)[None, ...]
provs = [p for p in ("CoreMLExecutionProvider", "DmlExecutionProvider", "CUDAExecutionProvider", "CPUExecutionProvider") if p in ort.get_available_providers()]
sess = ort.InferenceSession(model_p, providers=provs or ["CPUExecutionProvider"])
pred = sess.run(None, {sess.get_inputs()[0].name: inp})[0][0].transpose(1, 2, 0)[:h, :w, :]
pred = np.clip(pred, 0.0, 1.0)
pred_lin = np.where(pred <= 0.04045, pred / 12.92, np.power((pred + 0.055) / 1.055, 2.4)).astype(np.float32)
out = arr.copy()
out[..., :3] = np.maximum(0.0, arr[..., :3] * (1.0 - mix) + pred_lin * mix)
out.astype(np.float32).tofile(out_p)
"#;
    let py = if cfg!(target_os = "windows") {
        "python"
    } else {
        "python3"
    };
    let mix = (opts.denoise_amount / 100.0).clamp(0.0, 1.0);
    let ok = std::process::Command::new(py)
        .args([
            "-c",
            py_script,
            model.to_str()?,
            in_p.to_str()?,
            out_p.to_str()?,
            &w.to_string(),
            &h.to_string(),
            &format!("{mix:.4}"),
        ])
        .status()
        .ok()
        .is_some_and(|s| s.success());
    let _ = std::fs::remove_file(&in_p);
    if !ok {
        let _ = std::fs::remove_file(&out_p);
        return None;
    }
    let out_bytes = std::fs::read(&out_p).ok()?;
    let _ = std::fs::remove_file(&out_p);
    if out_bytes.len() != w * h * 4 * 4 {
        return None;
    }
    let floats: Vec<f32> = out_bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    russet_core::Surface::from_rgba32f(
        surface.width(),
        surface.height(),
        floats,
        russet_core::ColorEncoding::LinearRgb,
    )
    .ok()
}

/// Runs installed Swin2SR 2x (Apache-2.0) ONNX Super-Resolution on a linear 32-bit float surface.
/// Returns `None` cleanly when weights or ONNX Runtime are absent (falling back to Metal GPU 2x SR).
pub fn run_onnx_raw_superres_2x_f32(
    surface: &russet_core::Surface,
    _detail_preservation: f32,
) -> Option<russet_core::Surface> {
    let model = shared_raw_models_dir().join("swin2sr_x2_fp16.onnx");
    if !model.is_file() {
        return None;
    }
    let sw = surface.width() as usize;
    let sh = surface.height() as usize;
    if sw == 0 || sh == 0 {
        return None;
    }
    let lin = surface.converted(
        russet_core::PixelDepth::F32,
        russet_core::ColorEncoding::LinearRgb,
    );
    let src = lin.f32_slice()?;
    let tmp = std::env::temp_dir();
    let stamp = std::process::id();
    let in_p = tmp.join(format!("russet_sr_in_{stamp}.f32"));
    let out_p = tmp.join(format!("russet_sr_out_{stamp}.f32"));
    let raw_bytes: Vec<u8> = src.iter().flat_map(|f| f.to_le_bytes()).collect();
    std::fs::write(&in_p, &raw_bytes).ok()?;

    let py_script = r#"
import sys, numpy as np, onnxruntime as ort
model_p, in_p, out_p, w, h = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5])
arr = np.fromfile(in_p, dtype=np.float32).reshape((h, w, 4))
lin = np.clip(arr[..., :3], 0.0, 1.0)
srgb = np.where(lin <= 0.0031308, lin * 12.92, 1.055 * np.power(np.maximum(lin, 1e-8), 1.0/2.4) - 0.055).astype(np.float32)
ph = (8 - (h % 8)) % 8
pw = (8 - (w % 8)) % 8
pad = np.pad(srgb, ((0, ph), (0, pw), (0, 0)), mode="reflect")
inp = pad.transpose(2, 0, 1)[None, ...]
provs = [p for p in ("CoreMLExecutionProvider", "DmlExecutionProvider", "CUDAExecutionProvider", "CPUExecutionProvider") if p in ort.get_available_providers()]
sess = ort.InferenceSession(model_p, providers=provs or ["CPUExecutionProvider"])
pred = sess.run(None, {sess.get_inputs()[0].name: inp})[0][0].transpose(1, 2, 0)[:h*2, :w*2, :]
pred = np.clip(pred, 0.0, 1.0)
pred_lin = np.where(pred <= 0.04045, pred / 12.92, np.power((pred + 0.055) / 1.055, 2.4)).astype(np.float32)
out = np.ones((h * 2, w * 2, 4), dtype=np.float32)
out[..., :3] = pred_lin
out.tofile(out_p)
"#;
    let py = if cfg!(target_os = "windows") {
        "python"
    } else {
        "python3"
    };
    let ok = std::process::Command::new(py)
        .args([
            "-c",
            py_script,
            model.to_str()?,
            in_p.to_str()?,
            out_p.to_str()?,
            &sw.to_string(),
            &sh.to_string(),
        ])
        .status()
        .ok()
        .is_some_and(|s| s.success());
    let _ = std::fs::remove_file(&in_p);
    if !ok {
        let _ = std::fs::remove_file(&out_p);
        return None;
    }
    let out_bytes = std::fs::read(&out_p).ok()?;
    let _ = std::fs::remove_file(&out_p);
    let dw = sw * 2;
    let dh = sh * 2;
    if out_bytes.len() != dw * dh * 4 * 4 {
        return None;
    }
    let floats: Vec<f32> = out_bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    russet_core::Surface::from_rgba32f(
        dw as u32,
        dh as u32,
        floats,
        russet_core::ColorEncoding::LinearRgb,
    )
    .ok()
}

/// Registers the optional local ONNX neural RAW Enhance hooks with `russet-imaging` so any
/// installed NAFNet (MIT) / Swin2SR 2x (Apache-2.0) weights activate automatically.
pub fn register_neural_raw_enhance_hooks() {
    russet_imaging::raw_enhance::register_neural_raw_enhance_hooks(
        run_onnx_raw_denoise_f32,
        run_onnx_raw_superres_2x_f32,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_raw_and_lensfun_paths_are_well_formed() {
        let lf = shared_lensfun_dir();
        let rm = shared_raw_models_dir();
        assert!(lf.to_string_lossy().contains("LensProfiles"));
        assert!(rm.to_string_lossy().contains("raw_enhance"));
    }
}
