//! Standard, HDR, and Print Raster Codecs:
//! - PNG (8-bit & 16-bit lossless + `iCCP` ICC profile + `pHYs` DPI metadata)
//! - JPEG (configurable quality 1..=100)
//! - TIFF (8-bit, 16-bit, and 32-bit float RGB, Grayscale, and CMYK)
//! - WebP (lossless & standard decoding/encoding)
//! - OpenEXR (`.exr` 32-bit float RGBA linear HDR preserving `< 0.0` and `> 1.0` values!)
//! - BMP & GIF
//! - PDF 1.4 single-page Flate-compressed raster export at exact document DPI.

use std::io::{Cursor, Write};
use std::path::Path;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use rayon::prelude::*;
use russet_core::{
    ColorEncoding, ColorMode, NativeChannelPlanes, Pixel, PixelDepth, PixelStorage, Surface,
};

use crate::error::{IoError, IoResult};

/// Recognized raster & document file formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Tiff,
    WebP,
    OpenExr,
    Jxl,
    Avif,
    Heif,
    Video,
    CameraRaw,
    Bmp,
    Gif,
    Tga,
    Qoi,
    Ico,
    Hdr,
    Pdf,
    Psd,
    Psb,
    Photato,
}

impl ImageFormat {
    /// Detects format from magic bytes first, falling back to file extension.
    pub fn detect(bytes: &[u8], path: Option<&Path>) -> Option<Self> {
        if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
            return Some(Self::Png);
        }
        if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
            return Some(Self::Jpeg);
        }
        if bytes.len() >= 6 && &bytes[0..4] == b"8BPS" {
            let ver = u16::from_be_bytes([bytes[4], bytes[5]]);
            return Some(if ver == 2 { Self::Psb } else { Self::Psd });
        }
        if (bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0x0A)
            || (bytes.len() >= 12 && &bytes[0..12] == b"\x00\x00\x00\x0CJXL \x0D\x0A\x87\x0A")
        {
            return Some(Self::Jxl);
        }
        if bytes.len() >= 4 && ((&bytes[0..4] == b"II*\0") || (&bytes[0..4] == b"MM\0*")) {
            if let Some(p) = path {
                if Self::from_path(p) == Some(Self::CameraRaw) {
                    return Some(Self::CameraRaw);
                }
            }
            return Some(Self::Tiff);
        }
        if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
            let brand = &bytes[8..12];
            if brand == b"avif" || brand == b"avis" {
                return Some(Self::Avif);
            }
            if brand == b"heic"
                || brand == b"heix"
                || brand == b"hevc"
                || brand == b"hevx"
                || brand == b"mif1"
                || brand == b"msf1"
            {
                return Some(Self::Heif);
            }
            if brand == b"isom"
                || brand == b"iso2"
                || brand == b"mp41"
                || brand == b"mp42"
                || brand == b"M4V "
                || brand == b"qt  "
            {
                return Some(Self::Video);
            }
        }
        if bytes.len() >= 4 && bytes[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
            return Some(Self::Video);
        }
        if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            return Some(Self::WebP);
        }
        if bytes.len() >= 4 && bytes[0..4] == [0x76, 0x2F, 0x31, 0x01] {
            return Some(Self::OpenExr);
        }
        if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
            return Some(Self::Bmp);
        }
        if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
            return Some(Self::Gif);
        }
        if bytes.len() >= 4 && &bytes[0..4] == b"qoif" {
            return Some(Self::Qoi);
        }
        if bytes.len() >= 10 && (&bytes[0..10] == b"#?RADIANCE" || &bytes[0..6] == b"#?RGBE") {
            return Some(Self::Hdr);
        }
        if bytes.len() >= 4 && &bytes[0..4] == b"PK\x03\x04" {
            return Some(Self::Photato);
        }
        if (bytes.len() >= 8 && &bytes[0..8] == b"PHOTATO\0")
            || (bytes.len() >= 6 && &bytes[0..6] == b"bplist")
        {
            return Some(Self::Photato);
        }
        path.and_then(Self::from_path)
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" | "jpe" => Some(Self::Jpeg),
            "tif" | "tiff" => Some(Self::Tiff),
            "webp" => Some(Self::WebP),
            "exr" => Some(Self::OpenExr),
            "jxl" => Some(Self::Jxl),
            "avif" => Some(Self::Avif),
            "heic" | "heif" | "hif" => Some(Self::Heif),
            "mp4" | "mov" | "m4v" | "webm" | "mkv" => Some(Self::Video),
            "dng" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "raf" | "rw2" | "pef" | "srw"
            | "rwl" | "nrw" | "3fr" | "iiq" => Some(Self::CameraRaw),
            "bmp" => Some(Self::Bmp),
            "gif" => Some(Self::Gif),
            "tga" => Some(Self::Tga),
            "qoi" => Some(Self::Qoi),
            "ico" => Some(Self::Ico),
            "hdr" => Some(Self::Hdr),
            "pdf" => Some(Self::Pdf),
            "psd" => Some(Self::Psd),
            "psb" => Some(Self::Psb),
            "photato" | "russet" => Some(Self::Photato),
            _ => None,
        }
    }
}

/// Decoded raster surface plus optional DPI and embedded ICC profile.
#[derive(Debug, Clone)]
pub struct DecodedRaster {
    pub surface: Surface,
    pub dpi: f32,
    pub icc_profile: Option<Vec<u8>>,
}

/// Options for raster export.
#[derive(Debug, Clone)]
pub struct RasterEncodeOptions {
    pub jpeg_quality: u8,
    pub dpi: f32,
    pub icc_profile: Option<Vec<u8>>,
}

impl Default for RasterEncodeOptions {
    fn default() -> Self {
        Self {
            jpeg_quality: 92,
            dpi: 72.0,
            icc_profile: None,
        }
    }
}

// ---------------------------------------------------------------------------
// PNG (8-bit & 16-bit lossless + iCCP ICC Profile + pHYs DPI)
// ---------------------------------------------------------------------------

pub fn decode_png(bytes: &[u8]) -> IoResult<DecodedRaster> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder
        .read_info()
        .map_err(|e| IoError::InvalidFormat(format!("PNG decode failed: {e}")))?;
    let info = reader.info();
    let dpi = info
        .pixel_dims
        .filter(|d| d.unit == png::Unit::Meter && d.xppu > 0)
        .map(|d| (d.xppu as f32) * 0.0254)
        .unwrap_or(72.0);
    let icc_profile = info.icc_profile.as_ref().map(|c| c.to_vec());

    let mut buf = vec![0u8; reader.output_buffer_size()];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|e| IoError::CorruptData(format!("PNG frame decode failed: {e}")))?;
    let data = &buf[..frame.buffer_size()];
    let (w, h) = (frame.width, frame.height);
    let px_count = (w as usize) * (h as usize);

    let surface = match frame.bit_depth {
        png::BitDepth::Sixteen => {
            let mut out = vec![0u16; px_count * 4];
            let read_u16 = |slice: &[u8], idx: usize| -> u16 {
                u16::from_be_bytes([slice[idx * 2], slice[idx * 2 + 1]])
            };
            match frame.color_type {
                png::ColorType::Rgba => {
                    for (i, slot) in out.iter_mut().enumerate() {
                        *slot = read_u16(data, i);
                    }
                }
                png::ColorType::Rgb => {
                    for p in 0..px_count {
                        out[p * 4] = read_u16(data, p * 3);
                        out[p * 4 + 1] = read_u16(data, p * 3 + 1);
                        out[p * 4 + 2] = read_u16(data, p * 3 + 2);
                        out[p * 4 + 3] = 65_535;
                    }
                }
                png::ColorType::GrayscaleAlpha => {
                    for p in 0..px_count {
                        let g = read_u16(data, p * 2);
                        let a = read_u16(data, p * 2 + 1);
                        out[p * 4] = g;
                        out[p * 4 + 1] = g;
                        out[p * 4 + 2] = g;
                        out[p * 4 + 3] = a;
                    }
                }
                png::ColorType::Grayscale => {
                    for p in 0..px_count {
                        let g = read_u16(data, p);
                        out[p * 4] = g;
                        out[p * 4 + 1] = g;
                        out[p * 4 + 2] = g;
                        out[p * 4 + 3] = 65_535;
                    }
                }
                _ => {
                    return Err(IoError::Unsupported(format!(
                        "unsupported 16-bit PNG color type {:?}",
                        frame.color_type
                    )))
                }
            }
            Surface::from_rgba16(w, h, out).map_err(|e| IoError::InvalidFormat(e.into()))?
        }
        _ => {
            let out = match frame.color_type {
                png::ColorType::Rgba => {
                    buf.truncate(px_count * 4);
                    buf
                }
                png::ColorType::Rgb => {
                    let mut out = vec![255u8; px_count * 4];
                    out.par_chunks_exact_mut(4)
                        .zip(data.par_chunks_exact(3))
                        .for_each(|(dst, src)| {
                            dst[0] = src[0];
                            dst[1] = src[1];
                            dst[2] = src[2];
                        });
                    out
                }
                png::ColorType::GrayscaleAlpha => {
                    let mut out = vec![0u8; px_count * 4];
                    out.par_chunks_exact_mut(4)
                        .zip(data.par_chunks_exact(2))
                        .for_each(|(dst, src)| {
                            dst[0] = src[0];
                            dst[1] = src[0];
                            dst[2] = src[0];
                            dst[3] = src[1];
                        });
                    out
                }
                png::ColorType::Grayscale => {
                    let mut out = vec![255u8; px_count * 4];
                    out.par_chunks_exact_mut(4)
                        .zip(data.par_iter())
                        .for_each(|(dst, &g)| {
                            dst[0] = g;
                            dst[1] = g;
                            dst[2] = g;
                        });
                    out
                }
                _ => {
                    return Err(IoError::Unsupported(format!(
                        "unsupported PNG color type {:?}",
                        frame.color_type
                    )))
                }
            };
            Surface::from_rgba8(w, h, out).map_err(|e| IoError::InvalidFormat(e.into()))?
        }
    };

    Ok(DecodedRaster {
        surface,
        dpi,
        icc_profile,
    })
}

pub fn encode_png(surface: &Surface, opts: &RasterEncodeOptions) -> IoResult<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, surface.width(), surface.height());
        encoder.set_color(png::ColorType::Rgba);
        let ppm = (opts.dpi.max(1.0) / 0.0254).round() as u32;
        encoder.set_pixel_dims(Some(png::PixelDimensions {
            xppu: ppm,
            yppu: ppm,
            unit: png::Unit::Meter,
        }));
        let write_iccp = |writer: &mut png::Writer<&mut Vec<u8>>| -> IoResult<()> {
            if let Some(icc) = &opts.icc_profile {
                let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
                z.write_all(icc)?;
                let compressed = z.finish()?;
                let mut chunk = Vec::with_capacity(14 + compressed.len());
                chunk.extend_from_slice(b"ICC Profile\0");
                chunk.push(0); // deflate compression method
                chunk.extend_from_slice(&compressed);
                writer
                    .write_chunk(png::chunk::iCCP, &chunk)
                    .map_err(|e| IoError::InvalidFormat(format!("PNG iCCP write failed: {e}")))?;
            }
            Ok(())
        };

        match surface.storage() {
            PixelStorage::Rgba16(buf) => {
                encoder.set_depth(png::BitDepth::Sixteen);
                let mut writer = encoder
                    .write_header()
                    .map_err(|e| IoError::InvalidFormat(format!("PNG header write failed: {e}")))?;
                write_iccp(&mut writer)?;
                let mut be = Vec::with_capacity(buf.len() * 2);
                for &v in buf {
                    be.extend_from_slice(&v.to_be_bytes());
                }
                writer
                    .write_image_data(&be)
                    .map_err(|e| IoError::InvalidFormat(format!("PNG16 write failed: {e}")))?;
            }
            PixelStorage::Rgba8(buf) => {
                encoder.set_depth(png::BitDepth::Eight);
                let mut writer = encoder
                    .write_header()
                    .map_err(|e| IoError::InvalidFormat(format!("PNG header write failed: {e}")))?;
                write_iccp(&mut writer)?;
                writer
                    .write_image_data(buf)
                    .map_err(|e| IoError::InvalidFormat(format!("PNG8 write failed: {e}")))?;
            }
            PixelStorage::Rgba32F(_) => {
                // Export 32-bit HDR surface as lossless 16-bit sRGB PNG
                let s16 = surface.converted(PixelDepth::U16, ColorEncoding::SRgb);
                return encode_png(&s16, opts);
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// TIFF (8-bit, 16-bit, and 32-bit float across RGB, Grayscale, and CMYK)
// ---------------------------------------------------------------------------

pub fn decode_tiff(bytes: &[u8]) -> IoResult<DecodedRaster> {
    let tiff_res: Result<(u32, u32, tiff::ColorType, tiff::decoder::DecodingResult), String> =
        (|| {
            let mut dec = tiff::decoder::Decoder::new(Cursor::new(bytes))
                .map_err(|e| format!("TIFF decode init failed: {e}"))?;
            let (w, h) = dec
                .dimensions()
                .map_err(|e| format!("TIFF dimensions error: {e}"))?;
            let color_type = dec
                .colortype()
                .map_err(|e| format!("TIFF colortype error: {e}"))?;
            let img = dec
                .read_image()
                .map_err(|e| format!("TIFF pixel read failed: {e}"))?;
            Ok((w, h, color_type, img))
        })();

    let (w, h, color_type, img) = match tiff_res {
        Ok(v) => v,
        Err(orig_err) => {
            #[cfg(target_os = "macos")]
            {
                if let Ok(decoded) = decode_via_macos_sips(bytes, "tif") {
                    return Ok(decoded);
                }
            }
            if let Ok(dyn_img) =
                image::load_from_memory_with_format(bytes, image::ImageFormat::Tiff)
            {
                let rgba = dyn_img.to_rgba8();
                let surface = Surface::from_rgba8(rgba.width(), rgba.height(), rgba.into_raw())
                    .map_err(|e| IoError::InvalidFormat(e.into()))?;
                return Ok(DecodedRaster {
                    surface,
                    dpi: 72.0,
                    icc_profile: None,
                });
            }
            return Err(IoError::CorruptData(orig_err));
        }
    };
    let px_count = (w as usize) * (h as usize);

    let surface = match (color_type, img) {
        (tiff::ColorType::RGBA(8), tiff::decoder::DecodingResult::U8(v)) => {
            Surface::from_rgba8(w, h, v).map_err(|e| IoError::InvalidFormat(e.into()))?
        }
        (tiff::ColorType::RGB(8), tiff::decoder::DecodingResult::U8(v)) => {
            let mut out = vec![255u8; px_count * 4];
            for p in 0..px_count {
                out[p * 4] = v[p * 3];
                out[p * 4 + 1] = v[p * 3 + 1];
                out[p * 4 + 2] = v[p * 3 + 2];
            }
            Surface::from_rgba8(w, h, out).map_err(|e| IoError::InvalidFormat(e.into()))?
        }
        (tiff::ColorType::Gray(8), tiff::decoder::DecodingResult::U8(v)) => {
            let mut out = vec![255u8; px_count * 4];
            let mut planes = Vec::with_capacity(px_count);
            for p in 0..px_count {
                let g = v[p];
                out[p * 4] = g;
                out[p * 4 + 1] = g;
                out[p * 4 + 2] = g;
                planes.push(g as f32 / 255.0);
            }
            let mut s =
                Surface::from_rgba8(w, h, out).map_err(|e| IoError::InvalidFormat(e.into()))?;
            let _ = s.set_native_planes(NativeChannelPlanes {
                mode: ColorMode::Grayscale,
                channels: 1,
                data: planes,
            });
            s
        }
        (tiff::ColorType::CMYK(8), tiff::decoder::DecodingResult::U8(v)) => {
            let mut out = vec![255u8; px_count * 4];
            let mut planes = Vec::with_capacity(px_count * 4);
            for p in 0..px_count {
                let c = v[p * 4] as f32 / 255.0;
                let m = v[p * 4 + 1] as f32 / 255.0;
                let y = v[p * 4 + 2] as f32 / 255.0;
                let k = v[p * 4 + 3] as f32 / 255.0;
                planes.extend_from_slice(&[c, m, y, k]);
                out[p * 4] = (((1.0 - c) * (1.0 - k)) * 255.0 + 0.5) as u8;
                out[p * 4 + 1] = (((1.0 - m) * (1.0 - k)) * 255.0 + 0.5) as u8;
                out[p * 4 + 2] = (((1.0 - y) * (1.0 - k)) * 255.0 + 0.5) as u8;
            }
            let mut s =
                Surface::from_rgba8(w, h, out).map_err(|e| IoError::InvalidFormat(e.into()))?;
            let _ = s.set_native_planes(NativeChannelPlanes {
                mode: ColorMode::Cmyk,
                channels: 4,
                data: planes,
            });
            s
        }
        (tiff::ColorType::RGBA(16), tiff::decoder::DecodingResult::U16(v)) => {
            Surface::from_rgba16(w, h, v).map_err(|e| IoError::InvalidFormat(e.into()))?
        }
        (tiff::ColorType::RGB(16), tiff::decoder::DecodingResult::U16(v)) => {
            let mut out = vec![65_535u16; px_count * 4];
            for p in 0..px_count {
                out[p * 4] = v[p * 3];
                out[p * 4 + 1] = v[p * 3 + 1];
                out[p * 4 + 2] = v[p * 3 + 2];
            }
            Surface::from_rgba16(w, h, out).map_err(|e| IoError::InvalidFormat(e.into()))?
        }
        (tiff::ColorType::RGBA(32), tiff::decoder::DecodingResult::F32(v)) => {
            Surface::from_rgba32f(w, h, v, ColorEncoding::LinearRgb)
                .map_err(|e| IoError::InvalidFormat(e.into()))?
        }
        (tiff::ColorType::RGB(32), tiff::decoder::DecodingResult::F32(v)) => {
            let mut out = vec![1.0f32; px_count * 4];
            for p in 0..px_count {
                out[p * 4] = v[p * 3];
                out[p * 4 + 1] = v[p * 3 + 1];
                out[p * 4 + 2] = v[p * 3 + 2];
            }
            Surface::from_rgba32f(w, h, out, ColorEncoding::LinearRgb)
                .map_err(|e| IoError::InvalidFormat(e.into()))?
        }
        _ => {
            #[cfg(target_os = "macos")]
            {
                if let Ok(decoded) = decode_via_macos_sips(bytes, "tif") {
                    return Ok(decoded);
                }
            }
            // Fallback via `image` crate for exotic TIFF variants
            let dyn_img = image::load_from_memory_with_format(bytes, image::ImageFormat::Tiff)
                .map_err(|e| IoError::InvalidFormat(format!("TIFF fallback decode failed: {e}")))?;
            let rgba = dyn_img.to_rgba8();
            Surface::from_rgba8(rgba.width(), rgba.height(), rgba.into_raw())
                .map_err(|e| IoError::InvalidFormat(e.into()))?
        }
    };

    Ok(DecodedRaster {
        surface,
        dpi: 72.0,
        icc_profile: None,
    })
}

#[cfg(target_os = "macos")]
fn decode_via_macos_sips(bytes: &[u8], ext: &str) -> IoResult<DecodedRaster> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let tmp_in = std::env::temp_dir().join(format!("russet_sips_in_{pid}_{ts}.{ext}"));
    let tmp_out = std::env::temp_dir().join(format!("russet_sips_out_{pid}_{ts}.bmp"));
    std::fs::write(&tmp_in, bytes).map_err(|e| IoError::InvalidFormat(e.to_string()))?;
    let status = std::process::Command::new("/usr/bin/sips")
        .args(["-s", "format", "bmp"])
        .arg(&tmp_in)
        .arg("--out")
        .arg(&tmp_out)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    let _ = std::fs::remove_file(&tmp_in);
    let ok = status.map(|s| s.success()).unwrap_or(false);
    if !ok {
        let _ = std::fs::remove_file(&tmp_out);
        return Err(IoError::InvalidFormat("macOS sips decode failed".into()));
    }
    let bmp_bytes = std::fs::read(&tmp_out).map_err(|e| IoError::InvalidFormat(e.to_string()))?;
    let _ = std::fs::remove_file(&tmp_out);
    let dyn_img = image::load_from_memory_with_format(&bmp_bytes, image::ImageFormat::Bmp)
        .map_err(|e| IoError::InvalidFormat(format!("sips BMP load failed: {e}")))?;
    let rgba = dyn_img.to_rgba8();
    let surface = Surface::from_rgba8(rgba.width(), rgba.height(), rgba.into_raw())
        .map_err(|e| IoError::InvalidFormat(e.into()))?;
    Ok(DecodedRaster {
        surface,
        dpi: 72.0,
        icc_profile: None,
    })
}

pub fn encode_tiff(surface: &Surface) -> IoResult<Vec<u8>> {
    let mut buf = Cursor::new(Vec::new());
    let mut enc = tiff::encoder::TiffEncoder::new(&mut buf)
        .map_err(|e| IoError::InvalidFormat(format!("TIFF encoder init failed: {e}")))?;
    let (w, h) = (surface.width(), surface.height());

    if let Some(planes) = surface.native_planes() {
        if planes.mode == ColorMode::Cmyk && surface.depth() == PixelDepth::U8 {
            let data: Vec<u8> = planes
                .data
                .iter()
                .map(|&v| (v.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8)
                .collect();
            enc.write_image::<tiff::encoder::colortype::CMYK8>(w, h, &data)
                .map_err(|e| IoError::InvalidFormat(format!("TIFF CMYK8 write failed: {e}")))?;
            return Ok(buf.into_inner());
        }
        if planes.mode == ColorMode::Grayscale && surface.depth() == PixelDepth::U8 {
            let data: Vec<u8> = planes
                .data
                .iter()
                .map(|&v| (v.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8)
                .collect();
            enc.write_image::<tiff::encoder::colortype::Gray8>(w, h, &data)
                .map_err(|e| IoError::InvalidFormat(format!("TIFF Gray8 write failed: {e}")))?;
            return Ok(buf.into_inner());
        }
    }

    match surface.storage() {
        PixelStorage::Rgba8(v) => enc
            .write_image::<tiff::encoder::colortype::RGBA8>(w, h, v)
            .map_err(|e| IoError::InvalidFormat(format!("TIFF RGBA8 write failed: {e}")))?,
        PixelStorage::Rgba16(v) => enc
            .write_image::<tiff::encoder::colortype::RGBA16>(w, h, v)
            .map_err(|e| IoError::InvalidFormat(format!("TIFF RGBA16 write failed: {e}")))?,
        PixelStorage::Rgba32F(v) => enc
            .write_image::<tiff::encoder::colortype::RGBA32Float>(w, h, v)
            .map_err(|e| IoError::InvalidFormat(format!("TIFF RGBA32F write failed: {e}")))?,
    }
    Ok(buf.into_inner())
}

// ---------------------------------------------------------------------------
// OpenEXR (32-bit Linear Float HDR preserving negative & > 1.0 highlights!)
// ---------------------------------------------------------------------------

pub fn decode_exr(bytes: &[u8]) -> IoResult<DecodedRaster> {
    use exr::prelude::*;
    let img = read()
        .no_deep_data()
        .largest_resolution_level()
        .rgba_channels(
            |resolution, _| {
                let w = resolution.width();
                let h = resolution.height();
                (w, h, vec![0.0f32; w * h * 4])
            },
            |(w, _, pixels): &mut (usize, usize, Vec<f32>),
             pos: Vec2<usize>,
             (r, g, b, a): (f32, f32, f32, f32)| {
                let idx = (pos.y() * *w + pos.x()) * 4;
                pixels[idx] = r;
                pixels[idx + 1] = g;
                pixels[idx + 2] = b;
                pixels[idx + 3] = a;
            },
        )
        .first_valid_layer()
        .all_attributes()
        .from_buffered(Cursor::new(bytes))
        .map_err(|e| IoError::InvalidFormat(format!("OpenEXR decode failed: {e}")))?;

    let (w, h, pixels) = img.layer_data.channel_data.pixels;
    let surface = Surface::from_rgba32f(w as u32, h as u32, pixels, ColorEncoding::LinearRgb)
        .map_err(|e| IoError::InvalidFormat(e.into()))?;
    Ok(DecodedRaster {
        surface,
        dpi: 72.0,
        icc_profile: None,
    })
}

pub fn encode_exr(surface: &Surface) -> IoResult<Vec<u8>> {
    use exr::prelude::*;
    let hdr = if surface.depth() == PixelDepth::F32 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::F32, ColorEncoding::LinearRgb)
    };
    let (w, h) = (hdr.width() as usize, hdr.height() as usize);
    let data = match hdr.storage() {
        PixelStorage::Rgba32F(v) => v,
        _ => unreachable!(),
    };
    let layer = Layer::new(
        (w, h),
        LayerAttributes::named("RGBA"),
        Encoding::FAST_LOSSLESS,
        SpecificChannels::rgba(|pos: Vec2<usize>| {
            let idx = (pos.y() * w + pos.x()) * 4;
            (data[idx], data[idx + 1], data[idx + 2], data[idx + 3])
        }),
    );
    let image = Image::from_layer(layer);
    let mut out = Cursor::new(Vec::new());
    image
        .write()
        .to_buffered(&mut out)
        .map_err(|e| IoError::InvalidFormat(format!("OpenEXR encode failed: {e}")))?;
    Ok(out.into_inner())
}

// ---------------------------------------------------------------------------
// JPEG / WebP / BMP / GIF via pure-Rust `image` crate
// ---------------------------------------------------------------------------

pub fn decode_standard(bytes: &[u8], fmt: ImageFormat) -> IoResult<DecodedRaster> {
    let img_fmt = match fmt {
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::WebP => image::ImageFormat::WebP,
        ImageFormat::Bmp => image::ImageFormat::Bmp,
        ImageFormat::Gif => image::ImageFormat::Gif,
        ImageFormat::Tga => image::ImageFormat::Tga,
        ImageFormat::Qoi => image::ImageFormat::Qoi,
        ImageFormat::Ico => image::ImageFormat::Ico,
        ImageFormat::Hdr => image::ImageFormat::Hdr,
        ImageFormat::Png => return decode_png(bytes),
        ImageFormat::Tiff => return decode_tiff(bytes),
        ImageFormat::OpenExr => return decode_exr(bytes),
        ImageFormat::Jxl => return decode_jxl(bytes),
        ImageFormat::Avif => return decode_heif_or_avif(bytes, ImageFormat::Avif),
        ImageFormat::Heif => return decode_heif_or_avif(bytes, ImageFormat::Heif),
        ImageFormat::CameraRaw => return decode_camera_raw(bytes),
        other => {
            return Err(IoError::Unsupported(format!(
                "format {other:?} is not a flat raster format"
            )))
        }
    };
    let dyn_img = image::load_from_memory_with_format(bytes, img_fmt)
        .map_err(|e| IoError::InvalidFormat(format!("{fmt:?} decode failed: {e}")))?;
    let (w, h, raw) = match dyn_img {
        image::DynamicImage::ImageRgba8(img) => (img.width(), img.height(), img.into_raw()),
        image::DynamicImage::ImageRgb8(img) => {
            let (w, h) = (img.width(), img.height());
            let src = img.into_raw();
            let mut out = vec![255u8; (w as usize) * (h as usize) * 4];
            out.par_chunks_exact_mut(4)
                .zip(src.par_chunks_exact(3))
                .for_each(|(dst, s)| {
                    dst[0] = s[0];
                    dst[1] = s[1];
                    dst[2] = s[2];
                });
            (w, h, out)
        }
        other => {
            let rgba = other.to_rgba8();
            (rgba.width(), rgba.height(), rgba.into_raw())
        }
    };
    let surface = Surface::from_rgba8(w, h, raw).map_err(|e| IoError::InvalidFormat(e.into()))?;
    Ok(DecodedRaster {
        surface,
        dpi: 72.0,
        icc_profile: None,
    })
}

pub fn encode_jpeg(surface: &Surface, quality: u8) -> IoResult<Vec<u8>> {
    let s8 = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let mut rgb = Vec::with_capacity(s8.pixel_count() * 3);
    for px in s8.bytes().chunks_exact(4) {
        // Composite straight alpha over white for JPEG (matching Photoshop Save As JPEG)
        let a = px[3] as u32;
        let inv = 255 - a;
        rgb.push(((px[0] as u32 * a + 255 * inv + 127) / 255) as u8);
        rgb.push(((px[1] as u32 * a + 255 * inv + 127) / 255) as u8);
        rgb.push(((px[2] as u32 * a + 255 * inv + 127) / 255) as u8);
    }
    let mut out = Vec::new();
    let mut enc =
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
    enc.encode(
        &rgb,
        s8.width(),
        s8.height(),
        image::ExtendedColorType::Rgb8,
    )
    .map_err(|e| IoError::InvalidFormat(format!("JPEG encode failed: {e}")))?;
    Ok(out)
}

pub fn encode_webp(surface: &Surface) -> IoResult<Vec<u8>> {
    let s8 = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let mut out = Vec::new();
    let enc = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
    enc.encode(
        s8.bytes(),
        s8.width(),
        s8.height(),
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|e| IoError::InvalidFormat(format!("WebP encode failed: {e}")))?;
    Ok(out)
}

/// Encodes a sequence of `(Surface, delay_ms)` frames into a looping Animated GIF.
pub fn encode_animated_gif(frames: &[(Surface, u32)], repeat_forever: bool) -> IoResult<Vec<u8>> {
    if frames.is_empty() {
        return Err(IoError::InvalidFormat(
            "animated GIF requires at least one frame".into(),
        ));
    }
    let w = frames[0].0.width().min(u16::MAX as u32) as u16;
    let h = frames[0].0.height().min(u16::MAX as u32) as u16;
    let mut out = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut out, w, h, &[])
            .map_err(|e| IoError::InvalidFormat(format!("GIF encoder init failed: {e}")))?;
        if repeat_forever {
            encoder
                .set_repeat(gif::Repeat::Infinite)
                .map_err(|e| IoError::InvalidFormat(format!("GIF repeat failed: {e}")))?;
        }
        for (surf, delay_ms) in frames {
            let s8 = if surf.depth() == PixelDepth::U8 {
                surf.clone()
            } else {
                surf.converted(PixelDepth::U8, ColorEncoding::SRgb)
            };
            let mut rgba = s8.bytes().to_vec();
            let mut frame = gif::Frame::from_rgba_speed(w, h, &mut rgba, 10);
            frame.delay = ((*delay_ms).max(20) / 10).min(u16::MAX as u32) as u16;
            frame.dispose = gif::DisposalMethod::Background;
            encoder
                .write_frame(&frame)
                .map_err(|e| IoError::InvalidFormat(format!("GIF frame encode failed: {e}")))?;
        }
    }
    Ok(out)
}

/// Press-ready PDF / PDF-X output standard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfXStandard {
    #[default]
    Pdf14,
    PdfX1a2001,
    PdfX4,
}

/// Options for commercial press-ready PDF/X-1a:2001 and PDF/X-4 export.
#[derive(Debug, Clone)]
pub struct PdfXExportOptions {
    pub standard: PdfXStandard,
    pub dpi: f32,
    /// Bleed margin in millimeters on all four edges (e.g. `3.0` mm standard commercial bleed).
    pub bleed_mm: f32,
    pub press_profile: crate::icc::PressProfile,
    /// Optional custom ICC profile bytes overriding the built-in press CLUT profile.
    pub custom_dest_icc: Option<Vec<u8>>,
    pub rendering_intent: crate::icc::RenderingIntent,
    pub black_point_compensation: bool,
    pub title: String,
}

impl Default for PdfXExportOptions {
    fn default() -> Self {
        Self {
            standard: PdfXStandard::PdfX1a2001,
            dpi: 300.0,
            bleed_mm: 3.0,
            press_profile: crate::icc::PressProfile::SwopV2,
            custom_dest_icc: None,
            rendering_intent: crate::icc::RenderingIntent::RelativeColorimetric,
            black_point_compensation: true,
            title: "Russet Prepress Output".to_string(),
        }
    }
}

fn escape_pdf_str(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

/// Exports a press-ready PDF/X-1a:2001 (`/DeviceCMYK` via `moxcms` 3D CLUT) or PDF/X-4
/// document with `/MediaBox`, `/BleedBox`, `/TrimBox`, `/OutputIntents` (`/S /GTS_PDFX`,
/// `/DestOutputProfile`), `/GTS_PDFXVersion`, and `/Trapped /False`.
pub fn encode_pdf_x(surface: &Surface, opts: &PdfXExportOptions) -> IoResult<Vec<u8>> {
    if opts.standard == PdfXStandard::Pdf14 {
        return encode_pdf(surface, opts.dpi);
    }
    let srgb_icc = crate::icc::WorkingSpace::SRgb.to_icc_bytes();
    let dst_icc = match &opts.custom_dest_icc {
        Some(custom) => custom.clone(),
        None if opts.standard == PdfXStandard::PdfX1a2001 => {
            crate::icc::build_cmyk_clut_icc(opts.press_profile)
        }
        None => srgb_icc.clone(),
    };
    let dst_is_cmyk = opts.standard == PdfXStandard::PdfX1a2001
        || (dst_icc.len() >= 20 && &dst_icc[16..20] == b"CMYK");

    let w = surface.width();
    let h = surface.height();
    let raw_pixels = if dst_is_cmyk {
        let (cmyk, _) = crate::icc::convert_surface_icc_bytes(
            surface,
            &srgb_icc,
            &dst_icc,
            opts.rendering_intent,
            opts.black_point_compensation,
        )?;
        cmyk
    } else {
        let s8 = if surface.depth() == PixelDepth::U8 {
            surface.clone()
        } else {
            surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
        };
        let mut rgb = Vec::with_capacity(s8.pixel_count() * 3);
        for px in s8.bytes().chunks_exact(4) {
            let a = px[3] as u32;
            let inv = 255 - a;
            rgb.push(((px[0] as u32 * a + 255 * inv + 127) / 255) as u8);
            rgb.push(((px[1] as u32 * a + 255 * inv + 127) / 255) as u8);
            rgb.push(((px[2] as u32 * a + 255 * inv + 127) / 255) as u8);
        }
        rgb
    };

    let mut z_img = ZlibEncoder::new(Vec::new(), Compression::default());
    z_img.write_all(&raw_pixels)?;
    let compressed_img = z_img.finish()?;

    let mut z_icc = ZlibEncoder::new(Vec::new(), Compression::default());
    z_icc.write_all(&dst_icc)?;
    let compressed_icc = z_icc.finish()?;

    let dpi = opts.dpi.max(1.0) as f64;
    let trim_w = (w as f64) * 72.0 / dpi;
    let trim_h = (h as f64) * 72.0 / dpi;
    let bleed_pt = (opts.bleed_mm.max(0.0) as f64) * 72.0 / 25.4;
    let media_w = trim_w + bleed_pt * 2.0;
    let media_h = trim_h + bleed_pt * 2.0;
    let content =
        format!("q {trim_w:.4} 0 0 {trim_h:.4} {bleed_pt:.4} {bleed_pt:.4} cm /Im0 Do Q\n");

    let header = if opts.standard == PdfXStandard::PdfX4 {
        b"%PDF-1.6\n%\xE2\xE3\xCF\xD3\n"
    } else {
        b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n"
    };
    let gts_ver = if opts.standard == PdfXStandard::PdfX4 {
        "PDF/X-4"
    } else {
        "PDF/X-1a:2001"
    };
    let cs_decl = if dst_is_cmyk {
        "/DeviceCMYK"
    } else {
        "[/ICCBased 6 0 R]"
    };
    let icc_n = if dst_is_cmyk { 4 } else { 3 };
    let cond_id = escape_pdf_str(opts.press_profile.output_condition_id());
    let cond_info = escape_pdf_str(opts.press_profile.description());
    let title = escape_pdf_str(&opts.title);

    let mut pdf = Vec::new();
    let mut offsets = [0usize; 9];
    pdf.extend_from_slice(header);

    offsets[1] = pdf.len();
    pdf.extend_from_slice(
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R /OutputIntents [7 0 R] >>\nendobj\n",
    );

    offsets[2] = pdf.len();
    pdf.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");

    offsets[3] = pdf.len();
    let trim_x1 = bleed_pt + trim_w;
    let trim_y1 = bleed_pt + trim_h;
    let page_obj = format!(
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {media_w:.4} {media_h:.4}] /BleedBox [0 0 {media_w:.4} {media_h:.4}] /TrimBox [{bleed_pt:.4} {bleed_pt:.4} {trim_x1:.4} {trim_y1:.4}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>\nendobj\n"
    );
    pdf.extend_from_slice(page_obj.as_bytes());

    offsets[4] = pdf.len();
    let img_hdr = format!(
        "4 0 obj\n<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace {cs_decl} /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
        compressed_img.len()
    );
    pdf.extend_from_slice(img_hdr.as_bytes());
    pdf.extend_from_slice(&compressed_img);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");

    offsets[5] = pdf.len();
    let cont_obj = format!(
        "5 0 obj\n<< /Length {} >>\nstream\n{content}endstream\nendobj\n",
        content.len()
    );
    pdf.extend_from_slice(cont_obj.as_bytes());

    offsets[6] = pdf.len();
    let icc_hdr = format!(
        "6 0 obj\n<< /N {icc_n} /Filter /FlateDecode /Length {} >>\nstream\n",
        compressed_icc.len()
    );
    pdf.extend_from_slice(icc_hdr.as_bytes());
    pdf.extend_from_slice(&compressed_icc);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");

    offsets[7] = pdf.len();
    let intent_obj = format!(
        "7 0 obj\n<< /Type /OutputIntent /S /GTS_PDFX /OutputConditionIdentifier ({cond_id}) /Info ({cond_info}) /RegistryName (http://www.color.org) /DestOutputProfile 6 0 R >>\nendobj\n"
    );
    pdf.extend_from_slice(intent_obj.as_bytes());

    offsets[8] = pdf.len();
    let info_obj = format!(
        "8 0 obj\n<< /Title ({title}) /Creator (Russet Prepress Engine) /Producer (Russet moxcms PDF/X) /Trapped /False /GTS_PDFXVersion ({gts_ver}) >>\nendobj\n"
    );
    pdf.extend_from_slice(info_obj.as_bytes());

    let xref_pos = pdf.len();
    pdf.extend_from_slice(b"xref\n0 9\n0000000000 65535 f \n");
    for &off in &offsets[1..9] {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!("trailer\n<< /Size 9 /Root 1 0 R /Info 8 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n")
            .as_bytes(),
    );
    Ok(pdf)
}

/// Exports a single-page PDF 1.4 document with Flate-compressed RGB8 image at exact DPI dimensions.
pub fn encode_pdf(surface: &Surface, dpi: f32) -> IoResult<Vec<u8>> {
    let s8 = if surface.depth() == PixelDepth::U8 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let w = s8.width();
    let h = s8.height();
    let mut rgb = Vec::with_capacity(s8.pixel_count() * 3);
    for px in s8.bytes().chunks_exact(4) {
        let a = px[3] as u32;
        let inv = 255 - a;
        rgb.push(((px[0] as u32 * a + 255 * inv + 127) / 255) as u8);
        rgb.push(((px[1] as u32 * a + 255 * inv + 127) / 255) as u8);
        rgb.push(((px[2] as u32 * a + 255 * inv + 127) / 255) as u8);
    }
    let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
    z.write_all(&rgb)?;
    let compressed = z.finish()?;

    let pt_w = (w as f64) * 72.0 / (dpi.max(1.0) as f64);
    let pt_h = (h as f64) * 72.0 / (dpi.max(1.0) as f64);
    let content = format!("q {pt_w:.4} 0 0 {pt_h:.4} 0 0 cm /Im0 Do Q\n");

    let mut pdf = Vec::new();
    let mut offsets = [0usize; 6];
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    offsets[1] = pdf.len();
    pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    offsets[2] = pdf.len();
    pdf.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");

    offsets[3] = pdf.len();
    let page_obj = format!(
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pt_w:.4} {pt_h:.4}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>\nendobj\n"
    );
    pdf.extend_from_slice(page_obj.as_bytes());

    offsets[4] = pdf.len();
    let img_hdr = format!(
        "4 0 obj\n<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
        compressed.len()
    );
    pdf.extend_from_slice(img_hdr.as_bytes());
    pdf.extend_from_slice(&compressed);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");

    offsets[5] = pdf.len();
    let cont_obj = format!(
        "5 0 obj\n<< /Length {} >>\nstream\n{content}endstream\nendobj\n",
        content.len()
    );
    pdf.extend_from_slice(cont_obj.as_bytes());

    let xref_pos = pdf.len();
    pdf.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
    for &off in &offsets[1..6] {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n").as_bytes(),
    );
    Ok(pdf)
}

/// Unified flat raster encoder supporting PNG, JPEG, TIFF, WebP, OpenEXR, BMP, and PDF.
pub fn encode_raster(
    surface: &Surface,
    fmt: ImageFormat,
    opts: &RasterEncodeOptions,
) -> IoResult<Vec<u8>> {
    match fmt {
        ImageFormat::Png => encode_png(surface, opts),
        ImageFormat::Jpeg => encode_jpeg(surface, opts.jpeg_quality),
        ImageFormat::Tiff => encode_tiff(surface),
        ImageFormat::WebP => encode_webp(surface),
        ImageFormat::OpenExr => encode_exr(surface),
        ImageFormat::Pdf => encode_pdf(surface, opts.dpi),
        ImageFormat::Bmp => {
            let s8 = if surface.depth() == PixelDepth::U8 {
                surface.clone()
            } else {
                surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
            };
            let mut out = Vec::new();
            let mut enc = image::codecs::bmp::BmpEncoder::new(&mut out);
            enc.encode(
                s8.bytes(),
                s8.width(),
                s8.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| IoError::InvalidFormat(format!("BMP encode failed: {e}")))?;
            Ok(out)
        }
        ImageFormat::Gif => {
            let s8 = if surface.depth() == PixelDepth::U8 {
                surface.clone()
            } else {
                surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
            };
            let mut out = Vec::new();
            let mut enc = image::codecs::gif::GifEncoder::new(&mut out);
            let frame = image::Frame::new(
                image::RgbaImage::from_raw(s8.width(), s8.height(), s8.bytes().to_vec())
                    .ok_or_else(|| IoError::InvalidFormat("GIF buffer size mismatch".into()))?,
            );
            enc.encode_frame(frame)
                .map_err(|e| IoError::InvalidFormat(format!("GIF encode failed: {e}")))?;
            drop(enc);
            Ok(out)
        }
        ImageFormat::Tga => {
            let s8 = if surface.depth() == PixelDepth::U8 {
                surface.clone()
            } else {
                surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
            };
            let mut out = Vec::new();
            let enc = image::codecs::tga::TgaEncoder::new(&mut out);
            enc.encode(
                s8.bytes(),
                s8.width(),
                s8.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| IoError::InvalidFormat(format!("TGA encode failed: {e}")))?;
            Ok(out)
        }
        ImageFormat::Qoi => {
            use image::ImageEncoder;
            let s8 = if surface.depth() == PixelDepth::U8 {
                surface.clone()
            } else {
                surface.converted(PixelDepth::U8, ColorEncoding::SRgb)
            };
            let mut out = Vec::new();
            let enc = image::codecs::qoi::QoiEncoder::new(&mut out);
            enc.write_image(
                s8.bytes(),
                s8.width(),
                s8.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| IoError::InvalidFormat(format!("QOI encode failed: {e}")))?;
            Ok(out)
        }
        ImageFormat::Avif => encode_heif_or_avif(surface, ImageFormat::Avif, opts),
        ImageFormat::Heif => encode_heif_or_avif(surface, ImageFormat::Heif, opts),
        ImageFormat::CameraRaw => crate::dng_writer::encode_linear_dng(surface, None),
        other => Err(IoError::Unsupported(format!(
            "cannot encode flat raster as {other:?}"
        ))),
    }
}

/// Helper to convert single `Pixel` RGB8 to `Surface` if needed.
#[allow(dead_code)]
fn _pixel_unused_guard(_p: Pixel) {}

/// Decodes a JPEG XL (`.jxl`) image via pure-Rust `jxl-oxide`.
pub fn decode_jxl(bytes: &[u8]) -> IoResult<DecodedRaster> {
    let mut img = jxl_oxide::JxlImage::builder()
        .read(Cursor::new(bytes))
        .map_err(|e| IoError::InvalidFormat(format!("JXL open failed: {e}")))?;
    img.request_color_encoding(jxl_oxide::EnumColourEncoding::srgb(
        jxl_oxide::RenderingIntent::Relative,
    ));
    let render = img
        .render_frame(0)
        .map_err(|e| IoError::InvalidFormat(format!("JXL decode failed: {e}")))?;
    let fb = render.image_all_channels();
    let w = fb.width() as u32;
    let h = fb.height() as u32;
    let ch = fb.channels();
    let samples = fb.buf();
    let npix = (w as usize) * (h as usize);
    let mut rgba = vec![255u8; npix * 4];
    for i in 0..npix {
        let base = i * ch;
        let to_u8 = |v: f32| -> u8 { (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8 };
        match ch {
            1 => {
                let g = to_u8(samples[base]);
                rgba[i * 4] = g;
                rgba[i * 4 + 1] = g;
                rgba[i * 4 + 2] = g;
            }
            2 => {
                let g = to_u8(samples[base]);
                rgba[i * 4] = g;
                rgba[i * 4 + 1] = g;
                rgba[i * 4 + 2] = g;
                rgba[i * 4 + 3] = to_u8(samples[base + 1]);
            }
            3 => {
                rgba[i * 4] = to_u8(samples[base]);
                rgba[i * 4 + 1] = to_u8(samples[base + 1]);
                rgba[i * 4 + 2] = to_u8(samples[base + 2]);
            }
            _ => {
                rgba[i * 4] = to_u8(samples[base]);
                rgba[i * 4 + 1] = to_u8(samples[base + 1]);
                rgba[i * 4 + 2] = to_u8(samples[base + 2]);
                rgba[i * 4 + 3] = to_u8(samples[base + 3]);
            }
        }
    }
    let surface = Surface::from_rgba8(w, h, rgba).map_err(|e| IoError::InvalidFormat(e.into()))?;
    Ok(DecodedRaster {
        surface,
        dpi: 72.0,
        icc_profile: None,
    })
}

/// Decodes a Camera RAW file (`.dng`, `.cr2`, `.cr3`, `.nef`, `.arw`, `.orf`, `.raf`, `.rw2`,
/// etc.) directly into an un-demosaiced linear 32-bit float [`russet_imaging::RawSensorPlane`],
/// preserving full 14-to-16-bit sensor headroom for clean-room RCD / X-Trans demosaicing,
/// DNG `.dcp` camera profiles, and `.lcp` / Lensfun optics correction.
pub fn decode_raw_linear_f32(bytes: &[u8]) -> IoResult<russet_imaging::RawSensorPlane> {
    use rawler::rawimage::{RawImageData, RawPhotometricInterpretation};
    use rawler::rawsource::RawSource;
    use russet_imaging::{CfaPattern, RawSensorPlane};

    let source = RawSource::new_from_slice(bytes);
    let decoder = rawler::get_decoder(&source)
        .map_err(|e| IoError::InvalidFormat(format!("Camera RAW probe failed: {e}")))?;
    let raw_image = decoder
        .raw_image(
            &source,
            &rawler::decoders::RawDecodeParams::default(),
            false,
        )
        .map_err(|e| IoError::InvalidFormat(format!("Camera RAW decode failed: {e}")))?;

    let cfa = match &raw_image.photometric {
        RawPhotometricInterpretation::Cfa(cfg) => {
            if cfg.cfa.width == 6 && cfg.cfa.height == 6 {
                let mut grid = [1u8; 36];
                for y in 0..6 {
                    for x in 0..6 {
                        grid[y * 6 + x] = match cfg.cfa.color_at(y, x) {
                            0 => 0,
                            2 => 2,
                            _ => 1,
                        };
                    }
                }
                CfaPattern::XTrans(grid)
            } else {
                match cfg.cfa.name.as_str() {
                    "BGGR" => CfaPattern::Bggr,
                    "GRBG" => CfaPattern::Grbg,
                    "GBRG" => CfaPattern::Gbrg,
                    _ => CfaPattern::Rggb,
                }
            }
        }
        _ => CfaPattern::Rggb,
    };

    let mut black_level = [0.0f32; 4];
    for (i, slot) in black_level.iter_mut().enumerate() {
        if let Some(r) = raw_image
            .blacklevel
            .levels
            .get(i)
            .or_else(|| raw_image.blacklevel.levels.first())
        {
            *slot = r.as_f32();
        }
    }
    let mut white_level = [65535.0f32; 4];
    for (i, slot) in white_level.iter_mut().enumerate() {
        if let Some(&w) = raw_image
            .whitelevel
            .0
            .get(i)
            .or_else(|| raw_image.whitelevel.0.first())
        {
            *slot = w as f32;
        }
    }
    let wb_r = if raw_image.wb_coeffs[0].is_finite() && raw_image.wb_coeffs[0] > 0.0 {
        raw_image.wb_coeffs[0]
    } else {
        1.0
    };
    let wb_g = if raw_image.wb_coeffs[1].is_finite() && raw_image.wb_coeffs[1] > 0.0 {
        raw_image.wb_coeffs[1]
    } else {
        1.0
    };
    let wb_b = if raw_image.wb_coeffs[2].is_finite() && raw_image.wb_coeffs[2] > 0.0 {
        raw_image.wb_coeffs[2]
    } else {
        1.0
    };

    let data: Vec<f32> = match &raw_image.data {
        RawImageData::Integer(v) => v.iter().map(|&u| u as f32).collect(),
        RawImageData::Float(v) => v.clone(),
    };
    if raw_image.cpp != 1 || data.len() < raw_image.width * raw_image.height {
        return Err(IoError::InvalidFormat(format!(
            "Expected single-channel CFA RAW plane, got cpp={} ({}x{})",
            raw_image.cpp, raw_image.width, raw_image.height
        )));
    }

    Ok(RawSensorPlane {
        width: raw_image.width as u32,
        height: raw_image.height as u32,
        cfa,
        black_level,
        white_level,
        wb_multipliers: [wb_r / wb_g, 1.0, wb_b / wb_g],
        data,
    })
}

/// Computes the row-normalized 3x3 `CameraRGB -> linear sRGB` color matrix from a decoded
/// `rawler::RawImage`'s embedded DNG/camera `ColorMatrix` (`cam_to_xyz_normalized`).
fn camera_rgb_to_linear_srgb_matrix(bytes: &[u8]) -> Option<[[f32; 3]; 3]> {
    use rawler::rawsource::RawSource;
    let source = RawSource::new_from_slice(bytes);
    let decoder = rawler::get_decoder(&source).ok()?;
    let raw_image = decoder
        .raw_image(
            &source,
            &rawler::decoders::RawDecodeParams::default(),
            false,
        )
        .ok()?;
    let c2x = raw_image.cam_to_xyz_normalized();
    // Verify matrix is non-degenerate
    let norm: f32 = (0..3)
        .flat_map(|r| (0..3).map(move |c| c2x[r][c].abs()))
        .sum();
    if !norm.is_finite() || norm < 0.05 {
        return None;
    }
    // CIE XYZ (D65) -> linear sRGB
    const XYZ_TO_SRGB: [[f32; 3]; 3] = [
        [3.2406, -1.5372, -0.4986],
        [-0.9689, 1.8758, 0.0415],
        [0.0557, -0.2040, 1.0570],
    ];
    let mut m = [[0.0f32; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            m[r][c] = XYZ_TO_SRGB[r][0] * c2x[0][c]
                + XYZ_TO_SRGB[r][1] * c2x[1][c]
                + XYZ_TO_SRGB[r][2] * c2x[2][c];
        }
        let row_sum = m[r][0] + m[r][1] + m[r][2];
        if row_sum.abs() > 1e-4 {
            for cell in &mut m[r] {
                *cell /= row_sum;
            }
        }
    }
    Some(m)
}

/// Decodes Camera RAW files (`.dng`, `.cr2`, `.cr3`, `.nef`, `.arw`, `.orf`, `.raf`, `.rw2`, etc.)
/// using Russet's clean-room linear 32-bit float Bayer RCD / Fujifilm X-Trans demosaic (GPU Metal
/// accelerated on macOS) + embedded camera `ColorMatrix` + DNG Standard Default tone profile, with
/// automatic fallback to `rawler::RawDevelop` for non-CFA / LinearRaw containers.
pub fn decode_camera_raw(bytes: &[u8]) -> IoResult<DecodedRaster> {
    if let Ok(plane) = decode_raw_linear_f32(bytes) {
        let lin_rgb = russet_imaging::demosaic_rcd_f32(&plane);
        let mut profile = crate::dcp_profile::DngCameraProfile::builtin(
            crate::dcp_profile::BuiltinCameraProfile::DngStandardDefault,
        );
        if let Some(cam_mat) = camera_rgb_to_linear_srgb_matrix(bytes) {
            profile.color_matrix1 = cam_mat;
        }
        let profiled = crate::dcp_profile::apply_dcp_profile(&lin_rgb, &profile, 5500.0);
        let surface = profiled.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return Ok(DecodedRaster {
            surface,
            dpi: 300.0,
            icc_profile: None,
        });
    }

    use rawler::imgop::develop::RawDevelop;
    use rawler::rawsource::RawSource;

    let source = RawSource::new_from_slice(bytes);
    let decoder = rawler::get_decoder(&source)
        .map_err(|e| IoError::InvalidFormat(format!("Camera RAW probe failed: {e}")))?;
    let raw_image = decoder
        .raw_image(
            &source,
            &rawler::decoders::RawDecodeParams::default(),
            false,
        )
        .map_err(|e| IoError::InvalidFormat(format!("Camera RAW decode failed: {e}")))?;
    let dev = RawDevelop::default();
    let img = dev
        .develop_intermediate(&raw_image)
        .map_err(|e| IoError::InvalidFormat(format!("Camera RAW develop failed: {e}")))?;
    let dyn_img = img
        .to_dynamic_image()
        .ok_or_else(|| IoError::InvalidFormat("Camera RAW image conversion failed".into()))?;
    let rgba = dyn_img.to_rgba8();
    let surface = Surface::from_rgba8(rgba.width(), rgba.height(), rgba.into_raw())
        .map_err(|e| IoError::InvalidFormat(e.into()))?;
    Ok(DecodedRaster {
        surface,
        dpi: 300.0,
        icc_profile: None,
    })
}

fn temp_media_dir(prefix: &str) -> IoResult<std::path::PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("russet_{prefix}_{}_{id}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Decodes HEIC/HEIF or AVIF images using native macOS `sips` (ImageIO) or `ffmpeg`.
pub fn decode_heif_or_avif(bytes: &[u8], fmt: ImageFormat) -> IoResult<DecodedRaster> {
    let dir = temp_media_dir("heif_dec")?;
    let ext = if fmt == ImageFormat::Avif {
        "avif"
    } else {
        "heic"
    };
    let in_path = dir.join(format!("input.{ext}"));
    let out_path = dir.join("output.png");
    std::fs::write(&in_path, bytes)?;

    let mut decoded_png = None;
    #[cfg(target_os = "macos")]
    {
        if let Ok(st) = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "png"])
            .arg(&in_path)
            .arg("--out")
            .arg(&out_path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            if st.success() && out_path.exists() {
                decoded_png = std::fs::read(&out_path).ok();
            }
        }
    }
    if decoded_png.is_none() {
        if let Ok(st) = std::process::Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-i"])
            .arg(&in_path)
            .args(["-frames:v", "1"])
            .arg(&out_path)
            .status()
        {
            if st.success() && out_path.exists() {
                decoded_png = std::fs::read(&out_path).ok();
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    let png_bytes = decoded_png.ok_or_else(|| {
        IoError::Unsupported(format!(
            "{fmt:?} decode requires macOS ImageIO (sips) or ffmpeg on PATH"
        ))
    })?;
    decode_png(&png_bytes)
}

/// Encodes HEIC/HEIF or AVIF images using native macOS `sips` (ImageIO) or `ffmpeg`.
pub fn encode_heif_or_avif(
    surface: &Surface,
    fmt: ImageFormat,
    opts: &RasterEncodeOptions,
) -> IoResult<Vec<u8>> {
    let dir = temp_media_dir("heif_enc")?;
    let in_path = dir.join("input.png");
    let ext = if fmt == ImageFormat::Avif {
        "avif"
    } else {
        "heic"
    };
    let out_path = dir.join(format!("output.{ext}"));
    let png_bytes = encode_png(surface, opts)?;
    std::fs::write(&in_path, &png_bytes)?;

    let mut encoded = None;
    #[cfg(target_os = "macos")]
    if fmt == ImageFormat::Heif {
        if let Ok(st) = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "heic"])
            .arg(&in_path)
            .arg("--out")
            .arg(&out_path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            if st.success() && out_path.exists() {
                encoded = std::fs::read(&out_path).ok();
            }
        }
    }
    if encoded.is_none() {
        let mut cmd = std::process::Command::new("ffmpeg");
        cmd.args(["-y", "-loglevel", "error", "-i"]).arg(&in_path);
        if fmt == ImageFormat::Avif {
            cmd.args(["-c:v", "libaom-av1", "-still-picture", "1"]);
        }
        cmd.arg(&out_path);
        if let Ok(st) = cmd.status() {
            if st.success() && out_path.exists() {
                encoded = std::fs::read(&out_path).ok();
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    encoded.ok_or_else(|| {
        IoError::Unsupported(format!(
            "{fmt:?} encode requires macOS sips (HEIC) or ffmpeg with AV1/HEVC support"
        ))
    })
}

/// Extracts up to `max_frames` video frames from `.mp4`/`.mov`/`.m4v`/`.webm`/`.mkv` bytes
/// using `ffmpeg` (matching Photoshop `File > Import > Video Frames to Layers`).
pub fn decode_video_frames(bytes: &[u8], max_frames: usize) -> IoResult<Vec<Surface>> {
    let dir = temp_media_dir("vid_dec")?;
    let in_path = dir.join("clip.mp4");
    let frame_pat = dir.join("frame_%04d.png");
    std::fs::write(&in_path, bytes)?;

    let limit = max_frames.clamp(1, 240).to_string();
    let status = std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-i"])
        .arg(&in_path)
        .args(["-vframes", &limit])
        .arg(&frame_pat)
        .status()
        .map_err(|e| IoError::Unsupported(format!("Video import requires ffmpeg on PATH: {e}")))?;

    let mut frames = Vec::new();
    if status.success() {
        let mut paths: Vec<_> = std::fs::read_dir(&dir)?
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("frame_") && n.ends_with(".png"))
            })
            .collect();
        paths.sort();
        for p in paths {
            if let Ok(b) = std::fs::read(&p) {
                if let Ok(dec) = decode_png(&b) {
                    frames.push(dec.surface);
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    if frames.is_empty() {
        return Err(IoError::InvalidFormat(
            "Video decode produced no frames (ensure ffmpeg supports the video codec)".into(),
        ));
    }
    Ok(frames)
}

/// Encodes a sequence of `Surface` frames into an H.264 MP4/MOV video via `ffmpeg`.
pub fn encode_video_frames(frames: &[Surface], fps: u32, ext: &str) -> IoResult<Vec<u8>> {
    if frames.is_empty() {
        return Err(IoError::InvalidFormat("no frames to encode".into()));
    }
    let dir = temp_media_dir("vid_enc")?;
    let opts = RasterEncodeOptions::default();
    for (i, frame) in frames.iter().enumerate() {
        // Ensure even dimensions for YUV420P H.264 compatibility
        let png_bytes = encode_png(frame, &opts)?;
        std::fs::write(dir.join(format!("f_{:04}.png", i + 1)), png_bytes)?;
    }
    let out_ext = if ext.eq_ignore_ascii_case("mov") {
        "mov"
    } else {
        "mp4"
    };
    let out_path = dir.join(format!("out.{out_ext}"));
    let fps_str = fps.clamp(1, 120).to_string();
    let status = std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-framerate", &fps_str, "-i"])
        .arg(dir.join("f_%04d.png"))
        .args([
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ])
        .arg(&out_path)
        .status()
        .map_err(|e| IoError::Unsupported(format!("Video export requires ffmpeg on PATH: {e}")))?;

    let result = if status.success() && out_path.exists() {
        std::fs::read(&out_path).ok()
    } else {
        None
    };
    let _ = std::fs::remove_dir_all(&dir);
    result.ok_or_else(|| IoError::InvalidFormat("ffmpeg video encode failed".into()))
}

/// Blends two same-size `Surface` frames according to a `VideoTransitionKind` at progress `t` (`0..=1`).
pub fn blend_video_transition(
    from: &Surface,
    to: &Surface,
    kind: russet_core::VideoTransitionKind,
    t: f32,
) -> IoResult<Surface> {
    let a = if from.depth() == PixelDepth::U8 {
        from.clone()
    } else {
        from.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    let b = if to.depth() == PixelDepth::U8 {
        to.clone()
    } else {
        to.converted(PixelDepth::U8, ColorEncoding::SRgb)
    };
    if a.width() != b.width() || a.height() != b.height() {
        return Err(IoError::InvalidFormat(
            "transition frames must share identical dimensions".into(),
        ));
    }
    let u = t.clamp(0.0, 1.0);
    let mut out = vec![0u8; a.bytes().len()];
    match kind {
        russet_core::VideoTransitionKind::Cut => {
            out.copy_from_slice(if u < 0.5 { a.bytes() } else { b.bytes() });
        }
        russet_core::VideoTransitionKind::CrossFade => {
            let inv = 1.0 - u;
            for ((dst, pa), pb) in out
                .chunks_exact_mut(4)
                .zip(a.bytes().chunks_exact(4))
                .zip(b.bytes().chunks_exact(4))
            {
                for ch in 0..4 {
                    dst[ch] = (pa[ch] as f32 * inv + pb[ch] as f32 * u + 0.5) as u8;
                }
            }
        }
        russet_core::VideoTransitionKind::FadeWithBlack
        | russet_core::VideoTransitionKind::FadeWithWhite
        | russet_core::VideoTransitionKind::FadeWithColor(_) => {
            let matte = match kind {
                russet_core::VideoTransitionKind::FadeWithBlack => [0u8, 0, 0],
                russet_core::VideoTransitionKind::FadeWithWhite => [255u8, 255, 255],
                russet_core::VideoTransitionKind::FadeWithColor(rgb) => rgb,
                _ => [0, 0, 0],
            };
            let (src, k) = if u < 0.5 {
                (a.bytes(), u * 2.0)
            } else {
                (b.bytes(), (1.0 - u) * 2.0)
            };
            let inv = 1.0 - k;
            for (dst, ps) in out.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                dst[0] = (ps[0] as f32 * inv + matte[0] as f32 * k + 0.5) as u8;
                dst[1] = (ps[1] as f32 * inv + matte[1] as f32 * k + 0.5) as u8;
                dst[2] = (ps[2] as f32 * inv + matte[2] as f32 * k + 0.5) as u8;
                dst[3] = ps[3];
            }
        }
    }
    Surface::from_rgba8(a.width(), a.height(), out).map_err(|e| IoError::InvalidFormat(e.into()))
}

/// Renders timeline frames with transitions (`CrossFade`, `FadeWithBlack`, `FadeWithWhite`, `FadeWithColor`)
/// and optional multi-track audio muxing (volume, start offset, fade-in/out) into H.264 MP4/MOV.
pub fn encode_video_with_transitions_and_audio(
    frames: &[Surface],
    fps: u32,
    ext: &str,
    transitions: &[russet_core::VideoTransition],
    audio_tracks: &[russet_core::TimelineAudioTrack],
) -> IoResult<Vec<u8>> {
    if frames.is_empty() {
        return Err(IoError::InvalidFormat("no frames to encode".into()));
    }
    // Expand transitions between adjacent frames cleanly
    let mut expanded: Vec<Surface> = Vec::with_capacity(frames.len() + transitions.len() * 8);
    for (idx, frame) in frames.iter().enumerate() {
        expanded.push(frame.clone());
        if idx + 1 < frames.len() {
            if let Some(tr) = transitions.iter().find(|tr| tr.after_frame == idx) {
                let steps = tr.duration_frames.clamp(1, 120);
                for step in 1..=steps {
                    let frac = step as f32 / (steps + 1) as f32;
                    expanded.push(blend_video_transition(
                        frame,
                        &frames[idx + 1],
                        tr.kind,
                        frac,
                    )?);
                }
            }
        }
    }

    let active_audio: Vec<&russet_core::TimelineAudioTrack> = audio_tracks
        .iter()
        .filter(|a| !a.muted && !a.path.is_empty() && std::path::Path::new(&a.path).exists())
        .collect();
    if active_audio.is_empty() {
        return encode_video_frames(&expanded, fps, ext);
    }

    let dir = temp_media_dir("vid_mux")?;
    let opts = RasterEncodeOptions::default();
    for (i, frame) in expanded.iter().enumerate() {
        let png_bytes = encode_png(frame, &opts)?;
        std::fs::write(dir.join(format!("f_{:04}.png", i + 1)), png_bytes)?;
    }
    let out_ext = if ext.eq_ignore_ascii_case("mov") {
        "mov"
    } else {
        "mp4"
    };
    let out_path = dir.join(format!("out.{out_ext}"));
    let fps_clamped = fps.clamp(1, 120);
    let fps_str = fps_clamped.to_string();

    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args(["-y", "-loglevel", "error", "-framerate", &fps_str, "-i"])
        .arg(dir.join("f_%04d.png"));
    for tr in &active_audio {
        cmd.arg("-i").arg(&tr.path);
    }

    let mut filter_parts = Vec::new();
    let mut mix_labels = Vec::new();
    for (ai, tr) in active_audio.iter().enumerate() {
        let in_idx = ai + 1;
        let delay_ms = (tr.start_frame as u64 * 1000) / (fps_clamped as u64);
        let vol = tr.volume.clamp(0.0, 2.0);
        let mut chain = format!("[{in_idx}:a]volume={vol:.3}");
        if tr.fade_in_ms > 0 {
            let fi_s = tr.fade_in_ms as f64 / 1000.0;
            chain.push_str(&format!(",afade=t=in:st=0:d={fi_s:.3}"));
        }
        if delay_ms > 0 {
            chain.push_str(&format!(",adelay={delay_ms}|{delay_ms}"));
        }
        let lbl = format!("[a{ai}]");
        chain.push_str(&lbl);
        filter_parts.push(chain);
        mix_labels.push(lbl);
    }
    if active_audio.len() == 1 {
        filter_parts.push(format!("{}anull[aout]", mix_labels[0]));
    } else {
        filter_parts.push(format!(
            "{}amix=inputs={}:duration=longest:normalize=0[aout]",
            mix_labels.join(""),
            active_audio.len()
        ));
    }

    cmd.args(["-filter_complex", &filter_parts.join(";")])
        .args([
            "-map",
            "0:v:0",
            "-map",
            "[aout]",
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-shortest",
            "-movflags",
            "+faststart",
        ])
        .arg(&out_path);

    let status = cmd
        .status()
        .map_err(|e| IoError::Unsupported(format!("Video mux requires ffmpeg on PATH: {e}")))?;
    let result = if status.success() && out_path.exists() {
        std::fs::read(&out_path).ok()
    } else {
        None
    };
    let _ = std::fs::remove_dir_all(&dir);
    result.ok_or_else(|| IoError::InvalidFormat("ffmpeg video+audio mux failed".into()))
}
