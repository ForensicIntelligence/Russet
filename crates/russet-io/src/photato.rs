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
    AdjustmentSpec, AlphaChannel, AnimationFrame, Artboard, BlendIfBand, BlendIfChannel,
    BlendIfRange, BlendIfSettings, BlendMode, ChannelRestrictions, ColorEncoding, ColorMode,
    Document, EngineMode, Guide, Layer, LayerBlendingOptions, LayerComp, LayerCompEntry,
    LayerContent, LayerId, LayerKnockout, LayerLocks, MaskProperties, NativeChannelPlanes, Pixel,
    PixelDepth, PixelStorage, SelectionMask, SmartObjectData, SmartObjectSource, Surface,
    TextLayerData, VectorFill, VectorMaskData, VectorPath, VectorShapeData, VectorStroke,
};
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::{IoError, IoResult};
use crate::psd_tags::{
    decode_lfx2, decode_psd_path_records, decode_sold, decode_tysh, decode_vmsk, decode_vstk,
    encode_lfx2, encode_psd_path_records, encode_sold, encode_tysh, encode_vmsk, encode_vstk,
};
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
    #[serde(default)]
    layer_comps: Vec<LayerCompDto>,
    #[serde(default)]
    active_layer_comp_id: Option<u64>,
    #[serde(default)]
    animation_frames: Vec<AnimationFrameDto>,
    #[serde(default)]
    saved_paths: Vec<(String, String)>,
}

#[derive(Serialize, Deserialize)]
struct LayerCompEntryDto {
    layer_id: u64,
    visible: bool,
    offset_x: i32,
    offset_y: i32,
    opacity: f32,
    blend_mode_key: String,
    styles_enabled: bool,
}

#[derive(Serialize, Deserialize)]
struct LayerCompDto {
    id: u64,
    name: String,
    comment: String,
    capture_visibility: bool,
    capture_position: bool,
    capture_appearance: bool,
    entries: Vec<LayerCompEntryDto>,
}

#[derive(Serialize, Deserialize)]
struct AnimationFrameDto {
    id: u64,
    delay_ms: u32,
    layer_visibility: Vec<(u64, bool)>,
    layer_offsets: Vec<(u64, i32, i32)>,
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
struct GradientFillDto {
    name: String,
    style: String,
    method: String,
    smoothness: f32,
    angle_degrees: f32,
    scale_percent: f32,
    offset_x: f32,
    offset_y: f32,
    reverse: bool,
    dither: bool,
    align_with_layer: bool,
    color_stops: Vec<(f32, f32, [u8; 3])>,
    opacity_stops: Vec<(f32, f32, f32)>,
}

#[derive(Serialize, Deserialize)]
enum LayerContentDto {
    Raster(SurfaceMetaDto),
    SolidFill([f32; 4]),
    GradientFill(GradientFillDto),
    Adjustment(AdjustmentDto),
    Group {
        pass_through: bool,
    },
    VectorShape {
        fill: [f32; 4],
        stroke: Option<([f32; 4], f32)>,
        bounds: [f32; 4],
        #[serde(default)]
        vmsk_blob: Option<String>,
        #[serde(default)]
        vstk_blob: Option<String>,
    },
    Text {
        text: String,
        font_family: String,
        font_size_pt: f32,
        color: [f32; 4],
        #[serde(default)]
        tysh_blob: Option<String>,
    },
    SmartObject {
        source_name: String,
        raster_cache: Option<SurfaceMetaDto>,
        #[serde(default)]
        sold_blob: Option<String>,
        #[serde(default)]
        embedded_doc_blob: Option<String>,
        #[serde(default)]
        filter_mask: Option<SurfaceMetaDto>,
        #[serde(default = "default_true")]
        filter_mask_enabled: bool,
    },
}

fn default_true() -> bool {
    true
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
    CurvesMulti {
        rgb: Vec<(f32, f32)>,
        red: Vec<(f32, f32)>,
        green: Vec<(f32, f32)>,
        blue: Vec<(f32, f32)>,
    },
    SelectiveColor {
        adjustments: [[i32; 4]; 9],
        relative: bool,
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
    #[serde(default)]
    vector_mask_data_blob: Option<String>,
    #[serde(default)]
    vector_mask_feather: f32,
    #[serde(default = "default_one_f32")]
    vector_mask_density: f32,
    #[serde(default)]
    styles_blob: Option<String>,
    #[serde(default)]
    color_label: u8,
    #[serde(default = "default_true")]
    group_expanded: bool,
    fill_opacity: f32,
    knockout: Option<String>,
    restricted_channels: [bool; 3],
    blend_if: Option<[BlendIfBandDto; 4]>,
}

fn default_one_f32() -> f32 {
    1.0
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
            LayerContent::GradientFill(gf) => LayerContentDto::GradientFill(GradientFillDto {
                name: gf.gradient.name.clone(),
                style: gf.style.label().to_string(),
                method: gf.gradient.method.label().to_string(),
                smoothness: gf.gradient.smoothness,
                angle_degrees: gf.angle_degrees,
                scale_percent: gf.scale_percent,
                offset_x: gf.offset_x,
                offset_y: gf.offset_y,
                reverse: gf.reverse,
                dither: gf.dither,
                align_with_layer: gf.align_with_layer,
                color_stops: gf
                    .gradient
                    .color_stops
                    .iter()
                    .map(|s| (s.location, s.midpoint, s.rgb))
                    .collect(),
                opacity_stops: gf
                    .gradient
                    .opacity_stops
                    .iter()
                    .map(|s| (s.location, s.midpoint, s.opacity))
                    .collect(),
            }),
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
                AdjustmentSpec::CurvesMulti {
                    rgb,
                    red,
                    green,
                    blue,
                } => AdjustmentDto::CurvesMulti {
                    rgb: rgb.clone(),
                    red: red.clone(),
                    green: green.clone(),
                    blue: blue.clone(),
                },
                AdjustmentSpec::SelectiveColor {
                    adjustments,
                    relative,
                } => AdjustmentDto::SelectiveColor {
                    adjustments: *adjustments,
                    relative: *relative,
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
                AdjustmentSpec::ColorLookup { .. } => AdjustmentDto::Invert,
            }),
            LayerContent::Group { pass_through } => LayerContentDto::Group {
                pass_through: *pass_through,
            },
            LayerContent::VectorShape(shape) => {
                let vmsk_path = format!("layers/vshape_path_{id}.bin");
                zip.start_file(&vmsk_path, opts)
                    .map_err(|e| IoError::Serialization(format!("zip vshape error: {e}")))?;
                zip.write_all(&encode_vmsk(
                    &shape.path,
                    doc.width,
                    doc.height,
                    false,
                    false,
                ))?;
                let vstk_path = format!("layers/vshape_style_{id}.bin");
                zip.start_file(&vstk_path, opts)
                    .map_err(|e| IoError::Serialization(format!("zip vstk error: {e}")))?;
                zip.write_all(&encode_vstk(shape))?;
                let fill_rgba = match shape.fill {
                    VectorFill::Solid(p) => [p.r, p.g, p.b, p.a],
                    _ => [0.0, 0.0, 0.0, 0.0],
                };
                LayerContentDto::VectorShape {
                    fill: fill_rgba,
                    stroke: shape
                        .stroke
                        .as_ref()
                        .map(|s| ([s.color.r, s.color.g, s.color.b, s.color.a], s.width)),
                    bounds: shape.path.bounds(),
                    vmsk_blob: Some(vmsk_path),
                    vstk_blob: Some(vstk_path),
                }
            }
            LayerContent::Text(text) => {
                let tysh_path = format!("layers/tysh_{id}.bin");
                zip.start_file(&tysh_path, opts)
                    .map_err(|e| IoError::Serialization(format!("zip tysh error: {e}")))?;
                zip.write_all(&encode_tysh(text))?;
                LayerContentDto::Text {
                    text: text.text.clone(),
                    font_family: text.font_family.clone(),
                    font_size_pt: text.font_size_pt,
                    color: [text.color.r, text.color.g, text.color.b, text.color.a],
                    tysh_blob: Some(tysh_path),
                }
            }
            LayerContent::SmartObject(so) => {
                let src_surf = match &so.source {
                    SmartObjectSource::RasterSource(s) => Some(s.clone()),
                    SmartObjectSource::LinkedFile { cached_surface, .. } => cached_surface.clone(),
                    SmartObjectSource::EmbeddedBytes {
                        fallback_surface, ..
                    } => fallback_surface.clone(),
                    SmartObjectSource::EmbeddedDocument(_) => so.raster_cache.clone(),
                }
                .or_else(|| so.raster_cache.clone());
                let cache = if let Some(s) = src_surf {
                    Some(write_surface_entry(
                        &mut zip,
                        opts,
                        format!("layers/smart_{id}.bin"),
                        &s,
                    )?)
                } else {
                    None
                };
                let sold_path = format!("layers/sold_{id}.bin");
                zip.start_file(&sold_path, opts)
                    .map_err(|e| IoError::Serialization(format!("zip sold error: {e}")))?;
                zip.write_all(&encode_sold(so))?;
                let embedded_doc_blob = if let SmartObjectSource::EmbeddedDocument(child_doc) =
                    &so.source
                {
                    let child_bytes = encode_photato(child_doc)?;
                    let p = format!("layers/smart_doc_{id}.photato");
                    zip.start_file(&p, opts)
                        .map_err(|e| IoError::Serialization(format!("zip smart doc error: {e}")))?;
                    zip.write_all(&child_bytes)?;
                    Some(p)
                } else {
                    None
                };
                let filter_mask = if let Some(fm) = &so.filter_mask {
                    Some(write_surface_entry(
                        &mut zip,
                        opts,
                        format!("layers/smart_fmask_{id}.bin"),
                        fm,
                    )?)
                } else {
                    None
                };
                LayerContentDto::SmartObject {
                    source_name: so.source_name.clone(),
                    raster_cache: cache,
                    sold_blob: Some(sold_path),
                    embedded_doc_blob,
                    filter_mask,
                    filter_mask_enabled: so.filter_mask_enabled,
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

        let (vmask_data_blob, vmask_feather, vmask_density) =
            if let Some(vm) = &layer.vector_mask_data {
                let p = format!("layers/vmask_data_{id}.bin");
                zip.start_file(&p, opts)
                    .map_err(|e| IoError::Serialization(format!("zip vmask_data error: {e}")))?;
                zip.write_all(&encode_vmsk(
                    &vm.path,
                    doc.width,
                    doc.height,
                    vm.inverted,
                    !vm.enabled,
                ))?;
                (Some(p), vm.feather, vm.density)
            } else {
                (None, 0.0, 1.0)
            };

        let styles_blob = if let Some(st) = &layer.styles {
            let p = format!("layers/lfx2_{id}.bin");
            zip.start_file(&p, opts)
                .map_err(|e| IoError::Serialization(format!("zip styles error: {e}")))?;
            zip.write_all(&encode_lfx2(st))?;
            Some(p)
        } else {
            None
        };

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
            vector_mask_data_blob: vmask_data_blob,
            vector_mask_feather: vmask_feather,
            vector_mask_density: vmask_density,
            styles_blob,
            color_label: layer.color_label,
            group_expanded: layer.group_expanded,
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

    let mut saved_paths_dtos = Vec::with_capacity(doc.saved_paths.len());
    for (idx, (pname, vpath)) in doc.saved_paths.iter().enumerate() {
        let p = format!("paths/path_{idx}.bin");
        zip.start_file(&p, opts)
            .map_err(|e| IoError::Serialization(format!("zip path error: {e}")))?;
        zip.write_all(&encode_psd_path_records(vpath, doc.width, doc.height))?;
        saved_paths_dtos.push((pname.clone(), p));
    }

    let layer_comps_dtos: Vec<LayerCompDto> = doc
        .layer_comps
        .iter()
        .map(|c| LayerCompDto {
            id: c.id,
            name: c.name.clone(),
            comment: c.comment.clone(),
            capture_visibility: c.capture_visibility,
            capture_position: c.capture_position,
            capture_appearance: c.capture_appearance,
            entries: c
                .entries
                .iter()
                .map(|e| LayerCompEntryDto {
                    layer_id: e.layer_id.0,
                    visible: e.visible,
                    offset_x: e.offset_x,
                    offset_y: e.offset_y,
                    opacity: e.opacity,
                    blend_mode_key: String::from_utf8_lossy(&e.blend_mode.psd_key()).into_owned(),
                    styles_enabled: e.styles_enabled,
                })
                .collect(),
        })
        .collect();

    let anim_frame_dtos: Vec<AnimationFrameDto> = doc
        .animation_frames
        .iter()
        .map(|f| AnimationFrameDto {
            id: f.id,
            delay_ms: f.delay_ms,
            layer_visibility: f.layer_visibility.iter().map(|(l, v)| (l.0, *v)).collect(),
            layer_offsets: f
                .layer_offsets
                .iter()
                .map(|(l, x, y)| (l.0, *x, *y))
                .collect(),
        })
        .collect();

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
        layer_comps: layer_comps_dtos,
        active_layer_comp_id: doc.active_layer_comp_id,
        animation_frames: anim_frame_dtos,
        saved_paths: saved_paths_dtos,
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
            LayerContentDto::GradientFill(g) => {
                let style = match g.style.as_str() {
                    "Radial" => russet_core::GradientStyleKind::Radial,
                    "Angle" => russet_core::GradientStyleKind::Angle,
                    "Reflected" => russet_core::GradientStyleKind::Reflected,
                    "Diamond" => russet_core::GradientStyleKind::Diamond,
                    _ => russet_core::GradientStyleKind::Linear,
                };
                let method = match g.method.as_str() {
                    "Perceptual" => russet_core::GradientInterpolationMethod::Perceptual,
                    "Linear" => russet_core::GradientInterpolationMethod::Linear,
                    _ => russet_core::GradientInterpolationMethod::Classic,
                };
                LayerContent::GradientFill(Box::new(russet_core::GradientFillSpec {
                    gradient: russet_core::GradientDefinition {
                        name: g.name,
                        color_stops: g
                            .color_stops
                            .into_iter()
                            .map(|(loc, mid, rgb)| {
                                russet_core::GradientColorStop::with_midpoint(loc, mid, rgb)
                            })
                            .collect(),
                        opacity_stops: g
                            .opacity_stops
                            .into_iter()
                            .map(|(loc, mid, op)| russet_core::GradientOpacityStop {
                                location: loc.clamp(0.0, 1.0),
                                midpoint: mid.clamp(0.05, 0.95),
                                opacity: op.clamp(0.0, 1.0),
                            })
                            .collect(),
                        smoothness: g.smoothness,
                        method,
                        noise: None,
                    },
                    style,
                    angle_degrees: g.angle_degrees,
                    scale_percent: g.scale_percent,
                    offset_x: g.offset_x,
                    offset_y: g.offset_y,
                    reverse: g.reverse,
                    dither: g.dither,
                    align_with_layer: g.align_with_layer,
                }))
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
                AdjustmentDto::CurvesMulti {
                    rgb,
                    red,
                    green,
                    blue,
                } => AdjustmentSpec::CurvesMulti {
                    rgb,
                    red,
                    green,
                    blue,
                },
                AdjustmentDto::SelectiveColor {
                    adjustments,
                    relative,
                } => AdjustmentSpec::SelectiveColor {
                    adjustments,
                    relative,
                },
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
                vmsk_blob,
                vstk_blob,
            } => {
                let path = vmsk_blob
                    .as_deref()
                    .and_then(|p| read_zip_bytes(&mut zip, p).ok())
                    .and_then(|raw| decode_vmsk(&raw, doc.width, doc.height))
                    .map(|(vp, _, _)| vp)
                    .unwrap_or_else(|| {
                        VectorPath::rect(bounds[0], bounds[1], bounds[2], bounds[3])
                    });
                let (vfill, vstroke, anti_alias) = vstk_blob
                    .as_deref()
                    .and_then(|p| read_zip_bytes(&mut zip, p).ok())
                    .and_then(|raw| decode_vstk(&raw))
                    .unwrap_or_else(|| {
                        (
                            VectorFill::Solid(Pixel::new(fill[0], fill[1], fill[2], fill[3])),
                            stroke.map(|(c, w)| VectorStroke {
                                color: Pixel::new(c[0], c[1], c[2], c[3]),
                                width: w,
                                ..VectorStroke::default()
                            }),
                            true,
                        )
                    });
                LayerContent::VectorShape(Box::new(VectorShapeData {
                    path,
                    fill: vfill,
                    stroke: vstroke,
                    anti_alias,
                }))
            }
            LayerContentDto::Text {
                text,
                font_family,
                font_size_pt,
                color,
                tysh_blob,
            } => {
                let data = tysh_blob
                    .as_deref()
                    .and_then(|p| read_zip_bytes(&mut zip, p).ok())
                    .and_then(|raw| decode_tysh(&raw))
                    .unwrap_or_else(|| {
                        TextLayerData::new(
                            text,
                            font_family,
                            font_size_pt,
                            Pixel::new(color[0], color[1], color[2], color[3]),
                            [40.0, 80.0],
                        )
                    });
                LayerContent::Text(Box::new(data))
            }
            LayerContentDto::SmartObject {
                source_name,
                raster_cache,
                sold_blob,
                embedded_doc_blob,
                filter_mask,
                filter_mask_enabled,
            } => {
                let cache_surf = if let Some(meta) = raster_cache {
                    let raw = read_zip_bytes(&mut zip, &meta.blob_path)?;
                    Some(deserialize_surface_blob(&meta, &raw)?)
                } else {
                    None
                };
                let mut so = if let Some(sp) = sold_blob {
                    let raw = read_zip_bytes(&mut zip, &sp)?;
                    let base_surf = cache_surf
                        .clone()
                        .unwrap_or_else(|| Surface::new(doc.width.max(1), doc.height.max(1)));
                    decode_sold(&raw, base_surf).unwrap_or_else(|| {
                        SmartObjectData::from_surface(source_name.clone(), Surface::new(1, 1))
                    })
                } else if let Some(s) = cache_surf.clone() {
                    SmartObjectData::from_surface(source_name, s)
                } else {
                    SmartObjectData::from_surface(source_name, Surface::new(1, 1))
                };
                if let Some(ep) = embedded_doc_blob {
                    let child_raw = read_zip_bytes(&mut zip, &ep)?;
                    if let Ok(child_doc) = decode_photato(&child_raw) {
                        so.source = SmartObjectSource::EmbeddedDocument(Box::new(child_doc));
                    }
                }
                if let Some(fm_meta) = filter_mask {
                    let raw = read_zip_bytes(&mut zip, &fm_meta.blob_path)?;
                    so.filter_mask = Some(Arc::new(deserialize_surface_blob(&fm_meta, &raw)?));
                }
                so.filter_mask_enabled = filter_mask_enabled;
                LayerContent::SmartObject(Box::new(so))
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

        let vector_mask_data = l
            .vector_mask_data_blob
            .as_deref()
            .and_then(|p| read_zip_bytes(&mut zip, p).ok())
            .and_then(|raw| decode_vmsk(&raw, doc.width, doc.height))
            .map(|(path, inverted, disabled)| {
                Arc::new(VectorMaskData {
                    path,
                    enabled: !disabled,
                    inverted,
                    density: l.vector_mask_density,
                    feather: l.vector_mask_feather,
                })
            });

        let styles = l
            .styles_blob
            .as_deref()
            .and_then(|p| read_zip_bytes(&mut zip, p).ok())
            .and_then(|raw| decode_lfx2(&raw));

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
            vector_mask_data,
            styles,
            color_label: l.color_label,
            group_expanded: l.group_expanded,
            psd_source_tags: Vec::new(),
            psd_raster_cache: None,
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

    doc.active_layer_comp_id = manifest.active_layer_comp_id;
    for c in manifest.layer_comps {
        doc.layer_comps.push(LayerComp {
            id: c.id,
            name: c.name,
            comment: c.comment,
            capture_visibility: c.capture_visibility,
            capture_position: c.capture_position,
            capture_appearance: c.capture_appearance,
            entries: c
                .entries
                .into_iter()
                .map(|e| {
                    let kb = e.blend_mode_key.as_bytes();
                    let bm = if kb.len() == 4 {
                        BlendMode::from_psd_key([kb[0], kb[1], kb[2], kb[3]])
                            .unwrap_or(BlendMode::Normal)
                    } else {
                        BlendMode::Normal
                    };
                    LayerCompEntry {
                        layer_id: LayerId(e.layer_id),
                        visible: e.visible,
                        offset_x: e.offset_x,
                        offset_y: e.offset_y,
                        opacity: e.opacity,
                        blend_mode: bm,
                        styles_enabled: e.styles_enabled,
                    }
                })
                .collect(),
        });
    }
    for f in manifest.animation_frames {
        doc.animation_frames.push(AnimationFrame {
            id: f.id,
            delay_ms: f.delay_ms,
            layer_visibility: f
                .layer_visibility
                .into_iter()
                .map(|(l, v)| (LayerId(l), v))
                .collect(),
            layer_offsets: f
                .layer_offsets
                .into_iter()
                .map(|(l, x, y)| (LayerId(l), x, y))
                .collect(),
        });
    }
    for (pname, pblob) in manifest.saved_paths {
        if let Ok(raw) = read_zip_bytes(&mut zip, &pblob) {
            let vp = decode_psd_path_records(&raw, doc.width, doc.height);
            if !vp.is_empty() {
                doc.saved_paths.push((pname, vp));
            }
        }
    }

    doc.sync_next_layer_id();
    Ok(doc)
}
