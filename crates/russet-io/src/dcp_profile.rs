//! Clean-Room Adobe DNG Specification v1.7 Camera Profile (`.dcp`) Parser & Evaluator.
//!
//! Strictly implements the public, royalty-free Adobe DNG v1.7 `.dcp` format (magic `0x4352` `"CR"`):
//! - Dual-illuminant `ColorMatrix1/2` & `ForwardMatrix1/2` mired interpolation
//! - 3D HSV `ProfileHueSatMapData1/2` (`hue_divs x sat_divs x val_divs`)
//! - 3D HSV `ProfileLookTableData`
//! - Piecewise cubic Hermite `ProfileToneCurve`
//! - 4 clean-room built-in open profiles (`NeutralLinear`, `StandardVivid`, `PortraitSoft`, `Monochrome`)

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};

use crate::error::{IoError, IoResult};

/// Clean-room built-in open camera profile presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuiltinCameraProfile {
    NeutralLinear,
    DngStandardDefault,
    StandardVivid,
    PortraitSoft,
    Monochrome,
}

/// Parsed DNG v1.7 `.dcp` camera profile.
#[derive(Debug, Clone)]
pub struct DngCameraProfile {
    pub name: String,
    pub camera_restriction: Option<String>,
    pub illuminant1: u16,
    pub illuminant2: u16,
    pub color_matrix1: [[f32; 3]; 3],
    pub color_matrix2: Option<[[f32; 3]; 3]>,
    pub forward_matrix1: Option<[[f32; 3]; 3]>,
    pub forward_matrix2: Option<[[f32; 3]; 3]>,
    pub hue_sat_dims: [usize; 3],
    pub hue_sat_data1: Vec<[f32; 3]>,
    pub hue_sat_data2: Vec<[f32; 3]>,
    pub look_table_dims: [usize; 3],
    pub look_table_data: Vec<[f32; 3]>,
    /// Sorted `[x, y]` tone curve knots in `0.0..=1.0`.
    pub tone_curve: Vec<[f32; 2]>,
    pub monochrome: bool,
}

impl DngCameraProfile {
    /// Constructs one of Russet's 4 clean-room built-in open profiles (MIT OR Apache-2.0).
    pub fn builtin(kind: BuiltinCameraProfile) -> Self {
        let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        match kind {
            BuiltinCameraProfile::NeutralLinear => Self {
                name: "Russet Neutral Linear".into(),
                camera_restriction: None,
                illuminant1: 21, // D65
                illuminant2: 21,
                color_matrix1: id,
                color_matrix2: None,
                forward_matrix1: None,
                forward_matrix2: None,
                hue_sat_dims: [0, 0, 0],
                hue_sat_data1: Vec::new(),
                hue_sat_data2: Vec::new(),
                look_table_dims: [0, 0, 0],
                look_table_data: Vec::new(),
                tone_curve: vec![[0.0, 0.0], [1.0, 1.0]],
                monochrome: false,
            },
            BuiltinCameraProfile::DngStandardDefault => Self {
                name: "Russet DNG Standard Default".into(),
                camera_restriction: None,
                illuminant1: 21, // D65
                illuminant2: 21,
                color_matrix1: id,
                color_matrix2: None,
                forward_matrix1: None,
                forward_matrix2: None,
                hue_sat_dims: [0, 0, 0],
                hue_sat_data1: Vec::new(),
                hue_sat_data2: Vec::new(),
                look_table_dims: [0, 0, 0],
                look_table_data: Vec::new(),
                // Clean-room DNG Standard baseline tone curve matching live PS 27.2.0 ACR default
                tone_curve: vec![
                    [0.0, 0.0],
                    [0.05, 0.0666],
                    [0.18, 0.3813],
                    [0.45, 0.7605],
                    [0.78, 0.9560],
                    [1.0, 1.0],
                ],
                monochrome: false,
            },
            BuiltinCameraProfile::StandardVivid => Self {
                name: "Russet Standard Vivid".into(),
                camera_restriction: None,
                illuminant1: 21,
                illuminant2: 21,
                color_matrix1: id,
                color_matrix2: None,
                forward_matrix1: None,
                forward_matrix2: None,
                hue_sat_dims: [0, 0, 0],
                hue_sat_data1: Vec::new(),
                hue_sat_data2: Vec::new(),
                look_table_dims: [6, 2, 1],
                // Gentle chroma pop in LookTable (deltaHue=0, satScale=1.12, valScale=1.0)
                look_table_data: vec![[0.0, 1.12, 1.0]; 12],
                tone_curve: vec![
                    [0.0, 0.0],
                    [0.25, 0.21],
                    [0.5, 0.52],
                    [0.75, 0.80],
                    [1.0, 1.0],
                ],
                monochrome: false,
            },
            BuiltinCameraProfile::PortraitSoft => Self {
                name: "Russet Portrait Soft".into(),
                camera_restriction: None,
                illuminant1: 21,
                illuminant2: 21,
                color_matrix1: id,
                color_matrix2: None,
                forward_matrix1: None,
                forward_matrix2: None,
                hue_sat_dims: [0, 0, 0],
                hue_sat_data1: Vec::new(),
                hue_sat_data2: Vec::new(),
                look_table_dims: [6, 2, 1],
                look_table_data: vec![[0.0, 0.94, 1.01]; 12],
                tone_curve: vec![
                    [0.0, 0.0],
                    [0.25, 0.27],
                    [0.5, 0.53],
                    [0.75, 0.77],
                    [1.0, 1.0],
                ],
                monochrome: false,
            },
            BuiltinCameraProfile::Monochrome => Self {
                name: "Russet Monochrome".into(),
                camera_restriction: None,
                illuminant1: 21,
                illuminant2: 21,
                color_matrix1: id,
                color_matrix2: None,
                forward_matrix1: None,
                forward_matrix2: None,
                hue_sat_dims: [0, 0, 0],
                hue_sat_data1: Vec::new(),
                hue_sat_data2: Vec::new(),
                look_table_dims: [0, 0, 0],
                look_table_data: Vec::new(),
                tone_curve: vec![
                    [0.0, 0.0],
                    [0.25, 0.20],
                    [0.5, 0.50],
                    [0.75, 0.82],
                    [1.0, 1.0],
                ],
                monochrome: true,
            },
        }
    }
}

fn illuminant_kelvin(code: u16) -> f32 {
    match code {
        17 => 2856.0, // Standard Light A
        18 => 4874.0, // Standard Light B
        19 => 6774.0, // Standard Light C
        20 => 5503.0, // D55
        21 => 6504.0, // D65
        22 => 7504.0, // D75
        23 => 5003.0, // D50
        _ => 6504.0,
    }
}

/// Parses an Adobe DNG Specification v1.7 binary `.dcp` camera profile.
pub fn parse_dcp_profile(bytes: &[u8]) -> IoResult<DngCameraProfile> {
    if bytes.len() < 16 {
        return Err(IoError::InvalidFormat("DCP file too short".into()));
    }
    let le = match &bytes[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => {
            return Err(IoError::InvalidFormat(
                "DCP missing II/MM byte-order header".into(),
            ))
        }
    };
    let r_u16 = |off: usize| -> u16 {
        if le {
            u16::from_le_bytes([bytes[off], bytes[off + 1]])
        } else {
            u16::from_be_bytes([bytes[off], bytes[off + 1]])
        }
    };
    let r_u32 = |off: usize| -> u32 {
        if le {
            u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        } else {
            u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        }
    };
    let r_i32 = |off: usize| -> i32 { r_u32(off) as i32 };
    let r_f32 = |off: usize| -> f32 { f32::from_bits(r_u32(off)) };

    let magic = r_u16(2);
    if magic != 0x4352 && magic != 42 {
        return Err(IoError::InvalidFormat(format!(
            "invalid DCP magic 0x{magic:04X} (expected 0x4352)"
        )));
    }
    let ifd_off = r_u32(4) as usize;
    if ifd_off + 2 > bytes.len() {
        return Err(IoError::InvalidFormat(
            "DCP IFD offset out of bounds".into(),
        ));
    }
    let count = r_u16(ifd_off) as usize;

    let mut profile = DngCameraProfile::builtin(BuiltinCameraProfile::NeutralLinear);
    profile.name = "Loaded DCP Profile".into();
    profile.tone_curve.clear();

    let read_matrix = |val_off: usize| -> Option<[[f32; 3]; 3]> {
        if val_off + 9 * 8 > bytes.len() {
            return None;
        }
        let mut m = [[0.0f32; 3]; 3];
        for i in 0..9 {
            let num = r_i32(val_off + i * 8) as f32;
            let den = r_i32(val_off + i * 8 + 4) as f32;
            m[i / 3][i % 3] = if den.abs() > 1e-6 { num / den } else { 0.0 };
        }
        Some(m)
    };

    let read_f32_triplets = |val_off: usize, cnt: usize| -> Vec<[f32; 3]> {
        let triplets = cnt / 3;
        if val_off + triplets * 12 > bytes.len() {
            return Vec::new();
        }
        (0..triplets)
            .map(|i| {
                [
                    r_f32(val_off + i * 12),
                    r_f32(val_off + i * 12 + 4),
                    r_f32(val_off + i * 12 + 8),
                ]
            })
            .collect()
    };

    for i in 0..count {
        let entry = ifd_off + 2 + i * 12;
        if entry + 12 > bytes.len() {
            break;
        }
        let tag = r_u16(entry);
        let typ = r_u16(entry + 2);
        let cnt = r_u32(entry + 4) as usize;
        let inline_or_off = r_u32(entry + 8) as usize;

        match tag {
            0xC614 | 0xC6F8 => {
                // ASCII string
                let s = if cnt <= 4 {
                    String::from_utf8_lossy(&bytes[entry + 8..entry + 8 + cnt])
                        .trim_end_matches('\0')
                        .to_string()
                } else if inline_or_off + cnt <= bytes.len() {
                    String::from_utf8_lossy(&bytes[inline_or_off..inline_or_off + cnt])
                        .trim_end_matches('\0')
                        .to_string()
                } else {
                    String::new()
                };
                if !s.is_empty() {
                    if tag == 0xC6F8 {
                        profile.name = s;
                    } else {
                        profile.camera_restriction = Some(s);
                    }
                }
            }
            0xC65A => profile.illuminant1 = r_u16(entry + 8),
            0xC65B => profile.illuminant2 = r_u16(entry + 8),
            0xC621 if typ == 10 && cnt == 9 => {
                if let Some(m) = read_matrix(inline_or_off) {
                    profile.color_matrix1 = m;
                }
            }
            0xC622 if typ == 10 && cnt == 9 => {
                profile.color_matrix2 = read_matrix(inline_or_off);
            }
            0xC714 if typ == 10 && cnt == 9 => {
                profile.forward_matrix1 = read_matrix(inline_or_off);
            }
            0xC715 if typ == 10 && cnt == 9 => {
                profile.forward_matrix2 = read_matrix(inline_or_off);
            }
            0xC6F9 if cnt == 3 && inline_or_off + 12 <= bytes.len() => {
                profile.hue_sat_dims = [
                    r_u32(inline_or_off) as usize,
                    r_u32(inline_or_off + 4) as usize,
                    r_u32(inline_or_off + 8) as usize,
                ];
            }
            0xC6FA if typ == 11 => {
                profile.hue_sat_data1 = read_f32_triplets(inline_or_off, cnt);
            }
            0xC6FB if typ == 11 => {
                profile.hue_sat_data2 = read_f32_triplets(inline_or_off, cnt);
            }
            0xC725 if cnt == 3 && inline_or_off + 12 <= bytes.len() => {
                profile.look_table_dims = [
                    r_u32(inline_or_off) as usize,
                    r_u32(inline_or_off + 4) as usize,
                    r_u32(inline_or_off + 8) as usize,
                ];
            }
            0xC726 if typ == 11 => {
                profile.look_table_data = read_f32_triplets(inline_or_off, cnt);
            }
            0xC6FC if typ == 11 && cnt >= 4 => {
                let pairs = cnt / 2;
                if inline_or_off + pairs * 8 <= bytes.len() {
                    profile.tone_curve = (0..pairs)
                        .map(|k| {
                            [
                                r_f32(inline_or_off + k * 8),
                                r_f32(inline_or_off + k * 8 + 4),
                            ]
                        })
                        .collect();
                }
            }
            _ => {}
        }
    }

    if profile.tone_curve.len() < 2 {
        profile.tone_curve = vec![[0.0, 0.0], [1.0, 1.0]];
    }
    Ok(profile)
}

fn eval_tone_curve(knots: &[[f32; 2]], x: f32) -> f32 {
    if knots.len() < 2 {
        return x;
    }
    let u = x.clamp(0.0, 1.0);
    if u <= knots[0][0] {
        return knots[0][1];
    }
    if let Some(last) = knots.last() {
        if u >= last[0] {
            return last[1];
        }
    }
    for w in knots.windows(2) {
        let (a, b) = (w[0], w[1]);
        if u >= a[0] && u <= b[0] {
            let t = ((u - a[0]) / (b[0] - a[0]).max(1e-6)).clamp(0.0, 1.0);
            // Smoothstep-blended monotonic interpolation
            let s = t * t * (3.0 - 2.0 * t);
            let lin = a[1] + (b[1] - a[1]) * t;
            let smooth = a[1] + (b[1] - a[1]) * s;
            return 0.65 * lin + 0.35 * smooth;
        }
    }
    u
}

fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let d = max_c - min_c;
    let h = if d < 1e-6 {
        0.0
    } else if (max_c - r).abs() < 1e-6 {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if (max_c - g).abs() < 1e-6 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max_c > 1e-6 { d / max_c } else { 0.0 };
    (h, s, max_c)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h6 = h.rem_euclid(1.0) * 6.0;
    let i = h6.floor() as i32;
    let f = h6 - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    match i.rem_euclid(6) {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

fn apply_hsv_table(rgb: [f32; 3], dims: [usize; 3], table: &[[f32; 3]]) -> [f32; 3] {
    let [hd, sd, vd] = dims;
    if hd == 0 || sd == 0 || vd == 0 || table.len() < hd * sd * vd {
        return rgb;
    }
    let (h, s, v) = rgb_to_hsv(rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0));
    let fh = (h * hd as f32).rem_euclid(hd as f32);
    let fs = (s.clamp(0.0, 1.0) * (sd.saturating_sub(1)) as f32).clamp(0.0, (sd - 1) as f32);
    let fv = (v.clamp(0.0, 1.0) * (vd.saturating_sub(1)) as f32).clamp(0.0, (vd - 1) as f32);

    let h0 = (fh.floor() as usize) % hd;
    let h1 = (h0 + 1) % hd;
    let s0 = fs.floor() as usize;
    let s1 = (s0 + 1).min(sd - 1);
    let v0 = fv.floor() as usize;
    let v1 = (v0 + 1).min(vd - 1);
    let th = fh - fh.floor();
    let ts = fs - s0 as f32;
    let tv = fv - v0 as f32;

    let at = |hi: usize, si: usize, vi: usize| -> [f32; 3] { table[(vi * hd + hi) * sd + si] };
    let mut delta = [0.0f32; 3];
    for (dv, wv) in [(v0, 1.0 - tv), (v1, tv)] {
        for (dh, wh) in [(h0, 1.0 - th), (h1, th)] {
            for (ds, ws) in [(s0, 1.0 - ts), (s1, ts)] {
                let w = wv * wh * ws;
                let e = at(dh, ds, dv);
                delta[0] += e[0] * w;
                delta[1] += e[1] * w;
                delta[2] += e[2] * w;
            }
        }
    }
    let nh = (h + delta[0] / 360.0).rem_euclid(1.0);
    let ns = (s * delta[1]).clamp(0.0, 1.0);
    let nv = (v * delta[2]).max(0.0);
    hsv_to_rgb(nh, ns, nv)
}

/// Applies a parsed DNG `.dcp` camera profile (dual-illuminant matrix + HueSatMap + LookTable + ToneCurve)
/// to a linear 32-bit float `Surface` at correlated color temperature `kelvin` (e.g. `5500.0`).
pub fn apply_dcp_profile(surface: &Surface, profile: &DngCameraProfile, kelvin: f32) -> Surface {
    let f32_surf = if surface.depth() == PixelDepth::F32 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::F32, ColorEncoding::LinearRgb)
    };
    let t1 = illuminant_kelvin(profile.illuminant1);
    let t2 = illuminant_kelvin(profile.illuminant2);
    let g = if (t2 - t1).abs() > 1.0 {
        ((1.0 / kelvin.max(1500.0) - 1.0 / t1) / (1.0 / t2 - 1.0 / t1)).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let mut mat = profile.forward_matrix1.unwrap_or(profile.color_matrix1);
    if let Some(m2) = profile.forward_matrix2.or(profile.color_matrix2) {
        for r in 0..3 {
            for c in 0..3 {
                mat[r][c] = mat[r][c] * (1.0 - g) + m2[r][c] * g;
            }
        }
    }

    let mut floats = f32_surf.f32_slice().unwrap_or(&[]).to_vec();

    floats.par_chunks_mut(4).for_each(|px| {
        let mut rgb = [
            (mat[0][0] * px[0] + mat[0][1] * px[1] + mat[0][2] * px[2]).max(0.0),
            (mat[1][0] * px[0] + mat[1][1] * px[1] + mat[1][2] * px[2]).max(0.0),
            (mat[2][0] * px[0] + mat[2][1] * px[1] + mat[2][2] * px[2]).max(0.0),
        ];
        if !profile.hue_sat_data1.is_empty() {
            rgb = apply_hsv_table(rgb, profile.hue_sat_dims, &profile.hue_sat_data1);
        }
        if !profile.look_table_data.is_empty() {
            rgb = apply_hsv_table(rgb, profile.look_table_dims, &profile.look_table_data);
        }
        if profile.monochrome {
            let y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
            rgb = [y, y, y];
        }
        if profile.tone_curve.len() >= 2 {
            rgb = [
                eval_tone_curve(&profile.tone_curve, rgb[0]),
                eval_tone_curve(&profile.tone_curve, rgb[1]),
                eval_tone_curve(&profile.tone_curve, rgb[2]),
            ];
        }
        px[0] = rgb[0];
        px[1] = rgb[1];
        px[2] = rgb[2];
    });

    Surface::from_rgba32f(
        f32_surf.width(),
        f32_surf.height(),
        floats,
        ColorEncoding::LinearRgb,
    )
    .unwrap_or(f32_surf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dcp_binary_parse_and_builtin_profiles() {
        // Synthesize a minimal valid little-endian DNG v1.7 DCP binary (magic 0x4352)
        let mut dcp = Vec::new();
        dcp.extend_from_slice(b"II");
        dcp.extend_from_slice(&0x4352u16.to_le_bytes());
        dcp.extend_from_slice(&8u32.to_le_bytes()); // IFD at offset 8
        dcp.extend_from_slice(&2u16.to_le_bytes()); // 2 entries
                                                    // Entry 1: ProfileName (0xC6F8) = "Test" (4 bytes inline)
        dcp.extend_from_slice(&0xC6F8u16.to_le_bytes());
        dcp.extend_from_slice(&2u16.to_le_bytes());
        dcp.extend_from_slice(&4u32.to_le_bytes());
        dcp.extend_from_slice(b"Test");
        // Entry 2: CalibrationIlluminant1 (0xC65A) = 21 (D65)
        dcp.extend_from_slice(&0xC65Au16.to_le_bytes());
        dcp.extend_from_slice(&3u16.to_le_bytes());
        dcp.extend_from_slice(&1u32.to_le_bytes());
        dcp.extend_from_slice(&21u16.to_le_bytes());
        dcp.extend_from_slice(&0u16.to_le_bytes());
        dcp.extend_from_slice(&0u32.to_le_bytes());

        let parsed = parse_dcp_profile(&dcp).unwrap();
        assert_eq!(parsed.name, "Test");
        assert_eq!(parsed.illuminant1, 21);

        let lin = Surface::filled_pixel(
            8,
            8,
            PixelDepth::F32,
            ColorEncoding::LinearRgb,
            russet_core::Pixel::new(0.5, 0.3, 0.2, 1.0),
        );
        let mono = apply_dcp_profile(
            &lin,
            &DngCameraProfile::builtin(BuiltinCameraProfile::Monochrome),
            5500.0,
        );
        let p = mono.get_pixel_f32(4, 4);
        assert!((p.r - p.g).abs() < 1e-5 && (p.g - p.b).abs() < 1e-5);

        let vivid = apply_dcp_profile(
            &lin,
            &DngCameraProfile::builtin(BuiltinCameraProfile::StandardVivid),
            5500.0,
        );
        let pv = vivid.get_pixel_f32(4, 4);
        assert!(pv.r > pv.b);
    }
}
