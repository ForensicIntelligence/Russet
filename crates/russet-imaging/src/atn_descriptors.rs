//! Photoshop Action Descriptor (`PsDescriptor`) decoders for Russet's `.atn` engine:
//! - Unit-aware coordinate & dimension conversion (`#Pxl`, `#Rlt` points, `#Prc` percent)
//! - Universal color parser (`RGBC`, `HSBC`, `Grsc`, `CMYC`, `LbCl`)
//! - Bezier path & shape parser (`PaCm`/`SbpL`/`Sbpl`/`Pthp`, `Rctn`, `Elps`, `Plgn`)
//! - Full 10-style `Lefx` Layer Styles parser + `scale_layer_styles`
//! - Gradient Fill / Gradient Definition parser (with FG/BG stop resolution)
//! - All 15 non-destructive Adjustment Layer parsers
//! - Live `TxLr` Typography Layer parser

use std::collections::HashMap;

use russet_core::{
    AdjustmentSpec, BevelEmbossStyle, BevelStyle, BevelTechnique, BezierKnot, BlendMode,
    ColorOverlayStyle, DropShadowStyle, GradientColorStop, GradientDefinition, GradientFillSpec,
    GradientInterpolationMethod, GradientOpacityStop, GradientOverlayKind, GradientOverlayStyle,
    GradientStyleKind, InnerGlowStyle, InnerShadowStyle, LayerStyleSpec, OuterGlowStyle,
    PathBooleanOp, PatternOverlayStyle, Pixel, PsDescriptor, PsReference, PsValue, SatinStyle,
    StrokePosition, StrokeStyle, SubPath, Surface, TextAlignment, TextLayerData, TextWarp,
    TextWarpStyle, VectorPath,
};

/// Converts a Photoshop `UntF` / numeric value to canvas pixels using document `dpi` and `axis_px`.
pub fn ps_value_to_px(val: &PsValue, axis_px: f64, dpi: f64) -> f64 {
    match val {
        PsValue::UnitFloat { unit, value } => match unit.as_str() {
            "#Pxl" | "#Nne" => *value,
            "#Rlt" => *value * (dpi.max(1.0) / 72.0),
            "#Prc" => (*value / 100.0) * axis_px,
            _ => *value,
        },
        PsValue::Double(v) => *v,
        PsValue::Integer(v) => *v as f64,
        PsValue::LargeInteger(v) => *v as f64,
        _ => 0.0,
    }
}

/// Reads a named numeric/unit field from `desc` and converts it to canvas pixels.
pub fn desc_px(desc: &PsDescriptor, key: &str, axis_px: f64, dpi: f64) -> Option<f64> {
    desc.get(key).map(|v| ps_value_to_px(v, axis_px, dpi))
}

/// Parses any Photoshop color descriptor (`RGBC`, `HSBC`, `Grsc`, `CMYC`, `LbCl`) into sRGB `[u8; 3]`.
pub fn parse_ps_color(desc: &PsDescriptor) -> Option<[u8; 3]> {
    match desc.class_id.as_str() {
        "RGBC" => {
            let r = desc.get_f64("Rd  ")?.round().clamp(0.0, 255.0) as u8;
            let g = desc.get_f64("Grn ")?.round().clamp(0.0, 255.0) as u8;
            let b = desc.get_f64("Bl  ")?.round().clamp(0.0, 255.0) as u8;
            Some([r, g, b])
        }
        "HSBC" => {
            let h = desc.get_f64("H   ").unwrap_or(0.0).rem_euclid(360.0);
            let s = (desc.get_f64("Strt").unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
            let v = (desc.get_f64("Brgh").unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
            let c = v * s;
            let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
            let m = v - c;
            let (r1, g1, b1) = match (h / 60.0).floor() as i32 {
                0 => (c, x, 0.0),
                1 => (x, c, 0.0),
                2 => (0.0, c, x),
                3 => (0.0, x, c),
                4 => (x, 0.0, c),
                _ => (c, 0.0, x),
            };
            Some([
                ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
                ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
                ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
            ])
        }
        "Grsc" => {
            // Grayscale `Gry ` is ink percentage (0 = white, 100 = black)
            let k = (desc.get_f64("Gry ").unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
            let g = ((1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
            Some([g, g, g])
        }
        "CMYC" => {
            let c = (desc.get_f64("Cyn ").unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
            let m = (desc.get_f64("Mgnt").unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
            let y = (desc.get_f64("Ylw ").unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
            let k = (desc.get_f64("Blck").unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
            let r = ((1.0 - c) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
            let g = ((1.0 - m) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
            let b = ((1.0 - y) * (1.0 - k) * 255.0).round().clamp(0.0, 255.0) as u8;
            Some([r, g, b])
        }
        "LbCl" => {
            let l = desc.get_f64("Lmnc").unwrap_or(50.0);
            let a = desc.get_f64("A   ").unwrap_or(0.0);
            let b = desc.get_f64("B   ").unwrap_or(0.0);
            let fy = (l + 16.0) / 116.0;
            let fx = fy + a / 500.0;
            let fz = fy - b / 200.0;
            let finv = |t: f64| {
                if t > 6.0 / 29.0 {
                    t * t * t
                } else {
                    3.0 * (6.0 / 29.0) * (6.0 / 29.0) * (t - 4.0 / 29.0)
                }
            };
            let x = 0.95047 * finv(fx);
            let y = finv(fy);
            let z = 1.08883 * finv(fz);
            let rl = (3.2406 * x - 1.5372 * y - 0.4986 * z).clamp(0.0, 1.0) as f32;
            let gl = (-0.9689 * x + 1.8758 * y + 0.0415 * z).clamp(0.0, 1.0) as f32;
            let bl = (0.0557 * x - 0.2040 * y + 1.0570 * z).clamp(0.0, 1.0) as f32;
            Some([
                (russet_core::linear_to_srgb(rl) * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8,
                (russet_core::linear_to_srgb(gl) * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8,
                (russet_core::linear_to_srgb(bl) * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8,
            ])
        }
        _ => desc.as_rgb8(),
    }
}

/// Maps Photoshop Action Descriptor `BlnM` enum keys (both 4-char charIDs and stringIDs) to `BlendMode`.
pub fn map_ps_blend_mode(key: &str) -> Option<BlendMode> {
    match key {
        "Nrml" | "norm" => Some(BlendMode::Normal),
        "Dslv" | "diss" => Some(BlendMode::Dissolve),
        "Drkn" | "dark" => Some(BlendMode::Darken),
        "Mltp" | "mul " => Some(BlendMode::Multiply),
        "CBrn" | "ClrB" | "idiv" => Some(BlendMode::ColorBurn),
        "linearBurn" | "LnrB" | "lbrn" => Some(BlendMode::LinearBurn),
        "darkerColor" | "dkCl" => Some(BlendMode::DarkerColor),
        "Lghn" | "lite" => Some(BlendMode::Lighten),
        "Scrn" | "scrn" => Some(BlendMode::Screen),
        "CDdg" | "ClrD" | "div " => Some(BlendMode::ColorDodge),
        "linearDodge" | "LnrD" | "lddg" => Some(BlendMode::LinearDodge),
        "lighterColor" | "lgCl" => Some(BlendMode::LighterColor),
        "Ovrl" | "over" => Some(BlendMode::Overlay),
        "SftL" | "sLit" => Some(BlendMode::SoftLight),
        "HrdL" | "hLit" => Some(BlendMode::HardLight),
        "vividLight" | "VvdL" | "vLit" => Some(BlendMode::VividLight),
        "linearLight" | "LnrL" | "lLit" => Some(BlendMode::LinearLight),
        "pinLight" | "PnLt" | "pLit" => Some(BlendMode::PinLight),
        "hardMix" | "HrdM" | "hMix" => Some(BlendMode::HardMix),
        "Dfrn" | "diff" => Some(BlendMode::Difference),
        "Xclu" | "Excl" | "smud" => Some(BlendMode::Exclusion),
        "blendSubtraction" | "Sbtr" | "fsub" => Some(BlendMode::Subtract),
        "blendDivide" | "Dvde" | "fdiv" => Some(BlendMode::Divide),
        "H   " | "hue " => Some(BlendMode::Hue),
        "Strt" | "sat " => Some(BlendMode::Saturation),
        "Clr " | "colr" => Some(BlendMode::Color),
        "Lmns" | "lum " => Some(BlendMode::Luminosity),
        other => other
            .as_bytes()
            .try_into()
            .ok()
            .and_then(BlendMode::from_psd_key),
    }
}

/// Parses a `Pnt ` descriptor (`Hrzn`, `Vrtc`) into canvas `[x, y]` pixels.
pub fn parse_point_px(pt: &PsDescriptor, w: f64, h: f64, dpi: f64) -> [f32; 2] {
    let x = desc_px(pt, "Hrzn", w, dpi).unwrap_or(0.0) as f32;
    let y = desc_px(pt, "Vrtc", h, dpi).unwrap_or(0.0) as f32;
    [x, y]
}

/// Parses a Photoshop Path Component list (`[PaCm]`) or geometric shape descriptor (`Rctn`, `Elps`,
/// `Plgn`, `customShape`) into a Russet `VectorPath`.
pub fn parse_vector_path_from_value(val: &PsValue, w: f64, h: f64, dpi: f64) -> Option<VectorPath> {
    match val {
        PsValue::List(items) => {
            let mut subpaths = Vec::new();
            for item in items {
                let Some(pacm) = item.as_desc() else { continue };
                let op = match pacm.get_enum("shapeOperation").map(|(_, v)| v) {
                    Some("Sbtr") | Some("subtract") => PathBooleanOp::Subtract,
                    Some("Intr") | Some("interfaceIconFrameDimmed") => PathBooleanOp::Intersect,
                    Some("xor") | Some("Xor ") => PathBooleanOp::Exclude,
                    _ => PathBooleanOp::Combine,
                };
                if let Some(sbpl_list) = pacm.get_list("SbpL") {
                    for s_item in sbpl_list {
                        let Some(sbpl) = s_item.as_desc() else {
                            continue;
                        };
                        let closed = sbpl.get_bool("Clsp").unwrap_or(true);
                        let mut knots = Vec::new();
                        if let Some(pts) = sbpl.get_list("Pts ") {
                            for p_item in pts {
                                let Some(pthp) = p_item.as_desc() else {
                                    continue;
                                };
                                let anch = pthp
                                    .get_desc("Anch")
                                    .map(|p| parse_point_px(p, w, h, dpi))
                                    .unwrap_or([0.0, 0.0]);
                                // In Photoshop Path Point (`Pthp`):
                                // `Bwd ` = incoming control point (before anchor),
                                // `Fwd ` = outgoing control point (after anchor).
                                let h_in = pthp
                                    .get_desc("Bwd ")
                                    .map(|p| parse_point_px(p, w, h, dpi))
                                    .unwrap_or(anch);
                                let h_out = pthp
                                    .get_desc("Fwd ")
                                    .map(|p| parse_point_px(p, w, h, dpi))
                                    .unwrap_or(anch);
                                knots.push(BezierKnot::smooth(anch, h_in, h_out));
                            }
                        }
                        if !knots.is_empty() {
                            let mut sp = SubPath::new(knots, closed);
                            sp.op = op;
                            subpaths.push(sp);
                        }
                    }
                }
            }
            if subpaths.is_empty() {
                None
            } else {
                Some(VectorPath { subpaths })
            }
        }
        PsValue::Descriptor(d) => parse_shape_descriptor(d, w, h, dpi),
        _ => None,
    }
}

/// Parses a geometric shape descriptor (`Rctn`, `Elps`, `Plgn`, `Ln  `) into a `VectorPath`.
pub fn parse_shape_descriptor(d: &PsDescriptor, w: f64, h: f64, dpi: f64) -> Option<VectorPath> {
    match d.class_id.as_str() {
        "Rctn" | "rectangle" => {
            let top = desc_px(d, "Top ", h, dpi).unwrap_or(0.0) as f32;
            let left = desc_px(d, "Left", w, dpi).unwrap_or(0.0) as f32;
            let bottom = desc_px(d, "Btom", h, dpi).unwrap_or(h) as f32;
            let right = desc_px(d, "Rght", w, dpi).unwrap_or(w) as f32;
            let radius = desc_px(d, "Rds ", w.min(h), dpi)
                .or_else(|| desc_px(d, "topLeft", w.min(h), dpi))
                .unwrap_or(0.0) as f32;
            if radius > 0.01 {
                Some(VectorPath::rounded_rect(
                    left,
                    top,
                    (right - left).max(0.0),
                    (bottom - top).max(0.0),
                    radius,
                ))
            } else {
                Some(VectorPath::rect(
                    left,
                    top,
                    (right - left).max(0.0),
                    (bottom - top).max(0.0),
                ))
            }
        }
        "Elps" | "ellipse" => {
            let top = desc_px(d, "Top ", h, dpi).unwrap_or(0.0) as f32;
            let left = desc_px(d, "Left", w, dpi).unwrap_or(0.0) as f32;
            let bottom = desc_px(d, "Btom", h, dpi).unwrap_or(h) as f32;
            let right = desc_px(d, "Rght", w, dpi).unwrap_or(w) as f32;
            Some(VectorPath::ellipse(
                left,
                top,
                (right - left).max(0.0),
                (bottom - top).max(0.0),
            ))
        }
        "Plgn" | "polygon" => {
            let pts = d.get_list("Pts ")?;
            let mut knots = Vec::with_capacity(pts.len());
            for item in pts {
                if let Some(p) = item.as_desc() {
                    let xy = parse_point_px(p, w, h, dpi);
                    knots.push(BezierKnot::corner(xy[0], xy[1]));
                }
            }
            if knots.len() >= 3 {
                Some(VectorPath {
                    subpaths: vec![SubPath::new(knots, true)],
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Parses a `Grdn` descriptor into a calibrated `GradientDefinition`, resolving `FrgC`/`BckC` stops.
pub fn parse_gradient_definition(g: &PsDescriptor, fg: [u8; 3], bg: [u8; 3]) -> GradientDefinition {
    let name = g.get_str("Nm  ").unwrap_or("Custom").to_string();
    let smoothness = (g.get_f64("Intr").unwrap_or(4096.0) / 4096.0).clamp(0.0, 1.0) as f32;
    let method = match g
        .get_enum("gradientInterpolationMethodType")
        .or_else(|| g.get_enum("gradientsInterpolationMethod"))
        .map(|(_, v)| v)
    {
        Some("Lnr ") | Some("Linear") => GradientInterpolationMethod::Linear,
        Some("Prcp") | Some("Perceptual") => GradientInterpolationMethod::Perceptual,
        _ => GradientInterpolationMethod::Classic,
    };

    let mut color_stops: Vec<GradientColorStop> = Vec::new();
    if let Some(list) = g.get_list("Clrs") {
        for item in list {
            if let Some(cs) = item.as_desc() {
                let loc = (cs.get_f64("Lctn").unwrap_or(0.0) / 4096.0).clamp(0.0, 1.0) as f32;
                let mid = (cs.get_f64("Mdpn").unwrap_or(50.0) / 100.0).clamp(0.05, 0.95) as f32;
                let rgb = match cs.get_enum("Type").map(|(_, v)| v) {
                    Some("FrgC") => fg,
                    Some("BckC") => bg,
                    _ => cs
                        .get_desc("Clr ")
                        .and_then(parse_ps_color)
                        .unwrap_or([0, 0, 0]),
                };
                color_stops.push(GradientColorStop::with_midpoint(loc, mid, rgb));
            }
        }
    }
    color_stops.sort_by(|a, b| a.location.total_cmp(&b.location));
    if color_stops.is_empty() {
        color_stops = vec![
            GradientColorStop::new(0.0, fg),
            GradientColorStop::new(1.0, bg),
        ];
    }

    let mut opacity_stops: Vec<GradientOpacityStop> = Vec::new();
    if let Some(list) = g.get_list("Trns") {
        for item in list {
            if let Some(ts) = item.as_desc() {
                let loc = (ts.get_f64("Lctn").unwrap_or(0.0) / 4096.0).clamp(0.0, 1.0) as f32;
                let mid = (ts.get_f64("Mdpn").unwrap_or(50.0) / 100.0).clamp(0.05, 0.95) as f32;
                let op = (ts.get_f64("Opct").unwrap_or(100.0) / 100.0).clamp(0.0, 1.0) as f32;
                opacity_stops.push(GradientOpacityStop {
                    location: loc,
                    midpoint: mid,
                    opacity: op,
                });
            }
        }
    }
    opacity_stops.sort_by(|a, b| a.location.total_cmp(&b.location));
    if opacity_stops.is_empty() {
        opacity_stops = vec![
            GradientOpacityStop::new(0.0, 1.0),
            GradientOpacityStop::new(1.0, 1.0),
        ];
    }

    GradientDefinition {
        name,
        color_stops,
        opacity_stops,
        smoothness,
        method,
        noise: None,
    }
}

/// Parses a `gradientLayer` descriptor into a `GradientFillSpec`.
pub fn parse_gradient_fill_spec(ty: &PsDescriptor, fg: [u8; 3], bg: [u8; 3]) -> GradientFillSpec {
    let style = match ty.get_enum("Type").map(|(_, v)| v) {
        Some("Lnr ") => GradientStyleKind::Linear,
        Some("Rdl ") => GradientStyleKind::Radial,
        Some("Angl") => GradientStyleKind::Angle,
        Some("Rflc") => GradientStyleKind::Reflected,
        Some("Dmnd") => GradientStyleKind::Diamond,
        _ => GradientStyleKind::Linear,
    };
    let angle_degrees = ty.get_f64("Angl").unwrap_or(90.0) as f32;
    let scale_percent = ty.get_f64("Scl ").unwrap_or(100.0) as f32;
    let (offset_x, offset_y) = ty
        .get_desc("Ofst")
        .map(|o| {
            (
                (o.get_f64("Hrzn").unwrap_or(0.0) / 100.0) as f32,
                (o.get_f64("Vrtc").unwrap_or(0.0) / 100.0) as f32,
            )
        })
        .unwrap_or((0.0, 0.0));
    let reverse = ty.get_bool("Rvrs").unwrap_or(false);
    let dither = ty.get_bool("Dthr").unwrap_or(false);
    let align_with_layer = ty.get_bool("Algn").unwrap_or(true);
    let gradient = ty
        .get_desc("Grad")
        .map(|g| parse_gradient_definition(g, fg, bg))
        .unwrap_or_default();

    GradientFillSpec {
        gradient,
        style,
        angle_degrees,
        scale_percent,
        offset_x,
        offset_y,
        reverse,
        dither,
        align_with_layer,
    }
}

/// Parses a Photoshop `Lefx` descriptor into a complete 10-style `LayerStyleSpec`.
pub fn parse_layer_styles(
    lefx: &PsDescriptor,
    dpi: f64,
    fg: [u8; 3],
    bg: [u8; 3],
    patterns: &HashMap<String, Surface>,
) -> LayerStyleSpec {
    let mut spec = LayerStyleSpec::default();
    let scl = (lefx.get_f64("Scl ").unwrap_or(100.0) / 100.0).max(0.01);
    let global_angle = lefx.get_f64("gagl").unwrap_or(120.0);
    let global_alt = lefx.get_f64("globalAltitude").unwrap_or(30.0);
    spec.global_light_angle = global_angle;
    spec.global_light_altitude = global_alt;
    spec.enabled = lefx.get_bool("masterFXSwitch").unwrap_or(true);

    let px_scaled = |d: &PsDescriptor, key: &str, default: f64| -> f64 {
        desc_px(d, key, 100.0, dpi).unwrap_or(default) * scl
    };

    if let Some(d) = lefx.get_desc("DrSh") {
        let enabled = d.get_bool("enab").unwrap_or(true);
        let use_gl = d.get_bool("uglg").unwrap_or(true);
        spec.drop_shadow = Some(DropShadowStyle {
            enabled,
            blend_mode: d
                .get_enum("Md  ")
                .and_then(|(_, v)| map_ps_blend_mode(v))
                .unwrap_or(BlendMode::Multiply),
            color: d
                .get_desc("Clr ")
                .and_then(parse_ps_color)
                .unwrap_or([0, 0, 0]),
            opacity: (d.get_f64("Opct").unwrap_or(75.0) / 100.0).clamp(0.0, 1.0) as f32,
            angle_degrees: if use_gl {
                global_angle
            } else {
                d.get_f64("lagl").unwrap_or(120.0)
            },
            use_global_light: use_gl,
            distance: px_scaled(d, "Dstn", 5.0),
            spread_percent: d.get_f64("Ckmt").unwrap_or(0.0),
            size: px_scaled(d, "blur", 5.0),
            layer_knocks_out_shadow: d.get_bool("layerConceals").unwrap_or(true),
        });
    }

    if let Some(d) = lefx.get_desc("IrSh") {
        let enabled = d.get_bool("enab").unwrap_or(true);
        let use_gl = d.get_bool("uglg").unwrap_or(true);
        spec.inner_shadow = Some(InnerShadowStyle {
            enabled,
            blend_mode: d
                .get_enum("Md  ")
                .and_then(|(_, v)| map_ps_blend_mode(v))
                .unwrap_or(BlendMode::Multiply),
            color: d
                .get_desc("Clr ")
                .and_then(parse_ps_color)
                .unwrap_or([0, 0, 0]),
            opacity: (d.get_f64("Opct").unwrap_or(75.0) / 100.0).clamp(0.0, 1.0) as f32,
            angle_degrees: if use_gl {
                global_angle
            } else {
                d.get_f64("lagl").unwrap_or(120.0)
            },
            use_global_light: use_gl,
            distance: px_scaled(d, "Dstn", 5.0),
            choke_percent: d.get_f64("Ckmt").unwrap_or(0.0),
            size: px_scaled(d, "blur", 5.0),
        });
    }

    if let Some(d) = lefx.get_desc("OrGl") {
        spec.outer_glow = Some(OuterGlowStyle {
            enabled: d.get_bool("enab").unwrap_or(true),
            blend_mode: d
                .get_enum("Md  ")
                .and_then(|(_, v)| map_ps_blend_mode(v))
                .unwrap_or(BlendMode::Screen),
            color: d
                .get_desc("Clr ")
                .and_then(parse_ps_color)
                .unwrap_or([255, 255, 190]),
            opacity: (d.get_f64("Opct").unwrap_or(75.0) / 100.0).clamp(0.0, 1.0) as f32,
            spread_percent: d.get_f64("Ckmt").unwrap_or(0.0),
            size: px_scaled(d, "blur", 5.0),
            precise_technique: matches!(d.get_enum("GlwT").map(|(_, v)| v), Some("PrBL")),
            range: (d.get_f64("Inpr").unwrap_or(50.0) / 100.0).clamp(0.01, 1.0),
        });
    }

    if let Some(d) = lefx.get_desc("IrGl") {
        spec.inner_glow = Some(InnerGlowStyle {
            enabled: d.get_bool("enab").unwrap_or(true),
            blend_mode: d
                .get_enum("Md  ")
                .and_then(|(_, v)| map_ps_blend_mode(v))
                .unwrap_or(BlendMode::Screen),
            color: d
                .get_desc("Clr ")
                .and_then(parse_ps_color)
                .unwrap_or([255, 255, 190]),
            opacity: (d.get_f64("Opct").unwrap_or(75.0) / 100.0).clamp(0.0, 1.0) as f32,
            choke_percent: d.get_f64("Ckmt").unwrap_or(0.0),
            size: px_scaled(d, "blur", 5.0),
            source_center: matches!(d.get_enum("glwS").map(|(_, v)| v), Some("SrcC")),
            range: (d.get_f64("Inpr").unwrap_or(50.0) / 100.0).clamp(0.01, 1.0),
        });
    }

    if let Some(d) = lefx.get_desc("ebbl") {
        let use_gl = d.get_bool("uglg").unwrap_or(true);
        let style = match d.get_enum("bvlS").map(|(_, v)| v) {
            Some("OtrB") => BevelStyle::OuterBevel,
            Some("Embs") => BevelStyle::Emboss,
            Some("PlEb") => BevelStyle::PillowEmboss,
            _ => BevelStyle::InnerBevel,
        };
        let technique = match d.get_enum("bvlT").map(|(_, v)| v) {
            Some("PrBL") => BevelTechnique::ChiselHard,
            Some("PrBs") => BevelTechnique::ChiselSoft,
            _ => BevelTechnique::Smooth,
        };
        spec.bevel_emboss = Some(BevelEmbossStyle {
            enabled: d.get_bool("enab").unwrap_or(true),
            style,
            technique,
            depth_percent: d.get_f64("srgR").unwrap_or(100.0),
            direction_up: !matches!(d.get_enum("bvlD").map(|(_, v)| v), Some("Out ")),
            size: px_scaled(d, "blur", 5.0),
            soften: px_scaled(d, "Sftn", 0.0),
            angle_degrees: if use_gl {
                global_angle
            } else {
                d.get_f64("lagl").unwrap_or(120.0)
            },
            altitude_degrees: if use_gl {
                global_alt
            } else {
                d.get_f64("Lald").unwrap_or(30.0)
            },
            use_global_light: use_gl,
            highlight_mode: d
                .get_enum("hglM")
                .and_then(|(_, v)| map_ps_blend_mode(v))
                .unwrap_or(BlendMode::Screen),
            highlight_color: d
                .get_desc("hglC")
                .and_then(parse_ps_color)
                .unwrap_or([255, 255, 255]),
            highlight_opacity: (d.get_f64("hglO").unwrap_or(50.0) / 100.0).clamp(0.0, 1.0) as f32,
            shadow_mode: d
                .get_enum("sdwM")
                .and_then(|(_, v)| map_ps_blend_mode(v))
                .unwrap_or(BlendMode::Multiply),
            shadow_color: d
                .get_desc("sdwC")
                .and_then(parse_ps_color)
                .unwrap_or([0, 0, 0]),
            shadow_opacity: (d.get_f64("sdwO").unwrap_or(50.0) / 100.0).clamp(0.0, 1.0) as f32,
        });
    }

    if let Some(d) = lefx.get_desc("ChFX") {
        spec.satin = Some(SatinStyle {
            enabled: d.get_bool("enab").unwrap_or(true),
            blend_mode: d
                .get_enum("Md  ")
                .and_then(|(_, v)| map_ps_blend_mode(v))
                .unwrap_or(BlendMode::Multiply),
            color: d
                .get_desc("Clr ")
                .and_then(parse_ps_color)
                .unwrap_or([0, 0, 0]),
            opacity: (d.get_f64("Opct").unwrap_or(50.0) / 100.0).clamp(0.0, 1.0) as f32,
            angle_degrees: d.get_f64("lagl").unwrap_or(19.0),
            distance: px_scaled(d, "Dstn", 11.0),
            size: px_scaled(d, "blur", 14.0),
            invert: d.get_bool("Invr").unwrap_or(true),
        });
    }

    if let Some(d) = lefx.get_desc("SoFi") {
        spec.color_overlay = Some(ColorOverlayStyle {
            enabled: d.get_bool("enab").unwrap_or(true),
            blend_mode: d
                .get_enum("Md  ")
                .and_then(|(_, v)| map_ps_blend_mode(v))
                .unwrap_or(BlendMode::Normal),
            color: d
                .get_desc("Clr ")
                .and_then(parse_ps_color)
                .unwrap_or([255, 0, 0]),
            opacity: (d.get_f64("Opct").unwrap_or(100.0) / 100.0).clamp(0.0, 1.0) as f32,
        });
    }

    let grfl_desc = lefx.get_desc("GrFl").or_else(|| {
        lefx.get_list("gradientFillMulti").and_then(|l| {
            l.iter()
                .find_map(|v| v.as_desc().filter(|d| d.get_bool("enab").unwrap_or(true)))
        })
    });
    if let Some(d) = grfl_desc {
        let style = match d.get_enum("Type").map(|(_, v)| v) {
            Some("Rdl ") => GradientOverlayKind::Radial,
            Some("Angl") => GradientOverlayKind::Angle,
            Some("Rflc") => GradientOverlayKind::Reflected,
            Some("Dmnd") => GradientOverlayKind::Diamond,
            _ => GradientOverlayKind::Linear,
        };
        let stops = d
            .get_desc("Grad")
            .map(|g| {
                let def = parse_gradient_definition(g, fg, bg);
                def.color_stops
                    .iter()
                    .map(|cs| {
                        // Sample matching opacity stop if present
                        let alpha = if def.opacity_stops.is_empty() {
                            255u8
                        } else {
                            let op = def
                                .opacity_stops
                                .iter()
                                .min_by(|a, b| {
                                    (a.location - cs.location)
                                        .abs()
                                        .total_cmp(&(b.location - cs.location).abs())
                                })
                                .map(|o| o.opacity)
                                .unwrap_or(1.0);
                            (op * 255.0).round().clamp(0.0, 255.0) as u8
                        };
                        (cs.location as f64, [cs.rgb[0], cs.rgb[1], cs.rgb[2], alpha])
                    })
                    .collect()
            })
            .unwrap_or_else(|| vec![(0.0, [0, 0, 0, 255]), (1.0, [255, 255, 255, 255])]);

        spec.gradient_overlay = Some(GradientOverlayStyle {
            enabled: d.get_bool("enab").unwrap_or(true),
            blend_mode: d
                .get_enum("Md  ")
                .and_then(|(_, v)| map_ps_blend_mode(v))
                .unwrap_or(BlendMode::Normal),
            opacity: (d.get_f64("Opct").unwrap_or(100.0) / 100.0).clamp(0.0, 1.0) as f32,
            style,
            angle_degrees: d.get_f64("Angl").unwrap_or(90.0),
            scale_percent: d.get_f64("Scl ").unwrap_or(100.0),
            reverse: d.get_bool("Rvrs").unwrap_or(false),
            stops,
        });
    }

    if let Some(d) = lefx.get_desc("patternFill") {
        let tile = d.get_desc("Ptrn").and_then(|p| {
            let nm = p.get_str("Nm  ").unwrap_or("");
            let id = p.get_str("Idnt").unwrap_or("");
            patterns
                .get(id)
                .or_else(|| patterns.get(nm))
                .or_else(|| {
                    patterns
                        .iter()
                        .find(|(k, _)| {
                            !nm.is_empty() && k.to_lowercase().contains(&nm.to_lowercase())
                        })
                        .map(|(_, v)| v)
                })
                .cloned()
        });
        let (ox, oy) = d
            .get_desc("phase")
            .map(|p| {
                (
                    p.get_f64("Hrzn").unwrap_or(0.0).round() as i32,
                    p.get_f64("Vrtc").unwrap_or(0.0).round() as i32,
                )
            })
            .unwrap_or((0, 0));
        spec.pattern_overlay = Some(PatternOverlayStyle {
            enabled: d.get_bool("enab").unwrap_or(true) && tile.is_some(),
            blend_mode: d
                .get_enum("Md  ")
                .and_then(|(_, v)| map_ps_blend_mode(v))
                .unwrap_or(BlendMode::Normal),
            opacity: (d.get_f64("Opct").unwrap_or(100.0) / 100.0).clamp(0.0, 1.0) as f32,
            scale_percent: d.get_f64("Scl ").unwrap_or(100.0),
            offset_x: ox,
            offset_y: oy,
            tile,
        });
    }

    let frfx_desc = lefx.get_desc("FrFX").or_else(|| {
        lefx.get_list("frameFXMulti").and_then(|l| {
            l.iter()
                .find_map(|v| v.as_desc().filter(|d| d.get_bool("enab").unwrap_or(true)))
        })
    });
    if let Some(d) = frfx_desc {
        let position = match d.get_enum("Styl").map(|(_, v)| v) {
            Some("InsF") => StrokePosition::Inside,
            Some("CtrF") => StrokePosition::Center,
            _ => StrokePosition::Outside,
        };
        spec.stroke = Some(StrokeStyle {
            enabled: d.get_bool("enab").unwrap_or(true),
            size: px_scaled(d, "Sz  ", 3.0).round().max(1.0) as u32,
            position,
            blend_mode: d
                .get_enum("Md  ")
                .and_then(|(_, v)| map_ps_blend_mode(v))
                .unwrap_or(BlendMode::Normal),
            opacity: (d.get_f64("Opct").unwrap_or(100.0) / 100.0).clamp(0.0, 1.0) as f32,
            color: d
                .get_desc("Clr ")
                .and_then(parse_ps_color)
                .unwrap_or([0, 0, 0]),
            gradient: None,
        });
    }

    spec
}

/// Scales all pixel-sized parameters of a `LayerStyleSpec` by `factor` (matching `scaleEffectsEvent`).
pub fn scale_layer_styles(styles: &mut LayerStyleSpec, scale_percent: f64) {
    let f = (scale_percent / 100.0).clamp(0.01, 100.0);
    if let Some(s) = &mut styles.drop_shadow {
        s.distance *= f;
        s.size *= f;
    }
    if let Some(s) = &mut styles.inner_shadow {
        s.distance *= f;
        s.size *= f;
    }
    if let Some(s) = &mut styles.outer_glow {
        s.size *= f;
    }
    if let Some(s) = &mut styles.inner_glow {
        s.size *= f;
    }
    if let Some(s) = &mut styles.bevel_emboss {
        s.size *= f;
        s.soften *= f;
    }
    if let Some(s) = &mut styles.satin {
        s.distance *= f;
        s.size *= f;
    }
    if let Some(s) = &mut styles.gradient_overlay {
        s.scale_percent = (s.scale_percent * f).clamp(10.0, 1500.0);
    }
    if let Some(s) = &mut styles.pattern_overlay {
        s.scale_percent = (s.scale_percent * f).clamp(1.0, 1000.0);
    }
    if let Some(s) = &mut styles.stroke {
        s.size = ((s.size as f64) * f).round().max(1.0) as u32;
    }
}

/// Parses a `TxLr` descriptor into a live `TextLayerData`.
pub fn parse_text_layer_data(
    txlr: &PsDescriptor,
    w: f64,
    h: f64,
    dpi: f64,
    fg: [u8; 3],
) -> TextLayerData {
    let raw_text = txlr.get_str("Txt ").unwrap_or("Text").replace('\r', "\n");
    let mut data = TextLayerData::new(
        raw_text,
        "Helvetica",
        36.0,
        Pixel::from_rgba8([fg[0], fg[1], fg[2], 255]),
        [(w * 0.1) as f32, (h * 0.2) as f32],
    );

    if let Some(pt) = txlr.get_desc("TxtC") {
        data.position = parse_point_px(pt, w, h, dpi);
    }

    // First text style range (`Txtt[0].TxtS`)
    if let Some(style) = txlr
        .get_list("Txtt")
        .and_then(|l| l.first())
        .and_then(PsValue::as_desc)
        .and_then(|r| r.get_desc("TxtS"))
    {
        if let Some(font) = style
            .get_str("FntN")
            .or_else(|| style.get_str("fontPostScriptName"))
        {
            data.font_family = font.to_string();
        }
        if let Some(sz) = desc_px(style, "Sz  ", h, dpi) {
            data.font_size_pt = (sz as f32).max(4.0);
        }
        if let Some(col) = style.get_desc("Clr ").and_then(parse_ps_color) {
            data.color = Pixel::from_rgba8([col[0], col[1], col[2], 255]);
        }
        if let Some(tr) = style.get_f64("Trck") {
            data.tracking = tr as f32;
        }
        if let Some(ld) = desc_px(style, "Ldng", h, dpi) {
            if ld > 1.0 {
                data.leading = Some(ld as f32);
            }
        }
        if let Some(fn_style) = style.get_str("FntS") {
            let low = fn_style.to_lowercase();
            data.bold = low.contains("bold");
            data.italic = low.contains("italic") || low.contains("oblique");
        }
    }

    if let Some(prgr) = txlr
        .get_list("Prgr")
        .and_then(|l| l.first())
        .and_then(PsValue::as_desc)
        .and_then(|p| p.get_desc("PrgS"))
    {
        data.alignment = match prgr.get_enum("Algn").map(|(_, v)| v) {
            Some("Cntr") => TextAlignment::Center,
            Some("Rght") => TextAlignment::Right,
            Some("JstA") | Some("JstL") => TextAlignment::Justify,
            _ => TextAlignment::Left,
        };
    }

    if let Some(warp_d) = txlr.get_desc("warp") {
        let style = warp_d
            .get_enum("warpStyle")
            .map(|(_, v)| TextWarpStyle::from_psd_key(v))
            .unwrap_or(TextWarpStyle::None);
        data.warp = TextWarp {
            style,
            bend: warp_d.get_f64("warpValue").unwrap_or(0.0) as f32,
            horizontal_distortion: warp_d.get_f64("warpPerspective").unwrap_or(0.0) as f32,
            vertical_distortion: warp_d.get_f64("warpPerspectiveOther").unwrap_or(0.0) as f32,
            vertical_orientation: matches!(
                warp_d.get_enum("warpRotate").map(|(_, v)| v),
                Some("Vrtc")
            ),
        };
    }

    data
}

/// Parses an Adjustment Layer `Type` descriptor into `(default_name, AdjustmentSpec)`.
pub fn parse_adjustment_spec(
    ty: &PsDescriptor,
    fg: [u8; 3],
    bg: [u8; 3],
) -> Result<(&'static str, AdjustmentSpec), String> {
    match ty.class_id.as_str() {
        "SlcC" | "selectiveColor" => {
            let relative = !matches!(ty.get_enum("Mthd").map(|(_, v)| v), Some("Absl"));
            let mut adjustments = [[0i32; 4]; 9];
            if let Some(list) = ty.get_list("ClrC") {
                for item in list {
                    if let Some(c) = item.as_desc() {
                        let range_idx = match c.get_enum("Clrs").map(|(_, v)| v) {
                            Some("Rds ") => Some(0),
                            Some("Ylws") => Some(1),
                            Some("Grns") => Some(2),
                            Some("Cyns") => Some(3),
                            Some("Bls ") => Some(4),
                            Some("Mgnt") => Some(5),
                            Some("Whts") => Some(6),
                            Some("Ntrl") => Some(7),
                            Some("Blks") => Some(8),
                            _ => None,
                        };
                        if let Some(idx) = range_idx {
                            adjustments[idx] = [
                                c.get_i32("Cyn ").unwrap_or(0),
                                c.get_i32("Mgnt").unwrap_or(0),
                                c.get_i32("Ylw ").unwrap_or(0),
                                c.get_i32("Blck").unwrap_or(0),
                            ];
                        }
                    }
                }
            }
            Ok((
                "Selective Color 1",
                AdjustmentSpec::SelectiveColor {
                    adjustments,
                    relative,
                },
            ))
        }
        "ClrB" | "colorBalance" => {
            let read_triplet = |key: &str| -> [f32; 3] {
                let mut out = [0.0f32; 3];
                if let Some(list) = ty.get_list(key) {
                    for (i, v) in list.iter().take(3).enumerate() {
                        out[i] = v.as_f64().unwrap_or(0.0) as f32;
                    }
                }
                out
            };
            Ok((
                "Color Balance 1",
                AdjustmentSpec::ColorBalance {
                    shadows: read_triplet("ShdL"),
                    midtones: read_triplet("MdtL"),
                    highlights: read_triplet("HghL"),
                    preserve_luminosity: ty.get_bool("PrsL").unwrap_or(true),
                },
            ))
        }
        "Crvs" | "curves" => {
            let mut rgb = Vec::new();
            let mut red = Vec::new();
            let mut green = Vec::new();
            let mut blue = Vec::new();
            if let Some(list) = ty.get_list("Adjs") {
                for item in list {
                    if let Some(adj) = item.as_desc() {
                        let ch_key = adj
                            .get_refs("Chnl")
                            .and_then(|r| r.first())
                            .map(|r| match r {
                                PsReference::Enumerated { value, .. } => value.as_str(),
                                _ => "Cmps",
                            })
                            .unwrap_or("Cmps");
                        let mut pts = Vec::new();
                        if let Some(crv) = adj.get_list("Crv ") {
                            for pt in crv {
                                if let Some(p) = pt.as_desc() {
                                    let x = p.get_f64("Hrzn").unwrap_or(0.0) as f32;
                                    let y = p.get_f64("Vrtc").unwrap_or(0.0) as f32;
                                    pts.push((x, y));
                                }
                            }
                        }
                        match ch_key {
                            "Cmps" => rgb = pts,
                            "Rd  " => red = pts,
                            "Grn " => green = pts,
                            "Bl  " => blue = pts,
                            _ => {}
                        }
                    }
                }
            }
            Ok((
                "Curves 1",
                AdjustmentSpec::CurvesMulti {
                    rgb,
                    red,
                    green,
                    blue,
                },
            ))
        }
        "ChnM" | "channelMixer" => {
            let monochrome = ty.get_bool("Mnch").unwrap_or(false);
            let read_ch = |key: &str, default_diag: usize| -> [f32; 4] {
                let mut out = [0.0f32; 4];
                out[default_diag] = 100.0;
                if let Some(c) = ty.get_desc(key) {
                    out[0] = c.get_f64("Rd  ").unwrap_or(0.0) as f32;
                    out[1] = c.get_f64("Grn ").unwrap_or(0.0) as f32;
                    out[2] = c.get_f64("Bl  ").unwrap_or(0.0) as f32;
                    out[3] = c.get_f64("Cnst").unwrap_or(0.0) as f32;
                }
                out
            };
            let red = if monochrome {
                ty.get_desc("Gry ")
                    .map(|c| {
                        [
                            c.get_f64("Rd  ").unwrap_or(40.0) as f32,
                            c.get_f64("Grn ").unwrap_or(40.0) as f32,
                            c.get_f64("Bl  ").unwrap_or(20.0) as f32,
                            c.get_f64("Cnst").unwrap_or(0.0) as f32,
                        ]
                    })
                    .unwrap_or_else(|| read_ch("Rd  ", 0))
            } else {
                read_ch("Rd  ", 0)
            };
            Ok((
                "Channel Mixer 1",
                AdjustmentSpec::ChannelMixer {
                    red,
                    green: read_ch("Grn ", 1),
                    blue: read_ch("Bl  ", 2),
                    monochrome,
                },
            ))
        }
        "BrgC" | "brightnessEvent" => Ok((
            "Brightness/Contrast 1",
            AdjustmentSpec::BrightnessContrast {
                brightness: ty.get_f64("Brgh").unwrap_or(0.0) as f32,
                contrast: ty.get_f64("Cntr").unwrap_or(0.0) as f32,
                legacy: ty.get_bool("useLegacy").unwrap_or(false),
            },
        )),
        "Lvls" | "levels" => {
            let mut in_black = 0.0f32;
            let mut in_white = 255.0f32;
            let mut gamma = 1.0f32;
            let mut out_black = 0.0f32;
            let mut out_white = 255.0f32;
            if let Some(list) = ty.get_list("Adjs") {
                for item in list {
                    if let Some(adj) = item.as_desc() {
                        if let Some(inp) = adj.get_list("Inpt") {
                            if inp.len() >= 2 {
                                in_black = inp[0].as_f64().unwrap_or(0.0) as f32;
                                in_white = inp[1].as_f64().unwrap_or(255.0) as f32;
                            }
                        }
                        if let Some(g) = adj.get_f64("Gmm ") {
                            gamma = g as f32;
                        }
                        if let Some(outp) = adj.get_list("Otpt") {
                            if outp.len() >= 2 {
                                out_black = outp[0].as_f64().unwrap_or(0.0) as f32;
                                out_white = outp[1].as_f64().unwrap_or(255.0) as f32;
                            }
                        }
                    }
                }
            }
            Ok((
                "Levels 1",
                AdjustmentSpec::Levels {
                    in_black,
                    in_white,
                    gamma,
                    out_black,
                    out_white,
                },
            ))
        }
        "HStr" | "hueSaturation" => {
            let colorize = ty.get_bool("Clrz").unwrap_or(false);
            let mut hue = 0.0f32;
            let mut saturation = 0.0f32;
            let mut lightness = 0.0f32;
            if let Some(list) = ty.get_list("Adjs") {
                if let Some(first) = list.first().and_then(PsValue::as_desc) {
                    hue = first.get_f64("H   ").unwrap_or(0.0) as f32;
                    saturation = first.get_f64("Strt").unwrap_or(0.0) as f32;
                    lightness = first.get_f64("Lght").unwrap_or(0.0) as f32;
                }
            }
            Ok((
                "Hue/Saturation 1",
                AdjustmentSpec::HueSaturation {
                    hue,
                    saturation,
                    lightness,
                    colorize,
                },
            ))
        }
        "Invr" | "invert" => Ok(("Invert 1", AdjustmentSpec::Invert)),
        "Pstr" | "posterize" => Ok((
            "Posterize 1",
            AdjustmentSpec::Posterize {
                levels: ty.get_i32("Lvls").unwrap_or(4).clamp(2, 255) as u16,
            },
        )),
        "Thrs" | "thresholdClassEvent" => Ok((
            "Threshold 1",
            AdjustmentSpec::Threshold {
                level: ty.get_i32("Lvl ").unwrap_or(128).clamp(1, 255) as u8,
            },
        )),
        "Exps" | "exposure" => Ok((
            "Exposure 1",
            AdjustmentSpec::Exposure {
                exposure: ty.get_f64("Exps").unwrap_or(0.0) as f32,
                offset: ty.get_f64("Ofst").unwrap_or(0.0) as f32,
                gamma: ty.get_f64("gammaCorrection").unwrap_or(1.0) as f32,
            },
        )),
        "vibrance" => Ok((
            "Vibrance 1",
            AdjustmentSpec::Vibrance {
                vibrance: ty.get_f64("vibrance").unwrap_or(0.0) as f32,
                saturation: ty.get_f64("Strt").unwrap_or(0.0) as f32,
            },
        )),
        "BanW" | "blackAndWhite" => Ok((
            "Black & White 1",
            AdjustmentSpec::BlackWhite {
                red: ty.get_f64("Rd  ").unwrap_or(40.0) as f32,
                yellow: ty.get_f64("Yllw").unwrap_or(60.0) as f32,
                green: ty.get_f64("Grn ").unwrap_or(40.0) as f32,
                cyan: ty.get_f64("Cyn ").unwrap_or(60.0) as f32,
                blue: ty.get_f64("Bl  ").unwrap_or(20.0) as f32,
                magenta: ty.get_f64("Mgnt").unwrap_or(80.0) as f32,
            },
        )),
        "photoFilter" => {
            let rgb8 = ty
                .get_desc("Clr ")
                .and_then(parse_ps_color)
                .unwrap_or([236, 138, 0]);
            Ok((
                "Photo Filter 1",
                AdjustmentSpec::PhotoFilter {
                    rgb: [
                        rgb8[0] as f32 / 255.0,
                        rgb8[1] as f32 / 255.0,
                        rgb8[2] as f32 / 255.0,
                    ],
                    density: ty.get_f64("Dnst").unwrap_or(25.0) as f32,
                    preserve_luminosity: ty.get_bool("PrsL").unwrap_or(true),
                },
            ))
        }
        "GdMp" | "gradientMapClass" => {
            let reverse = ty.get_bool("Rvrs").unwrap_or(false);
            let mut stops = Vec::new();
            if let Some(grad) = ty.get_desc("Grad") {
                let def = parse_gradient_definition(grad, fg, bg);
                for cs in def.color_stops {
                    stops.push((cs.location, cs.rgb));
                }
            }
            Ok((
                "Gradient Map 1",
                AdjustmentSpec::GradientMap { stops, reverse },
            ))
        }
        other => Err(format!("unsupported adjustment layer Type '{other}'")),
    }
}
