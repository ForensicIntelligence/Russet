//! Full Adobe Camera Raw `.xmp` Sidecar (`crs:*` namespace) Reader & Writer.
//!
//! Clean-room implementation of the open Adobe XMP / Camera Raw Settings (`crs:`) XML schema,
//! preserving round-trip compatibility with Lightroom / Adobe Camera Raw `.xmp` sidecar files
//! including Basic, Tone Curve, 8-band HSL, 4-wheel Color Grading, Detail, Vignette, Grain,
//! Camera Profile, Lens Optics, Upright Mode, and `crs:MaskGroupBasedCorrections` Local Masks.

use crate::{IoError, IoResult};
use russet_imaging::camera_raw::CameraRawParams;

/// Mask primitive kind inside an ACR local adjustment group (`crs:MaskGroupBasedCorrections`).
#[derive(Debug, Clone, PartialEq)]
pub enum XmpMaskKind {
    LinearGradient {
        zero_x: f32,
        zero_y: f32,
        full_x: f32,
        full_y: f32,
    },
    RadialGradient {
        top: f32,
        left: f32,
        bottom: f32,
        right: f32,
        feather: f32,
        roundness: f32,
    },
    Brush {
        radius: f32,
        feather: f32,
        points: Vec<[f32; 2]>,
    },
    Subject,
    Sky,
    Background,
    LuminanceRange {
        low: f32,
        high: f32,
        feather: f32,
    },
    ColorRange {
        target_rgb: [f32; 3],
        tolerance: f32,
    },
}

/// Boolean combine mode for a mask component inside an ACR mask group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum XmpMaskCombine {
    #[default]
    Add,
    Subtract,
    Intersect,
}

/// Single mask component inside a local adjustment group.
#[derive(Debug, Clone, PartialEq)]
pub struct XmpMaskComponent {
    pub kind: XmpMaskKind,
    pub combine: XmpMaskCombine,
    pub inverted: bool,
    pub weight: f32,
}

/// Local non-destructive Camera Raw adjustment group (`crs:MaskGroupBasedCorrections` item).
#[derive(Debug, Clone, PartialEq)]
pub struct XmpLocalMaskGroup {
    pub name: String,
    pub enabled: bool,
    pub inverted: bool,
    pub amount: f32,
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub temperature: f32,
    pub tint: f32,
    pub clarity: f32,
    pub dehaze: f32,
    pub saturation: f32,
    pub sharpness: f32,
    pub masks: Vec<XmpMaskComponent>,
}

impl Default for XmpLocalMaskGroup {
    fn default() -> Self {
        Self {
            name: "Mask 1".into(),
            enabled: true,
            inverted: false,
            amount: 1.0,
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            temperature: 0.0,
            tint: 0.0,
            clarity: 0.0,
            dehaze: 0.0,
            saturation: 0.0,
            sharpness: 0.0,
            masks: Vec::new(),
        }
    }
}

/// Complete parsed Camera Raw `.xmp` sidecar document.
#[derive(Debug, Clone)]
pub struct CameraRawXmpSidecar {
    pub params: CameraRawParams,
    pub camera_profile: String,
    pub auto_lateral_ca: bool,
    pub lens_profile_enable: bool,
    pub upright_mode: String,
    pub local_masks: Vec<XmpLocalMaskGroup>,
}

impl Default for CameraRawXmpSidecar {
    fn default() -> Self {
        Self {
            params: CameraRawParams::default(),
            camera_profile: "Russet Standard".into(),
            auto_lateral_ca: true,
            lens_profile_enable: true,
            upright_mode: "Off".into(),
            local_masks: Vec::new(),
        }
    }
}

const HSL_NAMES: [&str; 8] = [
    "Red", "Orange", "Yellow", "Green", "Aqua", "Blue", "Purple", "Magenta",
];

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn extract_attr(xml: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=\"");
    let pos = xml.find(&needle)?;
    let rest = &xml[pos + needle.len()..];
    let end = rest.find('"')?;
    Some(
        rest[..end]
            .replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

fn extract_attr_f32(xml: &str, key: &str) -> Option<f32> {
    let v = extract_attr(xml, key)?;
    v.trim().trim_start_matches('+').parse::<f32>().ok()
}

fn extract_attr_bool(xml: &str, key: &str) -> Option<bool> {
    let v = extract_attr(xml, key)?;
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// Serializes a [`CameraRawXmpSidecar`] into a standard UTF-8 Adobe XMP (`crs:*`) XML document.
pub fn write_camera_raw_xmp(sidecar: &CameraRawXmpSidecar) -> String {
    let p = &sidecar.params;
    let mut xml = String::with_capacity(4096);
    xml.push_str(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Russet Clean-Room XMP Engine\">\n\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
          <rdf:Description rdf:about=\"\"\n\
            xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n\
            crs:Version=\"16.0\"\n\
            crs:ProcessVersion=\"15.4\"\n",
    );
    xml.push_str(&format!(
        "            crs:CameraProfile=\"{}\"\n",
        xml_escape(&sidecar.camera_profile)
    ));
    xml.push_str(&format!(
        "            crs:IncrementalTemperature=\"{:.2}\"\n\
            crs:IncrementalTint=\"{:.2}\"\n\
            crs:Exposure2012=\"{:+.2}\"\n\
            crs:Contrast2012=\"{:+.0}\"\n\
            crs:Highlights2012=\"{:+.0}\"\n\
            crs:Shadows2012=\"{:+.0}\"\n\
            crs:Whites2012=\"{:+.0}\"\n\
            crs:Blacks2012=\"{:+.0}\"\n\
            crs:Texture=\"{:+.0}\"\n\
            crs:Clarity2012=\"{:+.0}\"\n\
            crs:Dehaze=\"{:+.0}\"\n\
            crs:Vibrance=\"{:+.0}\"\n\
            crs:Saturation=\"{:+.0}\"\n\
            crs:ParametricShadows=\"{:+.0}\"\n\
            crs:ParametricDarks=\"{:+.0}\"\n\
            crs:ParametricLights=\"{:+.0}\"\n\
            crs:ParametricHighlights=\"{:+.0}\"\n",
        p.temperature,
        p.tint,
        p.exposure,
        p.contrast,
        p.highlights,
        p.shadows,
        p.whites,
        p.blacks,
        p.texture,
        p.clarity,
        p.dehaze,
        p.vibrance,
        p.saturation,
        p.curve_shadows,
        p.curve_darks,
        p.curve_lights,
        p.curve_highlights,
    ));

    for (i, name) in HSL_NAMES.iter().enumerate() {
        if p.hsl_hue[i].abs() > 1e-4 {
            xml.push_str(&format!(
                "            crs:HueAdjustment{name}=\"{:+.0}\"\n",
                p.hsl_hue[i]
            ));
        }
        if p.hsl_sat[i].abs() > 1e-4 {
            xml.push_str(&format!(
                "            crs:SaturationAdjustment{name}=\"{:+.0}\"\n",
                p.hsl_sat[i]
            ));
        }
        if p.hsl_lum[i].abs() > 1e-4 {
            xml.push_str(&format!(
                "            crs:LuminanceAdjustment{name}=\"{:+.0}\"\n",
                p.hsl_lum[i]
            ));
        }
    }

    xml.push_str(&format!(
        "            crs:ColorGradeShadowHue=\"{:.1}\"\n\
            crs:ColorGradeShadowSat=\"{:.1}\"\n\
            crs:ColorGradeShadowLum=\"{:+.1}\"\n\
            crs:ColorGradeMidtoneHue=\"{:.1}\"\n\
            crs:ColorGradeMidtoneSat=\"{:.1}\"\n\
            crs:ColorGradeMidtoneLum=\"{:+.1}\"\n\
            crs:ColorGradeHighlightHue=\"{:.1}\"\n\
            crs:ColorGradeHighlightSat=\"{:.1}\"\n\
            crs:ColorGradeHighlightLum=\"{:+.1}\"\n\
            crs:ColorGradeGlobalHue=\"{:.1}\"\n\
            crs:ColorGradeGlobalSat=\"{:.1}\"\n\
            crs:ColorGradeGlobalLum=\"{:+.1}\"\n\
            crs:ColorGradeBlending=\"{:.0}\"\n\
            crs:ColorGradeBalance=\"{:+.0}\"\n\
            crs:Sharpness=\"{:.0}\"\n\
            crs:LuminanceSmoothing=\"{:.0}\"\n\
            crs:PostCropVignetteAmount=\"{:+.0}\"\n\
            crs:PostCropVignetteMidpoint=\"{:.0}\"\n\
            crs:GrainAmount=\"{:.0}\"\n\
            crs:GrainSize=\"{:.0}\"\n\
            crs:GrainFrequency=\"{:.0}\"\n\
            crs:AutoLateralCA=\"{}\"\n\
            crs:LensProfileEnable=\"{}\"\n\
            crs:UprightMode=\"{}\"\n\
            crs:HasSettings=\"True\">\n",
        p.grade_shadows.hue,
        p.grade_shadows.sat,
        p.grade_shadows.lum,
        p.grade_midtones.hue,
        p.grade_midtones.sat,
        p.grade_midtones.lum,
        p.grade_highlights.hue,
        p.grade_highlights.sat,
        p.grade_highlights.lum,
        p.grade_global.hue,
        p.grade_global.sat,
        p.grade_global.lum,
        p.grade_blending,
        p.grade_balance,
        p.sharpening,
        p.noise_reduction,
        p.vignette_amount,
        p.vignette_midpoint,
        p.grain_amount,
        p.grain_size,
        p.grain_roughness,
        if sidecar.auto_lateral_ca { 1 } else { 0 },
        if sidecar.lens_profile_enable { 1 } else { 0 },
        xml_escape(&sidecar.upright_mode),
    ));

    if !sidecar.local_masks.is_empty() {
        xml.push_str("   <crs:MaskGroupBasedCorrections>\n    <rdf:Seq>\n");
        for grp in &sidecar.local_masks {
            xml.push_str(&format!(
                "     <rdf:li>\n      <rdf:Description\n\
                 crs:What=\"Correction\"\n\
                 crs:CorrectionName=\"{}\"\n\
                 crs:CorrectionActive=\"{}\"\n\
                 crs:CorrectionInvert=\"{}\"\n\
                 crs:CorrectionAmount=\"{:.4}\"\n\
                 crs:LocalExposure2012=\"{:.4}\"\n\
                 crs:LocalContrast2012=\"{:.4}\"\n\
                 crs:LocalHighlights2012=\"{:.4}\"\n\
                 crs:LocalShadows2012=\"{:.4}\"\n\
                 crs:LocalTemperature=\"{:.4}\"\n\
                 crs:LocalTint=\"{:.4}\"\n\
                 crs:LocalClarity2012=\"{:.4}\"\n\
                 crs:LocalDehaze=\"{:.4}\"\n\
                 crs:LocalSaturation=\"{:.4}\"\n\
                 crs:LocalSharpness=\"{:.4}\">\n\
                 <crs:CorrectionMasks>\n        <rdf:Seq>\n",
                xml_escape(&grp.name),
                if grp.enabled { "true" } else { "false" },
                if grp.inverted { "true" } else { "false" },
                grp.amount,
                grp.exposure,
                grp.contrast,
                grp.highlights,
                grp.shadows,
                grp.temperature,
                grp.tint,
                grp.clarity,
                grp.dehaze,
                grp.saturation,
                grp.sharpness,
            ));
            for m in &grp.masks {
                let op = match m.combine {
                    XmpMaskCombine::Add => "add",
                    XmpMaskCombine::Subtract => "subtract",
                    XmpMaskCombine::Intersect => "intersect",
                };
                let inv = if m.inverted { "true" } else { "false" };
                match &m.kind {
                    XmpMaskKind::LinearGradient {
                        zero_x,
                        zero_y,
                        full_x,
                        full_y,
                    } => {
                        xml.push_str(&format!(
                            "         <rdf:li crs:What=\"Mask/Gradient\" crs:MaskActive=\"true\" crs:MaskBlendMode=\"{op}\" crs:MaskInverted=\"{inv}\" crs:MaskValue=\"{:.3}\" crs:ZeroX=\"{zero_x:.5}\" crs:ZeroY=\"{zero_y:.5}\" crs:FullX=\"{full_x:.5}\" crs:FullY=\"{full_y:.5}\"/>\n",
                            m.weight
                        ));
                    }
                    XmpMaskKind::RadialGradient {
                        top,
                        left,
                        bottom,
                        right,
                        feather,
                        roundness,
                    } => {
                        xml.push_str(&format!(
                            "         <rdf:li crs:What=\"Mask/CircularGradient\" crs:MaskActive=\"true\" crs:MaskBlendMode=\"{op}\" crs:MaskInverted=\"{inv}\" crs:MaskValue=\"{:.3}\" crs:Top=\"{top:.5}\" crs:Left=\"{left:.5}\" crs:Bottom=\"{bottom:.5}\" crs:Right=\"{right:.5}\" crs:Feather=\"{feather:.2}\" crs:Roundness=\"{roundness:.2}\"/>\n",
                            m.weight
                        ));
                    }
                    XmpMaskKind::Brush {
                        radius,
                        feather,
                        points,
                    } => {
                        let pts: String = points
                            .iter()
                            .map(|pt| format!("{:.4},{:.4}", pt[0], pt[1]))
                            .collect::<Vec<_>>()
                            .join(";");
                        xml.push_str(&format!(
                            "         <rdf:li crs:What=\"Mask/Paint\" crs:MaskActive=\"true\" crs:MaskBlendMode=\"{op}\" crs:MaskInverted=\"{inv}\" crs:MaskValue=\"{:.3}\" crs:Radius=\"{radius:.4}\" crs:Feather=\"{feather:.2}\" crs:Points=\"{pts}\"/>\n",
                            m.weight
                        ));
                    }
                    XmpMaskKind::Subject => {
                        xml.push_str(&format!(
                            "         <rdf:li crs:What=\"Mask/Image\" crs:MaskSubType=\"1\" crs:MaskActive=\"true\" crs:MaskBlendMode=\"{op}\" crs:MaskInverted=\"{inv}\" crs:MaskValue=\"{:.3}\"/>\n",
                            m.weight
                        ));
                    }
                    XmpMaskKind::Sky => {
                        xml.push_str(&format!(
                            "         <rdf:li crs:What=\"Mask/Image\" crs:MaskSubType=\"2\" crs:MaskActive=\"true\" crs:MaskBlendMode=\"{op}\" crs:MaskInverted=\"{inv}\" crs:MaskValue=\"{:.3}\"/>\n",
                            m.weight
                        ));
                    }
                    XmpMaskKind::Background => {
                        xml.push_str(&format!(
                            "         <rdf:li crs:What=\"Mask/Image\" crs:MaskSubType=\"3\" crs:MaskActive=\"true\" crs:MaskBlendMode=\"{op}\" crs:MaskInverted=\"{inv}\" crs:MaskValue=\"{:.3}\"/>\n",
                            m.weight
                        ));
                    }
                    XmpMaskKind::LuminanceRange { low, high, feather } => {
                        xml.push_str(&format!(
                            "         <rdf:li crs:What=\"Mask/RangeMask\" crs:RangeType=\"Luminance\" crs:MaskActive=\"true\" crs:MaskBlendMode=\"{op}\" crs:MaskInverted=\"{inv}\" crs:MaskValue=\"{:.3}\" crs:LumLow=\"{low:.4}\" crs:LumHigh=\"{high:.4}\" crs:Feather=\"{feather:.4}\"/>\n",
                            m.weight
                        ));
                    }
                    XmpMaskKind::ColorRange {
                        target_rgb,
                        tolerance,
                    } => {
                        xml.push_str(&format!(
                            "         <rdf:li crs:What=\"Mask/RangeMask\" crs:RangeType=\"Color\" crs:MaskActive=\"true\" crs:MaskBlendMode=\"{op}\" crs:MaskInverted=\"{inv}\" crs:MaskValue=\"{:.3}\" crs:ColorR=\"{:.4}\" crs:ColorG=\"{:.4}\" crs:ColorB=\"{:.4}\" crs:Tolerance=\"{tolerance:.4}\"/>\n",
                            m.weight, target_rgb[0], target_rgb[1], target_rgb[2]
                        ));
                    }
                }
            }
            xml.push_str("        </rdf:Seq>\n       </crs:CorrectionMasks>\n      </rdf:Description>\n     </rdf:li>\n");
        }
        xml.push_str("    </rdf:Seq>\n   </crs:MaskGroupBasedCorrections>\n");
    }

    xml.push_str(
        "  </rdf:Description>\n\
         </rdf:RDF>\n\
         </x:xmpmeta>\n\
         <?xpacket end=\"w\"?>\n",
    );
    xml
}

/// Parses an Adobe Camera Raw `.xmp` sidecar XML document into a [`CameraRawXmpSidecar`].
pub fn parse_camera_raw_xmp(xml: &str) -> IoResult<CameraRawXmpSidecar> {
    if !xml.contains("crs:") && !xml.contains("camera-raw-settings") {
        return Err(IoError::InvalidFormat(
            "XMP document does not contain Camera Raw crs: settings".into(),
        ));
    }

    let mut sidecar = CameraRawXmpSidecar::default();
    let p = &mut sidecar.params;

    if let Some(prof) = extract_attr(xml, "crs:CameraProfile") {
        sidecar.camera_profile = prof;
    }
    if let Some(v) = extract_attr_bool(xml, "crs:AutoLateralCA") {
        sidecar.auto_lateral_ca = v;
    }
    if let Some(v) = extract_attr_bool(xml, "crs:LensProfileEnable") {
        sidecar.lens_profile_enable = v;
    }
    if let Some(u) = extract_attr(xml, "crs:UprightMode") {
        sidecar.upright_mode = u;
    }

    if let Some(v) = extract_attr_f32(xml, "crs:IncrementalTemperature") {
        p.temperature = v;
    } else if let Some(k) = extract_attr_f32(xml, "crs:Temperature") {
        // Convert absolute Kelvin (2000..12000, neutral 5500) to relative -100..100 scale
        p.temperature = ((k - 5500.0) / 45.0).clamp(-100.0, 100.0);
    }
    if let Some(v) = extract_attr_f32(xml, "crs:IncrementalTint")
        .or_else(|| extract_attr_f32(xml, "crs:Tint"))
    {
        p.tint = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:Exposure2012")
        .or_else(|| extract_attr_f32(xml, "crs:Exposure"))
    {
        p.exposure = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:Contrast2012")
        .or_else(|| extract_attr_f32(xml, "crs:Contrast"))
    {
        p.contrast = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:Highlights2012") {
        p.highlights = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:Shadows2012") {
        p.shadows = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:Whites2012") {
        p.whites = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:Blacks2012") {
        p.blacks = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:Texture") {
        p.texture = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:Clarity2012")
        .or_else(|| extract_attr_f32(xml, "crs:Clarity"))
    {
        p.clarity = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:Dehaze") {
        p.dehaze = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:Vibrance") {
        p.vibrance = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:Saturation") {
        p.saturation = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ParametricShadows") {
        p.curve_shadows = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ParametricDarks") {
        p.curve_darks = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ParametricLights") {
        p.curve_lights = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ParametricHighlights") {
        p.curve_highlights = v;
    }

    for (i, name) in HSL_NAMES.iter().enumerate() {
        if let Some(v) = extract_attr_f32(xml, &format!("crs:HueAdjustment{name}")) {
            p.hsl_hue[i] = v;
        }
        if let Some(v) = extract_attr_f32(xml, &format!("crs:SaturationAdjustment{name}")) {
            p.hsl_sat[i] = v;
        }
        if let Some(v) = extract_attr_f32(xml, &format!("crs:LuminanceAdjustment{name}")) {
            p.hsl_lum[i] = v;
        }
    }

    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeShadowHue") {
        p.grade_shadows.hue = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeShadowSat") {
        p.grade_shadows.sat = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeShadowLum") {
        p.grade_shadows.lum = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeMidtoneHue") {
        p.grade_midtones.hue = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeMidtoneSat") {
        p.grade_midtones.sat = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeMidtoneLum") {
        p.grade_midtones.lum = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeHighlightHue") {
        p.grade_highlights.hue = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeHighlightSat") {
        p.grade_highlights.sat = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeHighlightLum") {
        p.grade_highlights.lum = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeGlobalHue") {
        p.grade_global.hue = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeGlobalSat") {
        p.grade_global.sat = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeGlobalLum") {
        p.grade_global.lum = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeBlending") {
        p.grade_blending = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:ColorGradeBalance") {
        p.grade_balance = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:Sharpness") {
        p.sharpening = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:LuminanceSmoothing") {
        p.noise_reduction = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:PostCropVignetteAmount") {
        p.vignette_amount = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:PostCropVignetteMidpoint") {
        p.vignette_midpoint = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:GrainAmount") {
        p.grain_amount = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:GrainSize") {
        p.grain_size = v;
    }
    if let Some(v) = extract_attr_f32(xml, "crs:GrainFrequency") {
        p.grain_roughness = v;
    }

    // Parse crs:MaskGroupBasedCorrections local mask groups
    if let Some(start) = xml.find("<crs:MaskGroupBasedCorrections>") {
        let end = xml[start..]
            .find("</crs:MaskGroupBasedCorrections>")
            .map(|e| start + e)
            .unwrap_or(xml.len());
        let block = &xml[start..end];
        let mut cursor = 0usize;
        while let Some(rel) = block[cursor..].find("crs:What=\"Correction\"") {
            let abs = cursor + rel;
            let next_end = block[abs..]
                .find("</rdf:Description>")
                .map(|e| abs + e)
                .unwrap_or(block.len());
            let slice = &block[abs..next_end];
            let mut grp = XmpLocalMaskGroup {
                name: extract_attr(slice, "crs:CorrectionName")
                    .unwrap_or_else(|| format!("Mask {}", sidecar.local_masks.len() + 1)),
                enabled: extract_attr_bool(slice, "crs:CorrectionActive").unwrap_or(true),
                inverted: extract_attr_bool(slice, "crs:CorrectionInvert").unwrap_or(false),
                amount: extract_attr_f32(slice, "crs:CorrectionAmount").unwrap_or(1.0),
                exposure: extract_attr_f32(slice, "crs:LocalExposure2012").unwrap_or(0.0),
                contrast: extract_attr_f32(slice, "crs:LocalContrast2012").unwrap_or(0.0),
                highlights: extract_attr_f32(slice, "crs:LocalHighlights2012").unwrap_or(0.0),
                shadows: extract_attr_f32(slice, "crs:LocalShadows2012").unwrap_or(0.0),
                temperature: extract_attr_f32(slice, "crs:LocalTemperature").unwrap_or(0.0),
                tint: extract_attr_f32(slice, "crs:LocalTint").unwrap_or(0.0),
                clarity: extract_attr_f32(slice, "crs:LocalClarity2012").unwrap_or(0.0),
                dehaze: extract_attr_f32(slice, "crs:LocalDehaze").unwrap_or(0.0),
                saturation: extract_attr_f32(slice, "crs:LocalSaturation").unwrap_or(0.0),
                sharpness: extract_attr_f32(slice, "crs:LocalSharpness").unwrap_or(0.0),
                masks: Vec::new(),
            };

            let mut mc = 0usize;
            while let Some(mrel) = slice[mc..].find("<rdf:li ") {
                let mabs = mc + mrel;
                let mend = slice[mabs..]
                    .find("/>")
                    .map(|e| mabs + e + 2)
                    .unwrap_or(slice.len());
                let tag = &slice[mabs..mend];
                let what = extract_attr(tag, "crs:What").unwrap_or_default();
                let combine = match extract_attr(tag, "crs:MaskBlendMode")
                    .unwrap_or_default()
                    .as_str()
                {
                    "subtract" => XmpMaskCombine::Subtract,
                    "intersect" => XmpMaskCombine::Intersect,
                    _ => XmpMaskCombine::Add,
                };
                let inverted = extract_attr_bool(tag, "crs:MaskInverted").unwrap_or(false);
                let weight = extract_attr_f32(tag, "crs:MaskValue").unwrap_or(1.0);

                let kind_opt = match what.as_str() {
                    "Mask/Gradient" => Some(XmpMaskKind::LinearGradient {
                        zero_x: extract_attr_f32(tag, "crs:ZeroX").unwrap_or(0.5),
                        zero_y: extract_attr_f32(tag, "crs:ZeroY").unwrap_or(0.8),
                        full_x: extract_attr_f32(tag, "crs:FullX").unwrap_or(0.5),
                        full_y: extract_attr_f32(tag, "crs:FullY").unwrap_or(0.2),
                    }),
                    "Mask/CircularGradient" => Some(XmpMaskKind::RadialGradient {
                        top: extract_attr_f32(tag, "crs:Top").unwrap_or(0.2),
                        left: extract_attr_f32(tag, "crs:Left").unwrap_or(0.2),
                        bottom: extract_attr_f32(tag, "crs:Bottom").unwrap_or(0.8),
                        right: extract_attr_f32(tag, "crs:Right").unwrap_or(0.8),
                        feather: extract_attr_f32(tag, "crs:Feather").unwrap_or(50.0),
                        roundness: extract_attr_f32(tag, "crs:Roundness").unwrap_or(0.0),
                    }),
                    "Mask/Paint" => {
                        let pts = extract_attr(tag, "crs:Points")
                            .unwrap_or_default()
                            .split(';')
                            .filter_map(|pair| {
                                let mut it = pair.split(',');
                                let x = it.next()?.parse::<f32>().ok()?;
                                let y = it.next()?.parse::<f32>().ok()?;
                                Some([x, y])
                            })
                            .collect();
                        Some(XmpMaskKind::Brush {
                            radius: extract_attr_f32(tag, "crs:Radius").unwrap_or(0.08),
                            feather: extract_attr_f32(tag, "crs:Feather").unwrap_or(50.0),
                            points: pts,
                        })
                    }
                    "Mask/Image" => match extract_attr(tag, "crs:MaskSubType")
                        .unwrap_or_default()
                        .as_str()
                    {
                        "2" => Some(XmpMaskKind::Sky),
                        "3" => Some(XmpMaskKind::Background),
                        _ => Some(XmpMaskKind::Subject),
                    },
                    "Mask/RangeMask" => {
                        if extract_attr(tag, "crs:RangeType").as_deref() == Some("Color") {
                            Some(XmpMaskKind::ColorRange {
                                target_rgb: [
                                    extract_attr_f32(tag, "crs:ColorR").unwrap_or(0.5),
                                    extract_attr_f32(tag, "crs:ColorG").unwrap_or(0.5),
                                    extract_attr_f32(tag, "crs:ColorB").unwrap_or(0.5),
                                ],
                                tolerance: extract_attr_f32(tag, "crs:Tolerance").unwrap_or(0.25),
                            })
                        } else {
                            Some(XmpMaskKind::LuminanceRange {
                                low: extract_attr_f32(tag, "crs:LumLow").unwrap_or(0.2),
                                high: extract_attr_f32(tag, "crs:LumHigh").unwrap_or(0.8),
                                feather: extract_attr_f32(tag, "crs:Feather").unwrap_or(0.1),
                            })
                        }
                    }
                    _ => None,
                };
                if let Some(kind) = kind_opt {
                    grp.masks.push(XmpMaskComponent {
                        kind,
                        combine,
                        inverted,
                        weight,
                    });
                }
                mc = mend;
            }

            sidecar.local_masks.push(grp);
            cursor = next_end;
        }
    }

    Ok(sidecar)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xmp_sidecar_full_round_trip_with_local_masks() {
        let mut sc = CameraRawXmpSidecar {
            camera_profile: "Russet Vivid".into(),
            upright_mode: "Auto".into(),
            ..Default::default()
        };
        sc.params.exposure = 1.25;
        sc.params.contrast = 18.0;
        sc.params.highlights = -45.0;
        sc.params.shadows = 32.0;
        sc.params.dehaze = 24.0;
        sc.params.hsl_sat[5] = 28.0; // Blue
        sc.local_masks.push(XmpLocalMaskGroup {
            name: "Sky Dramatic".into(),
            exposure: -0.75,
            dehaze: 35.0,
            masks: vec![
                XmpMaskComponent {
                    kind: XmpMaskKind::Sky,
                    combine: XmpMaskCombine::Add,
                    inverted: false,
                    weight: 1.0,
                },
                XmpMaskComponent {
                    kind: XmpMaskKind::LinearGradient {
                        zero_x: 0.5,
                        zero_y: 0.7,
                        full_x: 0.5,
                        full_y: 0.1,
                    },
                    combine: XmpMaskCombine::Intersect,
                    inverted: false,
                    weight: 0.9,
                },
            ],
            ..Default::default()
        });

        let xml = write_camera_raw_xmp(&sc);
        assert!(xml.contains("crs:Exposure2012=\"+1.25\""));
        assert!(xml.contains("crs:MaskGroupBasedCorrections"));
        let parsed = parse_camera_raw_xmp(&xml).expect("XMP should parse cleanly");
        assert_eq!(parsed.camera_profile, "Russet Vivid");
        assert_eq!(parsed.upright_mode, "Auto");
        assert!((parsed.params.exposure - 1.25).abs() < 1e-3);
        assert!((parsed.params.hsl_sat[5] - 28.0).abs() < 1e-3);
        assert_eq!(parsed.local_masks.len(), 1);
        assert_eq!(parsed.local_masks[0].masks.len(), 2);
        assert!((parsed.local_masks[0].exposure - (-0.75)).abs() < 1e-3);
    }
}
