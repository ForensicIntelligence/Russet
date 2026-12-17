//! Native `.photato` / `.russet` Lossless Document Archive Codec.
//!
//! Stores the complete `Document` graph inside a portable, Deflate-compressed ZIP container:
//! - `manifest.json` — versioned schema (`russet-photato-v1`) holding document metadata,
//!   layer tree, masks, Blend If, Knockout, channel restrictions, locks, artboards, guides,
//!   adjustments, vector shapes, text, and Smart Object references.
//! - `layers/layer_<id>.bin` — raw lossless `U8`/`U16`/`F32` pixel storage (+ optional native CMYK/Lab/Gray planes).
//! - `layers/mask_<id>.bin` — lossless raster mask pixels.
//! - `layers/vmask_<id>.bin` — lossless `f32` vector mask coverage.
//! - `selection.bin` — lossless active `SelectionMask` bytes.
//! - `channels/alpha_<idx>.bin` — extra Alpha & Spot channel surfaces.
//! - `profile.icc` — raw embedded ICC v2/v4 color profile bytes.
//! - `preview.png` — flattened composite preview for OS QuickLook / file browsers.

use std::io::{Cursor, Read, Write};
use std::sync::Arc;

use russet_core::{
    AdjustmentSpec, AlphaChannel, Artboard, BlendIfBand, BlendIfChannel, BlendIfRange,
    BlendIfSettings, BlendMode, ChannelRestrictions, ColorEncoding, ColorMode, Document,
    EngineMode, Guide, Layer, LayerBlendingOptions, LayerContent, LayerId, LayerKnockout,
    LayerLocks, MaskProperties, NativeChannelPlanes, Pixel, PixelDepth, PixelStorage,
    SelectionMask, Surface,
};
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{IoError, IoResult};
use crate::raster::{encode_png, RasterEncodeOptions};

pub const PHOTATO_ARCHIVE_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct ArchiveManifest {
    format: String,
    version: u32,
    name: String,
    width: u32,
    height: u32,
    dpi: f32,
    color_mode: String,
    depth: String,
    color_encoding: String,
    engine_mode: String,
    revision: u64,
    active_layer_id: Option<u64>,
    has_icc_profile: bool,
    has_selection: bool,
    guides: Vec<GuideDto>,
    artboards: Vec<ArtboardDto>,
    layers: Vec<LayerDto>,
    alpha_channels: Vec<AlphaChannelDto>,
}

#[derive(Serialize, Deserialize)]
enum GuideDto {
    Horizontal(f32),
    Vertical(f32),
}

#[derive(Serialize, Deserialize)]
struct ArtboardDto {
    id: u64,
    name: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    background: [f32; 4],
}

#[derive(Serialize, Deserialize)]
struct SurfaceMetaDto {
    width: u32,
    height: u32,
    depth: String,
    color_mode: String,
    color_encoding: String,
    has_native_planes: bool,
    native_channels: usize,
    blob_path: String,
}

#[derive(Serialize, Deserialize)]
enum LayerContentDto {
    Raster(SurfaceMetaDto),
    SolidFill([f32; 4]),
    Adjustment(AdjustmentDto),
    Group {
        pass_through: bool,
    },
    VectorShape {
        fill: [f32; 4],
        stroke: Option<([f32; 4], f32)>,
        bounds: [f32; 4],
    },
    Text {
        text: String,
        font_family: String,
        font_size_pt: f32,
        color: [f32; 4],
    },
    SmartObject {
        source_name: String,
        raster_cache: Option<SurfaceMetaDto>,
    },
}

#[derive(Serialize, Deserialize)]
enum AdjustmentDto {
    Invert,
    BlackWhite {
        red: f32,
        yellow: f32,
        green: f32,
        cyan: f32,
        blue: f32,
        magenta: f32,
    },
    BrightnessContrast {
        brightness: f32,
        contrast: f32,
        legacy: bool,
    },
    Exposure {
        exposure: f32,
        offset: f32,
        gamma: f32,
    },
    Vibrance {
        vibrance: f32,
        saturation: f32,
    },
    PhotoFilter {
        rgb: [f32; 3],
        density: f32,
        preserve_luminosity: bool,
    },
    Posterize {
        levels: u16,
    },
    Threshold {
        level: u8,
    },
    Levels {
        in_black: f32,
        in_white: f32,
        gamma: f32,
        out_black: f32,
        out_white: f32,
    },
    Curves {
        points: Vec<(f32, f32)>,
    },
    HueSaturation {
        hue: f32,
        saturation: f32,
        lightness: f32,
        colorize: bool,
    },
    ColorBalance {
        shadows: [f32; 3],
        midtones: [f32; 3],
        highlights: [f32; 3],
        preserve_luminosity: bool,
    },
    ChannelMixer {
        red: [f32; 4],
        green: [f32; 4],
        blue: [f32; 4],
        monochrome: bool,
    },
    GradientMap {
        stops: Vec<(f32, [u8; 3])>,
        reverse: bool,
    },
    ModernColorVibrance {
        temperature: f32,
        tint: f32,
        vibrance: f32,
        saturation: f32,
    },
    ModernLight {
        exposure: f32,
        contrast: f32,
        highlights: f32,
        shadows: f32,
        whites: f32,
        blacks: f32,
    },
    ModernClarityDehaze {
        clarity: f32,
        dehaze: f32,
    },
    ModernGrain {
        amount: f32,
        size: f32,
        roughness: f32,
        seed: u32,
    },
}

#[derive(Serialize, Deserialize)]
struct BlendIfBandDto {
    this_layer: [u8; 4],
    underlying_layer: [u8; 4],
}

#[derive(Serialize, Deserialize)]
struct LayerDto {
    id: u64,
    parent_id: Option<u64>,
    name: String,
    visible: bool,
    opacity: f32,
    blend_mode_key: String,
    is_background: bool,
    clipped: bool,
    offset_x: i32,
    offset_y: i32,
    locks: [bool; 4],
    content: LayerContentDto,
    mask: Option<SurfaceMetaDto>,
    mask_enabled: bool,
    mask_inverted: bool,
    mask_density: f32,
    mask_feather: f32,
    vector_mask_path: Option<String>,
    fill_opacity: f32,
    knockout: Option<String>,
    restricted_channels: [bool; 3],
    blend_if: Option<[BlendIfBandDto; 4]>,
}

#[derive(Serialize, Deserialize)]
struct AlphaChannelDto {
    name: String,
    is_spot: bool,
    color: [f32; 4],
    opacity: f32,
    surface: SurfaceMetaDto,
}

fn depth_str(d: PixelDepth) -> &'static str {
    match d {
        PixelDepth::U8 => "u8",
        PixelDepth::U16 => "u16",
        PixelDepth::F32 => "f32",
    }
}

fn parse_depth(s: &str) -> IoResult<PixelDepth> {
    match s {
        "u8" => Ok(PixelDepth::U8),
        "u16" => Ok(PixelDepth::U16),
        "f32" => Ok(PixelDepth::F32),
        other => Err(IoError::InvalidFormat(format!("unknown depth '{other}'"))),
    }
}

fn mode_str(m: ColorMode) -> &'static str {
    match m {
        ColorMode::Rgb => "rgb",
        ColorMode::Grayscale => "gray",
        ColorMode::Cmyk => "cmyk",
        ColorMode::Lab => "lab",
        ColorMode::Multichannel => "multichannel",
        ColorMode::Duotone => "duotone",
        ColorMode::Indexed => "indexed",
        ColorMode::Bitmap => "bitmap",
    }
}

fn parse_mode(s: &str) -> IoResult<ColorMode> {
    match s {
        "rgb" => Ok(ColorMode::Rgb),
        "gray" => Ok(ColorMode::Grayscale),
        "cmyk" => Ok(ColorMode::Cmyk),
        "lab" => Ok(ColorMode::Lab),
        "multichannel" => Ok(ColorMode::Multichannel),
        "duotone" => Ok(ColorMode::Duotone),
        "indexed" => Ok(ColorMode::Indexed),
        "bitmap" => Ok(ColorMode::Bitmap),
        other => Err(IoError::InvalidFormat(format!(
            "unknown color mode '{other}'"
        ))),
    }
}

fn enc_str(e: ColorEncoding) -> &'static str {
    match e {
        ColorEncoding::SRgb => "srgb",
        ColorEncoding::LinearRgb => "linear",
    }
}

fn parse_enc(s: &str) -> IoResult<ColorEncoding> {
    match s {
        "srgb" => Ok(ColorEncoding::SRgb),
        "linear" => Ok(ColorEncoding::LinearRgb),
        other => Err(IoError::InvalidFormat(format!(
            "unknown color encoding '{other}'"
        ))),
    }
}

fn serialize_surface_blob(s: &Surface) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.byte_size());
    match s.storage() {
        PixelStorage::Rgba8(v) => out.extend_from_slice(v),
        PixelStorage::Rgba16(v) => {
            for &x in v {
                out.extend_from_slice(&x.to_le_bytes());
            }
        }
        PixelStorage::Rgba32F(v) => {
            for &x in v {
                out.extend_from_slice(&x.to_le_bytes());
            }
        }
    }
    if let Some(planes) = s.native_planes() {
        for &x in &planes.data {
            out.extend_from_slice(&x.to_le_bytes());
        }
    }
    out
}

fn deserialize_surface_blob(meta: &SurfaceMetaDto, bytes: &[u8]) -> IoResult<Surface> {
    let depth = parse_depth(&meta.depth)?;
    let mode = parse_mode(&meta.color_mode)?;
    let enc = parse_enc(&meta.color_encoding)?;
    let n = (meta.width as usize) * (meta.height as usize);
    let primary_bytes = n
        * 4
        * match depth {
            PixelDepth::U8 => 1,
            PixelDepth::U16 => 2,
            PixelDepth::F32 => 4,
        };
    if bytes.len() < primary_bytes {
        return Err(IoError::CorruptData(format!(
            "surface blob {} truncated",
            meta.blob_path
        )));
    }
    let primary = &bytes[..primary_bytes];
    let mut surf = match depth {
        PixelDepth::U8 => Surface::from_rgba8(meta.width, meta.height, primary.to_vec())
            .map_err(|e| IoError::InvalidFormat(e.into()))?,
        PixelDepth::U16 => {
            let v: Vec<u16> = primary
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            Surface::from_rgba16(meta.width, meta.height, v)
                .map_err(|e| IoError::InvalidFormat(e.into()))?
        }
        PixelDepth::F32 => {
            let v: Vec<f32> = primary
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            Surface::from_rgba32f(meta.width, meta.height, v, enc)
                .map_err(|e| IoError::InvalidFormat(e.into()))?
        }
    };
    if meta.has_native_planes && meta.native_channels > 0 {
        let rest = &bytes[primary_bytes..];
        let expected_floats = n * meta.native_channels;
        if rest.len() < expected_floats * 4 {
            return Err(IoError::CorruptData(
                "native color plane blob truncated".into(),
            ));
        }
        let data: Vec<f32> = rest[..expected_floats * 4]
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        surf.set_native_planes(NativeChannelPlanes {
            mode,
            channels: meta.native_channels,
            data,
        })
        .map_err(|e| IoError::InvalidFormat(e.into()))?;
    }
    Ok(surf)
}

fn write_surface_entry(
    zip: &mut ZipWriter<Cursor<Vec<u8>>>,
    opts: SimpleFileOptions,
    path: String,
    s: &Surface,
) -> IoResult<SurfaceMetaDto> {
    let blob = serialize_surface_blob(s);
    zip.start_file(&path, opts)
        .map_err(|e| IoError::Serialization(format!("zip write error: {e}")))?;
    zip.write_all(&blob)?;
    Ok(SurfaceMetaDto {
        width: s.width(),
        height: s.height(),
        depth: depth_str(s.depth()).to_string(),
        color_mode: mode_str(s.color_mode()).to_string(),
        color_encoding: enc_str(s.color_encoding()).to_string(),
        has_native_planes: s.native_planes().is_some(),
        native_channels: s.native_planes().map_or(0, |p| p.channels),
        blob_path: path,
    })
}

/// Encodes a complete `Document` into lossless `.photato` / `.russet` archive bytes.
pub fn encode_photato(doc: &Document) -> IoResult<Vec<u8>> {
    let cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(cursor);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let mut layer_dtos = Vec::with_capacity(doc.layers.len());
    for layer in &doc.layers {
        let id = layer.id.0;
        let content_dto = match &layer.content {
            LayerContent::Raster(s) => {
                let meta =
                    write_surface_entry(&mut zip, opts, format!("layers/layer_{id}.bin"), s)?;
                LayerContentDto::Raster(meta)
            }
            LayerContent::PagedRaster(p) => {
                let dense = p.to_dense().map_err(|e| IoError::InvalidFormat(e.into()))?;
                let meta =
                    write_surface_entry(&mut zip, opts, format!("layers/layer_{id}.bin"), &dense)?;
                LayerContentDto::Raster(meta)
            }
            LayerContent::SolidFill(px) => LayerContentDto::SolidFill([px.r, px.g, px.b, px.a]),
            LayerContent::Adjustment(spec) => LayerContentDto::Adjustment(match spec {
                AdjustmentSpec::Invert => AdjustmentDto::Invert,
                AdjustmentSpec::BlackWhite {
                    red,
                    yellow,
                    green,
                    cyan,
                    blue,
                    magenta,
                } => AdjustmentDto::BlackWhite {
                    red: *red,
                    yellow: *yellow,
                    green: *green,
                    cyan: *cyan,
                    blue: *blue,
                    magenta: *magenta,
                },
                AdjustmentSpec::BrightnessContrast {
                    brightness,
                    contrast,
                    legacy,
                } => AdjustmentDto::BrightnessContrast {
                    brightness: *brightness,
                    contrast: *contrast,
                    legacy: *legacy,
                },
                AdjustmentSpec::Exposure {
                    exposure,
                    offset,
                    gamma,
                } => AdjustmentDto::Exposure {
                    exposure: *exposure,
                    offset: *offset,
                    gamma: *gamma,
                },
                AdjustmentSpec::Vibrance {
                    vibrance,
                    saturation,
                } => AdjustmentDto::Vibrance {
                    vibrance: *vibrance,
                    saturation: *saturation,
                },
                AdjustmentSpec::PhotoFilter {
                    rgb,
                    density,
                    preserve_luminosity,
                } => AdjustmentDto::PhotoFilter {
                    rgb: *rgb,
                    density: *density,
                    preserve_luminosity: *preserve_luminosity,
                },
                AdjustmentSpec::Posterize { levels } => {
                    AdjustmentDto::Posterize { levels: *levels }
                }
                AdjustmentSpec::Threshold { level } => AdjustmentDto::Threshold { level: *level },
                AdjustmentSpec::Levels {
                    in_black,
                    in_white,
                    gamma,
                    out_black,
                    out_white,
                } => AdjustmentDto::Levels {
                    in_black: *in_black,
                    in_white: *in_white,
                    gamma: *gamma,
                    out_black: *out_black,
                    out_white: *out_white,
                },
                AdjustmentSpec::Curves { points } => AdjustmentDto::Curves {
                    points: points.clone(),
                },
                AdjustmentSpec::HueSaturation {
                    hue,
                    saturation,
                    lightness,
                    colorize,
                } => AdjustmentDto::HueSaturation {
                    hue: *hue,
                    saturation: *saturation,
                    lightness: *lightness,
                    colorize: *colorize,
                },
                AdjustmentSpec::ColorBalance {
                    shadows,
                    midtones,
                    highlights,
                    preserve_luminosity,
                } => AdjustmentDto::ColorBalance {
                    shadows: *shadows,
                    midtones: *midtones,
                    highlights: *highlights,
                    preserve_luminosity: *preserve_luminosity,
                },
                AdjustmentSpec::ChannelMixer {
                    red,
                    green,
                    blue,
                    monochrome,
                } => AdjustmentDto::ChannelMixer {
                    red: *red,
                    green: *green,
                    blue: *blue,
                    monochrome: *monochrome,
                },
                AdjustmentSpec::GradientMap { stops, reverse } => AdjustmentDto::GradientMap {
                    stops: stops.clone(),
                    reverse: *reverse,
                },
                AdjustmentSpec::ModernColorVibrance {
                    temperature,
                    tint,
                    vibrance,
                    saturation,
                } => AdjustmentDto::ModernColorVibrance {
                    temperature: *temperature,
                    tint: *tint,
                    vibrance: *vibrance,
                    saturation: *saturation,
                },
                AdjustmentSpec::ModernLight {
                    exposure,
                    contrast,
                    highlights,
                    shadows,
                    whites,
                    blacks,
                } => AdjustmentDto::ModernLight {
                    exposure: *exposure,
                    contrast: *contrast,
                    highlights: *highlights,
                    shadows: *shadows,
                    whites: *whites,
                    blacks: *blacks,
                },
                AdjustmentSpec::ModernClarityDehaze { clarity, dehaze } => {
                    AdjustmentDto::ModernClarityDehaze {
                        clarity: *clarity,
                        dehaze: *dehaze,
                    }
                }
                AdjustmentSpec::ModernGrain {
                    amount,
                    size,
                    roughness,
                    seed,
                } => AdjustmentDto::ModernGrain {
                    amount: *amount,
                    size: *size,
                    roughness: *roughness,
                    seed: *seed,
                },
            }),
            LayerContent::Group { pass_through } => LayerContentDto::Group {
                pass_through: *pass_through,
            },
            LayerContent::VectorShape {
                fill,
                stroke,
                bounds,
            } => LayerContentDto::VectorShape {
                fill: [fill.r, fill.g, fill.b, fill.a],
                stroke: stroke.map(|(p, w)| ([p.r, p.g, p.b, p.a], w)),
                bounds: *bounds,
            },
            LayerContent::Text {
                text,
                font_family,
                font_size_pt,
                color,
            } => LayerContentDto::Text {
                text: text.clone(),
                font_family: font_family.clone(),
                font_size_pt: *font_size_pt,
                color: [color.r, color.g, color.b, color.a],
            },
            LayerContent::SmartObject {
                source_name,
                raster_cache,
            } => {
                let cache = if let Some(s) = raster_cache {
                    Some(write_surface_entry(
                        &mut zip,
                        opts,
                        format!("layers/smart_{id}.bin"),
                        s,
                    )?)
                } else {
                    None
                };
                LayerContentDto::SmartObject {
                    source_name: source_name.clone(),
                    raster_cache: cache,
                }
            }
        };

        let mask_meta = if let Some(m) = &layer.mask {
            Some(write_surface_entry(
                &mut zip,
                opts,
                format!("layers/mask_{id}.bin"),
                m,
            )?)
        } else {
            None
        };

        let vmask_path = if let Some(vm) = &layer.vector_mask {
            let p = format!("layers/vmask_{id}.bin");
            zip.start_file(&p, opts)
                .map_err(|e| IoError::Serialization(format!("zip vmask error: {e}")))?;
            let mut raw = Vec::with_capacity(vm.len() * 4);
            for &v in vm.iter() {
                raw.extend_from_slice(&v.to_le_bytes());
            }
            zip.write_all(&raw)?;
            Some(p)
        } else {
            None
        };

        let blend_if_dto = layer.blending.blend_if.as_ref().map(|bif| {
            let mk = |ch: BlendIfChannel| {
                let b = bif.band(ch);
                BlendIfBandDto {
                    this_layer: [
                        b.this_layer.black_start,
                        b.this_layer.black_end,
                        b.this_layer.white_start,
                        b.this_layer.white_end,
                    ],
                    underlying_layer: [
                        b.underlying_layer.black_start,
                        b.underlying_layer.black_end,
                        b.underlying_layer.white_start,
                        b.underlying_layer.white_end,
                    ],
                }
            };
            [
                mk(BlendIfChannel::Gray),
                mk(BlendIfChannel::Red),
                mk(BlendIfChannel::Green),
                mk(BlendIfChannel::Blue),
            ]
        });

        layer_dtos.push(LayerDto {
            id,
            parent_id: layer.parent_id.map(|p| p.0),
            name: layer.name.clone(),
            visible: layer.visible,
            opacity: layer.opacity,
            blend_mode_key: String::from_utf8_lossy(&layer.blend_mode.psd_key()).into_owned(),
            is_background: layer.is_background,
            clipped: layer.clipped,
            offset_x: layer.offset_x,
            offset_y: layer.offset_y,
            locks: [
                layer.locks.lock_transparent_pixels,
                layer.locks.lock_image_pixels,
                layer.locks.lock_position,
                layer.locks.lock_all,
            ],
            content: content_dto,
            mask: mask_meta,
            mask_enabled: layer.mask_properties.enabled,
            mask_inverted: layer.mask_properties.inverted,
            mask_density: layer.mask_properties.density,
            mask_feather: layer.mask_properties.feather,
            vector_mask_path: vmask_path,
            fill_opacity: layer.blending.fill_opacity,
            knockout: layer.blending.knockout.map(|k| match k {
                LayerKnockout::Shallow => "shallow".into(),
                LayerKnockout::Deep => "deep".into(),
            }),
            restricted_channels: [
                layer.blending.restricted_channels.keep_red,
                layer.blending.restricted_channels.keep_green,
                layer.blending.restricted_channels.keep_blue,
            ],
            blend_if: blend_if_dto,
        });
    }

    let mut alpha_dtos = Vec::with_capacity(doc.alpha_channels.len());
    for (idx, ch) in doc.alpha_channels.iter().enumerate() {
        let meta = write_surface_entry(
            &mut zip,
            opts,
            format!("channels/alpha_{idx}.bin"),
            &ch.data,
        )?;
        alpha_dtos.push(AlphaChannelDto {
            name: ch.name.clone(),
            is_spot: ch.is_spot,
            color: [ch.color.r, ch.color.g, ch.color.b, ch.color.a],
            opacity: ch.opacity,
            surface: meta,
        });
    }

    if let Some(sel) = &doc.selection {
        zip.start_file("selection.bin", opts)
            .map_err(|e| IoError::Serialization(format!("zip selection error: {e}")))?;
        zip.write_all(&sel.width.to_le_bytes())?;
        zip.write_all(&sel.height.to_le_bytes())?;
        zip.write_all(&sel.coverage)?;
    }

    if let Some(icc) = &doc.icc_profile {
        zip.start_file("profile.icc", opts)
            .map_err(|e| IoError::Serialization(format!("zip icc error: {e}")))?;
        zip.write_all(icc)?;
    }

    // Flattened preview.png for OS thumbnails & quick inspection
    if let Ok(comp) = russet_imaging::composite_document(doc) {
        if let Ok(png_bytes) = encode_png(
            &comp,
            &RasterEncodeOptions {
                dpi: doc.dpi,
                icc_profile: doc.icc_profile.as_ref().map(|v| v.as_ref().clone()),
                ..Default::default()
            },
        ) {
            zip.start_file("preview.png", opts)
                .map_err(|e| IoError::Serialization(format!("zip preview error: {e}")))?;
            zip.write_all(&png_bytes)?;
        }
    }

    let manifest = ArchiveManifest {
        format: "russet-photato".into(),
        version: PHOTATO_ARCHIVE_VERSION,
        name: doc.name.clone(),
        width: doc.width,
        height: doc.height,
        dpi: doc.dpi,
        color_mode: mode_str(doc.color_mode).into(),
        depth: depth_str(doc.depth).into(),
        color_encoding: enc_str(doc.color_encoding).into(),
        engine_mode: match doc.engine_mode {
            EngineMode::Photoshop2026Calibrated => "photoshop2026Calibrated".into(),
            EngineMode::Native => "native".into(),
        },
        revision: doc.revision,
        active_layer_id: doc.active_layer_id.map(|id| id.0),
        has_icc_profile: doc.icc_profile.is_some(),
        has_selection: doc.selection.is_some(),
        guides: doc
            .guides
            .iter()
            .map(|g| match *g {
                Guide::Horizontal(v) => GuideDto::Horizontal(v),
                Guide::Vertical(v) => GuideDto::Vertical(v),
            })
            .collect(),
        artboards: doc
            .artboards
            .iter()
            .map(|a| ArtboardDto {
                id: a.id.0,
                name: a.name.clone(),
                x: a.x,
                y: a.y,
                width: a.width,
                height: a.height,
                background: [
                    a.background.r,
                    a.background.g,
                    a.background.b,
                    a.background.a,
                ],
            })
            .collect(),
        layers: layer_dtos,
        alpha_channels: alpha_dtos,
    };

    let json = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| IoError::Serialization(format!("manifest JSON encode failed: {e}")))?;
    zip.start_file("manifest.json", opts)
        .map_err(|e| IoError::Serialization(format!("zip manifest error: {e}")))?;
    zip.write_all(&json)?;

    let cursor = zip
        .finish()
        .map_err(|e| IoError::Serialization(format!("zip finish failed: {e}")))?;
    Ok(cursor.into_inner())
}

fn read_zip_bytes(zip: &mut ZipArchive<Cursor<&[u8]>>, path: &str) -> IoResult<Vec<u8>> {
    let mut f = zip
        .by_name(path)
        .map_err(|e| IoError::CorruptData(format!("missing archive entry '{path}': {e}")))?;
    let mut out = Vec::new();
    f.read_to_end(&mut out)?;
    Ok(out)
}

/// Decodes a lossless `.photato` / `.russet` archive back into a full `Document`.
/// Automatically recognizes both Russet ZIP archives (`PK\x03\x04`) and macOS Swift Photato
/// native binary/plist archives (`PHOTATO\0` & `bplist00`).
pub fn decode_photato(bytes: &[u8]) -> IoResult<Document> {
    if crate::photato_swift::is_swift_photato_archive(bytes) {
        return crate::photato_swift::decode_swift_photato(bytes);
    }
    let mut zip = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| IoError::InvalidFormat(format!("invalid .photato ZIP archive: {e}")))?;
    let manifest_bytes = read_zip_bytes(&mut zip, "manifest.json")?;
    let manifest: ArchiveManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| IoError::InvalidFormat(format!("invalid .photato manifest: {e}")))?;
    if manifest.version > PHOTATO_ARCHIVE_VERSION {
        return Err(IoError::Unsupported(format!(
            "unsupported .photato archive version {}",
            manifest.version
        )));
    }

    let mut doc = Document::new_with_format(
        manifest.name,
        manifest.width,
        manifest.height,
        parse_mode(&manifest.color_mode)?,
        parse_depth(&manifest.depth)?,
        parse_enc(&manifest.color_encoding)?,
    );
    doc.dpi = manifest.dpi;
    doc.revision = manifest.revision;
    doc.engine_mode = if manifest.engine_mode == "native" {
        EngineMode::Native
    } else {
        EngineMode::Photoshop2026Calibrated
    };
    doc.active_layer_id = manifest.active_layer_id.map(LayerId);
    doc.guides = manifest
        .guides
        .into_iter()
        .map(|g| match g {
            GuideDto::Horizontal(v) => Guide::Horizontal(v),
            GuideDto::Vertical(v) => Guide::Vertical(v),
        })
        .collect();
    doc.artboards = manifest
        .artboards
        .into_iter()
        .map(|a| Artboard {
            id: LayerId(a.id),
            name: a.name,
            x: a.x,
            y: a.y,
            width: a.width,
            height: a.height,
            background: Pixel::new(
                a.background[0],
                a.background[1],
                a.background[2],
                a.background[3],
            ),
        })
        .collect();

    for l in manifest.layers {
        let content = match l.content {
            LayerContentDto::Raster(meta) => {
                let raw = read_zip_bytes(&mut zip, &meta.blob_path)?;
                LayerContent::Raster(Arc::new(deserialize_surface_blob(&meta, &raw)?))
            }
            LayerContentDto::SolidFill(p) => {
                LayerContent::SolidFill(Pixel::new(p[0], p[1], p[2], p[3]))
            }
            LayerContentDto::Adjustment(a) => LayerContent::Adjustment(match a {
                AdjustmentDto::Invert => AdjustmentSpec::Invert,
                AdjustmentDto::BlackWhite {
                    red,
                    yellow,
                    green,
                    cyan,
                    blue,
                    magenta,
                } => AdjustmentSpec::BlackWhite {
                    red,
                    yellow,
                    green,
                    cyan,
                    blue,
                    magenta,
                },
                AdjustmentDto::BrightnessContrast {
                    brightness,
                    contrast,
                    legacy,
                } => AdjustmentSpec::BrightnessContrast {
                    brightness,
                    contrast,
                    legacy,
                },
                AdjustmentDto::Exposure {
                    exposure,
                    offset,
                    gamma,
                } => AdjustmentSpec::Exposure {
                    exposure,
                    offset,
                    gamma,
                },
                AdjustmentDto::Vibrance {
                    vibrance,
                    saturation,
                } => AdjustmentSpec::Vibrance {
                    vibrance,
                    saturation,
                },
                AdjustmentDto::PhotoFilter {
                    rgb,
                    density,
                    preserve_luminosity,
                } => AdjustmentSpec::PhotoFilter {
                    rgb,
                    density,
                    preserve_luminosity,
                },
                AdjustmentDto::Posterize { levels } => AdjustmentSpec::Posterize { levels },
                AdjustmentDto::Threshold { level } => AdjustmentSpec::Threshold { level },
                AdjustmentDto::Levels {
                    in_black,
                    in_white,
                    gamma,
                    out_black,
                    out_white,
                } => AdjustmentSpec::Levels {
                    in_black,
                    in_white,
                    gamma,
                    out_black,
                    out_white,
                },
                AdjustmentDto::Curves { points } => AdjustmentSpec::Curves { points },
                AdjustmentDto::HueSaturation {
                    hue,
                    saturation,
                    lightness,
                    colorize,
                } => AdjustmentSpec::HueSaturation {
                    hue,
                    saturation,
                    lightness,
                    colorize,
                },
                AdjustmentDto::ColorBalance {
                    shadows,
                    midtones,
                    highlights,
                    preserve_luminosity,
                } => AdjustmentSpec::ColorBalance {
                    shadows,
                    midtones,
                    highlights,
                    preserve_luminosity,
                },
                AdjustmentDto::ChannelMixer {
                    red,
                    green,
                    blue,
                    monochrome,
                } => AdjustmentSpec::ChannelMixer {
                    red,
                    green,
                    blue,
                    monochrome,
                },
                AdjustmentDto::GradientMap { stops, reverse } => {
                    AdjustmentSpec::GradientMap { stops, reverse }
                }
                AdjustmentDto::ModernColorVibrance {
                    temperature,
                    tint,
                    vibrance,
                    saturation,
                } => AdjustmentSpec::ModernColorVibrance {
                    temperature,
                    tint,
                    vibrance,
                    saturation,
                },
                AdjustmentDto::ModernLight {
                    exposure,
                    contrast,
                    highlights,
                    shadows,
                    whites,
                    blacks,
                } => AdjustmentSpec::ModernLight {
                    exposure,
                    contrast,
                    highlights,
                    shadows,
                    whites,
                    blacks,
                },
                AdjustmentDto::ModernClarityDehaze { clarity, dehaze } => {
                    AdjustmentSpec::ModernClarityDehaze { clarity, dehaze }
                }
                AdjustmentDto::ModernGrain {
                    amount,
                    size,
                    roughness,
                    seed,
                } => AdjustmentSpec::ModernGrain {
                    amount,
                    size,
                    roughness,
                    seed,
                },
            }),
            LayerContentDto::Group { pass_through } => LayerContent::Group { pass_through },
            LayerContentDto::VectorShape {
                fill,
                stroke,
                bounds,
            } => LayerContent::VectorShape {
                fill: Pixel::new(fill[0], fill[1], fill[2], fill[3]),
                stroke: stroke.map(|(p, w)| (Pixel::new(p[0], p[1], p[2], p[3]), w)),
                bounds,
            },
            LayerContentDto::Text {
                text,
                font_family,
                font_size_pt,
                color,
            } => LayerContent::Text {
                text,
                font_family,
                font_size_pt,
                color: Pixel::new(color[0], color[1], color[2], color[3]),
            },
            LayerContentDto::SmartObject {
                source_name,
                raster_cache,
            } => {
                let cache = if let Some(meta) = raster_cache {
                    let raw = read_zip_bytes(&mut zip, &meta.blob_path)?;
                    Some(Arc::new(deserialize_surface_blob(&meta, &raw)?))
                } else {
                    None
                };
                LayerContent::SmartObject {
                    source_name,
                    raster_cache: cache,
                }
            }
        };

        let mask = if let Some(meta) = l.mask {
            let raw = read_zip_bytes(&mut zip, &meta.blob_path)?;
            Some(Arc::new(deserialize_surface_blob(&meta, &raw)?))
        } else {
            None
        };

        let vector_mask = if let Some(vp) = l.vector_mask_path {
            let raw = read_zip_bytes(&mut zip, &vp)?;
            let floats: Vec<f32> = raw
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            Some(Arc::new(floats))
        } else {
            None
        };

        let blend_if = l.blend_if.map(|bands| {
            let mut s = BlendIfSettings::default();
            for (ch, dto) in [
                BlendIfChannel::Gray,
                BlendIfChannel::Red,
                BlendIfChannel::Green,
                BlendIfChannel::Blue,
            ]
            .into_iter()
            .zip(bands)
            {
                s.set_band(
                    ch,
                    BlendIfBand {
                        this_layer: BlendIfRange::new(
                            dto.this_layer[0],
                            dto.this_layer[1],
                            dto.this_layer[2],
                            dto.this_layer[3],
                        ),
                        underlying_layer: BlendIfRange::new(
                            dto.underlying_layer[0],
                            dto.underlying_layer[1],
                            dto.underlying_layer[2],
                            dto.underlying_layer[3],
                        ),
                    },
                );
            }
            s
        });

        let mut key_bytes = *b"norm";
        let kb = l.blend_mode_key.as_bytes();
        if kb.len() == 4 {
            key_bytes.copy_from_slice(kb);
        }
        let blend_mode = BlendMode::from_psd_key(key_bytes).unwrap_or(BlendMode::Normal);

        doc.layers.push(Layer {
            id: LayerId(l.id),
            parent_id: l.parent_id.map(LayerId),
            name: l.name,
            visible: l.visible,
            opacity: l.opacity,
            blend_mode,
            is_background: l.is_background,
            clipped: l.clipped,
            offset_x: l.offset_x,
            offset_y: l.offset_y,
            locks: LayerLocks {
                lock_transparent_pixels: l.locks[0],
                lock_image_pixels: l.locks[1],
                lock_position: l.locks[2],
                lock_all: l.locks[3],
            },
            content,
            mask,
            mask_properties: MaskProperties {
                enabled: l.mask_enabled,
                inverted: l.mask_inverted,
                density: l.mask_density,
                feather: l.mask_feather,
            },
            vector_mask,
            blending: LayerBlendingOptions {
                fill_opacity: l.fill_opacity,
                knockout: match l.knockout.as_deref() {
                    Some("shallow") => Some(LayerKnockout::Shallow),
                    Some("deep") => Some(LayerKnockout::Deep),
                    _ => None,
                },
                restricted_channels: ChannelRestrictions {
                    keep_red: l.restricted_channels[0],
                    keep_green: l.restricted_channels[1],
                    keep_blue: l.restricted_channels[2],
                },
                blend_if,
                ..Default::default()
            },
        });
    }

    for ch in manifest.alpha_channels {
        let raw = read_zip_bytes(&mut zip, &ch.surface.blob_path)?;
        let surf = deserialize_surface_blob(&ch.surface, &raw)?;
        doc.alpha_channels.push(AlphaChannel {
            name: ch.name,
            is_spot: ch.is_spot,
            color: Pixel::new(ch.color[0], ch.color[1], ch.color[2], ch.color[3]),
            opacity: ch.opacity,
            data: Arc::new(surf),
        });
    }

    if manifest.has_selection {
        let raw = read_zip_bytes(&mut zip, "selection.bin")?;
        if raw.len() >= 8 {
            let sw = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
            let sh = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
            doc.selection = Some(Arc::new(SelectionMask {
                width: sw,
                height: sh,
                coverage: raw[8..].to_vec(),
            }));
        }
    }

    if manifest.has_icc_profile {
        let icc = read_zip_bytes(&mut zip, "profile.icc")?;
        doc.icc_profile = Some(Arc::new(icc));
    }

    doc.sync_next_layer_id();
    Ok(doc)
}
