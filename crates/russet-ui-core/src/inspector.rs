//! Context-sensitive **Properties** & **Info** inspector model, `EngineMode` parity,
//! and high-bit-depth / `PagedSurface` (`256×256` CoW tile) session operations.

use std::sync::Arc;

use russet_core::{
    AdjustmentSpec, ColorEncoding, EngineMode, LayerContent, PagedSurface, Pixel, PixelDepth,
    VectorFill, VectorStroke,
};
use russet_imaging::composite_document;

use crate::layer_ops::SmartStackMode;
use crate::session::RussetSession;

/// Live cursor & document telemetry rendered by the Info panel.
#[derive(Debug, Clone)]
pub struct InfoReadout {
    pub has_doc: bool,
    pub doc_name: String,
    pub width: u32,
    pub height: u32,
    pub dpi: f32,
    pub color_mode: &'static str,
    pub bit_depth: &'static str,
    pub engine_mode: &'static str,
    pub layer_count: usize,
    pub paged_layers: usize,
    pub memory_mb: f32,
    pub cursor_doc: Option<(i32, i32)>,
    pub rgba: Option<[u8; 4]>,
    pub cmyk: Option<[u8; 4]>,
    pub hsb: Option<[u16; 3]>,
    pub hex: Option<String>,
    pub selection_bounds: Option<(u32, u32)>,
    pub active_tool: &'static str,
}

/// Interactive property control displayed inside the context-sensitive Properties panel.
#[derive(Debug, Clone)]
pub enum PropertyControl {
    Slider {
        key: &'static str,
        label: &'static str,
        min: f64,
        max: f64,
        value: f64,
        unit: &'static str,
    },
    Toggle {
        key: &'static str,
        label: &'static str,
        value: bool,
    },
    Choice {
        key: &'static str,
        label: &'static str,
        options: &'static [&'static str],
        selected: usize,
    },
    Action {
        key: &'static str,
        label: &'static str,
    },
}

/// Snapshot of the Properties panel for the currently selected layer.
#[derive(Debug, Clone)]
pub struct PropertiesSnapshot {
    pub title: String,
    pub subtitle: String,
    pub controls: Vec<PropertyControl>,
}

/// Value submitted from a native UI control back into `set_active_layer_property`.
#[derive(Debug, Clone, Copy)]
pub enum PropertyValue {
    Float(f64),
    Bool(bool),
    Choice(usize),
    Trigger,
}

fn rgb_to_cmyk(r: u8, g: u8, b: u8) -> [u8; 4] {
    let rf = r as f64 / 255.0;
    let gf = g as f64 / 255.0;
    let bf = b as f64 / 255.0;
    let k = 1.0 - rf.max(gf).max(bf);
    if k >= 0.9999 {
        return [0, 0, 0, 100];
    }
    let c = ((1.0 - rf - k) / (1.0 - k) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    let m = ((1.0 - gf - k) / (1.0 - k) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    let y = ((1.0 - bf - k) / (1.0 - k) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8;
    let kp = (k * 100.0).round().clamp(0.0, 100.0) as u8;
    [c, m, y, kp]
}

fn rgb_to_hsb(r: u8, g: u8, b: u8) -> [u16; 3] {
    let rf = r as f64 / 255.0;
    let gf = g as f64 / 255.0;
    let bf = b as f64 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let h = if delta < 1e-6 {
        0.0
    } else if (max - rf).abs() < 1e-6 {
        60.0 * (((gf - bf) / delta).rem_euclid(6.0))
    } else if (max - gf).abs() < 1e-6 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    let s = if max < 1e-6 {
        0.0
    } else {
        (delta / max) * 100.0
    };
    let v = max * 100.0;
    [
        h.round().clamp(0.0, 360.0) as u16,
        s.round().clamp(0.0, 100.0) as u16,
        v.round().clamp(0.0, 100.0) as u16,
    ]
}

impl RussetSession {
    /// Sets the active `EngineMode` (`Photoshop2026Calibrated` vs `Native`) for the session
    /// and synchronizes every open document so UI & `/v1` API stay 100% aligned.
    pub fn set_engine_mode(&mut self, mode: EngineMode) {
        self.engine_mode = mode;
        for tab in &mut self.tabs {
            tab.doc.engine_mode = mode;
            tab.doc.revision += 1;
        }
        self.status_message = match mode {
            EngineMode::Photoshop2026Calibrated => {
                "Engine Mode: Photoshop 27.2 Calibrated".to_string()
            }
            EngineMode::Native => "Engine Mode: Native / Legacy".to_string(),
        };
    }

    /// Converts the active document and all of its raster / paged layers to `depth` (`U8`, `U16`, `F32`).
    pub fn convert_document_depth(&mut self, depth: PixelDepth) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let enc = match depth {
            PixelDepth::F32 => ColorEncoding::LinearRgb,
            _ => ColorEncoding::SRgb,
        };
        tab.doc.depth = depth;
        for layer in &mut tab.doc.layers {
            match &mut layer.content {
                LayerContent::Raster(arc) => {
                    if arc.depth() != depth {
                        *arc = Arc::new(arc.converted(depth, enc));
                    }
                }
                LayerContent::PagedRaster(arc) => {
                    if let Ok(dense) = arc.to_dense() {
                        let conv = dense.converted(depth, enc);
                        if let Ok(p) = PagedSurface::from_dense(&conv, Pixel::TRANSPARENT_WHITE) {
                            *arc = Arc::new(p);
                        }
                    }
                }
                _ => {}
            }
        }
        let label = match depth {
            PixelDepth::U8 => "8 Bits/Channel",
            PixelDepth::U16 => "16 Bits/Channel",
            PixelDepth::F32 => "32 Bits/Channel",
        };
        tab.commit_state(label);
        self.status_message = format!("Converted document to {label}");
        true
    }

    /// Converts the active raster layer to sparse copy-on-write `256×256` `PagedSurface` storage.
    pub fn convert_active_layer_to_paged(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let converted = if let Some(layer) = tab.doc.layer_mut(aid) {
            if let LayerContent::Raster(arc) = &layer.content {
                if let Ok(paged) = PagedSurface::from_dense(arc, Pixel::TRANSPARENT_WHITE) {
                    let tiles = paged.resident_tile_count();
                    layer.content = LayerContent::PagedRaster(Arc::new(paged));
                    Some(tiles)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(tiles) = converted {
            tab.commit_state("Convert Layer to Paged Tiles");
            self.status_message = format!("Converted layer to PagedSurface ({tiles} tiles)");
            return true;
        }
        false
    }

    /// Materializes a `PagedRaster` layer back into a dense `Surface`.
    pub fn materialize_active_layer_dense(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let ok = if let Some(layer) = tab.doc.layer_mut(aid) {
            if let LayerContent::PagedRaster(arc) = &layer.content {
                if let Ok(dense) = arc.to_dense() {
                    layer.content = LayerContent::Raster(Arc::new(dense));
                    true
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        };
        if ok {
            tab.commit_state("Materialize Dense Layer");
            self.status_message = "Materialized PagedSurface to dense buffer".to_string();
            return true;
        }
        false
    }

    /// Computes live telemetry for the Right Dock **Info** panel.
    pub fn info_readout(&self) -> InfoReadout {
        let engine_mode = match self.engine_mode {
            EngineMode::Photoshop2026Calibrated => "PS 27.2 Calibrated",
            EngineMode::Native => "Native / Legacy",
        };
        let Some(tab) = self.active_tab_ref() else {
            return InfoReadout {
                has_doc: false,
                doc_name: "No Document".into(),
                width: 0,
                height: 0,
                dpi: 72.0,
                color_mode: "RGB",
                bit_depth: "8-bit",
                engine_mode,
                layer_count: 0,
                paged_layers: 0,
                memory_mb: 0.0,
                cursor_doc: None,
                rgba: None,
                cmyk: None,
                hsb: None,
                hex: None,
                selection_bounds: None,
                active_tool: self.tool.title(),
            };
        };
        let color_mode = match tab.doc.color_mode {
            russet_core::ColorMode::Rgb => "RGB",
            russet_core::ColorMode::Cmyk => "CMYK",
            russet_core::ColorMode::Lab => "Lab",
            russet_core::ColorMode::Grayscale => "Grayscale",
            russet_core::ColorMode::Duotone => "Duotone",
            russet_core::ColorMode::Indexed => "Indexed",
            russet_core::ColorMode::Multichannel => "Multichannel",
            russet_core::ColorMode::Bitmap => "Bitmap",
        };
        let bit_depth = match tab.doc.depth {
            PixelDepth::U8 => "8-bit",
            PixelDepth::U16 => "16-bit",
            PixelDepth::F32 => "32-bit",
        };
        let mut total_bytes = 0usize;
        let mut paged_layers = 0usize;
        for l in &tab.doc.layers {
            match &l.content {
                LayerContent::Raster(s) => total_bytes += s.byte_size(),
                LayerContent::PagedRaster(p) => {
                    paged_layers += 1;
                    total_bytes += p.byte_size();
                }
                _ => {}
            }
        }
        let cursor_doc = self
            .cursor_doc
            .map(|p| (p.x.floor() as i32, p.y.floor() as i32));
        let rgba = cursor_doc.and_then(|(x, y)| {
            if x < 0 || y < 0 || x as u32 >= tab.doc.width || y as u32 >= tab.doc.height {
                return None;
            }
            if let Some(ref cached) = tab.cached_rgba8 {
                if x < cached.width() as i32 && y < cached.height() as i32 {
                    return Some(cached.get_pixel(x as u32, y as u32));
                }
            }
            let comp = composite_document(&tab.doc).ok()?;
            let s8 = if comp.depth() == PixelDepth::U8 {
                comp
            } else {
                comp.converted(PixelDepth::U8, ColorEncoding::SRgb)
            };
            Some(s8.get_pixel(x as u32, y as u32))
        });
        let cmyk = rgba.map(|c| rgb_to_cmyk(c[0], c[1], c[2]));
        let hsb = rgba.map(|c| rgb_to_hsb(c[0], c[1], c[2]));
        let hex = rgba.map(|c| format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]));
        let selection_bounds = tab.doc.selection.as_ref().and_then(|m| {
            let (mw, mh) = (m.width as usize, m.height as usize);
            let a = &m.coverage;
            let (mut x0, mut y0, mut x1, mut y1) = (mw, mh, 0usize, 0usize);
            for y in 0..mh {
                for x in 0..mw {
                    if a[y * mw + x] > 0 {
                        x0 = x0.min(x);
                        y0 = y0.min(y);
                        x1 = x1.max(x);
                        y1 = y1.max(y);
                    }
                }
            }
            if x0 <= x1 && y0 <= y1 {
                Some(((x1 - x0 + 1) as u32, (y1 - y0 + 1) as u32))
            } else {
                None
            }
        });

        InfoReadout {
            has_doc: true,
            doc_name: tab.doc.name.clone(),
            width: tab.doc.width,
            height: tab.doc.height,
            dpi: tab.doc.dpi,
            color_mode,
            bit_depth,
            engine_mode,
            layer_count: tab.doc.layers.len(),
            paged_layers,
            memory_mb: total_bytes as f32 / (1024.0 * 1024.0),
            cursor_doc,
            rgba,
            cmyk,
            hsb,
            hex,
            selection_bounds,
            active_tool: self.tool.title(),
        }
    }

    /// Builds the context-sensitive **Properties** inspector controls for the active layer.
    pub fn active_layer_properties(&self) -> PropertiesSnapshot {
        let Some(tab) = self.active_tab_ref() else {
            return PropertiesSnapshot {
                title: "Properties".into(),
                subtitle: "No active document".into(),
                controls: Vec::new(),
            };
        };
        let Some(layer) = tab.doc.active_layer_id.and_then(|id| tab.doc.layer(id)) else {
            return PropertiesSnapshot {
                title: "Document Properties".into(),
                subtitle: format!("{} × {} px", tab.doc.width, tab.doc.height),
                controls: Vec::new(),
            };
        };

        let mut controls = Vec::new();
        let subtitle = match &layer.content {
            LayerContent::Adjustment(spec) => match spec {
                AdjustmentSpec::BrightnessContrast {
                    brightness,
                    contrast,
                    legacy,
                } => {
                    controls.push(PropertyControl::Slider {
                        key: "adj.brightness",
                        label: "Brightness",
                        min: -150.0,
                        max: 150.0,
                        value: *brightness as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.contrast",
                        label: "Contrast",
                        min: -50.0,
                        max: 100.0,
                        value: *contrast as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Toggle {
                        key: "adj.legacy",
                        label: "Use Legacy",
                        value: *legacy,
                    });
                    "Brightness/Contrast Adjustment"
                }
                AdjustmentSpec::Exposure {
                    exposure,
                    offset,
                    gamma,
                } => {
                    controls.push(PropertyControl::Slider {
                        key: "adj.exposure",
                        label: "Exposure",
                        min: -5.0,
                        max: 5.0,
                        value: *exposure as f64,
                        unit: "EV",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.offset",
                        label: "Offset",
                        min: -0.5,
                        max: 0.5,
                        value: *offset as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.gamma",
                        label: "Gamma",
                        min: 0.1,
                        max: 5.0,
                        value: *gamma as f64,
                        unit: "",
                    });
                    "Exposure Adjustment"
                }
                AdjustmentSpec::Vibrance {
                    vibrance,
                    saturation,
                } => {
                    controls.push(PropertyControl::Slider {
                        key: "adj.vibrance",
                        label: "Vibrance",
                        min: -100.0,
                        max: 100.0,
                        value: *vibrance as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.saturation",
                        label: "Saturation",
                        min: -100.0,
                        max: 100.0,
                        value: *saturation as f64,
                        unit: "",
                    });
                    "Vibrance Adjustment"
                }
                AdjustmentSpec::HueSaturation {
                    hue,
                    saturation,
                    lightness,
                    colorize,
                } => {
                    controls.push(PropertyControl::Slider {
                        key: "adj.hue",
                        label: "Hue",
                        min: -180.0,
                        max: 180.0,
                        value: *hue as f64,
                        unit: "°",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.saturation",
                        label: "Saturation",
                        min: -100.0,
                        max: 100.0,
                        value: *saturation as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.lightness",
                        label: "Lightness",
                        min: -100.0,
                        max: 100.0,
                        value: *lightness as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Toggle {
                        key: "adj.colorize",
                        label: "Colorize",
                        value: *colorize,
                    });
                    "Hue/Saturation Adjustment"
                }
                AdjustmentSpec::Levels {
                    in_black,
                    in_white,
                    gamma,
                    out_black,
                    out_white,
                } => {
                    controls.push(PropertyControl::Slider {
                        key: "adj.in_black",
                        label: "Input Black",
                        min: 0.0,
                        max: 253.0,
                        value: (*in_black * 255.0) as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.gamma",
                        label: "Midtones",
                        min: 0.1,
                        max: 9.99,
                        value: *gamma as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.in_white",
                        label: "Input White",
                        min: 2.0,
                        max: 255.0,
                        value: (*in_white * 255.0) as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.out_black",
                        label: "Output Black",
                        min: 0.0,
                        max: 255.0,
                        value: (*out_black * 255.0) as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.out_white",
                        label: "Output White",
                        min: 0.0,
                        max: 255.0,
                        value: (*out_white * 255.0) as f64,
                        unit: "",
                    });
                    "Levels Adjustment"
                }
                AdjustmentSpec::ColorBalance {
                    midtones,
                    preserve_luminosity,
                    ..
                } => {
                    controls.push(PropertyControl::Slider {
                        key: "adj.cb_cr",
                        label: "Cyan / Red",
                        min: -100.0,
                        max: 100.0,
                        value: midtones[0] as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.cb_mg",
                        label: "Magenta / Green",
                        min: -100.0,
                        max: 100.0,
                        value: midtones[1] as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.cb_yb",
                        label: "Yellow / Blue",
                        min: -100.0,
                        max: 100.0,
                        value: midtones[2] as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Toggle {
                        key: "adj.preserve_luma",
                        label: "Preserve Luminosity",
                        value: *preserve_luminosity,
                    });
                    "Color Balance Adjustment"
                }
                AdjustmentSpec::BlackWhite {
                    red,
                    yellow,
                    green,
                    cyan,
                    blue,
                    magenta,
                } => {
                    controls.push(PropertyControl::Slider {
                        key: "adj.bw_r",
                        label: "Reds",
                        min: -200.0,
                        max: 300.0,
                        value: *red as f64,
                        unit: "%",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.bw_y",
                        label: "Yellows",
                        min: -200.0,
                        max: 300.0,
                        value: *yellow as f64,
                        unit: "%",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.bw_g",
                        label: "Greens",
                        min: -200.0,
                        max: 300.0,
                        value: *green as f64,
                        unit: "%",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.bw_c",
                        label: "Cyans",
                        min: -200.0,
                        max: 300.0,
                        value: *cyan as f64,
                        unit: "%",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.bw_b",
                        label: "Blues",
                        min: -200.0,
                        max: 300.0,
                        value: *blue as f64,
                        unit: "%",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "adj.bw_m",
                        label: "Magentas",
                        min: -200.0,
                        max: 300.0,
                        value: *magenta as f64,
                        unit: "%",
                    });
                    "Black & White Adjustment"
                }
                AdjustmentSpec::PhotoFilter {
                    density,
                    preserve_luminosity,
                    ..
                } => {
                    controls.push(PropertyControl::Slider {
                        key: "adj.density",
                        label: "Density",
                        min: 1.0,
                        max: 100.0,
                        value: *density as f64,
                        unit: "%",
                    });
                    controls.push(PropertyControl::Toggle {
                        key: "adj.preserve_luma",
                        label: "Preserve Luminosity",
                        value: *preserve_luminosity,
                    });
                    "Photo Filter Adjustment"
                }
                AdjustmentSpec::Posterize { levels } => {
                    controls.push(PropertyControl::Slider {
                        key: "adj.posterize",
                        label: "Levels",
                        min: 2.0,
                        max: 255.0,
                        value: *levels as f64,
                        unit: "",
                    });
                    "Posterize Adjustment"
                }
                AdjustmentSpec::Threshold { level } => {
                    controls.push(PropertyControl::Slider {
                        key: "adj.threshold",
                        label: "Threshold Level",
                        min: 1.0,
                        max: 255.0,
                        value: *level as f64,
                        unit: "",
                    });
                    "Threshold Adjustment"
                }
                AdjustmentSpec::GradientMap { reverse, .. } => {
                    controls.push(PropertyControl::Toggle {
                        key: "adj.reverse",
                        label: "Reverse Gradient",
                        value: *reverse,
                    });
                    "Gradient Map Adjustment"
                }
                _ => "Non-Destructive Adjustment Layer",
            },
            LayerContent::SolidFill(px) => {
                controls.push(PropertyControl::Slider {
                    key: "fill.r",
                    label: "Red",
                    min: 0.0,
                    max: 255.0,
                    value: (px.r * 255.0) as f64,
                    unit: "",
                });
                controls.push(PropertyControl::Slider {
                    key: "fill.g",
                    label: "Green",
                    min: 0.0,
                    max: 255.0,
                    value: (px.g * 255.0) as f64,
                    unit: "",
                });
                controls.push(PropertyControl::Slider {
                    key: "fill.b",
                    label: "Blue",
                    min: 0.0,
                    max: 255.0,
                    value: (px.b * 255.0) as f64,
                    unit: "",
                });
                "Solid Color Fill Layer"
            }
            LayerContent::GradientFill(spec) => {
                controls.push(PropertyControl::Slider {
                    key: "grad.angle",
                    label: "Angle",
                    min: -180.0,
                    max: 180.0,
                    value: spec.angle_degrees as f64,
                    unit: "°",
                });
                controls.push(PropertyControl::Slider {
                    key: "grad.scale",
                    label: "Scale",
                    min: 10.0,
                    max: 250.0,
                    value: spec.scale_percent as f64,
                    unit: "%",
                });
                controls.push(PropertyControl::Toggle {
                    key: "grad.reverse",
                    label: "Reverse",
                    value: spec.reverse,
                });
                "Gradient Fill Layer"
            }
            LayerContent::Text(td) => {
                controls.push(PropertyControl::Slider {
                    key: "text.size",
                    label: "Font Size",
                    min: 8.0,
                    max: 240.0,
                    value: td.font_size_pt as f64,
                    unit: "pt",
                });
                controls.push(PropertyControl::Slider {
                    key: "text.tracking",
                    label: "Tracking",
                    min: -100.0,
                    max: 200.0,
                    value: td.tracking as f64,
                    unit: "",
                });
                controls.push(PropertyControl::Toggle {
                    key: "text.bold",
                    label: "Bold",
                    value: td.bold,
                });
                controls.push(PropertyControl::Toggle {
                    key: "text.italic",
                    label: "Italic",
                    value: td.italic,
                });
                "Live Editable Type Layer"
            }
            LayerContent::VectorShape(vs) => {
                if let VectorFill::Solid(px) = vs.fill {
                    controls.push(PropertyControl::Slider {
                        key: "shape.r",
                        label: "Fill Red",
                        min: 0.0,
                        max: 255.0,
                        value: (px.r * 255.0) as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "shape.g",
                        label: "Fill Green",
                        min: 0.0,
                        max: 255.0,
                        value: (px.g * 255.0) as f64,
                        unit: "",
                    });
                    controls.push(PropertyControl::Slider {
                        key: "shape.b",
                        label: "Fill Blue",
                        min: 0.0,
                        max: 255.0,
                        value: (px.b * 255.0) as f64,
                        unit: "",
                    });
                }
                controls.push(PropertyControl::Slider {
                    key: "shape.stroke_w",
                    label: "Stroke Width",
                    min: 0.0,
                    max: 40.0,
                    value: vs.stroke.as_ref().map(|s| s.width as f64).unwrap_or(0.0),
                    unit: "px",
                });
                controls.push(PropertyControl::Toggle {
                    key: "shape.aa",
                    label: "Anti-Alias",
                    value: vs.anti_alias,
                });
                "Live Vector Shape Layer"
            }
            LayerContent::SmartObject(so) => {
                controls.push(PropertyControl::Toggle {
                    key: "so.filters",
                    label: "Smart Filters Enabled",
                    value: so.smart_filters_enabled,
                });
                controls.push(PropertyControl::Choice {
                    key: "so.stack",
                    label: "Apply Stack Mode",
                    options: &[
                        "Mean", "Median", "Minimum", "Maximum", "Range", "Sum", "StdDev",
                        "Variance",
                    ],
                    selected: 0,
                });
                controls.push(PropertyControl::Action {
                    key: "so.edit",
                    label: "Edit Contents in Tab",
                });
                controls.push(PropertyControl::Action {
                    key: "so.reset",
                    label: "Reset Transform",
                });
                "Smart Object Layer"
            }
            LayerContent::Raster(_) => {
                controls.push(PropertyControl::Action {
                    key: "quick.remove_background",
                    label: "Remove Background",
                });
                controls.push(PropertyControl::Action {
                    key: "quick.select_subject",
                    label: "Select Subject",
                });
                controls.push(PropertyControl::Action {
                    key: "storage.to_paged",
                    label: "Convert to Paged Tiles (256×256 CoW)",
                });
                "Dense Pixel Layer"
            }
            LayerContent::PagedRaster(_) => {
                controls.push(PropertyControl::Action {
                    key: "quick.remove_background",
                    label: "Remove Background",
                });
                controls.push(PropertyControl::Action {
                    key: "quick.select_subject",
                    label: "Select Subject",
                });
                controls.push(PropertyControl::Action {
                    key: "storage.to_dense",
                    label: "Materialize Dense Buffer",
                });
                "Sparse Paged Tile Layer (256×256)"
            }
            LayerContent::Group { .. } => "Layer Group",
        };

        // Always append Layer Mask properties when the layer has a mask!
        if layer.mask.is_some() {
            controls.push(PropertyControl::Slider {
                key: "mask.density",
                label: "Mask Density",
                min: 0.0,
                max: 100.0,
                value: (layer.mask_properties.density * 100.0) as f64,
                unit: "%",
            });
            controls.push(PropertyControl::Slider {
                key: "mask.feather",
                label: "Mask Feather",
                min: 0.0,
                max: 100.0,
                value: layer.mask_properties.feather as f64,
                unit: "px",
            });
            controls.push(PropertyControl::Toggle {
                key: "mask.enabled",
                label: "Mask Enabled",
                value: layer.mask_properties.enabled,
            });
            controls.push(PropertyControl::Toggle {
                key: "mask.inverted",
                label: "Invert Mask",
                value: layer.mask_properties.inverted,
            });
        }

        // Document Engine Mode & Bit Depth quick controls
        controls.push(PropertyControl::Choice {
            key: "doc.depth",
            label: "Bit Depth",
            options: &["8-bit", "16-bit", "32-bit"],
            selected: match tab.doc.depth {
                PixelDepth::U8 => 0,
                PixelDepth::U16 => 1,
                PixelDepth::F32 => 2,
            },
        });
        controls.push(PropertyControl::Choice {
            key: "doc.engine",
            label: "Engine Mode",
            options: &["PS 27.2 Calibrated", "Native / Legacy"],
            selected: match self.engine_mode {
                EngineMode::Photoshop2026Calibrated => 0,
                EngineMode::Native => 1,
            },
        });

        PropertiesSnapshot {
            title: layer.name.clone(),
            subtitle: subtitle.to_string(),
            controls,
        }
    }

    /// Applies a live edit from the Properties panel to the active layer or document.
    pub fn set_active_layer_property(&mut self, key: &str, value: PropertyValue) -> bool {
        match key {
            "so.edit" => return self.edit_smart_object_contents().is_some(),
            "so.reset" => return self.reset_smart_object_transform(),
            "so.stack" => {
                if let PropertyValue::Choice(idx) = value {
                    let mode = match idx {
                        1 => SmartStackMode::Median,
                        2 => SmartStackMode::Minimum,
                        3 => SmartStackMode::Maximum,
                        4 => SmartStackMode::Range,
                        5 => SmartStackMode::Summation,
                        6 => SmartStackMode::StandardDeviation,
                        7 => SmartStackMode::Variance,
                        _ => SmartStackMode::Mean,
                    };
                    return self.apply_smart_object_stack_mode(mode);
                }
                return false;
            }
            "quick.remove_background" => {
                self.execute_command("ps.layer.remove_background");
                return true;
            }
            "quick.select_subject" => {
                self.execute_command("ps.select.subject");
                return true;
            }
            "storage.to_paged" => return self.convert_active_layer_to_paged(),
            "storage.to_dense" => return self.materialize_active_layer_dense(),
            "doc.depth" => {
                if let PropertyValue::Choice(idx) = value {
                    let depth = match idx {
                        1 => PixelDepth::U16,
                        2 => PixelDepth::F32,
                        _ => PixelDepth::U8,
                    };
                    return self.convert_document_depth(depth);
                }
                return false;
            }
            "doc.engine" => {
                if let PropertyValue::Choice(idx) = value {
                    let mode = if idx == 1 {
                        EngineMode::Native
                    } else {
                        EngineMode::Photoshop2026Calibrated
                    };
                    self.set_engine_mode(mode);
                    return true;
                }
                return false;
            }
            _ => {}
        }

        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let Some(layer) = tab.doc.layer_mut(aid) else {
            return false;
        };

        let mut changed = false;
        // Mask properties
        if key.starts_with("mask.") {
            match (key, value) {
                ("mask.density", PropertyValue::Float(v)) => {
                    layer.mask_properties.density = (v / 100.0).clamp(0.0, 1.0) as f32;
                    changed = true;
                }
                ("mask.feather", PropertyValue::Float(v)) => {
                    layer.mask_properties.feather = v.clamp(0.0, 250.0) as f32;
                    changed = true;
                }
                ("mask.enabled", PropertyValue::Bool(b)) => {
                    layer.mask_properties.enabled = b;
                    changed = true;
                }
                ("mask.inverted", PropertyValue::Bool(b)) => {
                    layer.mask_properties.inverted = b;
                    changed = true;
                }
                _ => {}
            }
        } else {
            match &mut layer.content {
                LayerContent::Adjustment(spec) => match (spec, key, value) {
                    (
                        AdjustmentSpec::BrightnessContrast { brightness, .. },
                        "adj.brightness",
                        PropertyValue::Float(v),
                    ) => {
                        *brightness = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::BrightnessContrast { contrast, .. },
                        "adj.contrast",
                        PropertyValue::Float(v),
                    ) => {
                        *contrast = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::BrightnessContrast { legacy, .. },
                        "adj.legacy",
                        PropertyValue::Bool(b),
                    ) => {
                        *legacy = b;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::Exposure { exposure, .. },
                        "adj.exposure",
                        PropertyValue::Float(v),
                    ) => {
                        *exposure = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::Exposure { offset, .. },
                        "adj.offset",
                        PropertyValue::Float(v),
                    ) => {
                        *offset = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::Exposure { gamma, .. },
                        "adj.gamma",
                        PropertyValue::Float(v),
                    ) => {
                        *gamma = v.clamp(0.1, 5.0) as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::Vibrance { vibrance, .. },
                        "adj.vibrance",
                        PropertyValue::Float(v),
                    ) => {
                        *vibrance = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::Vibrance { saturation, .. },
                        "adj.saturation",
                        PropertyValue::Float(v),
                    ) => {
                        *saturation = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::HueSaturation { hue, .. },
                        "adj.hue",
                        PropertyValue::Float(v),
                    ) => {
                        *hue = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::HueSaturation { saturation, .. },
                        "adj.saturation",
                        PropertyValue::Float(v),
                    ) => {
                        *saturation = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::HueSaturation { lightness, .. },
                        "adj.lightness",
                        PropertyValue::Float(v),
                    ) => {
                        *lightness = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::HueSaturation { colorize, .. },
                        "adj.colorize",
                        PropertyValue::Bool(b),
                    ) => {
                        *colorize = b;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::Levels { in_black, .. },
                        "adj.in_black",
                        PropertyValue::Float(v),
                    ) => {
                        *in_black = (v / 255.0).clamp(0.0, 0.99) as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::Levels { in_white, .. },
                        "adj.in_white",
                        PropertyValue::Float(v),
                    ) => {
                        *in_white = (v / 255.0).clamp(0.01, 1.0) as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::Levels { gamma, .. },
                        "adj.gamma",
                        PropertyValue::Float(v),
                    ) => {
                        *gamma = v.clamp(0.1, 9.99) as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::Levels { out_black, .. },
                        "adj.out_black",
                        PropertyValue::Float(v),
                    ) => {
                        *out_black = (v / 255.0).clamp(0.0, 1.0) as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::Levels { out_white, .. },
                        "adj.out_white",
                        PropertyValue::Float(v),
                    ) => {
                        *out_white = (v / 255.0).clamp(0.0, 1.0) as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::ColorBalance { midtones, .. },
                        "adj.cb_cr",
                        PropertyValue::Float(v),
                    ) => {
                        midtones[0] = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::ColorBalance { midtones, .. },
                        "adj.cb_mg",
                        PropertyValue::Float(v),
                    ) => {
                        midtones[1] = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::ColorBalance { midtones, .. },
                        "adj.cb_yb",
                        PropertyValue::Float(v),
                    ) => {
                        midtones[2] = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::ColorBalance {
                            preserve_luminosity,
                            ..
                        },
                        "adj.preserve_luma",
                        PropertyValue::Bool(b),
                    ) => {
                        *preserve_luminosity = b;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::BlackWhite { red, .. },
                        "adj.bw_r",
                        PropertyValue::Float(v),
                    ) => {
                        *red = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::BlackWhite { yellow, .. },
                        "adj.bw_y",
                        PropertyValue::Float(v),
                    ) => {
                        *yellow = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::BlackWhite { green, .. },
                        "adj.bw_g",
                        PropertyValue::Float(v),
                    ) => {
                        *green = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::BlackWhite { cyan, .. },
                        "adj.bw_c",
                        PropertyValue::Float(v),
                    ) => {
                        *cyan = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::BlackWhite { blue, .. },
                        "adj.bw_b",
                        PropertyValue::Float(v),
                    ) => {
                        *blue = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::BlackWhite { magenta, .. },
                        "adj.bw_m",
                        PropertyValue::Float(v),
                    ) => {
                        *magenta = v as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::PhotoFilter { density, .. },
                        "adj.density",
                        PropertyValue::Float(v),
                    ) => {
                        *density = v.clamp(1.0, 100.0) as f32;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::PhotoFilter {
                            preserve_luminosity,
                            ..
                        },
                        "adj.preserve_luma",
                        PropertyValue::Bool(b),
                    ) => {
                        *preserve_luminosity = b;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::Posterize { levels },
                        "adj.posterize",
                        PropertyValue::Float(v),
                    ) => {
                        *levels = v.round().clamp(2.0, 255.0) as u16;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::Threshold { level },
                        "adj.threshold",
                        PropertyValue::Float(v),
                    ) => {
                        *level = v.round().clamp(1.0, 255.0) as u8;
                        changed = true;
                    }
                    (
                        AdjustmentSpec::GradientMap { reverse, .. },
                        "adj.reverse",
                        PropertyValue::Bool(b),
                    ) => {
                        *reverse = b;
                        changed = true;
                    }
                    _ => {}
                },
                LayerContent::SolidFill(px) => match (key, value) {
                    ("fill.r", PropertyValue::Float(v)) => {
                        px.r = (v / 255.0).clamp(0.0, 1.0) as f32;
                        changed = true;
                    }
                    ("fill.g", PropertyValue::Float(v)) => {
                        px.g = (v / 255.0).clamp(0.0, 1.0) as f32;
                        changed = true;
                    }
                    ("fill.b", PropertyValue::Float(v)) => {
                        px.b = (v / 255.0).clamp(0.0, 1.0) as f32;
                        changed = true;
                    }
                    _ => {}
                },
                LayerContent::GradientFill(spec) => match (key, value) {
                    ("grad.angle", PropertyValue::Float(v)) => {
                        spec.angle_degrees = v as f32;
                        changed = true;
                    }
                    ("grad.scale", PropertyValue::Float(v)) => {
                        spec.scale_percent = v.clamp(10.0, 250.0) as f32;
                        changed = true;
                    }
                    ("grad.reverse", PropertyValue::Bool(b)) => {
                        spec.reverse = b;
                        changed = true;
                    }
                    _ => {}
                },
                LayerContent::Text(td) => match (key, value) {
                    ("text.size", PropertyValue::Float(v)) => {
                        td.font_size_pt = v.clamp(6.0, 400.0) as f32;
                        changed = true;
                    }
                    ("text.tracking", PropertyValue::Float(v)) => {
                        td.tracking = v.clamp(-200.0, 400.0) as f32;
                        changed = true;
                    }
                    ("text.bold", PropertyValue::Bool(b)) => {
                        td.bold = b;
                        changed = true;
                    }
                    ("text.italic", PropertyValue::Bool(b)) => {
                        td.italic = b;
                        changed = true;
                    }
                    _ => {}
                },
                LayerContent::VectorShape(vs) => match (key, value) {
                    ("shape.r", PropertyValue::Float(v)) => {
                        if let VectorFill::Solid(ref mut px) = vs.fill {
                            px.r = (v / 255.0).clamp(0.0, 1.0) as f32;
                            changed = true;
                        }
                    }
                    ("shape.g", PropertyValue::Float(v)) => {
                        if let VectorFill::Solid(ref mut px) = vs.fill {
                            px.g = (v / 255.0).clamp(0.0, 1.0) as f32;
                            changed = true;
                        }
                    }
                    ("shape.b", PropertyValue::Float(v)) => {
                        if let VectorFill::Solid(ref mut px) = vs.fill {
                            px.b = (v / 255.0).clamp(0.0, 1.0) as f32;
                            changed = true;
                        }
                    }
                    ("shape.stroke_w", PropertyValue::Float(v)) => {
                        let w = v.clamp(0.0, 100.0) as f32;
                        if w <= 0.05 {
                            vs.stroke = None;
                        } else if let Some(st) = vs.stroke.as_mut() {
                            st.width = w;
                        } else {
                            vs.stroke = Some(VectorStroke {
                                width: w,
                                ..Default::default()
                            });
                        }
                        changed = true;
                    }
                    ("shape.aa", PropertyValue::Bool(b)) => {
                        vs.anti_alias = b;
                        changed = true;
                    }
                    _ => {}
                },
                LayerContent::SmartObject(so) => {
                    if let ("so.filters", PropertyValue::Bool(b)) = (key, value) {
                        so.smart_filters_enabled = b;
                        changed = true;
                    }
                }
                _ => {}
            }
        }

        if changed {
            tab.doc.revision += 1;
            tab.dirty = true;
        }
        changed
    }
}
