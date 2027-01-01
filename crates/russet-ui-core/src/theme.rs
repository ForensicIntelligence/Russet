//! Exact Adobe Photoshop 27.2.0 Spectrum Dark theme tokens and cross-platform menu bar prefs.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// UI-agnostic 8-bit RGBA color token shared by macOS AppKit, Windows Direct2D, and Linux GTK4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
    pub fn to_f64_rgba(self) -> (f64, f64, f64, f64) {
        (
            self.r as f64 / 255.0,
            self.g as f64 / 255.0,
            self.b as f64 / 255.0,
            self.a as f64 / 255.0,
        )
    }
    pub fn to_f32_rgba(self) -> [f32; 4] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            self.a as f32 / 255.0,
        ]
    }
    pub fn to_u32_argb(self) -> u32 {
        ((self.a as u32) << 24) | ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }
    pub fn to_win32_colorref(self) -> u32 {
        (self.r as u32) | ((self.g as u32) << 8) | ((self.b as u32) << 16)
    }
}

/// Adobe Photoshop 27.2.0 Dark Spectrum palette (exact values measured from Photato & PS 27.2).
pub struct SpectrumDark;

impl SpectrumDark {
    /// Main toolbar, options bar, and top chrome (`#383838`).
    pub const CHROME: Rgba8 = Rgba8::rgb(56, 56, 56);
    /// Right-hand dock panel body (`#323232`).
    pub const PANEL: Rgba8 = Rgba8::rgb(50, 50, 50);
    /// Panel header & inactive tab strip (`#2B2B2B`).
    pub const TAB: Rgba8 = Rgba8::rgb(43, 43, 43);
    /// Active tab surface (`#383838`).
    pub const TAB_ACTIVE: Rgba8 = Rgba8::rgb(56, 56, 56);
    /// Recessed text field / numeric input well (`#262626`).
    pub const FIELD: Rgba8 = Rgba8::rgb(38, 38, 38);
    /// Recessed active tool button well (`#1E1F23`).
    pub const SELECTED_WELL: Rgba8 = Rgba8::rgb(30, 31, 35);
    /// Hover highlight (`#4A4C52`).
    pub const HOVER: Rgba8 = Rgba8::rgb(74, 76, 82);
    /// Canvas surround workspace background (`#282828`).
    pub const CANVAS_BG: Rgba8 = Rgba8::rgb(40, 40, 40);
    /// Hairline divider stroke (`#1E1E1E`).
    pub const LINE: Rgba8 = Rgba8::rgb(30, 30, 30);
    /// Adobe Spectrum primary accent blue (`#2680EB`).
    pub const ACCENT: Rgba8 = Rgba8::rgb(38, 128, 235);
    /// Active / primary UI text (`#ECEEEF`).
    pub const TEXT_PRIMARY: Rgba8 = Rgba8::rgb(236, 238, 239);
    /// Secondary / muted UI text (`#A6AAB2`).
    pub const TEXT_MUTED: Rgba8 = Rgba8::rgb(166, 170, 178);
    /// Destructive / warning indicator (`#E34850`).
    pub const DANGER: Rgba8 = Rgba8::rgb(227, 72, 80);
}

/// Persistent menu bar visibility preferences enforcing the user invariant:
/// Global menu bar and/or In-App menu bar may both be active, and at least one MUST remain active.
fn default_true() -> bool {
    true
}

fn default_export_quality() -> u8 {
    92
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuBarPrefs {
    pub show_global_menu: bool,
    pub show_in_app_menu: bool,
    #[serde(default = "default_true")]
    pub open_as_tabs: bool,
    /// Quick Export / Export As default format index: 0=PNG, 1=JPEG, 2=WebP, 3=TIFF
    #[serde(default)]
    pub quick_export_format: usize,
    #[serde(default = "default_export_quality")]
    pub quick_export_quality: u8,
    #[serde(default = "default_true")]
    pub quick_export_srgb: bool,
    #[serde(default)]
    pub quick_export_metadata: bool,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub auto_install_updates: bool,
    #[serde(default = "default_true")]
    pub include_prereleases: bool,
    /// Saved main workspace window frame `[x, y, width, height]` in logical screen points.
    /// `None` launches maximized to the display's full `visibleFrame`.
    #[serde(default)]
    pub window_frame: Option<[i32; 4]>,
    /// Last build key (`"1.0.1-1108"`) for which the What's New dialog was shown.
    #[serde(default)]
    pub whats_new_last_seen_build: Option<String>,
    /// When `false` (default), What's New appears automatically after fresh install or update.
    #[serde(default)]
    pub suppress_whats_new: bool,
    /// When `true` (default), Workflow Flowchart suggests the Top 3 most likely next/previous paths.
    #[serde(default = "default_true")]
    pub flowchart_smart_suggestions: bool,
    /// When `true` (default), shows the optional AI Workflow Builder bar (typing + voice mic).
    #[serde(default = "default_true")]
    pub flowchart_ai_builder_enabled: bool,
    /// Becomes `true` after the user sees or dismisses the first-time Flowchart walkthrough prompt.
    #[serde(default)]
    pub flowchart_walkthrough_seen: bool,
}

impl Default for MenuBarPrefs {
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                show_global_menu: true,
                show_in_app_menu: false,
                open_as_tabs: true,
                quick_export_format: 0,
                quick_export_quality: 92,
                quick_export_srgb: true,
                quick_export_metadata: false,
                auto_check_updates: true,
                auto_install_updates: false,
                include_prereleases: true,
                window_frame: None,
                whats_new_last_seen_build: None,
                suppress_whats_new: false,
                flowchart_smart_suggestions: true,
                flowchart_ai_builder_enabled: true,
                flowchart_walkthrough_seen: false,
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self {
                show_global_menu: true,
                show_in_app_menu: true,
                open_as_tabs: true,
                quick_export_format: 0,
                quick_export_quality: 92,
                quick_export_srgb: true,
                quick_export_metadata: false,
                auto_check_updates: true,
                auto_install_updates: false,
                include_prereleases: true,
                window_frame: None,
                whats_new_last_seen_build: None,
                suppress_whats_new: false,
                flowchart_smart_suggestions: true,
                flowchart_ai_builder_enabled: true,
                flowchart_walkthrough_seen: false,
            }
        }
    }
}

impl MenuBarPrefs {
    /// Returns the preferred file extension for `quick_export_format`.
    /// Returns `true` on fresh install or after an update to a new build, unless the user
    /// explicitly enabled "Don't show this again" (`suppress_whats_new == true`).
    pub fn should_show_whats_new(&self, current_build_key: &str) -> bool {
        !self.suppress_whats_new
            && self.whats_new_last_seen_build.as_deref() != Some(current_build_key)
    }

    pub fn mark_whats_new_seen(&mut self, current_build_key: &str) {
        self.whats_new_last_seen_build = Some(current_build_key.to_string());
    }

    pub fn quick_export_extension(&self) -> &'static str {
        match self.quick_export_format {
            1 => "jpg",
            2 => "webp",
            3 => "tiff",
            4 => "psd",
            _ => "png",
        }
    }
    pub fn enforce_invariant(&mut self) {
        if !self.show_global_menu && !self.show_in_app_menu {
            self.show_in_app_menu = true;
        }
    }

    /// Attempts to toggle Global menu visibility. Returns `false` if turning it off would leave
    /// zero active menu bars (invariant protected).
    pub fn set_global(&mut self, enabled: bool) -> bool {
        if !enabled && !self.show_in_app_menu {
            return false;
        }
        self.show_global_menu = enabled;
        self.enforce_invariant();
        true
    }

    /// Attempts to toggle In-App menu visibility. Returns `false` if turning it off would leave
    /// zero active menu bars (invariant protected).
    pub fn set_in_app(&mut self, enabled: bool) -> bool {
        if !enabled && !self.show_global_menu {
            return false;
        }
        self.show_in_app_menu = enabled;
        self.enforce_invariant();
        true
    }

    fn prefs_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)?;
        Some(home.join(".config").join("russet").join("menu_bar.json"))
    }

    pub fn load() -> Self {
        let mut prefs = Self::prefs_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .unwrap_or_default();
        prefs.enforce_invariant();
        prefs
    }

    pub fn save(&self) {
        if let Some(path) = Self::prefs_path() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(json) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(path, json);
            }
        }
    }
}
