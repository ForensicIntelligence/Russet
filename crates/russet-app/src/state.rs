//! Desktop application document state, tools, dialogs, and OS clipboard bridge.

use std::path::PathBuf;
use std::time::Instant;

use eframe::egui;
use russet_ai::{CloudImageProvider, EditPlan};
use russet_core::{ColorEncoding, ColorMode, Document, HistoryStack, PixelDepth, Surface};
use russet_imaging::{composite_document, ResamplingMethod, SphereMode};

/// Active tool in Photoshop's vertical toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTool {
    Move,
    Marquee,
    Brush,
    Eraser,
    Fill,
    Eyedropper,
    Hand,
    Zoom,
}

impl ActiveTool {
    pub fn label(self) -> &'static str {
        match self {
            Self::Move => "Move (V)",
            Self::Marquee => "Rectangular Marquee (M)",
            Self::Brush => "Brush (B)",
            Self::Eraser => "Eraser (E)",
            Self::Fill => "Paint Bucket (G)",
            Self::Eyedropper => "Eyedropper (I)",
            Self::Hand => "Hand (H)",
            Self::Zoom => "Zoom (Z)",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Move => "✥",
            Self::Marquee => "▭",
            Self::Brush => "✎",
            Self::Eraser => "⌫",
            Self::Fill => "▧",
            Self::Eyedropper => "◎",
            Self::Hand => "✋",
            Self::Zoom => "🔍",
        }
    }
}

/// One open document tab in the Russet desktop workspace.
pub struct DesktopDoc {
    pub doc: Document,
    pub history: HistoryStack,
    pub file_path: Option<PathBuf>,
    pub zoom: f32,
    pub pan: egui::Vec2,
    pub dirty: bool,
    pub texture: Option<egui::TextureHandle>,
    pub texture_revision: u64,
    pub histogram: ([u32; 256], [u32; 256], [u32; 256]),
    pub last_composite: Option<Surface>,
}

impl DesktopDoc {
    pub fn new(doc: Document, file_path: Option<PathBuf>) -> Self {
        let history = HistoryStack::new("Open / New Document", doc.clone());
        Self {
            doc,
            history,
            file_path,
            zoom: 1.0,
            pan: egui::Vec2::ZERO,
            dirty: false,
            texture: None,
            texture_revision: 0,
            histogram: ([0; 256], [0; 256], [0; 256]),
            last_composite: None,
        }
    }

    pub fn commit_state(&mut self, label: impl Into<String>) {
        self.doc.revision += 1;
        self.dirty = true;
        self.history.push(label, self.doc.clone());
    }

    /// Re-composites and uploads the GPU display texture only when `doc.revision` changed.
    pub fn ensure_texture(&mut self, ctx: &egui::Context) -> Option<&egui::TextureHandle> {
        if self.texture.is_some() && self.texture_revision == self.doc.revision {
            return self.texture.as_ref();
        }
        let comp = composite_document(&self.doc).ok()?;
        let s8 = if comp.depth() == PixelDepth::U8 {
            comp
        } else {
            comp.converted(PixelDepth::U8, ColorEncoding::SRgb)
        };

        // Recompute RGB histogram (subsampled for huge canvases so it stays < 1ms)
        let (mut hr, mut hg, mut hb) = ([0u32; 256], [0u32; 256], [0u32; 256]);
        let px = s8.bytes();
        let stride = ((s8.pixel_count() / 65_536).max(1)) * 4;
        let mut i = 0;
        while i + 3 < px.len() {
            if px[i + 3] > 0 {
                hr[px[i] as usize] += 1;
                hg[px[i + 1] as usize] += 1;
                hb[px[i + 2] as usize] += 1;
            }
            i += stride;
        }
        self.histogram = (hr, hg, hb);

        let color_img = egui::ColorImage::from_rgba_unmultiplied(
            [s8.width() as usize, s8.height() as usize],
            s8.bytes(),
        );
        let tex = ctx.load_texture(
            format!("russet_doc_{}", self.doc.name),
            color_img,
            egui::TextureOptions::NEAREST,
        );
        self.last_composite = Some(s8);
        self.texture = Some(tex);
        self.texture_revision = self.doc.revision;
        self.texture.as_ref()
    }
}

/// Background fill option for New Document dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewDocBackground {
    White,
    Black,
    Transparent,
    Custom,
}

/// Photoshop-style modal dialogs.
#[derive(Debug, Clone)]
pub enum ActiveDialog {
    NewDocument {
        name: String,
        width: u32,
        height: u32,
        dpi: f32,
        depth: PixelDepth,
        background: NewDocBackground,
        custom_bg: [u8; 3],
        clipboard_dims: Option<(u32, u32)>,
        paste_clipboard_on_create: bool,
    },
    ImageSize {
        width: u32,
        height: u32,
        constrain: bool,
        aspect: f64,
        method: ResamplingMethod,
    },
    CanvasSize {
        width: u32,
        height: u32,
        /// 3x3 anchor grid: `0..=2` for col (left/center/right) and row (top/mid/bottom).
        anchor_x: usize,
        anchor_y: usize,
    },
    Levels {
        input_black: u8,
        input_white: u8,
        gamma: f32,
        output_black: u8,
        output_white: u8,
    },
    BrightnessContrast {
        brightness: i32,
        contrast: i32,
        legacy: bool,
    },
    Vibrance {
        vibrance: f32,
        saturation: f32,
    },
    PhotoFilter {
        rgb: [u8; 3],
        density: f32,
        preserve_luminosity: bool,
    },
    BlackWhite {
        red: f32,
        yellow: f32,
        green: f32,
        cyan: f32,
        blue: f32,
        magenta: f32,
    },
    HueSaturation {
        hue: i32,
        saturation: i32,
        lightness: i32,
        colorize: bool,
    },
    GaussianBlur {
        radius: f32,
    },
    UnsharpMask {
        amount: f32,
        radius: f32,
        threshold: u8,
    },
    HighPass {
        radius: f32,
    },
    MotionBlur {
        angle: f32,
        distance: f32,
    },
    SurfaceBlur {
        radius: usize,
        threshold: u8,
    },
    Mosaic {
        cell_size: usize,
    },
    Twirl {
        angle: f32,
    },
    Spherize {
        amount: f32,
        mode: SphereMode,
    },
    Pinch {
        amount: f32,
    },
    AiStudio {
        provider: CloudImageProvider,
        base_url: String,
        model: String,
        api_key: String,
        prompt: String,
        feather: f32,
        status: String,
    },
    LocalApiServer,
    About,
}

/// Live local API server handle when toggled on from the desktop GUI.
pub struct LiveServerInfo {
    pub url: String,
    pub token: String,
    pub handle: tokio::task::JoinHandle<()>,
}

/// Builds a rich colorful studio starter canvas so launching Russet immediately shows crisp GPU rendering.
pub fn create_starter_document() -> Document {
    let (w, h) = (1280u32, 800u32);
    let mut doc = Document::new_with_format(
        "Untitled-1",
        w,
        h,
        ColorMode::Rgb,
        PixelDepth::U8,
        ColorEncoding::SRgb,
    );
    doc.dpi = 72.0;

    // Subtle twilight studio gradient background with crisp geometric focal ring
    let mut bytes = vec![0u8; (w * h * 4) as usize];
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.48;
    for y in 0..h {
        let ty = y as f32 / h as f32;
        for x in 0..w {
            let tx = x as f32 / w as f32;
            let dx = (x as f32 - cx) / 260.0;
            let dy = (y as f32 - cy) / 260.0;
            let r = (dx * dx + dy * dy).sqrt();
            let glow = (-r * r * 1.4).exp();
            let ring = (-(r - 0.82).powi(2) * 180.0).exp();

            let base_r = 22.0 + 38.0 * tx + 215.0 * glow + 240.0 * ring;
            let base_g = 28.0 + 42.0 * (1.0 - ty) + 125.0 * glow + 160.0 * ring;
            let base_b = 54.0 + 88.0 * (1.0 - ty) + 45.0 * glow + 50.0 * ring;

            let i = ((y * w + x) * 4) as usize;
            bytes[i] = base_r.clamp(0.0, 255.0) as u8;
            bytes[i + 1] = base_g.clamp(0.0, 255.0) as u8;
            bytes[i + 2] = base_b.clamp(0.0, 255.0) as u8;
            bytes[i + 3] = 255;
        }
    }
    let surf = Surface::from_rgba8(w, h, bytes).unwrap();
    doc.add_background_layer(surf);
    doc
}

/// Reads an RGBA8 `Surface` directly from the native OS clipboard (macOS / Windows / Linux).
pub fn read_clipboard_image() -> Option<Surface> {
    let mut cb = arboard::Clipboard::new().ok()?;
    let img = cb.get_image().ok()?;
    let w = img.width as u32;
    let h = img.height as u32;
    if w == 0 || h == 0 {
        return None;
    }
    Surface::from_rgba8(w, h, img.bytes.into_owned()).ok()
}

/// Writes an RGBA8 `Surface` directly onto the native OS clipboard.
pub fn write_clipboard_image(surface: &Surface) -> Result<(), String> {
    let s8 = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_image(arboard::ImageData {
        width: s8.width() as usize,
        height: s8.height() as usize,
        bytes: std::borrow::Cow::Borrowed(s8.bytes()),
    })
    .map_err(|e| e.to_string())
}

/// State for the right-side Intelligent AI Assistant panel.
#[derive(Default)]
pub struct AssistantPanelState {
    pub prompt: String,
    pub last_plan: Option<EditPlan>,
}

/// Splash screen auto-dismiss state.
pub struct SplashState {
    pub shown_at: Instant,
    pub visible: bool,
    pub texture: Option<egui::TextureHandle>,
}
