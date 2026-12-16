//! Pure-Rust cross-platform TrueType/OpenType typography rasterizer (`fontdue`).
//! Loads native system fonts on macOS, Windows, and Linux (x64 & ARM64) with clean fallback.

use std::path::Path;

use russet_core::Surface;

use crate::state::TextAlign;

/// Resolves a TrueType/OpenType font file for `family` across macOS, Windows, and Linux.
fn load_font_bytes(family: &str) -> Option<Vec<u8>> {
    let candidates: &[&str] = match family {
        "Georgia" => &[
            "/System/Library/Fonts/Supplemental/Georgia.ttf",
            "C:\\Windows\\Fonts\\georgia.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
        ],
        "Menlo" | "Courier New" => &[
            "/System/Library/Fonts/Supplemental/Courier New.ttf",
            "/System/Library/Fonts/Menlo.ttc",
            "C:\\Windows\\Fonts\\consola.ttf",
            "C:\\Windows\\Fonts\\cour.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
        ],
        "Avenir Next" => &[
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
            "C:\\Windows\\Fonts\\segoeui.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ],
        _ => &[
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/System/Library/Fonts/HelveticaNeue.ttc",
            "C:\\Windows\\Fonts\\arial.ttf",
            "C:\\Windows\\Fonts\\segoeui.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
        ],
    };

    for path in candidates {
        if Path::new(path).exists() {
            if let Ok(bytes) = std::fs::read(path) {
                return Some(bytes);
            }
        }
    }
    None
}

/// Rasterizes crisp anti-aliased multi-line TrueType typography onto a transparent `w × h` RGBA8 `Surface`.
#[allow(clippy::too_many_arguments)]
pub fn rasterize_truetype_text(
    w: u32,
    h: u32,
    anchor_x: i32,
    anchor_y: i32,
    text: &str,
    family: &str,
    size_pt: f32,
    align: TextAlign,
    rgb: [u8; 3],
) -> Surface {
    let mut surf = Surface::new(w, h);
    let px_size = size_pt.clamp(8.0, 400.0);

    let Some(bytes) = load_font_bytes(family) else {
        return surf;
    };
    let Ok(font) = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()) else {
        return surf;
    };

    let line_height = (px_size * 1.22).round() as i32;
    for (line_idx, line) in text.lines().enumerate() {
        // Measure total line advance for alignment
        let mut line_w = 0.0f32;
        for ch in line.chars() {
            line_w += font.metrics(ch, px_size).advance_width;
        }
        let start_x = match align {
            TextAlign::Left => anchor_x as f32,
            TextAlign::Center => anchor_x as f32 - line_w * 0.5,
            TextAlign::Right => anchor_x as f32 - line_w,
        };
        let baseline_y = anchor_y + (line_idx as i32) * line_height + (px_size * 0.8) as i32;

        let mut pen_x = start_x;
        for ch in line.chars() {
            let (metrics, bitmap) = font.rasterize(ch, px_size);
            let gx0 = pen_x.round() as i32 + metrics.xmin;
            let gy0 = baseline_y - metrics.height as i32 - metrics.ymin;

            for by in 0..metrics.height {
                let py = gy0 + by as i32;
                if py < 0 || py >= h as i32 {
                    continue;
                }
                for bx in 0..metrics.width {
                    let px = gx0 + bx as i32;
                    if px < 0 || px >= w as i32 {
                        continue;
                    }
                    let cov = bitmap[by * metrics.width + bx];
                    if cov == 0 {
                        continue;
                    }
                    let cur = surf.get_pixel(px as u32, py as u32);
                    let a = cov as f32 / 255.0;
                    let inv = 1.0 - a;
                    let nr = (rgb[0] as f32 * a + cur[0] as f32 * inv).round() as u8;
                    let ng = (rgb[1] as f32 * a + cur[1] as f32 * inv).round() as u8;
                    let nb = (rgb[2] as f32 * a + cur[2] as f32 * inv).round() as u8;
                    let na =
                        (cov as u32 + ((cur[3] as u32 * (255 - cov as u32)) / 255)).min(255) as u8;
                    surf.set_pixel(px as u32, py as u32, [nr, ng, nb, na]);
                }
            }
            pen_x += metrics.advance_width;
        }
    }
    surf
}
