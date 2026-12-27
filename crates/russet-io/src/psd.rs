//! Adobe Photoshop PSD (v1) and PSB (v2 Large Document) Binary Reader & Writer.
//!
//! Supports:
//! - 8-bit (`U8`), 16-bit (`U16`), and 32-bit float HDR (`F32`)
//! - `RGB`, `Grayscale`, `CMYK`, and `Lab` color modes
//! - All 4 Photoshop channel compressions: Raw (`0`), PackBits RLE (`1`), ZIP (`2`), ZIP + Prediction (`3`)
//! - Full layer hierarchy (nested Pass-Through & Isolated groups via `lsct`), raster masks (channel `-2`),
//!   clipping masks, layer offsets, locks (`lspf`), Fill Opacity (`iOpa`), Knockout (`knko`),
//!   all 27 Photoshop Blend Modes, Blend If (`40`-byte Gray/R/G/B split sliders), UTF-16 `luni` names,
//!   Solid Fill (`SoCo`), and non-destructive Adjustment layers (`nvrt`, `blwh`, `brit`, `expA`, `vibA`,
//!   `phfl`, `post`, `thrs`)
//! - Image Resources: DPI (`1005`), Guides (`1032`), and embedded ICC Profile (`1039`)
//! - Full-compatibility merged composite image section.

use std::io::{Read, Write};
use std::sync::Arc;

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use russet_core::{
    AdjustmentSpec, AlphaChannel, Artboard, BlendIfBand, BlendIfChannel, BlendIfRange,
    BlendIfSettings, BlendMode, ChannelRestrictions, ColorEncoding, ColorMode, Document, Guide,
    Layer, LayerContent, LayerId, LayerKnockout, LayerLocks, LayerStyleSpec, NativeChannelPlanes,
    Pixel, PixelDepth, PixelStorage, Surface, TextLayerData, VectorFill, VectorMaskData,
    VectorPath, VectorShapeData, VectorStroke,
};

use crate::error::{IoError, IoResult};
use crate::psd_tags::{
    build_vector_mask, decode_lfx2, decode_psd_path_records, decode_soco_color, decode_sold,
    decode_tysh, decode_vmsk, decode_vstk, encode_lfx2, encode_psd_path_records, encode_sold,
    encode_tysh, encode_vmsk, encode_vstk, rasterize_non_raster_for_psd,
};

/// PSD file version selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PsdVersion {
    /// Classic Photoshop PSD (`version = 1`, max `30,000 × 30,000`).
    Psd,
    /// Large Document Format PSB (`version = 2`, 64-bit offsets, max `300,000 × 300,000`).
    Psb,
}

/// PSD channel compression mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PsdCompression {
    Raw = 0,
    PackBits = 1,
    Zip = 2,
    ZipPrediction = 3,
}

/// Options for writing a PSD/PSB file.
#[derive(Debug, Clone, Copy)]
pub struct PsdWriteOptions {
    pub version: PsdVersion,
    pub compression: PsdCompression,
}

impl Default for PsdWriteOptions {
    fn default() -> Self {
        Self {
            version: PsdVersion::Psd,
            compression: PsdCompression::PackBits,
        }
    }
}

// ---------------------------------------------------------------------------
// PackBits & ZIP (+ Horizontal Prediction) Channel Codecs
// ---------------------------------------------------------------------------

/// Encodes one scanline using Photoshop PackBits RLE (port of `PSDPackBits.swift`).
pub fn packbits_encode_row(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len() + src.len() / 128 + 2);
    let mut i = 0;
    while i < src.len() {
        let mut run = 1;
        while i + run < src.len() && run < 128 && src[i + run] == src[i] {
            run += 1;
        }
        if run >= 2 {
            out.push((1i32 - run as i32) as i8 as u8);
            out.push(src[i]);
            i += run;
        } else {
            let start = i;
            let mut len = 0;
            while i < src.len() && len < 128 {
                if i + 2 < src.len() && src[i] == src[i + 1] && src[i] == src[i + 2] {
                    break;
                }
                i += 1;
                len += 1;
            }
            out.push((len - 1) as u8);
            out.extend_from_slice(&src[start..start + len]);
        }
    }
    out
}

/// Decodes one PackBits-compressed scanline into `expected_len` bytes.
pub fn packbits_decode_row(src: &[u8], expected_len: usize) -> IoResult<Vec<u8>> {
    let mut out = Vec::with_capacity(expected_len);
    let mut i = 0;
    while i < src.len() && out.len() < expected_len {
        let header = src[i] as i8;
        i += 1;
        if header >= 0 {
            let count = (header as usize) + 1;
            if i + count > src.len() {
                return Err(IoError::CorruptData(
                    "PackBits literal run truncated".into(),
                ));
            }
            let take = count.min(expected_len - out.len());
            out.extend_from_slice(&src[i..i + take]);
            i += count;
        } else if header != -128 {
            let count = (1 - (header as i32)) as usize;
            if i >= src.len() {
                return Err(IoError::CorruptData("PackBits repeat byte missing".into()));
            }
            let val = src[i];
            i += 1;
            let take = count.min(expected_len - out.len());
            out.resize(out.len() + take, val);
        }
    }
    if out.len() < expected_len {
        out.resize(expected_len, 0);
    }
    Ok(out)
}

fn encode_channel_data(
    planar: &[u8],
    width: usize,
    height: usize,
    depth: PixelDepth,
    is_psb: bool,
    compression: PsdCompression,
) -> IoResult<Vec<u8>> {
    let bps = match depth {
        PixelDepth::U8 => 1usize,
        PixelDepth::U16 => 2usize,
        PixelDepth::F32 => 4usize,
    };
    let row_bytes = width * bps;
    let mut out = Vec::new();
    out.extend_from_slice(&(compression as u16).to_be_bytes());
    if width == 0 || height == 0 {
        return Ok(out);
    }

    match compression {
        PsdCompression::Raw => {
            out.extend_from_slice(planar);
        }
        PsdCompression::PackBits => {
            let mut rows = Vec::with_capacity(height);
            let mut total_payload = 0usize;
            for y in 0..height {
                let r = packbits_encode_row(&planar[y * row_bytes..(y + 1) * row_bytes]);
                total_payload += r.len();
                rows.push(r);
            }
            if is_psb {
                for r in &rows {
                    out.extend_from_slice(&(r.len() as u32).to_be_bytes());
                }
            } else {
                for r in &rows {
                    let len16 = u16::try_from(r.len()).map_err(|_| {
                        IoError::Unsupported("PackBits row exceeds u16; use PSB or ZIP".into())
                    })?;
                    out.extend_from_slice(&len16.to_be_bytes());
                }
            }
            out.reserve(total_payload);
            for r in rows {
                out.extend_from_slice(&r);
            }
        }
        PsdCompression::Zip => {
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
            enc.write_all(planar)?;
            out.extend_from_slice(&enc.finish()?);
        }
        PsdCompression::ZipPrediction => {
            let mut pred = vec![0u8; planar.len()];
            for y in 0..height {
                let srow = &planar[y * row_bytes..(y + 1) * row_bytes];
                let drow = &mut pred[y * row_bytes..(y + 1) * row_bytes];
                match depth {
                    PixelDepth::U8 => {
                        drow[0] = srow[0];
                        for x in 1..width {
                            drow[x] = srow[x].wrapping_sub(srow[x - 1]);
                        }
                    }
                    PixelDepth::U16 => {
                        drow[0] = srow[0];
                        drow[1] = srow[1];
                        let mut prev = u16::from_be_bytes([srow[0], srow[1]]);
                        for x in 1..width {
                            let cur = u16::from_be_bytes([srow[x * 2], srow[x * 2 + 1]]);
                            let diff = cur.wrapping_sub(prev).to_be_bytes();
                            drow[x * 2] = diff[0];
                            drow[x * 2 + 1] = diff[1];
                            prev = cur;
                        }
                    }
                    PixelDepth::F32 => {
                        // Photoshop 32-bit ZIP prediction: split each row into 4 byte-planes, then delta
                        let mut planes = vec![0u8; row_bytes];
                        for x in 0..width {
                            for b in 0..4 {
                                planes[b * width + x] = srow[x * 4 + b];
                            }
                        }
                        drow[0] = planes[0];
                        for i in 1..row_bytes {
                            drow[i] = planes[i].wrapping_sub(planes[i - 1]);
                        }
                    }
                }
            }
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
            enc.write_all(&pred)?;
            out.extend_from_slice(&enc.finish()?);
        }
    }
    Ok(out)
}

fn decode_channel_data(
    raw: &[u8],
    width: usize,
    height: usize,
    depth: PixelDepth,
    is_psb: bool,
) -> IoResult<Vec<u8>> {
    let bps = match depth {
        PixelDepth::U8 => 1usize,
        PixelDepth::U16 => 2usize,
        PixelDepth::F32 => 4usize,
    };
    let row_bytes = width * bps;
    let total_bytes = row_bytes * height;
    if total_bytes == 0 {
        return Ok(Vec::new());
    }
    if raw.len() < 2 {
        return Err(IoError::CorruptData(
            "PSD channel compression header missing".into(),
        ));
    }
    let comp = u16::from_be_bytes([raw[0], raw[1]]);
    let body = &raw[2..];
    match comp {
        0 => {
            if body.len() < total_bytes {
                return Err(IoError::CorruptData("PSD raw channel truncated".into()));
            }
            Ok(body[..total_bytes].to_vec())
        }
        1 => {
            let count_size = if is_psb { 4 } else { 2 };
            let counts_bytes = height * count_size;
            if body.len() < counts_bytes {
                return Err(IoError::CorruptData(
                    "PSD PackBits row table truncated".into(),
                ));
            }
            let mut row_lens = Vec::with_capacity(height);
            for y in 0..height {
                let off = y * count_size;
                let len = if is_psb {
                    u32::from_be_bytes([body[off], body[off + 1], body[off + 2], body[off + 3]])
                        as usize
                } else {
                    u16::from_be_bytes([body[off], body[off + 1]]) as usize
                };
                row_lens.push(len);
            }
            let mut pos = counts_bytes;
            let mut out = Vec::with_capacity(total_bytes);
            for len in row_lens {
                if pos + len > body.len() {
                    return Err(IoError::CorruptData(
                        "PSD PackBits scanline truncated".into(),
                    ));
                }
                let decoded = packbits_decode_row(&body[pos..pos + len], row_bytes)?;
                out.extend_from_slice(&decoded);
                pos += len;
            }
            Ok(out)
        }
        2 => {
            let mut dec = ZlibDecoder::new(body);
            let mut out = Vec::with_capacity(total_bytes);
            dec.read_to_end(&mut out)?;
            if out.len() < total_bytes {
                out.resize(total_bytes, 0);
            }
            out.truncate(total_bytes);
            Ok(out)
        }
        3 => {
            let mut dec = ZlibDecoder::new(body);
            let mut pred = Vec::with_capacity(total_bytes);
            dec.read_to_end(&mut pred)?;
            if pred.len() < total_bytes {
                pred.resize(total_bytes, 0);
            }
            let mut out = vec![0u8; total_bytes];
            for y in 0..height {
                let srow = &pred[y * row_bytes..(y + 1) * row_bytes];
                let drow = &mut out[y * row_bytes..(y + 1) * row_bytes];
                match depth {
                    PixelDepth::U8 => {
                        drow[0] = srow[0];
                        for x in 1..width {
                            drow[x] = drow[x - 1].wrapping_add(srow[x]);
                        }
                    }
                    PixelDepth::U16 => {
                        let mut acc = u16::from_be_bytes([srow[0], srow[1]]);
                        let b0 = acc.to_be_bytes();
                        drow[0] = b0[0];
                        drow[1] = b0[1];
                        for x in 1..width {
                            let diff = u16::from_be_bytes([srow[x * 2], srow[x * 2 + 1]]);
                            acc = acc.wrapping_add(diff);
                            let be = acc.to_be_bytes();
                            drow[x * 2] = be[0];
                            drow[x * 2 + 1] = be[1];
                        }
                    }
                    PixelDepth::F32 => {
                        let mut planes = vec![0u8; row_bytes];
                        planes[0] = srow[0];
                        for i in 1..row_bytes {
                            planes[i] = planes[i - 1].wrapping_add(srow[i]);
                        }
                        for x in 0..width {
                            for b in 0..4 {
                                drow[x * 4 + b] = planes[b * width + x];
                            }
                        }
                    }
                }
            }
            Ok(out)
        }
        other => Err(IoError::Unsupported(format!(
            "unsupported PSD compression mode {other}"
        ))),
    }
}

// ---------------------------------------------------------------------------
// Binary Cursor Reader Helper
// ---------------------------------------------------------------------------

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn read_bytes(&mut self, n: usize) -> IoResult<&'a [u8]> {
        if self.pos + n > self.buf.len() {
            return Err(IoError::CorruptData(format!(
                "unexpected EOF at {} (need {n}, have {})",
                self.pos,
                self.remaining()
            )));
        }
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn read_u8(&mut self) -> IoResult<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u16(&mut self) -> IoResult<u16> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn read_i16(&mut self) -> IoResult<i16> {
        Ok(self.read_u16()? as i16)
    }

    fn read_u32(&mut self) -> IoResult<u32> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i32(&mut self) -> IoResult<i32> {
        Ok(self.read_u32()? as i32)
    }

    fn read_u64(&mut self) -> IoResult<u64> {
        let b = self.read_bytes(8)?;
        Ok(u64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_len(&mut self, is_psb: bool) -> IoResult<usize> {
        if is_psb {
            usize::try_from(self.read_u64()?)
                .map_err(|_| IoError::CorruptData("PSB 64-bit length overflow".into()))
        } else {
            Ok(self.read_u32()? as usize)
        }
    }

    fn skip(&mut self, n: usize) -> IoResult<()> {
        let _ = self.read_bytes(n)?;
        Ok(())
    }
}

fn push_len(out: &mut Vec<u8>, len: usize, is_psb: bool) -> IoResult<()> {
    if is_psb {
        out.extend_from_slice(&(len as u64).to_be_bytes());
    } else {
        let l32 = u32::try_from(len)
            .map_err(|_| IoError::Unsupported("PSD section exceeds 4 GiB; use PSB".into()))?;
        out.extend_from_slice(&l32.to_be_bytes());
    }
    Ok(())
}

fn is_psb_64bit_tag(key: &[u8; 4]) -> bool {
    matches!(
        key,
        b"LMsk"
            | b"Lr16"
            | b"Lr32"
            | b"Layr"
            | b"Mt16"
            | b"Mt32"
            | b"Mtrn"
            | b"Alph"
            | b"FMsk"
            | b"lnk2"
            | b"lnkD"
            | b"lnkE"
            | b"FEid"
            | b"FXid"
            | b"PxSD"
            | b"PxSc"
    )
}

/// Extracts a big-endian `f64` following a 4-byte descriptor key + `"doub"` marker inside a raw
/// Photoshop ActionDescriptor (used for `artb` `artboardRect` `Top `, `Left`, `Btom`, `Rght`).
fn extract_desc_double(data: &[u8], key: &[u8; 4]) -> Option<f64> {
    let mut needle = [0u8; 8];
    needle[0..4].copy_from_slice(key);
    needle[4..8].copy_from_slice(b"doub");
    let pos = data.windows(8).position(|w| w == needle)?;
    let off = pos + 8;
    if off + 8 <= data.len() {
        Some(f64::from_be_bytes([
            data[off],
            data[off + 1],
            data[off + 2],
            data[off + 3],
            data[off + 4],
            data[off + 5],
            data[off + 6],
            data[off + 7],
        ]))
    } else {
        None
    }
}

/// Decodes a Photoshop `artb` (Artboard) tagged block into `(x, y, width, height, background)`.
fn decode_artb_rect(data: &[u8]) -> Option<(i32, i32, u32, u32, Pixel)> {
    let top = extract_desc_double(data, b"Top ")?;
    let left = extract_desc_double(data, b"Left")?;
    let btom = extract_desc_double(data, b"Btom")?;
    let rght = extract_desc_double(data, b"Rght")?;
    let x = left.round() as i32;
    let y = top.round() as i32;
    let w = (rght - left).round().max(1.0) as u32;
    let h = (btom - top).round().max(1.0) as u32;
    let r = extract_desc_double(data, b"Rd  ").map_or(1.0, |v| (v / 255.0).clamp(0.0, 1.0)) as f32;
    let g = extract_desc_double(data, b"Grn ").map_or(1.0, |v| (v / 255.0).clamp(0.0, 1.0)) as f32;
    let b = extract_desc_double(data, b"Bl  ").map_or(1.0, |v| (v / 255.0).clamp(0.0, 1.0)) as f32;
    Some((x, y, w, h, Pixel::new(r, g, b, 1.0)))
}

/// Decodes PSD Image Resource `1006` (Pascal alpha channel names).
fn decode_res_1006_names(data: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        let len = data[pos] as usize;
        pos += 1;
        if pos + len > data.len() {
            break;
        }
        out.push(String::from_utf8_lossy(&data[pos..pos + len]).into_owned());
        pos += len;
    }
    out
}

/// Decodes PSD Image Resource `1045` (Unicode UTF-16BE alpha channel names).
fn decode_res_1045_names(data: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 4 <= data.len() {
        let n_chars =
            u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
        pos += 4;
        if pos + n_chars * 2 > data.len() {
            break;
        }
        let mut units: Vec<u16> = data[pos..pos + n_chars * 2]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        while units.last() == Some(&0) {
            units.pop();
        }
        out.push(String::from_utf16_lossy(&units));
        pos += n_chars * 2;
    }
    out
}

/// Decodes PSD Image Resource `1077` (DisplayInfo v2) or `1007` (DisplayInfo v1) channel display
/// metadata as `(is_spot, color, opacity_0_to_1)`.
fn decode_display_info(res_id: u16, data: &[u8]) -> Vec<(bool, Pixel, f32)> {
    let mut out = Vec::new();
    let (mut pos, rec_len) = if res_id == 1077 && data.len() >= 4 {
        (4usize, 13usize)
    } else {
        (0usize, 14usize)
    };
    while pos + rec_len <= data.len() {
        let cs = u16::from_be_bytes([data[pos], data[pos + 1]]);
        let c0 = u16::from_be_bytes([data[pos + 2], data[pos + 3]]);
        let c1 = u16::from_be_bytes([data[pos + 4], data[pos + 5]]);
        let c2 = u16::from_be_bytes([data[pos + 6], data[pos + 7]]);
        let op_u16 = u16::from_be_bytes([data[pos + 10], data[pos + 11]]);
        let kind = data[pos + 12];
        let color = if cs == 0 {
            Pixel::new(
                c0 as f32 / 65_535.0,
                c1 as f32 / 65_535.0,
                c2 as f32 / 65_535.0,
                1.0,
            )
        } else {
            Pixel::new(1.0, 0.0, 0.0, 1.0)
        };
        let opacity = (op_u16.min(100) as f32) / 100.0;
        let is_spot = kind == 2;
        out.push((is_spot, color, opacity));
        pos += rec_len;
    }
    out
}

/// Decodes a single raw scalar plane into a grayscale RGBA `Surface`.
fn scalar_plane_to_surface(
    plane: &[u8],
    width: u32,
    height: u32,
    depth: PixelDepth,
    encoding: ColorEncoding,
) -> Surface {
    let mut surf = Surface::new_with_depth(width, height, depth, encoding);
    let w = width as usize;
    let h = height as usize;
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            let v = match depth {
                PixelDepth::U8 => plane.get(idx).copied().unwrap_or(255) as f32 / 255.0,
                PixelDepth::U16 => plane
                    .get(idx * 2..idx * 2 + 2)
                    .map_or(1.0, |s| u16::from_be_bytes([s[0], s[1]]) as f32 / 65_535.0),
                PixelDepth::F32 => plane
                    .get(idx * 4..idx * 4 + 4)
                    .map_or(1.0, |s| f32::from_be_bytes([s[0], s[1], s[2], s[3]])),
            };
            surf.set_pixel_f32(x as u32, y as u32, Pixel::new(v, v, v, 1.0));
        }
    }
    surf
}

// ---------------------------------------------------------------------------
// Surface <-> Planar Channel Conversion (RGB / Gray / CMYK / Lab across U8/U16/F32)
// ---------------------------------------------------------------------------

fn color_mode_to_psd(mode: ColorMode) -> u16 {
    match mode {
        ColorMode::Bitmap => 0,
        ColorMode::Grayscale => 1,
        ColorMode::Indexed => 2,
        ColorMode::Rgb => 3,
        ColorMode::Cmyk => 4,
        ColorMode::Multichannel => 7,
        ColorMode::Duotone => 8,
        ColorMode::Lab => 9,
    }
}

fn psd_to_color_mode(v: u16) -> IoResult<ColorMode> {
    match v {
        0 => Ok(ColorMode::Bitmap),
        1 => Ok(ColorMode::Grayscale),
        2 => Ok(ColorMode::Indexed),
        3 => Ok(ColorMode::Rgb),
        4 => Ok(ColorMode::Cmyk),
        7 => Ok(ColorMode::Multichannel),
        8 => Ok(ColorMode::Duotone),
        9 => Ok(ColorMode::Lab),
        other => Err(IoError::Unsupported(format!(
            "unsupported PSD color mode {other}"
        ))),
    }
}

fn extract_surface_planes(
    surface: &Surface,
    mode: ColorMode,
    depth: PixelDepth,
) -> Vec<(i16, Vec<u8>)> {
    let n = surface.pixel_count();
    let s = if surface.depth() == depth {
        surface.clone()
    } else {
        let enc = if depth == PixelDepth::F32 {
            ColorEncoding::LinearRgb
        } else {
            ColorEncoding::SRgb
        };
        surface.converted(depth, enc)
    };

    let push_sample = |dst: &mut Vec<u8>, v_f32: f32, depth: PixelDepth| match depth {
        PixelDepth::U8 => dst.push((v_f32.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8),
        PixelDepth::U16 => {
            let u = (v_f32.clamp(0.0, 1.0) * 65_535.0 + 0.5).floor() as u16;
            dst.extend_from_slice(&u.to_be_bytes());
        }
        PixelDepth::F32 => dst.extend_from_slice(&v_f32.to_be_bytes()),
    };

    // Fast lossless path for RGB
    if mode == ColorMode::Rgb {
        let bps = match depth {
            PixelDepth::U8 => 1,
            PixelDepth::U16 => 2,
            PixelDepth::F32 => 4,
        };
        let mut r = Vec::with_capacity(n * bps);
        let mut g = Vec::with_capacity(n * bps);
        let mut b = Vec::with_capacity(n * bps);
        let mut a = Vec::with_capacity(n * bps);
        match s.storage() {
            PixelStorage::Rgba8(v) => {
                for px in v.chunks_exact(4) {
                    r.push(px[0]);
                    g.push(px[1]);
                    b.push(px[2]);
                    a.push(px[3]);
                }
            }
            PixelStorage::Rgba16(v) => {
                for px in v.chunks_exact(4) {
                    r.extend_from_slice(&px[0].to_be_bytes());
                    g.extend_from_slice(&px[1].to_be_bytes());
                    b.extend_from_slice(&px[2].to_be_bytes());
                    a.extend_from_slice(&px[3].to_be_bytes());
                }
            }
            PixelStorage::Rgba32F(v) => {
                for px in v.chunks_exact(4) {
                    r.extend_from_slice(&px[0].to_be_bytes());
                    g.extend_from_slice(&px[1].to_be_bytes());
                    b.extend_from_slice(&px[2].to_be_bytes());
                    a.extend_from_slice(&px[3].to_be_bytes());
                }
            }
        }
        return vec![(-1, a), (0, r), (1, g), (2, b)];
    }

    // Non-RGB native color modes (Grayscale / CMYK / Lab)
    let mut alpha = Vec::new();
    for y in 0..s.height() {
        for x in 0..s.width() {
            push_sample(&mut alpha, s.get_pixel_f32(x, y).a, depth);
        }
    }

    match mode {
        ColorMode::Grayscale | ColorMode::Duotone | ColorMode::Indexed | ColorMode::Bitmap => {
            let mut gray = Vec::new();
            if let Some(p) = s.native_planes().filter(|p| p.mode == ColorMode::Grayscale) {
                for &v in &p.data {
                    push_sample(&mut gray, v, depth);
                }
            } else {
                for y in 0..s.height() {
                    for x in 0..s.width() {
                        let px = s.get_pixel_f32(x, y);
                        let l = 0.299 * px.r + 0.587 * px.g + 0.114 * px.b;
                        push_sample(&mut gray, l, depth);
                    }
                }
            }
            vec![(-1, alpha), (0, gray)]
        }
        ColorMode::Cmyk => {
            let (mut c_p, mut m_p, mut y_p, mut k_p) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            if let Some(p) = s.native_planes().filter(|p| p.mode == ColorMode::Cmyk) {
                for ch in p.data.chunks_exact(4) {
                    // Photoshop PSD stores inverted CMYK (0 = full ink, max = 0% ink)
                    push_sample(&mut c_p, 1.0 - ch[0], depth);
                    push_sample(&mut m_p, 1.0 - ch[1], depth);
                    push_sample(&mut y_p, 1.0 - ch[2], depth);
                    push_sample(&mut k_p, 1.0 - ch[3], depth);
                }
            } else {
                for y in 0..s.height() {
                    for x in 0..s.width() {
                        let px = s.get_pixel_f32(x, y);
                        let k = 1.0 - px.r.max(px.g.max(px.b));
                        let inv_k = (1.0 - k).max(1e-6);
                        let c = (1.0 - px.r - k) / inv_k;
                        let m = (1.0 - px.g - k) / inv_k;
                        let yy = (1.0 - px.b - k) / inv_k;
                        push_sample(&mut c_p, 1.0 - c, depth);
                        push_sample(&mut m_p, 1.0 - m, depth);
                        push_sample(&mut y_p, 1.0 - yy, depth);
                        push_sample(&mut k_p, 1.0 - k, depth);
                    }
                }
            }
            vec![(-1, alpha), (0, c_p), (1, m_p), (2, y_p), (3, k_p)]
        }
        ColorMode::Lab => {
            let (mut l_p, mut a_p, mut b_p) = (Vec::new(), Vec::new(), Vec::new());
            if let Some(p) = s.native_planes().filter(|p| p.mode == ColorMode::Lab) {
                for ch in p.data.chunks_exact(3) {
                    push_sample(&mut l_p, ch[0], depth);
                    push_sample(&mut a_p, ch[1], depth);
                    push_sample(&mut b_p, ch[2], depth);
                }
            } else {
                for y in 0..s.height() {
                    for x in 0..s.width() {
                        let px = s.get_pixel_f32(x, y);
                        let (l, aa, bb) = rgb_to_lab_unit(px.r, px.g, px.b);
                        push_sample(&mut l_p, l, depth);
                        push_sample(&mut a_p, aa, depth);
                        push_sample(&mut b_p, bb, depth);
                    }
                }
            }
            vec![(-1, alpha), (0, l_p), (1, a_p), (2, b_p)]
        }
        ColorMode::Rgb | ColorMode::Multichannel => {
            let (mut r_p, mut g_p, mut b_p) = (Vec::new(), Vec::new(), Vec::new());
            for y in 0..s.height() {
                for x in 0..s.width() {
                    let px = s.get_pixel_f32(x, y);
                    push_sample(&mut r_p, px.r, depth);
                    push_sample(&mut g_p, px.g, depth);
                    push_sample(&mut b_p, px.b, depth);
                }
            }
            vec![(-1, alpha), (0, r_p), (1, g_p), (2, b_p)]
        }
    }
}

fn assemble_surface_from_planes(
    w: u32,
    h: u32,
    mode: ColorMode,
    depth: PixelDepth,
    planes: &std::collections::HashMap<i16, Vec<u8>>,
) -> IoResult<Surface> {
    let n = (w as usize) * (h as usize);
    let read_f32 = |buf: Option<&Vec<u8>>, idx: usize, default: f32| -> f32 {
        let Some(b) = buf else { return default };
        match depth {
            PixelDepth::U8 => b.get(idx).map_or(default, |&v| v as f32 / 255.0),
            PixelDepth::U16 => {
                let off = idx * 2;
                if off + 1 < b.len() {
                    u16::from_be_bytes([b[off], b[off + 1]]) as f32 / 65_535.0
                } else {
                    default
                }
            }
            PixelDepth::F32 => {
                let off = idx * 4;
                if off + 3 < b.len() {
                    f32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
                } else {
                    default
                }
            }
        }
    };

    if mode == ColorMode::Rgb {
        let r = planes.get(&0);
        let g = planes.get(&1);
        let b = planes.get(&2);
        let a = planes.get(&-1);
        return match depth {
            PixelDepth::U8 => {
                let mut out = vec![0u8; n * 4];
                for i in 0..n {
                    out[i * 4] = r.and_then(|v| v.get(i).copied()).unwrap_or(0);
                    out[i * 4 + 1] = g.and_then(|v| v.get(i).copied()).unwrap_or(0);
                    out[i * 4 + 2] = b.and_then(|v| v.get(i).copied()).unwrap_or(0);
                    out[i * 4 + 3] = a.and_then(|v| v.get(i).copied()).unwrap_or(255);
                }
                Surface::from_rgba8(w, h, out).map_err(|e| IoError::InvalidFormat(e.into()))
            }
            PixelDepth::U16 => {
                let mut out = vec![0u16; n * 4];
                let rd = |p: Option<&Vec<u8>>, i: usize, d: u16| -> u16 {
                    p.and_then(|v| v.get(i * 2..i * 2 + 2))
                        .map_or(d, |s| u16::from_be_bytes([s[0], s[1]]))
                };
                for i in 0..n {
                    out[i * 4] = rd(r, i, 0);
                    out[i * 4 + 1] = rd(g, i, 0);
                    out[i * 4 + 2] = rd(b, i, 0);
                    out[i * 4 + 3] = rd(a, i, 65_535);
                }
                Surface::from_rgba16(w, h, out).map_err(|e| IoError::InvalidFormat(e.into()))
            }
            PixelDepth::F32 => {
                let mut out = vec![0.0f32; n * 4];
                for i in 0..n {
                    out[i * 4] = read_f32(r, i, 0.0);
                    out[i * 4 + 1] = read_f32(g, i, 0.0);
                    out[i * 4 + 2] = read_f32(b, i, 0.0);
                    out[i * 4 + 3] = read_f32(a, i, 1.0);
                }
                Surface::from_rgba32f(w, h, out, ColorEncoding::LinearRgb)
                    .map_err(|e| IoError::InvalidFormat(e.into()))
            }
        };
    }

    let enc = if depth == PixelDepth::F32 {
        ColorEncoding::LinearRgb
    } else {
        ColorEncoding::SRgb
    };
    let mut surf = Surface::new_with_depth(w, h, depth, enc);
    let mut native = Vec::with_capacity(n * mode.color_channels());
    let alpha = planes.get(&-1);

    for idx in 0..n {
        let x = (idx % (w as usize)) as u32;
        let y = (idx / (w as usize)) as u32;
        let a = read_f32(alpha, idx, 1.0);
        match mode {
            ColorMode::Grayscale | ColorMode::Duotone | ColorMode::Indexed | ColorMode::Bitmap => {
                let g = read_f32(planes.get(&0), idx, 0.0);
                native.push(g);
                surf.set_pixel_f32(x, y, Pixel::new(g, g, g, a));
            }
            ColorMode::Cmyk => {
                let c = 1.0 - read_f32(planes.get(&0), idx, 1.0);
                let m = 1.0 - read_f32(planes.get(&1), idx, 1.0);
                let yy = 1.0 - read_f32(planes.get(&2), idx, 1.0);
                let k = 1.0 - read_f32(planes.get(&3), idx, 1.0);
                native.extend_from_slice(&[c, m, yy, k]);
                let r = (1.0 - c) * (1.0 - k);
                let g = (1.0 - m) * (1.0 - k);
                let b = (1.0 - yy) * (1.0 - k);
                surf.set_pixel_f32(x, y, Pixel::new(r, g, b, a));
            }
            ColorMode::Lab => {
                let l = read_f32(planes.get(&0), idx, 0.0);
                let aa = read_f32(planes.get(&1), idx, 0.5);
                let bb = read_f32(planes.get(&2), idx, 0.5);
                native.extend_from_slice(&[l, aa, bb]);
                let (r, g, b) = lab_unit_to_rgb(l, aa, bb);
                surf.set_pixel_f32(x, y, Pixel::new(r, g, b, a));
            }
            ColorMode::Rgb | ColorMode::Multichannel => {
                let r = read_f32(planes.get(&0), idx, 0.0);
                let g = read_f32(planes.get(&1), idx, 0.0);
                let b = read_f32(planes.get(&2), idx, 0.0);
                native.extend_from_slice(&[r, g, b]);
                surf.set_pixel_f32(x, y, Pixel::new(r, g, b, a));
            }
        }
    }
    let _ = surf.set_native_planes(NativeChannelPlanes {
        mode,
        channels: mode.color_channels(),
        data: native,
    });
    Ok(surf)
}

fn rgb_to_lab_unit(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let lin = |u: f32| -> f64 {
        let u = u.clamp(0.0, 1.0) as f64;
        if u <= 0.04045 {
            u / 12.92
        } else {
            ((u + 0.055) / 1.055).powf(2.4)
        }
    };
    let (lr, lg, lb) = (lin(r), lin(g), lin(b));
    let x = (0.4360747 * lr + 0.3850649 * lg + 0.1430804 * lb) / 0.9642;
    let y = 0.2225045 * lr + 0.7168786 * lg + 0.0606169 * lb;
    let z = (0.0139322 * lr + 0.0971045 * lg + 0.7141733 * lb) / 0.8249;
    let f = |t: f64| -> f64 {
        if t > 0.008856 {
            t.cbrt()
        } else {
            7.787 * t + 16.0 / 116.0
        }
    };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    let l = ((116.0 * fy - 16.0) / 100.0).clamp(0.0, 1.0) as f32;
    let a = ((500.0 * (fx - fy) + 128.0) / 255.0).clamp(0.0, 1.0) as f32;
    let bb = ((200.0 * (fy - fz) + 128.0) / 255.0).clamp(0.0, 1.0) as f32;
    (l, a, bb)
}

fn lab_unit_to_rgb(l_u: f32, a_u: f32, b_u: f32) -> (f32, f32, f32) {
    let l = l_u as f64 * 100.0;
    let a = a_u as f64 * 255.0 - 128.0;
    let b = b_u as f64 * 255.0 - 128.0;
    let fy = (l + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let inv = |t: f64| -> f64 {
        if t * t * t > 0.008856 {
            t * t * t
        } else {
            (t - 16.0 / 116.0) / 7.787
        }
    };
    let x = inv(fx) * 0.9642;
    let y = inv(fy);
    let z = inv(fz) * 0.8249;
    let lr = 3.1338561 * x - 1.6168667 * y - 0.4906146 * z;
    let lg = -0.9787684 * x + 1.9161415 * y + 0.0334540 * z;
    let lb = 0.0719453 * x - 0.2289914 * y + 1.4052427 * z;
    let enc = |v: f64| -> f32 {
        let v = v.clamp(0.0, 1.0);
        (if v <= 0.0031308 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }) as f32
    };
    (enc(lr), enc(lg), enc(lb))
}

// ---------------------------------------------------------------------------
// Blend If & Tagged Block Serialization
// ---------------------------------------------------------------------------

fn write_blend_if(settings: Option<&BlendIfSettings>) -> Vec<u8> {
    let Some(s) = settings else { return Vec::new() };
    if s.is_default() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(40);
    for ch in [
        BlendIfChannel::Gray,
        BlendIfChannel::Red,
        BlendIfChannel::Green,
        BlendIfChannel::Blue,
    ] {
        let band = s.band(ch);
        for r in [band.this_layer, band.underlying_layer] {
            out.extend_from_slice(&[r.black_start, r.black_end, r.white_start, r.white_end]);
        }
    }
    out
}

fn read_blend_if(data: &[u8]) -> Option<BlendIfSettings> {
    if data.len() < 8 || !data.len().is_multiple_of(8) {
        return None;
    }
    let neutral = data
        .iter()
        .enumerate()
        .all(|(i, &b)| b == if i % 4 < 2 { 0 } else { 255 });
    if neutral {
        return None;
    }
    let mut s = BlendIfSettings::default();
    let channels = [
        BlendIfChannel::Gray,
        BlendIfChannel::Red,
        BlendIfChannel::Green,
        BlendIfChannel::Blue,
    ];
    for (idx, &ch) in channels.iter().enumerate() {
        if idx * 8 + 8 > data.len() {
            break;
        }
        let o = idx * 8;
        s.set_band(
            ch,
            BlendIfBand {
                this_layer: BlendIfRange::new(data[o], data[o + 1], data[o + 2], data[o + 3]),
                underlying_layer: BlendIfRange::new(
                    data[o + 4],
                    data[o + 5],
                    data[o + 6],
                    data[o + 7],
                ),
            },
        );
    }
    if s.is_default() {
        None
    } else {
        Some(s)
    }
}

fn push_tagged_block(out: &mut Vec<u8>, key: &[u8; 4], payload: &[u8], is_psb: bool) {
    let use_64 = is_psb && is_psb_64bit_tag(key);
    out.extend_from_slice(if use_64 { b"8B64" } else { b"8BIM" });
    out.extend_from_slice(key);
    let padded_len = (payload.len() + 3) & !3;
    if use_64 {
        out.extend_from_slice(&(padded_len as u64).to_be_bytes());
    } else {
        out.extend_from_slice(&(padded_len as u32).to_be_bytes());
    }
    out.extend_from_slice(payload);
    for _ in payload.len()..padded_len {
        out.push(0);
    }
}

fn encode_adjustment_tag(spec: &AdjustmentSpec) -> (&'static [u8; 4], Vec<u8>) {
    let mut buf = Vec::new();
    match spec {
        AdjustmentSpec::Invert => (b"nvrt", vec![0, 0, 0, 0]),
        AdjustmentSpec::BlackWhite {
            red,
            yellow,
            green,
            cyan,
            blue,
            magenta,
        } => {
            for v in [*red, *yellow, *green, *cyan, *blue, *magenta] {
                buf.extend_from_slice(&v.to_be_bytes());
            }
            (b"blwh", buf)
        }
        AdjustmentSpec::BrightnessContrast {
            brightness,
            contrast,
            legacy,
        } => {
            buf.extend_from_slice(&brightness.to_be_bytes());
            buf.extend_from_slice(&contrast.to_be_bytes());
            buf.push(u8::from(*legacy));
            (b"brit", buf)
        }
        AdjustmentSpec::Exposure {
            exposure,
            offset,
            gamma,
        } => {
            buf.extend_from_slice(&1u16.to_be_bytes());
            buf.extend_from_slice(&exposure.to_be_bytes());
            buf.extend_from_slice(&offset.to_be_bytes());
            buf.extend_from_slice(&gamma.to_be_bytes());
            (b"expA", buf)
        }
        AdjustmentSpec::Vibrance {
            vibrance,
            saturation,
        } => {
            buf.extend_from_slice(&vibrance.to_be_bytes());
            buf.extend_from_slice(&saturation.to_be_bytes());
            (b"vibA", buf)
        }
        AdjustmentSpec::PhotoFilter {
            rgb,
            density,
            preserve_luminosity,
        } => {
            for v in *rgb {
                buf.extend_from_slice(&v.to_be_bytes());
            }
            buf.extend_from_slice(&density.to_be_bytes());
            buf.push(u8::from(*preserve_luminosity));
            (b"phfl", buf)
        }
        AdjustmentSpec::Posterize { levels } => {
            buf.extend_from_slice(&levels.to_be_bytes());
            (b"post", buf)
        }
        AdjustmentSpec::Threshold { level } => {
            buf.extend_from_slice(&(*level as u16).to_be_bytes());
            (b"thrs", buf)
        }
        AdjustmentSpec::Levels {
            in_black,
            in_white,
            gamma,
            out_black,
            out_white,
        } => {
            for v in [*in_black, *in_white, *gamma, *out_black, *out_white] {
                buf.extend_from_slice(&v.to_be_bytes());
            }
            (b"levl", buf)
        }
        AdjustmentSpec::Curves { points } => {
            buf.extend_from_slice(&(points.len() as u16).to_be_bytes());
            for &(x, y) in points {
                buf.extend_from_slice(&x.to_be_bytes());
                buf.extend_from_slice(&y.to_be_bytes());
            }
            (b"curv", buf)
        }
        AdjustmentSpec::HueSaturation {
            hue,
            saturation,
            lightness,
            colorize,
        } => {
            for v in [*hue, *saturation, *lightness] {
                buf.extend_from_slice(&v.to_be_bytes());
            }
            buf.push(u8::from(*colorize));
            (b"hue2", buf)
        }
        AdjustmentSpec::ColorBalance {
            shadows,
            midtones,
            highlights,
            preserve_luminosity,
        } => {
            for arr in [shadows, midtones, highlights] {
                for v in *arr {
                    buf.extend_from_slice(&v.to_be_bytes());
                }
            }
            buf.push(u8::from(*preserve_luminosity));
            (b"blnc", buf)
        }
        AdjustmentSpec::ChannelMixer {
            red,
            green,
            blue,
            monochrome,
        } => {
            for arr in [red, green, blue] {
                for v in *arr {
                    buf.extend_from_slice(&v.to_be_bytes());
                }
            }
            buf.push(u8::from(*monochrome));
            (b"mixr", buf)
        }
        AdjustmentSpec::GradientMap { stops, reverse } => {
            buf.push(u8::from(*reverse));
            buf.extend_from_slice(&(stops.len() as u16).to_be_bytes());
            for &(p, rgb) in stops {
                buf.extend_from_slice(&p.to_be_bytes());
                buf.extend_from_slice(&rgb);
            }
            (b"grdm", buf)
        }
        AdjustmentSpec::CurvesMulti {
            rgb,
            red,
            green,
            blue,
        } => {
            for ch in [rgb, red, green, blue] {
                buf.extend_from_slice(&(ch.len() as u16).to_be_bytes());
                for &(x, y) in ch {
                    buf.extend_from_slice(&x.to_be_bytes());
                    buf.extend_from_slice(&y.to_be_bytes());
                }
            }
            (b"crvm", buf)
        }
        AdjustmentSpec::SelectiveColor {
            adjustments,
            relative,
        } => {
            buf.push(u8::from(*relative));
            for row in adjustments {
                for v in *row {
                    buf.extend_from_slice(&(v as i16).to_be_bytes());
                }
            }
            (b"selc", buf)
        }
        AdjustmentSpec::ModernColorVibrance { .. }
        | AdjustmentSpec::ModernLight { .. }
        | AdjustmentSpec::ModernClarityDehaze { .. }
        | AdjustmentSpec::ModernGrain { .. }
        | AdjustmentSpec::ColorLookup { .. } => (b"vibA", vec![0, 0, 0, 0]),
    }
}

fn decode_adjustment_tag(key: &[u8; 4], data: &[u8]) -> Option<AdjustmentSpec> {
    let f32_at = |o: usize| -> Option<f32> {
        let s = data.get(o..o + 4)?;
        Some(f32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    };
    match key {
        b"nvrt" => Some(AdjustmentSpec::Invert),
        b"blwh" if data.len() >= 24 => Some(AdjustmentSpec::BlackWhite {
            red: f32_at(0)?,
            yellow: f32_at(4)?,
            green: f32_at(8)?,
            cyan: f32_at(12)?,
            blue: f32_at(16)?,
            magenta: f32_at(20)?,
        }),
        b"brit" if data.len() >= 9 => Some(AdjustmentSpec::BrightnessContrast {
            brightness: f32_at(0)?,
            contrast: f32_at(4)?,
            legacy: data[8] != 0,
        }),
        b"expA" if data.len() >= 14 => Some(AdjustmentSpec::Exposure {
            exposure: f32_at(2)?,
            offset: f32_at(6)?,
            gamma: f32_at(10)?,
        }),
        b"vibA" if data.len() >= 8 => Some(AdjustmentSpec::Vibrance {
            vibrance: f32_at(0)?,
            saturation: f32_at(4)?,
        }),
        b"phfl" if data.len() >= 17 => Some(AdjustmentSpec::PhotoFilter {
            rgb: [f32_at(0)?, f32_at(4)?, f32_at(8)?],
            density: f32_at(12)?,
            preserve_luminosity: data[16] != 0,
        }),
        b"post" if data.len() >= 2 => Some(AdjustmentSpec::Posterize {
            levels: u16::from_be_bytes([data[0], data[1]]),
        }),
        b"thrs" if data.len() >= 2 => Some(AdjustmentSpec::Threshold {
            level: u16::from_be_bytes([data[0], data[1]]).min(255) as u8,
        }),
        b"levl" => {
            // Official Adobe Photoshop `levl` version-2 binary format (29 × 10-byte u16 records)
            if data.len() >= 292 && u16::from_be_bytes([data[0], data[1]]) == 2 {
                let u16_at = |o: usize| u16::from_be_bytes([data[o], data[o + 1]]);
                let in_black = u16_at(2) as f32;
                let in_white = u16_at(4) as f32;
                let out_black = u16_at(6) as f32;
                let out_white = u16_at(8) as f32;
                let gamma = (u16_at(10) as f32) / 100.0;
                return Some(AdjustmentSpec::Levels {
                    in_black,
                    in_white,
                    gamma,
                    out_black,
                    out_white,
                });
            }
            if data.len() >= 20 {
                return Some(AdjustmentSpec::Levels {
                    in_black: f32_at(0)?,
                    in_white: f32_at(4)?,
                    gamma: f32_at(8)?,
                    out_black: f32_at(12)?,
                    out_white: f32_at(16)?,
                });
            }
            None
        }
        b"curv" if data.len() >= 2 => {
            // Official Adobe Photoshop `curv` version 1 or 4 binary format:
            // [mapFlag=0:u8][version=1|4:u16][channelBitmap:u32][per-channel: count:u16, (out:u16, in:u16)*]
            if data.len() >= 7 && data[0] == 0 {
                let ver = u16::from_be_bytes([data[1], data[2]]);
                if ver == 1 || ver == 4 {
                    let bitmap = u32::from_be_bytes([data[3], data[4], data[5], data[6]]);
                    let mut pos = 7usize;
                    let mut rgb = Vec::new();
                    let mut red = Vec::new();
                    let mut green = Vec::new();
                    let mut blue = Vec::new();
                    let mut ok = true;
                    for ch_idx in 0..32u32 {
                        if (bitmap & (1u32 << ch_idx)) == 0 {
                            continue;
                        }
                        if pos + 2 > data.len() {
                            ok = false;
                            break;
                        }
                        let cnt = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
                        pos += 2;
                        if !(2..=32).contains(&cnt) || pos + cnt * 4 > data.len() {
                            ok = false;
                            break;
                        }
                        let mut pts = Vec::with_capacity(cnt);
                        for _ in 0..cnt {
                            let out_v = u16::from_be_bytes([data[pos], data[pos + 1]]) as f32;
                            let in_v = u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as f32;
                            pos += 4;
                            pts.push((in_v, out_v));
                        }
                        match ch_idx {
                            0 => rgb = pts,
                            1 => red = pts,
                            2 => green = pts,
                            3 => blue = pts,
                            _ => {}
                        }
                    }
                    if ok {
                        if red.is_empty() && green.is_empty() && blue.is_empty() && !rgb.is_empty()
                        {
                            return Some(AdjustmentSpec::Curves { points: rgb });
                        }
                        return Some(AdjustmentSpec::CurvesMulti {
                            rgb,
                            red,
                            green,
                            blue,
                        });
                    }
                }
            }
            let n = u16::from_be_bytes([data[0], data[1]]) as usize;
            let mut pts = Vec::with_capacity(n);
            for i in 0..n {
                let off = 2 + i * 8;
                if off + 8 > data.len() {
                    break;
                }
                pts.push((f32_at(off)?, f32_at(off + 4)?));
            }
            Some(AdjustmentSpec::Curves { points: pts })
        }
        b"hue2" => {
            // Official Adobe Photoshop `hue2` version-2 binary format (100 or 136 bytes)
            if (data.len() == 100 || data.len() == 136)
                && u16::from_be_bytes([data[0], data[1]]) == 2
            {
                let colorize = data[2] != 0;
                let i16_at = |o: usize| i16::from_be_bytes([data[o], data[o + 1]]) as f32;
                let (h, s, l) = if colorize {
                    (i16_at(4), i16_at(6), i16_at(8))
                } else {
                    (i16_at(10), i16_at(12), i16_at(14))
                };
                return Some(AdjustmentSpec::HueSaturation {
                    hue: h,
                    saturation: s,
                    lightness: l,
                    colorize,
                });
            }
            if data.len() >= 13 {
                return Some(AdjustmentSpec::HueSaturation {
                    hue: f32_at(0)?,
                    saturation: f32_at(4)?,
                    lightness: f32_at(8)?,
                    colorize: data[12] != 0,
                });
            }
            None
        }
        b"blnc" if data.len() >= 37 => Some(AdjustmentSpec::ColorBalance {
            shadows: [f32_at(0)?, f32_at(4)?, f32_at(8)?],
            midtones: [f32_at(12)?, f32_at(16)?, f32_at(20)?],
            highlights: [f32_at(24)?, f32_at(28)?, f32_at(32)?],
            preserve_luminosity: data[36] != 0,
        }),
        b"mixr" if data.len() >= 49 => Some(AdjustmentSpec::ChannelMixer {
            red: [f32_at(0)?, f32_at(4)?, f32_at(8)?, f32_at(12)?],
            green: [f32_at(16)?, f32_at(20)?, f32_at(24)?, f32_at(28)?],
            blue: [f32_at(32)?, f32_at(36)?, f32_at(40)?, f32_at(44)?],
            monochrome: data[48] != 0,
        }),
        b"grdm" if data.len() >= 3 => {
            // Official Adobe Photoshop `grdm` version 1 or 3 binary format
            let ver = u16::from_be_bytes([data[0], data[1]]);
            if (ver == 1 || ver == 3) && data.len() >= 20 {
                let reverse = data[2] != 0;
                let mut pos = if ver == 3 { 8usize } else { 4usize };
                if pos + 4 <= data.len() {
                    let name_chars = u32::from_be_bytes([
                        data[pos],
                        data[pos + 1],
                        data[pos + 2],
                        data[pos + 3],
                    ]) as usize;
                    pos += 4;
                    if name_chars <= 4096 && pos + name_chars * 2 + 2 <= data.len() {
                        pos += name_chars * 2;
                        let n_stops = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
                        pos += 2;
                        if (1..=64).contains(&n_stops) && pos + n_stops * 20 <= data.len() {
                            let mut stops = Vec::with_capacity(n_stops);
                            for _ in 0..n_stops {
                                let loc = u32::from_be_bytes([
                                    data[pos],
                                    data[pos + 1],
                                    data[pos + 2],
                                    data[pos + 3],
                                ]) as f32
                                    / 4096.0;
                                let space = u16::from_be_bytes([data[pos + 8], data[pos + 9]]);
                                let c0 = u16::from_be_bytes([data[pos + 10], data[pos + 11]]);
                                let c1 = u16::from_be_bytes([data[pos + 12], data[pos + 13]]);
                                let c2 = u16::from_be_bytes([data[pos + 14], data[pos + 15]]);
                                pos += 20;
                                let rgb = match space {
                                    0 => [
                                        ((c0 as u32 * 255 + 32_767) / 65_535) as u8,
                                        ((c1 as u32 * 255 + 32_767) / 65_535) as u8,
                                        ((c2 as u32 * 255 + 32_767) / 65_535) as u8,
                                    ],
                                    8 => {
                                        let g = ((10_000u32.saturating_sub(c0 as u32) * 255
                                            + 5_000)
                                            / 10_000)
                                            as u8;
                                        [g, g, g]
                                    }
                                    _ => [
                                        ((c0 as u32 * 255 + 32_767) / 65_535) as u8,
                                        ((c1 as u32 * 255 + 32_767) / 65_535) as u8,
                                        ((c2 as u32 * 255 + 32_767) / 65_535) as u8,
                                    ],
                                };
                                stops.push((loc.clamp(0.0, 1.0), rgb));
                            }
                            return Some(AdjustmentSpec::GradientMap { stops, reverse });
                        }
                    }
                }
            }
            let reverse = data[0] != 0;
            let n = u16::from_be_bytes([data[1], data[2]]) as usize;
            let mut stops = Vec::with_capacity(n);
            for i in 0..n {
                let off = 3 + i * 7;
                if off + 7 > data.len() {
                    break;
                }
                stops.push((f32_at(off)?, [data[off + 4], data[off + 5], data[off + 6]]));
            }
            Some(AdjustmentSpec::GradientMap { stops, reverse })
        }
        b"clrL" => {
            // Extract embedded `.cube` 3D LUT from `LUT3DFileData` -> `tdta` descriptor payload.
            let needle = b"LUT3DFileData";
            let pos = data.windows(needle.len()).position(|w| w == needle)?;
            let after = &data[pos + needle.len()..];
            let tpos = after.windows(4).position(|w| w == b"tdta")?;
            let len_off = tpos + 4;
            if len_off + 4 > after.len() {
                return None;
            }
            let raw_len = u32::from_be_bytes([
                after[len_off],
                after[len_off + 1],
                after[len_off + 2],
                after[len_off + 3],
            ]) as usize;
            let start = len_off + 4;
            if start + raw_len > after.len() {
                return None;
            }
            let cube_str = std::str::from_utf8(&after[start..start + raw_len]).ok()?;
            if let Ok(crate::luts::ColorLut::Lut3D {
                title,
                domain_min,
                domain_max,
                size,
                table,
            }) = crate::luts::parse_cube_lut(cube_str)
            {
                return Some(AdjustmentSpec::ColorLookup {
                    name: title,
                    size,
                    domain_min,
                    domain_max,
                    table,
                });
            }
            None
        }
        b"crvm" if data.len() >= 8 => {
            let mut off = 0usize;
            let mut chs: [Vec<(f32, f32)>; 4] = Default::default();
            for slot in &mut chs {
                if off + 2 > data.len() {
                    return None;
                }
                let n = u16::from_be_bytes([data[off], data[off + 1]]) as usize;
                off += 2;
                let mut pts = Vec::with_capacity(n);
                for _ in 0..n {
                    if off + 8 > data.len() {
                        break;
                    }
                    pts.push((f32_at(off)?, f32_at(off + 4)?));
                    off += 8;
                }
                *slot = pts;
            }
            let [rgb, red, green, blue] = chs;
            Some(AdjustmentSpec::CurvesMulti {
                rgb,
                red,
                green,
                blue,
            })
        }
        b"selc" if data.len() >= 73 => {
            let relative = data[0] != 0;
            let mut adjustments = [[0i32; 4]; 9];
            let mut off = 1usize;
            for row in &mut adjustments {
                for slot in row {
                    *slot = i16::from_be_bytes([data[off], data[off + 1]]) as i32;
                    off += 2;
                }
            }
            Some(AdjustmentSpec::SelectiveColor {
                adjustments,
                relative,
            })
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Flattened Bottom-to-Top PSD Layer Record Builder (including Group Dividers)
// ---------------------------------------------------------------------------

enum FlatPsdEntry<'a> {
    Layer(&'a Layer),
    GroupDivider,
}

fn flatten_layers_for_psd<'a>(
    doc: &'a Document,
    parent: Option<LayerId>,
    out: &mut Vec<FlatPsdEntry<'a>>,
) {
    for layer in doc.children_of(parent) {
        if matches!(layer.content, LayerContent::Group { .. }) {
            // Photoshop bottom-to-top order: divider (lsct=3) -> children -> group header (lsct=1)
            out.push(FlatPsdEntry::GroupDivider);
            flatten_layers_for_psd(doc, Some(layer.id), out);
            out.push(FlatPsdEntry::Layer(layer));
        } else {
            out.push(FlatPsdEntry::Layer(layer));
        }
    }
}

// ---------------------------------------------------------------------------
// PSD / PSB Writer
// ---------------------------------------------------------------------------

/// Encodes a `Document` into Adobe Photoshop PSD (v1) or PSB (v2) binary bytes.
pub fn encode_psd(doc: &Document, opts: PsdWriteOptions) -> IoResult<Vec<u8>> {
    let is_psb = opts.version == PsdVersion::Psb || doc.width > 30_000 || doc.height > 30_000;
    let version_u16: u16 = if is_psb { 2 } else { 1 };
    let depth_bits: u16 = match doc.depth {
        PixelDepth::U8 => 8,
        PixelDepth::U16 => 16,
        PixelDepth::F32 => 32,
    };
    let color_channels = doc.color_mode.color_channels();
    let has_opaque_bg = doc
        .layers
        .first()
        .is_some_and(|l| l.is_background || l.name == "Background");
    let include_merged_alpha = !has_opaque_bg && !doc.layers.is_empty();
    let merged_channels =
        (color_channels + usize::from(include_merged_alpha) + doc.alpha_channels.len()) as u16;

    let mut out = Vec::new();

    // 1. File Header (26 bytes)
    out.extend_from_slice(b"8BPS");
    out.extend_from_slice(&version_u16.to_be_bytes());
    out.extend_from_slice(&[0u8; 6]);
    out.extend_from_slice(&merged_channels.to_be_bytes());
    out.extend_from_slice(&doc.height.to_be_bytes());
    out.extend_from_slice(&doc.width.to_be_bytes());
    out.extend_from_slice(&depth_bits.to_be_bytes());
    out.extend_from_slice(&color_mode_to_psd(doc.color_mode).to_be_bytes());

    // 2. Color Mode Data Section (empty for RGB / Gray / CMYK / Lab)
    out.extend_from_slice(&0u32.to_be_bytes());

    // 3. Image Resources Section (8BIM: DPI 1005, Guides 1032, ICC 1039)
    let mut resources = Vec::new();
    let push_res = |dst: &mut Vec<u8>, id: u16, payload: &[u8]| {
        dst.extend_from_slice(b"8BIM");
        dst.extend_from_slice(&id.to_be_bytes());
        dst.extend_from_slice(&0u16.to_be_bytes()); // empty Pascal name padded to 2 bytes
        dst.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        dst.extend_from_slice(payload);
        if !payload.len().is_multiple_of(2) {
            dst.push(0);
        }
    };

    // 1005: ResolutionInfo (16 bytes)
    {
        let dpi_fx = ((doc.dpi.max(1.0) as f64) * 65_536.0).round() as u32;
        let mut r = Vec::with_capacity(16);
        r.extend_from_slice(&dpi_fx.to_be_bytes());
        r.extend_from_slice(&1u16.to_be_bytes()); // pixels/inch
        r.extend_from_slice(&2u16.to_be_bytes()); // cm
        r.extend_from_slice(&dpi_fx.to_be_bytes());
        r.extend_from_slice(&1u16.to_be_bytes());
        r.extend_from_slice(&2u16.to_be_bytes());
        push_res(&mut resources, 1005, &r);
    }

    // 1032: Guides
    if !doc.guides.is_empty() {
        let mut g = Vec::with_capacity(16 + doc.guides.len() * 5);
        g.extend_from_slice(&1u32.to_be_bytes()); // version
        g.extend_from_slice(&576u32.to_be_bytes()); // grid horiz
        g.extend_from_slice(&576u32.to_be_bytes()); // grid vert
        g.extend_from_slice(&(doc.guides.len() as u32).to_be_bytes());
        for guide in &doc.guides {
            match *guide {
                Guide::Vertical(pos) => {
                    g.extend_from_slice(&((pos * 32.0).round() as i32).to_be_bytes());
                    g.push(0);
                }
                Guide::Horizontal(pos) => {
                    g.extend_from_slice(&((pos * 32.0).round() as i32).to_be_bytes());
                    g.push(1);
                }
            }
        }
        push_res(&mut resources, 1032, &g);
    }

    // 1039: ICC Profile
    if let Some(icc) = &doc.icc_profile {
        push_res(&mut resources, 1039, icc);
    }

    // 2000..=2997: Saved Vector Paths (8.24 fixed-point path records)
    for (idx, (pname, vpath)) in doc.saved_paths.iter().take(998).enumerate() {
        let res_id = 2000u16 + idx as u16;
        let payload = encode_psd_path_records(vpath, doc.width, doc.height);
        resources.extend_from_slice(b"8BIM");
        resources.extend_from_slice(&res_id.to_be_bytes());
        let nb: Vec<u8> = pname.bytes().take(255).collect();
        resources.push(nb.len() as u8);
        resources.extend_from_slice(&nb);
        if (1 + nb.len()).is_multiple_of(2) {
            // already even
        } else {
            resources.push(0);
        }
        resources.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        resources.extend_from_slice(&payload);
        if !payload.len().is_multiple_of(2) {
            resources.push(0);
        }
    }

    // 1006 / 1045 / 1077 / 1053: Alpha & Spot Channels
    if !doc.alpha_channels.is_empty() {
        let mut r1006 = Vec::new();
        let mut r1045 = Vec::new();
        let mut r1077 = Vec::with_capacity(4 + doc.alpha_channels.len() * 13);
        r1077.extend_from_slice(&1u32.to_be_bytes()); // DisplayInfo v2 version = 1
        let mut r1053 = Vec::with_capacity(doc.alpha_channels.len() * 4);
        for (idx, ch) in doc.alpha_channels.iter().enumerate() {
            // 1006: Pascal name
            let nb: Vec<u8> = ch.name.bytes().take(255).collect();
            r1006.push(nb.len() as u8);
            r1006.extend_from_slice(&nb);
            // 1045: Unicode name (UTF-16BE + trailing NUL)
            let mut units: Vec<u16> = ch.name.encode_utf16().collect();
            units.push(0);
            r1045.extend_from_slice(&(units.len() as u32).to_be_bytes());
            for u in units {
                r1045.extend_from_slice(&u.to_be_bytes());
            }
            // 1077: DisplayInfo v2 record (13 bytes)
            let r16 = (ch.color.r.clamp(0.0, 1.0) * 65_535.0).round() as u16;
            let g16 = (ch.color.g.clamp(0.0, 1.0) * 65_535.0).round() as u16;
            let b16 = (ch.color.b.clamp(0.0, 1.0) * 65_535.0).round() as u16;
            let op16 = (ch.opacity.clamp(0.0, 1.0) * 100.0).round() as u16;
            let kind: u8 = if ch.is_spot { 2 } else { 0 };
            r1077.extend_from_slice(&0u16.to_be_bytes()); // RGB colorSpace
            r1077.extend_from_slice(&r16.to_be_bytes());
            r1077.extend_from_slice(&g16.to_be_bytes());
            r1077.extend_from_slice(&b16.to_be_bytes());
            r1077.extend_from_slice(&0u16.to_be_bytes());
            r1077.extend_from_slice(&op16.to_be_bytes());
            r1077.push(kind);
            // 1053: Unique Alpha ID
            r1053.extend_from_slice(&((idx as u32) + 6).to_be_bytes());
        }
        push_res(&mut resources, 1006, &r1006);
        push_res(&mut resources, 1045, &r1045);
        push_res(&mut resources, 1077, &r1077);
        push_res(&mut resources, 1053, &r1053);
    }

    // Re-emit preserved native Adobe Image Resource Blocks
    for (rid, rname, rpayload) in &doc.psd_extra_resources {
        resources.extend_from_slice(b"8BIM");
        resources.extend_from_slice(&rid.to_be_bytes());
        let nb: Vec<u8> = rname.bytes().take(255).collect();
        resources.push(nb.len() as u8);
        resources.extend_from_slice(&nb);
        if !(1 + nb.len()).is_multiple_of(2) {
            resources.push(0);
        }
        resources.extend_from_slice(&(rpayload.len() as u32).to_be_bytes());
        resources.extend_from_slice(rpayload);
        if !rpayload.len().is_multiple_of(2) {
            resources.push(0);
        }
    }

    out.extend_from_slice(&(resources.len() as u32).to_be_bytes());
    out.extend_from_slice(&resources);

    // 4. Layer and Mask Information Section
    let mut flat = Vec::new();
    flatten_layers_for_psd(doc, None, &mut flat);

    let mut layer_info = Vec::new();
    let layer_count = i16::try_from(flat.len())
        .map_err(|_| IoError::Unsupported("PSD layer count exceeds i16::MAX".into()))?;
    // Negative layer count indicates first alpha channel of merged data contains transparency;
    // positive layer count when document has an opaque Background layer (no merged transparency).
    let signed_layer_count = if include_merged_alpha {
        -layer_count
    } else {
        layer_count
    };
    layer_info.extend_from_slice(&signed_layer_count.to_be_bytes());

    let mut channel_blobs: Vec<Vec<u8>> = Vec::new();
    for entry in &flat {
        match entry {
            FlatPsdEntry::GroupDivider => {
                // Empty bounding divider layer with `lsct = 3`
                layer_info.extend_from_slice(&0i32.to_be_bytes());
                layer_info.extend_from_slice(&0i32.to_be_bytes());
                layer_info.extend_from_slice(&0i32.to_be_bytes());
                layer_info.extend_from_slice(&0i32.to_be_bytes());
                let ch_ids: Vec<i16> = std::iter::once(-1i16)
                    .chain(0..color_channels as i16)
                    .collect();
                layer_info.extend_from_slice(&(ch_ids.len() as u16).to_be_bytes());
                for id in ch_ids {
                    let blob =
                        encode_channel_data(&[], 0, 0, doc.depth, is_psb, PsdCompression::Raw)?;
                    layer_info.extend_from_slice(&id.to_be_bytes());
                    push_len(&mut layer_info, blob.len(), is_psb)?;
                    channel_blobs.push(blob);
                }
                layer_info.extend_from_slice(b"8BIM");
                layer_info.extend_from_slice(b"norm");
                layer_info.push(255); // opacity
                layer_info.push(0); // clipping
                layer_info.push(0); // flags
                layer_info.push(0); // filler

                let mut extra = Vec::new();
                extra.extend_from_slice(&0u32.to_be_bytes()); // mask data
                extra.extend_from_slice(&0u32.to_be_bytes()); // blending ranges
                                                              // Pascal name `</Layer group>` padded to multiple of 4
                let name = b"</Layer group>";
                extra.push(name.len() as u8);
                extra.extend_from_slice(name);
                let mut dlen = 1 + name.len();
                while !dlen.is_multiple_of(4) {
                    extra.push(0);
                    dlen += 1;
                }
                push_tagged_block(&mut extra, b"lsct", &3u32.to_be_bytes(), is_psb);
                layer_info.extend_from_slice(&(extra.len() as u32).to_be_bytes());
                layer_info.extend_from_slice(&extra);
            }
            FlatPsdEntry::Layer(layer) => {
                let (surf_opt, top, left, bottom, right) = match &layer.content {
                    LayerContent::Raster(s) => (
                        Some(s.as_ref().clone()),
                        layer.offset_y,
                        layer.offset_x,
                        layer.offset_y + s.height() as i32,
                        layer.offset_x + s.width() as i32,
                    ),
                    LayerContent::PagedRaster(p) => {
                        let dense = p.to_dense().map_err(|e| IoError::InvalidFormat(e.into()))?;
                        (
                            Some(dense.clone()),
                            layer.offset_y,
                            layer.offset_x,
                            layer.offset_y + dense.height() as i32,
                            layer.offset_x + dense.width() as i32,
                        )
                    }
                    LayerContent::Text(_)
                    | LayerContent::VectorShape(_)
                    | LayerContent::SmartObject(_) => {
                        if let Some(rendered) = rasterize_non_raster_for_psd(
                            layer,
                            doc.width,
                            doc.height,
                            doc.depth,
                            doc.color_encoding,
                        ) {
                            (
                                Some((*rendered).clone()),
                                layer.offset_y,
                                layer.offset_x,
                                layer.offset_y + rendered.height() as i32,
                                layer.offset_x + rendered.width() as i32,
                            )
                        } else {
                            (None, 0, 0, 0, 0)
                        }
                    }
                    _ => (None, 0, 0, 0, 0),
                };

                layer_info.extend_from_slice(&top.to_be_bytes());
                layer_info.extend_from_slice(&left.to_be_bytes());
                layer_info.extend_from_slice(&bottom.to_be_bytes());
                layer_info.extend_from_slice(&right.to_be_bytes());

                let mut layer_planes: Vec<(i16, Vec<u8>)> = if let Some(ref s) = surf_opt {
                    let raw_planes = extract_surface_planes(s, doc.color_mode, doc.depth);
                    let mut enc_planes = Vec::with_capacity(raw_planes.len());
                    for (cid, data) in raw_planes {
                        let blob = encode_channel_data(
                            &data,
                            s.width() as usize,
                            s.height() as usize,
                            doc.depth,
                            is_psb,
                            opts.compression,
                        )?;
                        enc_planes.push((cid, blob));
                    }
                    enc_planes
                } else {
                    let mut empty = Vec::new();
                    for id in std::iter::once(-1i16).chain(0..color_channels as i16) {
                        let blob =
                            encode_channel_data(&[], 0, 0, doc.depth, is_psb, PsdCompression::Raw)?;
                        empty.push((id, blob));
                    }
                    empty
                };

                // Optional User Layer Mask (channel -2)
                if let Some(mask) = &layer.mask {
                    let m_raw = extract_mask_plane(mask, doc.depth);
                    let m_blob = encode_channel_data(
                        &m_raw,
                        mask.width() as usize,
                        mask.height() as usize,
                        doc.depth,
                        is_psb,
                        opts.compression,
                    )?;
                    layer_planes.push((-2, m_blob));
                }

                layer_info.extend_from_slice(&(layer_planes.len() as u16).to_be_bytes());
                for (cid, blob) in layer_planes {
                    layer_info.extend_from_slice(&cid.to_be_bytes());
                    push_len(&mut layer_info, blob.len(), is_psb)?;
                    channel_blobs.push(blob);
                }

                layer_info.extend_from_slice(b"8BIM");
                let blend_key = match layer.content {
                    LayerContent::Group { pass_through: true } => *b"pass",
                    _ => layer.blend_mode.psd_key(),
                };
                layer_info.extend_from_slice(&blend_key);
                let opacity_u8 = (layer.opacity.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                layer_info.push(opacity_u8);
                layer_info.push(u8::from(layer.clipped));
                let mut flags = 0u8;
                if layer.locks.lock_transparent_pixels {
                    flags |= 0x01;
                }
                if !layer.visible {
                    flags |= 0x02;
                }
                layer_info.push(flags);
                layer_info.push(0); // filler

                let mut extra = Vec::new();
                // Mask data block
                if let Some(mask) = &layer.mask {
                    let mut md = Vec::with_capacity(20);
                    md.extend_from_slice(&0i32.to_be_bytes()); // top
                    md.extend_from_slice(&0i32.to_be_bytes()); // left
                    md.extend_from_slice(&(mask.height() as i32).to_be_bytes()); // bottom
                    md.extend_from_slice(&(mask.width() as i32).to_be_bytes()); // right
                    md.push(255); // default color white
                    let mut mflags = 0u8;
                    if !layer.mask_properties.enabled {
                        mflags |= 0x02;
                    }
                    if layer.mask_properties.inverted {
                        mflags |= 0x04;
                    }
                    md.push(mflags);
                    md.extend_from_slice(&0u16.to_be_bytes()); // padding
                    extra.extend_from_slice(&(md.len() as u32).to_be_bytes());
                    extra.extend_from_slice(&md);
                } else {
                    extra.extend_from_slice(&0u32.to_be_bytes());
                }

                // Blending ranges (Blend If)
                let bif = write_blend_if(layer.blending.blend_if.as_ref());
                extra.extend_from_slice(&(bif.len() as u32).to_be_bytes());
                extra.extend_from_slice(&bif);

                // Pascal layer name padded to multiple of 4
                let ascii_name: Vec<u8> = layer
                    .name
                    .bytes()
                    .take(255)
                    .map(|b| if b.is_ascii() { b } else { b'?' })
                    .collect();
                extra.push(ascii_name.len() as u8);
                extra.extend_from_slice(&ascii_name);
                let mut name_total = 1 + ascii_name.len();
                while !name_total.is_multiple_of(4) {
                    extra.push(0);
                    name_total += 1;
                }

                // Additional Layer Information tagged blocks
                // 1. `luni`: UTF-16BE Unicode layer name
                {
                    let utf16: Vec<u16> = layer.name.encode_utf16().collect();
                    let mut u = Vec::with_capacity(4 + utf16.len() * 2);
                    u.extend_from_slice(&(utf16.len() as u32).to_be_bytes());
                    for cu in utf16 {
                        u.extend_from_slice(&cu.to_be_bytes());
                    }
                    push_tagged_block(&mut extra, b"luni", &u, is_psb);
                }
                // 2. `iOpa`: Fill opacity
                {
                    let fill_u8 =
                        (layer.blending.fill_opacity.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
                    push_tagged_block(&mut extra, b"iOpa", &[fill_u8, 0, 0, 0], is_psb);
                }
                // 3. `knko`: Knockout
                if let Some(ko) = layer.blending.knockout {
                    let kv = match ko {
                        LayerKnockout::Shallow => 1u8,
                        LayerKnockout::Deep => 2u8,
                    };
                    push_tagged_block(&mut extra, b"knko", &[kv, 0, 0, 0], is_psb);
                }
                // 4. `lspf`: Layer lock flags
                {
                    let mut bits = 0u32;
                    if layer.locks.lock_transparent_pixels {
                        bits |= 1 << 0;
                    }
                    if layer.locks.lock_image_pixels {
                        bits |= 1 << 1;
                    }
                    if layer.locks.lock_position {
                        bits |= 1 << 2;
                    }
                    if layer.locks.lock_all {
                        bits |= 1 << 31;
                    }
                    if bits != 0 {
                        push_tagged_block(&mut extra, b"lspf", &bits.to_be_bytes(), is_psb);
                    }
                }
                // 5. `lsct`: Group header (1 = open folder, 2 = closed folder)
                if let LayerContent::Group { pass_through } = layer.content {
                    let mut lsct = Vec::with_capacity(12);
                    let folder_code: u32 = if layer.group_expanded { 1 } else { 2 };
                    lsct.extend_from_slice(&folder_code.to_be_bytes());
                    lsct.extend_from_slice(b"8BIM");
                    let gkey = if pass_through {
                        *b"pass"
                    } else {
                        layer.blend_mode.psd_key()
                    };
                    lsct.extend_from_slice(&gkey);
                    push_tagged_block(&mut extra, b"lsct", &lsct, is_psb);
                }
                // 6. `SoCo`: Solid color fill
                if let LayerContent::SolidFill(px) = layer.content {
                    let mut sc = Vec::with_capacity(16);
                    sc.extend_from_slice(&px.r.to_be_bytes());
                    sc.extend_from_slice(&px.g.to_be_bytes());
                    sc.extend_from_slice(&px.b.to_be_bytes());
                    sc.extend_from_slice(&px.a.to_be_bytes());
                    push_tagged_block(&mut extra, b"SoCo", &sc, is_psb);
                }
                // 7. Adjustment layer payload
                if let LayerContent::Adjustment(ref spec) = layer.content {
                    let (key, payload) = encode_adjustment_tag(spec);
                    push_tagged_block(&mut extra, key, &payload, is_psb);
                }
                // 8. `lyid`: Stable Layer ID
                push_tagged_block(
                    &mut extra,
                    b"lyid",
                    &(layer.id.0 as u32).to_be_bytes(),
                    is_psb,
                );
                // 9. `lclr`: Layer Color Label (0..7)
                if layer.color_label != 0 {
                    let mut clr = [0u8; 8];
                    clr[1] = layer.color_label;
                    push_tagged_block(&mut extra, b"lclr", &clr, is_psb);
                }
                // 10. `clbl` & `infx`: Blending flags
                push_tagged_block(
                    &mut extra,
                    b"clbl",
                    &[u8::from(layer.blending.blend_clipped_as_group), 0, 0, 0],
                    is_psb,
                );
                if layer.blending.blend_interior_as_group {
                    push_tagged_block(&mut extra, b"infx", &[1, 0, 0, 0], is_psb);
                }
                // Helper to check if a preserved native Adobe tag exists on this layer
                let has_preserved =
                    |k: &[u8; 4]| layer.psd_source_tags.iter().any(|(tk, _)| tk == k);
                // 11. `TySh`: Editable Typography layer (prefer preserved native Adobe block if present)
                if let LayerContent::Text(ref text) = layer.content {
                    if !has_preserved(b"TySh") {
                        let tysh = encode_tysh(text);
                        push_tagged_block(&mut extra, b"TySh", &tysh, is_psb);
                    }
                }
                // 12. `vmsk` + `vstk`: Editable Vector Shape layer
                if let LayerContent::VectorShape(ref shape) = layer.content {
                    if !has_preserved(b"vmsk") && !has_preserved(b"vsms") {
                        let vmsk = encode_vmsk(&shape.path, doc.width, doc.height, false, false);
                        push_tagged_block(&mut extra, b"vmsk", &vmsk, is_psb);
                    }
                    if !has_preserved(b"vstk") {
                        let vstk = encode_vstk(shape);
                        push_tagged_block(&mut extra, b"vstk", &vstk, is_psb);
                    }
                } else if let Some(ref vm) = layer.vector_mask_data {
                    if !has_preserved(b"vmsk") && !has_preserved(b"vsms") {
                        let vmsk =
                            encode_vmsk(&vm.path, doc.width, doc.height, vm.inverted, !vm.enabled);
                        push_tagged_block(&mut extra, b"vmsk", &vmsk, is_psb);
                    }
                }
                // 13. `SoLd`: Non-destructive Smart Object + Smart Filter stack
                if let LayerContent::SmartObject(ref so) = layer.content {
                    if !has_preserved(b"SoLd") && !has_preserved(b"PlLd") {
                        let sold = encode_sold(so);
                        push_tagged_block(&mut extra, b"SoLd", &sold, is_psb);
                    }
                }
                // 14. `lfx2`: Object-based Layer Effects (all 10 Layer Styles)
                if let Some(ref styles) = layer.styles {
                    if styles.has_any_enabled()
                        && !has_preserved(b"lfx2")
                        && !has_preserved(b"lmfx")
                    {
                        let lfx2 = encode_lfx2(styles);
                        push_tagged_block(&mut extra, b"lfx2", &lfx2, is_psb);
                    }
                }
                // 15. Re-emit preserved native Adobe per-layer tagged blocks (`TySh`, `SoLd`,
                //     `PlLd`, `SoLE`, `lfx2`, `lmfx`, `vogk`, `artb`, `vmsk`, `vsms`, `vstk`,
                //     `vscg`, `SoCo`, `fxrp`, `lyid`, `lnsr`, `shmd`, `GdFl`, `PtFl`, etc.)
                for (tkey, tdata) in &layer.psd_source_tags {
                    push_tagged_block(&mut extra, tkey, tdata, is_psb);
                }

                layer_info.extend_from_slice(&(extra.len() as u32).to_be_bytes());
                layer_info.extend_from_slice(&extra);
            }
        }
    }

    for blob in channel_blobs {
        layer_info.extend_from_slice(&blob);
    }
    if !layer_info.len().is_multiple_of(2) {
        layer_info.push(0);
    }

    let mut layer_mask_section = Vec::new();
    if !flat.is_empty() || !doc.psd_global_blocks.is_empty() {
        if !flat.is_empty() {
            push_len(&mut layer_mask_section, layer_info.len(), is_psb)?;
            layer_mask_section.extend_from_slice(&layer_info);
        } else {
            push_len(&mut layer_mask_section, 0, is_psb)?;
        }
        // Global layer mask info (empty = 4 zero bytes)
        layer_mask_section.extend_from_slice(&0u32.to_be_bytes());
        // Global Additional Layer Information (`lnk2`, `lnkE`, `FEid`, `Txt2`, `artd`, `Patt`, `FMsk`, `cinf`, etc.)
        for (gkey, gdata) in &doc.psd_global_blocks {
            push_tagged_block(&mut layer_mask_section, gkey, gdata, is_psb);
        }
    }
    push_len(&mut out, layer_mask_section.len(), is_psb)?;
    out.extend_from_slice(&layer_mask_section);

    // 5. Merged Image Data Section (composite preview + extra Alpha & Spot Channels)
    let merged = russet_imaging::composite_document(doc).unwrap_or_else(|_| {
        Surface::new_with_depth(doc.width, doc.height, doc.depth, doc.color_encoding)
    });
    let merged_planes = extract_surface_planes(&merged, doc.color_mode, doc.depth);
    let extra_alpha_planes: Vec<Vec<u8>> = doc
        .alpha_channels
        .iter()
        .map(|ch| extract_mask_plane(&ch.data, doc.depth))
        .collect();
    // Order merged channels: color planes 0..color_channels, optional merged alpha (-1), then extra Alpha/Spot planes
    let mut ordered_planes = Vec::with_capacity(
        color_channels + usize::from(include_merged_alpha) + extra_alpha_planes.len(),
    );
    for cid in 0..color_channels as i16 {
        if let Some((_, p)) = merged_planes.iter().find(|(id, _)| *id == cid) {
            ordered_planes.push(p.as_slice());
        }
    }
    if include_merged_alpha {
        if let Some((_, a)) = merged_planes.iter().find(|(id, _)| *id == -1) {
            ordered_planes.push(a.as_slice());
        }
    }
    for ep in &extra_alpha_planes {
        ordered_planes.push(ep.as_slice());
    }
    let merged_comp = if doc.depth == PixelDepth::F32 {
        PsdCompression::Raw
    } else {
        PsdCompression::PackBits
    };
    out.extend_from_slice(&(merged_comp as u16).to_be_bytes());
    let bps = match doc.depth {
        PixelDepth::U8 => 1usize,
        PixelDepth::U16 => 2usize,
        PixelDepth::F32 => 4usize,
    };
    let row_bytes = (doc.width as usize) * bps;
    match merged_comp {
        PsdCompression::Raw => {
            for p in ordered_planes {
                out.extend_from_slice(p);
            }
        }
        PsdCompression::PackBits => {
            let mut all_rows = Vec::with_capacity(ordered_planes.len() * doc.height as usize);
            for p in ordered_planes {
                for y in 0..doc.height as usize {
                    all_rows.push(packbits_encode_row(&p[y * row_bytes..(y + 1) * row_bytes]));
                }
            }
            if is_psb {
                for r in &all_rows {
                    out.extend_from_slice(&(r.len() as u32).to_be_bytes());
                }
            } else {
                for r in &all_rows {
                    out.extend_from_slice(&(r.len() as u16).to_be_bytes());
                }
            }
            for r in all_rows {
                out.extend_from_slice(&r);
            }
        }
        _ => unreachable!(),
    }

    Ok(out)
}

fn extract_mask_plane(mask: &Surface, depth: PixelDepth) -> Vec<u8> {
    let n = mask.pixel_count();
    let mut out = Vec::with_capacity(
        n * match depth {
            PixelDepth::U8 => 1,
            PixelDepth::U16 => 2,
            PixelDepth::F32 => 4,
        },
    );
    for y in 0..mask.height() {
        for x in 0..mask.width() {
            let v = mask.get_pixel_f32(x, y).r;
            match depth {
                PixelDepth::U8 => out.push((v.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8),
                PixelDepth::U16 => {
                    let u = (v.clamp(0.0, 1.0) * 65_535.0 + 0.5).floor() as u16;
                    out.extend_from_slice(&u.to_be_bytes());
                }
                PixelDepth::F32 => out.extend_from_slice(&v.to_be_bytes()),
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// PSD / PSB Reader
// ---------------------------------------------------------------------------

struct RawLayerRecord {
    top: i32,
    left: i32,
    bottom: i32,
    right: i32,
    channels: Vec<(i16, usize)>,
    blend_key: [u8; 4],
    opacity: f32,
    clipped: bool,
    visible: bool,
    locks: LayerLocks,
    name: String,
    fill_opacity: f32,
    knockout: Option<LayerKnockout>,
    blend_if: Option<BlendIfSettings>,
    mask_rect: Option<(i32, i32, i32, i32)>,
    mask_default: u8,
    mask_enabled: bool,
    mask_inverted: bool,
    mask_density: f32,
    mask_feather: f32,
    mask_is_rendered: bool,
    vector_mask_density: f32,
    vector_mask_feather: f32,
    section_divider: Option<(u32, Option<[u8; 4]>)>,
    solid_fill: Option<Pixel>,
    adjustment: Option<AdjustmentSpec>,
    text_data: Option<TextLayerData>,
    vmsk_data: Option<(VectorPath, bool, bool)>,
    vstk_data: Option<(VectorFill, Option<VectorStroke>, bool)>,
    sold_raw: Option<Vec<u8>>,
    styles: Option<LayerStyleSpec>,
    color_label: u8,
    blend_clipped_as_group: bool,
    blend_interior_as_group: bool,
    restricted_channels: ChannelRestrictions,
    source_tags: Vec<([u8; 4], Vec<u8>)>,
    artboard_rect: Option<(i32, i32, u32, u32, Pixel)>,
}

/// Decodes an Adobe Photoshop PSD (v1) or PSB (v2) file into a full layered `Document`.
pub fn decode_psd(bytes: &[u8], name: impl Into<String>) -> IoResult<Document> {
    let mut r = Reader::new(bytes);
    if r.read_bytes(4)? != b"8BPS" {
        return Err(IoError::InvalidFormat(
            "not a PSD/PSB file (missing 8BPS signature)".into(),
        ));
    }
    let version = r.read_u16()?;
    let is_psb = match version {
        1 => false,
        2 => true,
        other => {
            return Err(IoError::Unsupported(format!(
                "unsupported PSD version {other}"
            )))
        }
    };
    r.skip(6)?; // reserved
    let _channels = r.read_u16()?;
    let height = r.read_u32()?;
    let width = r.read_u32()?;
    let depth_bits = r.read_u16()?;
    let depth = match depth_bits {
        8 => PixelDepth::U8,
        16 => PixelDepth::U16,
        32 => PixelDepth::F32,
        other => {
            return Err(IoError::Unsupported(format!(
                "unsupported PSD bit depth {other}"
            )))
        }
    };
    let color_mode = psd_to_color_mode(r.read_u16()?)?;
    let color_encoding = if depth == PixelDepth::F32 {
        ColorEncoding::LinearRgb
    } else {
        ColorEncoding::SRgb
    };

    let mut doc = Document::new_with_format(name, width, height, color_mode, depth, color_encoding);

    // 2. Color Mode Data Section
    let color_mode_len = r.read_u32()? as usize;
    r.skip(color_mode_len)?;

    // 3. Image Resources Section
    let res_len = r.read_u32()? as usize;
    let res_end = r.pos + res_len;
    let mut alpha_names_1006: Vec<String> = Vec::new();
    let mut alpha_names_1045: Vec<String> = Vec::new();
    let mut display_info: Vec<(bool, Pixel, f32)> = Vec::new();
    while r.pos + 12 <= res_end {
        if r.read_bytes(4)? != b"8BIM" {
            break;
        }
        let res_id = r.read_u16()?;
        let name_len = r.read_u8()? as usize;
        let res_name = String::from_utf8_lossy(r.read_bytes(name_len)?).into_owned();
        if !(1 + name_len).is_multiple_of(2) {
            r.skip(1)?;
        }
        let data_len = r.read_u32()? as usize;
        let data = r.read_bytes(data_len)?;
        if !data_len.is_multiple_of(2) && r.pos < res_end {
            r.skip(1)?;
        }
        match res_id {
            1005 if data.len() >= 16 => {
                let fx = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                if fx > 0 {
                    doc.dpi = (fx as f64 / 65_536.0) as f32;
                }
            }
            1006 => {
                alpha_names_1006 = decode_res_1006_names(data);
            }
            1045 => {
                alpha_names_1045 = decode_res_1045_names(data);
            }
            1077 => {
                display_info = decode_display_info(1077, data);
            }
            1007 if display_info.is_empty() => {
                display_info = decode_display_info(1007, data);
            }
            1053 => {
                // Regenerated from doc.alpha_channels on encode
            }
            1032 if data.len() >= 16 => {
                let count = u32::from_be_bytes([data[12], data[13], data[14], data[15]]) as usize;
                let mut off = 16;
                for _ in 0..count {
                    if off + 5 > data.len() {
                        break;
                    }
                    let loc = i32::from_be_bytes([
                        data[off],
                        data[off + 1],
                        data[off + 2],
                        data[off + 3],
                    ]) as f32
                        / 32.0;
                    let dir = data[off + 4];
                    doc.guides.push(if dir == 0 {
                        Guide::Vertical(loc)
                    } else {
                        Guide::Horizontal(loc)
                    });
                    off += 5;
                }
            }
            1039 if !data.is_empty() => {
                doc.icc_profile = Some(Arc::new(data.to_vec()));
            }
            1025 | 2000..=2997 if data.len() >= 26 => {
                let vpath = decode_psd_path_records(data, width, height);
                if !vpath.is_empty() {
                    let label = if res_name.is_empty() {
                        if res_id == 1025 {
                            "Work Path".to_string()
                        } else {
                            format!("Path {}", res_id - 1999)
                        }
                    } else {
                        res_name
                    };
                    doc.saved_paths.push((label, vpath));
                }
            }
            // Skip thumbnail / digest resources that would become stale after edits
            1033 | 1036 | 1061 => {}
            _ => {
                doc.psd_extra_resources
                    .push((res_id, res_name, data.to_vec()));
            }
        }
    }
    r.pos = res_end;

    // 4. Layer and Mask Information Section
    let lm_len = r.read_len(is_psb)?;
    let lm_end = r.pos + lm_len;
    let mut merged_has_transparency = false;
    if lm_len > 0 && r.pos < lm_end {
        let mut li_len = r.read_len(is_psb)?;
        let orig_li_end = r.pos + li_len;
        // Photoshop stores 16-bit and 32-bit layers inside Global Additional Layer Info
        // blocks (`Lr16` / `Lr32`) with `li_len == 0` in the legacy Layer Info header.
        if li_len == 0 && r.pos + 4 <= lm_end {
            let glm_len = r.read_u32()? as usize;
            r.pos = (r.pos + glm_len).min(lm_end);
            while r.pos + 12 <= lm_end {
                let sig = r.read_bytes(4)?;
                if sig != b"8BIM" && sig != b"8B64" {
                    break;
                }
                let key: [u8; 4] = r.read_bytes(4)?.try_into().unwrap();
                let blk_len = if is_psb && (sig == b"8B64" || is_psb_64bit_tag(&key)) {
                    r.read_u64()? as usize
                } else {
                    r.read_u32()? as usize
                };
                if (key == *b"Lr16" || key == *b"Lr32") && blk_len >= 2 && r.pos + blk_len <= lm_end
                {
                    li_len = blk_len;
                    break;
                }
                let padded = (blk_len + 3) & !3;
                r.pos = (r.pos + padded).min(lm_end);
            }
        }
        if li_len > 0 {
            let count_raw = r.read_i16()?;
            if count_raw < 0 {
                merged_has_transparency = true;
            }
            let layer_count = count_raw.unsigned_abs() as usize;
            let mut raw_records = Vec::with_capacity(layer_count);

            for _ in 0..layer_count {
                let top = r.read_i32()?;
                let left = r.read_i32()?;
                let bottom = r.read_i32()?;
                let right = r.read_i32()?;
                let num_ch = r.read_u16()? as usize;
                let mut channels = Vec::with_capacity(num_ch);
                for _ in 0..num_ch {
                    let cid = r.read_i16()?;
                    let clen = r.read_len(is_psb)?;
                    channels.push((cid, clen));
                }
                if r.read_bytes(4)? != b"8BIM" {
                    return Err(IoError::InvalidFormat(
                        "missing 8BIM blend signature in layer".into(),
                    ));
                }
                let blend_key: [u8; 4] = r.read_bytes(4)?.try_into().unwrap();
                let opacity = r.read_u8()? as f32 / 255.0;
                let clipped = r.read_u8()? != 0;
                let flags = r.read_u8()?;
                let _filler = r.read_u8()?;
                let mut locks = LayerLocks {
                    lock_transparent_pixels: (flags & 0x01) != 0,
                    ..Default::default()
                };
                let visible = (flags & 0x02) == 0;

                let extra_len = r.read_u32()? as usize;
                let extra_end = r.pos + extra_len;

                // Mask data (full Photoshop mask record including parameters, density, feather, real rect)
                let mask_len = r.read_u32()? as usize;
                let mask_bytes = r.read_bytes(mask_len)?;
                let mut mask_rect = None;
                let mut mask_default = 255u8;
                let mut mask_enabled = true;
                let mut mask_inverted = false;
                let mut mask_density = 1.0f32;
                let mut mask_feather = 0.0f32;
                let mut mask_is_rendered = false;
                let mut vector_mask_density = 1.0f32;
                let mut vector_mask_feather = 0.0f32;
                if mask_len >= 20 {
                    let mt = i32::from_be_bytes([
                        mask_bytes[0],
                        mask_bytes[1],
                        mask_bytes[2],
                        mask_bytes[3],
                    ]);
                    let ml = i32::from_be_bytes([
                        mask_bytes[4],
                        mask_bytes[5],
                        mask_bytes[6],
                        mask_bytes[7],
                    ]);
                    let mb = i32::from_be_bytes([
                        mask_bytes[8],
                        mask_bytes[9],
                        mask_bytes[10],
                        mask_bytes[11],
                    ]);
                    let mr = i32::from_be_bytes([
                        mask_bytes[12],
                        mask_bytes[13],
                        mask_bytes[14],
                        mask_bytes[15],
                    ]);
                    mask_default = mask_bytes[16];
                    let mflags = mask_bytes[17];
                    mask_enabled = (mflags & 0x02) == 0;
                    mask_inverted = (mflags & 0x04) != 0;
                    mask_is_rendered = (mflags & 0x08) != 0;
                    mask_rect = Some((mt, ml, mb, mr));
                    let has_params = (mflags & 0x10) != 0;
                    let fits_params = |off: usize| -> bool {
                        if !has_params || off >= mask_len {
                            return false;
                        }
                        let pf = mask_bytes[off];
                        if (pf & 0xF0) != 0 {
                            return false;
                        }
                        let sz = 1
                            + usize::from((pf & 1) != 0)
                            + if (pf & 2) != 0 { 8 } else { 0 }
                            + usize::from((pf & 4) != 0)
                            + if (pf & 8) != 0 { 8 } else { 0 };
                        off + sz <= mask_len && mask_len <= off + sz + 3
                    };
                    let real_first = has_params && !fits_params(18) && fits_params(36);
                    let mut mpos = 18usize;
                    if real_first && mpos + 18 <= mask_len {
                        let rf = mask_bytes[mpos];
                        let rbg = mask_bytes[mpos + 1];
                        let rt = i32::from_be_bytes([
                            mask_bytes[mpos + 2],
                            mask_bytes[mpos + 3],
                            mask_bytes[mpos + 4],
                            mask_bytes[mpos + 5],
                        ]);
                        let rl = i32::from_be_bytes([
                            mask_bytes[mpos + 6],
                            mask_bytes[mpos + 7],
                            mask_bytes[mpos + 8],
                            mask_bytes[mpos + 9],
                        ]);
                        let rb = i32::from_be_bytes([
                            mask_bytes[mpos + 10],
                            mask_bytes[mpos + 11],
                            mask_bytes[mpos + 12],
                            mask_bytes[mpos + 13],
                        ]);
                        let rr = i32::from_be_bytes([
                            mask_bytes[mpos + 14],
                            mask_bytes[mpos + 15],
                            mask_bytes[mpos + 16],
                            mask_bytes[mpos + 17],
                        ]);
                        mask_enabled = (rf & 0x02) == 0;
                        mask_inverted = (rf & 0x04) != 0;
                        mask_default = rbg;
                        if rb > rt && rr > rl {
                            mask_rect = Some((rt, rl, rb, rr));
                        }
                        mpos += 18;
                    }
                    if has_params && mpos < mask_len {
                        let pf = mask_bytes[mpos];
                        mpos += 1;
                        if (pf & 1) != 0 && mpos < mask_len {
                            mask_density = mask_bytes[mpos] as f32 / 255.0;
                            mpos += 1;
                        }
                        if (pf & 2) != 0 && mpos + 8 <= mask_len {
                            mask_feather =
                                f64::from_be_bytes(mask_bytes[mpos..mpos + 8].try_into().unwrap())
                                    as f32;
                            mpos += 8;
                        }
                        if (pf & 4) != 0 && mpos < mask_len {
                            vector_mask_density = mask_bytes[mpos] as f32 / 255.0;
                            mpos += 1;
                        }
                        if (pf & 8) != 0 && mpos + 8 <= mask_len {
                            vector_mask_feather =
                                f64::from_be_bytes(mask_bytes[mpos..mpos + 8].try_into().unwrap())
                                    as f32;
                        }
                    }
                }

                // Blending ranges (Blend If)
                let br_len = r.read_u32()? as usize;
                let br_data = r.read_bytes(br_len)?;
                let blend_if = read_blend_if(br_data);

                // Pascal name (padded to multiple of 4)
                let name_len = r.read_u8()? as usize;
                let name_bytes = r.read_bytes(name_len)?;
                let mut name = String::from_utf8_lossy(name_bytes).into_owned();
                let mut total_name = 1 + name_len;
                while !total_name.is_multiple_of(4) && r.pos < extra_end {
                    r.skip(1)?;
                    total_name += 1;
                }

                // Tagged blocks
                let mut fill_opacity = 1.0f32;
                let mut knockout = None;
                let mut section_divider = None;
                let mut solid_fill = None;
                let mut adjustment = None;
                let mut text_data = None;
                let mut vmsk_data = None;
                let mut vstk_data = None;
                let mut sold_raw = None;
                let mut styles = None;
                let mut color_label = 0u8;
                let mut blend_clipped_as_group = true;
                let mut blend_interior_as_group = false;
                let mut restricted_channels = ChannelRestrictions::NONE;
                let mut source_tags: Vec<([u8; 4], Vec<u8>)> = Vec::new();
                let mut artboard_rect: Option<(i32, i32, u32, u32, Pixel)> = None;

                while r.pos + 12 <= extra_end {
                    let sig = r.read_bytes(4)?;
                    if sig != b"8BIM" && sig != b"8B64" {
                        break;
                    }
                    let key: [u8; 4] = r.read_bytes(4)?.try_into().unwrap();
                    let use_64 = is_psb && (sig == b"8B64" || is_psb_64bit_tag(&key));
                    let blen = if use_64 {
                        usize::try_from(r.read_u64()?)
                            .map_err(|_| IoError::CorruptData("tag length overflow".into()))?
                    } else {
                        r.read_u32()? as usize
                    };
                    if r.pos + blen > extra_end {
                        break;
                    }
                    let bdata = r.read_bytes(blen)?;
                    // Preserve native Adobe binary tagged blocks for lossless Photoshop round-trip
                    let should_preserve = matches!(
                        &key,
                        b"TySh"
                            | b"SoLd"
                            | b"PlLd"
                            | b"SoLE"
                            | b"lfx2"
                            | b"lmfx"
                            | b"fxrp"
                            | b"vogk"
                            | b"vmsk"
                            | b"vsms"
                            | b"vstk"
                            | b"vscg"
                            | b"SoCo"
                            | b"GdFl"
                            | b"PtFl"
                            | b"artb"
                            | b"artd"
                            | b"abdd"
                            | b"lyid"
                            | b"lnsr"
                            | b"shmd"
                            | b"fxid"
                            | b"FEid"
                    );
                    if should_preserve {
                        source_tags.push((key, bdata.to_vec()));
                    }
                    match &key {
                        b"luni" if bdata.len() >= 4 => {
                            let n_chars =
                                u32::from_be_bytes([bdata[0], bdata[1], bdata[2], bdata[3]])
                                    as usize;
                            if 4 + n_chars * 2 <= bdata.len() {
                                let units: Vec<u16> = bdata[4..4 + n_chars * 2]
                                    .chunks_exact(2)
                                    .map(|c| u16::from_be_bytes([c[0], c[1]]))
                                    .collect();
                                name = String::from_utf16_lossy(&units);
                            }
                        }
                        b"iOpa" if !bdata.is_empty() => {
                            fill_opacity = bdata[0] as f32 / 255.0;
                        }
                        b"knko" if !bdata.is_empty() => {
                            knockout = match bdata[0] {
                                1 => Some(LayerKnockout::Shallow),
                                2 => Some(LayerKnockout::Deep),
                                _ => None,
                            };
                        }
                        b"lspf" if bdata.len() >= 4 => {
                            let bits = u32::from_be_bytes([bdata[0], bdata[1], bdata[2], bdata[3]]);
                            locks.lock_transparent_pixels |= (bits & (1 << 0)) != 0;
                            locks.lock_image_pixels |= (bits & (1 << 1)) != 0;
                            locks.lock_position |= (bits & (1 << 2)) != 0;
                            locks.lock_all |= (bits & (1 << 31)) != 0;
                        }
                        b"lsct" | b"lsdk" if bdata.len() >= 4 => {
                            let kind = u32::from_be_bytes([bdata[0], bdata[1], bdata[2], bdata[3]]);
                            let gkey = if bdata.len() >= 12 && &bdata[4..8] == b"8BIM" {
                                Some([bdata[8], bdata[9], bdata[10], bdata[11]])
                            } else {
                                None
                            };
                            section_divider = Some((kind, gkey));
                        }
                        b"artb" => {
                            artboard_rect = decode_artb_rect(bdata);
                        }
                        b"SoCo" => {
                            if let Some(px) = decode_soco_color(bdata) {
                                solid_fill = Some(px);
                            }
                        }
                        b"vscg" if bdata.len() >= 16 && &bdata[0..4] == b"SoCo" => {
                            if let Some(px) = decode_soco_color(&bdata[4..]) {
                                solid_fill = Some(px);
                            }
                        }
                        b"lclr" if bdata.len() >= 2 => {
                            color_label = bdata[1].min(7);
                        }
                        b"clbl" if !bdata.is_empty() => {
                            blend_clipped_as_group = bdata[0] != 0;
                        }
                        b"infx" if !bdata.is_empty() => {
                            blend_interior_as_group = bdata[0] != 0;
                        }
                        b"brst" if bdata.len() <= 12 && bdata.len().is_multiple_of(4) => {
                            let mut has_r = false;
                            let mut has_g = false;
                            let mut has_b = false;
                            for chunk in bdata.chunks_exact(4) {
                                match u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) {
                                    0 => has_r = true,
                                    1 => has_g = true,
                                    2 => has_b = true,
                                    _ => {}
                                }
                            }
                            restricted_channels = ChannelRestrictions {
                                keep_red: has_r,
                                keep_green: has_g,
                                keep_blue: has_b,
                            };
                        }
                        b"TySh" => {
                            if let Some(t) = decode_tysh(bdata) {
                                text_data = Some(t);
                            }
                        }
                        b"vmsk" | b"vsms" => {
                            if let Some(vm) = decode_vmsk(bdata, width, height) {
                                vmsk_data = Some(vm);
                            }
                        }
                        b"vstk" => {
                            if let Some(vs) = decode_vstk(bdata) {
                                vstk_data = Some(vs);
                            }
                        }
                        b"SoLd" | b"PlLd" => {
                            sold_raw = Some(bdata.to_vec());
                        }
                        b"lfx2" => {
                            if let Some(fx) = decode_lfx2(bdata) {
                                styles = Some(fx);
                            }
                        }
                        _ => {
                            if let Some(adj) = decode_adjustment_tag(&key, bdata) {
                                adjustment = Some(adj);
                            }
                        }
                    }
                    if !blen.is_multiple_of(2) && r.pos < extra_end {
                        r.skip(1)?;
                    }
                }
                r.pos = extra_end;

                raw_records.push(RawLayerRecord {
                    top,
                    left,
                    bottom,
                    right,
                    channels,
                    blend_key,
                    opacity,
                    clipped,
                    visible,
                    locks,
                    name,
                    fill_opacity,
                    knockout,
                    blend_if,
                    mask_rect,
                    mask_default,
                    mask_enabled,
                    mask_inverted,
                    mask_density,
                    mask_feather,
                    mask_is_rendered,
                    vector_mask_density,
                    vector_mask_feather,
                    section_divider,
                    solid_fill,
                    adjustment,
                    text_data,
                    vmsk_data,
                    vstk_data,
                    sold_raw,
                    styles,
                    color_label,
                    blend_clipped_as_group,
                    blend_interior_as_group,
                    restricted_channels,
                    source_tags,
                    artboard_rect,
                });
            }

            // Decode channel image data for every layer in matching order
            let mut decoded_layers: Vec<(RawLayerRecord, std::collections::HashMap<i16, Vec<u8>>)> =
                Vec::with_capacity(raw_records.len());
            for rec in raw_records {
                let lw = (rec.right - rec.left).max(0) as usize;
                let lh = (rec.bottom - rec.top).max(0) as usize;
                let mut ch_map = std::collections::HashMap::new();
                for &(cid, clen) in &rec.channels {
                    let raw = r.read_bytes(clen)?;
                    let (cw, ch) = if cid == -2 {
                        if let Some((mt, ml, mb, mr)) = rec.mask_rect {
                            ((mr - ml).max(0) as usize, (mb - mt).max(0) as usize)
                        } else {
                            (lw, lh)
                        }
                    } else {
                        (lw, lh)
                    };
                    if cw > 0 && ch > 0 {
                        let decoded = decode_channel_data(raw, cw, ch, depth, is_psb)?;
                        ch_map.insert(cid, decoded);
                    }
                }
                decoded_layers.push((rec, ch_map));
            }

            // Reconstruct nested group hierarchy from bottom-to-top PSD order
            // Remember: in bottom-to-top order, `lsct == 3` opens a child bucket and `lsct == 1 | 2` closes it with the group header!
            // Walk TOP-TO-BOTTOM (reversed!) so every group header appears BEFORE its children — natural tree push/pop!
            let mut group_stack: Vec<LayerId> = Vec::new();
            let mut built_reversed: Vec<Layer> = Vec::new();
            for (rec, ch_map) in decoded_layers.into_iter().rev() {
                if let Some((kind, gkey)) = rec.section_divider {
                    if kind == 3 {
                        group_stack.pop();
                        continue;
                    }
                    if kind == 1 || kind == 2 {
                        let id = doc.alloc_layer_id();
                        let pass_through = gkey == Some(*b"pass") || rec.blend_key == *b"pass";
                        let mut layer =
                            Layer::with_id(id, rec.name, LayerContent::Group { pass_through });
                        layer.parent_id = group_stack.last().copied();
                        layer.visible = rec.visible;
                        layer.opacity = rec.opacity;
                        layer.clipped = rec.clipped;
                        layer.locks = rec.locks;
                        layer.group_expanded = kind == 1;
                        layer.color_label = rec.color_label;
                        layer.styles = rec.styles;
                        layer.blending.fill_opacity = rec.fill_opacity;
                        layer.blending.knockout = rec.knockout;
                        layer.blending.blend_if = rec.blend_if;
                        layer.blending.blend_clipped_as_group = rec.blend_clipped_as_group;
                        layer.blending.blend_interior_as_group = rec.blend_interior_as_group;
                        layer.blending.restricted_channels = rec.restricted_channels;
                        layer.psd_source_tags = rec.source_tags;
                        if let Some((ax, ay, aw, ah, abg)) = rec.artboard_rect {
                            doc.artboards.push(Artboard {
                                id,
                                name: layer.name.clone(),
                                x: ax,
                                y: ay,
                                width: aw,
                                height: ah,
                                background: abg,
                            });
                        }
                        if let Some((vpath, inv, dis)) = rec.vmsk_data {
                            layer.vector_mask_data =
                                Some(Arc::new(build_vector_mask(vpath, inv, dis)));
                        }
                        if let Some(bm) = BlendMode::from_psd_key(gkey.unwrap_or(rec.blend_key)) {
                            layer.blend_mode = bm;
                        }
                        built_reversed.push(layer);
                        group_stack.push(id);
                        continue;
                    }
                }

                let id = doc.alloc_layer_id();
                let mut attached_vmask: Option<VectorMaskData> = None;
                let content = if let Some(text) = rec.text_data {
                    if let Some((vpath, inv, dis)) = rec.vmsk_data {
                        attached_vmask = Some(build_vector_mask(vpath, inv, dis));
                    }
                    LayerContent::Text(Box::new(text))
                } else if let Some((mut fill, stroke, anti_alias)) = rec.vstk_data {
                    if let (VectorFill::Solid(_), Some(px)) = (&fill, rec.solid_fill) {
                        fill = VectorFill::Solid(px);
                    }
                    let path = rec
                        .vmsk_data
                        .map(|(p, _, _)| p)
                        .unwrap_or_else(VectorPath::empty);
                    LayerContent::VectorShape(Box::new(VectorShapeData {
                        path,
                        fill,
                        stroke,
                        anti_alias,
                    }))
                } else if let Some(sold_bytes) = rec.sold_raw {
                    if let Some((vpath, inv, dis)) = rec.vmsk_data {
                        attached_vmask = Some(build_vector_mask(vpath, inv, dis));
                    }
                    let lw = (rec.right - rec.left).max(0) as u32;
                    let lh = (rec.bottom - rec.top).max(0) as u32;
                    let surf = if lw > 0 && lh > 0 {
                        assemble_surface_from_planes(lw, lh, color_mode, depth, &ch_map)?
                    } else {
                        Surface::new_with_depth(1, 1, depth, color_encoding)
                    };
                    if let Some(so) = decode_sold(&sold_bytes, surf.clone()) {
                        LayerContent::SmartObject(Box::new(so))
                    } else {
                        LayerContent::Raster(Arc::new(surf))
                    }
                } else if let Some(px) = rec.solid_fill {
                    if let Some((vpath, inv, dis)) = rec.vmsk_data {
                        if !vpath.is_empty() {
                            // Solid Color + Vector Mask in Photoshop is a Vector Shape layer!
                            LayerContent::VectorShape(Box::new(VectorShapeData {
                                path: vpath,
                                fill: VectorFill::Solid(px),
                                stroke: None,
                                anti_alias: true,
                            }))
                        } else {
                            attached_vmask = Some(build_vector_mask(vpath, inv, dis));
                            LayerContent::SolidFill(px)
                        }
                    } else {
                        LayerContent::SolidFill(px)
                    }
                } else if let Some(adj) = rec.adjustment {
                    if let Some((vpath, inv, dis)) = rec.vmsk_data {
                        attached_vmask = Some(build_vector_mask(vpath, inv, dis));
                    }
                    LayerContent::Adjustment(adj)
                } else {
                    if let Some((vpath, inv, dis)) = rec.vmsk_data {
                        attached_vmask = Some(build_vector_mask(vpath, inv, dis));
                    }
                    let lw = (rec.right - rec.left).max(0) as u32;
                    let lh = (rec.bottom - rec.top).max(0) as u32;
                    let surf = if lw > 0 && lh > 0 {
                        assemble_surface_from_planes(lw, lh, color_mode, depth, &ch_map)?
                    } else {
                        Surface::new_with_depth(1, 1, depth, color_encoding)
                    };
                    LayerContent::Raster(Arc::new(surf))
                };

                let mut layer = Layer::with_id(id, rec.name, content);
                layer.parent_id = group_stack.last().copied();
                layer.visible = rec.visible;
                layer.opacity = rec.opacity;
                layer.clipped = rec.clipped;
                let is_vector_shape = matches!(
                    layer.content,
                    LayerContent::VectorShape(_) | LayerContent::Text(_)
                );
                if !is_vector_shape {
                    layer.offset_x = rec.left;
                    layer.offset_y = rec.top;
                } else {
                    let lw = (rec.right - rec.left).max(0) as u32;
                    let lh = (rec.bottom - rec.top).max(0) as u32;
                    if lw > 0 && lh > 0 && ch_map.contains_key(&0) {
                        if let Ok(raw_surf) =
                            assemble_surface_from_planes(lw, lh, color_mode, depth, &ch_map)
                        {
                            let mut placed = Surface::new_with_depth(
                                width.max(1),
                                height.max(1),
                                depth,
                                color_encoding,
                            );
                            for y in 0..height {
                                let sy = y as i32 - rec.top;
                                if sy < 0 || sy >= lh as i32 {
                                    continue;
                                }
                                for x in 0..width {
                                    let sx = x as i32 - rec.left;
                                    if sx < 0 || sx >= lw as i32 {
                                        continue;
                                    }
                                    placed.set_pixel_f32(
                                        x,
                                        y,
                                        raw_surf.get_pixel_f32(sx as u32, sy as u32),
                                    );
                                }
                            }
                            layer.psd_raster_cache = Some(Arc::new(placed));
                        }
                    }
                }
                layer.locks = rec.locks;
                layer.color_label = rec.color_label;
                layer.styles = rec.styles;
                layer.vector_mask_data = attached_vmask.map(|mut vm| {
                    vm.density = rec.vector_mask_density;
                    vm.feather = rec.vector_mask_feather;
                    Arc::new(vm)
                });
                layer.blending.fill_opacity = rec.fill_opacity;
                layer.blending.knockout = rec.knockout;
                layer.blending.blend_if = rec.blend_if;
                layer.blending.blend_clipped_as_group = rec.blend_clipped_as_group;
                layer.blending.blend_interior_as_group = rec.blend_interior_as_group;
                layer.blending.restricted_channels = rec.restricted_channels;
                layer.psd_source_tags = rec.source_tags;
                if layer.name == "Background" && built_reversed.is_empty() {
                    // Track bottom-most Photoshop Background layer (re-checked after reverse below)
                }
                if let Some(bm) = BlendMode::from_psd_key(rec.blend_key) {
                    layer.blend_mode = bm;
                }
                if let Some((mt, ml, mb, mr)) = rec.mask_rect {
                    let has_user_channel = ch_map.contains_key(&-2);
                    let has_only_vmsk = rec.mask_is_rendered && layer.vector_mask_data.is_some();
                    if has_only_vmsk && has_user_channel {
                        let def_f = rec.mask_default as f32 / 255.0;
                        let mut cov = vec![def_f; (width as usize) * (height as usize)];
                        if let Some(mbytes) = ch_map.get(&-2) {
                            let mw = (mr - ml).max(0) as usize;
                            let mh = (mb - mt).max(0) as usize;
                            for my in 0..mh {
                                let cy = mt + my as i32;
                                if cy < 0 || cy >= height as i32 {
                                    continue;
                                }
                                for mx in 0..mw {
                                    let cx = ml + mx as i32;
                                    if cx < 0 || cx >= width as i32 {
                                        continue;
                                    }
                                    let idx = my * mw + mx;
                                    let val = match depth {
                                        PixelDepth::U8 => {
                                            mbytes.get(idx).copied().unwrap_or(255) as f32 / 255.0
                                        }
                                        PixelDepth::U16 => {
                                            mbytes.get(idx * 2..idx * 2 + 2).map_or(1.0, |s| {
                                                u16::from_be_bytes([s[0], s[1]]) as f32 / 65_535.0
                                            })
                                        }
                                        PixelDepth::F32 => {
                                            mbytes.get(idx * 4..idx * 4 + 4).map_or(1.0, |s| {
                                                f32::from_be_bytes([s[0], s[1], s[2], s[3]])
                                                    .clamp(0.0, 1.0)
                                            })
                                        }
                                    };
                                    cov[(cy as usize) * (width as usize) + (cx as usize)] = val;
                                }
                            }
                        }
                        layer.vector_mask = Some(Arc::new(cov));
                    } else if (has_user_channel || rec.mask_default == 0) && !has_only_vmsk {
                        let mut msurf = Surface::filled(
                            width.max(1),
                            height.max(1),
                            [rec.mask_default, rec.mask_default, rec.mask_default, 255],
                        );
                        if let Some(mbytes) = ch_map.get(&-2) {
                            let mw = (mr - ml).max(0) as usize;
                            let mh = (mb - mt).max(0) as usize;
                            for my in 0..mh {
                                let cy = mt + my as i32;
                                if cy < 0 || cy >= height as i32 {
                                    continue;
                                }
                                for mx in 0..mw {
                                    let cx = ml + mx as i32;
                                    if cx < 0 || cx >= width as i32 {
                                        continue;
                                    }
                                    let idx = my * mw + mx;
                                    let val = match depth {
                                        PixelDepth::U8 => mbytes.get(idx).copied().unwrap_or(255),
                                        PixelDepth::U16 => {
                                            mbytes.get(idx * 2..idx * 2 + 2).map_or(255, |s| {
                                                (u16::from_be_bytes([s[0], s[1]]) >> 8) as u8
                                            })
                                        }
                                        PixelDepth::F32 => {
                                            mbytes.get(idx * 4..idx * 4 + 4).map_or(255, |s| {
                                                (f32::from_be_bytes([s[0], s[1], s[2], s[3]])
                                                    .clamp(0.0, 1.0)
                                                    * 255.0
                                                    + 0.5)
                                                    as u8
                                            })
                                        }
                                    };
                                    msurf.set_pixel(cx as u32, cy as u32, [val, val, val, 255]);
                                }
                            }
                        }
                        layer.mask = Some(Arc::new(msurf));
                        layer.mask_properties.enabled = rec.mask_enabled;
                        layer.mask_properties.inverted = rec.mask_inverted;
                        layer.mask_properties.density = rec.mask_density;
                        layer.mask_properties.feather = rec.mask_feather;
                    }
                }
                built_reversed.push(layer);
            }
            // Restore bottom-to-top order
            built_reversed.reverse();
            if let Some(first) = built_reversed.first_mut() {
                if first.name == "Background" && !merged_has_transparency {
                    first.is_background = true;
                }
            }
            doc.layers = built_reversed;
            doc.active_layer_id = doc.layers.last().map(|l| l.id);
        }
        // Parse trailing Global Additional Layer Information blocks (`lnk2`, `lnkD`, `lnkE`,
        // `FEid`, `FXid`, `Txt2`, `artd`, `abdd`, `Patt`, `FMsk`, `cinf`, etc.)
        r.pos = orig_li_end.min(lm_end);
        if r.pos + 4 <= lm_end {
            let glm_len = r.read_u32()? as usize;
            r.pos = (r.pos + glm_len).min(lm_end);
            while r.pos + 12 <= lm_end {
                let sig = r.read_bytes(4)?;
                if sig != b"8BIM" && sig != b"8B64" {
                    break;
                }
                let key: [u8; 4] = r.read_bytes(4)?.try_into().unwrap();
                let use_64 = is_psb && (sig == b"8B64" || is_psb_64bit_tag(&key));
                let blen = if use_64 {
                    usize::try_from(r.read_u64()?)
                        .map_err(|_| IoError::CorruptData("global tag length overflow".into()))?
                } else {
                    r.read_u32()? as usize
                };
                if r.pos + blen > lm_end {
                    break;
                }
                let bdata = r.read_bytes(blen)?;
                // Skip Lr16/Lr32 (already decoded into doc.layers)
                if &key != b"Lr16" && &key != b"Lr32" {
                    doc.psd_global_blocks.push((key, bdata.to_vec()));
                }
                let rem = blen % 4;
                if rem != 0 {
                    let pad = 4 - rem;
                    if r.pos + pad <= lm_end {
                        r.skip(pad)?;
                    }
                }
            }
        }
    }
    r.pos = lm_end;

    // 5. Decode Section 5 (Merged Image Data) whenever doc has no layers OR has extra Alpha/Spot channels
    let base_merged_count = color_mode.color_channels() + usize::from(merged_has_transparency);
    let extra_channel_count = (_channels as usize).saturating_sub(base_merged_count);
    let need_merged_decode = (doc.layers.is_empty() || extra_channel_count > 0)
        && r.remaining() >= 2
        && width > 0
        && height > 0;
    if need_merged_decode {
        let comp = r.read_u16()?;
        let bps = match depth {
            PixelDepth::U8 => 1usize,
            PixelDepth::U16 => 2usize,
            PixelDepth::F32 => 4usize,
        };
        let row_bytes = (width as usize) * bps;
        let ch_count = (_channels as usize).max(color_mode.color_channels());
        let mut raw_planes: Vec<Vec<u8>> = Vec::with_capacity(ch_count);
        match comp {
            0 => {
                let plane_bytes = row_bytes * (height as usize);
                for _ in 0..ch_count {
                    raw_planes.push(r.read_bytes(plane_bytes)?.to_vec());
                }
            }
            1 => {
                let total_rows = ch_count * (height as usize);
                let mut row_lens = Vec::with_capacity(total_rows);
                for _ in 0..total_rows {
                    let len = if is_psb {
                        r.read_u32()? as usize
                    } else {
                        r.read_u16()? as usize
                    };
                    row_lens.push(len);
                }
                let mut row_idx = 0;
                for _ in 0..ch_count {
                    let mut plane = Vec::with_capacity(row_bytes * height as usize);
                    for _ in 0..height as usize {
                        let raw_row = r.read_bytes(row_lens[row_idx])?;
                        row_idx += 1;
                        plane.extend_from_slice(&packbits_decode_row(raw_row, row_bytes)?);
                    }
                    raw_planes.push(plane);
                }
            }
            other => {
                return Err(IoError::Unsupported(format!(
                    "unsupported merged PSD compression {other}"
                )))
            }
        }
        if doc.layers.is_empty() {
            let mut ch_map = std::collections::HashMap::new();
            for (c, plane) in raw_planes
                .iter()
                .enumerate()
                .take(color_mode.color_channels())
            {
                ch_map.insert(c as i16, plane.clone());
            }
            if merged_has_transparency && raw_planes.len() > color_mode.color_channels() {
                ch_map.insert(-1, raw_planes[color_mode.color_channels()].clone());
            }
            let bg = assemble_surface_from_planes(width, height, color_mode, depth, &ch_map)?;
            doc.add_background_layer(bg);
        }
        // Extract extra Alpha & Spot Channels beyond base color (+ optional merged transparency)
        let names = if !alpha_names_1045.is_empty() {
            &alpha_names_1045
        } else {
            &alpha_names_1006
        };
        let extra_start = base_merged_count;
        for (i, plane) in raw_planes.iter().skip(extra_start).enumerate() {
            let ch_name = names
                .get(i)
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| format!("Alpha {}", i + 1));
            let (is_spot, color, opacity) = display_info.get(i).copied().unwrap_or((
                false,
                Pixel::new(1.0, 0.0, 0.0, 1.0),
                0.5,
            ));
            let data = scalar_plane_to_surface(plane, width, height, depth, color_encoding);
            doc.alpha_channels.push(AlphaChannel {
                name: ch_name,
                is_spot,
                color,
                opacity,
                data: Arc::new(data),
            });
        }
    }

    doc.sync_next_layer_id();
    Ok(doc)
}

/// Decodes Section 5 (Photoshop's saved merged composite preview) directly into a `Surface`.
pub fn decode_psd_merged_composite(bytes: &[u8]) -> IoResult<Surface> {
    let mut r = Reader::new(bytes);
    if r.read_bytes(4)? != b"8BPS" {
        return Err(IoError::InvalidFormat(
            "not a PSD/PSB file (missing 8BPS signature)".into(),
        ));
    }
    let version = r.read_u16()?;
    let is_psb = match version {
        1 => false,
        2 => true,
        other => {
            return Err(IoError::Unsupported(format!(
                "unsupported PSD version {other}"
            )))
        }
    };
    r.skip(6)?;
    let channels = r.read_u16()? as usize;
    let height = r.read_u32()?;
    let width = r.read_u32()?;
    let depth_bits = r.read_u16()?;
    let depth = match depth_bits {
        8 => PixelDepth::U8,
        16 => PixelDepth::U16,
        32 => PixelDepth::F32,
        other => {
            return Err(IoError::Unsupported(format!(
                "unsupported PSD bit depth {other}"
            )))
        }
    };
    let color_mode = psd_to_color_mode(r.read_u16()?)?;

    // Skip Color Mode Data, Image Resources, and Layer & Mask Info sections
    let color_mode_len = r.read_u32()? as usize;
    r.skip(color_mode_len)?;
    let res_len = r.read_u32()? as usize;
    r.skip(res_len)?;
    let lm_len = if is_psb {
        r.read_u64()? as usize
    } else {
        r.read_u32()? as usize
    };
    let lm_start = r.pos;
    let mut merged_has_alpha = false;
    if lm_len >= 8 {
        let li_len = if is_psb {
            r.read_u64()? as usize
        } else {
            r.read_u32()? as usize
        };
        if li_len >= 2 && r.pos + 2 <= lm_start + lm_len {
            let lc = r.read_i16()?;
            merged_has_alpha = lc < 0;
        }
    }
    r.pos = lm_start + lm_len;

    let comp = r.read_u16()?;
    let bps = match depth {
        PixelDepth::U8 => 1usize,
        PixelDepth::U16 => 2usize,
        PixelDepth::F32 => 4usize,
    };
    let row_bytes = (width as usize) * bps;
    let base_ch = color_mode.color_channels();
    let ch_count = channels.max(base_ch);
    let mut ch_map = std::collections::HashMap::new();
    match comp {
        0 => {
            let plane_bytes = row_bytes * (height as usize);
            for c in 0..ch_count {
                let data = r.read_bytes(plane_bytes)?.to_vec();
                if c < base_ch {
                    ch_map.insert(c as i16, data);
                } else if c == base_ch && merged_has_alpha {
                    ch_map.insert(-1, data);
                }
            }
        }
        1 => {
            let total_rows = ch_count * (height as usize);
            let mut row_lens = Vec::with_capacity(total_rows);
            for _ in 0..total_rows {
                let len = if is_psb {
                    r.read_u32()? as usize
                } else {
                    r.read_u16()? as usize
                };
                row_lens.push(len);
            }
            let mut row_idx = 0;
            for c in 0..ch_count {
                let mut plane = Vec::with_capacity(row_bytes * height as usize);
                for _ in 0..height as usize {
                    let raw_row = r.read_bytes(row_lens[row_idx])?;
                    row_idx += 1;
                    plane.extend_from_slice(&packbits_decode_row(raw_row, row_bytes)?);
                }
                if c < base_ch {
                    ch_map.insert(c as i16, plane);
                } else if c == base_ch && merged_has_alpha {
                    ch_map.insert(-1, plane);
                }
            }
        }
        other => {
            return Err(IoError::Unsupported(format!(
                "unsupported merged PSD compression {other}"
            )))
        }
    }
    assemble_surface_from_planes(width, height, color_mode, depth, &ch_map)
}
