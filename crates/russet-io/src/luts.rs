//! Adobe/Iridas `.cube` (1D & 3D) and Autodesk `.3dl` Color Lookup Table Codecs
//! + Tetrahedral 3D LUT Surface Evaluator (Photoshop `Color Lookup` parity).

use russet_core::{ColorEncoding, PixelDepth, Surface};

use crate::error::{IoError, IoResult};

/// Parsed 1D or 3D Color Lookup Table.
#[derive(Debug, Clone)]
pub enum ColorLut {
    Lut1D {
        title: String,
        domain_min: [f32; 3],
        domain_max: [f32; 3],
        /// Entries indexed `0..size` storing `[r, g, b]` in `0.0..=1.0`.
        table: Vec<[f32; 3]>,
    },
    Lut3D {
        title: String,
        domain_min: [f32; 3],
        domain_max: [f32; 3],
        /// Cube edge dimension `N` (`table.len() == N * N * N`).
        /// Stored in standard `.cube` order: R fastest, then G, then B (`idx = (b * N + g) * N + r`).
        size: usize,
        table: Vec<[f32; 3]>,
    },
}

impl ColorLut {
    pub fn title(&self) -> &str {
        match self {
            Self::Lut1D { title, .. } | Self::Lut3D { title, .. } => title,
        }
    }

    pub fn grid_size(&self) -> usize {
        match self {
            Self::Lut1D { table, .. } => table.len(),
            Self::Lut3D { size, .. } => *size,
        }
    }

    /// Evaluates a normalized RGB triple (`0.0..=1.0`) using linear (1D) or tetrahedral (3D) interpolation.
    #[inline]
    pub fn evaluate(&self, rgb: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Lut1D {
                domain_min,
                domain_max,
                table,
                ..
            } => {
                let n = table.len();
                if n < 2 {
                    return rgb;
                }
                let mut out = [0.0f32; 3];
                for c in 0..3 {
                    let span = (domain_max[c] - domain_min[c]).max(1e-6);
                    let t = ((rgb[c] - domain_min[c]) / span).clamp(0.0, 1.0) * (n - 1) as f32;
                    let i0 = (t.floor() as usize).min(n - 2);
                    let f = t - i0 as f32;
                    out[c] = table[i0][c] * (1.0 - f) + table[i0 + 1][c] * f;
                }
                out
            }
            Self::Lut3D {
                domain_min,
                domain_max,
                size,
                table,
                ..
            } => {
                let n = *size;
                if n < 2 || table.len() < n * n * n {
                    return rgb;
                }
                let max_i = (n - 1) as f32;
                let rx = ((rgb[0] - domain_min[0]) / (domain_max[0] - domain_min[0]).max(1e-6))
                    .clamp(0.0, 1.0)
                    * max_i;
                let gx = ((rgb[1] - domain_min[1]) / (domain_max[1] - domain_min[1]).max(1e-6))
                    .clamp(0.0, 1.0)
                    * max_i;
                let bx = ((rgb[2] - domain_min[2]) / (domain_max[2] - domain_min[2]).max(1e-6))
                    .clamp(0.0, 1.0)
                    * max_i;

                let r0 = (rx.floor() as usize).min(n - 2);
                let g0 = (gx.floor() as usize).min(n - 2);
                let b0 = (bx.floor() as usize).min(n - 2);
                let r1 = r0 + 1;
                let g1 = g0 + 1;
                let b1 = b0 + 1;
                let dr = rx - r0 as f32;
                let dg = gx - g0 as f32;
                let db = bx - b0 as f32;

                let at = |r: usize, g: usize, b: usize| -> [f32; 3] { table[(b * n + g) * n + r] };
                let c000 = at(r0, g0, b0);
                let c111 = at(r1, g1, b1);

                // Exact 6-tetrahedron interpolation (matches Photoshop / ICC 3D CLUT math)
                let (c_a, c_b, wa, wb, wc) = if dr >= dg {
                    if dg >= db {
                        // dr >= dg >= db
                        (at(r1, g0, b0), at(r1, g1, b0), dr - dg, dg - db, db)
                    } else if dr >= db {
                        // dr >= db >= dg
                        (at(r1, g0, b0), at(r1, g0, b1), dr - db, db - dg, dg)
                    } else {
                        // db > dr >= dg
                        (at(r0, g0, b1), at(r1, g0, b1), db - dr, dr - dg, dg)
                    }
                } else if db > dg {
                    // db > dg > dr
                    (at(r0, g0, b1), at(r0, g1, b1), db - dg, dg - dr, dr)
                } else if db > dr {
                    // dg >= db > dr
                    (at(r0, g1, b0), at(r0, g1, b1), dg - db, db - dr, dr)
                } else {
                    // dg >= dr >= db
                    (at(r0, g1, b0), at(r1, g1, b0), dg - dr, dr - db, db)
                };
                let w0 = 1.0 - wa - wb - wc;
                [
                    c000[0] * w0 + c_a[0] * wa + c_b[0] * wb + c111[0] * wc,
                    c000[1] * w0 + c_a[1] * wa + c_b[1] * wb + c111[1] * wc,
                    c000[2] * w0 + c_a[2] * wa + c_b[2] * wb + c111[2] * wc,
                ]
            }
        }
    }
}

/// Parses an Iridas/Adobe `.cube` (1D or 3D) LUT text file.
pub fn parse_cube_lut(text: &str) -> IoResult<ColorLut> {
    let mut title = String::from("Untitled LUT");
    let mut domain_min = [0.0f32; 3];
    let mut domain_max = [1.0f32; 3];
    let mut size_1d: Option<usize> = None;
    let mut size_3d: Option<usize> = None;
    let mut table: Vec<[f32; 3]> = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("TITLE") {
            let t = rest.trim().trim_matches('"').trim();
            if !t.is_empty() {
                title = t.to_string();
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("DOMAIN_MIN") {
            let vals: Vec<f32> = rest
                .split_whitespace()
                .filter_map(|s| s.parse::<f32>().ok())
                .collect();
            if vals.len() == 3 {
                domain_min = [vals[0], vals[1], vals[2]];
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("DOMAIN_MAX") {
            let vals: Vec<f32> = rest
                .split_whitespace()
                .filter_map(|s| s.parse::<f32>().ok())
                .collect();
            if vals.len() == 3 {
                domain_max = [vals[0], vals[1], vals[2]];
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("LUT_1D_SIZE") {
            size_1d = rest.trim().parse::<usize>().ok();
            continue;
        }
        if let Some(rest) = line.strip_prefix("LUT_3D_SIZE") {
            size_3d = rest.trim().parse::<usize>().ok();
            continue;
        }
        // Data triple
        let mut parts = line.split_whitespace();
        if let (Some(r), Some(g), Some(b)) = (parts.next(), parts.next(), parts.next()) {
            if let (Ok(rf), Ok(gf), Ok(bf)) = (r.parse::<f32>(), g.parse::<f32>(), b.parse::<f32>())
            {
                table.push([rf, gf, bf]);
            }
        }
    }

    if let Some(n) = size_3d {
        if !(2..=129).contains(&n) {
            return Err(IoError::InvalidFormat(format!(
                "invalid LUT_3D_SIZE {n} (expected 2..=129)"
            )));
        }
        let expected = n * n * n;
        if table.len() != expected {
            return Err(IoError::InvalidFormat(format!(
                ".cube 3D LUT expected {expected} entries, found {}",
                table.len()
            )));
        }
        return Ok(ColorLut::Lut3D {
            title,
            domain_min,
            domain_max,
            size: n,
            table,
        });
    }
    if let Some(n) = size_1d {
        if !(2..=65536).contains(&n) || table.len() != n {
            return Err(IoError::InvalidFormat(format!(
                ".cube 1D LUT expected {n} entries, found {}",
                table.len()
            )));
        }
        return Ok(ColorLut::Lut1D {
            title,
            domain_min,
            domain_max,
            table,
        });
    }
    Err(IoError::InvalidFormat(
        ".cube file missing LUT_1D_SIZE or LUT_3D_SIZE".into(),
    ))
}

/// Parses an Autodesk/Lustre `.3dl` 3D LUT text file (auto-detecting 10/12/16-bit integer scale).
pub fn parse_3dl_lut(text: &str, title: impl Into<String>) -> IoResult<ColorLut> {
    let mut triples: Vec<[f32; 3]> = Vec::new();
    let mut max_val = 0.0f32;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("3DMESH") {
            continue;
        }
        let vals: Vec<f32> = line
            .split_whitespace()
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        // Skip shaper header line (usually 17 or 33 ascending integers)
        if vals.len() == 3 {
            max_val = max_val.max(vals[0]).max(vals[1]).max(vals[2]);
            triples.push([vals[0], vals[1], vals[2]]);
        }
    }
    if triples.len() < 8 {
        return Err(IoError::InvalidFormat(
            ".3dl LUT contains fewer than 8 grid entries".into(),
        ));
    }
    let n = (triples.len() as f64).cbrt().round() as usize;
    if n * n * n != triples.len() || !(2..=129).contains(&n) {
        return Err(IoError::InvalidFormat(format!(
            ".3dl entry count {} is not a valid cube N^3",
            triples.len()
        )));
    }
    let scale = if max_val <= 1.0 {
        1.0
    } else if max_val <= 1023.0 {
        1023.0
    } else if max_val <= 4095.0 {
        4095.0
    } else {
        65535.0
    };
    // `.3dl` stores B fastest, then G, then R; convert into canonical `.cube` order (R fastest).
    let mut table = vec![[0.0f32; 3]; n * n * n];
    for r in 0..n {
        for g in 0..n {
            for b in 0..n {
                let src = triples[(r * n + g) * n + b];
                table[(b * n + g) * n + r] = [
                    (src[0] / scale).clamp(0.0, 1.0),
                    (src[1] / scale).clamp(0.0, 1.0),
                    (src[2] / scale).clamp(0.0, 1.0),
                ];
            }
        }
    }
    Ok(ColorLut::Lut3D {
        title: title.into(),
        domain_min: [0.0; 3],
        domain_max: [1.0; 3],
        size: n,
        table,
    })
}

/// Auto-detects `.cube` vs `.3dl` and parses the LUT text.
pub fn parse_lut_auto(text: &str, name_hint: &str) -> IoResult<ColorLut> {
    if text.contains("LUT_3D_SIZE") || text.contains("LUT_1D_SIZE") {
        parse_cube_lut(text)
    } else {
        parse_3dl_lut(text, name_hint)
    }
}

/// Encodes a 3D `ColorLut` into standard Adobe/Iridas `.cube` text format.
pub fn encode_cube_lut(lut: &ColorLut) -> IoResult<String> {
    let mut out = String::new();
    match lut {
        ColorLut::Lut1D {
            title,
            domain_min,
            domain_max,
            table,
        } => {
            out.push_str(&format!("TITLE \"{title}\"\n"));
            out.push_str(&format!(
                "DOMAIN_MIN {:.6} {:.6} {:.6}\n",
                domain_min[0], domain_min[1], domain_min[2]
            ));
            out.push_str(&format!(
                "DOMAIN_MAX {:.6} {:.6} {:.6}\n",
                domain_max[0], domain_max[1], domain_max[2]
            ));
            out.push_str(&format!("LUT_1D_SIZE {}\n", table.len()));
            for px in table {
                out.push_str(&format!("{:.6} {:.6} {:.6}\n", px[0], px[1], px[2]));
            }
        }
        ColorLut::Lut3D {
            title,
            domain_min,
            domain_max,
            size,
            table,
        } => {
            out.push_str(&format!("TITLE \"{title}\"\n"));
            out.push_str(&format!(
                "DOMAIN_MIN {:.6} {:.6} {:.6}\n",
                domain_min[0], domain_min[1], domain_min[2]
            ));
            out.push_str(&format!(
                "DOMAIN_MAX {:.6} {:.6} {:.6}\n",
                domain_max[0], domain_max[1], domain_max[2]
            ));
            out.push_str(&format!("LUT_3D_SIZE {size}\n"));
            for px in table {
                out.push_str(&format!("{:.6} {:.6} {:.6}\n", px[0], px[1], px[2]));
            }
        }
    }
    Ok(out)
}

/// Applies a `ColorLut` (`.cube` or `.3dl`) directly to an RGBA surface with blend `intensity` (`0.0..=1.0`).
pub fn apply_color_lut(surface: &mut Surface, lut: &ColorLut, intensity: f32) {
    let alpha = intensity.clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return;
    }
    let inv = 1.0 - alpha;
    if surface.depth() != PixelDepth::U8 {
        let mut s8 = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        apply_color_lut(&mut s8, lut, alpha);
        *surface = s8.converted(surface.depth(), surface.color_encoding());
        return;
    }
    for px in surface.bytes_mut().chunks_exact_mut(4) {
        let rgb = [
            px[0] as f32 / 255.0,
            px[1] as f32 / 255.0,
            px[2] as f32 / 255.0,
        ];
        let mapped = lut.evaluate(rgb);
        px[0] = ((mapped[0].clamp(0.0, 1.0) * alpha + rgb[0] * inv) * 255.0 + 0.5) as u8;
        px[1] = ((mapped[1].clamp(0.0, 1.0) * alpha + rgb[1] * inv) * 255.0 + 0.5) as u8;
        px[2] = ((mapped[2].clamp(0.0, 1.0) * alpha + rgb[2] * inv) * 255.0 + 0.5) as u8;
    }
}
