//! Photoshop 2026 `New Document` preset catalog, unit conversions, clipboard probe,
//! and `Home Screen` recent-files store shared by macOS, Windows, and Linux native shells.

use std::path::{Path, PathBuf};

use russet_core::{ColorMode, PixelDepth};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NewDocCategory {
    Recent,
    Saved,
    Photo,
    Print,
    ArtIllustration,
    Web,
    Mobile,
    FilmVideo,
}

impl NewDocCategory {
    pub const ALL: &'static [Self] = &[
        Self::Recent,
        Self::Saved,
        Self::Photo,
        Self::Print,
        Self::ArtIllustration,
        Self::Web,
        Self::Mobile,
        Self::FilmVideo,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Saved => "Saved",
            Self::Photo => "Photo",
            Self::Print => "Print",
            Self::ArtIllustration => "Art & Illustration",
            Self::Web => "Web",
            Self::Mobile => "Mobile",
            Self::FilmVideo => "Film & Video",
        }
    }

    pub fn section_header(self, count: usize) -> String {
        match self {
            Self::Recent => format!("YOUR RECENT ITEMS ({count})"),
            Self::Saved => format!("SAVED PRESETS ({count})"),
            _ => format!("BLANK DOCUMENT PRESETS ({count})"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DimensionUnit {
    Pixels,
    Inches,
    Centimeters,
    Millimeters,
    Points,
    Picas,
}

impl DimensionUnit {
    pub const ALL: &'static [Self] = &[
        Self::Pixels,
        Self::Inches,
        Self::Centimeters,
        Self::Millimeters,
        Self::Points,
        Self::Picas,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Pixels => "Pixels",
            Self::Inches => "Inches",
            Self::Centimeters => "Centimeters",
            Self::Millimeters => "Millimeters",
            Self::Points => "Points",
            Self::Picas => "Picas",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Pixels => "px",
            Self::Inches => "in",
            Self::Centimeters => "cm",
            Self::Millimeters => "mm",
            Self::Points => "pt",
            Self::Picas => "pc",
        }
    }

    pub fn to_pixels(self, value: f64, ppi: f64) -> f64 {
        let ppi = ppi.max(1.0);
        match self {
            Self::Pixels => value,
            Self::Inches => value * ppi,
            Self::Centimeters => value * ppi / 2.54,
            Self::Millimeters => value * ppi / 25.4,
            Self::Points => value * ppi / 72.0,
            Self::Picas => value * ppi / 6.0,
        }
    }

    pub fn from_pixels(self, px: f64, ppi: f64) -> f64 {
        let ppi = ppi.max(1.0);
        match self {
            Self::Pixels => px,
            Self::Inches => px / ppi,
            Self::Centimeters => px * 2.54 / ppi,
            Self::Millimeters => px * 25.4 / ppi,
            Self::Points => px * 72.0 / ppi,
            Self::Picas => px * 6.0 / ppi,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResolutionUnit {
    PixelsPerInch,
    PixelsPerCentimeter,
}

impl ResolutionUnit {
    pub const ALL: &'static [Self] = &[Self::PixelsPerInch, Self::PixelsPerCentimeter];

    pub fn label(self) -> &'static str {
        match self {
            Self::PixelsPerInch => "Pixels/Inch",
            Self::PixelsPerCentimeter => "Pixels/Centimeter",
        }
    }

    pub fn to_ppi(self, val: f64) -> f64 {
        match self {
            Self::PixelsPerInch => val,
            Self::PixelsPerCentimeter => val * 2.54,
        }
    }

    pub fn from_ppi(self, ppi: f64) -> f64 {
        match self {
            Self::PixelsPerInch => ppi,
            Self::PixelsPerCentimeter => ppi / 2.54,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorModeChoice {
    Rgb,
    Cmyk,
    Grayscale,
    Lab,
    Bitmap,
}

impl ColorModeChoice {
    pub const ALL: &'static [Self] = &[
        Self::Rgb,
        Self::Cmyk,
        Self::Grayscale,
        Self::Lab,
        Self::Bitmap,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rgb => "RGB Color",
            Self::Cmyk => "CMYK Color",
            Self::Grayscale => "Grayscale",
            Self::Lab => "Lab Color",
            Self::Bitmap => "Bitmap",
        }
    }

    pub fn to_color_mode(self) -> ColorMode {
        match self {
            Self::Rgb => ColorMode::Rgb,
            Self::Cmyk => ColorMode::Cmyk,
            Self::Grayscale => ColorMode::Grayscale,
            Self::Lab => ColorMode::Lab,
            Self::Bitmap => ColorMode::Bitmap,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BitDepthChoice {
    Bits8,
    Bits16,
    Bits32,
}

impl BitDepthChoice {
    pub const ALL: &'static [Self] = &[Self::Bits8, Self::Bits16, Self::Bits32];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bits8 => "8 bit",
            Self::Bits16 => "16 bit",
            Self::Bits32 => "32 bit",
        }
    }

    pub fn to_pixel_depth(self) -> PixelDepth {
        match self {
            Self::Bits8 => PixelDepth::U8,
            Self::Bits16 => PixelDepth::U16,
            Self::Bits32 => PixelDepth::F32,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackgroundChoice {
    White,
    Black,
    BackgroundColor,
    Transparent,
    Custom,
}

impl BackgroundChoice {
    pub const ALL: &'static [Self] = &[
        Self::White,
        Self::Black,
        Self::BackgroundColor,
        Self::Transparent,
        Self::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::White => "White",
            Self::Black => "Black",
            Self::BackgroundColor => "Background Color",
            Self::Transparent => "Transparent",
            Self::Custom => "Custom...",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorProfileChoice {
    WorkingRgbSrgb,
    DisplayP3,
    AdobeRgb1998,
    ProPhotoRgb,
    DontColorManage,
}

impl ColorProfileChoice {
    pub const ALL: &'static [Self] = &[
        Self::WorkingRgbSrgb,
        Self::DisplayP3,
        Self::AdobeRgb1998,
        Self::ProPhotoRgb,
        Self::DontColorManage,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::WorkingRgbSrgb => "Working RGB: sRGB IEC61966-2.1",
            Self::DisplayP3 => "Display P3",
            Self::AdobeRgb1998 => "Adobe RGB (1998)",
            Self::ProPhotoRgb => "ProPhoto RGB",
            Self::DontColorManage => "Don't Color Manage",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelAspectRatioChoice {
    Square,
    Ntsc,
    Pal,
    Hdv1080,
    Anamorphic2x,
}

impl PixelAspectRatioChoice {
    pub const ALL: &'static [Self] = &[
        Self::Square,
        Self::Ntsc,
        Self::Pal,
        Self::Hdv1080,
        Self::Anamorphic2x,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Square => "Square Pixels",
            Self::Ntsc => "D1/DV NTSC (0.91)",
            Self::Pal => "D1/DV PAL (1.09)",
            Self::Hdv1080 => "HD Anamorphic 1080 (1.33)",
            Self::Anamorphic2x => "Anamorphic 2:1 (2.0)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipboardImageProbe {
    pub width: u32,
    pub height: u32,
    pub ppi: f64,
}

impl ClipboardImageProbe {
    pub fn to_preset(self) -> NewDocPreset {
        NewDocPreset {
            id: "clipboard".to_string(),
            name: "Clipboard".to_string(),
            width: self.width as f64,
            height: self.height as f64,
            unit: DimensionUnit::Pixels,
            resolution_ppi: self.ppi,
            color_mode: ColorModeChoice::Rgb,
            depth: BitDepthChoice::Bits8,
            background: BackgroundChoice::Transparent,
            custom_bg: [255, 255, 255],
            artboards: false,
            is_clipboard: true,
            is_custom: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewDocPreset {
    pub id: String,
    pub name: String,
    pub width: f64,
    pub height: f64,
    pub unit: DimensionUnit,
    pub resolution_ppi: f64,
    pub color_mode: ColorModeChoice,
    pub depth: BitDepthChoice,
    pub background: BackgroundChoice,
    pub custom_bg: [u8; 3],
    pub artboards: bool,
    pub is_clipboard: bool,
    pub is_custom: bool,
}

impl NewDocPreset {
    pub fn new(
        id: &str,
        name: &str,
        width: f64,
        height: f64,
        unit: DimensionUnit,
        resolution_ppi: f64,
        artboards: bool,
    ) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            width,
            height,
            unit,
            resolution_ppi,
            color_mode: ColorModeChoice::Rgb,
            depth: BitDepthChoice::Bits8,
            background: BackgroundChoice::White,
            custom_bg: [255, 255, 255],
            artboards,
            is_clipboard: false,
            is_custom: false,
        }
    }

    pub fn aspect_ratio(&self) -> f64 {
        (self.width.max(1.0) / self.height.max(1.0)).clamp(0.30, 2.80)
    }

    pub fn subtitle(&self) -> String {
        format!(
            "{} x {} {} @ {} ppi",
            format_dim(self.width),
            format_dim(self.height),
            self.unit.short(),
            self.resolution_ppi.round() as i32
        )
    }
}

pub fn format_dim(val: f64) -> String {
    if (val.round() - val).abs() < 0.005 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewDocDraft {
    pub name: String,
    pub width: f64,
    pub height: f64,
    pub unit: DimensionUnit,
    pub resolution: f64,
    pub res_unit: ResolutionUnit,
    pub artboards: bool,
    pub color_mode: ColorModeChoice,
    pub depth: BitDepthChoice,
    pub background: BackgroundChoice,
    pub custom_bg: [u8; 3],
    pub profile: ColorProfileChoice,
    pub par: PixelAspectRatioChoice,
    pub advanced_expanded: bool,
    pub selected_preset_id: String,
}

impl Default for NewDocDraft {
    fn default() -> Self {
        Self {
            name: "Untitled-1".to_string(),
            width: 1920.0,
            height: 1080.0,
            unit: DimensionUnit::Pixels,
            resolution: 72.0,
            res_unit: ResolutionUnit::PixelsPerInch,
            artboards: false,
            color_mode: ColorModeChoice::Rgb,
            depth: BitDepthChoice::Bits8,
            background: BackgroundChoice::Transparent,
            custom_bg: [255, 255, 255],
            profile: ColorProfileChoice::WorkingRgbSrgb,
            par: PixelAspectRatioChoice::Square,
            advanced_expanded: false,
            selected_preset_id: "default-web".to_string(),
        }
    }
}

impl NewDocDraft {
    pub fn apply_preset(&mut self, p: &NewDocPreset) {
        self.width = p.width;
        self.height = p.height;
        self.unit = p.unit;
        self.resolution = self.res_unit.from_ppi(p.resolution_ppi);
        self.artboards = p.artboards;
        self.color_mode = p.color_mode;
        self.depth = p.depth;
        self.background = p.background;
        self.custom_bg = p.custom_bg;
        self.selected_preset_id = p.id.clone();
    }

    pub fn ppi(&self) -> f64 {
        self.res_unit.to_ppi(self.resolution).clamp(1.0, 2400.0)
    }

    pub fn is_landscape(&self) -> bool {
        self.width >= self.height
    }

    pub fn set_orientation(&mut self, landscape: bool) {
        if (landscape && self.width < self.height) || (!landscape && self.width > self.height) {
            std::mem::swap(&mut self.width, &mut self.height);
        }
    }

    pub fn set_unit(&mut self, next: DimensionUnit) {
        if next == self.unit {
            return;
        }
        let ppi = self.ppi();
        let wpx = self.unit.to_pixels(self.width, ppi);
        let hpx = self.unit.to_pixels(self.height, ppi);
        self.unit = next;
        self.width = next.from_pixels(wpx, ppi);
        self.height = next.from_pixels(hpx, ppi);
    }

    pub fn set_res_unit(&mut self, next: ResolutionUnit) {
        if next == self.res_unit {
            return;
        }
        let ppi = self.ppi();
        self.res_unit = next;
        self.resolution = next.from_ppi(ppi);
    }

    pub fn pixel_dimensions(&self) -> (u32, u32) {
        let ppi = self.ppi();
        let w = self
            .unit
            .to_pixels(self.width, ppi)
            .round()
            .clamp(1.0, 30000.0) as u32;
        let h = self
            .unit
            .to_pixels(self.height, ppi)
            .round()
            .clamp(1.0, 30000.0) as u32;
        (w, h)
    }

    pub fn background_rgba(&self, session_bg: [u8; 3]) -> [u8; 4] {
        match self.background {
            BackgroundChoice::White => [255, 255, 255, 255],
            BackgroundChoice::Black => [0, 0, 0, 255],
            BackgroundChoice::BackgroundColor => [session_bg[0], session_bg[1], session_bg[2], 255],
            BackgroundChoice::Transparent => [0, 0, 0, 0],
            BackgroundChoice::Custom => {
                [self.custom_bg[0], self.custom_bg[1], self.custom_bg[2], 255]
            }
        }
    }

    pub fn to_custom_preset(&self, custom_name: &str, is_custom: bool) -> NewDocPreset {
        let id = format!(
            "{}-{}x{}-{:?}-{}",
            if is_custom { "saved" } else { "recent" },
            format_dim(self.width),
            format_dim(self.height),
            self.unit,
            self.ppi().round() as i32
        );
        NewDocPreset {
            id,
            name: if custom_name.trim().is_empty() {
                "Custom".to_string()
            } else {
                custom_name.trim().to_string()
            },
            width: self.width,
            height: self.height,
            unit: self.unit,
            resolution_ppi: self.ppi(),
            color_mode: self.color_mode,
            depth: self.depth,
            background: self.background,
            custom_bg: self.custom_bg,
            artboards: self.artboards,
            is_clipboard: false,
            is_custom,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NewDocCatalog {
    pub recent: Vec<NewDocPreset>,
    pub saved: Vec<NewDocPreset>,
}

impl NewDocCatalog {
    fn path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
        Some(
            PathBuf::from(home)
                .join(".russet")
                .join("new_doc_presets.json"),
        )
    }

    pub fn load() -> Self {
        if let Some(p) = Self::path() {
            if let Ok(text) = std::fs::read_to_string(p) {
                if let Ok(cat) = serde_json::from_str::<Self>(&text) {
                    return cat;
                }
            }
        }
        Self::default()
    }

    pub fn persist(&self) {
        if let Some(p) = Self::path() {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(json) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(p, json);
            }
        }
    }

    pub fn record_recent(&mut self, preset: NewDocPreset) {
        self.recent.retain(|p| {
            !(p.unit == preset.unit
                && (p.width - preset.width).abs() < 0.01
                && (p.height - preset.height).abs() < 0.01
                && (p.resolution_ppi - preset.resolution_ppi).abs() < 0.5)
        });
        let mut entry = preset;
        entry.is_clipboard = false;
        entry.is_custom = false;
        if entry.name.starts_with("Untitled") {
            entry.name = "Custom".to_string();
        }
        self.recent.insert(0, entry);
        if self.recent.len() > 20 {
            self.recent.truncate(20);
        }
        self.persist();
    }

    pub fn save_custom(&mut self, preset: NewDocPreset) {
        self.saved.retain(|p| p.name != preset.name);
        let mut entry = preset;
        entry.is_custom = true;
        entry.is_clipboard = false;
        self.saved.insert(0, entry);
        self.persist();
    }

    pub fn delete_saved(&mut self, id: &str) {
        self.saved.retain(|p| p.id != id);
        self.persist();
    }

    pub fn presets_for(
        &self,
        category: NewDocCategory,
        clipboard: Option<ClipboardImageProbe>,
        filter: &str,
    ) -> Vec<NewDocPreset> {
        let mut list = match category {
            NewDocCategory::Recent => {
                let mut out = Vec::new();
                if let Some(cb) = clipboard {
                    out.push(cb.to_preset());
                }
                if self.recent.is_empty() {
                    out.push(NewDocPreset::new(
                        "default-russet",
                        "Default Russet Size",
                        7.0,
                        5.0,
                        DimensionUnit::Inches,
                        300.0,
                        false,
                    ));
                    out.push(NewDocPreset::new(
                        "default-web",
                        "Web Large",
                        1920.0,
                        1080.0,
                        DimensionUnit::Pixels,
                        72.0,
                        false,
                    ));
                    out.push(NewDocPreset::new(
                        "default-square",
                        "Square 1080",
                        1080.0,
                        1080.0,
                        DimensionUnit::Pixels,
                        72.0,
                        false,
                    ));
                    out.push(NewDocPreset::new(
                        "default-4k",
                        "UHD 4K",
                        3840.0,
                        2160.0,
                        DimensionUnit::Pixels,
                        72.0,
                        false,
                    ));
                } else {
                    out.extend(self.recent.iter().cloned());
                }
                out
            }
            NewDocCategory::Saved => self.saved.clone(),
            NewDocCategory::Photo => Self::photo_presets(),
            NewDocCategory::Print => Self::print_presets(),
            NewDocCategory::ArtIllustration => Self::art_presets(),
            NewDocCategory::Web => Self::web_presets(),
            NewDocCategory::Mobile => Self::mobile_presets(),
            NewDocCategory::FilmVideo => Self::film_presets(),
        };
        let q = filter.trim().to_lowercase();
        if !q.is_empty() {
            list.retain(|p| {
                p.name.to_lowercase().contains(&q) || p.subtitle().to_lowercase().contains(&q)
            });
        }
        list
    }

    pub fn photo_presets() -> Vec<NewDocPreset> {
        vec![
            NewDocPreset::new(
                "photo-default",
                "Default Russet Size",
                7.0,
                5.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "photo-l-2x3",
                "Landscape, 2x3",
                3.0,
                2.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "photo-l-4x6",
                "Landscape, 4x6",
                6.0,
                4.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "photo-l-5x7",
                "Landscape, 5x7",
                7.0,
                5.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "photo-l-8x10",
                "Landscape, 8x10",
                10.0,
                8.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "photo-p-2x3",
                "Portrait, 2x3",
                2.0,
                3.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "photo-p-4x6",
                "Portrait, 4x6",
                4.0,
                6.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "photo-p-5x7",
                "Portrait, 5x7",
                5.0,
                7.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "photo-p-8x10",
                "Portrait, 8x10",
                8.0,
                10.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
        ]
    }

    pub fn print_presets() -> Vec<NewDocPreset> {
        vec![
            NewDocPreset::new(
                "print-letter",
                "Letter",
                8.5,
                11.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "print-legal",
                "Legal",
                8.5,
                14.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "print-tabloid",
                "Tabloid",
                11.0,
                17.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "print-a4",
                "A4",
                210.0,
                297.0,
                DimensionUnit::Millimeters,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "print-a3",
                "A3",
                297.0,
                420.0,
                DimensionUnit::Millimeters,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "print-a5",
                "A5",
                148.0,
                210.0,
                DimensionUnit::Millimeters,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "print-a6",
                "A6",
                105.0,
                148.0,
                DimensionUnit::Millimeters,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "print-b5",
                "B5",
                176.0,
                250.0,
                DimensionUnit::Millimeters,
                300.0,
                false,
            ),
        ]
    }

    pub fn art_presets() -> Vec<NewDocPreset> {
        vec![
            NewDocPreset::new(
                "art-1000",
                "1000 Pixel Grid",
                1000.0,
                1000.0,
                DimensionUnit::Pixels,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "art-2000",
                "2000 Pixel Grid",
                2000.0,
                2000.0,
                DimensionUnit::Pixels,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "art-poster",
                "Poster 18x24 in",
                18.0,
                24.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "art-postcard",
                "Postcard 4x6 in",
                6.0,
                4.0,
                DimensionUnit::Inches,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "art-1080",
                "1080p Painting",
                1920.0,
                1080.0,
                DimensionUnit::Pixels,
                300.0,
                false,
            ),
            NewDocPreset::new(
                "art-4k",
                "4K Illustration",
                3840.0,
                2160.0,
                DimensionUnit::Pixels,
                300.0,
                false,
            ),
        ]
    }

    pub fn web_presets() -> Vec<NewDocPreset> {
        vec![
            NewDocPreset::new(
                "web-common",
                "Web Most Common",
                1366.0,
                768.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
            NewDocPreset::new(
                "web-large",
                "Web Large",
                1920.0,
                1080.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
            NewDocPreset::new(
                "web-medium",
                "Web Medium",
                1440.0,
                900.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
            NewDocPreset::new(
                "web-min",
                "Web Minimum",
                1024.0,
                768.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
            NewDocPreset::new(
                "web-mbp14",
                "MacBook Pro 14",
                3024.0,
                1964.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
            NewDocPreset::new(
                "web-mbp16",
                "MacBook Pro 16",
                3456.0,
                2234.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
            NewDocPreset::new(
                "web-imac24",
                "iMac 24",
                4480.0,
                2520.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
        ]
    }

    pub fn mobile_presets() -> Vec<NewDocPreset> {
        vec![
            NewDocPreset::new(
                "mob-16pro",
                "iPhone 16 Pro",
                1206.0,
                2622.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
            NewDocPreset::new(
                "mob-16",
                "iPhone 16",
                1179.0,
                2556.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
            NewDocPreset::new(
                "mob-se",
                "iPhone SE",
                750.0,
                1334.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
            NewDocPreset::new(
                "mob-ipad13",
                "iPad Pro 13\"",
                2064.0,
                2752.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
            NewDocPreset::new(
                "mob-ipadair",
                "iPad Air",
                1640.0,
                2360.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
            NewDocPreset::new(
                "mob-android",
                "Android 1080p",
                1080.0,
                1920.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
            NewDocPreset::new(
                "mob-watch",
                "Apple Watch Ultra",
                410.0,
                502.0,
                DimensionUnit::Pixels,
                72.0,
                true,
            ),
        ]
    }

    pub fn film_presets() -> Vec<NewDocPreset> {
        vec![
            NewDocPreset::new(
                "film-1080",
                "HDTV 1080p",
                1920.0,
                1080.0,
                DimensionUnit::Pixels,
                72.0,
                false,
            ),
            NewDocPreset::new(
                "film-720",
                "HDV/HDTV 720p",
                1280.0,
                720.0,
                DimensionUnit::Pixels,
                72.0,
                false,
            ),
            NewDocPreset::new(
                "film-4k",
                "UHDTV / 4K",
                3840.0,
                2160.0,
                DimensionUnit::Pixels,
                72.0,
                false,
            ),
            NewDocPreset::new(
                "film-dci4k",
                "DCI 4K",
                4096.0,
                2160.0,
                DimensionUnit::Pixels,
                72.0,
                false,
            ),
            NewDocPreset::new(
                "film-dci2k",
                "DCI 2K",
                2048.0,
                1080.0,
                DimensionUnit::Pixels,
                72.0,
                false,
            ),
            NewDocPreset::new(
                "film-vertical",
                "Social Vertical 9:16",
                1080.0,
                1920.0,
                DimensionUnit::Pixels,
                72.0,
                false,
            ),
            NewDocPreset::new(
                "film-square",
                "Social Square 1:1",
                1080.0,
                1080.0,
                DimensionUnit::Pixels,
                72.0,
                false,
            ),
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentFileEntry {
    pub path: PathBuf,
    pub name: String,
    pub dims: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RecentFilesStore {
    pub items: Vec<RecentFileEntry>,
}

impl RecentFilesStore {
    fn path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
        Some(
            PathBuf::from(home)
                .join(".russet")
                .join("recent_files.json"),
        )
    }

    pub fn load() -> Self {
        if let Some(p) = Self::path() {
            if let Ok(text) = std::fs::read_to_string(p) {
                if let Ok(store) = serde_json::from_str::<Self>(&text) {
                    return store;
                }
            }
        }
        Self::default()
    }

    pub fn persist(&self) {
        if let Some(p) = Self::path() {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(json) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(p, json);
            }
        }
    }

    pub fn record(&mut self, path: &Path, width: u32, height: u32) {
        self.items.retain(|e| e.path != path);
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        self.items.insert(
            0,
            RecentFileEntry {
                path: path.to_path_buf(),
                name,
                dims: format!("{width} x {height} px"),
            },
        );
        if self.items.len() > 20 {
            self.items.truncate(20);
        }
        self.persist();
    }
}
