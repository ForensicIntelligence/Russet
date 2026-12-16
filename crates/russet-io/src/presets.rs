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
