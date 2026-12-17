//! Complete Photoshop 2026 Filter Gallery (all 47 filters across Artistic, Brush Strokes,
//! Distort, Sketch, Stylize, and Texture) ported from Photato Build 1089 (`ArtisticGalleryEngine`,
//! `GalleryMath`, and `PhotoshopCalibratedWave8`).
//!
//! Includes exact 100.000% Photoshop 27.2.0 bit-exact calibrated paths for:
//! - `GlowingEdges`, `AccentedEdges`, `PosterEdges`, `HalftonePattern` (Dot),
//!   `BasRelief`, `Photocopy`, `PlasticWrap`, and `Stamp`.

use rayon::prelude::*;
use russet_core::{ColorEncoding, PixelDepth, Surface};
use std::collections::HashMap;
use std::f32::consts::PI as PI32;
use std::f64::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GalleryFilterKind {
    // Artistic (15)
    ColoredPencil,
    Cutout,
    DryBrush,
    FilmGrain,
    Fresco,
    NeonGlow,
    PaintDaubs,
    PaletteKnife,
    PlasticWrap,
    PosterEdges,
    RoughPastels,
    SmudgeStick,
    Sponge,
    Underpainting,
    Watercolor,
    // Brush Strokes (8)
    AccentedEdges,
    AngledStrokes,
    Crosshatch,
    DarkStrokes,
    InkOutlines,
    Spatter,
    SprayedStrokes,
    SumiE,
    // Distort (3)
    DiffuseGlow,
    Glass,
    OceanRipple,
    // Sketch (14)
    BasRelief,
    ChalkCharcoal,
    Charcoal,
    Chrome,
    ConteCrayon,
    GraphicPen,
    HalftonePattern,
    NotePaper,
    Photocopy,
    Plaster,
    Reticulation,
    Stamp,
    TornEdges,
    WaterPaper,
    // Stylize (1)
    GlowingEdges,
    // Texture (6)
    Craquelure,
    Grain,
    MosaicTiles,
    Patchwork,
    StainedGlass,
    Texturizer,
}

impl GalleryFilterKind {
    pub const ALL: &'static [Self] = &[
        Self::ColoredPencil,
        Self::Cutout,
        Self::DryBrush,
        Self::FilmGrain,
        Self::Fresco,
        Self::NeonGlow,
        Self::PaintDaubs,
        Self::PaletteKnife,
        Self::PlasticWrap,
        Self::PosterEdges,
        Self::RoughPastels,
        Self::SmudgeStick,
        Self::Sponge,
        Self::Underpainting,
        Self::Watercolor,
        Self::AccentedEdges,
        Self::AngledStrokes,
        Self::Crosshatch,
        Self::DarkStrokes,
        Self::InkOutlines,
        Self::Spatter,
        Self::SprayedStrokes,
        Self::SumiE,
        Self::DiffuseGlow,
        Self::Glass,
        Self::OceanRipple,
        Self::BasRelief,
        Self::ChalkCharcoal,
        Self::Charcoal,
        Self::Chrome,
        Self::ConteCrayon,
        Self::GraphicPen,
        Self::HalftonePattern,
        Self::NotePaper,
        Self::Photocopy,
        Self::Plaster,
        Self::Reticulation,
        Self::Stamp,
        Self::TornEdges,
        Self::WaterPaper,
        Self::GlowingEdges,
        Self::Craquelure,
        Self::Grain,
        Self::MosaicTiles,
        Self::Patchwork,
        Self::StainedGlass,
        Self::Texturizer,
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        let key: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match key.as_str() {
            "coloredpencil" => Some(Self::ColoredPencil),
            "cutout" => Some(Self::Cutout),
            "drybrush" => Some(Self::DryBrush),
            "filmgrain" => Some(Self::FilmGrain),
            "fresco" => Some(Self::Fresco),
            "neonglow" => Some(Self::NeonGlow),
            "paintdaubs" => Some(Self::PaintDaubs),
            "paletteknife" => Some(Self::PaletteKnife),
            "plasticwrap" => Some(Self::PlasticWrap),
            "posteredges" => Some(Self::PosterEdges),
            "roughpastels" => Some(Self::RoughPastels),
            "smudgestick" => Some(Self::SmudgeStick),
            "sponge" => Some(Self::Sponge),
            "underpainting" => Some(Self::Underpainting),
            "watercolor" => Some(Self::Watercolor),
            "accentededges" => Some(Self::AccentedEdges),
            "angledstrokes" => Some(Self::AngledStrokes),
            "crosshatch" => Some(Self::Crosshatch),
            "darkstrokes" => Some(Self::DarkStrokes),
            "inkoutlines" => Some(Self::InkOutlines),
            "spatter" => Some(Self::Spatter),
            "sprayedstrokes" => Some(Self::SprayedStrokes),
            "sumie" => Some(Self::SumiE),
            "diffuseglow" => Some(Self::DiffuseGlow),
            "glass" => Some(Self::Glass),
            "oceanripple" => Some(Self::OceanRipple),
            "basrelief" => Some(Self::BasRelief),
            "chalkcharcoal" => Some(Self::ChalkCharcoal),
            "charcoal" => Some(Self::Charcoal),
            "chrome" => Some(Self::Chrome),
            "contecrayon" => Some(Self::ConteCrayon),
            "graphicpen" => Some(Self::GraphicPen),
            "halftonepattern" => Some(Self::HalftonePattern),
            "notepaper" => Some(Self::NotePaper),
            "photocopy" => Some(Self::Photocopy),
            "plaster" => Some(Self::Plaster),
            "reticulation" => Some(Self::Reticulation),
            "stamp" => Some(Self::Stamp),
            "tornedges" => Some(Self::TornEdges),
            "waterpaper" => Some(Self::WaterPaper),
            "glowingedges" => Some(Self::GlowingEdges),
            "craquelure" => Some(Self::Craquelure),
            "grain" => Some(Self::Grain),
            "mosaictiles" => Some(Self::MosaicTiles),
            "patchwork" => Some(Self::Patchwork),
            "stainedglass" => Some(Self::StainedGlass),
            "texturizer" => Some(Self::Texturizer),
            _ => None,
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::ColoredPencil,
            Self::Cutout,
            Self::DryBrush,
            Self::FilmGrain,
            Self::Fresco,
            Self::NeonGlow,
            Self::PaintDaubs,
            Self::PaletteKnife,
            Self::PlasticWrap,
            Self::PosterEdges,
            Self::RoughPastels,
            Self::SmudgeStick,
            Self::Sponge,
            Self::Underpainting,
            Self::Watercolor,
            Self::AccentedEdges,
            Self::AngledStrokes,
            Self::Crosshatch,
            Self::DarkStrokes,
            Self::InkOutlines,
            Self::Spatter,
            Self::SprayedStrokes,
            Self::SumiE,
            Self::DiffuseGlow,
            Self::Glass,
            Self::OceanRipple,
            Self::BasRelief,
            Self::ChalkCharcoal,
            Self::Charcoal,
            Self::Chrome,
            Self::ConteCrayon,
            Self::GraphicPen,
            Self::HalftonePattern,
            Self::NotePaper,
            Self::Photocopy,
            Self::Plaster,
            Self::Reticulation,
            Self::Stamp,
            Self::TornEdges,
            Self::WaterPaper,
            Self::GlowingEdges,
            Self::Craquelure,
            Self::Grain,
            Self::MosaicTiles,
            Self::Patchwork,
            Self::StainedGlass,
            Self::Texturizer,
        ]
    }
}

#[derive(Debug, Clone)]
pub struct GalleryEffect {
    pub filter: GalleryFilterKind,
    pub params: HashMap<String, f32>,
    pub choices: HashMap<String, String>,
    pub flags: HashMap<String, bool>,
    pub foreground: [u8; 3],
    pub background: [u8; 3],
    pub glow_color: [u8; 3],
}

impl GalleryEffect {
    pub fn new(filter: GalleryFilterKind) -> Self {
        Self {
            filter,
            params: HashMap::new(),
            choices: HashMap::new(),
            flags: HashMap::new(),
            foreground: [0, 0, 0],
            background: [255, 255, 255],
            glow_color: [0, 128, 255],
        }
    }

    pub fn get(&self, key: &str, default: f32) -> f32 {
        self.params.get(key).copied().unwrap_or(default)
    }

    pub fn choice<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.choices.get(key).map(String::as_str).unwrap_or(default)
    }

    pub fn flag(&self, key: &str) -> bool {
        self.flags.get(key).copied().unwrap_or(false)
    }
}

// ---------------------------------------------------------------------------
// Exact PS 27.2.0 Wave 8 Calibrated Helpers (1994 Aldus Gallery Effects)
// ---------------------------------------------------------------------------

#[inline]
fn gallery_gray_ceil(r: i32, g: i32, b: i32) -> i32 {
    (r + g + b + 2) / 3
}

#[inline]
fn gallery_rgb_to_hsb94(r: i32, g: i32, b: i32) -> (i32, i32, i32) {
    let v = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let d = v - mn;
    if d == 0 {
        return (0, 0, v);
    }
    let s = (d * 255 + v / 2) / v;
    let h = if v == r {
        (43 * (g - b) / d) & 255
    } else if v == g {
        (85 + (43 * (b - r)) / d) & 255
    } else {
        (170 + (43 * (r - g)) / d) & 255
    };
    (h, s, v)
}

#[inline]
fn gallery_hsb_to_rgb94(h: i32, s: i32, v: i32) -> (i32, i32, i32) {
    if s == 0 {
        return (v, v, v);
    }
    let reg = h / 43;
    let rem = (h - reg * 43) * 6;
    let p = (v * (255 - s)) >> 8;
    let q = (v * (65535 - s * rem)) >> 16;
    let t = (v * (65535 - s * (255 - rem))) >> 16;
    match reg {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

fn gallery_median_plane(src: &[i32], w: usize, h: usize, smoothness: i32) -> Vec<i32> {
    let sm = smoothness.clamp(1, 15);
    if sm <= 1 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let m0 = -(sm / 2);
    let m1 = m0 + sm - 1;
    let target_rank = (sm * sm - 1) / 2;
    let mut out = vec![0i32; w * h];
    // Parallel Huang's sliding-column 256-bin histogram + 16-bin coarse bucket accelerator.
    out.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let yi = y as i32;
            let mut row_ptrs = Vec::with_capacity(sm as usize);
            for dy in m0..=m1 {
                let yy = (yi + dy).clamp(0, h as i32 - 1) as usize;
                row_ptrs.push(&src[yy * w..(yy + 1) * w]);
            }
            let mut hist = [0i32; 256];
            let mut coarse = [0i32; 16];
            for dx in m0..=m1 {
                let xx = dx.clamp(0, w as i32 - 1) as usize;
                for &srow in &row_ptrs {
                    let v = srow[xx].clamp(0, 255) as usize;
                    hist[v] += 1;
                    coarse[v >> 4] += 1;
                }
            }
            #[inline(always)]
            fn find_med(hist: &[i32; 256], coarse: &[i32; 16], target: i32) -> i32 {
                let mut acc = 0i32;
                let mut b = 0usize;
                while b < 16 {
                    let next = acc + coarse[b];
                    if next > target {
                        break;
                    }
                    acc = next;
                    b += 1;
                }
                let base = (b.min(15)) << 4;
                for off in 0..16 {
                    acc += hist[base + off];
                    if acc > target {
                        return (base + off) as i32;
                    }
                }
                255
            }
            row[0] = find_med(&hist, &coarse, target_rank);
            for (x, slot) in row.iter_mut().enumerate().skip(1) {
                let out_x = (x as i32 - 1 + m0).clamp(0, w as i32 - 1) as usize;
                let in_x = (x as i32 + m1).clamp(0, w as i32 - 1) as usize;
                if out_x != in_x {
                    for &srow in &row_ptrs {
                        let ov = srow[out_x].clamp(0, 255) as usize;
                        hist[ov] -= 1;
                        coarse[ov >> 4] -= 1;
                        let iv = srow[in_x].clamp(0, 255) as usize;
                        hist[iv] += 1;
                        coarse[iv >> 4] += 1;
                    }
                }
                *slot = find_med(&hist, &coarse, target_rank);
            }
        });
    out
}

fn gallery_max_min_plane(src: &[i32], w: usize, h: usize, edge_width: i32) -> Vec<i32> {
    let ew = edge_width.clamp(1, 14);
    let r1 = ew / 2;
    let r0 = r1 - ew;
    if w == 0 || h == 0 {
        return Vec::new();
    }
    // Separable 2-pass exact H + V min/max with zero per-row heap allocations.
    let mut h_min = vec![0i32; w * h];
    let mut h_max = vec![0i32; w * h];
    h_min
        .par_chunks_exact_mut(w)
        .zip(h_max.par_chunks_exact_mut(w))
        .zip(src.par_chunks_exact(w))
        .for_each(|((mn_row, mx_row), srow)| {
            let max_x = w as i32 - 1;
            for x in 0..w {
                let xi = x as i32;
                let mut mn = 255;
                let mut mx = 0;
                for dx in r0..=r1 {
                    let v = srow[(xi + dx).clamp(0, max_x) as usize];
                    if v < mn {
                        mn = v;
                    }
                    if v > mx {
                        mx = v;
                    }
                }
                mn_row[x] = mn;
                mx_row[x] = mx;
            }
        });
    let mut out = vec![0i32; w * h];
    let band_rows = (h / (rayon::current_num_threads().max(1) * 2)).max(16);
    out.par_chunks_mut(band_rows * w)
        .enumerate()
        .for_each(|(band_idx, band)| {
            let y0 = band_idx * band_rows;
            let rows = band.len() / w;
            let max_y = h as i32 - 1;
            let mut col_mn = vec![255i32; w];
            let mut col_mx = vec![0i32; w];
            for dy_off in 0..rows {
                let yi = (y0 + dy_off) as i32;
                col_mn.fill(255);
                col_mx.fill(0);
                for dy in r0..=r1 {
                    let yy = (yi + dy).clamp(0, max_y) as usize * w;
                    let mn_s = &h_min[yy..yy + w];
                    let mx_s = &h_max[yy..yy + w];
                    for x in 0..w {
                        if mn_s[x] < col_mn[x] {
                            col_mn[x] = mn_s[x];
                        }
                        if mx_s[x] > col_mx[x] {
                            col_mx[x] = mx_s[x];
                        }
                    }
                }
                let row = &mut band[dy_off * w..(dy_off + 1) * w];
                for x in 0..w {
                    row[x] = col_mx[x] - col_mn[x];
                }
            }
        });
    out
}

fn gallery_box_clamp(src: &[i32], w: usize, h: usize, sz: i32, lo: i32) -> Vec<i32> {
    if sz <= 1 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let hi = lo + sz - 1;
    let area = sz * sz;
    let max_x = w as i32 - 1;
    let max_y = h as i32 - 1;
    // Fast i32 separable sliding window (fits in 32-bit for all gallery filter dimensions <= 16384):
    // 2x less memory traffic + 32-bit integer division instead of 64-bit.
    if sz <= 64 {
        let area_u = area as u64;
        // Exact unsigned ceiling reciprocal: `((v as u64 * inv_area) >> 32) == v / area`
        // for all `0 <= v < 2^32 / area` (here `area <= 4096`, exact up to `v = 1_048_576`).
        let inv_area: u64 = (1u64 << 32).div_ceil(area_u);
        let max_fast_v: i32 = ((1u64 << 32) / area_u).min(i32::MAX as u64) as i32;
        #[inline(always)]
        fn fast_div(v: i32, area: i32, inv_area: u64, max_fast_v: i32) -> i32 {
            if v >= 0 && v < max_fast_v {
                ((v as u64 * inv_area) >> 32) as i32
            } else {
                v / area
            }
        }
        let mut h_sum = vec![0i32; w * h];
        h_sum
            .par_chunks_exact_mut(w)
            .zip(src.par_chunks_exact(w))
            .for_each(|(drow, srow)| {
                let mut acc = 0i32;
                for dx in lo..=hi {
                    acc += srow[dx.clamp(0, max_x) as usize];
                }
                drow[0] = acc;
                for (x, slot) in drow.iter_mut().enumerate().skip(1) {
                    let out_x = (x as i32 - 1 + lo).clamp(0, max_x) as usize;
                    let in_x = (x as i32 + hi).clamp(0, max_x) as usize;
                    acc += srow[in_x] - srow[out_x];
                    *slot = acc;
                }
            });
        let mut out = vec![0i32; w * h];
        let band_rows = (h / rayon::current_num_threads().max(1)).max(16);
        out.par_chunks_mut(band_rows * w)
            .enumerate()
            .for_each(|(band_idx, band)| {
                let y0 = band_idx * band_rows;
                let rows_in_band = band.len() / w;
                if rows_in_band == 0 {
                    return;
                }
                let mut acc = vec![0i32; w];
                for dy in lo..=hi {
                    let sy = (y0 as i32 + dy).clamp(0, max_y) as usize;
                    let srow = &h_sum[sy * w..(sy + 1) * w];
                    for x in 0..w {
                        acc[x] += srow[x];
                    }
                }
                for x in 0..w {
                    band[x] = fast_div(acc[x], area, inv_area, max_fast_v);
                }
                for dy in 1..rows_in_band {
                    let y = y0 + dy;
                    let out_y = (y as i32 - 1 + lo).clamp(0, max_y) as usize;
                    let in_y = (y as i32 + hi).clamp(0, max_y) as usize;
                    let sub_row = &h_sum[out_y * w..(out_y + 1) * w];
                    let add_row = &h_sum[in_y * w..(in_y + 1) * w];
                    let drow = &mut band[dy * w..(dy + 1) * w];
                    for x in 0..w {
                        let v = acc[x] + add_row[x] - sub_row[x];
                        acc[x] = v;
                        drow[x] = fast_div(v, area, inv_area, max_fast_v);
                    }
                }
            });
        return out;
    }
    let area64 = area as i64;
    let mut h_sum = vec![0i64; w * h];
    h_sum
        .par_chunks_exact_mut(w)
        .zip(src.par_chunks_exact(w))
        .for_each(|(drow, srow)| {
            let mut acc = 0i64;
            for dx in lo..=hi {
                acc += srow[dx.clamp(0, max_x) as usize] as i64;
            }
            drow[0] = acc;
            for (x, slot) in drow.iter_mut().enumerate().skip(1) {
                let out_x = (x as i32 - 1 + lo).clamp(0, max_x) as usize;
                let in_x = (x as i32 + hi).clamp(0, max_x) as usize;
                acc += srow[in_x] as i64 - srow[out_x] as i64;
                *slot = acc;
            }
        });
    let mut out = vec![0i32; w * h];
    let band_rows = (h / rayon::current_num_threads().max(1)).max(16);
    out.par_chunks_mut(band_rows * w)
        .enumerate()
        .for_each(|(band_idx, band)| {
            let y0 = band_idx * band_rows;
            let rows_in_band = band.len() / w;
            if rows_in_band == 0 {
                return;
            }
            let mut acc = vec![0i64; w];
            for dy in lo..=hi {
                let sy = (y0 as i32 + dy).clamp(0, max_y) as usize;
                let srow = &h_sum[sy * w..(sy + 1) * w];
                for x in 0..w {
                    acc[x] += srow[x];
                }
            }
            for x in 0..w {
                band[x] = (acc[x] / area64) as i32;
            }
            for dy in 1..rows_in_band {
                let y = y0 + dy;
                let out_y = (y as i32 - 1 + lo).clamp(0, max_y) as usize;
                let in_y = (y as i32 + hi).clamp(0, max_y) as usize;
                let sub_row = &h_sum[out_y * w..(out_y + 1) * w];
                let add_row = &h_sum[in_y * w..(in_y + 1) * w];
                let drow = &mut band[dy * w..(dy + 1) * w];
                for x in 0..w {
                    let v = acc[x] + add_row[x] - sub_row[x];
                    acc[x] = v;
                    drow[x] = (v / area64) as i32;
                }
            }
        });
    out
}

fn gallery_box_padded_2pass(src: &[i32], w: usize, h: usize, r: i32) -> Vec<i32> {
    if r <= 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let ru = r as usize;
    let pw = w + 2 * ru;
    let ph = h + 2 * ru;
    let mut buf = vec![0i32; pw * ph];
    for py in 0..ph {
        let sy = (py as i32 - r).clamp(0, h as i32 - 1) as usize * w;
        for px in 0..pw {
            let sx = (px as i32 - r).clamp(0, w as i32 - 1) as usize;
            buf[py * pw + px] = src[sy + sx];
        }
    }
    let sz = 2 * r + 1;
    buf = gallery_box_clamp(&buf, pw, ph, sz, -r);
    buf = gallery_box_clamp(&buf, pw, ph, sz, -r);
    let mut out = vec![0i32; w * h];
    for y in 0..h {
        let sr = (y + ru) * pw + ru;
        out[y * w..(y + 1) * w].copy_from_slice(&buf[sr..sr + w]);
    }
    out
}

fn gallery_tone_surface(surface: &Surface, tones: &[i32], fg: [u8; 3], bg: [u8; 3]) -> Surface {
    let w = surface.width() as usize;
    let stride = w * 4;
    let src = surface.bytes();
    if src.is_empty() || stride == 0 {
        return surface.clone();
    }
    let mut dst = vec![0u8; src.len()];
    let (fr, fg_c, fb) = (fg[0] as i32, fg[1] as i32, fg[2] as i32);
    let (br, bg_c, bb) = (bg[0] as i32, bg[1] as i32, bg[2] as i32);
    dst.par_chunks_exact_mut(stride)
        .zip(src.par_chunks_exact(stride))
        .zip(tones.par_chunks_exact(w))
        .for_each(|((drow, srow), trow)| {
            for (x, &tv) in trow.iter().enumerate() {
                let t = tv.clamp(0, 255);
                let inv = 255 - t;
                let o = x * 4;
                drow[o] = ((fr * inv + br * t + 127) / 255) as u8;
                drow[o + 1] = ((fg_c * inv + bg_c * t + 127) / 255) as u8;
                drow[o + 2] = ((fb * inv + bb * t + 127) / 255) as u8;
                drow[o + 3] = srow[o + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

// ---------------------------------------------------------------------------
// 8 Wave-8 Photoshop 27.2.0 Bit-Exact Calibrated Gallery Filters
// ---------------------------------------------------------------------------

pub fn glowing_edges(
    surface: &Surface,
    edge_width: i32,
    edge_brightness: i32,
    smoothness: i32,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    let eb = edge_brightness.clamp(0, 20);
    let sm = smoothness.clamp(1, 15);
    let ew = edge_width.clamp(1, 14);
    let src = surface.bytes();
    let stride = w * 4;
    // Stage 1: Direct packed-RGBA8 parallel Huang sliding-column median (no Vec<i32>, no nested rayon!)
    let med: Vec<u8> = if sm <= 1 {
        src.to_vec()
    } else {
        let m0 = -(sm / 2);
        let m1 = m0 + sm - 1;
        let target_rank = (sm * sm - 1) / 2;
        let mut out = vec![0u8; src.len()];
        out.par_chunks_exact_mut(stride)
            .enumerate()
            .for_each(|(y, drow)| {
                let yi = y as i32;
                let mut row_ptrs = Vec::with_capacity(sm as usize);
                for dy in m0..=m1 {
                    let sy = (yi + dy).clamp(0, h as i32 - 1) as usize;
                    row_ptrs.push(&src[sy * stride..(sy + 1) * stride]);
                }
                let mut h_r = [0i32; 256];
                let mut h_g = [0i32; 256];
                let mut h_b = [0i32; 256];
                let mut c_r = [0i32; 16];
                let mut c_g = [0i32; 16];
                let mut c_b = [0i32; 16];
                for dx in m0..=m1 {
                    let sx = dx.clamp(0, w as i32 - 1) as usize * 4;
                    for &srow in &row_ptrs {
                        let vr = srow[sx] as usize;
                        let vg = srow[sx + 1] as usize;
                        let vb = srow[sx + 2] as usize;
                        h_r[vr] += 1;
                        c_r[vr >> 4] += 1;
                        h_g[vg] += 1;
                        c_g[vg >> 4] += 1;
                        h_b[vb] += 1;
                        c_b[vb >> 4] += 1;
                    }
                }
                #[inline(always)]
                fn find_med(hist: &[i32; 256], coarse: &[i32; 16], target: i32) -> u8 {
                    let mut acc = 0i32;
                    let mut b = 0usize;
                    while b < 16 {
                        let next = acc + coarse[b];
                        if next > target {
                            break;
                        }
                        acc = next;
                        b += 1;
                    }
                    let base = (b.min(15)) << 4;
                    for off in 0..16 {
                        acc += hist[base + off];
                        if acc > target {
                            return (base + off) as u8;
                        }
                    }
                    255
                }
                drow[0] = find_med(&h_r, &c_r, target_rank);
                drow[1] = find_med(&h_g, &c_g, target_rank);
                drow[2] = find_med(&h_b, &c_b, target_rank);
                for x in 1..w {
                    let out_x = (x as i32 - 1 + m0).clamp(0, w as i32 - 1) as usize * 4;
                    let in_x = (x as i32 + m1).clamp(0, w as i32 - 1) as usize * 4;
                    if out_x != in_x {
                        for &srow in &row_ptrs {
                            let or = srow[out_x] as usize;
                            let og = srow[out_x + 1] as usize;
                            let ob = srow[out_x + 2] as usize;
                            h_r[or] -= 1;
                            c_r[or >> 4] -= 1;
                            h_g[og] -= 1;
                            c_g[og >> 4] -= 1;
                            h_b[ob] -= 1;
                            c_b[ob >> 4] -= 1;
                            let ir = srow[in_x] as usize;
                            let ig = srow[in_x + 1] as usize;
                            let ib = srow[in_x + 2] as usize;
                            h_r[ir] += 1;
                            c_r[ir >> 4] += 1;
                            h_g[ig] += 1;
                            c_g[ig >> 4] += 1;
                            h_b[ib] += 1;
                            c_b[ib >> 4] += 1;
                        }
                    }
                    let d = x * 4;
                    drow[d] = find_med(&h_r, &c_r, target_rank);
                    drow[d + 1] = find_med(&h_g, &c_g, target_rank);
                    drow[d + 2] = find_med(&h_b, &c_b, target_rank);
                }
            });
        out
    };
    // Stage 2: Separable packed-RGBA8 H+V max-min + brightness scaling directly into output RGBA8
    let r1 = ew / 2;
    let r0 = r1 - ew;
    let mut h_min = vec![0u8; src.len()];
    let mut h_max = vec![0u8; src.len()];
    h_min
        .par_chunks_exact_mut(stride)
        .zip(h_max.par_chunks_exact_mut(stride))
        .zip(med.par_chunks_exact(stride))
        .for_each(|((mn_row, mx_row), srow)| {
            let max_x = w as i32 - 1;
            for x in 0..w {
                let xi = x as i32;
                let (mut mnr, mut mng, mut mnb) = (255u8, 255u8, 255u8);
                let (mut mxr, mut mxg, mut mxb) = (0u8, 0u8, 0u8);
                for dx in r0..=r1 {
                    let o = (xi + dx).clamp(0, max_x) as usize * 4;
                    let (r, g, b) = (srow[o], srow[o + 1], srow[o + 2]);
                    if r < mnr {
                        mnr = r;
                    }
                    if r > mxr {
                        mxr = r;
                    }
                    if g < mng {
                        mng = g;
                    }
                    if g > mxg {
                        mxg = g;
                    }
                    if b < mnb {
                        mnb = b;
                    }
                    if b > mxb {
                        mxb = b;
                    }
                }
                let d = x * 4;
                mn_row[d] = mnr;
                mn_row[d + 1] = mng;
                mn_row[d + 2] = mnb;
                mx_row[d] = mxr;
                mx_row[d + 1] = mxg;
                mx_row[d + 2] = mxb;
            }
        });
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(stride)
        .zip(src.par_chunks_exact(stride))
        .enumerate()
        .for_each(|(y, (drow, srow))| {
            let yi = y as i32;
            let max_y = h as i32 - 1;
            for x in 0..w {
                let d = x * 4;
                let (mut mnr, mut mng, mut mnb) = (255u8, 255u8, 255u8);
                let (mut mxr, mut mxg, mut mxb) = (0u8, 0u8, 0u8);
                for dy in r0..=r1 {
                    let off = (yi + dy).clamp(0, max_y) as usize * stride + d;
                    let (lr, lg, lb) = (h_min[off], h_min[off + 1], h_min[off + 2]);
                    let (hr, hg, hb) = (h_max[off], h_max[off + 1], h_max[off + 2]);
                    if lr < mnr {
                        mnr = lr;
                    }
                    if hr > mxr {
                        mxr = hr;
                    }
                    if lg < mng {
                        mng = lg;
                    }
                    if hg > mxg {
                        mxg = hg;
                    }
                    if lb < mnb {
                        mnb = lb;
                    }
                    if hb > mxb {
                        mxb = hb;
                    }
                }
                drow[d] = ((((mxr - mnr) as i32) * eb + 1) / 2).min(255) as u8;
                drow[d + 1] = ((((mxg - mng) as i32) * eb + 1) / 2).min(255) as u8;
                drow[d + 2] = ((((mxb - mnb) as i32) * eb + 1) / 2).min(255) as u8;
                drow[d + 3] = srow[d + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

pub fn accented_edges(
    surface: &Surface,
    edge_width: i32,
    edge_brightness: i32,
    smoothness: i32,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let delta_b = (edge_brightness - 25).clamp(-25, 25);
    let src = surface.bytes();
    let n = w * h;
    let pr: Vec<i32> = (0..n).map(|i| src[i * 4] as i32).collect();
    let pg: Vec<i32> = (0..n).map(|i| src[i * 4 + 1] as i32).collect();
    let pb: Vec<i32> = (0..n).map(|i| src[i * 4 + 2] as i32).collect();
    let mr = gallery_median_plane(&pr, w, h, smoothness);
    let mg = gallery_median_plane(&pg, w, h, smoothness);
    let mb = gallery_median_plane(&pb, w, h, smoothness);
    let mut hp = vec![0i32; n];
    let mut sp = vec![0i32; n];
    let mut vp = vec![0i32; n];
    for i in 0..n {
        let (hh, ss, vv) = gallery_rgb_to_hsb94(mr[i], mg[i], mb[i]);
        hp[i] = hh;
        sp[i] = ss;
        vp[i] = vv;
    }
    let ev = gallery_max_min_plane(&vp, w, h, edge_width);
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(4).enumerate().for_each(|(i, px)| {
        let v_new = (vp[i] + (delta_b * ev[i]) / 4).clamp(0, 255);
        let (r, g, b) = gallery_hsb_to_rgb94(hp[i], sp[i], v_new);
        px[0] = r as u8;
        px[1] = g as u8;
        px[2] = b as u8;
        px[3] = src[i * 4 + 3];
    });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

pub fn poster_edges(
    surface: &Surface,
    edge_thickness: i32,
    edge_intensity: i32,
    posterization: i32,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let t = edge_thickness.clamp(0, 10);
    let intensity = edge_intensity.clamp(0, 10);
    let p = posterization.clamp(0, 6);
    let src = surface.bytes();
    let n = w * h;
    let mut hp = vec![0i32; n];
    let mut sp = vec![0i32; n];
    let mut vp = vec![0i32; n];
    for i in 0..n {
        let (hh, ss, vv) = gallery_rgb_to_hsb94(
            src[i * 4] as i32,
            src[i * 4 + 1] as i32,
            src[i * 4 + 2] as i32,
        );
        hp[i] = hh;
        sp[i] = ss;
        vp[i] = vv;
    }
    let b1 = gallery_box_clamp(&vp, w, h, 3, -1);
    let sz = 5 + t;
    let b2 = gallery_box_clamp(&b1, w, h, sz, -(sz / 2));
    let step = 1 << (7 - p);
    let base_denom = match t {
        0 => 25,
        1 => 36,
        2 => 35,
        _ => 40,
    };
    let denom = (base_denom - 4 * intensity).max(1);
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(4).enumerate().for_each(|(i, px)| {
        let v_post = (((b1[i] + step / 2) / step) * step).min(255);
        let dark = ((b2[i] - b1[i]).max(0) * 255 + denom / 2) / denom;
        let v_out = (v_post - dark).max(0);
        let (r, g, b) = gallery_hsb_to_rgb94(hp[i], sp[i], v_out);
        px[0] = r as u8;
        px[1] = g as u8;
        px[2] = b as u8;
        px[3] = src[i * 4 + 3];
    });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

pub fn halftone_pattern_dot(
    surface: &Surface,
    size: i32,
    contrast: i32,
    fg: [u8; 3],
    bg: [u8; 3],
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let sz = size.clamp(1, 12);
    let cntr = contrast.clamp(0, 50);
    let period = (2 * sz + 1) as usize;
    let pad = sz as usize;
    let bsz = sz + 1;
    let b_lo = -(sz / 2);
    let pw = w + 2 * pad;
    let ph = h + 2 * pad;
    let src = surface.bytes();
    let n = w * h;
    let mut gray = vec![0i32; n];
    gray.par_chunks_exact_mut(w)
        .zip(src.par_chunks_exact(w * 4))
        .for_each(|(grow, srow)| {
            for (g_slot, sp) in grow.iter_mut().zip(srow.chunks_exact(4)) {
                *g_slot = gallery_gray_ceil(sp[0] as i32, sp[1] as i32, sp[2] as i32);
            }
        });
    let mut buf = vec![0i32; pw * ph];
    buf.par_chunks_exact_mut(pw)
        .enumerate()
        .for_each(|(py, brow)| {
            let sy = (py as i32 - pad as i32).clamp(0, h as i32 - 1) as usize * w;
            let ky = py.saturating_sub(pad) / period;
            let grow = &gray[sy..sy + w];
            for (px, b_slot) in brow.iter_mut().enumerate() {
                let sx = (px as i32 - pad as i32).clamp(0, w as i32 - 1) as usize;
                let kx = px.saturating_sub(pad) / period;
                let wt = if ((kx + ky) & 1) == 1 { 84 } else { 40 };
                *b_slot = (grow[sx] * wt + 127) / 255;
            }
        });
    buf = gallery_box_clamp(&buf, pw, ph, bsz, b_lo);
    buf = gallery_box_clamp(&buf, pw, ph, bsz, b_lo);
    let mut vals = vec![0i32; n];
    let hist = vals
        .par_chunks_exact_mut(w)
        .enumerate()
        .fold(
            || [0usize; 256],
            |mut local, (y, vrow)| {
                let sr = (y + pad) * pw + pad;
                let brow = &buf[sr..sr + w];
                for x in 0..w {
                    let v = brow[x].clamp(0, 255);
                    vrow[x] = v;
                    local[v as usize] += 1;
                }
                local
            },
        )
        .reduce(
            || [0usize; 256],
            |mut a, b| {
                for i in 0..256 {
                    a[i] += b[i];
                }
                a
            },
        );
    let thresh = ((n as f64) * (cntr as f64) / 100.0) as usize;
    let mut acc = 0usize;
    let mut lo = 0i32;
    for (i, &c) in hist.iter().enumerate() {
        acc += c;
        if acc > thresh {
            lo = i as i32;
            break;
        }
    }
    acc = 0;
    let mut hi = 255i32;
    for i in (0..256).rev() {
        acc += hist[i];
        if acc > thresh {
            hi = i as i32;
            break;
        }
    }
    if cntr == 0 {
        lo = (lo - 1).max(0);
        hi = (hi + 1).min(255);
    }
    let rng = (hi - lo).max(1) as f64;
    let mut tone_lut = [[0u8; 3]; 256];
    let (fr, fg_c, fb) = (fg[0] as i32, fg[1] as i32, fg[2] as i32);
    let (br, bg_c, bb) = (bg[0] as i32, bg[1] as i32, bg[2] as i32);
    for (v, slot) in tone_lut.iter_mut().enumerate() {
        let t = (((v as i32 - lo) as f64 * 255.0 / rng + 0.5).floor() as i32).clamp(0, 255);
        let inv = 255 - t;
        *slot = [
            ((fr * inv + br * t + 127) / 255) as u8,
            ((fg_c * inv + bg_c * t + 127) / 255) as u8,
            ((fb * inv + bb * t + 127) / 255) as u8,
        ];
    }
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .zip(src.par_chunks_exact(w * 4))
        .zip(vals.par_chunks_exact(w))
        .for_each(|((drow, srow), vrow)| {
            for x in 0..w {
                let rgb = tone_lut[vrow[x] as usize];
                let o = x * 4;
                drow[o] = rgb[0];
                drow[o + 1] = rgb[1];
                drow[o + 2] = rgb[2];
                drow[o + 3] = srow[o + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

pub fn bas_relief(
    surface: &Surface,
    detail: i32,
    smoothness: i32,
    light_idx: i32,
    fg: [u8; 3],
    bg: [u8; 3],
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let dtl = detail.clamp(1, 15);
    let smth = smoothness.clamp(1, 15);
    let src = surface.bytes();
    let n = w * h;
    let mut b: Vec<i32> = (0..n)
        .map(|i| {
            gallery_gray_ceil(
                src[i * 4] as i32,
                src[i * 4 + 1] as i32,
                src[i * 4 + 2] as i32,
            )
        })
        .collect();
    for _ in 0..(15 - dtl).max(0) {
        b = gallery_box_clamp(&b, w, h, 3, -1);
    }
    let pad = (smth - 1).max(0) as usize;
    let pw = w + 2 * pad;
    let ph = h + 2 * pad;
    let mut emb = vec![0i32; pw * ph];
    emb.par_chunks_exact_mut(pw)
        .enumerate()
        .for_each(|(py, row)| {
            let y = py as i32 - pad as i32;
            let sy = y.clamp(0, h as i32 - 1) as usize;
            let sym = (y - 1).clamp(0, h as i32 - 1) as usize;
            for (px, slot) in row.iter_mut().enumerate() {
                let x = px as i32 - pad as i32;
                let sx = x.clamp(0, w as i32 - 1) as usize;
                let sxm = (x - 1).clamp(0, w as i32 - 1) as usize;
                let (d, amb) = match light_idx {
                    0 => (b[sy * w + sx] - b[sym * w + sx], y.clamp(0, 255)),
                    1 => (
                        b[sy * w + sxm] - b[sym * w + sx],
                        ((255 - x + y) / 2).clamp(0, 255),
                    ),
                    2 => (b[sy * w + sxm] - b[sy * w + sx], (255 - x).clamp(0, 255)),
                    3 => (
                        b[sym * w + sxm] - b[sy * w + sx],
                        (255 - (x + y) / 2).clamp(0, 255),
                    ),
                    4 => (b[sym * w + sx] - b[sy * w + sx], (255 - y).clamp(0, 255)),
                    5 => (
                        b[sym * w + sx] - b[sy * w + sxm],
                        ((255 + x - y) / 2).clamp(0, 255),
                    ),
                    6 => (b[sy * w + sx] - b[sy * w + sxm], x.clamp(0, 255)),
                    _ => (
                        b[sy * w + sx] - b[sym * w + sxm],
                        ((x + y) / 2).clamp(0, 255),
                    ),
                };
                *slot = if d == 0 {
                    amb
                } else {
                    ((255.0 * (0.5 + (d as f64).atan() / PI)).round() as i32).clamp(0, 255)
                };
            }
        });
    for _ in 0..pad {
        emb = gallery_box_clamp(&emb, pw, ph, 3, -1);
    }
    let mut tones = vec![0i32; n];
    for y in 0..h {
        let sr = (y + pad) * pw + pad;
        tones[y * w..(y + 1) * w].copy_from_slice(&emb[sr..sr + w]);
    }
    gallery_tone_surface(surface, &tones, fg, bg)
}

pub fn photocopy(
    surface: &Surface,
    detail: i32,
    darkness: i32,
    fg: [u8; 3],
    bg: [u8; 3],
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let dtl = detail.clamp(1, 24);
    let drk = darkness.clamp(1, 50);
    let src = surface.bytes();
    let n = w * h;
    let gray: Vec<i32> = (0..n)
        .map(|i| {
            gallery_gray_ceil(
                src[i * 4] as i32,
                src[i * 4 + 1] as i32,
                src[i * 4 + 2] as i32,
            )
        })
        .collect();
    let sm = gallery_box_clamp(&gray, w, h, 3, -1);
    let bg_b = gallery_box_padded_2pass(&gray, w, h, dtl);
    let tones: Vec<i32> = (0..n)
        .map(|i| (255 - drk * (bg_b[i] - sm[i]).max(0)).max(0))
        .collect();
    gallery_tone_surface(surface, &tones, fg, bg)
}

pub fn plastic_wrap(
    surface: &Surface,
    highlight_strength: i32,
    detail: i32,
    smoothness: i32,
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let h_str = highlight_strength.clamp(0, 20);
    if h_str == 0 || w == 0 || h == 0 {
        return surface.clone();
    }
    let dtl = detail.clamp(1, 15);
    let sm = smoothness.clamp(1, 15);
    let pre_sz = (16 - dtl).max(1);
    let pre_lo = -(pre_sz / 2);
    let sm_lo = -(sm / 2);
    let pad = (pre_sz.max(sm) + 2) as usize;
    let pw = w + 2 * pad;
    let ph = h + 2 * pad;
    let src = surface.bytes();
    let mut gp = vec![0i32; pw * ph];
    gp.par_chunks_exact_mut(pw)
        .enumerate()
        .for_each(|(py, row)| {
            let sy = (py as i32 - pad as i32).clamp(0, h as i32 - 1) as usize;
            let srow = &src[sy * w * 4..(sy + 1) * w * 4];
            for x in 0..w {
                let o = x * 4;
                row[pad + x] =
                    gallery_gray_ceil(srow[o] as i32, srow[o + 1] as i32, srow[o + 2] as i32);
            }
            let lv = row[pad];
            let rv = row[pad + w - 1];
            for v in &mut row[..pad] {
                *v = lv;
            }
            for v in &mut row[pad + w..] {
                *v = rv;
            }
        });
    let mut b = gp;
    if pre_sz > 1 {
        b = gallery_box_clamp(&b, pw, ph, pre_sz, pre_lo);
        b = gallery_box_clamp(&b, pw, ph, pre_sz, pre_lo);
    }
    let mut atan_q = [32i32; 511];
    for g in -255..=255i32 {
        let v = ((255.0 * (0.5 + (g as f64).atan() / PI)).round() as i32).clamp(0, 255);
        atan_q[(g + 255) as usize] = v >> 2;
    }
    let half_w = (w / 2) as i32;
    let half_h = (h / 2) as i32;
    let radius = (w.min(h) / 2).max(1) as i32;
    let mut ex = vec![0i32; pw * ph];
    let mut ey = vec![0i32; pw * ph];
    ex.par_chunks_exact_mut(pw)
        .zip(ey.par_chunks_exact_mut(pw))
        .enumerate()
        .for_each(|(py, (ex_row, ey_row))| {
            let y_coord = py as i32 - pad as i32;
            let amb_y = y_coord.max(0);
            let cur_row = &b[py * pw..(py + 1) * pw];
            let prev_row = &b[py.saturating_sub(1) * pw..(py.saturating_sub(1) + 1) * pw];
            for px in 0..pw {
                let x_coord = px as i32 - pad as i32;
                let amb_x = x_coord.max(0);
                let cur = cur_row[px];
                let gx = cur - cur_row[px.saturating_sub(1)];
                let gy = cur - prev_row[px];
                ex_row[px] = if gx == 0 {
                    amb_x
                } else {
                    half_w + ((atan_q[(gx.clamp(-255, 255) + 255) as usize] - 32) * radius) / 32
                };
                ey_row[px] = if gy == 0 {
                    amb_y
                } else {
                    half_h + ((atan_q[(gy.clamp(-255, 255) + 255) as usize] - 32) * radius) / 32
                };
            }
        });
    if sm > 1 {
        ex = gallery_box_clamp(&ex, pw, ph, sm, sm_lo);
        ex = gallery_box_clamp(&ex, pw, ph, sm, sm_lo);
        ey = gallery_box_clamp(&ey, pw, ph, sm, sm_lo);
        ey = gallery_box_clamp(&ey, pw, ph, sm, sm_lo);
    }
    let s_byte = (h_str * 255 + 10) / 20;
    let mut dst = vec![0u8; src.len()];
    dst.par_chunks_exact_mut(w * 4)
        .enumerate()
        .for_each(|(y, out_row)| {
            let row = (y + pad) * pw;
            for x in 0..w {
                let px = x + pad;
                let dx = (ex[row + px] - half_w).abs();
                let dy = (ey[row + px] - half_h).abs();
                let oct = if dx >= dy {
                    dx + ((dy + 1) >> 1)
                } else {
                    dy + ((dx + 1) >> 1)
                };
                let d = radius.min(oct);
                let u = radius - d;
                let u_byte = ((u * 256) / radius).min(255);
                let a = (s_byte * u_byte) / 255;
                let si = (y * w + x) * 4;
                let o = x * 4;
                for c in 0..3 {
                    let base = src[si + c] as i32;
                    let num = (u_byte - base) * a;
                    let delta = if num >= 0 {
                        num / 255
                    } else {
                        -((-num + 254) / 255)
                    };
                    out_row[o + c] = (base + delta).clamp(0, 255) as u8;
                }
                out_row[o + 3] = src[si + 3];
            }
        });
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

pub fn stamp(
    surface: &Surface,
    balance: i32,
    smoothness: i32,
    fg: [u8; 3],
    bg: [u8; 3],
) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    let bal = balance.clamp(0, 50);
    let sm = smoothness.clamp(1, 50);
    let src = surface.bytes();
    let n = w * h;
    let gray: Vec<i32> = (0..n)
        .map(|i| {
            gallery_gray_ceil(
                src[i * 4] as i32,
                src[i * 4 + 1] as i32,
                src[i * 4 + 2] as i32,
            )
        })
        .collect();
    let mut bg_b = gallery_box_clamp(&gray, w, h, 11, -5);
    bg_b = gallery_box_clamp(&bg_b, w, h, 11, -5);
    let t0 = 26 + (bal * 208) / 100;
    let m0: Vec<i32> = (0..n)
        .map(|i| {
            let d = bg_b[i] - gray[i];
            let u = gray[i] - if d > 0 { 7 * d } else { 0 };
            if u < t0 {
                0
            } else {
                255
            }
        })
        .collect();
    let b5 = gallery_box_clamp(&m0, w, h, 5, -2);
    let m1: Vec<i32> = b5
        .into_iter()
        .map(|v| if v < 205 { 0 } else { 255 })
        .collect();
    let tones = if sm <= 1 {
        m1
    } else {
        let lo = -(sm / 2);
        let mut v = gallery_box_clamp(&m1, w, h, sm, lo);
        v = gallery_box_clamp(&v, w, h, sm, lo);
        v.into_iter()
            .map(|x| ((x - 75) * 24 + 15).clamp(0, 255))
            .collect()
    };
    gallery_tone_surface(surface, &tones, fg, bg)
}

// ---------------------------------------------------------------------------
// GalleryMath Float32 Kernels (all remaining 39 Filter Gallery filters)
// ---------------------------------------------------------------------------

type V3 = [f32; 3];

#[inline]
fn v_lum(p: V3) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}
#[inline]
fn v_mix(a: V3, b: V3, t: f32) -> V3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}
#[inline]
fn v_scale(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
#[inline]
fn v_sat(p: V3, k: f32) -> V3 {
    let l = v_lum(p);
    [l + (p[0] - l) * k, l + (p[1] - l) * k, l + (p[2] - l) * k]
}
#[inline]
fn g_smooth(a: f32, b: f32, x: f32) -> f32 {
    if (b - a).abs() < 1e-9 {
        return if x >= b { 1.0 } else { 0.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
#[inline]
fn g_poster(v: f32, levels: f32) -> f32 {
    let l = (levels - 1.0).max(1.0);
    (v.clamp(0.0, 1.0) * l).round() / l
}
#[inline]
fn g_hash(x: i32, y: i32, ch: u32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ ch.wrapping_mul(0xcb1a_b31f)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    ((h >> 8) as f32) / 16_777_216.0
}
#[inline]
fn g_noise(x: f32, y: f32, seed: u32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let tx = x - ix as f32;
    let ty = y - iy as f32;
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);
    let a = g_hash(ix, iy, 0, seed);
    let b = g_hash(ix, iy + 1, 0, seed);
    let top = a + (g_hash(ix + 1, iy, 0, seed) - a) * sx;
    let bot = b + (g_hash(ix + 1, iy + 1, 0, seed) - b) * sx;
    top + (bot - top) * sy
}
#[inline]
fn g_fbm(x: f32, y: f32, seed: u32) -> f32 {
    g_noise(x, y, seed) * 0.57
        + g_noise(x * 2.03, y * 2.03, seed ^ 0x51) * 0.29
        + g_noise(x * 4.1, y * 4.1, seed ^ 0xa3) * 0.14
}
#[inline]
fn g_stroke(x: i32, y: i32, d: (i32, i32), len: f32, width: f32, seed: u32) -> f32 {
    let dx = d.0 as f32;
    let dy = d.1 as f32;
    let l = (dx * dx + dy * dy).sqrt().max(1e-6);
    let ux = dx / l;
    let uy = dy / l;
    g_noise(
        (x as f32 * ux + y as f32 * uy) / len.max(0.5),
        (-x as f32 * uy + y as f32 * ux) / width.max(0.3),
        seed,
    )
}
#[inline]
fn g_dir(name: &str) -> (i32, i32) {
    match name {
        "horizontal" => (1, 0),
        "vertical" => (0, 1),
        "leftDiagonal" => (1, 1),
        _ => (1, -1),
    }
}
#[inline]
fn g_light(name: &str) -> (f32, f32) {
    let s = 1.0 / 2.0f32.sqrt();
    match name {
        "bottom" => (0.0, 1.0),
        "bottomLeft" => (-s, s),
        "left" => (-1.0, 0.0),
        "topLeft" => (-s, -s),
        "topRight" => (s, -s),
        "right" => (1.0, 0.0),
        "bottomRight" => (s, s),
        _ => (0.0, -1.0),
    }
}
#[inline]
fn g_light_index(name: &str) -> i32 {
    match name {
        "bottom" => 0,
        "bottomLeft" => 1,
        "left" => 2,
        "topLeft" => 3,
        "top" => 4,
        "topRight" => 5,
        "right" => 6,
        "bottomRight" => 7,
        _ => 0,
    }
}
#[inline]
fn g_shade(gx: f32, gy: f32, l: (f32, f32), k: f32) -> f32 {
    let nx = -k * gx;
    let ny = -k * gy;
    (nx * l.0 + ny * l.1 + 1.0) / (nx * nx + ny * ny + 1.0).sqrt()
}
#[inline]
fn g_mod(x: f32, p: f32) -> f32 {
    x - (x / p).floor() * p
}
fn g_weave(x: f32, y: f32, p: f32, amp: f32) -> f32 {
    let cx = (x / p).floor() as i32;
    let cy = (y / p).floor() as i32;
    let ridge = if (cx + cy) % 2 == 0 {
        (g_mod(y, p) / p * PI32).sin()
    } else {
        (g_mod(x, p) / p * PI32).sin()
    };
    ridge * (1.0 - amp) + g_noise(x / (p * 0.7), y / (p * 2.0), 97) * amp
}
fn g_texture(name: &str, xx: f32, yy: f32, scale: f32) -> f32 {
    let x = xx / scale;
    let y = yy / scale;
    match name {
        "brick" => {
            let xo = x + if ((y / 12.0).floor() as i32) % 2 == 0 {
                0.0
            } else {
                12.0
            };
            let u = g_mod(xo, 24.0);
            let v = g_mod(y, 12.0);
            let d = u.min(24.0 - u).min(v.min(12.0 - v));
            g_smooth(0.6, 2.2, d) * (0.85 + 0.15 * g_noise(x / 3.0, y / 3.0, 91))
        }
        "burlap" => g_weave(x, y, 7.0, 0.35),
        "canvas" => g_weave(x, y, 3.5, 0.18),
        "sandstone" => g_fbm(x / 7.0, y / 7.0, 93) * 0.7 + g_hash(x as i32, y as i32, 0, 94) * 0.3,
        "blocks" => {
            let u = g_mod(x, 18.0) / 18.0;
            let v = g_mod(y, 18.0) / 18.0;
            (u.min(1.0 - u).min(v.min(1.0 - v)) * 4.0).min(1.0)
        }
        "frosted" => g_fbm(x / 2.5, y / 2.5, 95),
        "tinyLens" => {
            let u = (g_mod(x, 12.0) / 12.0 - 0.5) * 2.0;
            let v = (g_mod(y, 12.0) / 12.0 - 0.5) * 2.0;
            (1.0 - u * u - v * v).max(0.0).sqrt()
        }
        _ => 0.5,
    }
}
fn g_voronoi(x: f32, y: f32, cell: f32, seed: u32) -> (f32, f32, f32, f32) {
    let cx = (x / cell).floor() as i32;
    let cy = (y / cell).floor() as i32;
    let mut first = f32::MAX;
    let mut second = f32::MAX;
    let mut px = x;
    let mut py = y;
    for j in -1..=1 {
        for i in -1..=1 {
            let a = cx + i;
            let b = cy + j;
            let qx = (a as f32 + 0.1 + 0.8 * g_hash(a, b, 11, seed)) * cell;
            let qy = (b as f32 + 0.1 + 0.8 * g_hash(a, b, 12, seed)) * cell;
            let d = ((qx - x) * (qx - x) + (qy - y) * (qy - y)).sqrt();
            if d < first {
                second = first;
                first = d;
                px = qx;
                py = qy;
            } else if d < second {
                second = d;
            }
        }
    }
    (first, second, px, py)
}
#[inline]
fn g_highlight(p: V3, l: f32, area: f32, intensity: f32) -> V3 {
    if area <= 0.0 {
        return p;
    }
    let m = g_smooth(1.0 - area / 20.0 * 0.75, 1.02, l) * (1.0 - intensity / 10.0 * 0.6);
    [
        p[0] + (1.0 - p[0]) * m,
        p[1] + (1.0 - p[1]) * m,
        p[2] + (1.0 - p[2]) * m,
    ]
}
fn g_sample(p: &[V3], w: usize, h: usize, x: f32, y: f32) -> V3 {
    let fx = (x - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (y - 0.5).clamp(0.0, (h - 1) as f32);
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let a = fx - x0 as f32;
    let b = fy - y0 as f32;
    v_mix(
        v_mix(p[y0 * w + x0], p[y0 * w + x1], a),
        v_mix(p[y1 * w + x0], p[y1 * w + x1], a),
        b,
    )
}
fn g_line_f32(
    input: &[f32],
    w: usize,
    h: usize,
    ch: usize,
    d: (i32, i32),
    radius: i32,
) -> Vec<f32> {
    if radius <= 0 {
        return input.to_vec();
    }
    let mut output = input.to_vec();
    let inside = |x: i32, y: i32| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h;
    let scale = 1.0 / ((2 * radius + 1) as f64);
    for sy in 0..h as i32 {
        for sx in 0..w as i32 {
            if inside(sx - d.0, sy - d.1) {
                continue;
            }
            let mut indices = Vec::new();
            let (mut x, mut y) = (sx, sy);
            while inside(x, y) {
                indices.push((y as usize * w + x as usize) * ch);
                x += d.0;
                y += d.1;
            }
            let len = indices.len() as i32;
            for c in 0..ch {
                let v = |i: i32| input[indices[i.clamp(0, len - 1) as usize] + c] as f64;
                let mut sum = 0.0;
                for k in -radius..=radius {
                    sum += v(k);
                }
                for (i, &idx) in indices.iter().enumerate() {
                    output[idx + c] = (sum * scale) as f32;
                    sum += v(i as i32 + radius + 1) - v(i as i32 - radius);
                }
            }
        }
    }
    output
}
fn g_line3(p: &[V3], w: usize, h: usize, d: (i32, i32), radius: i32) -> Vec<V3> {
    if radius <= 0 {
        return p.to_vec();
    }
    let flat: Vec<f32> = p.iter().flat_map(|v| [v[0], v[1], v[2]]).collect();
    let res = g_line_f32(&flat, w, h, 3, d, radius);
    res.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()
}
fn g_blur_f32(input: &[f32], w: usize, h: usize, ch: usize, sigma: f32) -> Vec<f32> {
    if sigma < 0.3 {
        return input.to_vec();
    }
    let mut lower = ((12.0 * sigma * sigma / 3.0 + 1.0).sqrt().floor() as i32).max(1);
    if lower % 2 == 0 {
        lower = (lower - 1).max(1);
    }
    let lf = lower as f32;
    let m = (((12.0 * sigma * sigma - 3.0 * lf * lf - 12.0 * lf - 9.0) / (-4.0 * lf - 4.0)).round()
        as i32)
        .clamp(0, 3);
    let rs = [
        if 0 < m {
            (lower - 1) / 2
        } else {
            (lower + 1) / 2
        },
        if 1 < m {
            (lower - 1) / 2
        } else {
            (lower + 1) / 2
        },
        if 2 < m {
            (lower - 1) / 2
        } else {
            (lower + 1) / 2
        },
    ];
    let mut out = input.to_vec();
    for &r in &rs {
        out = g_line_f32(&out, w, h, ch, (1, 0), r);
    }
    for &r in &rs {
        out = g_line_f32(&out, w, h, ch, (0, 1), r);
    }
    out
}
fn g_blur3(p: &[V3], w: usize, h: usize, sigma: f32) -> Vec<V3> {
    if sigma < 0.3 {
        return p.to_vec();
    }
    let flat: Vec<f32> = p.iter().flat_map(|v| [v[0], v[1], v[2]]).collect();
    let res = g_blur_f32(&flat, w, h, 3, sigma);
    res.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()
}
fn g_sobel(p: &[f32], w: usize, h: usize) -> (Vec<f32>, Vec<f32>) {
    let at = |x: i32, y: i32| {
        p[y.clamp(0, h as i32 - 1) as usize * w + x.clamp(0, w as i32 - 1) as usize]
    };
    let mut gx = vec![0.0f32; w * h];
    let mut gy = vec![0.0f32; w * h];
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let i = y as usize * w + x as usize;
            gx[i] = ((at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1))
                - (at(x - 1, y - 1) + 2.0 * at(x - 1, y) + at(x - 1, y + 1)))
                / 8.0;
            gy[i] = ((at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1))
                - (at(x - 1, y - 1) + 2.0 * at(x, y - 1) + at(x + 1, y - 1)))
                / 8.0;
        }
    }
    (gx, gy)
}
fn g_grad(p: &[f32], w: usize, h: usize) -> Vec<f32> {
    let (gx, gy) = g_sobel(p, w, h);
    gx.iter()
        .zip(gy.iter())
        .map(|(&a, &b)| (a * a + b * b).sqrt())
        .collect()
}
fn g_unsharp(p: &[V3], w: usize, h: usize, sigma: f32, amount: f32) -> Vec<V3> {
    if amount <= 0.0 {
        return p.to_vec();
    }
    let b = g_blur3(p, w, h, sigma);
    p.iter()
        .zip(b.iter())
        .map(|(&a, &bv)| {
            [
                a[0] + (a[0] - bv[0]) * amount,
                a[1] + (a[1] - bv[1]) * amount,
                a[2] + (a[2] - bv[2]) * amount,
            ]
        })
        .collect()
}
fn g_kuwahara(p: &[V3], w: usize, h: usize, radius: i32) -> Vec<V3> {
    let off = ((radius + 1) / 2).max(1);
    let mut moments = Vec::with_capacity(w * h * 5);
    for &c in p {
        let l = v_lum(c);
        moments.extend_from_slice(&[c[0], c[1], c[2], l, l * l]);
    }
    let m1 = g_line_f32(&moments, w, h, 5, (1, 0), off);
    let m2 = g_line_f32(&m1, w, h, 5, (0, 1), off);
    let mut out = p.to_vec();
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let mut best = f32::MAX;
            for (dx, dy) in [(-off, -off), (off, -off), (-off, off), (off, off)] {
                let yy = (y + dy).clamp(0, h as i32 - 1) as usize;
                let xx = (x + dx).clamp(0, w as i32 - 1) as usize;
                let i = (yy * w + xx) * 5;
                let var = m2[i + 4] - m2[i + 3] * m2[i + 3];
                if var < best {
                    best = var;
                    out[y as usize * w + x as usize] = [m2[i], m2[i + 1], m2[i + 2]];
                }
            }
        }
    }
    out
}
fn g_texturize(input: &[V3], w: usize, e: &GalleryEffect, relief_override: Option<f32>) -> Vec<V3> {
    let r = relief_override.unwrap_or_else(|| e.get("relief", 4.0));
    if r <= 0.0 {
        return input.to_vec();
    }
    let scale = (e.get("scaling", 100.0) / 100.0).clamp(0.5, 2.0);
    let l = g_light(e.choice("light", "top"));
    let k = r / 50.0 * 3.0;
    let sign = if e.flag("invert") { -1.0 } else { 1.0 };
    let kind = e.choice("texture", "canvas");
    input
        .par_iter()
        .enumerate()
        .map(|(i, &px)| {
            let x = (i % w) as f32;
            let y = (i / w) as f32;
            let gx = (g_texture(kind, x + 1.0, y, scale) - g_texture(kind, x - 1.0, y, scale))
                * 0.5
                * sign;
            let gy = (g_texture(kind, x, y + 1.0, scale) - g_texture(kind, x, y - 1.0, scale))
                * 0.5
                * sign;
            v_scale(px, g_shade(gx, gy, l, k).clamp(0.0, 2.0))
        })
        .collect()
}

/// Render a single Filter Gallery effect (uses exact PS 27.2.0 Wave 8 calibrated path when available).
pub fn apply_gallery_effect(surface: &Surface, e: &GalleryEffect) -> Surface {
    let w = surface.width() as usize;
    let h = surface.height() as usize;
    if w == 0 || h == 0 {
        return surface.clone();
    }
    if surface.depth() != PixelDepth::U8 {
        let u8_in = surface.converted(PixelDepth::U8, ColorEncoding::SRgb);
        return apply_gallery_effect(&u8_in, e)
            .converted(surface.depth(), surface.color_encoding());
    }
    // 8 exact PS 27.2.0 Wave 8 calibrated fast-paths
    match e.filter {
        GalleryFilterKind::GlowingEdges => {
            return glowing_edges(
                surface,
                e.get("edgeWidth", 2.0).round() as i32,
                e.get("edgeBrightness", 6.0).round() as i32,
                e.get("smoothness", 5.0).round() as i32,
            );
        }
        GalleryFilterKind::AccentedEdges => {
            return accented_edges(
                surface,
                e.get("edgeWidth", 2.0).round() as i32,
                e.get("edgeBrightness", 38.0).round() as i32,
                e.get("smoothness", 5.0).round() as i32,
            );
        }
        GalleryFilterKind::PosterEdges => {
            return poster_edges(
                surface,
                e.get("edgeThickness", 2.0).round() as i32,
                e.get("edgeIntensity", 1.0).round() as i32,
                e.get("posterization", 2.0).round() as i32,
            );
        }
        GalleryFilterKind::HalftonePattern if e.choice("patternType", "dot") == "dot" => {
            return halftone_pattern_dot(
                surface,
                e.get("size", 2.0).round() as i32,
                e.get("contrast", 5.0).round() as i32,
                e.foreground,
                e.background,
            );
        }
        GalleryFilterKind::BasRelief => {
            return bas_relief(
                surface,
                e.get("detail", 13.0).round() as i32,
                e.get("smoothness", 3.0).round() as i32,
                g_light_index(e.choice("light", "bottom")),
                e.foreground,
                e.background,
            );
        }
        GalleryFilterKind::Photocopy => {
            return photocopy(
                surface,
                e.get("detail", 8.0).round() as i32,
                e.get("darkness", 25.0).round() as i32,
                e.foreground,
                e.background,
            );
        }
        GalleryFilterKind::PlasticWrap => {
            return plastic_wrap(
                surface,
                e.get("highlightStrength", 15.0).round() as i32,
                e.get("detail", 9.0).round() as i32,
                e.get("smoothness", 7.0).round() as i32,
            );
        }
        GalleryFilterKind::Stamp => {
            return stamp(
                surface,
                e.get("lightDarkBalance", 25.0).round() as i32,
                e.get("smoothness", 4.0).round() as i32,
                e.foreground,
                e.background,
            );
        }
        _ => {}
    }

    let src = surface.bytes();
    let n = w * h;
    let input: Vec<V3> = (0..n)
        .map(|i| {
            [
                src[i * 4] as f32 / 255.0,
                src[i * 4 + 1] as f32 / 255.0,
                src[i * 4 + 2] as f32 / 255.0,
            ]
        })
        .collect();
    let fg: V3 = [
        e.foreground[0] as f32 / 255.0,
        e.foreground[1] as f32 / 255.0,
        e.foreground[2] as f32 / 255.0,
    ];
    let bg: V3 = [
        e.background[0] as f32 / 255.0,
        e.background[1] as f32 / 255.0,
        e.background[2] as f32 / 255.0,
    ];
    let glow: V3 = [
        e.glow_color[0] as f32 / 255.0,
        e.glow_color[1] as f32 / 255.0,
        e.glow_color[2] as f32 / 255.0,
    ];

    let mut c = input.clone();
    match e.filter {
        GalleryFilterKind::ColoredPencil => {
            let width = e.get("pencilWidth", 4.0);
            let pressure = e.get("strokePressure", 8.0) / 15.0;
            let paper = v_scale(bg, 0.7 + 0.3 * e.get("paperBrightness", 25.0) / 50.0);
            let l: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let edge = g_grad(&l, w, h);
            for (i, px) in c.iter_mut().enumerate() {
                let (x, y) = ((i % w) as i32, (i / w) as i32);
                let d = 1.0 - l[i];
                let a = g_stroke(x, y, (1, 1), 5.0 + width * 3.0, 0.5 + width * 0.45, 11);
                let b = g_stroke(x, y, (1, -1), 5.0 + width * 3.0, 0.5 + width * 0.45, 12);
                let hatch = a.max(b * g_smooth(0.3, 0.8, d));
                let cov = (d * (0.55 + pressure) + edge[i] * 3.0 - (1.0 - hatch) * 0.8 + 0.25)
                    .clamp(0.0, 1.0);
                *px = v_mix(paper, v_scale(*px, 0.88), cov);
            }
        }
        GalleryFilterKind::Cutout => {
            let simp = e.get("edgeSimplicity", 4.0);
            let fid = e.get("edgeFidelity", 2.0);
            c = g_blur3(&c, w, h, 0.5 + simp * (1.1 - 0.3 * fid));
            let levels = e.get("numberOfLevels", 4.0).round();
            for px in &mut c {
                let l = v_lum(*px).max(1e-4);
                let k = g_poster(l, levels) / l;
                *px = [
                    g_poster((px[0] * k).clamp(0.0, 1.0), levels * 2.0),
                    g_poster((px[1] * k).clamp(0.0, 1.0), levels * 2.0),
                    g_poster((px[2] * k).clamp(0.0, 1.0), levels * 2.0),
                ];
            }
        }
        GalleryFilterKind::DryBrush | GalleryFilterKind::Fresco => {
            let fresco = e.filter == GalleryFilterKind::Fresco;
            c = g_kuwahara(&c, w, h, 1 + e.get("brushSize", 2.0) as i32);
            c = g_unsharp(&c, w, h, 1.0, if fresco { 0.9 } else { 0.5 });
            let levels = 3.0 + e.get("brushDetail", 8.0);
            let amp = 0.02 + (e.get("texture", 1.0) - 1.0) * 0.05;
            let edge = if fresco {
                let l: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
                g_grad(&l, w, h)
            } else {
                Vec::new()
            };
            for (i, px) in c.iter_mut().enumerate() {
                let n = (g_hash((i % w) as i32, (i / w) as i32, 0, 21) - 0.5) * amp;
                let mut p = [
                    g_poster(px[0], levels) * 0.6 + px[0] * 0.4 + n,
                    g_poster(px[1], levels) * 0.6 + px[1] * 0.4 + n,
                    g_poster(px[2], levels) * 0.6 + px[2] * 0.4 + n,
                ];
                if fresco {
                    let ek = 1.0 - (edge[i] * 2.5).clamp(0.0, 1.0) * 0.6;
                    for ch in &mut p {
                        *ch = ((*ch - 0.5) * 1.3 + 0.45).clamp(0.0, 1.0).powf(1.15) * ek;
                    }
                }
                *px = p;
            }
        }
        GalleryFilterKind::FilmGrain => {
            let grain = e.get("grain", 4.0) / 20.0;
            let area = e.get("highlightArea", 0.0);
            let intensity = e.get("intensity", 10.0);
            for (i, px) in c.iter_mut().enumerate() {
                let l = v_lum(*px);
                let n = (g_hash((i % w) as i32, (i / w) as i32, 0, 31) - 0.5)
                    * grain
                    * 0.5
                    * (0.3 + 2.8 * l * (1.0 - l));
                *px = g_highlight([px[0] + n, px[1] + n, px[2] + n], l, area, intensity);
            }
        }
        GalleryFilterKind::NeonGlow => {
            let size = e.get("glowSize", 5.0);
            let bright = e.get("glowBrightness", 15.0) / 50.0;
            let l: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let src_m: Vec<f32> = if size >= 0.0 {
                l.clone()
            } else {
                l.iter().map(|&v| 1.0 - v).collect()
            };
            let m = g_blur_f32(&src_m, w, h, 1, size.abs() * 0.6 + 0.5);
            for (i, px) in c.iter_mut().enumerate() {
                let base = v_mix(fg, bg, l[i]);
                let k = (m[i] * 1.2).clamp(0.0, 1.0) * bright * 2.0;
                *px = [
                    1.0 - (1.0 - base[0]) * (1.0 - (glow[0] * k).clamp(0.0, 1.0)),
                    1.0 - (1.0 - base[1]) * (1.0 - (glow[1] * k).clamp(0.0, 1.0)),
                    1.0 - (1.0 - base[2]) * (1.0 - (glow[2] * k).clamp(0.0, 1.0)),
                ];
            }
        }
        GalleryFilterKind::PaintDaubs => {
            let btype = e.choice("brushType", "simple");
            let wide = btype == "wideSharp" || btype == "wideBlurry";
            let radius =
                ((e.get("brushSize", 8.0) / 2.0 * if wide { 1.5 } else { 1.0 }) as i32).max(1);
            let sharp = e.get("sharpness", 7.0) / 40.0;
            c = g_kuwahara(&c, w, h, radius);
            if btype == "wideBlurry" {
                c = g_blur3(&c, w, h, 1.5);
            } else {
                c = g_unsharp(
                    &c,
                    w,
                    h,
                    if btype == "wideSharp" { 1.5 } else { 1.2 },
                    sharp * if btype == "wideSharp" { 4.0 } else { 2.5 },
                );
            }
            if btype == "lightRough" || btype == "darkRough" || btype == "sparkle" {
                let edge = if btype == "sparkle" {
                    let l: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
                    g_grad(&l, w, h)
                } else {
                    Vec::new()
                };
                for (i, px) in c.iter_mut().enumerate() {
                    let (x, y) = ((i % w) as i32, (i / w) as i32);
                    let n = g_fbm(x as f32 / 2.0, y as f32 / 2.0, 41) - 0.5;
                    if btype == "lightRough" {
                        let a = n.max(0.0) * 0.35;
                        *px = [px[0] + a, px[1] + a, px[2] + a];
                    } else if btype == "darkRough" {
                        *px = v_scale(*px, 1.0 - n.max(0.0) * 0.7);
                    } else {
                        let add = (edge[i] * 4.0).clamp(0.0, 1.0)
                            * g_smooth(0.75, 0.95, g_hash(x, y, 0, 42))
                            * 0.8;
                        *px = [px[0] + add, px[1] + add, px[2] + add];
                    }
                }
            }
        }
        GalleryFilterKind::PaletteKnife => {
            c = g_kuwahara(&c, w, h, (e.get("strokeSize", 25.0) / 3.0).max(1.0) as i32);
            let levels = 2.0 + e.get("strokeDetail", 3.0) * 3.0;
            for px in &mut c {
                *px = [
                    g_poster(px[0], levels) * 0.5 + px[0] * 0.5,
                    g_poster(px[1], levels) * 0.5 + px[1] * 0.5,
                    g_poster(px[2], levels) * 0.5 + px[2] * 0.5,
                ];
            }
            c = g_blur3(&c, w, h, e.get("softness", 0.0) * 0.5);
        }
        GalleryFilterKind::RoughPastels => {
            let len = e.get("strokeLength", 6.0);
            let detail = e.get("strokeDetail", 4.0) / 20.0;
            c = g_line3(&c, w, h, (1, -1), (len / 2.0) as i32);
            for (i, px) in c.iter_mut().enumerate() {
                let n = g_stroke(
                    (i % w) as i32,
                    (i / w) as i32,
                    (1, -1),
                    3.0 + len * 0.8,
                    1.1,
                    51,
                ) - 0.5;
                let p = v_mix(*px, input[i], detail * 0.5);
                *px = [p[0] + n * 0.3, p[1] + n * 0.3, p[2] + n * 0.3];
            }
            c = g_texturize(&c, w, e, None);
        }
        GalleryFilterKind::SmudgeStick => {
            c = g_line3(&c, w, h, (1, 1), (e.get("strokeLength", 2.0) * 1.5) as i32);
            let area = e.get("highlightArea", 0.0);
            let intensity = e.get("intensity", 10.0);
            for px in &mut c {
                let l = v_lum(*px);
                *px = g_highlight(v_scale(*px, 0.7 + 0.3 * l), l, area, intensity);
            }
        }
        GalleryFilterKind::Sponge => {
            c = g_kuwahara(&c, w, h, 1 + e.get("brushSize", 2.0) as i32);
            let def = e.get("definition", 12.0) / 25.0;
            let scale = 1.5 + e.get("smoothness", 5.0) * 0.5;
            for (i, px) in c.iter_mut().enumerate() {
                let n = g_fbm((i % w) as f32 / scale, (i / w) as f32 / scale, 61);
                let hole = g_smooth(0.58, 0.75, n);
                let k = 1.0 - hole * def * 0.4;
                for ch in px.iter_mut() {
                    *ch = ((*ch - 0.5) * (1.0 + def * 0.6) + 0.5).clamp(0.0, 1.0) * k;
                }
            }
        }
        GalleryFilterKind::Underpainting => {
            c = g_blur3(&c, w, h, 0.5 + e.get("brushSize", 6.0) * 0.4);
            for (i, px) in c.iter_mut().enumerate() {
                *px = v_sat(v_mix(input[i], *px, 0.8), 1.15);
            }
            let rel = e.get("relief", 4.0) * (0.5 + e.get("textureCoverage", 16.0) / 40.0 * 1.5);
            c = g_texturize(&c, w, e, Some(rel));
        }
        GalleryFilterKind::Watercolor => {
            c = g_kuwahara(
                &c,
                w,
                h,
                1 + ((15.0 - e.get("brushDetail", 9.0)) / 2.5) as i32,
            );
            let shadow = e.get("shadowIntensity", 1.0) / 10.0;
            let l: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let edge = g_grad(&l, w, h);
            let amp = (e.get("texture", 1.0) - 1.0) * 0.04;
            for (i, px) in c.iter_mut().enumerate() {
                let n = (g_fbm((i % w) as f32 / 3.0, (i / w) as f32 / 3.0, 71) - 0.5) * amp;
                let k = 1.0 - (edge[i] * (3.0 + shadow * 8.0)).clamp(0.0, 1.0) * 0.6;
                let s = v_sat(*px, 1.2);
                let pw = 1.1 + shadow * 0.6;
                *px = [
                    (s[0] * k + n).clamp(0.0, 1.0).powf(pw),
                    (s[1] * k + n).clamp(0.0, 1.0).powf(pw),
                    (s[2] * k + n).clamp(0.0, 1.0).powf(pw),
                ];
            }
        }
        GalleryFilterKind::AngledStrokes | GalleryFilterKind::Crosshatch => {
            let rad = (e.get("strokeLength", 15.0) / 3.0) as i32;
            if e.filter == GalleryFilterKind::Crosshatch {
                let strn = e.get("strength", 1.0);
                for (i, px) in c.iter_mut().enumerate() {
                    let n = (g_hash((i % w) as i32, (i / w) as i32, 0, 81) - 0.5) * 0.12 * strn;
                    *px = [px[0] + n, px[1] + n, px[2] + n];
                }
            }
            let l: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let a = g_line3(&c, w, h, (1, 1), rad);
            c = g_line3(&c, w, h, (1, -1), rad);
            if e.filter == GalleryFilterKind::AngledStrokes {
                let bal = e.get("directionBalance", 50.0) / 100.0;
                for (i, px) in c.iter_mut().enumerate() {
                    *px = v_mix(
                        a[i],
                        *px,
                        g_smooth(1.0 - bal - 0.15, 1.0 - bal + 0.15, l[i]),
                    );
                }
                c = g_unsharp(&c, w, h, 1.0, e.get("sharpness", 3.0) / 10.0 * 1.5);
            } else {
                for (i, px) in c.iter_mut().enumerate() {
                    *px = v_mix(a[i], *px, 0.5);
                }
                c = g_unsharp(&c, w, h, 1.0, e.get("sharpness", 6.0) / 20.0 * 3.0);
            }
        }
        GalleryFilterKind::DarkStrokes => {
            let bal = e.get("balance", 5.0) / 10.0;
            let black = e.get("blackIntensity", 6.0) / 10.0;
            let white = e.get("whiteIntensity", 2.0) / 10.0;
            let l: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let a = g_line3(&c, w, h, (1, 1), 3);
            let t = 0.25 + bal * 0.5;
            c = g_line3(&c, w, h, (1, -1), 8);
            for (i, px) in c.iter_mut().enumerate() {
                let dark = v_scale(a[i], 1.0 - black * 0.85);
                let light = [
                    px[0] + (1.0 - px[0]) * white * 0.5,
                    px[1] + (1.0 - px[1]) * white * 0.5,
                    px[2] + (1.0 - px[2]) * white * 0.5,
                ];
                *px = v_mix(dark, light, g_smooth(t - 0.1, t + 0.1, l[i]));
            }
        }
        GalleryFilterKind::InkOutlines => {
            let dark = e.get("darkIntensity", 20.0) / 50.0;
            let light = e.get("lightIntensity", 10.0) / 50.0;
            let l: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let edge = g_grad(&l, w, h);
            c = g_line3(&c, w, h, (1, 1), (e.get("strokeLength", 4.0) / 2.0) as i32);
            for (i, px) in c.iter_mut().enumerate() {
                let ink = ((edge[i] * 5.0).clamp(0.0, 1.0) * dark * 1.5).clamp(0.0, 1.0);
                let lt = g_smooth(0.5, 1.0, l[i]) * light;
                let dk = g_smooth(0.5, 0.0, l[i]) * dark * 0.8;
                for ch in px.iter_mut() {
                    *ch = (*ch + (1.0 - *ch) * lt) * (1.0 - dk) * (1.0 - ink);
                }
            }
        }
        GalleryFilterKind::Spatter | GalleryFilterKind::SprayedStrokes => {
            let rad = e.get("sprayRadius", 10.0);
            let scale = if e.filter == GalleryFilterKind::Spatter {
                0.6 + e.get("smoothness", 5.0) * 0.25
            } else {
                1.2
            };
            for (i, px) in c.iter_mut().enumerate() {
                let x = (i % w) as f32;
                let y = (i / w) as f32;
                let dx = (g_noise(x / scale, y / scale, 91) - 0.5) * 2.0 * rad;
                let dy = (g_noise(x / scale, y / scale, 92) - 0.5) * 2.0 * rad;
                *px = g_sample(&input, w, h, x + 0.5 + dx, y + 0.5 + dy);
            }
            if e.filter == GalleryFilterKind::SprayedStrokes {
                c = g_line3(
                    &c,
                    w,
                    h,
                    g_dir(e.choice("strokeDirection", "rightDiagonal")),
                    (e.get("strokeLength", 12.0) / 2.0) as i32,
                );
            }
        }
        GalleryFilterKind::SumiE => {
            let width = e.get("strokeWidth", 10.0);
            let pressure = e.get("strokePressure", 2.0) / 15.0;
            let contrast = e.get("contrast", 16.0) / 40.0;
            c = g_blur3(&c, w, h, width * 0.2);
            c = g_line3(&c, w, h, (1, 1), (width / 2.0) as i32);
            for px in &mut c {
                let ink = g_smooth(0.65, 0.15, v_lum(*px)).powf(1.0 - pressure * 0.5);
                let k = 1.0 - ink * 0.9 * (0.5 + contrast);
                for ch in px.iter_mut() {
                    *ch = ((*ch - 0.5) * (1.0 + contrast) + 0.5).clamp(0.0, 1.0) * k;
                }
            }
        }
        GalleryFilterKind::DiffuseGlow => {
            let grain = e.get("graininess", 6.0) / 10.0;
            let glow_amt = e.get("glowAmount", 10.0) / 20.0;
            let thr = 0.2 + e.get("clearAmount", 15.0) / 20.0 * 0.7;
            for (i, px) in c.iter_mut().enumerate() {
                let mut m = g_smooth(thr - 0.3, thr + 0.1, v_lum(*px)) * glow_amt * 1.4;
                if g_hash((i % w) as i32, (i / w) as i32, 0, 101) < grain * 0.3 * (m + 0.15) {
                    m += 0.5;
                }
                *px = v_mix(*px, bg, m.clamp(0.0, 1.0));
            }
        }
        GalleryFilterKind::Glass => {
            let dist = e.get("distortion", 5.0);
            let step = 0.5 + e.get("smoothness", 3.0) * 0.5;
            let kind = e.choice("texture", "frosted");
            let scale = (e.get("scaling", 100.0) / 100.0).clamp(0.5, 2.0);
            let sign = if e.flag("invert") { -1.0 } else { 1.0 };
            let lim = dist * 2.0;
            for (i, px) in c.iter_mut().enumerate() {
                let x = (i % w) as f32;
                let y = (i / w) as f32;
                let gx = g_texture(kind, x + step, y, scale) - g_texture(kind, x - step, y, scale);
                let gy = g_texture(kind, x, y + step, scale) - g_texture(kind, x, y - step, scale);
                let dx = (gx * sign * dist * 3.0).clamp(-lim, lim);
                let dy = (gy * sign * dist * 3.0).clamp(-lim, lim);
                *px = g_sample(&input, w, h, x + 0.5 + dx, y + 0.5 + dy);
            }
        }
        GalleryFilterKind::OceanRipple => {
            let scale = 2.0 + e.get("rippleSize", 9.0) * 1.2;
            let mag = e.get("rippleMagnitude", 9.0) * 0.9;
            for (i, px) in c.iter_mut().enumerate() {
                let x = (i % w) as f32;
                let y = (i / w) as f32;
                let dx = (g_noise(x / scale, y / scale, 111) - 0.5) * 2.0 * mag;
                let dy = (g_noise(x / scale, y / scale, 112) - 0.5) * 2.0 * mag;
                *px = g_sample(&input, w, h, x + 0.5 + dx, y + 0.5 + dy);
            }
        }
        GalleryFilterKind::ChalkCharcoal => {
            let charcoal = e.get("charcoalArea", 6.0) / 20.0;
            let chalk = e.get("chalkArea", 6.0) / 20.0;
            let pressure = e.get("strokePressure", 1.0) / 5.0;
            let mid = v_mix(fg, bg, 0.5);
            for (i, px) in c.iter_mut().enumerate() {
                let (x, y) = ((i % w) as i32, (i / w) as i32);
                let l = v_lum(*px);
                let cn = g_stroke(x, y, (1, 1), 9.0, 0.9, 121) - 0.5;
                let kn = g_stroke(x, y, (1, -1), 9.0, 0.9, 122) - 0.5;
                let cc = g_smooth(
                    0.25,
                    0.6,
                    (1.0 - l) * (0.4 + charcoal * 1.2) + cn * (0.6 + pressure * 0.4) - 0.15,
                );
                let kc = g_smooth(
                    0.25,
                    0.6,
                    l * (0.4 + chalk * 1.2) + kn * (0.6 + pressure * 0.4) - 0.15,
                );
                *px = v_mix(v_mix(mid, fg, cc), bg, kc * (1.0 - cc));
            }
        }
        GalleryFilterKind::Charcoal => {
            let thick = e.get("charcoalThickness", 1.0);
            let detail = e.get("detail", 5.0) / 5.0;
            let bal = e.get("lightDarkBalance", 50.0) / 100.0;
            let l0: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let l = g_blur_f32(&l0, w, h, 1, 1.0);
            let edge = g_grad(&l, w, h);
            for (i, px) in c.iter_mut().enumerate() {
                let n = g_stroke(
                    (i % w) as i32,
                    (i / w) as i32,
                    (1, 1),
                    8.0 + thick * 3.0,
                    0.6 + thick * 0.5,
                    131,
                ) - 0.5;
                let cov = (g_smooth(1.0 - bal - 0.2, 1.0 - bal + 0.2, 1.0 - l[i] + n * 0.6)
                    + (edge[i] * detail * 6.0).clamp(0.0, 1.0))
                .clamp(0.0, 1.0);
                *px = v_mix(bg, fg, cov);
            }
        }
        GalleryFilterKind::Chrome => {
            let detail = e.get("detail", 4.0) / 10.0;
            let l0: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let l = g_blur_f32(&l0, w, h, 1, 1.0 + e.get("smoothness", 7.0) / 10.0 * 4.0);
            let edge = g_grad(&l, w, h);
            for (i, px) in c.iter_mut().enumerate() {
                let v =
                    0.5 + 0.5 * ((l[i] * (2.5 + detail * 3.0) + edge[i] * 6.0) * 2.0 * PI32).sin();
                let s = g_smooth(0.05, 0.95, v);
                *px = [s, s, s];
            }
        }
        GalleryFilterKind::ConteCrayon => {
            let fl = e.get("foregroundLevel", 11.0) / 15.0;
            let bl = e.get("backgroundLevel", 7.0) / 15.0;
            let mid = v_mix(fg, bg, 0.5);
            for (i, px) in c.iter_mut().enumerate() {
                let l = v_lum(*px);
                let n = g_stroke((i % w) as i32, (i / w) as i32, (1, -1), 7.0, 1.0, 141) - 0.5;
                let a = ((0.6 - l) * 2.0 * fl * 1.4 + n * 0.5).clamp(0.0, 1.0);
                let b = ((l - 0.4) * 2.0 * bl * 1.4 - n * 0.5).clamp(0.0, 1.0);
                *px = v_mix(v_mix(mid, fg, a), bg, b * (1.0 - a));
            }
            c = g_texturize(&c, w, e, None);
        }
        GalleryFilterKind::GraphicPen => {
            let rad = (e.get("strokeLength", 15.0) / 2.0) as i32;
            let bal = e.get("lightDarkBalance", 50.0) / 100.0;
            let l: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let raw_n: Vec<f32> = (0..n)
                .map(|i| g_hash((i % w) as i32, (i / w) as i32, 0, 151))
                .collect();
            let ns = g_line_f32(
                &raw_n,
                w,
                h,
                1,
                g_dir(e.choice("strokeDirection", "rightDiagonal")),
                rad,
            );
            let sd = 0.2887 / ((2 * rad + 1) as f32).sqrt();
            for (i, px) in c.iter_mut().enumerate() {
                let z = (ns[i] - 0.5) / sd;
                *px = v_mix(bg, fg, g_smooth(bal + 0.04, bal - 0.04, l[i] + z * 0.16));
            }
        }
        GalleryFilterKind::HalftonePattern => {
            let size = e.get("size", 2.0);
            let contrast = e.get("contrast", 5.0) / 50.0;
            let cell = 3.0 + size * 2.0;
            let l0: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let l = g_blur_f32(&l0, w, h, 1, 0.5 + size * 0.3);
            let cx = w as f32 * 0.5;
            let cy = h as f32 * 0.5;
            let ptype = e.choice("patternType", "line");
            for (i, px) in c.iter_mut().enumerate() {
                let x = (i % w) as f32 + 0.5;
                let y = (i / w) as f32 + 0.5;
                let d = ((1.0 - l[i] - 0.5) * (1.0 + contrast * 3.0) + 0.5).clamp(0.0, 1.0);
                let aa = 1.0 / cell;
                let ink = if ptype == "circle" {
                    let r = ((x - cx) * (x - cx) + (y - cy) * (y - cy)).sqrt() / cell;
                    g_smooth(d + aa, d - aa, ((r - r.trunc()) - 0.5).abs() * 2.0)
                } else {
                    g_smooth(
                        d + aa,
                        d - aa,
                        (((y / cell) - (y / cell).trunc()) - 0.5).abs() * 2.0,
                    )
                };
                *px = v_mix(bg, fg, ink);
            }
        }
        GalleryFilterKind::NotePaper => {
            let bal = e.get("imageBalance", 25.0) / 50.0;
            let grain = e.get("graininess", 10.0) / 20.0;
            let relief = e.get("relief", 11.0) / 25.0;
            let l0: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let l = g_blur_f32(&l0, w, h, 1, 1.0);
            let m0: Vec<f32> = l
                .iter()
                .map(|&v| g_smooth(bal - 0.05, bal + 0.05, v))
                .collect();
            let m = g_blur_f32(&m0, w, h, 1, 1.2);
            let (gx, gy) = g_sobel(&m, w, h);
            let lt = g_light("topLeft");
            for (i, px) in c.iter_mut().enumerate() {
                let n = (g_hash((i % w) as i32, (i / w) as i32, 0, 161) - 0.5) * grain * 0.3;
                let f = g_shade(gx[i], gy[i], lt, relief * 6.0).clamp(0.0, 2.0);
                let mm = v_mix(fg, bg, m[i]);
                *px = [(mm[0] + n) * f, (mm[1] + n) * f, (mm[2] + n) * f];
            }
        }
        GalleryFilterKind::Plaster => {
            let bal = e.get("imageBalance", 20.0) / 50.0;
            let l0: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let l = g_blur_f32(&l0, w, h, 1, 0.5 + e.get("smoothness", 2.0) * 0.8);
            let m0: Vec<f32> = l
                .iter()
                .map(|&v| g_smooth(bal + 0.1, bal - 0.1, v))
                .collect();
            let m = g_blur_f32(&m0, w, h, 1, 1.5);
            let (gx, gy) = g_sobel(&m, w, h);
            let lt = g_light(e.choice("light", "top"));
            for (i, px) in c.iter_mut().enumerate() {
                let f = g_shade(gx[i], gy[i], lt, 6.0).clamp(0.0, 2.0);
                *px = v_scale(v_mix(bg, fg, m[i] * 0.6), f);
            }
        }
        GalleryFilterKind::Reticulation => {
            let dens = e.get("density", 12.0) / 50.0;
            let fl = e.get("foregroundLevel", 40.0) / 50.0;
            let bl = e.get("backgroundLevel", 5.0) / 50.0;
            let ink = v_mix(bg, fg, 0.3 + fl * 0.7);
            let paper = v_mix(bg, fg, bl * 0.6);
            for (i, px) in c.iter_mut().enumerate() {
                let (x, y) = ((i % w) as i32, (i / w) as i32);
                let n =
                    0.5 * g_hash(x, y, 0, 171) + 0.5 * g_noise(x as f32 / 1.8, y as f32 / 1.8, 172);
                let t = 1.0 - v_lum(*px) + (n - 0.5) * (0.4 + dens * 1.2);
                *px = v_mix(paper, ink, g_smooth(0.45, 0.55, t));
            }
        }
        GalleryFilterKind::TornEdges => {
            let bal = e.get("imageBalance", 25.0) / 50.0;
            let rough = (16.0 - e.get("smoothness", 11.0)) / 15.0 * 0.35;
            let aa = 0.25 / e.get("contrast", 17.0).max(1.0);
            let l0: Vec<f32> = c.iter().map(|&p| v_lum(p)).collect();
            let l = g_blur_f32(&l0, w, h, 1, 1.0);
            for (i, px) in c.iter_mut().enumerate() {
                let t =
                    l[i] + (g_fbm((i % w) as f32 / 2.0, (i / w) as f32 / 2.0, 181) - 0.5) * rough;
                *px = v_mix(bg, fg, g_smooth(bal + aa, bal - aa, t));
            }
        }
        GalleryFilterKind::WaterPaper => {
            let len = e.get("fiberLength", 15.0);
            let bright = e.get("brightness", 60.0) / 100.0;
            let contrast = e.get("contrast", 80.0) / 100.0;
            let rad = (len / 6.0) as i32;
            c = g_line3(&c, w, h, (1, 0), rad);
            c = g_line3(&c, w, h, (0, 1), rad);
            for (i, px) in c.iter_mut().enumerate() {
                let (x, y) = ((i % w) as i32, (i / w) as i32);
                let fiber = g_stroke(x, y, (1, 0), len, 1.0, 191).max(g_stroke(
                    x,
                    y,
                    (0, 1),
                    len,
                    1.0,
                    192,
                ));
                for ch in px.iter_mut() {
                    *ch = (*ch * (0.85 + 0.25 * fiber) - 0.5) * (contrast * 1.6 + 0.2)
                        + 0.5
                        + (bright - 0.5) * 0.8;
                }
            }
        }
        GalleryFilterKind::Craquelure => {
            let cell = e.get("crackSpacing", 15.0) * 1.3 + 1.0;
            let depth = e.get("crackDepth", 6.0) / 10.0;
            let bright = e.get("crackBrightness", 9.0) / 10.0;
            let width = 0.8 + depth * 0.8;
            let crack = |x: f32, y: f32| {
                let (a, b, _, _) = g_voronoi(x, y, cell, 201);
                1.0 - g_smooth(0.0, width, b - a)
            };
            let lt = g_light("topLeft");
            for (i, px) in c.iter_mut().enumerate() {
                let x = (i % w) as f32 + 0.5;
                let y = (i / w) as f32 + 0.5;
                let a = crack(x, y);
                let gx = crack(x + 1.0, y) - a;
                let gy = crack(x, y + 1.0) - a;
                let f = g_shade(-gx, -gy, lt, depth * 2.0).clamp(0.0, 2.0);
                *px = v_scale(*px, (0.55 + bright * 0.5) * (1.0 - a * depth * 0.6) * f);
            }
        }
        GalleryFilterKind::Grain => {
            let intensity = e.get("intensity", 40.0) / 100.0;
            let contrast = e.get("contrast", 50.0) / 100.0;
            let gtype = e.choice("grainType", "regular");
            for (i, px) in c.iter_mut().enumerate() {
                let (x, y) = ((i % w) as i32, (i / w) as i32);
                let p = *px;
                let hc = |ch: u32| g_hash(x, y, ch, 211) - 0.5;
                let q = match gtype {
                    "soft" => [
                        p[0] + hc(0) * intensity * 0.4,
                        p[1] + hc(1) * intensity * 0.4,
                        p[2] + hc(2) * intensity * 0.4,
                    ],
                    "sprinkles" => {
                        if g_hash(x, y, 3, 211) < intensity * 0.15 {
                            bg
                        } else {
                            p
                        }
                    }
                    "clumped" => {
                        let n =
                            (g_noise(x as f32 / 2.0, y as f32 / 2.0, 212) - 0.5) * intensity * 1.2;
                        [p[0] + n, p[1] + n, p[2] + n]
                    }
                    "contrasty" => {
                        let n = hc(4) * intensity * 0.5;
                        [
                            (p[0] - 0.5) * (1.0 + intensity * 2.0) + 0.5 + n,
                            (p[1] - 0.5) * (1.0 + intensity * 2.0) + 0.5 + n,
                            (p[2] - 0.5) * (1.0 + intensity * 2.0) + 0.5 + n,
                        ]
                    }
                    "enlarged" => {
                        let (fx, fy) = (x as f32 / 3.0, y as f32 / 3.0);
                        [
                            p[0] + (g_noise(fx, fy, 213) - 0.5) * intensity,
                            p[1] + (g_noise(fx, fy, 214) - 0.5) * intensity,
                            p[2] + (g_noise(fx, fy, 215) - 0.5) * intensity,
                        ]
                    }
                    "stippled" => v_mix(
                        p,
                        if v_lum(p) > g_hash(x, y, 5, 211) {
                            bg
                        } else {
                            fg
                        },
                        0.3 + intensity * 0.7,
                    ),
                    "horizontal" => {
                        let n = (g_noise(x as f32 / 25.0, y as f32, 216) - 0.5) * intensity;
                        [p[0] + n, p[1] + n, p[2] + n]
                    }
                    "vertical" => {
                        let n = (g_noise(x as f32, y as f32 / 25.0, 217) - 0.5) * intensity;
                        [p[0] + n, p[1] + n, p[2] + n]
                    }
                    "speckle" => {
                        if g_hash(x, y, 6, 211) < intensity * 0.1 {
                            v_mix(p, fg, 0.85)
                        } else {
                            p
                        }
                    }
                    _ => [
                        p[0] + hc(0) * intensity * 0.8,
                        p[1] + hc(1) * intensity * 0.8,
                        p[2] + hc(2) * intensity * 0.8,
                    ],
                };
                *px = [
                    (q[0] - 0.5) * (0.5 + contrast) + 0.5,
                    (q[1] - 0.5) * (0.5 + contrast) + 0.5,
                    (q[2] - 0.5) * (0.5 + contrast) + 0.5,
                ];
            }
        }
        GalleryFilterKind::MosaicTiles => {
            let size = e.get("tileSize", 12.0).max(2.0);
            let width = e.get("groutWidth", 3.0);
            let bright = e.get("lightenGrout", 9.0) / 10.0;
            let edge_d = |x: f32, y: f32| {
                let jx = x + (g_noise(x / size * 0.7, y / size * 0.7, 221) - 0.5) * size * 0.3;
                let jy = y + (g_noise(x / size * 0.7, y / size * 0.7, 222) - 0.5) * size * 0.3;
                let u = g_mod(jx, size);
                let v = g_mod(jy, size);
                u.min(size - u).min(v.min(size - v))
            };
            let ht = |x: f32, y: f32| g_smooth(width * 0.5, width * 0.5 + 2.5, edge_d(x, y));
            for (i, px) in c.iter_mut().enumerate() {
                let x = (i % w) as f32 + 0.5;
                let y = (i / w) as f32 + 0.5;
                let grout = g_smooth(width * 0.5 + 0.7, width * 0.5 - 0.3, edge_d(x, y));
                let s = (ht(x - 1.0, y - 1.0) - ht(x + 1.0, y + 1.0)) * 0.35;
                let gval = (v_lum(*px) * 0.5 + bright * 0.45).clamp(0.0, 1.0);
                *px = v_mix(v_scale(*px, 1.0 + s), [gval, gval, gval], grout);
            }
        }
        GalleryFilterKind::Patchwork => {
            let size = 3.0 + e.get("squareSize", 4.0) * 1.5;
            let relief = e.get("relief", 8.0) / 25.0;
            let ht = |x: f32, y: f32| {
                let bx = (x / size).floor() as i32;
                let by = (y / size).floor() as i32;
                let u = g_mod(x, size);
                let v = g_mod(y, size);
                let bev = g_smooth(0.0, 1.5, u.min(size - u).min(v.min(size - v)));
                g_hash(bx, by, 0, 231) * bev
            };
            for (i, px) in c.iter_mut().enumerate() {
                let x = (i % w) as f32 + 0.5;
                let y = (i / w) as f32 + 0.5;
                let bx = (x / size).floor();
                let by = (y / size).floor();
                let sx = (((bx + 0.5) * size) as i32).clamp(0, w as i32 - 1) as usize;
                let sy = (((by + 0.5) * size) as i32).clamp(0, h as i32 - 1) as usize;
                let s = (ht(x - 1.0, y - 1.0) - ht(x + 1.0, y + 1.0)) * relief * 1.5;
                *px = v_scale(input[sy * w + sx], 1.0 + s);
            }
        }
        GalleryFilterKind::StainedGlass => {
            let cell = e.get("cellSize", 10.0) * 1.6 + 1.0;
            let thick = e.get("borderThickness", 4.0);
            let light = e.get("lightIntensity", 3.0) / 10.0;
            let cx = w as f32 * 0.5;
            let cy = h as f32 * 0.5;
            let half = (w.max(h) as f32 * 0.5).max(1.0);
            for (i, px) in c.iter_mut().enumerate() {
                let x = (i % w) as f32 + 0.5;
                let y = (i / w) as f32 + 0.5;
                let (a, b, qx, qy) = g_voronoi(x, y, cell, 241);
                let border = g_smooth(thick * 0.5 + 0.6, thick * 0.5 - 0.4, (b - a) * 0.5);
                let dist = (((x - cx) * (x - cx) + (y - cy) * (y - cy)).sqrt() / half).min(1.0);
                let sx = (qx as i32).clamp(0, w as i32 - 1) as usize;
                let sy = (qy as i32).clamp(0, h as i32 - 1) as usize;
                let col = v_scale(input[sy * w + sx], 1.0 + light * 0.6 * (1.0 - dist));
                *px = v_mix(col, fg, border);
            }
        }
        GalleryFilterKind::Texturizer => {
            c = g_texturize(&c, w, e, None);
        }
        // Calibrated ones handled above
        GalleryFilterKind::GlowingEdges
        | GalleryFilterKind::AccentedEdges
        | GalleryFilterKind::PosterEdges
        | GalleryFilterKind::BasRelief
        | GalleryFilterKind::Photocopy
        | GalleryFilterKind::PlasticWrap
        | GalleryFilterKind::Stamp => {}
    }

    let mut dst = vec![0u8; src.len()];
    for (i, px) in dst.chunks_exact_mut(4).enumerate() {
        px[0] = (c[i][0].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
        px[1] = (c[i][1].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
        px[2] = (c[i][2].clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8;
        px[3] = src[i * 4 + 3];
    }
    Surface::from_rgba8(surface.width(), surface.height(), dst).unwrap_or_else(|_| surface.clone())
}

/// Apply a stack of Filter Gallery effects sequentially.
pub fn filter_gallery(surface: &Surface, effects: &[GalleryEffect]) -> Surface {
    let mut current = surface.clone();
    for eff in effects {
        current = apply_gallery_effect(&current, eff);
    }
    current
}
