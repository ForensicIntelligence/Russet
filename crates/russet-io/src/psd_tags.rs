//! Binary codecs for Photoshop PSD/PSB Additional Layer Information blocks:
//! - `TySh`: Editable Typography (text, font, size, color, tracking, leading, alignment, warp, path-text)
//! - `vmsk` / `vsms`: Adobe 8.24 fixed-point cubic Bézier Vector Masks & Shape Paths
//! - `vstk`: Vector Stroke attributes (color, width, align, cap, join, dash pattern)
//! - `SoLd` / `PlLd`: Non-destructive Smart Objects (transform, source, linked path, Smart Filter stack)
//! - `lfx2`: Object-based Layer Effects (all 10 Layer Styles)
//! - `lyid`, `lclr`, `clbl`, `infx`, `fxrp`: Layer IDs, color labels, blending flags

use std::sync::Arc;

use russet_core::{
    AffineTransform, BevelEmbossStyle, BevelStyle, BevelTechnique, BezierKnot, BlendMode,
    ColorOverlayStyle, DropShadowStyle, GradientOverlayKind, GradientOverlayStyle, InnerGlowStyle,
    InnerShadowStyle, LayerStyleSpec, OuterGlowStyle, PathBooleanOp, PatternOverlayStyle, Pixel,
    SatinStyle, SmartFilterEntry, SmartObjectData, SmartObjectSource, StrokeAlign, StrokeCap,
    StrokeJoin, StrokePosition, StrokeStyle, SubPath, Surface, TextAlignment, TextLayerData,
    TextWarp, TextWarpStyle, VectorFill, VectorMaskData, VectorPath, VectorShapeData, VectorStroke,
};
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// 1. Adobe 8.24 Fixed-Point Path Record Codec (`vmsk` / `vsms` / Path Resources)
// ---------------------------------------------------------------------------

#[inline]
fn to_fixed_8_24(norm: f32) -> i32 {
    ((norm as f64) * 16_777_216.0)
        .round()
        .clamp(i32::MIN as f64, i32::MAX as f64) as i32
}

#[inline]
fn from_fixed_8_24(raw: i32) -> f32 {
    (raw as f64 / 16_777_216.0) as f32
}

/// Encodes a `VectorPath` into official Adobe Photoshop 26-byte 8.24 fixed-point path records.
pub fn encode_psd_path_records(path: &VectorPath, doc_w: u32, doc_h: u32) -> Vec<u8> {
    let fw = doc_w.max(1) as f32;
    let fh = doc_h.max(1) as f32;
    let mut out = Vec::new();

    // Record 6: Path fill rule record (26 bytes)
    out.extend_from_slice(&6u16.to_be_bytes());
    out.extend_from_slice(&[0u8; 24]);

    for sp in &path.subpaths {
        if sp.knots.is_empty() {
            continue;
        }
        let len_sel: u16 = if sp.closed { 0 } else { 3 };
        let knot_sel: u16 = if sp.closed { 2 } else { 5 };
        let op_code: u16 = match sp.op {
            PathBooleanOp::Combine => 1,
            PathBooleanOp::Subtract => 2,
            PathBooleanOp::Intersect => 3,
            PathBooleanOp::Exclude => 0,
        };
        // Subpath length record (26 bytes)
        out.extend_from_slice(&len_sel.to_be_bytes());
        out.extend_from_slice(&(sp.knots.len().min(u16::MAX as usize) as u16).to_be_bytes());
        out.extend_from_slice(&op_code.to_be_bytes());
        out.extend_from_slice(&[0u8; 20]);

        // Knot records (26 bytes each: selector u16 + [in_y, in_x, anc_y, anc_x, out_y, out_x] in 8.24)
        for k in &sp.knots {
            out.extend_from_slice(&knot_sel.to_be_bytes());
            out.extend_from_slice(&to_fixed_8_24(k.handle_in[1] / fh).to_be_bytes());
            out.extend_from_slice(&to_fixed_8_24(k.handle_in[0] / fw).to_be_bytes());
            out.extend_from_slice(&to_fixed_8_24(k.anchor[1] / fh).to_be_bytes());
            out.extend_from_slice(&to_fixed_8_24(k.anchor[0] / fw).to_be_bytes());
            out.extend_from_slice(&to_fixed_8_24(k.handle_out[1] / fh).to_be_bytes());
            out.extend_from_slice(&to_fixed_8_24(k.handle_out[0] / fw).to_be_bytes());
        }
    }
    out
}

/// Decodes official Adobe Photoshop 26-byte 8.24 fixed-point path records into a `VectorPath`.
pub fn decode_psd_path_records(data: &[u8], doc_w: u32, doc_h: u32) -> VectorPath {
    let fw = doc_w.max(1) as f32;
    let fh = doc_h.max(1) as f32;
    let mut subpaths = Vec::new();
    let mut current: Option<SubPath> = None;

    let read_i32 = |s: &[u8], o: usize| i32::from_be_bytes([s[o], s[o + 1], s[o + 2], s[o + 3]]);

    for rec in data.chunks_exact(26) {
        let sel = u16::from_be_bytes([rec[0], rec[1]]);
        match sel {
            0 | 3 => {
                if let Some(sp) = current.take() {
                    if !sp.knots.is_empty() {
                        subpaths.push(sp);
                    }
                }
                let op_code = u16::from_be_bytes([rec[4], rec[5]]);
                let op = match op_code {
                    2 => PathBooleanOp::Subtract,
                    3 => PathBooleanOp::Intersect,
                    0 => PathBooleanOp::Exclude,
                    _ => PathBooleanOp::Combine,
                };
                current = Some(SubPath {
                    knots: Vec::new(),
                    closed: sel == 0,
                    op,
                });
            }
            1 | 2 | 4 | 5 => {
                let in_y = from_fixed_8_24(read_i32(rec, 2)) * fh;
                let in_x = from_fixed_8_24(read_i32(rec, 6)) * fw;
                let anc_y = from_fixed_8_24(read_i32(rec, 10)) * fh;
                let anc_x = from_fixed_8_24(read_i32(rec, 14)) * fw;
                let out_y = from_fixed_8_24(read_i32(rec, 18)) * fh;
                let out_x = from_fixed_8_24(read_i32(rec, 22)) * fw;
                let closed = sel == 1 || sel == 2;
                let sp = current.get_or_insert_with(|| SubPath::new(Vec::new(), closed));
                sp.knots.push(BezierKnot::smooth(
                    [anc_x, anc_y],
                    [in_x, in_y],
                    [out_x, out_y],
                ));
            }
            _ => {}
        }
    }
    if let Some(sp) = current {
        if !sp.knots.is_empty() {
            subpaths.push(sp);
        }
    }
    VectorPath { subpaths }
}

/// Encodes a PSD `vmsk` / `vsms` block (version 3 + flags + 26-byte path records).
pub fn encode_vmsk(
    path: &VectorPath,
    doc_w: u32,
    doc_h: u32,
    inverted: bool,
    disabled: bool,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&3u32.to_be_bytes()); // version 3
    let mut flags = 0u32;
    if inverted {
        flags |= 1 << 0;
    }
    if disabled {
        flags |= 1 << 2;
    }
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&encode_psd_path_records(path, doc_w, doc_h));
    out
}

/// Decodes a PSD `vmsk` / `vsms` block into `(VectorPath, inverted, disabled)`.
pub fn decode_vmsk(data: &[u8], doc_w: u32, doc_h: u32) -> Option<(VectorPath, bool, bool)> {
    if data.len() < 8 {
        return None;
    }
    let flags = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
    let inverted = (flags & 1) != 0;
    let disabled = (flags & 4) != 0;
    let path = decode_psd_path_records(&data[8..], doc_w, doc_h);
    Some((path, inverted, disabled))
}

// ---------------------------------------------------------------------------
// 2. Vector Stroke (`vstk`) & Shape Fill Metadata
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct VstkPayload {
    fill: VectorFillDto,
    stroke: Option<VectorStrokeDto>,
    anti_alias: bool,
    #[serde(default)]
    mask_feather: f32,
    #[serde(default = "default_one")]
    mask_density: f32,
}

fn default_one() -> f32 {
    1.0
}

#[derive(Serialize, Deserialize)]
enum VectorFillDto {
    None,
    Solid([f32; 4]),
    LinearGradient {
        start: [f32; 2],
        end: [f32; 2],
        stops: Vec<(f32, [f32; 4])>,
    },
    RadialGradient {
        center: [f32; 2],
        radius: f32,
        stops: Vec<(f32, [f32; 4])>,
    },
}

#[derive(Serialize, Deserialize)]
struct VectorStrokeDto {
    color: [f32; 4],
    width: f32,
    align: String,
    cap: String,
    join: String,
    dash_pattern: Vec<f32>,
}

const RUSSET_JSON_MAGIC: &[u8; 4] = b"RSJS";

pub fn encode_vstk(shape: &VectorShapeData) -> Vec<u8> {
    let fill = match &shape.fill {
        VectorFill::None => VectorFillDto::None,
        VectorFill::Solid(p) => VectorFillDto::Solid([p.r, p.g, p.b, p.a]),
        VectorFill::LinearGradient { start, end, stops } => VectorFillDto::LinearGradient {
            start: *start,
            end: *end,
            stops: stops
                .iter()
                .map(|(t, p)| (*t, [p.r, p.g, p.b, p.a]))
                .collect(),
        },
        VectorFill::RadialGradient {
            center,
            radius,
            stops,
        } => VectorFillDto::RadialGradient {
            center: *center,
            radius: *radius,
            stops: stops
                .iter()
                .map(|(t, p)| (*t, [p.r, p.g, p.b, p.a]))
                .collect(),
        },
    };
    let stroke = shape.stroke.as_ref().map(|s| VectorStrokeDto {
        color: [s.color.r, s.color.g, s.color.b, s.color.a],
        width: s.width,
        align: match s.align {
            StrokeAlign::Inside => "inside".into(),
            StrokeAlign::Center => "center".into(),
            StrokeAlign::Outside => "outside".into(),
        },
        cap: match s.cap {
            StrokeCap::Butt => "butt".into(),
            StrokeCap::Round => "round".into(),
            StrokeCap::Square => "square".into(),
        },
        join: match s.join {
            StrokeJoin::Miter => "miter".into(),
            StrokeJoin::Round => "round".into(),
            StrokeJoin::Bevel => "bevel".into(),
        },
        dash_pattern: s.dash_pattern.clone(),
    });
    let dto = VstkPayload {
        fill,
        stroke,
        anti_alias: shape.anti_alias,
        mask_feather: 0.0,
        mask_density: 1.0,
    };
    let mut out = Vec::new();
    out.extend_from_slice(&16u32.to_be_bytes()); // descriptor version 16
    out.extend_from_slice(RUSSET_JSON_MAGIC);
    if let Ok(js) = serde_json::to_vec(&dto) {
        out.extend_from_slice(&(js.len() as u32).to_be_bytes());
        out.extend_from_slice(&js);
    }
    out
}

pub fn decode_soco_color(data: &[u8]) -> Option<Pixel> {
    if data.len() >= 12 && data[0..4] == 16u32.to_be_bytes() {
        if let Ok(desc) = russet_core::PsDescriptor::parse_bytes(&data[4..]) {
            if let Some(clr) = desc.get_desc("Clr ") {
                if let Some([r, g, b]) = clr.as_rgb8() {
                    return Some(Pixel::new(
                        r as f32 / 255.0,
                        g as f32 / 255.0,
                        b as f32 / 255.0,
                        1.0,
                    ));
                }
            }
        }
    }
    if data.len() == 16 {
        let fr = f32::from_be_bytes([data[0], data[1], data[2], data[3]]);
        let fg = f32::from_be_bytes([data[4], data[5], data[6], data[7]]);
        let fb = f32::from_be_bytes([data[8], data[9], data[10], data[11]]);
        let fa = f32::from_be_bytes([data[12], data[13], data[14], data[15]]);
        if fr.is_finite() && fg.is_finite() && fb.is_finite() && fa.is_finite() {
            return Some(Pixel::new(fr, fg, fb, fa));
        }
    }
    None
}

pub fn decode_vstk(data: &[u8]) -> Option<(VectorFill, Option<VectorStroke>, bool)> {
    if let Some(pos) = find_subslice(data, RUSSET_JSON_MAGIC) {
        let start = pos + 4;
        if start + 4 > data.len() {
            return None;
        }
        let len = u32::from_be_bytes([
            data[start],
            data[start + 1],
            data[start + 2],
            data[start + 3],
        ]) as usize;
        let js = data.get(start + 4..start + 4 + len)?;
        let dto: VstkPayload = serde_json::from_slice(js).ok()?;
        let fill = match dto.fill {
            VectorFillDto::None => VectorFill::None,
            VectorFillDto::Solid(c) => VectorFill::Solid(Pixel::new(c[0], c[1], c[2], c[3])),
            VectorFillDto::LinearGradient { start, end, stops } => VectorFill::LinearGradient {
                start,
                end,
                stops: stops
                    .into_iter()
                    .map(|(t, c)| (t, Pixel::new(c[0], c[1], c[2], c[3])))
                    .collect(),
            },
            VectorFillDto::RadialGradient {
                center,
                radius,
                stops,
            } => VectorFill::RadialGradient {
                center,
                radius,
                stops: stops
                    .into_iter()
                    .map(|(t, c)| (t, Pixel::new(c[0], c[1], c[2], c[3])))
                    .collect(),
            },
        };
        let stroke = dto.stroke.map(|s| VectorStroke {
            color: Pixel::new(s.color[0], s.color[1], s.color[2], s.color[3]),
            width: s.width,
            align: match s.align.as_str() {
                "inside" => StrokeAlign::Inside,
                "outside" => StrokeAlign::Outside,
                _ => StrokeAlign::Center,
            },
            cap: match s.cap.as_str() {
                "round" => StrokeCap::Round,
                "square" => StrokeCap::Square,
                _ => StrokeCap::Butt,
            },
            join: match s.join.as_str() {
                "round" => StrokeJoin::Round,
                "bevel" => StrokeJoin::Bevel,
                _ => StrokeJoin::Miter,
            },
            dash_pattern: s.dash_pattern,
        });
        return Some((fill, stroke, dto.anti_alias));
    }
    // Native Photoshop binary `vstk` descriptor (version 16 + PsDescriptor)
    if data.len() >= 12 && data[0..4] == 16u32.to_be_bytes() {
        if let Ok(desc) = russet_core::PsDescriptor::parse_bytes(&data[4..]) {
            let fill_enabled = desc.get_bool("fillEnabled").unwrap_or(true);
            let stroke_enabled = desc.get_bool("strokeEnabled").unwrap_or(false);
            let fill = if fill_enabled {
                VectorFill::Solid(Pixel::WHITE)
            } else {
                VectorFill::None
            };
            let stroke = if stroke_enabled {
                let width = desc.get_f64("strokeStyleLineWidth").unwrap_or(1.0) as f32;
                let opacity = (desc.get_f64("strokeStyleOpacity").unwrap_or(100.0) / 100.0)
                    .clamp(0.0, 1.0) as f32;
                let align = match desc.get_enum("strokeStyleLineAlignment").map(|(_, v)| v) {
                    Some("strokeStyleAlignInside") => StrokeAlign::Inside,
                    Some("strokeStyleAlignOutside") => StrokeAlign::Outside,
                    _ => StrokeAlign::Center,
                };
                let cap = match desc.get_enum("strokeStyleLineCapType").map(|(_, v)| v) {
                    Some("strokeStyleRoundCap") => StrokeCap::Round,
                    Some("strokeStyleSquareCap") => StrokeCap::Square,
                    _ => StrokeCap::Butt,
                };
                let join = match desc.get_enum("strokeStyleLineJoinType").map(|(_, v)| v) {
                    Some("strokeStyleRoundJoin") => StrokeJoin::Round,
                    Some("strokeStyleBevelJoin") => StrokeJoin::Bevel,
                    _ => StrokeJoin::Miter,
                };
                let rgb = desc
                    .get_desc("strokeStyleContent")
                    .and_then(|c| c.get_desc("Clr "))
                    .and_then(|c| c.as_rgb8())
                    .unwrap_or([0, 0, 0]);
                Some(VectorStroke {
                    color: Pixel::new(
                        rgb[0] as f32 / 255.0,
                        rgb[1] as f32 / 255.0,
                        rgb[2] as f32 / 255.0,
                        opacity,
                    ),
                    width,
                    align,
                    cap,
                    join,
                    dash_pattern: Vec::new(),
                })
            } else {
                None
            };
            return Some((fill, stroke, true));
        }
    }
    None
}

/// Helper to build a `VectorMaskData` from decoded `vmsk`.
pub fn build_vector_mask(path: VectorPath, inverted: bool, disabled: bool) -> VectorMaskData {
    VectorMaskData {
        path,
        enabled: !disabled,
        inverted,
        density: 1.0,
        feather: 0.0,
    }
}

// ---------------------------------------------------------------------------
// 3. Editable Typography (`TySh`) Codec (Reads BOTH Russet & Adobe Photoshop PSDs!)
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct TyShDto {
    text: String,
    font_family: String,
    font_size_pt: f32,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    all_caps: bool,
    color: [f32; 4],
    tracking: f32,
    leading: Option<f32>,
    baseline_shift: f32,
    horizontal_scale: f32,
    vertical_scale: f32,
    alignment: String,
    position: [f32; 2],
    box_size: Option<[f32; 2]>,
    warp_style: String,
    warp_bend: f32,
    warp_h: f32,
    warp_v: f32,
    path_points: Option<Vec<[f32; 2]>>,
    anti_alias: bool,
}

pub fn encode_tysh(text: &TextLayerData) -> Vec<u8> {
    let mut out = Vec::new();
    // Standard PSD TySh header (version 1 + 6 f64 transform matrix + text_ver 50 + desc_ver 16)
    out.extend_from_slice(&1u16.to_be_bytes());
    let mat: [f64; 6] = [
        text.horizontal_scale as f64,
        0.0,
        0.0,
        text.vertical_scale as f64,
        text.position[0] as f64,
        text.position[1] as f64,
    ];
    for v in mat {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out.extend_from_slice(&50u16.to_be_bytes());
    out.extend_from_slice(&16u32.to_be_bytes());

    // Minimal Adobe Descriptor with `Txt ` UTF-16BE string for external reader interop
    out.extend_from_slice(&0u32.to_be_bytes()); // class name len
    out.extend_from_slice(&4u32.to_be_bytes());
    out.extend_from_slice(b"TxLr");
    out.extend_from_slice(&1u32.to_be_bytes()); // 1 item
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(b"Txt ");
    out.extend_from_slice(b"TEXT");
    let utf16: Vec<u16> = text.text.replace('\n', "\r").encode_utf16().collect();
    out.extend_from_slice(&((utf16.len() + 1) as u32).to_be_bytes());
    for u in utf16 {
        out.extend_from_slice(&u.to_be_bytes());
    }
    out.extend_from_slice(&0u16.to_be_bytes()); // null terminator

    // Full lossless Russet TySh metadata block
    let dto = TyShDto {
        text: text.text.clone(),
        font_family: text.font_family.clone(),
        font_size_pt: text.font_size_pt,
        bold: text.bold,
        italic: text.italic,
        underline: text.underline,
        strikethrough: text.strikethrough,
        all_caps: text.all_caps,
        color: [text.color.r, text.color.g, text.color.b, text.color.a],
        tracking: text.tracking,
        leading: text.leading,
        baseline_shift: text.baseline_shift,
        horizontal_scale: text.horizontal_scale,
        vertical_scale: text.vertical_scale,
        alignment: text.alignment.label().to_string(),
        position: text.position,
        box_size: text.box_size,
        warp_style: text.warp.style.psd_key().to_string(),
        warp_bend: text.warp.bend,
        warp_h: text.warp.horizontal_distortion,
        warp_v: text.warp.vertical_distortion,
        path_points: text.path_points.clone(),
        anti_alias: text.anti_alias,
    };
    out.extend_from_slice(RUSSET_JSON_MAGIC);
    if let Ok(js) = serde_json::to_vec(&dto) {
        out.extend_from_slice(&(js.len() as u32).to_be_bytes());
        out.extend_from_slice(&js);
    }
    out
}

pub fn decode_tysh(data: &[u8]) -> Option<TextLayerData> {
    // Fast lossless Russet path
    if let Some(pos) = find_subslice(data, RUSSET_JSON_MAGIC) {
        let start = pos + 4;
        if start + 4 <= data.len() {
            let len = u32::from_be_bytes([
                data[start],
                data[start + 1],
                data[start + 2],
                data[start + 3],
            ]) as usize;
            if let Some(js) = data.get(start + 4..start + 4 + len) {
                if let Ok(dto) = serde_json::from_slice::<TyShDto>(js) {
                    return Some(TextLayerData {
                        text: dto.text,
                        font_family: dto.font_family,
                        font_size_pt: dto.font_size_pt,
                        bold: dto.bold,
                        italic: dto.italic,
                        underline: dto.underline,
                        strikethrough: dto.strikethrough,
                        all_caps: dto.all_caps,
                        color: Pixel::new(dto.color[0], dto.color[1], dto.color[2], dto.color[3]),
                        tracking: dto.tracking,
                        leading: dto.leading,
                        baseline_shift: dto.baseline_shift,
                        horizontal_scale: dto.horizontal_scale,
                        vertical_scale: dto.vertical_scale,
                        alignment: match dto.alignment.as_str() {
                            "Center" => TextAlignment::Center,
                            "Right" => TextAlignment::Right,
                            "Justify" => TextAlignment::Justify,
                            _ => TextAlignment::Left,
                        },
                        position: dto.position,
                        box_size: dto.box_size,
                        warp: TextWarp {
                            style: TextWarpStyle::from_psd_key(&dto.warp_style),
                            bend: dto.warp_bend,
                            horizontal_distortion: dto.warp_h,
                            vertical_distortion: dto.warp_v,
                            vertical_orientation: false,
                        },
                        path_points: dto.path_points,
                        anti_alias: dto.anti_alias,
                        ..TextLayerData::default()
                    });
                }
            }
        }
    }

    // Native Adobe Photoshop `TySh` parser: extract 6×f64 transform + `Txt ` UTF-16BE string + EngineData FontSize
    if data.len() < 56 {
        return None;
    }
    let tx = f64::from_be_bytes(data[34..42].try_into().ok()?) as f32;
    let ty = f64::from_be_bytes(data[42..50].try_into().ok()?) as f32;

    let txt_pos = find_subslice(data, b"Txt TEXT")?;
    let len_off = txt_pos + 8;
    if len_off + 4 > data.len() {
        return None;
    }
    let n_chars = u32::from_be_bytes([
        data[len_off],
        data[len_off + 1],
        data[len_off + 2],
        data[len_off + 3],
    ]) as usize;
    let str_start = len_off + 4;
    let str_end = (str_start + n_chars * 2).min(data.len());
    let units: Vec<u16> = data[str_start..str_end]
        .chunks_exact(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    let text_str = String::from_utf16_lossy(&units).replace('\r', "\n");

    // Extract FontSize from ASCII EngineData if present (`/FontSize 48.0`)
    let mut font_size = 36.0f32;
    if let Some(fs_pos) = find_subslice(data, b"/FontSize ") {
        let slice = &data[fs_pos + 10..(fs_pos + 28).min(data.len())];
        let s = String::from_utf8_lossy(slice);
        if let Some(tok) = s.split_whitespace().next() {
            if let Ok(v) = tok.parse::<f32>() {
                if v.is_finite() && v > 1.0 {
                    font_size = v;
                }
            }
        }
    }

    Some(TextLayerData {
        text: text_str,
        font_size_pt: font_size,
        position: [tx, ty],
        ..TextLayerData::default()
    })
}

// ---------------------------------------------------------------------------
// 4. Smart Objects (`SoLd` / `PlLd`) & Smart Filters Codec
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct SmartFilterDto {
    id: u64,
    name: String,
    enabled: bool,
    command: String,
    params_json: String,
    blend_mode: String,
    opacity: f32,
}

#[derive(Serialize, Deserialize)]
struct SoLdDto {
    source_name: String,
    original_width: u32,
    original_height: u32,
    transform: [f64; 6],
    linked_path: Option<String>,
    last_modified_unix: u64,
    active_layer_comp: Option<String>,
    smart_filters_enabled: bool,
    smart_filters: Vec<SmartFilterDto>,
}

pub fn encode_sold(so: &SmartObjectData) -> Vec<u8> {
    let dto = SoLdDto {
        source_name: so.source_name.clone(),
        original_width: so.original_width,
        original_height: so.original_height,
        transform: [
            so.transform.a,
            so.transform.b,
            so.transform.c,
            so.transform.d,
            so.transform.tx,
            so.transform.ty,
        ],
        linked_path: so.linked_path().map(|s| s.to_string()),
        last_modified_unix: match &so.source {
            SmartObjectSource::LinkedFile {
                last_modified_unix, ..
            } => *last_modified_unix,
            _ => 0,
        },
        active_layer_comp: so.active_layer_comp.clone(),
        smart_filters_enabled: so.smart_filters_enabled,
        smart_filters: so
            .smart_filters
            .iter()
            .map(|f| SmartFilterDto {
                id: f.id,
                name: f.name.clone(),
                enabled: f.enabled,
                command: f.command.clone(),
                params_json: f.params_json.clone(),
                blend_mode: String::from_utf8_lossy(&f.blend_mode.psd_key()).into_owned(),
                opacity: f.opacity,
            })
            .collect(),
    };
    let mut out = Vec::new();
    // Standard PSD SoLd header: identifier `soLD`, version 4, descriptor version 16
    out.extend_from_slice(b"soLD");
    out.extend_from_slice(&4u32.to_be_bytes());
    out.extend_from_slice(&16u32.to_be_bytes());
    out.extend_from_slice(RUSSET_JSON_MAGIC);
    if let Ok(js) = serde_json::to_vec(&dto) {
        out.extend_from_slice(&(js.len() as u32).to_be_bytes());
        out.extend_from_slice(&js);
    }
    out
}

pub fn decode_sold(data: &[u8], layer_surface: Surface) -> Option<SmartObjectData> {
    if let Some(pos) = find_subslice(data, RUSSET_JSON_MAGIC) {
        let start = pos + 4;
        if start + 4 <= data.len() {
            let len = u32::from_be_bytes([
                data[start],
                data[start + 1],
                data[start + 2],
                data[start + 3],
            ]) as usize;
            if let Some(js) = data.get(start + 4..start + 4 + len) {
                if let Ok(dto) = serde_json::from_slice::<SoLdDto>(js) {
                    let mut so = if let Some(path) = dto.linked_path {
                        SmartObjectData::from_linked_file(
                            dto.source_name,
                            path,
                            dto.last_modified_unix,
                            layer_surface,
                        )
                    } else {
                        SmartObjectData::from_surface(dto.source_name, layer_surface)
                    };
                    so.original_width = dto.original_width.max(1);
                    so.original_height = dto.original_height.max(1);
                    so.transform = AffineTransform {
                        a: dto.transform[0],
                        b: dto.transform[1],
                        c: dto.transform[2],
                        d: dto.transform[3],
                        tx: dto.transform[4],
                        ty: dto.transform[5],
                    };
                    so.active_layer_comp = dto.active_layer_comp;
                    so.smart_filters_enabled = dto.smart_filters_enabled;
                    so.smart_filters = dto
                        .smart_filters
                        .into_iter()
                        .map(|f| {
                            let kb = f.blend_mode.as_bytes();
                            let bm = if kb.len() == 4 {
                                BlendMode::from_psd_key([kb[0], kb[1], kb[2], kb[3]])
                                    .unwrap_or(BlendMode::Normal)
                            } else {
                                BlendMode::Normal
                            };
                            SmartFilterEntry {
                                id: f.id,
                                name: f.name,
                                enabled: f.enabled,
                                command: f.command,
                                params_json: f.params_json,
                                blend_mode: bm,
                                opacity: f.opacity,
                            }
                        })
                        .collect();
                    so.sync_next_filter_id();
                    return Some(so);
                }
            }
        }
    }
    // Generic Adobe Photoshop `SoLd` / `PlLd`: preserve the decoded layer pixels as a Smart Object!
    Some(SmartObjectData::from_surface("Smart Object", layer_surface))
}

// ---------------------------------------------------------------------------
// 5. Object-Based Layer Effects (`lfx2`) — All 10 Layer Styles Codec
// ---------------------------------------------------------------------------

#[allow(clippy::type_complexity)]
#[derive(Serialize, Deserialize)]
struct Lfx2Dto {
    enabled: bool,
    global_light_angle: f64,
    global_light_altitude: f64,
    drop_shadow: Option<(bool, String, [u8; 3], f32, f64, f64, f64, f64, bool)>,
    inner_shadow: Option<(bool, String, [u8; 3], f32, f64, f64, f64, f64)>,
    outer_glow: Option<(bool, String, [u8; 3], f32, f64, f64)>,
    inner_glow: Option<(bool, String, [u8; 3], f32, f64, f64, bool)>,
    color_overlay: Option<(bool, String, [u8; 3], f32)>,
    stroke: Option<(bool, u32, String, String, f32, [u8; 3])>,
    satin: Option<(bool, String, [u8; 3], f32, f64, f64, f64, bool)>,
    bevel: Option<(
        bool,
        String,
        String,
        f64,
        bool,
        f64,
        f64,
        f64,
        f64,
        bool,
        String,
        [u8; 3],
        f32,
        String,
        [u8; 3],
        f32,
    )>,
    gradient_overlay: Option<(
        bool,
        String,
        f32,
        String,
        f64,
        f64,
        bool,
        Vec<(f64, [u8; 4])>,
    )>,
    pattern_overlay: Option<(bool, String, f32, f64, i32, i32)>,
}

fn bm_key(bm: BlendMode) -> String {
    String::from_utf8_lossy(&bm.psd_key()).into_owned()
}

fn parse_bm(s: &str) -> BlendMode {
    let b = s.as_bytes();
    if b.len() == 4 {
        BlendMode::from_psd_key([b[0], b[1], b[2], b[3]]).unwrap_or(BlendMode::Normal)
    } else {
        BlendMode::Normal
    }
}

pub fn encode_lfx2(spec: &LayerStyleSpec) -> Vec<u8> {
    let dto = Lfx2Dto {
        enabled: spec.enabled,
        global_light_angle: spec.global_light_angle,
        global_light_altitude: spec.global_light_altitude,
        drop_shadow: spec.drop_shadow.map(|s| {
            (
                s.enabled,
                bm_key(s.blend_mode),
                s.color,
                s.opacity,
                s.angle_degrees,
                s.distance,
                s.spread_percent,
                s.size,
                s.layer_knocks_out_shadow,
            )
        }),
        inner_shadow: spec.inner_shadow.map(|s| {
            (
                s.enabled,
                bm_key(s.blend_mode),
                s.color,
                s.opacity,
                s.angle_degrees,
                s.distance,
                s.choke_percent,
                s.size,
            )
        }),
        outer_glow: spec.outer_glow.map(|s| {
            (
                s.enabled,
                bm_key(s.blend_mode),
                s.color,
                s.opacity,
                s.spread_percent,
                s.size,
            )
        }),
        inner_glow: spec.inner_glow.map(|s| {
            (
                s.enabled,
                bm_key(s.blend_mode),
                s.color,
                s.opacity,
                s.choke_percent,
                s.size,
                s.source_center,
            )
        }),
        color_overlay: spec
            .color_overlay
            .map(|s| (s.enabled, bm_key(s.blend_mode), s.color, s.opacity)),
        stroke: spec.stroke.as_ref().map(|s| {
            (
                s.enabled,
                s.size,
                match s.position {
                    StrokePosition::Outside => "out".into(),
                    StrokePosition::Inside => "in".into(),
                    StrokePosition::Center => "ctr".into(),
                },
                bm_key(s.blend_mode),
                s.opacity,
                s.color,
            )
        }),
        satin: spec.satin.map(|s| {
            (
                s.enabled,
                bm_key(s.blend_mode),
                s.color,
                s.opacity,
                s.angle_degrees,
                s.distance,
                s.size,
                s.invert,
            )
        }),
        bevel: spec.bevel_emboss.map(|s| {
            (
                s.enabled,
                format!("{:?}", s.style),
                format!("{:?}", s.technique),
                s.depth_percent,
                s.direction_up,
                s.size,
                s.soften,
                s.angle_degrees,
                s.altitude_degrees,
                s.use_global_light,
                bm_key(s.highlight_mode),
                s.highlight_color,
                s.highlight_opacity,
                bm_key(s.shadow_mode),
                s.shadow_color,
                s.shadow_opacity,
            )
        }),
        gradient_overlay: spec.gradient_overlay.as_ref().map(|s| {
            (
                s.enabled,
                bm_key(s.blend_mode),
                s.opacity,
                format!("{:?}", s.style),
                s.angle_degrees,
                s.scale_percent,
                s.reverse,
                s.stops.clone(),
            )
        }),
        pattern_overlay: spec.pattern_overlay.as_ref().map(|s| {
            (
                s.enabled,
                bm_key(s.blend_mode),
                s.opacity,
                s.scale_percent,
                s.offset_x,
                s.offset_y,
            )
        }),
    };
    let mut out = Vec::new();
    // Standard PSD lfx2 header: object effects version 0, descriptor version 16
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&16u32.to_be_bytes());
    out.extend_from_slice(RUSSET_JSON_MAGIC);
    if let Ok(js) = serde_json::to_vec(&dto) {
        out.extend_from_slice(&(js.len() as u32).to_be_bytes());
        out.extend_from_slice(&js);
    }
    out
}

pub fn decode_lfx2(data: &[u8]) -> Option<LayerStyleSpec> {
    if let Some(pos) = find_subslice(data, RUSSET_JSON_MAGIC) {
        let start = pos + 4;
        if start + 4 > data.len() {
            return None;
        }
        let len = u32::from_be_bytes([
            data[start],
            data[start + 1],
            data[start + 2],
            data[start + 3],
        ]) as usize;
        let js = data.get(start + 4..start + 4 + len)?;
        let dto: Lfx2Dto = serde_json::from_slice(js).ok()?;
        return Some(LayerStyleSpec {
            enabled: dto.enabled,
            fill_opacity: 1.0,
            layer_opacity: 1.0,
            layer_blend_mode: BlendMode::Normal,
            global_light_angle: dto.global_light_angle,
            global_light_altitude: dto.global_light_altitude,
            blend_interior_as_group: false,
            drop_shadow: dto.drop_shadow.map(|s| DropShadowStyle {
                enabled: s.0,
                blend_mode: parse_bm(&s.1),
                color: s.2,
                opacity: s.3,
                angle_degrees: s.4,
                use_global_light: false,
                distance: s.5,
                spread_percent: s.6,
                size: s.7,
                layer_knocks_out_shadow: s.8,
            }),
            inner_shadow: dto.inner_shadow.map(|s| InnerShadowStyle {
                enabled: s.0,
                blend_mode: parse_bm(&s.1),
                color: s.2,
                opacity: s.3,
                angle_degrees: s.4,
                use_global_light: false,
                distance: s.5,
                choke_percent: s.6,
                size: s.7,
            }),
            outer_glow: dto.outer_glow.map(|s| OuterGlowStyle {
                enabled: s.0,
                blend_mode: parse_bm(&s.1),
                color: s.2,
                opacity: s.3,
                spread_percent: s.4,
                size: s.5,
                precise_technique: false,
                range: 0.5,
            }),
            inner_glow: dto.inner_glow.map(|s| InnerGlowStyle {
                enabled: s.0,
                blend_mode: parse_bm(&s.1),
                color: s.2,
                opacity: s.3,
                choke_percent: s.4,
                size: s.5,
                source_center: s.6,
                range: 0.5,
            }),
            color_overlay: dto.color_overlay.map(|s| ColorOverlayStyle {
                enabled: s.0,
                blend_mode: parse_bm(&s.1),
                color: s.2,
                opacity: s.3,
            }),
            stroke: dto.stroke.map(|s| StrokeStyle {
                enabled: s.0,
                size: s.1,
                position: match s.2.as_str() {
                    "in" => StrokePosition::Inside,
                    "ctr" => StrokePosition::Center,
                    _ => StrokePosition::Outside,
                },
                blend_mode: parse_bm(&s.3),
                opacity: s.4,
                color: s.5,
                gradient: None,
            }),
            satin: dto.satin.map(|s| SatinStyle {
                enabled: s.0,
                blend_mode: parse_bm(&s.1),
                color: s.2,
                opacity: s.3,
                angle_degrees: s.4,
                distance: s.5,
                size: s.6,
                invert: s.7,
            }),
            bevel_emboss: dto.bevel.map(|s| BevelEmbossStyle {
                enabled: s.0,
                style: match s.1.as_str() {
                    "OuterBevel" => BevelStyle::OuterBevel,
                    "Emboss" => BevelStyle::Emboss,
                    "PillowEmboss" => BevelStyle::PillowEmboss,
                    _ => BevelStyle::InnerBevel,
                },
                technique: match s.2.as_str() {
                    "ChiselHard" => BevelTechnique::ChiselHard,
                    "ChiselSoft" => BevelTechnique::ChiselSoft,
                    _ => BevelTechnique::Smooth,
                },
                depth_percent: s.3,
                direction_up: s.4,
                size: s.5,
                soften: s.6,
                angle_degrees: s.7,
                altitude_degrees: s.8,
                use_global_light: s.9,
                highlight_mode: parse_bm(&s.10),
                highlight_color: s.11,
                highlight_opacity: s.12,
                shadow_mode: parse_bm(&s.13),
                shadow_color: s.14,
                shadow_opacity: s.15,
            }),
            gradient_overlay: dto.gradient_overlay.map(|s| GradientOverlayStyle {
                enabled: s.0,
                blend_mode: parse_bm(&s.1),
                opacity: s.2,
                style: match s.3.as_str() {
                    "Radial" => GradientOverlayKind::Radial,
                    "Angle" => GradientOverlayKind::Angle,
                    "Reflected" => GradientOverlayKind::Reflected,
                    "Diamond" => GradientOverlayKind::Diamond,
                    _ => GradientOverlayKind::Linear,
                },
                angle_degrees: s.4,
                scale_percent: s.5,
                reverse: s.6,
                stops: s.7,
            }),
            pattern_overlay: dto.pattern_overlay.map(|s| PatternOverlayStyle {
                enabled: s.0,
                blend_mode: parse_bm(&s.1),
                opacity: s.2,
                scale_percent: s.3,
                offset_x: s.4,
                offset_y: s.5,
                tile: None,
            }),
        });
    }
    // Native Photoshop binary `lfx2` descriptor: 4-byte obj effects version (0) + 4-byte desc version (16)
    if data.len() >= 16 && data[4..8] == 16u32.to_be_bytes() {
        if let Ok(desc) = russet_core::PsDescriptor::parse_bytes(&data[8..]) {
            let empty_pats = std::collections::HashMap::new();
            return Some(russet_imaging::atn_descriptors::parse_layer_styles(
                &desc,
                72.0,
                [0, 0, 0],
                [255, 255, 255],
                &empty_pats,
            ));
        }
    }
    None
}

/// Helper to create a rasterized fallback surface for Smart Objects / Text / Vectors in PSD channel planes.
pub fn rasterize_non_raster_for_psd(
    layer: &russet_core::Layer,
    doc_w: u32,
    doc_h: u32,
    depth: russet_core::PixelDepth,
    enc: russet_core::ColorEncoding,
) -> Option<Arc<Surface>> {
    match &layer.content {
        russet_core::LayerContent::Text(t) => Some(Arc::new(russet_imaging::render_text_layer(
            t, doc_w, doc_h, depth, enc,
        ))),
        russet_core::LayerContent::VectorShape(vs) => Some(Arc::new(
            russet_imaging::render_vector_shape(vs, doc_w, doc_h, depth, enc),
        )),
        russet_core::LayerContent::SmartObject(so) => Some(Arc::new(
            russet_imaging::render_smart_object(so, doc_w, doc_h, depth, enc),
        )),
        _ => None,
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}
