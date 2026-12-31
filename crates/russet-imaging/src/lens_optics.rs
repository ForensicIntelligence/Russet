//! Clean-Room Lens Optics Correction Engine (Brown-Conrady Distortion, Lateral Chromatic Aberration,
//! and Radial Vignetting) with `.lcp` (Adobe Lens Correction Profile XML) and Lensfun XML parsers.
//!
//! Zero copyleft XML database files are bundled in Russet; users may load any `.lcp` or Lensfun
//! XML profile file from disk or dial manual overrides directly in Camera Raw / Lens Correction.

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};

/// Clean-room optical lens correction parameters for a specific focal length & aperture.
#[derive(Debug, Clone, PartialEq)]
pub struct LensOpticsParams {
    pub lens_name: String,
    pub focal_length_mm: f32,
    pub aperture_f: f32,
    /// Brown-Conrady radial distortion coefficients `(k1, k2, k3)`.
    pub k1: f32,
    pub k2: f32,
    pub k3: f32,
    /// Tangential decentering distortion `(p1, p2)`.
    pub p1: f32,
    pub p2: f32,
    /// Lateral Chromatic Aberration: Red channel radial scale (`1.0` = neutral) + quadratic term.
    pub ca_red_scale: f32,
    pub ca_red_k2: f32,
    /// Lateral Chromatic Aberration: Blue channel radial scale (`1.0` = neutral) + quadratic term.
    pub ca_blue_scale: f32,
    pub ca_blue_k2: f32,
    /// Radial vignetting gain polynomial: `gain(r) = 1 / (1 + v1*r^2 + v2*r^4 + v3*r^6)`.
    pub vig_v1: f32,
    pub vig_v2: f32,
    pub vig_v3: f32,
    /// Overall strength scales (`0.0..=2.0`, default `1.0`).
    pub distortion_scale: f32,
    pub ca_enabled: bool,
    pub vignetting_scale: f32,
}

impl Default for LensOpticsParams {
    fn default() -> Self {
        Self {
            lens_name: "Manual Lens Profile".to_string(),
            focal_length_mm: 50.0,
            aperture_f: 2.8,
            k1: 0.0,
            k2: 0.0,
            k3: 0.0,
            p1: 0.0,
            p2: 0.0,
            ca_red_scale: 1.0,
            ca_red_k2: 0.0,
            ca_blue_scale: 1.0,
            ca_blue_k2: 0.0,
            vig_v1: 0.0,
            vig_v2: 0.0,
            vig_v3: 0.0,
            distortion_scale: 1.0,
            ca_enabled: true,
            vignetting_scale: 1.0,
        }
    }
}

fn extract_xml_attr_or_tag(xml: &str, key: &str) -> Option<String> {
    // Matches either `key="value"` or `<key>value</key>` cleanly with zero extra XML crate deps.
    let attr_pat = format!("{key}=\"");
    if let Some(pos) = xml.find(&attr_pat) {
        let rest = &xml[pos + attr_pat.len()..];
        if let Some(end) = rest.find('"') {
            return Some(rest[..end].trim().to_string());
        }
    }
    let open_pat = format!("<{key}>");
    let close_pat = format!("</{key}>");
    if let Some(pos) = xml.find(&open_pat) {
        let rest = &xml[pos + open_pat.len()..];
        if let Some(end) = rest.find(&close_pat) {
            return Some(rest[..end].trim().to_string());
        }
    }
    None
}

fn extract_f32(xml: &str, key: &str) -> Option<f32> {
    extract_xml_attr_or_tag(xml, key)?.parse::<f32>().ok()
}

/// Clean-room parser for Adobe `.lcp` (Lens Correction Profile) XMP/RDF XML documents.
pub fn parse_lcp_xml(xml: &str) -> Option<LensOpticsParams> {
    if !xml.contains("stCamera:") && !xml.contains("RadialDistortParam") {
        return None;
    }
    let mut p = LensOpticsParams {
        lens_name: extract_xml_attr_or_tag(xml, "stCamera:LensPrettyName")
            .or_else(|| extract_xml_attr_or_tag(xml, "stCamera:Lens"))
            .unwrap_or_else(|| "Custom LCP Lens".to_string()),
        focal_length_mm: extract_f32(xml, "stCamera:FocalLength").unwrap_or(50.0),
        aperture_f: extract_f32(xml, "stCamera:ApertureValue").unwrap_or(2.8),
        k1: extract_f32(xml, "stCamera:RadialDistortParam1").unwrap_or(0.0),
        k2: extract_f32(xml, "stCamera:RadialDistortParam2").unwrap_or(0.0),
        k3: extract_f32(xml, "stCamera:RadialDistortParam3").unwrap_or(0.0),
        p1: extract_f32(xml, "stCamera:TangentialDistortParam1").unwrap_or(0.0),
        p2: extract_f32(xml, "stCamera:TangentialDistortParam2").unwrap_or(0.0),
        vig_v1: extract_f32(xml, "stCamera:VignetteModelParam1").unwrap_or(0.0),
        vig_v2: extract_f32(xml, "stCamera:VignetteModelParam2").unwrap_or(0.0),
        vig_v3: extract_f32(xml, "stCamera:VignetteModelParam3").unwrap_or(0.0),
        ..Default::default()
    };
    if let Some(pos) = xml.find("ChromaticRedGreenModel") {
        let sub = &xml[pos..(pos + 600).min(xml.len())];
        if let Some(s) = extract_f32(sub, "stCamera:ScaleFactor") {
            p.ca_red_scale = s;
        }
        if let Some(k) = extract_f32(sub, "stCamera:RadialDistortParam1") {
            p.ca_red_k2 = k;
        }
    }
    if let Some(pos) = xml.find("ChromaticBlueGreenModel") {
        let sub = &xml[pos..(pos + 600).min(xml.len())];
        if let Some(s) = extract_f32(sub, "stCamera:ScaleFactor") {
            p.ca_blue_scale = s;
        }
        if let Some(k) = extract_f32(sub, "stCamera:RadialDistortParam1") {
            p.ca_blue_k2 = k;
        }
    }
    Some(p)
}

/// Clean-room parser for open Lensfun XML `<lens>` blocks (`ptlens`, `poly3`, `poly5`, `tca`, `vignetting`).
pub fn parse_lensfun_xml(xml: &str) -> Option<LensOpticsParams> {
    if !xml.contains("<lens") && !xml.contains("<distortion") {
        return None;
    }
    let lens_name = xml
        .find("<model>")
        .and_then(|s| {
            let start = s + "<model>".len();
            let end = xml[start..].find("</model>")?;
            Some(xml[start..start + end].trim().to_string())
        })
        .unwrap_or_else(|| "Lensfun Profile".into());
    let mut p = LensOpticsParams {
        lens_name,
        ..Default::default()
    };
    if let Some(pos) = xml.find("<distortion") {
        let end = xml[pos..]
            .find('>')
            .map(|e| pos + e + 1)
            .unwrap_or(xml.len());
        let tag = &xml[pos..end];
        if let Some(f) = extract_f32(tag, "focal") {
            p.focal_length_mm = f;
        }
        let model = extract_xml_attr_or_tag(tag, "model").unwrap_or_default();
        if model == "ptlens" {
            let a = extract_f32(tag, "a").unwrap_or(0.0);
            let b = extract_f32(tag, "b").unwrap_or(0.0);
            let c = extract_f32(tag, "c").unwrap_or(0.0);
            // PTLens r_src = r * (a*r^3 + b*r^2 + c*r + (1-a-b-c)) mapped smoothly to Brown-Conrady
            p.k1 = b + c * 0.5;
            p.k2 = a;
        } else {
            p.k1 = extract_f32(tag, "k1").unwrap_or(0.0);
            p.k2 = extract_f32(tag, "k2").unwrap_or(0.0);
        }
    }
    if let Some(pos) = xml.find("<tca") {
        let end = xml[pos..]
            .find('>')
            .map(|e| pos + e + 1)
            .unwrap_or(xml.len());
        let tag = &xml[pos..end];
        p.ca_red_scale = extract_f32(tag, "kr")
            .or_else(|| extract_f32(tag, "vr"))
            .unwrap_or(1.0);
        p.ca_blue_scale = extract_f32(tag, "kb")
            .or_else(|| extract_f32(tag, "vb"))
            .unwrap_or(1.0);
        p.ca_red_k2 = extract_f32(tag, "cr").unwrap_or(0.0);
        p.ca_blue_k2 = extract_f32(tag, "cb").unwrap_or(0.0);
    }
    if let Some(pos) = xml.find("<vignetting") {
        let end = xml[pos..]
            .find('>')
            .map(|e| pos + e + 1)
            .unwrap_or(xml.len());
        let tag = &xml[pos..end];
        p.vig_v1 = extract_f32(tag, "k1").unwrap_or(0.0);
        p.vig_v2 = extract_f32(tag, "k2").unwrap_or(0.0);
        p.vig_v3 = extract_f32(tag, "k3").unwrap_or(0.0);
    }
    Some(p)
}

#[inline(always)]
fn catmull_rom_w(t: f32) -> [f32; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        -0.5 * t + t2 - 0.5 * t3,
        1.0 - 2.5 * t2 + 1.5 * t3,
        0.5 * t + 2.0 * t2 - 1.5 * t3,
        -0.5 * t2 + 0.5 * t3,
    ]
}

fn sample_bicubic_channel(src_f32: &[f32], w: usize, h: usize, sx: f32, sy: f32, ch: usize) -> f32 {
    let fx = sx.floor();
    let fy = sy.floor();
    let ix = fx as isize;
    let iy = fy as isize;
    let wx = catmull_rom_w(sx - fx);
    let wy = catmull_rom_w(sy - fy);
    let mut sum = 0.0f32;
    for dy in -1..=2isize {
        let cy = (iy + dy).clamp(0, h as isize - 1) as usize;
        let row_w = wy[(dy + 1) as usize];
        let row_base = cy * w * 4;
        for dx in -1..=2isize {
            let cx = (ix + dx).clamp(0, w as isize - 1) as usize;
            let v = src_f32[row_base + cx * 4 + ch];
            sum += v * row_w * wx[(dx + 1) as usize];
        }
    }
    sum
}

/// Applies Brown-Conrady geometric distortion, lateral CA (independent R/B radial scales),
/// and radial vignetting correction in parallel across any `U8`, `U16`, or `F32` surface.
pub fn apply_lens_optics(surface: &Surface, params: &LensOpticsParams) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    let orig_depth = surface.depth();
    let orig_enc = surface.color_encoding();
    let f32_surf = if orig_depth == PixelDepth::F32 {
        surface.clone()
    } else {
        surface.converted(PixelDepth::F32, ColorEncoding::LinearRgb)
    };
    let src_floats = f32_surf.f32_slice().unwrap_or(&[]).to_vec();

    let cx = (w as f32 - 1.0) * 0.5;
    let cy = (h as f32 - 1.0) * 0.5;
    let norm_r = cx.hypot(cy).max(1.0);

    let k1 = params.k1 * params.distortion_scale;
    let k2 = params.k2 * params.distortion_scale;
    let k3 = params.k3 * params.distortion_scale;
    let p1 = params.p1 * params.distortion_scale;
    let p2 = params.p2 * params.distortion_scale;

    let v1 = params.vig_v1 * params.vignetting_scale;
    let v2 = params.vig_v2 * params.vignetting_scale;
    let v3 = params.vig_v3 * params.vignetting_scale;

    let mut out_floats = vec![0.0f32; src_floats.len()];
    out_floats
        .par_chunks_mut(w * 4)
        .enumerate()
        .for_each(|(y, row)| {
            let yn = (y as f32 - cy) / norm_r;
            for x in 0..w {
                let xn = (x as f32 - cx) / norm_r;
                let r2 = xn * xn + yn * yn;
                let r4 = r2 * r2;
                let r6 = r4 * r2;

                // Base Brown-Conrady distortion (Green reference channel)
                let radial = 1.0 + k1 * r2 + k2 * r4 + k3 * r6;
                let gx_n = xn * radial + 2.0 * p1 * xn * yn + p2 * (r2 + 2.0 * xn * xn);
                let gy_n = yn * radial + p1 * (r2 + 2.0 * yn * yn) + 2.0 * p2 * xn * yn;

                let g_sx = gx_n * norm_r + cx;
                let g_sy = gy_n * norm_r + cy;

                let (r_sx, r_sy, b_sx, b_sy) = if params.ca_enabled
                    && ((params.ca_red_scale - 1.0).abs() > 1e-6
                        || params.ca_red_k2.abs() > 1e-6
                        || (params.ca_blue_scale - 1.0).abs() > 1e-6
                        || params.ca_blue_k2.abs() > 1e-6)
                {
                    let rs = params.ca_red_scale + params.ca_red_k2 * r2;
                    let bs = params.ca_blue_scale + params.ca_blue_k2 * r2;
                    (
                        gx_n * rs * norm_r + cx,
                        gy_n * rs * norm_r + cy,
                        gx_n * bs * norm_r + cx,
                        gy_n * bs * norm_r + cy,
                    )
                } else {
                    (g_sx, g_sy, g_sx, g_sy)
                };

                // Radial vignetting gain compensation
                let vig_denom = (1.0 + v1 * r2 + v2 * r4 + v3 * r6).clamp(0.2, 4.0);
                let vig_gain = 1.0 / vig_denom;

                let r =
                    (sample_bicubic_channel(&src_floats, w, h, r_sx, r_sy, 0) * vig_gain).max(0.0);
                let g =
                    (sample_bicubic_channel(&src_floats, w, h, g_sx, g_sy, 1) * vig_gain).max(0.0);
                let b =
                    (sample_bicubic_channel(&src_floats, w, h, b_sx, b_sy, 2) * vig_gain).max(0.0);
                let a = sample_bicubic_channel(&src_floats, w, h, g_sx, g_sy, 3).clamp(0.0, 1.0);

                let base = x * 4;
                row[base] = r;
                row[base + 1] = g;
                row[base + 2] = b;
                row[base + 3] = a;
            }
        });

    let out_f32 = Surface::from_rgba32f(w as u32, h as u32, out_floats, ColorEncoding::LinearRgb)
        .unwrap_or_else(|_| surface.clone());

    if orig_depth == PixelDepth::F32 && orig_enc == ColorEncoding::LinearRgb {
        out_f32
    } else {
        out_f32.converted(orig_depth, orig_enc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lcp_and_lensfun_parsers_and_optics_application() {
        let lcp = r#"
        <rdf:Description stCamera:LensPrettyName="Test 24-70mm f/2.8"
          stCamera:FocalLength="24.0" stCamera:ApertureValue="2.8"
          stCamera:RadialDistortParam1="-0.045" stCamera:RadialDistortParam2="0.012"
          stCamera:VignetteModelParam1="-0.25">
          <stCamera:ChromaticRedGreenModel stCamera:ScaleFactor="1.0004" />
          <stCamera:ChromaticBlueGreenModel stCamera:ScaleFactor="0.9996" />
        </rdf:Description>"#;
        let parsed = parse_lcp_xml(lcp).expect("LCP XML should parse");
        assert_eq!(parsed.lens_name, "Test 24-70mm f/2.8");
        assert!((parsed.k1 - (-0.045)).abs() < 1e-5);
        assert!((parsed.ca_red_scale - 1.0004).abs() < 1e-6);
        assert!((parsed.vig_v1 - (-0.25)).abs() < 1e-5);

        let lf = r#"<lens><model>Open 35mm f/1.8</model>
          <distortion model="poly3" focal="35" k1="-0.021" />
          <tca model="linear" focal="35" kr="1.0003" kb="0.9997" />
          <vignetting model="pa" focal="35" k1="-0.30" k2="0.05" k3="0.0" /></lens>"#;
        let plf = parse_lensfun_xml(lf).expect("Lensfun XML should parse");
        assert_eq!(plf.lens_name, "Open 35mm f/1.8");
        assert!((plf.k1 - (-0.021)).abs() < 1e-5);
        assert!((plf.vig_v1 - (-0.30)).abs() < 1e-5);

        // Vignetting gain should brighten corners relative to center
        let s = Surface::filled(32, 32, [120, 120, 120, 255]);
        let out = apply_lens_optics(&s, &plf);
        let center = out.get_pixel(16, 16);
        let corner = out.get_pixel(0, 0);
        assert!(
            corner[0] > center[0],
            "corner {corner:?} should brighten over center {center:?}"
        );
    }
}
