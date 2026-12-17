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
    BezierKnot, ColorEncoding, PixelDepth, SubPath, Surface, TextAlignment, TextLayerData,
    TextWarp, TextWarpStyle, VectorFill, VectorPath, VectorShapeData, VectorStroke,
};
use ttf_parser::{Face, OutlineBuilder};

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

/// Converts a `TextLayerData` into a live editable `VectorPath` (also powers `Type > Convert to Shape`!).
pub fn text_to_vector_path(text_data: &TextLayerData) -> (VectorPath, bool) {
    let raw_text = if text_data.all_caps {
        text_data.text.to_uppercase()
    } else {
        text_data.text.clone()
    };
    if raw_text.is_empty() {
        return (VectorPath::empty(), false);
    }

    let font_size = text_data.font_size_pt.max(2.0);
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

            // Wrap lines if Area Text (`box_size: Some([w, _])`) is configured.
            let lines = layout_lines(&raw_text, text_data.box_size.map(|b| b[0]), &measure_char);

            let mut out = VectorPath::empty();

            // Type-on-a-Path layout mode.
            if let Some(path_pts) = &text_data.path_points {
                if path_pts.len() >= 2 {
                    let mut dist = 0.0f32;
                    for ch in raw_text.chars() {
                        if ch == '\n' {
                            continue;
                        }
                        let adv = measure_char(ch);
                        if let Some(gid) = face.glyph_index(ch) {
                            let (pos, tang) = sample_polyline(path_pts, dist + adv * 0.5);
                            let mut builder = GlyphPathBuilder {
                                subpaths: Vec::new(),
                                current: Vec::new(),
                                pen: [0.0, 0.0],
                                scale_x,
                                scale_y,
                                ox: -adv * 0.5,
                                oy: -text_data.baseline_shift,
                                oblique,
                            };
                            face.outline_glyph(gid, &mut builder);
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
                        }
                        dist += adv;
                    }
                    return (out, true);
                }
            }

            let box_w = text_data.box_size.map(|b| b[0]).unwrap_or_else(|| {
                lines
                    .iter()
                    .map(|l| l.chars().map(&measure_char).sum::<f32>())
                    .fold(0.0f32, f32::max)
            });

            for (line_idx, line) in lines.iter().enumerate() {
                let line_w: f32 = line.chars().map(&measure_char).sum();
                let start_x = match text_data.alignment {
                    TextAlignment::Left | TextAlignment::Justify => text_data.position[0],
                    TextAlignment::Center => text_data.position[0] + (box_w - line_w) * 0.5,
                    TextAlignment::Right => text_data.position[0] + (box_w - line_w),
                };
                let baseline_y =
                    text_data.position[1] + font_size * 0.85 + (line_idx as f32) * line_height
                        - text_data.baseline_shift;

                let extra_space = if text_data.alignment == TextAlignment::Justify
                    && line_idx + 1 < lines.len()
                    && box_w > line_w
                {
                    let spaces = line.chars().filter(|&c| c == ' ').count();
                    if spaces > 0 {
                        (box_w - line_w) / spaces as f32
                    } else {
                        0.0
                    }
                } else {
                    0.0
                };

                let mut pen_x = start_x;
                for ch in line.chars() {
                    let adv = measure_char(ch) + if ch == ' ' { extra_space } else { 0.0 };
                    if let Some(gid) = face.glyph_index(ch) {
                        let mut builder = GlyphPathBuilder {
                            subpaths: Vec::new(),
                            current: Vec::new(),
                            pen: [0.0, 0.0],
                            scale_x,
                            scale_y,
                            ox: pen_x,
                            oy: baseline_y,
                            oblique,
                        };
                        face.outline_glyph(gid, &mut builder);
                        out.subpaths.extend(builder.subpaths);
                    }
                    pen_x += adv;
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
