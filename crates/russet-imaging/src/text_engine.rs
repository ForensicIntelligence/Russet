//! Non-destructive Typography & Text-on-a-Path rendering engine (`LayerContent::Text`).
//!
//! Uses `ttf-parser` to parse real TrueType/OpenType system fonts on macOS, Windows, and Linux
//! with full outline vectorization, multi-line alignment, tracking, leading, underline,
//! strikethrough, all 15 Photoshop Warp Text styles, and Type-on-a-Path. Includes a clean
//! built-in vector stroke fallback font so headless CI environments without OS fonts still
//! render crisp antialiased typography.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use russet_core::{
    BezierKnot, ColorEncoding, OpenTypeFeatures, PixelDepth, SubPath, Surface, TextAlignment,
    TextLayerData, TextWarp, TextWarpStyle, VectorFill, VectorPath, VectorShapeData, VectorStroke,
};
use ttf_parser::{Face, GlyphId, OutlineBuilder};
use unicode_bidi::{BidiInfo, Level};

use crate::vector_engine::render_vector_shape;

type FontCacheMap = HashMap<String, Option<Arc<Vec<u8>>>>;

/// Cached system font bytes indexed by lowercase family name + style key.
fn font_cache() -> &'static Mutex<FontCacheMap> {
    static CACHE: OnceLock<Mutex<FontCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Returns a sorted list of discovered font family names available on this OS.
pub fn discover_system_fonts() -> Vec<String> {
    let mut names = vec![
        "Helvetica".to_string(),
        "Arial".to_string(),
        "Georgia".to_string(),
        "Times New Roman".to_string(),
        "Courier New".to_string(),
        "Avenir".to_string(),
        "Futura".to_string(),
        "Menlo".to_string(),
        "Impact".to_string(),
    ];
    for dir in system_font_dirs() {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for entry in rd.flatten() {
                let p = entry.path();
                if matches!(
                    p.extension()
                        .and_then(|e| e.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .as_deref(),
                    Some("ttf" | "otf" | "ttc")
                ) {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        let clean = stem.replace('-', " ");
                        if !names.iter().any(|n| n.eq_ignore_ascii_case(&clean)) {
                            names.push(clean);
                        }
                    }
                }
            }
        }
    }
    names.sort();
    names.truncate(120);
    names
}

fn system_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/System/Library/Fonts/Supplemental"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(PathBuf::from(home).join("Library/Fonts"));
        }
    }
    #[cfg(target_os = "windows")]
    {
        dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/share/fonts/truetype/dejavu"));
        dirs.push(PathBuf::from("/usr/share/fonts/truetype/liberation"));
        dirs.push(PathBuf::from("/usr/share/fonts/TTF"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(PathBuf::from(home).join(".local/share/fonts"));
        }
    }
    dirs
}

fn find_font_file(family: &str, bold: bool, italic: bool) -> Option<PathBuf> {
    let fam_low = family.trim().to_ascii_lowercase();
    let aliases: Vec<String> = match fam_low.as_str() {
        "" | "helvetica" | "helvetica neue" | "sans-serif" => vec![
            "helvetica".into(),
            "helveticaneue".into(),
            "arial".into(),
            "dejavusans".into(),
            "liberationsans".into(),
            "sfns".into(),
        ],
        "times" | "times new roman" | "serif" => vec![
            "times new roman".into(),
            "times".into(),
            "georgia".into(),
            "dejavuserif".into(),
            "liberationserif".into(),
        ],
        "courier" | "courier new" | "monospace" | "menlo" => vec![
            "menlo".into(),
            "courier new".into(),
            "courier".into(),
            "dejavusansmono".into(),
            "liberationmono".into(),
        ],
        other => vec![other.to_string(), "arial".into(), "dejavusans".into()],
    };

    let mut best: Option<(i32, PathBuf)> = None;
    let dirs = system_font_dirs();

    fn visit_dir(
        dir: &Path,
        depth: usize,
        aliases: &[String],
        bold: bool,
        italic: bool,
        best: &mut Option<(i32, PathBuf)>,
    ) {
        if depth > 2 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit_dir(&path, depth + 1, aliases, bold, italic, best);
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase());
            if !matches!(ext.as_deref(), Some("ttf" | "otf" | "ttc")) {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let mut score = 0i32;
            for (idx, alias) in aliases.iter().enumerate() {
                if stem == *alias {
                    score = score.max(100 - (idx as i32) * 10);
                } else if stem.contains(alias.as_str()) {
                    score = score.max(60 - (idx as i32) * 8);
                }
            }
            if score == 0 {
                // Any readable fallback font gets a low baseline score so we always find a real TTF if installed.
                score = 5;
            }
            let is_bold = stem.contains("bold");
            let is_italic = stem.contains("italic") || stem.contains("oblique");
            if is_bold == bold {
                score += 12;
            }
            if is_italic == italic {
                score += 12;
            }
            if matches!(ext.as_deref(), Some("ttf" | "otf")) {
                score += 4;
            }
            if best.as_ref().is_none_or(|(b, _)| score > *b) {
                *best = Some((score, path));
            }
        }
    }

    for dir in &dirs {
        visit_dir(dir, 0, &aliases, bold, italic, &mut best);
    }
    best.map(|(_, p)| p)
}

fn load_font_bytes(family: &str, bold: bool, italic: bool) -> Option<Arc<Vec<u8>>> {
    let key = format!("{}|{}|{}", family.to_ascii_lowercase(), bold, italic);
    if let Ok(guard) = font_cache().lock() {
        if let Some(cached) = guard.get(&key) {
            return cached.clone();
        }
    }
    let loaded = find_font_file(family, bold, italic)
        .and_then(|p| std::fs::read(p).ok())
        .filter(|bytes| Face::parse(bytes, 0).is_ok())
        .map(Arc::new);
    if let Ok(mut guard) = font_cache().lock() {
        guard.insert(key, loaded.clone());
    }
    loaded
}

/// Converts `ttf-parser` glyph contours into `russet_core::VectorPath` cubic Bézier subpaths.
struct GlyphPathBuilder {
    subpaths: Vec<SubPath>,
    current: Vec<BezierKnot>,
    pen: [f32; 2],
    scale_x: f32,
    scale_y: f32,
    ox: f32,
    oy: f32,
    oblique: f32,
}

impl GlyphPathBuilder {
    fn map(&self, x: f32, y: f32) -> [f32; 2] {
        let sx = x * self.scale_x;
        let sy = -y * self.scale_y;
        [self.ox + sx - sy * self.oblique, self.oy + sy]
    }
}

impl OutlineBuilder for GlyphPathBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        if self.current.len() >= 2 {
            let knots = std::mem::take(&mut self.current);
            self.subpaths.push(SubPath::new(knots, true));
        } else {
            self.current.clear();
        }
        let p = self.map(x, y);
        self.pen = p;
        self.current.push(BezierKnot::corner(p[0], p[1]));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.map(x, y);
        self.pen = p;
        self.current.push(BezierKnot::corner(p[0], p[1]));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        // Exact degree elevation from quadratic (p0, q1, p3) to cubic (p0, c1, c2, p3).
        let p0 = self.pen;
        let q1 = self.map(x1, y1);
        let p3 = self.map(x, y);
        let c1 = [
            p0[0] + (2.0 / 3.0) * (q1[0] - p0[0]),
            p0[1] + (2.0 / 3.0) * (q1[1] - p0[1]),
        ];
        let c2 = [
            p3[0] + (2.0 / 3.0) * (q1[0] - p3[0]),
            p3[1] + (2.0 / 3.0) * (q1[1] - p3[1]),
        ];
        if let Some(last) = self.current.last_mut() {
            last.handle_out = c1;
        }
        self.current.push(BezierKnot::smooth(p3, c2, p3));
        self.pen = p3;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let c1 = self.map(x1, y1);
        let c2 = self.map(x2, y2);
        let p3 = self.map(x, y);
        if let Some(last) = self.current.last_mut() {
            last.handle_out = c1;
        }
        self.current.push(BezierKnot::smooth(p3, c2, p3));
        self.pen = p3;
    }

    fn close(&mut self) {
        if self.current.len() >= 2 {
            let knots = std::mem::take(&mut self.current);
            self.subpaths.push(SubPath::new(knots, true));
        } else {
            self.current.clear();
        }
    }
}

/// Applies one of Photoshop's 15 non-destructive Warp Text envelopes to a canvas point.
pub fn warp_point(pt: [f32; 2], bounds: [f32; 4], warp: &TextWarp) -> [f32; 2] {
    if warp.style == TextWarpStyle::None || bounds[2] < 1e-3 || bounds[3] < 1e-3 {
        return pt;
    }
    let bend = (warp.bend / 100.0).clamp(-1.0, 1.0);
    let h_dist = (warp.horizontal_distortion / 100.0).clamp(-1.0, 1.0);
    let v_dist = (warp.vertical_distortion / 100.0).clamp(-1.0, 1.0);

    let cx = bounds[0] + bounds[2] * 0.5;
    let cy = bounds[1] + bounds[3] * 0.5;
    let hw = (bounds[2] * 0.5).max(1.0);
    let hh = (bounds[3] * 0.5).max(1.0);

    let mut u = (pt[0] - cx) / hw; // -1..=1
    let mut v = (pt[1] - cy) / hh; // -1..=1

    // Horizontal & vertical perspective distortions.
    u *= 1.0 + v_dist * 0.35 * v;
    v *= 1.0 + h_dist * 0.35 * u;

    let (nu, nv) = match warp.style {
        TextWarpStyle::None => (u, v),
        TextWarpStyle::Arc => {
            let angle = u * bend * std::f32::consts::FRAC_PI_2;
            let rad = 2.0 - v * 0.45;
            if bend.abs() < 1e-4 {
                (u, v)
            } else {
                (
                    angle.sin() * rad / (bend * std::f32::consts::FRAC_PI_2).sin().max(0.25),
                    v - (1.0 - angle.cos()) * 1.4 * bend.signum(),
                )
            }
        }
        TextWarpStyle::ArcLower => (u, v + (1.0 - u * u) * bend * 0.6 * ((v + 1.0) * 0.5)),
        TextWarpStyle::ArcUpper => (u, v - (1.0 - u * u) * bend * 0.6 * ((1.0 - v) * 0.5)),
        TextWarpStyle::Arch => (u, v - (1.0 - u * u) * bend * 0.75),
        TextWarpStyle::Bulge => (u, v * (1.0 + (1.0 - u * u) * bend * 0.65)),
        TextWarpStyle::ShellLower => (u, v + (1.0 - u * u) * bend * 0.85 * ((v + 1.0) * 0.5)),
        TextWarpStyle::ShellUpper => (u, v - (1.0 - u * u) * bend * 0.85 * ((1.0 - v) * 0.5)),
        TextWarpStyle::Flag => (u, v + (u * std::f32::consts::PI).sin() * bend * 0.55),
        TextWarpStyle::Wave => (
            u + (v * std::f32::consts::PI).sin() * bend * 0.15,
            v + (u * std::f32::consts::PI).sin() * bend * 0.45,
        ),
        TextWarpStyle::Fish => (
            u,
            v * (1.0 + ((u * std::f32::consts::PI).sin()) * bend * 0.5),
        ),
        TextWarpStyle::Rise => (u, v - u * bend * 0.55),
        TextWarpStyle::Fisheye => {
            let r2 = (u * u + v * v).min(2.0);
            let k = 1.0 + bend * 0.45 * (1.0 - r2 * 0.5);
            (u * k, v * k)
        }
        TextWarpStyle::Inflate => {
            let k = 1.0 + bend * 0.55 * (1.0 - u * u).max(0.0);
            (u, v * k)
        }
        TextWarpStyle::Squeeze => {
            let kx = 1.0 - bend * 0.35 * (1.0 - v * v).max(0.0);
            let ky = 1.0 + bend * 0.35 * (1.0 - u * u).max(0.0);
            (u * kx, v * ky)
        }
        TextWarpStyle::Twist => {
            let r = u.hypot(v);
            let ang = bend * 1.2 * (1.0 - r * 0.4).max(0.0);
            let (s, c) = ang.sin_cos();
            (u * c - v * s, u * s + v * c)
        }
    };

    [cx + nu * hw, cy + nv * hh]
}

fn apply_warp_to_path(path: &mut VectorPath, warp: &TextWarp) {
    if warp.style == TextWarpStyle::None {
        return;
    }
    let bounds = path.bounds();
    for sp in &mut path.subpaths {
        for k in &mut sp.knots {
            k.anchor = warp_point(k.anchor, bounds, warp);
            k.handle_in = warp_point(k.handle_in, bounds, warp);
            k.handle_out = warp_point(k.handle_out, bounds, warp);
        }
    }
}

/// Evaluates position and unit tangent at arc-length distance `s` along a polyline (`Type on a Path`).
fn sample_polyline(pts: &[[f32; 2]], s: f32) -> ([f32; 2], [f32; 2]) {
    if pts.len() < 2 {
        return (pts.first().copied().unwrap_or([0.0, 0.0]), [1.0, 0.0]);
    }
    let mut rem = s.max(0.0);
    for w in pts.windows(2) {
        let dx = w[1][0] - w[0][0];
        let dy = w[1][1] - w[0][1];
        let seg = dx.hypot(dy);
        if seg > 1e-4 {
            if rem <= seg {
                let t = rem / seg;
                return ([w[0][0] + dx * t, w[0][1] + dy * t], [dx / seg, dy / seg]);
            }
            rem -= seg;
        }
    }
    let last = pts[pts.len() - 1];
    let prev = pts[pts.len() - 2];
    let dx = last[0] - prev[0];
    let dy = last[1] - prev[1];
    let seg = dx.hypot(dy).max(1e-4);
    (
        [last[0] + (dx / seg) * rem, last[1] + (dy / seg) * rem],
        [dx / seg, dy / seg],
    )
}

/// Builds HarfBuzz (`rustybuzz`) OpenType feature list from Photoshop's 20 OpenType flags.
pub fn build_rustybuzz_features(ot: &OpenTypeFeatures) -> Vec<rustybuzz::Feature> {
    let flags: [([u8; 4], bool); 21] = [
        (*b"kern", true),
        (*b"liga", ot.standard_ligatures),
        (*b"calt", ot.contextual_alternates),
        (*b"dlig", ot.discretionary_ligatures),
        (*b"swsh", ot.swash),
        (*b"onum", ot.oldstyle),
        (*b"salt", ot.stylistic_alternates),
        (*b"titl", ot.titling_alternates),
        (*b"ornm", ot.ornaments),
        (*b"ordn", ot.ordinals),
        (*b"frac", ot.fractions),
        (*b"jalt", ot.justification_alternates),
        (*b"jp78", ot.japanese_78),
        (*b"expt", ot.japanese_expert),
        (*b"trad", ot.japanese_traditional),
        (*b"palt", ot.proportional_metrics),
        (*b"hkna", ot.kana),
        (*b"ital", ot.roman_italics),
        (*b"smcp", ot.small_caps),
        (*b"sups", ot.superscript),
        (*b"subs", ot.subscript),
    ];
    flags
        .into_iter()
        .map(|(tag, on)| {
            rustybuzz::Feature::new(
                rustybuzz::ttf_parser::Tag::from_bytes(&tag),
                u32::from(on),
                ..,
            )
        })
        .collect()
}

/// Shaped glyph output produced by Unicode BiDi + `rustybuzz` HarfBuzz GSUB/GPOS shaping.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapedGlyph {
    pub glyph_id: u16,
    pub x_advance: f32,
    pub y_advance: f32,
    pub x_offset: f32,
    pub y_offset: f32,
    pub cluster: u32,
    pub is_space: bool,
    pub rtl: bool,
}

/// Applies text preprocessing (case, digit localization, kashidas) before HarfBuzz shaping.
fn preprocess_text_for_shaping(text_data: &TextLayerData) -> String {
    let mut s = if text_data.all_caps {
        text_data.text.to_uppercase()
    } else {
        text_data.text.clone()
    };
    match text_data.language.digit_style {
        2 => {
            s = s
                .chars()
                .map(|c| match c {
                    '0'..='9' => char::from_u32(0x0660 + (c as u32 - '0' as u32)).unwrap_or(c),
                    _ => c,
                })
                .collect();
        }
        3 => {
            s = s
                .chars()
                .map(|c| match c {
                    '0'..='9' => char::from_u32(0x06F0 + (c as u32 - '0' as u32)).unwrap_or(c),
                    _ => c,
                })
                .collect();
        }
        _ => {}
    }
    if text_data.language.kashidas {
        let chars: Vec<char> = s.chars().collect();
        let mut out = String::with_capacity(s.len() + 8);
        for (idx, &ch) in chars.iter().enumerate() {
            out.push(ch);
            if ('\u{0621}'..='\u{064A}').contains(&ch)
                && idx + 1 < chars.len()
                && ('\u{0621}'..='\u{064A}').contains(&chars[idx + 1])
            {
                out.push('\u{0640}');
            }
        }
        s = out;
    }
    s
}

/// Shapes a single logical line with UAX #9 Unicode BiDi visual run reordering + `rustybuzz` HarfBuzz
/// GSUB/GPOS shaping (real OpenType ligatures, kerning, diacritics, Arabic/Hebrew RTL, Indic & CJK).
pub fn shape_line_rustybuzz(
    line: &str,
    font_bytes: &[u8],
    text_data: &TextLayerData,
    scale_x: f32,
    scale_y: f32,
    tracking_px: f32,
) -> Option<Vec<ShapedGlyph>> {
    let rb_face = rustybuzz::Face::from_slice(font_bytes, 0)?;
    let features = build_rustybuzz_features(&text_data.opentype);
    let default_level = if text_data.language.rtl {
        Some(Level::rtl())
    } else {
        None
    };
    let bidi = BidiInfo::new(line, default_level);
    let mut shaped = Vec::new();
    if bidi.paragraphs.is_empty() {
        return Some(shaped);
    }
    for para in &bidi.paragraphs {
        let range = para.range.clone();
        let (levels, runs) = bidi.visual_runs(para, range);
        for run in runs {
            let run_str = &line[run.clone()];
            if run_str.is_empty() {
                continue;
            }
            let is_rtl = levels[run.start].is_rtl();
            let mut buf = rustybuzz::UnicodeBuffer::new();
            buf.push_str(run_str);
            buf.set_direction(if is_rtl {
                rustybuzz::Direction::RightToLeft
            } else {
                rustybuzz::Direction::LeftToRight
            });
            let gb = rustybuzz::shape(&rb_face, &features, buf);
            for (info, pos) in gb.glyph_infos().iter().zip(gb.glyph_positions().iter()) {
                let cluster_byte = info.cluster as usize;
                let ch = run_str.get(cluster_byte..).and_then(|s| s.chars().next());
                shaped.push(ShapedGlyph {
                    glyph_id: info.glyph_id as u16,
                    x_advance: (pos.x_advance as f32) * scale_x + tracking_px,
                    y_advance: (pos.y_advance as f32) * scale_y,
                    x_offset: (pos.x_offset as f32) * scale_x,
                    y_offset: (pos.y_offset as f32) * scale_y,
                    cluster: run.start as u32 + info.cluster,
                    is_space: ch == Some(' '),
                    rtl: is_rtl,
                });
            }
        }
    }
    Some(shaped)
}

/// Applies OpenType ligatures, fractions, digits, RTL, and Kashidas shaping transforms for fallback stroke font.
fn shape_text_for_opentype(text_data: &TextLayerData) -> String {
    let mut s = if text_data.all_caps {
        text_data.text.to_uppercase()
    } else {
        text_data.text.clone()
    };
    let ot = &text_data.opentype;
    if ot.fractions {
        s = s
            .replace("1/2", "½")
            .replace("1/4", "¼")
            .replace("3/4", "¾")
            .replace("1/3", "⅓")
            .replace("2/3", "⅔")
            .replace("1/8", "⅛")
            .replace("3/8", "⅜")
            .replace("5/8", "⅝")
            .replace("7/8", "⅞");
    }
    if ot.ordinals {
        s = s
            .replace("1st", "1ˢᵗ")
            .replace("2nd", "2ⁿᵈ")
            .replace("3rd", "3ʳᵈ");
    }
    if ot.standard_ligatures {
        s = s
            .replace("ffi", "\u{FB03}")
            .replace("ffl", "\u{FB04}")
            .replace("fi", "\u{FB01}")
            .replace("fl", "\u{FB02}")
            .replace("ff", "\u{FB00}");
    }
    if ot.discretionary_ligatures {
        s = s.replace("st", "\u{FB06}");
    }
    // Complex script digit localization (Hindi / Farsi).
    match text_data.language.digit_style {
        2 => {
            s = s
                .chars()
                .map(|c| match c {
                    '0'..='9' => char::from_u32(0x0660 + (c as u32 - '0' as u32)).unwrap_or(c),
                    _ => c,
                })
                .collect();
        }
        3 => {
            s = s
                .chars()
                .map(|c| match c {
                    '0'..='9' => char::from_u32(0x06F0 + (c as u32 - '0' as u32)).unwrap_or(c),
                    _ => c,
                })
                .collect();
        }
        _ => {}
    }
    if text_data.language.kashidas {
        // Insert Arabic tatweel elongation between connected Arabic letters.
        let chars: Vec<char> = s.chars().collect();
        let mut out = String::with_capacity(s.len() + 8);
        for (idx, &ch) in chars.iter().enumerate() {
            out.push(ch);
            if ('\u{0621}'..='\u{064A}').contains(&ch)
                && idx + 1 < chars.len()
                && ('\u{0621}'..='\u{064A}').contains(&chars[idx + 1])
            {
                out.push('\u{0640}');
            }
        }
        s = out;
    }
    if text_data.language.rtl {
        s = s
            .split('\n')
            .map(|line| line.chars().rev().collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
    }
    s
}

/// Converts a `TextLayerData` into a live editable `VectorPath` (also powers `Type > Convert to Shape`!).
pub fn text_to_vector_path(text_data: &TextLayerData) -> (VectorPath, bool) {
    let raw_text = shape_text_for_opentype(text_data);
    if raw_text.is_empty() {
        return (VectorPath::empty(), false);
    }

    let base_font_size = text_data.font_size_pt.max(2.0);
    let font_size = if text_data.opentype.superscript || text_data.opentype.subscript {
        (base_font_size * 0.65).max(2.0)
    } else {
        base_font_size
    };
    let script_baseline_shift = if text_data.opentype.superscript {
        base_font_size * 0.32
    } else if text_data.opentype.subscript {
        -base_font_size * 0.18
    } else {
        0.0
    };
    let effective_baseline = text_data.baseline_shift + script_baseline_shift;
    let line_height = text_data
        .leading
        .unwrap_or(font_size * 1.25)
        .max(font_size * 0.5);
    let tracking_px = (text_data.tracking / 1000.0) * font_size;

    if let Some(font_bytes) =
        load_font_bytes(&text_data.font_family, text_data.bold, text_data.italic)
    {
        if let Ok(face) = Face::parse(&font_bytes, 0) {
            let upem = face.units_per_em().max(1) as f32;
            let scale_x = (font_size / upem) * text_data.horizontal_scale.clamp(0.1, 10.0);
            let scale_y = (font_size / upem) * text_data.vertical_scale.clamp(0.1, 10.0);
            let oblique = if text_data.italic { 0.2 } else { 0.0 };

            let measure_char = |ch: char| -> f32 {
                let adv = face
                    .glyph_index(ch)
                    .and_then(|gid| face.glyph_hor_advance(gid))
                    .unwrap_or((upem * 0.5) as u16) as f32;
                adv * scale_x + tracking_px
            };

            let shaped_input = preprocess_text_for_shaping(text_data);
            // Wrap lines if Area Text (`box_size: Some([w, _])`) is configured.
            let lines = layout_lines(
                &shaped_input,
                text_data.box_size.map(|b| b[0]),
                &measure_char,
            );

            let mut out = VectorPath::empty();

            // Type-on-a-Path layout mode (HarfBuzz-shaped glyph IDs + advances).
            if let Some(path_pts) = &text_data.path_points {
                if path_pts.len() >= 2 {
                    let flat_line = shaped_input.replace('\n', " ");
                    let glyphs = shape_line_rustybuzz(
                        &flat_line,
                        &font_bytes,
                        text_data,
                        scale_x,
                        scale_y,
                        tracking_px,
                    )
                    .unwrap_or_default();
                    let mut dist = 0.0f32;
                    for g in glyphs {
                        let adv = g.x_advance;
                        let (pos, tang) = sample_polyline(path_pts, dist + adv * 0.5);
                        let mut builder = GlyphPathBuilder {
                            subpaths: Vec::new(),
                            current: Vec::new(),
                            pen: [0.0, 0.0],
                            scale_x,
                            scale_y,
                            ox: -adv * 0.5 + g.x_offset,
                            oy: -effective_baseline - g.y_offset,
                            oblique,
                        };
                        face.outline_glyph(GlyphId(g.glyph_id), &mut builder);
                        let (cos_a, sin_a) = (tang[0], tang[1]);
                        for mut sp in builder.subpaths {
                            for k in &mut sp.knots {
                                for p in [&mut k.anchor, &mut k.handle_in, &mut k.handle_out] {
                                    let rx = p[0] * cos_a - p[1] * sin_a + pos[0];
                                    let ry = p[0] * sin_a + p[1] * cos_a + pos[1];
                                    *p = [rx, ry];
                                }
                            }
                            out.subpaths.push(sp);
                        }
                        dist += adv;
                    }
                    return (out, true);
                }
            }

            let shaped_lines: Vec<Vec<ShapedGlyph>> = lines
                .iter()
                .map(|line| {
                    shape_line_rustybuzz(
                        line,
                        &font_bytes,
                        text_data,
                        scale_x,
                        scale_y,
                        tracking_px,
                    )
                    .unwrap_or_default()
                })
                .collect();

            let box_w = text_data.box_size.map(|b| b[0]).unwrap_or_else(|| {
                shaped_lines
                    .iter()
                    .map(|gs| gs.iter().map(|g| g.x_advance).sum::<f32>())
                    .fold(0.0f32, f32::max)
            });

            let vertical_mode = text_data.language.vertical_orientation;
            for (line_idx, line) in lines.iter().enumerate() {
                let glyphs = &shaped_lines[line_idx];
                let line_w: f32 = if vertical_mode {
                    line.chars().map(&measure_char).sum()
                } else {
                    glyphs.iter().map(|g| g.x_advance).sum()
                };
                let start_x = match text_data.alignment {
                    TextAlignment::Left | TextAlignment::Justify => text_data.position[0],
                    TextAlignment::Center => text_data.position[0] + (box_w - line_w) * 0.5,
                    TextAlignment::Right => text_data.position[0] + (box_w - line_w),
                };
                let baseline_y =
                    text_data.position[1] + font_size * 0.85 + (line_idx as f32) * line_height
                        - effective_baseline;

                let extra_space = if text_data.alignment == TextAlignment::Justify
                    && line_idx + 1 < lines.len()
                    && box_w > line_w
                {
                    let spaces = glyphs.iter().filter(|g| g.is_space).count();
                    if spaces > 0 {
                        (box_w - line_w) / spaces as f32
                    } else {
                        0.0
                    }
                } else {
                    0.0
                };

                let mut pen_x = start_x;
                let mut pen_y = baseline_y;
                if vertical_mode {
                    let mut prev_was_tcy = false;
                    for ch in line.chars() {
                        let (render_ch, small_cap_scale) =
                            if text_data.opentype.small_caps && ch.is_ascii_lowercase() {
                                (ch.to_ascii_uppercase(), 0.78f32)
                            } else {
                                (ch, 1.0f32)
                            };
                        let use_tcy = text_data.language.tate_chu_yoko && ch.is_ascii_digit();
                        let glyph_x = if use_tcy && prev_was_tcy {
                            pen_x + font_size * 0.45
                        } else {
                            start_x
                        };
                        let glyph_y = if use_tcy && prev_was_tcy {
                            pen_y - font_size * 1.05
                        } else {
                            pen_y
                        };
                        if let Some(gid) =
                            face.glyph_index(render_ch).or_else(|| face.glyph_index(ch))
                        {
                            let mut builder = GlyphPathBuilder {
                                subpaths: Vec::new(),
                                current: Vec::new(),
                                pen: [0.0, 0.0],
                                scale_x: scale_x * small_cap_scale,
                                scale_y: scale_y * small_cap_scale,
                                ox: glyph_x,
                                oy: glyph_y,
                                oblique: if text_data.opentype.roman_italics
                                    && ch.is_ascii_alphabetic()
                                {
                                    oblique.max(0.2)
                                } else {
                                    oblique
                                },
                            };
                            face.outline_glyph(gid, &mut builder);
                            out.subpaths.extend(builder.subpaths);
                        }
                        if use_tcy && prev_was_tcy {
                            prev_was_tcy = false;
                        } else {
                            pen_y += font_size * 1.05;
                            prev_was_tcy = use_tcy;
                        }
                    }
                } else {
                    for g in glyphs {
                        let mut builder = GlyphPathBuilder {
                            subpaths: Vec::new(),
                            current: Vec::new(),
                            pen: [0.0, 0.0],
                            scale_x,
                            scale_y,
                            ox: pen_x + g.x_offset,
                            oy: baseline_y - g.y_offset,
                            oblique,
                        };
                        face.outline_glyph(GlyphId(g.glyph_id), &mut builder);
                        out.subpaths.extend(builder.subpaths);
                        pen_x += g.x_advance + if g.is_space { extra_space } else { 0.0 };
                    }
                }

                // Underline & Strikethrough bars.
                let bar_h = (font_size * 0.07).max(1.2);
                if text_data.underline && pen_x > start_x {
                    out.subpaths.extend(
                        VectorPath::rect(
                            start_x,
                            baseline_y + font_size * 0.12,
                            pen_x - start_x,
                            bar_h,
                        )
                        .subpaths,
                    );
                }
                if text_data.strikethrough && pen_x > start_x {
                    out.subpaths.extend(
                        VectorPath::rect(
                            start_x,
                            baseline_y - font_size * 0.30,
                            pen_x - start_x,
                            bar_h,
                        )
                        .subpaths,
                    );
                }
            }

            apply_warp_to_path(&mut out, &text_data.warp);
            return (out, true);
        }
    }

    // Fallback geometric vector stroke font (works identically even on headless Linux CI without TTF files).
    let mut fallback = build_fallback_stroke_path(&raw_text, text_data);
    apply_warp_to_path(&mut fallback, &text_data.warp);
    (fallback, false)
}

fn layout_lines(
    text: &str,
    max_width: Option<f32>,
    measure_char: &dyn Fn(char) -> f32,
) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in text.split('\n') {
        let Some(limit) = max_width else {
            out.push(raw_line.to_string());
            continue;
        };
        if limit <= 1.0 || raw_line.is_empty() {
            out.push(raw_line.to_string());
            continue;
        }
        let mut current = String::new();
        let mut cur_w = 0.0f32;
        for word in raw_line.split_inclusive(' ') {
            let ww: f32 = word.chars().map(measure_char).sum();
            if !current.is_empty() && cur_w + ww > limit {
                out.push(current.trim_end().to_string());
                current.clear();
                cur_w = 0.0;
            }
            current.push_str(word);
            cur_w += ww;
        }
        out.push(current);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// Deterministic Hershey-inspired vector stroke fallback for printable ASCII characters.
fn fallback_glyph_segments(ch: char) -> &'static [([f32; 2], [f32; 2])] {
    match ch.to_ascii_uppercase() {
        'A' => &[
            ([0.0, 1.0], [0.5, 0.0]),
            ([0.5, 0.0], [1.0, 1.0]),
            ([0.2, 0.65], [0.8, 0.65]),
        ],
        'B' => &[
            ([0.0, 0.0], [0.0, 1.0]),
            ([0.0, 0.0], [0.75, 0.0]),
            ([0.75, 0.0], [0.9, 0.25]),
            ([0.9, 0.25], [0.75, 0.5]),
            ([0.0, 0.5], [0.75, 0.5]),
            ([0.75, 0.5], [0.95, 0.75]),
            ([0.95, 0.75], [0.75, 1.0]),
            ([0.0, 1.0], [0.75, 1.0]),
        ],
        'C' => &[
            ([0.95, 0.2], [0.65, 0.0]),
            ([0.65, 0.0], [0.25, 0.0]),
            ([0.25, 0.0], [0.0, 0.3]),
            ([0.0, 0.3], [0.0, 0.7]),
            ([0.0, 0.7], [0.25, 1.0]),
            ([0.25, 1.0], [0.65, 1.0]),
            ([0.65, 1.0], [0.95, 0.8]),
        ],
        'D' => &[
            ([0.0, 0.0], [0.0, 1.0]),
            ([0.0, 0.0], [0.65, 0.0]),
            ([0.65, 0.0], [0.95, 0.3]),
            ([0.95, 0.3], [0.95, 0.7]),
            ([0.95, 0.7], [0.65, 1.0]),
            ([0.0, 1.0], [0.65, 1.0]),
        ],
        'E' => &[
            ([0.0, 0.0], [0.0, 1.0]),
            ([0.0, 0.0], [0.9, 0.0]),
            ([0.0, 0.5], [0.75, 0.5]),
            ([0.0, 1.0], [0.9, 1.0]),
        ],
        'F' => &[
            ([0.0, 0.0], [0.0, 1.0]),
            ([0.0, 0.0], [0.9, 0.0]),
            ([0.0, 0.5], [0.75, 0.5]),
        ],
        'G' => &[
            ([0.95, 0.2], [0.6, 0.0]),
            ([0.6, 0.0], [0.2, 0.0]),
            ([0.2, 0.0], [0.0, 0.3]),
            ([0.0, 0.3], [0.0, 0.7]),
            ([0.0, 0.7], [0.2, 1.0]),
            ([0.2, 1.0], [0.9, 1.0]),
            ([0.9, 1.0], [0.9, 0.55]),
            ([0.5, 0.55], [0.9, 0.55]),
        ],
        'H' => &[
            ([0.0, 0.0], [0.0, 1.0]),
            ([1.0, 0.0], [1.0, 1.0]),
            ([0.0, 0.5], [1.0, 0.5]),
        ],
        'I' => &[
            ([0.2, 0.0], [0.8, 0.0]),
            ([0.5, 0.0], [0.5, 1.0]),
            ([0.2, 1.0], [0.8, 1.0]),
        ],
        'J' => &[
            ([0.8, 0.0], [0.8, 0.75]),
            ([0.8, 0.75], [0.55, 1.0]),
            ([0.55, 1.0], [0.2, 1.0]),
            ([0.2, 1.0], [0.0, 0.75]),
        ],
        'K' => &[
            ([0.0, 0.0], [0.0, 1.0]),
            ([0.95, 0.0], [0.0, 0.55]),
            ([0.3, 0.38], [0.95, 1.0]),
        ],
        'L' => &[([0.0, 0.0], [0.0, 1.0]), ([0.0, 1.0], [0.9, 1.0])],
        'M' => &[
            ([0.0, 1.0], [0.0, 0.0]),
            ([0.0, 0.0], [0.5, 0.6]),
            ([0.5, 0.6], [1.0, 0.0]),
            ([1.0, 0.0], [1.0, 1.0]),
        ],
        'N' => &[
            ([0.0, 1.0], [0.0, 0.0]),
            ([0.0, 0.0], [1.0, 1.0]),
            ([1.0, 1.0], [1.0, 0.0]),
        ],
        'O' | '0' => &[
            ([0.25, 0.0], [0.75, 0.0]),
            ([0.75, 0.0], [1.0, 0.3]),
            ([1.0, 0.3], [1.0, 0.7]),
            ([1.0, 0.7], [0.75, 1.0]),
            ([0.75, 1.0], [0.25, 1.0]),
            ([0.25, 1.0], [0.0, 0.7]),
            ([0.0, 0.7], [0.0, 0.3]),
            ([0.0, 0.3], [0.25, 0.0]),
        ],
        'P' => &[
            ([0.0, 0.0], [0.0, 1.0]),
            ([0.0, 0.0], [0.75, 0.0]),
            ([0.75, 0.0], [0.95, 0.25]),
            ([0.95, 0.25], [0.75, 0.55]),
            ([0.0, 0.55], [0.75, 0.55]),
        ],
        'Q' => &[
            ([0.25, 0.0], [0.75, 0.0]),
            ([0.75, 0.0], [1.0, 0.3]),
            ([1.0, 0.3], [1.0, 0.7]),
            ([1.0, 0.7], [0.75, 1.0]),
            ([0.75, 1.0], [0.25, 1.0]),
            ([0.25, 1.0], [0.0, 0.7]),
            ([0.0, 0.7], [0.0, 0.3]),
            ([0.0, 0.3], [0.25, 0.0]),
            ([0.6, 0.65], [1.0, 1.0]),
        ],
        'R' => &[
            ([0.0, 0.0], [0.0, 1.0]),
            ([0.0, 0.0], [0.75, 0.0]),
            ([0.75, 0.0], [0.95, 0.25]),
            ([0.95, 0.25], [0.75, 0.5]),
            ([0.0, 0.5], [0.75, 0.5]),
            ([0.5, 0.5], [0.95, 1.0]),
        ],
        'S' => &[
            ([0.9, 0.15], [0.65, 0.0]),
            ([0.65, 0.0], [0.25, 0.0]),
            ([0.25, 0.0], [0.0, 0.2]),
            ([0.0, 0.2], [0.25, 0.48]),
            ([0.25, 0.48], [0.75, 0.52]),
            ([0.75, 0.52], [0.95, 0.78]),
            ([0.95, 0.78], [0.7, 1.0]),
            ([0.7, 1.0], [0.25, 1.0]),
            ([0.25, 1.0], [0.0, 0.85]),
        ],
        'T' => &[([0.0, 0.0], [1.0, 0.0]), ([0.5, 0.0], [0.5, 1.0])],
        'U' => &[
            ([0.0, 0.0], [0.0, 0.75]),
            ([0.0, 0.75], [0.25, 1.0]),
            ([0.25, 1.0], [0.75, 1.0]),
            ([0.75, 1.0], [1.0, 0.75]),
            ([1.0, 0.75], [1.0, 0.0]),
        ],
        'V' => &[([0.0, 0.0], [0.5, 1.0]), ([0.5, 1.0], [1.0, 0.0])],
        'W' => &[
            ([0.0, 0.0], [0.25, 1.0]),
            ([0.25, 1.0], [0.5, 0.4]),
            ([0.5, 0.4], [0.75, 1.0]),
            ([0.75, 1.0], [1.0, 0.0]),
        ],
        'X' => &[([0.0, 0.0], [1.0, 1.0]), ([1.0, 0.0], [0.0, 1.0])],
        'Y' => &[
            ([0.0, 0.0], [0.5, 0.5]),
            ([1.0, 0.0], [0.5, 0.5]),
            ([0.5, 0.5], [0.5, 1.0]),
        ],
        'Z' => &[
            ([0.0, 0.0], [1.0, 0.0]),
            ([1.0, 0.0], [0.0, 1.0]),
            ([0.0, 1.0], [1.0, 1.0]),
        ],
        '1' => &[
            ([0.25, 0.2], [0.5, 0.0]),
            ([0.5, 0.0], [0.5, 1.0]),
            ([0.2, 1.0], [0.8, 1.0]),
        ],
        '2' => &[
            ([0.05, 0.25], [0.3, 0.0]),
            ([0.3, 0.0], [0.75, 0.0]),
            ([0.75, 0.0], [0.95, 0.25]),
            ([0.95, 0.25], [0.05, 1.0]),
            ([0.05, 1.0], [0.95, 1.0]),
        ],
        '3' => &[
            ([0.1, 0.0], [0.8, 0.0]),
            ([0.8, 0.0], [0.95, 0.25]),
            ([0.95, 0.25], [0.75, 0.48]),
            ([0.35, 0.48], [0.75, 0.48]),
            ([0.75, 0.48], [0.95, 0.75]),
            ([0.95, 0.75], [0.75, 1.0]),
            ([0.75, 1.0], [0.1, 1.0]),
        ],
        '4' => &[
            ([0.75, 1.0], [0.75, 0.0]),
            ([0.75, 0.0], [0.05, 0.65]),
            ([0.05, 0.65], [0.95, 0.65]),
        ],
        '5' => &[
            ([0.9, 0.0], [0.1, 0.0]),
            ([0.1, 0.0], [0.1, 0.45]),
            ([0.1, 0.45], [0.75, 0.45]),
            ([0.75, 0.45], [0.95, 0.7]),
            ([0.95, 0.7], [0.75, 1.0]),
            ([0.75, 1.0], [0.1, 1.0]),
        ],
        '6' => &[
            ([0.85, 0.0], [0.25, 0.0]),
            ([0.25, 0.0], [0.05, 0.4]),
            ([0.05, 0.4], [0.05, 0.8]),
            ([0.05, 0.8], [0.25, 1.0]),
            ([0.25, 1.0], [0.75, 1.0]),
            ([0.75, 1.0], [0.95, 0.75]),
            ([0.95, 0.75], [0.75, 0.5]),
            ([0.75, 0.5], [0.05, 0.5]),
        ],
        '7' => &[([0.05, 0.0], [0.95, 0.0]), ([0.95, 0.0], [0.35, 1.0])],
        '8' => &[
            ([0.2, 0.0], [0.8, 0.0]),
            ([0.8, 0.0], [0.95, 0.25]),
            ([0.95, 0.25], [0.8, 0.5]),
            ([0.2, 0.5], [0.8, 0.5]),
            ([0.8, 0.5], [0.95, 0.75]),
            ([0.95, 0.75], [0.8, 1.0]),
            ([0.8, 1.0], [0.2, 1.0]),
            ([0.2, 1.0], [0.05, 0.75]),
            ([0.05, 0.75], [0.2, 0.5]),
            ([0.2, 0.5], [0.05, 0.25]),
            ([0.05, 0.25], [0.2, 0.0]),
        ],
        '9' => &[
            ([0.95, 0.5], [0.25, 0.5]),
            ([0.25, 0.5], [0.05, 0.25]),
            ([0.05, 0.25], [0.25, 0.0]),
            ([0.25, 0.0], [0.75, 0.0]),
            ([0.75, 0.0], [0.95, 0.25]),
            ([0.95, 0.25], [0.95, 0.75]),
            ([0.95, 0.75], [0.65, 1.0]),
            ([0.65, 1.0], [0.15, 1.0]),
        ],
        '!' => &[([0.5, 0.0], [0.5, 0.7]), ([0.5, 0.88], [0.5, 1.0])],
        '.' => &[([0.45, 0.9], [0.55, 1.0])],
        '-' => &[([0.15, 0.5], [0.85, 0.5])],
        ' ' => &[],
        _ => &[
            ([0.1, 0.1], [0.9, 0.1]),
            ([0.9, 0.1], [0.9, 0.9]),
            ([0.9, 0.9], [0.1, 0.9]),
            ([0.1, 0.9], [0.1, 0.1]),
        ],
    }
}

fn build_fallback_stroke_path(text: &str, data: &TextLayerData) -> VectorPath {
    let mut out = VectorPath::empty();
    let h = data.font_size_pt.max(6.0) * data.vertical_scale.clamp(0.1, 10.0);
    let gw = h * 0.62 * data.horizontal_scale.clamp(0.1, 10.0);
    let step = gw * 1.25 + (data.tracking / 1000.0) * h;
    let lh = data.leading.unwrap_or(h * 1.3);
    for (li, line) in text.split('\n').enumerate() {
        let oy = data.position[1] + (li as f32) * lh - data.baseline_shift;
        for (ci, ch) in line.chars().enumerate() {
            let ox = data.position[0] + (ci as f32) * step;
            for &(a, b) in fallback_glyph_segments(ch) {
                out.subpaths.push(SubPath::new(
                    vec![
                        BezierKnot::corner(ox + a[0] * gw, oy + a[1] * h),
                        BezierKnot::corner(ox + b[0] * gw, oy + b[1] * h),
                    ],
                    false,
                ));
            }
        }
    }
    out
}

/// Renders a live editable `TextLayerData` onto a canvas-sized `Surface`.
pub fn render_text_layer(
    text_data: &TextLayerData,
    width: u32,
    height: u32,
    depth: PixelDepth,
    encoding: ColorEncoding,
) -> Surface {
    let (path, is_outline) = text_to_vector_path(text_data);
    if path.is_empty() {
        return Surface::new_with_depth(width, height, depth, encoding);
    }
    let shape = if is_outline {
        VectorShapeData {
            path,
            fill: VectorFill::Solid(text_data.color),
            stroke: if text_data.bold {
                Some(VectorStroke {
                    color: text_data.color,
                    width: (text_data.font_size_pt * 0.035).clamp(0.6, 4.0),
                    ..VectorStroke::default()
                })
            } else {
                None
            },
            anti_alias: text_data.anti_alias,
        }
    } else {
        VectorShapeData {
            path,
            fill: VectorFill::None,
            stroke: Some(VectorStroke {
                color: text_data.color,
                width: (text_data.font_size_pt * if text_data.bold { 0.14 } else { 0.09 }).max(1.5),
                ..VectorStroke::default()
            }),
            anti_alias: text_data.anti_alias,
        }
    };
    render_vector_shape(&shape, width, height, depth, encoding)
}

/// Inspected glyph entry returned by `inspect_font_glyphs` (powers `Window > Glyphs` & `font.inspect`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontGlyphInfo {
    pub glyph_id: u16,
    pub codepoint: Option<char>,
    pub name: String,
    pub unicode_hex: String,
}

/// Enumerates glyphs, Unicode mappings, and glyph names for an installed system font.
pub fn inspect_font_glyphs(
    family: &str,
    bold: bool,
    italic: bool,
    start: usize,
    count: usize,
) -> (usize, Vec<FontGlyphInfo>) {
    let limit = count.clamp(1, 512);
    if let Some(bytes) = load_font_bytes(family, bold, italic) {
        if let Ok(face) = Face::parse(&bytes, 0) {
            let total = face.number_of_glyphs() as usize;
            let mut gid_to_char: HashMap<u16, char> = HashMap::new();
            if let Some(cmap) = face.tables().cmap {
                for subtable in cmap.subtables {
                    if subtable.is_unicode() {
                        subtable.codepoints(|cp| {
                            if let Some(ch) = char::from_u32(cp) {
                                if let Some(gid) = subtable.glyph_index(cp) {
                                    gid_to_char.entry(gid.0).or_insert(ch);
                                }
                            }
                        });
                    }
                }
            }
            let mut entries = Vec::with_capacity(limit.min(total.saturating_sub(start)));
            for gid_u in start..total.min(start + limit) {
                let gid = ttf_parser::GlyphId(gid_u as u16);
                let cp = gid_to_char.get(&(gid_u as u16)).copied();
                let name = face
                    .glyph_name(gid)
                    .map(ToString::to_string)
                    .or_else(|| cp.map(|c| c.to_string()))
                    .unwrap_or_else(|| format!("gid{gid_u}"));
                let unicode_hex = cp
                    .map(|c| format!("U+{:04X}", c as u32))
                    .unwrap_or_else(|| "—".to_string());
                entries.push(FontGlyphInfo {
                    glyph_id: gid_u as u16,
                    codepoint: cp,
                    name,
                    unicode_hex,
                });
            }
            return (total, entries);
        }
    }
    // Headless fallback glyph table covering printable ASCII + common typographic symbols.
    let fallback_chars: Vec<char> = (33u32..127)
        .chain([
            0x00A9, 0x00AE, 0x2122, 0x00B0, 0x00B1, 0x00BC, 0x00BD, 0x00BE, 0x2013, 0x2014, 0x201C,
            0x201D, 0x2022, 0x2026, 0x20AC, 0x00A3, 0x00A5, 0xFB01, 0xFB02,
        ])
        .filter_map(char::from_u32)
        .collect();
    let total = fallback_chars.len();
    let entries = fallback_chars
        .into_iter()
        .enumerate()
        .skip(start)
        .take(limit)
        .map(|(i, ch)| FontGlyphInfo {
            glyph_id: (i + 1) as u16,
            codepoint: Some(ch),
            name: ch.to_string(),
            unicode_hex: format!("U+{:04X}", ch as u32),
        })
        .collect();
    (total, entries)
}

/// Ranked candidate returned by `match_fonts_in_surface` (`Type > Match Font...`).
#[derive(Debug, Clone, PartialEq)]
pub struct FontMatchResult {
    pub font_name: String,
    pub category: String,
    pub score: f32,
}

/// Analyzes ink density, stroke thickness, horizontal/vertical edge balance, and contrast
/// in the selected canvas region to rank installed system fonts (`Type > Match Font...`).
pub fn match_fonts_in_surface(
    surface: &Surface,
    region: Option<[usize; 4]>,
    available_fonts: &[String],
    limit: usize,
) -> Vec<FontMatchResult> {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let (x0, y0, x1, y1) = match region {
        Some([rx, ry, rw, rh]) if rw > 2 && rh > 2 => {
            (rx.min(w), ry.min(h), (rx + rw).min(w), (ry + rh).min(h))
        }
        _ => (0, 0, w, h),
    };
    let rgba = surface.to_rgba8_vec();
    let mut sum_luma = 0.0f64;
    let mut count = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let o = (y * w + x) * 4;
            let l =
                0.299 * rgba[o] as f64 + 0.587 * rgba[o + 1] as f64 + 0.114 * rgba[o + 2] as f64;
            sum_luma += l;
            count += 1;
        }
    }
    let mean_luma = if count > 0 {
        sum_luma / count as f64
    } else {
        128.0
    };
    let mut ink = 0usize;
    let mut h_edges = 0usize;
    let mut v_edges = 0usize;
    for y in y0..y1.saturating_sub(1) {
        for x in x0..x1.saturating_sub(1) {
            let o = (y * w + x) * 4;
            let l =
                0.299 * rgba[o] as f64 + 0.587 * rgba[o + 1] as f64 + 0.114 * rgba[o + 2] as f64;
            let is_ink = (l - mean_luma).abs() > 28.0;
            if is_ink {
                ink += 1;
            }
            let ox = o + 4;
            let lx =
                0.299 * rgba[ox] as f64 + 0.587 * rgba[ox + 1] as f64 + 0.114 * rgba[ox + 2] as f64;
            let oy = o + w * 4;
            let ly =
                0.299 * rgba[oy] as f64 + 0.587 * rgba[oy + 1] as f64 + 0.114 * rgba[oy + 2] as f64;
            if (l - lx).abs() > 28.0 {
                v_edges += 1;
            }
            if (l - ly).abs() > 28.0 {
                h_edges += 1;
            }
        }
    }
    let ink_density = if count > 0 {
        (ink as f32 / count as f32).clamp(0.0, 1.0)
    } else {
        0.25
    };
    let serif_hint = if v_edges > 0 {
        (h_edges as f32 / v_edges as f32).clamp(0.0, 3.0)
    } else {
        0.8
    };
    let target_heavy = ink_density > 0.34;
    let target_serif = serif_hint > 1.08;
    let target_mono = (serif_hint - 1.0).abs() < 0.08 && ink_density < 0.24;

    let fonts: Vec<String> = if available_fonts.is_empty() {
        discover_system_fonts()
    } else {
        available_fonts.to_vec()
    };

    let mut ranked: Vec<FontMatchResult> = fonts
        .into_iter()
        .map(|name| {
            let low = name.to_ascii_lowercase();
            let (cat, is_serif, is_mono, is_heavy) = if low.contains("courier")
                || low.contains("menlo")
                || low.contains("mono")
                || low.contains("consolas")
            {
                ("Monospace", false, true, false)
            } else if low.contains("times")
                || low.contains("georgia")
                || low.contains("garamond")
                || low.contains("baskerville")
                || low.contains("serif")
                || low.contains("palatino")
            {
                (
                    "Serif",
                    true,
                    false,
                    low.contains("bold") || low.contains("black"),
                )
            } else if low.contains("impact")
                || low.contains("black")
                || low.contains("heavy")
                || low.contains("bold")
            {
                ("Display / Bold", false, false, true)
            } else if low.contains("script")
                || low.contains("snell")
                || low.contains("zapfino")
                || low.contains("brush")
            {
                ("Script", true, false, false)
            } else {
                ("Sans-Serif", false, false, false)
            };
            let mut score = 72.0f32;
            if is_serif == target_serif {
                score += 14.0;
            }
            if is_heavy == target_heavy {
                score += 8.0;
            }
            if is_mono == target_mono {
                score += 5.0;
            }
            // Prefer well-known crisp families slightly on ties.
            if matches!(
                low.as_str(),
                "helvetica"
                    | "arial"
                    | "georgia"
                    | "times new roman"
                    | "avenir"
                    | "futura"
                    | "menlo"
                    | "impact"
            ) {
                score += 4.5;
            }
            FontMatchResult {
                font_name: name,
                category: cat.to_string(),
                score: score.clamp(40.0, 99.0),
            }
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.font_name.cmp(&b.font_name))
    });
    ranked.truncate(limit.max(1));
    ranked
}

#[cfg(test)]
mod rustybuzz_tests {
    use super::*;

    #[test]
    fn rustybuzz_opentype_kerning_and_bidi_shaping() {
        let td = TextLayerData::new(
            "AV office Hello \u{0645}\u{0631}\u{062D}\u{0628}\u{0627} 2026",
            "Helvetica",
            48.0,
            russet_core::Pixel::WHITE,
            [16.0, 16.0],
        );
        let feats = build_rustybuzz_features(&td.opentype);
        assert_eq!(feats.len(), 21);

        if let Some(font_bytes) = load_font_bytes(&td.font_family, false, false) {
            let shaped = shape_line_rustybuzz(&td.text, &font_bytes, &td, 0.05, 0.05, 0.0)
                .expect("rustybuzz should shape system font");
            assert!(!shaped.is_empty());
            // Verify Unicode BiDi detected the RTL Arabic run inside the mixed LTR sentence
            assert!(
                shaped.iter().any(|g| g.rtl),
                "expected RTL visual run for Arabic characters in mixed BiDi line"
            );
            assert!(
                shaped.iter().any(|g| !g.rtl),
                "expected LTR visual run for Latin/digit characters in mixed BiDi line"
            );
            // Verify full vector path rendering produces outlines without panic
            let (vp, used_real_font) = text_to_vector_path(&td);
            assert!(used_real_font);
            assert!(!vp.subpaths.is_empty());
        }
    }
}
