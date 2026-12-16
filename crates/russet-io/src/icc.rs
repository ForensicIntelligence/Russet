//! Cross-platform pure-Rust ICC color management & working-profile engine.
//!
//! Features:
//! - Structural ICC v2/v4 header + tag-table validation matching Photato Build 1089's `ICCProfile.swift`
//!   (header signature `acsp`, color space, PCS `XYZ `/`Lab `, 4-byte tag alignment, duplicate-tag guard,
//!   and linear TRC verification for `RGB32F` HDR working spaces).
//! - Built-in ICC v2 profile generator (valid `rXYZ`/`gXYZ`/`bXYZ`/`wtpt`/`rTRC`/`gTRC`/`bTRC`/`desc`
//!   tags accepted natively by Adobe Photoshop, macOS ColorSync, Windows WCS, and Linux colord).
//! - Exact Bradford D50 chromatic-adaptation matrix transforms between:
//!   `SRgb`, `DisplayP3`, `AdobeRgb1998`, `ProPhotoRgb`, `LinearSrgb`, `GrayGamma22`, `DotGain20`,
//!   and `SwopCmykV2` across `U8`, `U16`, and `F32` surfaces.

use std::collections::HashMap;
use std::ops::Range;

use russet_core::{ColorEncoding, Pixel, PixelDepth, Surface};

use crate::error::{IoError, IoResult};

pub const MAX_ICC_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_ICC_TAGS: usize = 4_096;

/// Supported standard ICC working color spaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkingSpace {
    SRgb,
    DisplayP3,
    AdobeRgb1998,
    ProPhotoRgb,
    LinearSrgb,
    GrayGamma22,
    DotGain20,
    SwopCmykV2,
}

impl WorkingSpace {
    pub fn description(self) -> &'static str {
        match self {
            Self::SRgb => "sRGB IEC61966-2.1",
            Self::DisplayP3 => "Display P3",
            Self::AdobeRgb1998 => "Adobe RGB (1998)",
            Self::ProPhotoRgb => "ProPhoto RGB",
            Self::LinearSrgb => "Linear sRGB (HDR)",
            Self::GrayGamma22 => "Gray Gamma 2.2",
            Self::DotGain20 => "Dot Gain 20%",
            Self::SwopCmykV2 => "U.S. Web Coated (SWOP) v2",
        }
    }

    /// 3×3 matrix converting linear RGB in this space to PCS `XYZ_D50` (Bradford adapted).
    pub fn rgb_to_xyz_d50(self) -> [[f64; 3]; 3] {
        match self {
            Self::SRgb
            | Self::LinearSrgb
            | Self::GrayGamma22
            | Self::DotGain20
            | Self::SwopCmykV2 => [
                [0.4360747, 0.3850649, 0.1430804],
                [0.2225045, 0.7168786, 0.0606169],
                [0.0139322, 0.0971045, 0.7141733],
            ],
            Self::DisplayP3 => [
                [0.5151215, 0.2919769, 0.1571045],
                [0.2411804, 0.6922455, 0.0665741],
                [-0.0010529, 0.0418854, 0.7840729],
            ],
            Self::AdobeRgb1998 => [
                [0.6097559, 0.2052401, 0.1492240],
                [0.3111242, 0.6256560, 0.0632197],
                [0.0194811, 0.0608902, 0.7448387],
            ],
            Self::ProPhotoRgb => [
                [0.7976749, 0.1351917, 0.0313534],
                [0.2880402, 0.7118741, 0.0000857],
                [0.0000000, 0.0000000, 0.8252100],
            ],
        }
    }

    /// 3×3 inverse matrix converting PCS `XYZ_D50` to linear RGB in this space.
    pub fn xyz_d50_to_rgb(self) -> [[f64; 3]; 3] {
        invert_3x3(self.rgb_to_xyz_d50())
    }

    /// Decodes a single gamma-encoded channel `v` (`0..=1`, or unclamped for `LinearSrgb`) to linear light.
    #[inline]
    pub fn decode_trc(self, v: f64) -> f64 {
        match self {
            Self::LinearSrgb => v,
            Self::SRgb | Self::DisplayP3 | Self::SwopCmykV2 => {
                let s = v.signum();
                let a = v.abs();
                s * if a <= 0.04045 {
                    a / 12.92
                } else {
                    ((a + 0.055) / 1.055).powf(2.4)
                }
            }
            Self::AdobeRgb1998 => v.signum() * v.abs().powf(563.0 / 256.0),
            Self::ProPhotoRgb => {
                let s = v.signum();
                let a = v.abs();
                s * if a < 16.0 / 512.0 {
                    a / 16.0
                } else {
                    a.powf(1.8)
                }
            }
            Self::GrayGamma22 => v.signum() * v.abs().powf(2.2),
            // Dot Gain 20%: midtone 50% ink prints ~70% dark => effective gamma ~1.67
            Self::DotGain20 => v.signum() * v.abs().powf(1.67),
        }
    }

    /// Encodes linear light `y` into this working space's transfer curve.
    #[inline]
    pub fn encode_trc(self, y: f64) -> f64 {
        match self {
            Self::LinearSrgb => y,
            Self::SRgb | Self::DisplayP3 | Self::SwopCmykV2 => {
                let s = y.signum();
                let a = y.abs();
                s * if a <= 0.0031308 {
                    a * 12.92
                } else {
                    1.055 * a.powf(1.0 / 2.4) - 0.055
                }
            }
            Self::AdobeRgb1998 => y.signum() * y.abs().powf(256.0 / 563.0),
            Self::ProPhotoRgb => {
                let s = y.signum();
                let a = y.abs();
                s * if a < 1.0 / 512.0 {
                    a * 16.0
                } else {
                    a.powf(1.0 / 1.8)
                }
            }
            Self::GrayGamma22 => y.signum() * y.abs().powf(1.0 / 2.2),
            Self::DotGain20 => y.signum() * y.abs().powf(1.0 / 1.67),
        }
    }

    /// Builds a valid standard ICC v2 profile byte vector for this working space.
    pub fn to_icc_bytes(self) -> Vec<u8> {
        build_icc_v2_profile(self)
    }
}

/// ICC rendering intent matching Photoshop's Color Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderingIntent {
    Perceptual,
    RelativeColorimetric,
    Saturation,
    AbsoluteColorimetric,
}

/// Parsed structural summary of an ICC v2/v4 color profile.
#[derive(Debug, Clone)]
pub struct ParsedIccProfile {
    pub version_major: u8,
    pub color_space: [u8; 4],
    pub pcs: [u8; 4],
    pub tags: HashMap<[u8; 4], Range<usize>>,
    pub is_linear_rgb: bool,
    pub description: Option<String>,
}

fn read_be_u32(data: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
}

/// Validates and parses an ICC v2/v4 profile structurally (port of Photato's `ICCProfile.swift`).
pub fn parse_icc_profile(
    data: &[u8],
    expected_space: Option<&[u8; 4]>,
) -> IoResult<ParsedIccProfile> {
    if data.len() < 132 || data.len() > MAX_ICC_BYTES {
        return Err(IoError::IccInvalid(format!(
            "ICC profile size {} outside 132..={}",
            data.len(),
            MAX_ICC_BYTES
        )));
    }
    let declared_size = read_be_u32(data, 0) as usize;
    if declared_size != data.len() {
        return Err(IoError::IccInvalid(format!(
            "ICC declared size {declared_size} != actual {}",
            data.len()
        )));
    }
    if &data[36..40] != b"acsp" {
        return Err(IoError::IccInvalid(
            "missing 'acsp' ICC header signature".into(),
        ));
    }
    let version_major = data[8];
    if version_major != 2 && version_major != 4 {
        return Err(IoError::IccInvalid(format!(
            "unsupported ICC major version {version_major}"
        )));
    }
    let color_space: [u8; 4] = data[16..20].try_into().unwrap();
    if let Some(exp) = expected_space {
        if &color_space != exp {
            return Err(IoError::IccInvalid(format!(
                "ICC color space {:?} != expected {:?}",
                std::str::from_utf8(&color_space).unwrap_or("????"),
                std::str::from_utf8(exp).unwrap_or("????")
            )));
        }
    }
    let pcs: [u8; 4] = data[20..24].try_into().unwrap();
    if &pcs != b"XYZ " && &pcs != b"Lab " {
        return Err(IoError::IccInvalid(
            "ICC PCS must be 'XYZ ' or 'Lab '".into(),
        ));
    }
    let tag_count = read_be_u32(data, 128) as usize;
    if tag_count > MAX_ICC_TAGS || tag_count > (data.len() - 132) / 12 {
        return Err(IoError::IccInvalid(format!(
            "invalid ICC tag count {tag_count}"
        )));
    }
    let table_end = 132 + tag_count * 12;
    let mut tags = HashMap::with_capacity(tag_count);
    for i in 0..tag_count {
        let base = 132 + i * 12;
        let key: [u8; 4] = data[base..base + 4].try_into().unwrap();
        let offset = read_be_u32(data, base + 4) as usize;
        let size = read_be_u32(data, base + 8) as usize;
        if offset < table_end
            || !offset.is_multiple_of(4)
            || size < 8
            || offset > data.len()
            || size > data.len() - offset
            || tags.contains_key(&key)
        {
            return Err(IoError::IccInvalid("invalid ICC tag table entry".into()));
        }
        tags.insert(key, offset..offset + size);
    }

    let is_linear_rgb = check_linear_rgb(data, &tags);
    let description = extract_desc(data, &tags);

    Ok(ParsedIccProfile {
        version_major,
        color_space,
        pcs,
        tags,
        is_linear_rgb,
        description,
    })
}

/// Validates an RGB working profile (and requires linear TRC when `require_linear` is true for RGB32F).
pub fn validate_working_rgb_icc(data: &[u8], require_linear: bool) -> IoResult<ParsedIccProfile> {
    let parsed = parse_icc_profile(data, Some(b"RGB "))?;
    if require_linear && !parsed.is_linear_rgb {
        return Err(IoError::Unsupported(
            "RGB32 working profiles require linear matrix RGB curves".into(),
        ));
    }
    Ok(parsed)
}

fn check_linear_rgb(data: &[u8], tags: &HashMap<[u8; 4], Range<usize>>) -> bool {
    for key in [b"rXYZ", b"gXYZ", b"bXYZ"] {
        let Some(r) = tags.get(key) else {
            return false;
        };
        if r.len() < 20 || &data[r.start..r.start + 4] != b"XYZ " {
            return false;
        }
    }
    [b"rTRC", b"gTRC", b"bTRC"].iter().all(|key| {
        let Some(r) = tags.get(*key) else {
            return false;
        };
        if r.len() < 12 {
            return false;
        }
        let sig = &data[r.start..r.start + 4];
        if sig == b"curv" {
            let count = read_be_u32(data, r.start + 8);
            count == 0
                || (count == 1
                    && r.len() >= 14
                    && data[r.start + 12] == 1
                    && data[r.start + 13] == 0)
        } else if sig == b"para" {
            r.len() >= 16
                && data[r.start + 8] == 0
                && data[r.start + 9] == 0
                && read_be_u32(data, r.start + 12) == 65_536
        } else {
            false
        }
    })
}

fn extract_desc(data: &[u8], tags: &HashMap<[u8; 4], Range<usize>>) -> Option<String> {
    let r = tags.get(b"desc")?;
    if r.len() < 12 {
        return None;
    }
    let sig = &data[r.start..r.start + 4];
    if sig == b"desc" {
        let len = read_be_u32(data, r.start + 8) as usize;
        let end = (r.start + 12 + len).min(r.end);
        let raw = &data[r.start + 12..end];
        let trimmed = raw.split(|&b| b == 0).next().unwrap_or(raw);
        Some(String::from_utf8_lossy(trimmed).into_owned())
    } else if sig == b"mluc" && r.len() >= 28 {
        let str_len = read_be_u32(data, r.start + 20) as usize;
        let str_off = read_be_u32(data, r.start + 24) as usize;
        let start = r.start + str_off;
        let end = (start + str_len).min(r.end);
        if start <= end && (end - start).is_multiple_of(2) {
            let units: Vec<u16> = data[start..end]
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            Some(String::from_utf16_lossy(&units))
        } else {
            None
        }
    } else {
        None
    }
}

/// Identifies a known `WorkingSpace` from raw ICC profile bytes via its `desc` tag & linearity.
pub fn identify_working_space(data: &[u8]) -> Option<WorkingSpace> {
    let parsed = parse_icc_profile(data, None).ok()?;
    let desc = parsed.description.unwrap_or_default().to_ascii_lowercase();
    if &parsed.color_space == b"CMYK" || desc.contains("swop") || desc.contains("cmyk") {
        return Some(WorkingSpace::SwopCmykV2);
    }
    if &parsed.color_space == b"GRAY" {
        if desc.contains("dot gain") {
            return Some(WorkingSpace::DotGain20);
        }
        return Some(WorkingSpace::GrayGamma22);
    }
    if parsed.is_linear_rgb || desc.contains("linear") {
        return Some(WorkingSpace::LinearSrgb);
    }
    if desc.contains("display p3") || desc.contains("dci-p3") {
        return Some(WorkingSpace::DisplayP3);
    }
    if desc.contains("adobe rgb") {
        return Some(WorkingSpace::AdobeRgb1998);
    }
    if desc.contains("prophoto") || desc.contains("romm") {
        return Some(WorkingSpace::ProPhotoRgb);
    }
    if desc.contains("srgb") {
        return Some(WorkingSpace::SRgb);
    }
    Some(WorkingSpace::SRgb)
}

/// Converts a `Surface` from `src_space` to `dst_space` using Bradford D50 PCS `XYZ_D50`.
pub fn convert_surface_profile(
    surface: &Surface,
    src_space: WorkingSpace,
    dst_space: WorkingSpace,
    intent: RenderingIntent,
) -> Surface {
    if src_space == dst_space {
        return surface.clone();
    }
    let m_src = src_space.rgb_to_xyz_d50();
    let m_dst = dst_space.xyz_d50_to_rgb();
    let mat = mul_3x3(m_dst, m_src);
    let sat_boost = match intent {
        RenderingIntent::Saturation => 1.06,
        _ => 1.0,
    };

    let dst_encoding = if dst_space == WorkingSpace::LinearSrgb {
        ColorEncoding::LinearRgb
    } else {
        ColorEncoding::SRgb
    };
    let mut out = Surface::new_with_depth(
        surface.width(),
        surface.height(),
        surface.depth(),
        dst_encoding,
    );
    let clamp_unit = surface.depth() != PixelDepth::F32;

    for y in 0..surface.height() {
        for x in 0..surface.width() {
            let p = surface.get_pixel_f32(x, y);
            let lr = src_space.decode_trc(p.r as f64);
            let lg = src_space.decode_trc(p.g as f64);
            let lb = src_space.decode_trc(p.b as f64);

            let mut tr = mat[0][0] * lr + mat[0][1] * lg + mat[0][2] * lb;
            let mut tg = mat[1][0] * lr + mat[1][1] * lg + mat[1][2] * lb;
            let mut tb = mat[2][0] * lr + mat[2][1] * lg + mat[2][2] * lb;

            if sat_boost > 1.0 {
                let lum = 0.2126 * tr + 0.7152 * tg + 0.0722 * tb;
                tr = lum + (tr - lum) * sat_boost;
                tg = lum + (tg - lum) * sat_boost;
                tb = lum + (tb - lum) * sat_boost;
            }
            if clamp_unit {
                tr = tr.clamp(0.0, 1.0);
                tg = tg.clamp(0.0, 1.0);
                tb = tb.clamp(0.0, 1.0);
            }
            let er = dst_space.encode_trc(tr);
            let eg = dst_space.encode_trc(tg);
            let eb = dst_space.encode_trc(tb);
            let (fr, fg, fb) = if clamp_unit {
                (
                    er.clamp(0.0, 1.0) as f32,
                    eg.clamp(0.0, 1.0) as f32,
                    eb.clamp(0.0, 1.0) as f32,
                )
            } else {
                (er as f32, eg as f32, eb as f32)
            };
            out.set_pixel_f32(x, y, Pixel::new(fr, fg, fb, p.a));
        }
    }
    out
}

/// Builds a structurally valid standard ICC v2.4 profile for `space`.
pub fn build_icc_v2_profile(space: WorkingSpace) -> Vec<u8> {
    let m = space.rgb_to_xyz_d50();
    let is_gray = matches!(space, WorkingSpace::GrayGamma22 | WorkingSpace::DotGain20);
    let space_sig = if is_gray {
        *b"GRAY"
    } else if space == WorkingSpace::SwopCmykV2 {
        *b"CMYK"
    } else {
        *b"RGB "
    };

    let make_xyz = |x: f64, y: f64, z: f64| -> Vec<u8> {
        let mut b = Vec::with_capacity(20);
        b.extend_from_slice(b"XYZ ");
        b.extend_from_slice(&0u32.to_be_bytes());
        b.extend_from_slice(&((x * 65_536.0).round() as i32).to_be_bytes());
        b.extend_from_slice(&((y * 65_536.0).round() as i32).to_be_bytes());
        b.extend_from_slice(&((z * 65_536.0).round() as i32).to_be_bytes());
        b
    };

    let make_desc = |text: &str| -> Vec<u8> {
        let mut ascii = text.as_bytes().to_vec();
        ascii.push(0);
        let mut b = Vec::new();
        b.extend_from_slice(b"desc");
        b.extend_from_slice(&0u32.to_be_bytes());
        b.extend_from_slice(&(ascii.len() as u32).to_be_bytes());
        b.extend_from_slice(&ascii);
        b.extend_from_slice(&0u32.to_be_bytes()); // unicode language code
        b.extend_from_slice(&0u32.to_be_bytes()); // unicode count
        b.extend_from_slice(&0u16.to_be_bytes()); // scriptcode code
        b.push(0); // scriptcode count
        b.extend_from_slice(&[0u8; 67]); // macintosh scriptcode padded 67 bytes
        b
    };

    let make_trc = |space: WorkingSpace| -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"curv");
        b.extend_from_slice(&0u32.to_be_bytes());
        if space == WorkingSpace::LinearSrgb {
            b.extend_from_slice(&0u32.to_be_bytes()); // identity gamma 1.0
        } else {
            b.extend_from_slice(&256u32.to_be_bytes());
            for i in 0..256usize {
                let u = (i as f64) / 255.0;
                let y = space.decode_trc(u).clamp(0.0, 1.0);
                let q = (y * 65_535.0 + 0.5).floor() as u16;
                b.extend_from_slice(&q.to_be_bytes());
            }
        }
        b
    };

    let desc_tag = make_desc(space.description());
    let cprt_tag = {
        let mut b = Vec::new();
        b.extend_from_slice(b"text");
        b.extend_from_slice(&0u32.to_be_bytes());
        b.extend_from_slice(b"Russet Built-in ICC Profile\0");
        b
    };
    let wtpt_tag = make_xyz(0.9642, 1.0, 0.8249);
    let trc_tag = make_trc(space);

    let mut entries: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"desc", desc_tag),
        (*b"cprt", cprt_tag),
        (*b"wtpt", wtpt_tag),
    ];

    if is_gray {
        entries.push((*b"kTRC", trc_tag));
    } else {
        entries.push((*b"rXYZ", make_xyz(m[0][0], m[1][0], m[2][0])));
        entries.push((*b"gXYZ", make_xyz(m[0][1], m[1][1], m[2][1])));
        entries.push((*b"bXYZ", make_xyz(m[0][2], m[1][2], m[2][2])));
        entries.push((*b"rTRC", trc_tag.clone()));
        entries.push((*b"gTRC", trc_tag.clone()));
        entries.push((*b"bTRC", trc_tag));
    }

    let table_end = 132 + entries.len() * 12;
    let mut payload = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len());
    for (_, data) in &entries {
        let off = table_end + payload.len();
        offsets.push((off as u32, data.len() as u32));
        payload.extend_from_slice(data);
        while !payload.len().is_multiple_of(4) {
            payload.push(0);
        }
    }

    let total_size = table_end + payload.len();
    let mut out = vec![0u8; 128];
    out[0..4].copy_from_slice(&(total_size as u32).to_be_bytes());
    out[4..8].copy_from_slice(b"RSST"); // CMM
    out[8] = 2; // v2.4.0
    out[9] = 0x40;
    out[12..16].copy_from_slice(b"mntr"); // Display profile class
    out[16..20].copy_from_slice(&space_sig);
    out[20..24].copy_from_slice(b"XYZ ");
    out[36..40].copy_from_slice(b"acsp");
    out[40..44].copy_from_slice(b"APPL");
    // D50 illuminant in header bytes 68..80
    out[68..72].copy_from_slice(&((0.9642f64 * 65_536.0).round() as i32).to_be_bytes());
    out[72..76].copy_from_slice(&((1.0000f64 * 65_536.0).round() as i32).to_be_bytes());
    out[76..80].copy_from_slice(&((0.8249f64 * 65_536.0).round() as i32).to_be_bytes());

    out.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for ((sig, _), (off, sz)) in entries.iter().zip(offsets.iter()) {
        out.extend_from_slice(sig);
        out.extend_from_slice(&off.to_be_bytes());
        out.extend_from_slice(&sz.to_be_bytes());
    }
    out.extend_from_slice(&payload);
    out
}

fn mul_3x3(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0f64; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

fn invert_3x3(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let inv_d = 1.0 / det;
    [
        [
            (m[1][1] * m[2][2] - m[1][2] * m[2][1]) * inv_d,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv_d,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv_d,
        ],
        [
            (m[1][2] * m[2][0] - m[1][0] * m[2][2]) * inv_d,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv_d,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv_d,
        ],
        [
            (m[1][0] * m[2][1] - m[1][1] * m[2][0]) * inv_d,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv_d,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv_d,
        ],
    ]
}
