//! Zero-pixel beta diagnostics bundle & crash recovery autosave manager for Russet.

use std::fs;
use std::path::{Path, PathBuf};

use russet_gpu::ComputeBackend;

use crate::session::RussetSession;

/// Collects zero-pixel diagnostic metadata for `Help > Copy Diagnostics Bundle`.
pub fn build_diagnostics_bundle(session: &RussetSession) -> String {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let gpu_kind = session.engine.kind().label();
    let gpu_name = session.engine.device_name();
    let recovery_count = CrashRecoveryManager::default_dir()
        .map(|d| CrashRecoveryManager::new(d).pending_files().len())
        .unwrap_or(0);

    let mut lines = vec![
        "=== Russet Diagnostics Bundle (Zero Pixel Data) ===".to_string(),
        format!(
            "App: Russet {} (Build {})",
            env!("CARGO_PKG_VERSION"),
            RussetSession::current_build_key()
        ),
        format!("Platform: {} / {}", os, arch),
        format!("GPU Engine: {} ({})", gpu_kind, gpu_name),
        format!(
            "Open Documents: {} · Recovery Snapshots Pending: {}",
            session.tabs.len(),
            recovery_count
        ),
    ];

    if let Some(tab) = session.active_tab_ref() {
        lines.push(format!(
            "Active Document: {}x{} px · {:?} · {} layer(s) · zoom {}% · floating={}",
            tab.doc.width,
            tab.doc.height,
            tab.doc.depth,
            tab.doc.layers.len(),
            (tab.zoom * 100.0).round() as i32,
            tab.floating
        ));
    } else {
        lines.push("Active Document: None".to_string());
    }
    lines.push(format!(
        "Active Tool: {:?} · Status: {}",
        session.tool, session.status_message
    ));
    lines.join("\n")
}

/// Manages autosave `.russet` crash-recovery snapshots in `~/.config/russet/recovery/`.
#[derive(Debug, Clone)]
pub struct CrashRecoveryManager {
    dir: PathBuf,
}

impl CrashRecoveryManager {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn default_dir() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)?;
        Some(home.join(".config").join("russet").join("recovery"))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Writes recovery `.russet` backups for all currently dirty documents.
    pub fn save_dirty_snapshots(&self, session: &RussetSession) -> usize {
        if fs::create_dir_all(&self.dir).is_err() {
            return 0;
        }
        let mut written = 0;
        for tab in &session.tabs {
            if !tab.dirty {
                continue;
            }
            let safe_name: String = tab
                .doc
                .name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .take(48)
                .collect();
            let path = self
                .dir
                .join(format!("recovery_{}_{}.russet", tab.uid, safe_name));
            if russet_io::save_document(&tab.doc, &path).is_ok() {
                written += 1;
            }
        }
        written
    }

    /// Lists any pending `.russet` crash recovery snapshots left by a prior non-clean exit.
    pub fn pending_files(&self) -> Vec<PathBuf> {
        let Ok(rd) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut out: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("russet"))
            })
            .collect();
        out.sort();
        out
    }

    /// Removes all recovery snapshots (called on clean quit or user dismissal).
    pub fn clear_all(&self) {
        for p in self.pending_files() {
            let _ = fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russet_core::PixelDepth;
    use russet_gpu::ComputeEngine;
    use std::sync::Arc;

    #[test]
    fn diagnostics_bundle_contains_metadata_and_zero_pixels() {
        let engine = Arc::new(ComputeEngine::auto_detect());
        let mut s = RussetSession::new(engine);
        s.new_document("DiagTest", 200, 100, PixelDepth::U8, [10, 20, 30, 255]);
        let bundle = build_diagnostics_bundle(&s);
        assert!(bundle.contains("Zero Pixel Data"));
        assert!(bundle.contains("200x100 px"));
        assert!(bundle.contains("GPU Engine:"));
    }

    #[test]
    fn crash_recovery_snapshot_roundtrip_and_clear() {
        let dir = std::env::temp_dir().join(format!("russet_rec_test_{}", std::process::id()));
        let mgr = CrashRecoveryManager::new(dir.clone());
        mgr.clear_all();

        let engine = Arc::new(ComputeEngine::auto_detect());
        let mut s = RussetSession::new(engine);
        s.new_document("UnsavedWork", 64, 48, PixelDepth::U8, [180, 90, 40, 255]);
        s.tabs[0].dirty = true;

        assert_eq!(mgr.save_dirty_snapshots(&s), 1);
        let files = mgr.pending_files();
        assert_eq!(files.len(), 1);
        let reopened = russet_io::open_document(&files[0]).expect("recovery file readable");
        assert_eq!((reopened.width, reopened.height), (64, 48));

        mgr.clear_all();
        assert!(mgr.pending_files().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
