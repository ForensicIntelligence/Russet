//! CLI launch configuration shared across macOS, Windows, and Linux native shells.

use std::path::PathBuf;

#[derive(Debug, Clone, Default)]
pub struct LaunchConfig {
    pub open_paths: Vec<PathBuf>,
    pub api_port: Option<u16>,
    pub api_token: Option<String>,
    pub window_pos: Option<[f32; 2]>,
    pub window_size: Option<[f32; 2]>,
    pub no_splash: bool,
    pub show_tour: bool,
    pub global_menu: Option<bool>,
    pub in_app_menu: Option<bool>,
}
