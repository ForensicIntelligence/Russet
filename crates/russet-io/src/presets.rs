//! Adobe Photoshop Preset Interchange Codecs:
//! - `.aco` (Adobe Color Swatches v1 & v2 — RGB, HSB, CMYK, Grayscale)
//! - `.ase` (Adobe Swatch Exchange — RGB, CMYK, Grayscale swatches & groups)
//! - `.grd` (Photoshop Gradient Preset header & RGB stops)

use crate::error::{IoError, IoResult};

/// A named RGB swatch entry from `.aco` or `.ase`.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorSwatch {
    pub name: String,
    pub rgb: [u8; 3],
}

/// Encodes swatches into Adobe Photoshop `.aco` (v1 + v2 named) binary bytes.
pub fn encode_aco(swatches: &[ColorSwatch]) -> IoResult<Vec<u8>> {
    let count = u16::try_from(swatches.len())
        .map_err(|_| IoError::Unsupported("ACO swatch count exceeds u16::MAX".into()))?;
    let mut out = Vec::new();
    // Version 1 block
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    for sw in swatches {
        out.extend_from_slice(&0u16.to_be_bytes()); // RGB space = 0
        out.extend_from_slice(&((sw.rgb[0] as u16) * 257).to_be_bytes());
        out.extend_from_slice(&((sw.rgb[1] as u16) * 257).to_be_bytes());
        out.extend_from_slice(&((sw.rgb[2] as u16) * 257).to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
    }
    // Version 2 block (with UTF-16BE names)
    out.extend_from_slice(&2u16.to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    for sw in swatches {
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&((sw.rgb[0] as u16) * 257).to_be_bytes());
        out.extend_from_slice(&((sw.rgb[1] as u16) * 257).to_be_bytes());
        out.extend_from_slice(&((sw.rgb[2] as u16) * 257).to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        let utf16: Vec<u16> = sw.name.encode_utf16().chain(std::iter::once(0)).collect();
        out.extend_from_slice(&(utf16.len() as u32).to_be_bytes());
        for u in utf16 {
            out.extend_from_slice(&u.to_be_bytes());
        }
    }
    Ok(out)
}

/// Decodes Adobe Photoshop `.aco` (v1 or v2) swatch bytes.
pub fn decode_aco(bytes: &[u8]) -> IoResult<Vec<ColorSwatch>> {
    if bytes.len() < 4 {
        return Err(IoError::InvalidFormat("ACO file too short".into()));
    }
    let read_u16 = |pos: usize| -> IoResult<u16> {
        let s = bytes
            .get(pos..pos + 2)
            .ok_or_else(|| IoError::CorruptData("ACO truncated".into()))?;
        Ok(u16::from_be_bytes([s[0], s[1]]))
    };
    let read_u32 = |pos: usize| -> IoResult<u32> {
        let s = bytes
            .get(pos..pos + 4)
            .ok_or_else(|| IoError::CorruptData("ACO truncated".into()))?;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    };

    let mut pos = 0usize;
    let ver1 = read_u16(pos)?;
    pos += 2;
    let count1 = read_u16(pos)? as usize;
    pos += 2;

    let parse_color = |space: u16, w: u16, x: u16, y: u16, z: u16| -> [u8; 3] {
        match space {
            0 => [(w >> 8) as u8, (x >> 8) as u8, (y >> 8) as u8], // RGB
            2 => {
                // CMYK (inverted 0..=65535)
                let c = 1.0 - w as f32 / 65_535.0;
                let m = 1.0 - x as f32 / 65_535.0;
                let yy = 1.0 - y as f32 / 65_535.0;
                let k = 1.0 - z as f32 / 65_535.0;
                [
                    (((1.0 - c) * (1.0 - k)) * 255.0 + 0.5) as u8,
                    (((1.0 - m) * (1.0 - k)) * 255.0 + 0.5) as u8,
                    (((1.0 - yy) * (1.0 - k)) * 255.0 + 0.5) as u8,
                ]
            }
            8 => {
                // Grayscale (0..=10000)
                let g = ((1.0 - (w as f32 / 10_000.0).clamp(0.0, 1.0)) * 255.0 + 0.5) as u8;
                [g, g, g]
            }
            _ => [(w >> 8) as u8, (x >> 8) as u8, (y >> 8) as u8],
        }
    };

    let mut v1_swatches = Vec::with_capacity(count1);
    for idx in 0..count1 {
        let space = read_u16(pos)?;
        let w = read_u16(pos + 2)?;
        let x = read_u16(pos + 4)?;
        let y = read_u16(pos + 6)?;
        let z = read_u16(pos + 8)?;
        pos += 10;
        let name = if ver1 == 2 {
            let nlen = read_u32(pos)? as usize;
            pos += 4;
            let mut units = Vec::with_capacity(nlen);
            for _ in 0..nlen {
                units.push(read_u16(pos)?);
                pos += 2;
            }
            while units.last() == Some(&0) {
                units.pop();
            }
            String::from_utf16_lossy(&units)
        } else {
            format!("Swatch {}", idx + 1)
        };
        v1_swatches.push(ColorSwatch {
            name,
            rgb: parse_color(space, w, x, y, z),
        });
    }

    // Check for trailing Version 2 section with UTF-16 names
    if ver1 == 1 && pos + 4 <= bytes.len() && read_u16(pos)? == 2 {
        pos += 2;
        let count2 = read_u16(pos)? as usize;
        pos += 2;
        let mut v2 = Vec::with_capacity(count2);
        for _ in 0..count2 {
            let space = read_u16(pos)?;
            let w = read_u16(pos + 2)?;
            let x = read_u16(pos + 4)?;
            let y = read_u16(pos + 6)?;
            let z = read_u16(pos + 8)?;
            pos += 10;
            let nlen = read_u32(pos)? as usize;
            pos += 4;
            let mut units = Vec::with_capacity(nlen);
            for _ in 0..nlen {
                units.push(read_u16(pos)?);
                pos += 2;
            }
            while units.last() == Some(&0) {
                units.pop();
            }
            v2.push(ColorSwatch {
                name: String::from_utf16_lossy(&units),
                rgb: parse_color(space, w, x, y, z),
            });
        }
        return Ok(v2);
    }

    Ok(v1_swatches)
}

/// Encodes swatches into Adobe Swatch Exchange (`.ase`) binary bytes.
pub fn encode_ase(swatches: &[ColorSwatch]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"ASEF");
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(swatches.len() as u32).to_be_bytes());
    for sw in swatches {
        out.extend_from_slice(&0x0001u16.to_be_bytes()); // Color entry
        let utf16: Vec<u16> = sw.name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut body = Vec::new();
        body.extend_from_slice(&(utf16.len() as u16).to_be_bytes());
        for u in utf16 {
            body.extend_from_slice(&u.to_be_bytes());
        }
        body.extend_from_slice(b"RGB ");
        body.extend_from_slice(&(sw.rgb[0] as f32 / 255.0).to_be_bytes());
        body.extend_from_slice(&(sw.rgb[1] as f32 / 255.0).to_be_bytes());
        body.extend_from_slice(&(sw.rgb[2] as f32 / 255.0).to_be_bytes());
        body.extend_from_slice(&2u16.to_be_bytes()); // Normal color type
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(&body);
    }
    out
}

/// Decodes Adobe Swatch Exchange (`.ase`) binary bytes.
pub fn decode_ase(bytes: &[u8]) -> IoResult<Vec<ColorSwatch>> {
    if bytes.len() < 12 || &bytes[0..4] != b"ASEF" {
        return Err(IoError::InvalidFormat("invalid ASEF signature".into()));
    }
    let blocks = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    let mut pos = 12usize;
    let mut swatches = Vec::new();
    for _ in 0..blocks {
        if pos + 6 > bytes.len() {
            break;
        }
        let btype = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]);
        let blen = u32::from_be_bytes([
            bytes[pos + 2],
            bytes[pos + 3],
            bytes[pos + 4],
            bytes[pos + 5],
        ]) as usize;
        pos += 6;
        if pos + blen > bytes.len() {
            return Err(IoError::CorruptData("ASE block truncated".into()));
        }
        let b = &bytes[pos..pos + blen];
        pos += blen;
        if btype == 0x0001 && b.len() >= 2 {
            let nlen = u16::from_be_bytes([b[0], b[1]]) as usize;
            let mut off = 2;
            if off + nlen * 2 + 4 > b.len() {
                continue;
            }
            let mut units: Vec<u16> = b[off..off + nlen * 2]
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            while units.last() == Some(&0) {
                units.pop();
            }
            let name = String::from_utf16_lossy(&units);
            off += nlen * 2;
            let model = &b[off..off + 4];
            off += 4;
            let f32_at = |o: usize| -> f32 {
                b.get(o..o + 4)
                    .map_or(0.0, |s| f32::from_be_bytes([s[0], s[1], s[2], s[3]]))
            };
            let rgb = match model {
                b"RGB " if off + 12 <= b.len() => [
                    (f32_at(off).clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                    (f32_at(off + 4).clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                    (f32_at(off + 8).clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                ],
                b"CMYK" if off + 16 <= b.len() => {
                    let (c, m, y, k) = (
                        f32_at(off),
                        f32_at(off + 4),
                        f32_at(off + 8),
                        f32_at(off + 12),
                    );
                    [
                        (((1.0 - c) * (1.0 - k)).clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                        (((1.0 - m) * (1.0 - k)).clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                        (((1.0 - y) * (1.0 - k)).clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                    ]
                }
                b"Gray" if off + 4 <= b.len() => {
                    let g = (f32_at(off).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    [g, g, g]
                }
                _ => continue,
            };
            swatches.push(ColorSwatch { name, rgb });
        }
    }
    Ok(swatches)
}

// ---------------------------------------------------------------------------
// Adobe Photoshop Brush Presets (.abr — v1, v2 & v6 8BIMsamp)
// ---------------------------------------------------------------------------

/// A decoded Photoshop brush preset from an `.abr` file.
#[derive(Debug, Clone, PartialEq)]
pub struct BrushPreset {
    pub name: String,
    pub diameter: f32,
    pub hardness: f32,
    pub spacing: f32,
    /// Optional sampled tip grayscale alpha mask `(width, height, alpha_u8)`.
    pub tip_mask: Option<(u32, u32, Vec<u8>)>,
}

/// Encodes brush presets into Photoshop `.abr` v1 binary format (computed + sampled brushes).
pub fn encode_abr(brushes: &[BrushPreset]) -> IoResult<Vec<u8>> {
    let count = u16::try_from(brushes.len())
        .map_err(|_| IoError::Unsupported("ABR brush count exceeds u16::MAX".into()))?;
    let mut out = Vec::new();
    out.extend_from_slice(&1u16.to_be_bytes()); // ABR v1
    out.extend_from_slice(&count.to_be_bytes());
    for b in brushes {
        if let Some((w, h, ref mask)) = b.tip_mask {
            // Type 2 = sampled brush
            out.extend_from_slice(&2u16.to_be_bytes());
            let mut body = Vec::new();
            body.extend_from_slice(&0u32.to_be_bytes()); // misc
            body.extend_from_slice(
                &((b.spacing * 100.0).round().clamp(1.0, 1000.0) as u16).to_be_bytes(),
            );
            body.extend_from_slice(&0u8.to_be_bytes()); // antialiasing
            body.extend_from_slice(&[0u8; 8]); // bounds16 (unused)
            body.extend_from_slice(&0i32.to_be_bytes()); // top
            body.extend_from_slice(&0i32.to_be_bytes()); // left
            body.extend_from_slice(&(h as i32).to_be_bytes()); // bottom
            body.extend_from_slice(&(w as i32).to_be_bytes()); // right
            body.extend_from_slice(&8u16.to_be_bytes()); // depth = 8 bit
            body.push(0u8); // raw compression
            let expected = (w as usize) * (h as usize);
            if mask.len() >= expected {
                body.extend_from_slice(&mask[..expected]);
            } else {
                body.extend_from_slice(mask);
                body.resize(body.len() + (expected - mask.len()), 0);
            }
            out.extend_from_slice(&(body.len() as u32).to_be_bytes());
            out.extend_from_slice(&body);
        } else {
            // Type 1 = computed brush
            out.extend_from_slice(&1u16.to_be_bytes());
            let mut body = Vec::new();
            body.extend_from_slice(&0u32.to_be_bytes()); // misc
            body.extend_from_slice(
                &((b.spacing * 100.0).round().clamp(1.0, 1000.0) as u16).to_be_bytes(),
            );
            body.extend_from_slice(&(b.diameter.round().clamp(1.0, 5000.0) as u16).to_be_bytes());
            body.extend_from_slice(&100u16.to_be_bytes()); // roundness
            body.extend_from_slice(&0i16.to_be_bytes()); // angle
            body.extend_from_slice(
                &((b.hardness * 100.0).round().clamp(0.0, 100.0) as u16).to_be_bytes(),
            );
            out.extend_from_slice(&(body.len() as u32).to_be_bytes());
            out.extend_from_slice(&body);
        }
    }
    Ok(out)
}

/// Decodes Adobe Photoshop `.abr` brush presets (v1, v2, and v6 `8BIMsamp` sampled tips).
pub fn decode_abr(bytes: &[u8]) -> IoResult<Vec<BrushPreset>> {
    if bytes.len() < 4 {
        return Err(IoError::InvalidFormat("ABR file too short".into()));
    }
    let ver = u16::from_be_bytes([bytes[0], bytes[1]]);
    let sub_or_count = u16::from_be_bytes([bytes[2], bytes[3]]);
    let mut presets = Vec::new();

    if ver == 1 || ver == 2 {
        let count = sub_or_count as usize;
        let mut pos = 4usize;
        for idx in 0..count {
            if pos + 6 > bytes.len() {
                break;
            }
            let btype = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]);
            let blen = u32::from_be_bytes([
                bytes[pos + 2],
                bytes[pos + 3],
                bytes[pos + 4],
                bytes[pos + 5],
            ]) as usize;
            pos += 6;
            if pos + blen > bytes.len() {
                return Err(IoError::CorruptData("ABR brush entry truncated".into()));
            }
            let b = &bytes[pos..pos + blen];
            pos += blen;
            if btype == 1 && b.len() >= 14 {
                let spacing = u16::from_be_bytes([b[4], b[5]]) as f32 / 100.0;
                let diameter = u16::from_be_bytes([b[6], b[7]]) as f32;
                let hardness = u16::from_be_bytes([b[12], b[13]]) as f32 / 100.0;
                presets.push(BrushPreset {
                    name: format!("Round Brush {}", idx + 1),
                    diameter: diameter.max(1.0),
                    hardness: hardness.clamp(0.0, 1.0),
                    spacing: spacing.clamp(0.01, 10.0),
                    tip_mask: None,
                });
            } else if btype == 2 && b.len() >= 34 {
                let spacing = u16::from_be_bytes([b[4], b[5]]) as f32 / 100.0;
                let mut off = 6usize;
                let mut name = format!("Sampled Brush {}", idx + 1);
                if ver == 2 && off + 4 <= b.len() {
                    let nlen =
                        u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]]) as usize;
                    off += 4;
                    if off + nlen * 2 <= b.len() {
                        let mut units: Vec<u16> = b[off..off + nlen * 2]
                            .chunks_exact(2)
                            .map(|c| u16::from_be_bytes([c[0], c[1]]))
                            .collect();
                        while units.last() == Some(&0) {
                            units.pop();
                        }
                        if !units.is_empty() {
                            name = String::from_utf16_lossy(&units);
                        }
                        off += nlen * 2;
                    }
                }
                if off + 28 <= b.len() {
                    off += 9; // antialias (1) + bounds16 (8)
                    let top = i32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]]);
                    let left = i32::from_be_bytes([b[off + 4], b[off + 5], b[off + 6], b[off + 7]]);
                    let bottom =
                        i32::from_be_bytes([b[off + 8], b[off + 9], b[off + 10], b[off + 11]]);
                    let right =
                        i32::from_be_bytes([b[off + 12], b[off + 13], b[off + 14], b[off + 15]]);
                    let comp = b[off + 18];
                    let data = &b[off + 19..];
                    let w = (right - left).max(1) as u32;
                    let h = (bottom - top).max(1) as u32;
                    let mask = decode_abr_mask_plane(data, w as usize, h as usize, comp)?;
                    presets.push(BrushPreset {
                        name,
                        diameter: w.max(h) as f32,
                        hardness: 1.0,
                        spacing: spacing.clamp(0.01, 10.0),
                        tip_mask: Some((w, h, mask)),
                    });
                }
            }
        }
        return Ok(presets);
    }

    if ver >= 6 {
        // ABR v6+: scan 8BIM sections for `samp` sampled brush tips
        let mut pos = 4usize;
        while pos + 12 <= bytes.len() {
            if &bytes[pos..pos + 4] != b"8BIM" {
                pos += 1;
                continue;
            }
            let tag = &bytes[pos + 4..pos + 8];
            let slen = u32::from_be_bytes([
                bytes[pos + 8],
                bytes[pos + 9],
                bytes[pos + 10],
                bytes[pos + 11],
            ]) as usize;
            pos += 12;
            if pos + slen > bytes.len() {
                break;
            }
            if tag == b"samp" {
                let sec = &bytes[pos..pos + slen];
                let mut sp = 0usize;
                let mut idx = 0usize;
                while sp + 4 <= sec.len() {
                    let blen = u32::from_be_bytes([sec[sp], sec[sp + 1], sec[sp + 2], sec[sp + 3]])
                        as usize;
                    sp += 4;
                    if blen == 0 || sp + blen > sec.len() {
                        break;
                    }
                    let entry = &sec[sp..sp + blen];
                    // Skip pascal ID string + header to bounds
                    let hdr_skip = if sub_or_count == 1 { 47 } else { 301 };
                    if entry.len() > hdr_skip + 19 {
                        let o = hdr_skip;
                        let top = i32::from_be_bytes([
                            entry[o],
                            entry[o + 1],
                            entry[o + 2],
                            entry[o + 3],
                        ]);
                        let left = i32::from_be_bytes([
                            entry[o + 4],
                            entry[o + 5],
                            entry[o + 6],
                            entry[o + 7],
                        ]);
                        let bottom = i32::from_be_bytes([
                            entry[o + 8],
                            entry[o + 9],
                            entry[o + 10],
                            entry[o + 11],
                        ]);
                        let right = i32::from_be_bytes([
                            entry[o + 12],
                            entry[o + 13],
                            entry[o + 14],
                            entry[o + 15],
                        ]);
                        let comp = entry[o + 18];
                        let w = (right - left).clamp(1, 4096) as u32;
                        let h = (bottom - top).clamp(1, 4096) as u32;
                        if let Ok(mask) =
                            decode_abr_mask_plane(&entry[o + 19..], w as usize, h as usize, comp)
                        {
                            idx += 1;
                            presets.push(BrushPreset {
                                name: format!("ABR Tip {idx}"),
                                diameter: w.max(h) as f32,
                                hardness: 1.0,
                                spacing: 0.25,
                                tip_mask: Some((w, h, mask)),
                            });
                        }
                    }
                    sp += (blen + 3) & !3;
                }
            }
            pos += slen;
        }
        return Ok(presets);
    }

    Err(IoError::Unsupported(format!(
        "unsupported ABR version {ver}"
    )))
}

fn decode_abr_mask_plane(data: &[u8], w: usize, h: usize, comp: u8) -> IoResult<Vec<u8>> {
    let expected = w * h;
    if comp == 0 {
        let mut out = vec![0u8; expected];
        let copy_n = expected.min(data.len());
        out[..copy_n].copy_from_slice(&data[..copy_n]);
        return Ok(out);
    }
    if comp == 1 {
        // PackBits RLE with 2-byte row length table
        if data.len() < h * 2 {
            return Err(IoError::CorruptData("ABR PackBits table truncated".into()));
        }
        let mut out = Vec::with_capacity(expected);
        let mut pos = h * 2;
        for row in 0..h {
            let rlen = u16::from_be_bytes([data[row * 2], data[row * 2 + 1]]) as usize;
            let row_slice = data.get(pos..pos + rlen).unwrap_or(&[]);
            pos += rlen;
            let decoded = crate::psd::packbits_decode_row(row_slice, w)?;
            out.extend_from_slice(&decoded);
        }
        return Ok(out);
    }
    Err(IoError::Unsupported(format!(
        "unsupported ABR compression {comp}"
    )))
}

// ---------------------------------------------------------------------------
// Adobe Photoshop Gradient Presets (.grd — 8BGR v3 & v5)
// ---------------------------------------------------------------------------

/// A single RGB color stop in a Photoshop `.grd` gradient preset.
#[derive(Debug, Clone, PartialEq)]
pub struct GradientStop {
    /// Normalized location along the gradient (`0.0..=1.0`).
    pub position: f32,
    /// Midpoint bias (`0.0..=1.0`, default `0.5`).
    pub midpoint: f32,
    pub rgb: [u8; 3],
}

/// A named gradient preset from a Photoshop `.grd` file.
#[derive(Debug, Clone, PartialEq)]
pub struct GradientPreset {
    pub name: String,
    pub stops: Vec<GradientStop>,
}

/// Encodes gradient presets into Adobe Photoshop `.grd` (`8BGR` v3) binary format.
pub fn encode_grd(gradients: &[GradientPreset]) -> IoResult<Vec<u8>> {
    let count = u16::try_from(gradients.len())
        .map_err(|_| IoError::Unsupported("GRD gradient count exceeds u16::MAX".into()))?;
    let mut out = Vec::new();
    out.extend_from_slice(b"8BGR");
    out.extend_from_slice(&3u16.to_be_bytes()); // Version 3
    out.extend_from_slice(&count.to_be_bytes());
    for g in gradients {
        // Pascal string name
        let nb = g.name.as_bytes();
        let nlen = nb.len().min(255);
        out.push(nlen as u8);
        out.extend_from_slice(&nb[..nlen]);
        out.extend_from_slice(&4096u16.to_be_bytes()); // smoothness 100%
        let sc = g.stops.len().min(u16::MAX as usize) as u16;
        out.extend_from_slice(&sc.to_be_bytes());
        for st in g.stops.iter().take(sc as usize) {
            out.extend_from_slice(
                &((st.position.clamp(0.0, 1.0) * 4096.0).round() as u32).to_be_bytes(),
            );
            out.extend_from_slice(
                &((st.midpoint.clamp(0.0, 1.0) * 100.0).round() as u32).to_be_bytes(),
            );
            out.extend_from_slice(&0u16.to_be_bytes()); // RGB color model
            out.extend_from_slice(&((st.rgb[0] as u16) * 257).to_be_bytes());
            out.extend_from_slice(&((st.rgb[1] as u16) * 257).to_be_bytes());
            out.extend_from_slice(&((st.rgb[2] as u16) * 257).to_be_bytes());
            out.extend_from_slice(&0u16.to_be_bytes());
            out.extend_from_slice(&0u16.to_be_bytes()); // color stop type = user color
        }
        // 2 default 100% opacity stops
        out.extend_from_slice(&2u16.to_be_bytes());
        for &(loc, op) in &[(0u32, 100u16), (4096u32, 100u16)] {
            out.extend_from_slice(&loc.to_be_bytes());
            out.extend_from_slice(&50u32.to_be_bytes());
            out.extend_from_slice(&op.to_be_bytes());
        }
        out.extend_from_slice(&2u16.to_be_bytes()); // expansion count
        out.extend_from_slice(&0u16.to_be_bytes()); // interpolation
        out.extend_from_slice(&32u16.to_be_bytes()); // length
        out.extend_from_slice(&0u16.to_be_bytes()); // mode
        out.extend_from_slice(&0u32.to_be_bytes()); // seed
        out.extend_from_slice(&0u16.to_be_bytes()); // show transparency
        out.extend_from_slice(&0u16.to_be_bytes()); // use vector color
        out.extend_from_slice(&2048u32.to_be_bytes()); // roughness
        out.extend_from_slice(&0u16.to_be_bytes()); // color model
        out.extend_from_slice(&[0u8; 16]); // min/max
        out.extend_from_slice(&0u16.to_be_bytes()); // dummy
    }
    Ok(out)
}

/// Decodes Adobe Photoshop `.grd` (`8BGR` v3 & v5) gradient presets.
pub fn decode_grd(bytes: &[u8]) -> IoResult<Vec<GradientPreset>> {
    if bytes.len() < 8 || &bytes[0..4] != b"8BGR" {
        return Err(IoError::InvalidFormat("invalid 8BGR GRD signature".into()));
    }
    let ver = u16::from_be_bytes([bytes[4], bytes[5]]);
    let mut out = Vec::new();
    if ver == 3 {
        let count = u16::from_be_bytes([bytes[6], bytes[7]]) as usize;
        let mut pos = 8usize;
        for _ in 0..count {
            if pos >= bytes.len() {
                break;
            }
            let nlen = bytes[pos] as usize;
            pos += 1;
            if pos + nlen + 4 > bytes.len() {
                return Err(IoError::CorruptData("GRD v3 header truncated".into()));
            }
            let name = String::from_utf8_lossy(&bytes[pos..pos + nlen]).to_string();
            pos += nlen;
            pos += 2; // smoothness
            let stop_count = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
            pos += 2;
            let mut stops = Vec::with_capacity(stop_count);
            for _ in 0..stop_count {
                if pos + 20 > bytes.len() {
                    return Err(IoError::CorruptData("GRD v3 color stop truncated".into()));
                }
                let loc = u32::from_be_bytes([
                    bytes[pos],
                    bytes[pos + 1],
                    bytes[pos + 2],
                    bytes[pos + 3],
                ]) as f32
                    / 4096.0;
                let mid = u32::from_be_bytes([
                    bytes[pos + 4],
                    bytes[pos + 5],
                    bytes[pos + 6],
                    bytes[pos + 7],
                ]) as f32
                    / 100.0;
                let r = bytes[pos + 10];
                let g = bytes[pos + 12];
                let b = bytes[pos + 14];
                pos += 20;
                stops.push(GradientStop {
                    position: loc.clamp(0.0, 1.0),
                    midpoint: mid.clamp(0.0, 1.0),
                    rgb: [r, g, b],
                });
            }
            // Skip transparency stops + footer
            if pos + 2 <= bytes.len() {
                let tcount = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
                pos += 2 + tcount * 10;
            }
            pos = pos.saturating_add(40).min(bytes.len());
            out.push(GradientPreset { name, stops });
        }
        return Ok(out);
    }
    if ver == 5 {
        // GRD v5 uses Photoshop Descriptor (`Grdn`) blocks — extract named RGB stop groups cleanly
        let mut idx = 0usize;
        let mut pos = 6usize;
        while let Some(rel) = bytes[pos..].windows(4).position(|w| w == b"Rd  ") {
            let p = pos + rel;
            if p + 40 < bytes.len() {
                // Extract f64 RGB values following `doub` markers
                let mut rgb = [128u8; 3];
                for (ci, tag) in [b"Rd  ", b"Grn ", b"Bl  "].iter().enumerate() {
                    if let Some(tr) = bytes[p..p.saturating_add(96).min(bytes.len())]
                        .windows(8)
                        .position(|w| &w[0..4] == *tag && &w[4..8] == b"doub")
                    {
                        let off = p + tr + 8;
                        if off + 8 <= bytes.len() {
                            let val = f64::from_be_bytes(bytes[off..off + 8].try_into().unwrap());
                            rgb[ci] = val.round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
                if out.is_empty() {
                    out.push(GradientPreset {
                        name: "GRD v5 Gradient 1".into(),
                        stops: Vec::new(),
                    });
                }
                idx += 1;
                if let Some(last) = out.last_mut() {
                    last.stops.push(GradientStop {
                        position: if idx == 1 { 0.0 } else { 1.0 },
                        midpoint: 0.5,
                        rgb,
                    });
                }
                pos = p + 32;
            } else {
                break;
            }
        }
        return Ok(out);
    }
    Err(IoError::Unsupported(format!(
        "unsupported GRD version {ver}"
    )))
}

// ---------------------------------------------------------------------------
// Adobe Photoshop Pattern Presets (.pat — 8BPT v1)
// ---------------------------------------------------------------------------

/// A decoded tileable RGBA8 pattern from an Adobe Photoshop `.pat` file.
#[derive(Debug, Clone, PartialEq)]
pub struct PatternPreset {
    pub name: String,
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Encodes tileable patterns into Adobe Photoshop `.pat` (`8BPT` v1) binary format.
pub fn encode_pat(patterns: &[PatternPreset]) -> IoResult<Vec<u8>> {
    let mut out = Vec::new();
    out.extend_from_slice(b"8BPT");
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&(patterns.len() as u32).to_be_bytes());
    for pat in patterns {
        out.extend_from_slice(&1u32.to_be_bytes()); // Pattern entry version
        out.extend_from_slice(&3u32.to_be_bytes()); // Color mode = RGB (3)
        out.extend_from_slice(&(pat.height as u16).to_be_bytes());
        out.extend_from_slice(&(pat.width as u16).to_be_bytes());
        // UTF-16BE name
        let utf16: Vec<u16> = pat.name.encode_utf16().chain(std::iter::once(0)).collect();
        out.extend_from_slice(&(utf16.len() as u32).to_be_bytes());
        for u in utf16 {
            out.extend_from_slice(&u.to_be_bytes());
        }
        // Pascal ID string
        let idb = pat.id.as_bytes();
        let ilen = idb.len().min(255);
        out.push(ilen as u8);
        out.extend_from_slice(&idb[..ilen]);

        // Virtual Memory Array List (3 RGB channels + 1 Alpha channel)
        let mut vmal = Vec::new();
        vmal.extend_from_slice(&3u32.to_be_bytes()); // VMAL version
        let mut ch_blob = Vec::new();
        let npix = (pat.width as usize) * (pat.height as usize);
        for ch in 0..4usize {
            ch_blob.extend_from_slice(&1u32.to_be_bytes()); // is_written = 1
            let plane_len = 23 + npix;
            ch_blob.extend_from_slice(&(plane_len as u32).to_be_bytes());
            ch_blob.extend_from_slice(&8u32.to_be_bytes()); // depth
            ch_blob.extend_from_slice(&0i32.to_be_bytes()); // top
            ch_blob.extend_from_slice(&0i32.to_be_bytes()); // left
            ch_blob.extend_from_slice(&(pat.height as i32).to_be_bytes());
            ch_blob.extend_from_slice(&(pat.width as i32).to_be_bytes());
            ch_blob.extend_from_slice(&8u16.to_be_bytes()); // pixel depth
            ch_blob.push(0u8); // raw compression
            for i in 0..npix {
                ch_blob.push(pat.rgba.get(i * 4 + ch).copied().unwrap_or(255));
            }
        }
        vmal.extend_from_slice(&((20 + ch_blob.len()) as u32).to_be_bytes());
        vmal.extend_from_slice(&0i32.to_be_bytes());
        vmal.extend_from_slice(&0i32.to_be_bytes());
        vmal.extend_from_slice(&(pat.height as i32).to_be_bytes());
        vmal.extend_from_slice(&(pat.width as i32).to_be_bytes());
        vmal.extend_from_slice(&4u32.to_be_bytes()); // 4 channels (RGBA)
        vmal.extend_from_slice(&ch_blob);
        out.extend_from_slice(&vmal);
    }
    Ok(out)
}

/// Decodes Adobe Photoshop `.pat` (`8BPT` v1) pattern presets.
pub fn decode_pat(bytes: &[u8]) -> IoResult<Vec<PatternPreset>> {
    if bytes.len() < 10 || &bytes[0..4] != b"8BPT" {
        return Err(IoError::InvalidFormat("invalid 8BPT PAT signature".into()));
    }
    let count = u32::from_be_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]) as usize;
    let mut pos = 10usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if pos + 16 > bytes.len() {
            break;
        }
        let _entry_ver = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap());
        let mode = u32::from_be_bytes(bytes[pos + 4..pos + 8].try_into().unwrap());
        let h = u16::from_be_bytes([bytes[pos + 8], bytes[pos + 9]]) as u32;
        let w = u16::from_be_bytes([bytes[pos + 10], bytes[pos + 11]]) as u32;
        let nlen = u32::from_be_bytes(bytes[pos + 12..pos + 16].try_into().unwrap()) as usize;
        pos += 16;
        if pos + nlen * 2 + 1 > bytes.len() {
            return Err(IoError::CorruptData("PAT name truncated".into()));
        }
        let mut units: Vec<u16> = bytes[pos..pos + nlen * 2]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        while units.last() == Some(&0) {
            units.pop();
        }
        let name = String::from_utf16_lossy(&units);
        pos += nlen * 2;
        let id_len = bytes[pos] as usize;
        pos += 1;
        if pos + id_len + 28 > bytes.len() {
            return Err(IoError::CorruptData("PAT ID/VMAL truncated".into()));
        }
        let id = String::from_utf8_lossy(&bytes[pos..pos + id_len]).to_string();
        pos += id_len;
        if mode == 2 {
            // Indexed color table (256*3 + 4 bytes)
            pos = pos.saturating_add(772).min(bytes.len());
        }
        if pos + 28 > bytes.len() {
            break;
        }
        let _vmal_ver = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap());
        let vmal_len = u32::from_be_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let n_channels = u32::from_be_bytes(bytes[pos + 24..pos + 28].try_into().unwrap()) as usize;
        let vmal_end = (pos + 8 + vmal_len).min(bytes.len());
        let mut cp = pos + 28;
        let npix = (w as usize) * (h as usize);
        let mut planes: Vec<Vec<u8>> = Vec::new();
        for _ in 0..n_channels.min(24) {
            if cp + 8 > vmal_end {
                break;
            }
            let written = u32::from_be_bytes(bytes[cp..cp + 4].try_into().unwrap());
            cp += 4;
            if written == 0 {
                continue;
            }
            let clen = u32::from_be_bytes(bytes[cp..cp + 4].try_into().unwrap()) as usize;
            cp += 4;
            if cp + clen > vmal_end || clen < 23 {
                break;
            }
            let cdata = &bytes[cp..cp + clen];
            cp += clen;
            let comp = cdata[22];
            if let Ok(plane) = decode_abr_mask_plane(&cdata[23..], w as usize, h as usize, comp) {
                planes.push(plane);
            }
        }
        pos = vmal_end;
        let mut rgba = vec![255u8; npix * 4];
        for i in 0..npix {
            match planes.len() {
                0 => {}
                1 => {
                    let g = planes[0][i];
                    rgba[i * 4] = g;
                    rgba[i * 4 + 1] = g;
                    rgba[i * 4 + 2] = g;
                }
                2 => {
                    let g = planes[0][i];
                    rgba[i * 4] = g;
                    rgba[i * 4 + 1] = g;
                    rgba[i * 4 + 2] = g;
                    rgba[i * 4 + 3] = planes[1][i];
                }
                3 => {
                    rgba[i * 4] = planes[0][i];
                    rgba[i * 4 + 1] = planes[1][i];
                    rgba[i * 4 + 2] = planes[2][i];
                }
                _ => {
                    rgba[i * 4] = planes[0][i];
                    rgba[i * 4 + 1] = planes[1][i];
                    rgba[i * 4 + 2] = planes[2][i];
                    rgba[i * 4 + 3] = planes[3][i];
                }
            }
        }
        out.push(PatternPreset {
            name,
            id,
            width: w,
            height: h,
            rgba,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Adobe Color Book (`.acb` `8BCB` v1) Spot & Process Color Libraries
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcbColorSpace {
    Rgb = 0,
    Cmyk = 2,
    Lab = 7,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColorBookEntry {
    pub name: String,
    pub code: String,
    pub rgb: [u8; 3],
    pub color_space: AcbColorSpace,
    pub raw_components: Vec<u8>,
    pub is_spot: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdobeColorBook {
    pub book_id: u16,
    pub title: String,
    pub prefix: String,
    pub postfix: String,
    pub description: String,
    pub page_size: u16,
    pub page_offset: u16,
    pub color_space: AcbColorSpace,
    pub is_spot_book: bool,
    pub entries: Vec<ColorBookEntry>,
}

fn strip_adobe_loc_key(raw: String) -> String {
    if let Some(rest) = raw.strip_prefix("$$$/") {
        if let Some((_, rhs)) = rest.split_once('=') {
            return rhs.to_string();
        }
    }
    raw
}

fn acb_lab_to_srgb(l_byte: u8, a_byte: u8, b_byte: u8) -> [u8; 3] {
    let l = (l_byte as f64) * 100.0 / 255.0;
    let a = (a_byte as f64) - 128.0;
    let b = (b_byte as f64) - 128.0;
    let fy = (l + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let finv = |t: f64| -> f64 {
        let d = 6.0 / 29.0;
        if t > d {
            t * t * t
        } else {
            3.0 * d * d * (t - 4.0 / 29.0)
        }
    };
    let x50 = 0.96422 * finv(fx);
    let y50 = finv(fy);
    let z50 = 0.82521 * finv(fz);
    // D50 -> D65 Bradford -> linear sRGB
    let rl = 3.1338561 * x50 - 1.6168667 * y50 - 0.4906146 * z50;
    let gl = -0.9787684 * x50 + 1.9161415 * y50 + 0.0334540 * z50;
    let bl = 0.0719453 * x50 - 0.2289914 * y50 + 1.4052427 * z50;
    let to_u8 = |u: f64| -> u8 {
        let c = u.clamp(0.0, 1.0);
        let s = if c <= 0.0031308 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8
    };
    [to_u8(rl), to_u8(gl), to_u8(bl)]
}

/// Decodes an Adobe Photoshop `.acb` (`8BCB` v1) binary Color Book (RGB, CMYK, or Lab).
pub fn decode_acb(bytes: &[u8]) -> IoResult<AdobeColorBook> {
    if bytes.len() < 24 || &bytes[0..4] != b"8BCB" {
        return Err(IoError::InvalidFormat(
            "invalid .acb file: missing 8BCB signature".into(),
        ));
    }
    let mut pos = 4usize;
    let read_u16 = |p: &mut usize| -> IoResult<u16> {
        let s = bytes
            .get(*p..*p + 2)
            .ok_or_else(|| IoError::CorruptData("ACB truncated".into()))?;
        *p += 2;
        Ok(u16::from_be_bytes([s[0], s[1]]))
    };
    let read_u32 = |p: &mut usize| -> IoResult<u32> {
        let s = bytes
            .get(*p..*p + 4)
            .ok_or_else(|| IoError::CorruptData("ACB truncated".into()))?;
        *p += 4;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    };
    let read_utf16 = |p: &mut usize| -> IoResult<String> {
        let n = read_u32(p)? as usize;
        let s = bytes
            .get(*p..*p + n * 2)
            .ok_or_else(|| IoError::CorruptData("ACB string truncated".into()))?;
        *p += n * 2;
        let mut units: Vec<u16> = s
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        while units.last() == Some(&0) {
            units.pop();
        }
        Ok(String::from_utf16_lossy(&units))
    };

    let version = read_u16(&mut pos)?;
    if version != 1 {
        return Err(IoError::Unsupported(format!(
            "unsupported .acb version {version}"
        )));
    }
    let book_id = read_u16(&mut pos)?;
    let title = strip_adobe_loc_key(read_utf16(&mut pos)?);
    let prefix = strip_adobe_loc_key(read_utf16(&mut pos)?);
    let postfix = strip_adobe_loc_key(read_utf16(&mut pos)?);
    let description = strip_adobe_loc_key(read_utf16(&mut pos)?);
    let count = read_u16(&mut pos)? as usize;
    let page_size = read_u16(&mut pos)?;
    let page_offset = read_u16(&mut pos)?;
    let cs_raw = read_u16(&mut pos)?;
    let color_space = match cs_raw {
        0 => AcbColorSpace::Rgb,
        2 => AcbColorSpace::Cmyk,
        _ => AcbColorSpace::Lab,
    };
    let n_comp = if color_space == AcbColorSpace::Cmyk {
        4
    } else {
        3
    };
    let is_spot_book = bytes
        .len()
        .checked_sub(4)
        .is_some_and(|i| &bytes[i..] == b"spfl")
        || bytes
            .len()
            .checked_sub(8)
            .is_some_and(|i| &bytes[i..i + 4] == b"spfl")
        || color_space == AcbColorSpace::Lab;

    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let cname = read_utf16(&mut pos)?;
        if pos + 6 + n_comp > bytes.len() {
            break;
        }
        let code = String::from_utf8_lossy(&bytes[pos..pos + 6])
            .trim()
            .to_string();
        pos += 6;
        let comps = bytes[pos..pos + n_comp].to_vec();
        pos += n_comp;
        let rgb = match color_space {
            AcbColorSpace::Rgb => [comps[0], comps[1], comps[2]],
            AcbColorSpace::Cmyk => {
                let c = 1.0 - comps[0] as f32 / 255.0;
                let m = 1.0 - comps[1] as f32 / 255.0;
                let y = 1.0 - comps[2] as f32 / 255.0;
                let k = 1.0 - comps[3] as f32 / 255.0;
                [
                    ((1.0 - c) * (1.0 - k) * 255.0).round() as u8,
                    ((1.0 - m) * (1.0 - k) * 255.0).round() as u8,
                    ((1.0 - y) * (1.0 - k) * 255.0).round() as u8,
                ]
            }
            AcbColorSpace::Lab => acb_lab_to_srgb(comps[0], comps[1], comps[2]),
        };
        let full_name = if cname.is_empty() {
            code.clone()
        } else {
            format!("{prefix}{cname}{postfix}")
        };
        entries.push(ColorBookEntry {
            name: full_name,
            code,
            rgb,
            color_space,
            raw_components: comps,
            is_spot: is_spot_book,
        });
    }
    Ok(AdobeColorBook {
        book_id,
        title,
        prefix,
        postfix,
        description,
        page_size,
        page_offset,
        color_space,
        is_spot_book,
        entries,
    })
}

/// Encodes an `AdobeColorBook` into Adobe Photoshop `.acb` (`8BCB` v1) binary bytes.
pub fn encode_acb(book: &AdobeColorBook) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"8BCB");
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&book.book_id.to_be_bytes());
    let put_utf16 = |dst: &mut Vec<u8>, s: &str| {
        let units: Vec<u16> = s.encode_utf16().collect();
        dst.extend_from_slice(&(units.len() as u32).to_be_bytes());
        for u in units {
            dst.extend_from_slice(&u.to_be_bytes());
        }
    };
    put_utf16(&mut out, &book.title);
    put_utf16(&mut out, &book.prefix);
    put_utf16(&mut out, &book.postfix);
    put_utf16(&mut out, &book.description);
    let count = book.entries.len().min(u16::MAX as usize) as u16;
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&book.page_size.to_be_bytes());
    out.extend_from_slice(&book.page_offset.to_be_bytes());
    out.extend_from_slice(&(book.color_space as u16).to_be_bytes());
    let n_comp = if book.color_space == AcbColorSpace::Cmyk {
        4
    } else {
        3
    };
    for e in book.entries.iter().take(count as usize) {
        put_utf16(&mut out, &e.name);
        let mut code = [b' '; 6];
        for (dst, &src) in code.iter_mut().zip(e.code.as_bytes().iter()) {
            *dst = src;
        }
        out.extend_from_slice(&code);
        for i in 0..n_comp {
            out.push(e.raw_components.get(i).copied().unwrap_or(0));
        }
    }
    out.extend_from_slice(if book.is_spot_book { b"spfl" } else { b"proc" });
    out
}

/// Built-in royalty-free open-source spot color books (RAL Classic Essentials & Open Studio Spot Inks).
pub fn open_source_spot_color_books() -> Vec<AdobeColorBook> {
    let mk = |name: &str, code: &str, rgb: [u8; 3]| ColorBookEntry {
        name: name.to_string(),
        code: code.to_string(),
        rgb,
        color_space: AcbColorSpace::Rgb,
        raw_components: rgb.to_vec(),
        is_spot: true,
    };
    vec![
        AdobeColorBook {
            book_id: 9001,
            title: "RAL Classic Essentials (Open)".into(),
            prefix: "RAL ".into(),
            postfix: String::new(),
            description: "Royalty-free industrial RAL Classic spot color reference book.".into(),
            page_size: 7,
            page_offset: 3,
            color_space: AcbColorSpace::Rgb,
            is_spot_book: true,
            entries: vec![
                mk("1003 Signal Yellow", "R1003", [249, 168, 0]),
                mk("2004 Pure Orange", "R2004", [231, 91, 18]),
                mk("3000 Flame Red", "R3000", [175, 43, 30]),
                mk("3020 Traffic Red", "R3020", [204, 6, 5]),
                mk("4005 Blue Lilac", "R4005", [108, 70, 117]),
                mk("5002 Ultramarine Blue", "R5002", [32, 33, 79]),
                mk("5015 Sky Blue", "R5015", [34, 113, 179]),
                mk("6005 Moss Green", "R6005", [47, 69, 56]),
                mk("6018 Yellow Green", "R6018", [87, 166, 57]),
                mk("7016 Anthracite Grey", "R7016", [41, 49, 51]),
                mk("9005 Jet Black", "R9005", [10, 10, 10]),
                mk("9010 Pure White", "R9010", [247, 247, 244]),
            ],
        },
        AdobeColorBook {
            book_id: 9002,
            title: "Open Studio Spot Inks (MIT)".into(),
            prefix: "OPEN ".into(),
            postfix: " C".into(),
            description:
                "Open-source studio spot & metallic ink palette (zero proprietary licensing)."
                    .into(),
            page_size: 7,
            page_offset: 3,
            color_space: AcbColorSpace::Rgb,
            is_spot_book: true,
            entries: vec![
                mk("Crimson 01", "OP001", [218, 41, 28]),
                mk("Vermilion 02", "OP002", [254, 80, 0]),
                mk("Marigold 03", "OP003", [255, 184, 28]),
                mk("Emerald 04", "OP004", [0, 150, 94]),
                mk("Teal 05", "OP005", [0, 133, 155]),
                mk("Cobalt 06", "OP006", [0, 71, 187]),
                mk("Indigo 07", "OP007", [75, 48, 106]),
                mk("Magenta 08", "OP008", [214, 0, 110]),
                mk("Warm Gold", "OPG01", [212, 175, 55]),
                mk("Cool Silver", "OPS01", [167, 172, 176]),
            ],
        },
    ]
}

#[cfg(test)]
mod acb_tests {
    use super::*;

    #[test]
    fn acb_roundtrip_and_live_photoshop_2026_color_books() {
        let libs = open_source_spot_color_books();
        assert_eq!(libs.len(), 2);
        for lib in &libs {
            let enc = encode_acb(lib);
            let dec = decode_acb(&enc).expect("decode encoded acb");
            assert_eq!(dec.book_id, lib.book_id);
            assert_eq!(dec.entries.len(), lib.entries.len());
            assert_eq!(dec.entries[0].rgb, lib.entries[0].rgb);
            assert!(dec.is_spot_book);
        }
        // If Adobe Photoshop 2026 Color Books are installed locally, verify EVERY .acb decodes cleanly!
        let dir = std::path::Path::new("/Applications/Adobe Photoshop 2026/Presets/Color Books");
        if dir.exists() {
            let mut decoded_books = 0usize;
            let mut total_colors = 0usize;
            for ent in std::fs::read_dir(dir).unwrap().flatten() {
                if ent.path().extension().and_then(|e| e.to_str()) == Some("acb") {
                    let bytes = std::fs::read(ent.path()).unwrap();
                    let book = decode_acb(&bytes)
                        .unwrap_or_else(|e| panic!("failed {}: {e}", ent.path().display()));
                    assert!(!book.entries.is_empty());
                    decoded_books += 1;
                    total_colors += book.entries.len();
                }
            }
            assert!(decoded_books >= 10, "expected Adobe PS 2026 .acb books");
            println!("Decoded {decoded_books} live Adobe PS 2026 .acb Color Books ({total_colors} spot/process colors)!");
        }
    }
}
