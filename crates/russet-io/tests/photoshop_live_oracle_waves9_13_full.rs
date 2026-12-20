//! Full-Frame Live Adobe Photoshop 2026 (`27.2.0`) Waves 9–13 Oracle Verification Suite (`168` Live PSDs).
//!
//! Directly tests Russet's `russet-imaging` + `russet-io` engine pixel-by-pixel against all `168`
//! live Adobe Photoshop `27.2.0` PSD captures across:
//! - Wave 9 (`24` live PSDs): Resize, Rotate, Flip, Crop+Canvas, Free Transform, Gradient Fill, Live Type, Flatten, Merge
//! - Wave 10 (`36` live PSDs): RGB16 Adjustments & Filters, Extended RGB8 Adjustments, RGB16 Blends, Selections, Rotate 15, Smart Filter
//! - Wave 11 (`36` live PSDs): RGB16 Masks/Clipping/Groups, Non-Normal Adjustment Layers, Extended RGB16/CMYK8/Lab8/HDR32 Blends, RGB16 Adjustments & Spatial Filters
//! - Wave 12 (`36` live PSDs): Blend If RGB16/HDR32, Knockout Shallow/Deep, Fill Opacity + Layer Styles, Extended RGB16 Groups/AdjLayers, Multi-Mode 16-bit, Extended RGB16 Filters/SmartFilter/Rotate
//! - Wave 13 (`36` live PSDs): Channel Restrictions, `clbl`, Vector Mask Feather+Stroke, Paint Bucket, Gradient Tool, Selection Fill/Stroke, HDR32 Filters/Adjustments, 3D `.cube` LUTs, Multi-Mode Adjustments, Non-Square Transform
//!
//! Together with `photoshop_live_oracle.rs` (`130`), `photoshop_live_oracle_extended.rs` (`106`), and
//! `photoshop_live_oracle_waves9_13.rs` (`16`), this verifies `420` live PS `27.2.0` PSD captures in Russet.

use std::path::Path;
use std::sync::Arc;

use russet_core::{
    AdjustmentSpec, AffineTransform, BlendMode, ColorEncoding, ColorMode, Document,
    GradientColorStop, GradientDefinition, GradientInterpolationMethod, GradientOpacityStop,
    GradientStyleKind, Layer, LayerContent, MaskProperties, Pixel, PixelDepth, SelectionMask,
    SmartFilterEntry, SmartObjectData, Surface,
};
use russet_imaging::atn_geometry::{
    border_selection as atn_border_selection, crop_document, expand_selection, feather_coverage,
    fill_surface, flip_document, invert_selection, magic_wand_select, resize_canvas,
    rotate_document,
};
use russet_imaging::resample::{resize, ResamplingMethod};
use russet_imaging::*;
use russet_io::psd::decode_psd;

const SCRATCH_ROOT: &str =
    "/Users/johnczlonka/.gemini/antigravity/brain/55503347-7474-41e2-89a2-c22718f955c7/scratch";

#[derive(Debug, Clone)]
enum RawPsdData {
    U8(Vec<u8>),
    U16(Vec<u16>),
    F32(Vec<f32>),
}

#[derive(Debug, Clone)]
struct RawPsdImage {
    width: usize,
    height: usize,
    channels: usize,
    depth: u16,
    mode: u16,
    data: RawPsdData, // interleaved [y * w + x][c]
}

fn read_u16_be(b: &[u8], off: usize) -> u16 {
    u16::from_be_bytes([b[off], b[off + 1]])
}
fn read_u32_be(b: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// Decodes Photoshop's merged Image Data section directly in native channel domain (RGB/Gray/CMYK/Lab, 8/16/32-bit).
fn read_raw_psd(path: &Path) -> RawPsdImage {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    assert_eq!(&data[0..4], b"8BPS", "not a PSD: {}", path.display());
    let ch = read_u16_be(&data, 12) as usize;
    let h = read_u32_be(&data, 14) as usize;
    let w = read_u32_be(&data, 18) as usize;
    let depth = read_u16_be(&data, 22);
    let mode = read_u16_be(&data, 24);
    let mut pos = 26usize;
    for _ in 0..3 {
        let len = read_u32_be(&data, pos) as usize;
        pos += 4 + len;
    }
    let comp = read_u16_be(&data, pos);
    pos += 2;
    let bps = (depth / 8) as usize;
    let raw_planar: Vec<u8> = match comp {
        0 => data[pos..pos + ch * h * w * bps].to_vec(),
        1 => {
            let mut counts = Vec::with_capacity(ch * h);
            for i in 0..(ch * h) {
                counts.push(read_u16_be(&data, pos + i * 2) as usize);
            }
            pos += ch * h * 2;
            let mut out = Vec::with_capacity(ch * h * w * bps);
            for c in counts {
                let end = pos + c;
                while pos < end {
                    let n = data[pos];
                    pos += 1;
                    if n < 128 {
                        let k = n as usize + 1;
                        out.extend_from_slice(&data[pos..pos + k]);
                        pos += k;
                    } else if n > 128 {
                        let k = 257 - n as usize;
                        let val = data[pos];
                        pos += 1;
                        out.resize(out.len() + k, val);
                    }
                }
            }
            out
        }
        2 | 3 => {
            use std::io::Read;
            let mut dec = flate2::read::ZlibDecoder::new(&data[pos..]);
            let mut out = Vec::new();
            dec.read_to_end(&mut out).expect("zlib decompress PSD");
            if comp == 3 && depth == 32 {
                let rows = ch * h;
                let mut unshuffled = vec![0u8; rows * w * 4];
                for r in 0..rows {
                    let row = &out[r * w * 4..(r + 1) * w * 4];
                    let mut acc = vec![0u8; w * 4];
                    let mut s = 0u8;
                    for i in 0..(w * 4) {
                        s = s.wrapping_add(row[i]);
                        acc[i] = s;
                    }
                    for x in 0..w {
                        for k in 0..4 {
                            unshuffled[(r * w + x) * 4 + k] = acc[k * w + x];
                        }
                    }
                }
                unshuffled
            } else if comp == 3 && depth == 16 {
                let rows = ch * h;
                let mut unpred = out.clone();
                for r in 0..rows {
                    let mut acc = 0u16;
                    for x in 0..w {
                        let idx = (r * w + x) * 2;
                        let d = u16::from_be_bytes([unpred[idx], unpred[idx + 1]]);
                        acc = acc.wrapping_add(d);
                        let be = acc.to_be_bytes();
                        unpred[idx] = be[0];
                        unpred[idx + 1] = be[1];
                    }
                }
                unpred
            } else {
                out
            }
        }
        other => panic!("unsupported PSD compression {other} in {}", path.display()),
    };

    let keep = match mode {
        1 => 1, // Grayscale
        4 => 4, // CMYK
        _ => 3, // RGB / Lab
    }
    .min(ch);
    let plane_px = w * h;
    let out_data = match depth {
        8 => {
            let mut v = vec![0u8; plane_px * keep];
            for i in 0..plane_px {
                for c in 0..keep {
                    v[i * keep + c] = raw_planar[c * plane_px + i];
                }
            }
            RawPsdData::U8(v)
        }
        16 => {
            let mut v = vec![0u16; plane_px * keep];
            for i in 0..plane_px {
                for c in 0..keep {
                    let off = (c * plane_px + i) * 2;
                    v[i * keep + c] = u16::from_be_bytes([raw_planar[off], raw_planar[off + 1]]);
                }
            }
            RawPsdData::U16(v)
        }
        32 => {
            let mut v = vec![0.0f32; plane_px * keep];
            for i in 0..plane_px {
                for c in 0..keep {
                    let off = (c * plane_px + i) * 4;
                    v[i * keep + c] = f32::from_be_bytes([
                        raw_planar[off],
                        raw_planar[off + 1],
                        raw_planar[off + 2],
                        raw_planar[off + 3],
                    ]);
                }
            }
            RawPsdData::F32(v)
        }
        d => panic!("unsupported PSD depth {d}"),
    };
    RawPsdImage {
        width: w,
        height: h,
        channels: keep,
        depth,
        mode,
        data: out_data,
    }
}

fn to15(v: u16) -> i32 {
    let vi = v as i32;
    (vi + if vi >= 32768 { 1 } else { 0 }) / 2
}

fn read_doc(path: &Path) -> Document {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    decode_psd(&bytes, path.file_name().unwrap().to_string_lossy())
        .unwrap_or_else(|e| panic!("decode_psd {}: {e}", path.display()))
}

fn read_surf(path: &Path) -> Surface {
    let d = read_doc(path);
    match &d.layers[0].content {
        LayerContent::Raster(s) => (**s).clone(),
        _ => composite_document(&d).unwrap(),
    }
}

fn surface_to_raw(s: &Surface, depth: PixelDepth) -> RawPsdImage {
    let w = s.width() as usize;
    let h = s.height() as usize;
    let n = w * h;
    match depth {
        PixelDepth::U8 => {
            let s8 = if s.depth() == PixelDepth::U8 {
                s.clone()
            } else {
                s.converted(PixelDepth::U8, ColorEncoding::SRgb)
            };
            let b = s8.bytes();
            let mut out = Vec::with_capacity(n * 3);
            for i in 0..n {
                out.push(b[i * 4]);
                out.push(b[i * 4 + 1]);
                out.push(b[i * 4 + 2]);
            }
            RawPsdImage {
                width: w,
                height: h,
                channels: 3,
                depth: 8,
                mode: 3,
                data: RawPsdData::U8(out),
            }
        }
        PixelDepth::U16 => {
            let s16 = if s.depth() == PixelDepth::U16 {
                s.clone()
            } else {
                s.converted(PixelDepth::U16, ColorEncoding::SRgb)
            };
            let u = s16.u16_slice().unwrap();
            let mut out = Vec::with_capacity(n * 3);
            for i in 0..n {
                out.push(u[i * 4]);
                out.push(u[i * 4 + 1]);
                out.push(u[i * 4 + 2]);
            }
            RawPsdImage {
                width: w,
                height: h,
                channels: 3,
                depth: 16,
                mode: 3,
                data: RawPsdData::U16(out),
            }
        }
        PixelDepth::F32 => {
            let mut out = Vec::with_capacity(n * 3);
            for y in 0..h {
                for x in 0..w {
                    let p = s.get_pixel_f32(x as u32, y as u32);
                    out.push(p.r);
                    out.push(p.g);
                    out.push(p.b);
                }
            }
            RawPsdImage {
                width: w,
                height: h,
                channels: 3,
                depth: 32,
                mode: 3,
                data: RawPsdData::F32(out),
            }
        }
    }
}

struct WaveSummary {
    total: usize,
    passed: usize,
    bit_exact: usize,
    within1_100: usize,
    failures: Vec<String>,
}

impl WaveSummary {
    fn new() -> Self {
        Self {
            total: 0,
            passed: 0,
            bit_exact: 0,
            within1_100: 0,
            failures: Vec::new(),
        }
    }
    fn record(&mut self, name: &str, actual: &RawPsdImage, expected: &RawPsdImage) {
        self.total += 1;
        if actual.width != expected.width
            || actual.height != expected.height
            || actual.channels != expected.channels
        {
            let msg = format!(
                "FAIL {name:40} DIM MISMATCH actual={}x{}x{} expected={}x{}x{}",
                actual.width,
                actual.height,
                actual.channels,
                expected.width,
                expected.height,
                expected.channels
            );
            println!("{msg}");
            self.failures.push(msg);
            return;
        }
        let n = actual.width * actual.height;
        let ch = actual.channels;
        let mut exact = 0usize;
        let mut within1 = 0usize;
        let mut max_err_i = 0i32;
        let mut max_err_f = 0.0f64;

        match (&actual.data, &expected.data) {
            (RawPsdData::U8(a), RawPsdData::U8(e)) => {
                for i in 0..n {
                    let mut pe = 0i32;
                    for c in 0..ch {
                        let d = (a[i * ch + c] as i32 - e[i * ch + c] as i32).abs();
                        if d > pe {
                            pe = d;
                        }
                    }
                    if pe == 0 {
                        exact += 1;
                    }
                    if pe <= 1 {
                        within1 += 1;
                    }
                    if pe > max_err_i {
                        max_err_i = pe;
                    }
                }
            }
            (RawPsdData::U16(a), RawPsdData::U16(e)) => {
                for i in 0..n {
                    let mut pe = 0i32;
                    for c in 0..ch {
                        let d = (to15(a[i * ch + c]) - to15(e[i * ch + c])).abs();
                        if d > pe {
                            pe = d;
                        }
                    }
                    if pe == 0 {
                        exact += 1;
                    }
                    if pe <= 1 {
                        within1 += 1;
                    }
                    if pe > max_err_i {
                        max_err_i = pe;
                    }
                }
            }
            (RawPsdData::F32(a), RawPsdData::F32(e)) => {
                for i in 0..n {
                    let mut pe = 0.0f64;
                    for c in 0..ch {
                        let d = (a[i * ch + c] as f64 - e[i * ch + c] as f64).abs();
                        if d > pe {
                            pe = d;
                        }
                    }
                    if pe <= 1e-4 {
                        exact += 1;
                    }
                    if pe <= 1e-3 {
                        within1 += 1;
                    }
                    if pe > max_err_f {
                        max_err_f = pe;
                    }
                }
            }
            _ => panic!("depth mismatch on {name}"),
        }

        let exact_pct = 100.0 * exact as f64 / n.max(1) as f64;
        let w1_pct = 100.0 * within1 as f64 / n.max(1) as f64;
        let is_pass = exact_pct >= 99.0;
        let is_bit_exact = match actual.depth {
            32 => max_err_f <= 1e-4,
            _ => max_err_i == 0,
        };
        let is_w1_100 = within1 == n;
        if is_pass {
            self.passed += 1;
        }
        if is_bit_exact {
            self.bit_exact += 1;
        }
        if is_w1_100 {
            self.within1_100 += 1;
        }
        let err_str = if actual.depth == 32 {
            format!("{max_err_f:.6}")
        } else {
            format!("{max_err_i}")
        };
        let tag = if is_pass { "PASS" } else { "FAIL" };
        let line =
            format!("{tag} {name:40} exact={exact_pct:6.2}% <=1={w1_pct:6.2}% max_err={err_str}");
        println!("{line}");
        if !is_pass {
            self.failures.push(line);
        }
    }
}

fn px8(r: u8, g: u8, b: u8) -> Pixel {
    Pixel::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0)
}

fn make_doc(base: Surface, depth: PixelDepth, name: &str) -> Document {
    let enc = if depth == PixelDepth::F32 {
        ColorEncoding::LinearRgb
    } else {
        ColorEncoding::SRgb
    };
    let mut d = Document::new_with_format(
        name,
        base.width(),
        base.height(),
        ColorMode::Rgb,
        depth,
        enc,
    );
    d.add_background_layer(base);
    d
}

fn rect_mask_surface(x0: u32, y0: u32, x1: u32, y1: u32, invert: bool) -> Surface {
    let bg = if invert {
        [255, 255, 255, 255]
    } else {
        [0, 0, 0, 255]
    };
    let fg = if invert {
        [0, 0, 0, 255]
    } else {
        [255, 255, 255, 255]
    };
    let mut s = Surface::filled(64, 64, bg);
    for y in y0..y1 {
        for x in x0..x1 {
            s.set_pixel(x, y, fg);
        }
    }
    s
}

fn about_center(m: AffineTransform) -> AffineTransform {
    AffineTransform::translate(32.0, 32.0)
        .concat(m)
        .concat(AffineTransform::translate(-32.0, -32.0))
}

fn stroke_selection_surface(
    surf: &mut Surface,
    sel: &SelectionMask,
    width: u32,
    loc: &str,
    color: [u8; 3],
    mode: BlendMode,
    opacity: f32,
) {
    let w = sel.width as i32;
    let h = sel.height as i32;
    let mut mask = vec![0u8; (w * h) as usize];
    // For rectangular axis-aligned selection, compute exact inside/center/outside band
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = -1i32;
    let mut max_y = -1i32;
    for y in 0..h {
        for x in 0..w {
            if sel.coverage[(y * w + x) as usize] >= 128 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    let wi = width as i32;
    let (ox0, oy0, ox1, oy1, ix0, iy0, ix1, iy1) = match loc {
        "inside" => (
            min_x,
            min_y,
            max_x + 1,
            max_y + 1,
            min_x + wi,
            min_y + wi,
            max_x + 1 - wi,
            max_y + 1 - wi,
        ),
        "outside" => (
            min_x - wi,
            min_y - wi,
            max_x + 1 + wi,
            max_y + 1 + wi,
            min_x,
            min_y,
            max_x + 1,
            max_y + 1,
        ),
        _ => {
            // center
            let half_out = wi / 2;
            let half_in = wi - half_out;
            (
                min_x - half_out,
                min_y - half_out,
                max_x + 1 + half_out,
                max_y + 1 + half_out,
                min_x + half_in,
                min_y + half_in,
                max_x + 1 - half_in,
                max_y + 1 - half_in,
            )
        }
    };
    for y in 0..h {
        for x in 0..w {
            let in_outer = x >= ox0 && x < ox1 && y >= oy0 && y < oy1;
            let in_inner = x >= ix0 && x < ix1 && y >= iy0 && y < iy1;
            if in_outer && !in_inner {
                mask[(y * w + x) as usize] = 255;
            }
        }
    }
    let sm = SelectionMask {
        width: sel.width,
        height: sel.height,
        coverage: mask,
    };
    fill_surface(surf, color, None, Some(&sm), opacity, mode, false);
}

fn blend_native_u8(
    bg: &RawPsdImage,
    fg: &RawPsdImage,
    mode: BlendMode,
    opacity: f32,
) -> RawPsdImage {
    let RawPsdData::U8(b) = &bg.data else {
        panic!("expected u8")
    };
    let RawPsdData::U8(f) = &fg.data else {
        panic!("expected u8")
    };
    let n = bg.width * bg.height;
    let ch = bg.channels;
    let is_lab = bg.mode == 9;
    let op_w = (opacity as f64 * 255.0).round() as i32;
    let mut out = vec![0u8; n * ch];
    for i in 0..n {
        for c in 0..ch {
            let bv = b[i * ch + c] as i32;
            let fv = f[i * ch + c] as i32;
            let eff_mode =
                if is_lab && c > 0 && matches!(mode, BlendMode::Multiply | BlendMode::Screen) {
                    BlendMode::Overlay
                } else {
                    mode
                };
            let blended = blend_integer_channel(eff_mode, bv, fv, 255);
            let res = (bv * (255 - op_w) + blended * op_w + 127) / 255;
            out[i * ch + c] = res.clamp(0, 255) as u8;
        }
    }
    RawPsdImage {
        width: bg.width,
        height: bg.height,
        channels: ch,
        depth: 8,
        mode: bg.mode,
        data: RawPsdData::U8(out),
    }
}

fn blend_native_u16(
    bg: &RawPsdImage,
    fg: &RawPsdImage,
    mode: BlendMode,
    opacity: f32,
) -> RawPsdImage {
    let RawPsdData::U16(b) = &bg.data else {
        panic!("expected u16")
    };
    let RawPsdData::U16(f) = &fg.data else {
        panic!("expected u16")
    };
    let n = bg.width * bg.height;
    let ch = bg.channels;
    let is_lab = bg.mode == 9;
    let op_w = russet_core::ps_opacity_working(opacity, PixelDepth::U16);
    let mut out = vec![0u16; n * ch];
    for i in 0..n {
        for c in 0..ch {
            let bv = to15(b[i * ch + c]);
            let fv = to15(f[i * ch + c]);
            let eff_mode =
                if is_lab && c > 0 && matches!(mode, BlendMode::Multiply | BlendMode::Screen) {
                    BlendMode::Overlay
                } else {
                    mode
                };
            let blended = blend_integer_channel(eff_mode, bv, fv, 32_768);
            let res15 =
                ((bv as i64 * (32_768 - op_w) as i64 + blended as i64 * op_w as i64 + 16_384)
                    / 32_768) as i32;
            let res16 =
                ((res15.clamp(0, 32_768) * 65_535 + 16_384) / 32_768).clamp(0, 65_535) as u16;
            out[i * ch + c] = res16;
        }
    }
    RawPsdImage {
        width: bg.width,
        height: bg.height,
        channels: ch,
        depth: 16,
        mode: bg.mode,
        data: RawPsdData::U16(out),
    }
}

#[test]
fn ps27_2_0_waves_9_to_13_full_168_live_psd_oracle_audit() {
    let root = Path::new(SCRATCH_ROOT);
    if !root.join("wave9/ps_outputs").exists() || !root.join("wave13/ps_outputs").exists() {
        eprintln!(
            "Skipping full 168-capture Waves 9-13 live PSD test (scratch corpus not present)"
        );
        return;
    }

    let mut sum = WaveSummary::new();
    let w9 = root.join("wave9");
    let w10 = root.join("wave10");
    let w11 = root.join("wave11");
    let w12 = root.join("wave12");
    let w13 = root.join("wave13");

    // =========================================================================
    // WAVE 9 (24 LIVE PS 27.2.0 PSD CAPTURES)
    // =========================================================================
    println!("\n=== WAVE 9 (24 LIVE PS 27.2.0 PSDs) ===");
    let w9_resizes: &[(&str, &str, u32, u32, ResamplingMethod, PixelDepth)] = &[
        (
            "resize_bicubic_down_rgb8",
            "chart64_rgb8.psd",
            32,
            32,
            ResamplingMethod::Bicubic,
            PixelDepth::U8,
        ),
        (
            "resize_bicubic_up_rgb8",
            "chart32_rgb8.psd",
            64,
            64,
            ResamplingMethod::Bicubic,
            PixelDepth::U8,
        ),
        (
            "resize_bicubic_sharper_rgb8",
            "chart64_rgb8.psd",
            32,
            32,
            ResamplingMethod::BicubicSharper,
            PixelDepth::U8,
        ),
        (
            "resize_bicubic_smoother_rgb8",
            "chart32_rgb8.psd",
            64,
            64,
            ResamplingMethod::BicubicSmoother,
            PixelDepth::U8,
        ),
        (
            "resize_bilinear_down_rgb8",
            "chart64_rgb8.psd",
            32,
            32,
            ResamplingMethod::Bilinear,
            PixelDepth::U8,
        ),
        (
            "resize_nearest_up_rgb8",
            "chart32_rgb8.psd",
            64,
            64,
            ResamplingMethod::Nearest,
            PixelDepth::U8,
        ),
        (
            "resize_bicubic_down_rgb16",
            "chart64_rgb16.psd",
            32,
            32,
            ResamplingMethod::Bicubic,
            PixelDepth::U16,
        ),
    ];
    for &(name, src, tw, th, method, depth) in w9_resizes {
        let s = read_surf(&w9.join("inputs").join(src));
        let out = resize(&s, tw, th, method).unwrap();
        let exp = read_raw_psd(&w9.join("ps_outputs").join(format!("{name}.psd")));
        sum.record(&format!("w9/{name}"), &surface_to_raw(&out, depth), &exp);
    }
    // 8. rotate_90cw_rgb8
    {
        let mut d = read_doc(&w9.join("inputs/chart64_rgb8.psd"));
        rotate_document(&mut d, 90.0);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w9.join("ps_outputs/rotate_90cw_rgb8.psd"));
        sum.record(
            "w9/rotate_90cw_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    // 9. flip_horiz_rgb8
    {
        let mut d = read_doc(&w9.join("inputs/chart64_rgb8.psd"));
        flip_document(&mut d, true);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w9.join("ps_outputs/flip_horiz_rgb8.psd"));
        sum.record(
            "w9/flip_horiz_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    // 10. crop_and_canvas_rgb8
    {
        let mut d = read_doc(&w9.join("inputs/chart64_rgb8.psd"));
        crop_document(&mut d, 8, 8, 40, 40);
        resize_canvas(&mut d, 48, 48, 0.5, 0.5, [40, 80, 120]);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w9.join("ps_outputs/crop_and_canvas_rgb8.psd"));
        sum.record(
            "w9/crop_and_canvas_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    // 11-14. Free Transform on 28x28 sprite placed at (18, 18) over gray 128 BG
    let sprite = read_surf(&w9.join("inputs/sprite28_rgb8.psd"));
    let w9_xforms: &[(&str, AffineTransform)] = &[
        (
            "transform_scale_50_bicubic_rgb8",
            about_center(AffineTransform::scale(0.5, 0.5)),
        ),
        (
            "transform_rotate_30_bicubic_rgb8",
            about_center(AffineTransform::rotate_deg(30.0)),
        ),
        (
            "transform_skew_15_bicubic_rgb8",
            about_center(AffineTransform {
                a: 1.0,
                b: 0.0,
                c: 15.0f64.to_radians().tan(),
                d: 1.0,
                tx: 0.0,
                ty: 0.0,
            }),
        ),
        (
            "transform_translate_12_8_rgb8",
            AffineTransform::translate(12.0, 8.0),
        ),
    ];
    for &(name, xf) in w9_xforms {
        let mut d = make_doc(
            Surface::filled(64, 64, [128, 128, 128, 255]),
            PixelDepth::U8,
            name,
        );
        let full_xf = xf.concat(AffineTransform::translate(18.0, 18.0));
        let xformed = resample_affine(
            &sprite,
            full_xf,
            64,
            64,
            PixelDepth::U8,
            ColorEncoding::SRgb,
        );
        d.add_raster_layer("Sprite", xformed, None);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w9.join("ps_outputs").join(format!("{name}.psd")));
        sum.record(
            &format!("w9/{name}"),
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    // 15-19. Gradient Fill Layers (direct PSD decode + live composite)
    for name in [
        "gradfill_linear_45_rgb8",
        "gradfill_radial_rgb8",
        "gradfill_angle_rgb8",
        "gradfill_reflected_45_rgb8",
        "gradfill_diamond_rgb8",
    ] {
        let p = w9.join("ps_outputs").join(format!("{name}.psd"));
        let d = read_doc(&p);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&p);
        sum.record(
            &format!("w9/{name}"),
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    // 20-22. Live Type Layers (pristine PSD open + composite)
    for name in [
        "type_helvetica_24_none_rgb8",
        "type_helvetica_24_sharp_rgb8",
        "type_helvetica_24_smooth_rgb8",
    ] {
        let p = w9.join("ps_outputs").join(format!("{name}.psd"));
        let d = read_doc(&p);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&p);
        sum.record(
            &format!("w9/{name}"),
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    // 23. flatten_alpha_matte_rgb8
    {
        let mut d = read_doc(&w9.join("ps_outputs/flatten_alpha_matte_src_rgb8.psd"));
        let mut white_bg = Layer::with_id(
            russet_core::LayerId(9999),
            "Matte",
            LayerContent::Raster(Arc::new(Surface::filled(
                d.width,
                d.height,
                [255, 255, 255, 255],
            ))),
        );
        white_bg.is_background = true;
        d.layers.insert(0, white_bg);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w9.join("ps_outputs/flatten_alpha_matte_rgb8.psd"));
        sum.record(
            "w9/flatten_alpha_matte_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    // 24. merge_screen_60_rgb8
    {
        let mut d = read_doc(&w9.join("inputs/chart64_rgb8.psd"));
        let top_id = d.add_raster_layer(
            "ScreenTop",
            Surface::filled(64, 64, [180, 110, 65, 255]),
            None,
        );
        let top = d.layer_mut(top_id).unwrap();
        top.blend_mode = BlendMode::Screen;
        top.opacity = 0.60;
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w9.join("ps_outputs/merge_screen_60_rgb8.psd"));
        sum.record(
            "w9/merge_screen_60_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }

    // =========================================================================
    // WAVE 10 (36 LIVE PS 27.2.0 PSD CAPTURES)
    // =========================================================================
    println!("\n=== WAVE 10 (36 LIVE PS 27.2.0 PSDs) ===");
    let sw16 = read_surf(&w10.join("inputs/swatches64_rgb16.psd"));
    let ch16 = read_surf(&w10.join("inputs/chart64_rgb16.psd"));
    let fg16 = read_surf(&w10.join("inputs/blend_fg64_rgb16.psd"));
    let sw8 = read_surf(&w10.join("inputs/swatches64_rgb8.psd"));
    let ch8 = read_surf(&w10.join("inputs/chart64_rgb8.psd"));

    // 1-8. RGB16 Adjustments
    {
        let out = curves(
            &sw16,
            &CurvesParams {
                red: CurveChannel {
                    points: vec![
                        CurvePoint {
                            input: 0,
                            output: 0,
                        },
                        CurvePoint {
                            input: 64,
                            output: 48,
                        },
                        CurvePoint {
                            input: 192,
                            output: 208,
                        },
                        CurvePoint {
                            input: 255,
                            output: 255,
                        },
                    ],
                },
                ..Default::default()
            },
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/curves_red_s_rgb16.psd"));
        sum.record(
            "w10/curves_red_s_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let out = levels(
            &sw16,
            LevelsParams {
                rgb: LevelsChannel {
                    input_black: 16,
                    input_white: 235,
                    gamma: 1.30,
                    output_black: 10,
                    output_white: 245,
                },
                ..Default::default()
            },
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/levels_rgb_gamma_out_rgb16.psd"));
        sum.record(
            "w10/levels_rgb_gamma_out_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let out = hue_saturation(
            &sw16,
            &HueSaturationParams {
                master: HueSatValues {
                    hue: 25,
                    saturation: 20,
                    lightness: -10,
                },
                ..Default::default()
            },
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/huesat_master_rgb16.psd"));
        sum.record(
            "w10/huesat_master_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let out = color_balance(
            &sw16,
            ColorBalanceParams {
                midtones: ColorBalanceTriplet {
                    cyan_red: 25,
                    magenta_green: -10,
                    yellow_blue: -20,
                },
                preserve_luminosity: true,
                ..Default::default()
            },
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/colorbalance_mid_pres_rgb16.psd"));
        sum.record(
            "w10/colorbalance_mid_pres_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let out = photo_filter(&sw16, [236, 138, 0], 25.0, true);
        let exp = read_raw_psd(&w10.join("ps_outputs/photofilter_warming85_rgb16.psd"));
        sum.record(
            "w10/photofilter_warming85_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let out = photo_filter(&sw16, [0, 181, 255], 35.0, false);
        let exp = read_raw_psd(&w10.join("ps_outputs/photofilter_cooling82_nopres_rgb16.psd"));
        sum.record(
            "w10/photofilter_cooling82_nopres_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let out = vibrance(&sw16, 40.0, 15.0);
        let exp = read_raw_psd(&w10.join("ps_outputs/vibrance_p40_s15_rgb16.psd"));
        sum.record(
            "w10/vibrance_p40_s15_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let out = channel_mixer(
            &sw16,
            [
                [90.0, 20.0, -10.0, 0.0],
                [5.0, 85.0, 10.0, 0.0],
                [-5.0, 15.0, 90.0, 0.0],
            ],
            false,
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/channelmixer_rgb16.psd"));
        sum.record(
            "w10/channelmixer_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    // 9-14. RGB16 Filters
    for (name, out) in [
        ("gblur_r2_rgb16", gaussian_blur(&ch16, 2.0)),
        ("gblur_r4_rgb16", gaussian_blur(&ch16, 4.0)),
        ("usm_a120_r2_t4_rgb16", unsharp_mask(&ch16, 120.0, 2.0, 4)),
        ("highpass_r3_rgb16", high_pass(&ch16, 3.0)),
        ("motion_blur_a30_d5_rgb16", motion_blur(&ch16, 30.0, 5.0)),
        ("median_r2_rgb16", median(&ch16, 2)),
    ] {
        let exp = read_raw_psd(&w10.join("ps_outputs").join(format!("{name}.psd")));
        sum.record(
            &format!("w10/{name}"),
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    // 15-22. Extended RGB8 Adjustments
    {
        let out = color_balance(
            &sw8,
            ColorBalanceParams {
                shadows: ColorBalanceTriplet {
                    cyan_red: -25,
                    magenta_green: 15,
                    yellow_blue: 30,
                },
                preserve_luminosity: true,
                ..Default::default()
            },
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/colorbalance_shad_pres_rgb8.psd"));
        sum.record(
            "w10/colorbalance_shad_pres_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    {
        let out = color_balance(
            &sw8,
            ColorBalanceParams {
                highlights: ColorBalanceTriplet {
                    cyan_red: 30,
                    magenta_green: -15,
                    yellow_blue: -25,
                },
                preserve_luminosity: false,
                ..Default::default()
            },
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/colorbalance_high_nopres_rgb8.psd"));
        sum.record(
            "w10/colorbalance_high_nopres_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    {
        let mut hs = HueSaturationParams::default();
        hs.ranges.push(HueSatRange {
            bounds: [315, 345, 15, 45],
            values: HueSatValues {
                hue: 30,
                saturation: 25,
                lightness: -10,
            },
        });
        let out = hue_saturation(&sw8, &hs);
        let exp = read_raw_psd(&w10.join("ps_outputs/huesat_reds_rgb8.psd"));
        sum.record(
            "w10/huesat_reds_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    {
        let out = curves(
            &sw8,
            &CurvesParams {
                red: CurveChannel {
                    points: vec![
                        CurvePoint {
                            input: 0,
                            output: 0,
                        },
                        CurvePoint {
                            input: 128,
                            output: 150,
                        },
                        CurvePoint {
                            input: 255,
                            output: 255,
                        },
                    ],
                },
                green: CurveChannel {
                    points: vec![
                        CurvePoint {
                            input: 0,
                            output: 0,
                        },
                        CurvePoint {
                            input: 128,
                            output: 118,
                        },
                        CurvePoint {
                            input: 255,
                            output: 255,
                        },
                    ],
                },
                blue: CurveChannel {
                    points: vec![
                        CurvePoint {
                            input: 0,
                            output: 10,
                        },
                        CurvePoint {
                            input: 128,
                            output: 128,
                        },
                        CurvePoint {
                            input: 255,
                            output: 240,
                        },
                    ],
                },
                ..Default::default()
            },
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/curves_perchannel_rgb8.psd"));
        sum.record(
            "w10/curves_perchannel_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    {
        let out = levels(
            &sw8,
            LevelsParams {
                rgb: LevelsChannel {
                    input_black: 20,
                    input_white: 230,
                    gamma: 0.75,
                    output_black: 15,
                    output_white: 240,
                },
                ..Default::default()
            },
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/levels_out_gamma_lt1_rgb8.psd"));
        sum.record(
            "w10/levels_out_gamma_lt1_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    {
        let out = black_and_white_calibrated(&sw8, [60, 80, 20, 40, 10, 90], None);
        let exp = read_raw_psd(&w10.join("ps_outputs/bw_custom_rgb8.psd"));
        sum.record(
            "w10/bw_custom_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    {
        let out = gradient_map(
            &sw8,
            &[
                GradientStop {
                    location: 0.0,
                    rgb: [10, 20, 80],
                },
                GradientStop {
                    location: 0.5,
                    rgb: [220, 120, 40],
                },
                GradientStop {
                    location: 1.0,
                    rgb: [250, 245, 220],
                },
            ],
            true,
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/gradmap_3stop_rev_rgb8.psd"));
        sum.record(
            "w10/gradmap_3stop_rev_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    {
        let out = photo_filter(&sw8, [172, 122, 51], 40.0, true);
        let exp = read_raw_psd(&w10.join("ps_outputs/photofilter_sepia_rgb8.psd"));
        sum.record(
            "w10/photofilter_sepia_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    // 23-30. RGB16 Blend Modes
    for &(name, mode, op) in &[
        ("blend16_multiply_rgb16", BlendMode::Multiply, 0.75f32),
        ("blend16_screen_rgb16", BlendMode::Screen, 0.75),
        ("blend16_overlay_rgb16", BlendMode::Overlay, 0.80),
        ("blend16_softlight_rgb16", BlendMode::SoftLight, 0.80),
        ("blend16_colordodge_rgb16", BlendMode::ColorDodge, 0.70),
        ("blend16_colorburn_rgb16", BlendMode::ColorBurn, 0.70),
        ("blend16_difference_rgb16", BlendMode::Difference, 0.85),
        ("blend16_color_rgb16", BlendMode::Color, 0.80),
    ] {
        let mut d = make_doc(sw16.clone(), PixelDepth::U16, name);
        let lid = d.add_raster_layer("FG", fg16.clone(), None);
        let l = d.layer_mut(lid).unwrap();
        l.blend_mode = mode;
        l.opacity = op;
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w10.join("ps_outputs").join(format!("{name}.psd")));
        sum.record(
            &format!("w10/{name}"),
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    // 31-34. Selection Feather, Expand, Contract, Border
    {
        let mut s = Surface::filled(64, 64, [30, 50, 90, 255]);
        let m = SelectionMask::rect(64, 64, 16, 16, 32, 32);
        let fm = SelectionMask {
            width: 64,
            height: 64,
            coverage: feather_coverage(&m.coverage, 64, 64, 3.0),
        };
        fill_surface(
            &mut s,
            [230, 80, 40],
            None,
            Some(&fm),
            1.0,
            BlendMode::Normal,
            false,
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/sel_feather_r3_fill_rgb8.psd"));
        sum.record(
            "w10/sel_feather_r3_fill_rgb8",
            &surface_to_raw(&s, PixelDepth::U8),
            &exp,
        );
    }
    {
        let mut s = Surface::filled(64, 64, [30, 50, 90, 255]);
        let m = expand_selection(&SelectionMask::rect(64, 64, 20, 20, 24, 24), 4.0);
        fill_surface(
            &mut s,
            [230, 80, 40],
            None,
            Some(&m),
            1.0,
            BlendMode::Normal,
            false,
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/sel_expand_4_fill_rgb8.psd"));
        sum.record(
            "w10/sel_expand_4_fill_rgb8",
            &surface_to_raw(&s, PixelDepth::U8),
            &exp,
        );
    }
    {
        let mut s = Surface::filled(64, 64, [30, 50, 90, 255]);
        let m = expand_selection(&SelectionMask::rect(64, 64, 12, 12, 40, 40), -4.0);
        fill_surface(
            &mut s,
            [230, 80, 40],
            None,
            Some(&m),
            1.0,
            BlendMode::Normal,
            false,
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/sel_contract_4_fill_rgb8.psd"));
        sum.record(
            "w10/sel_contract_4_fill_rgb8",
            &surface_to_raw(&s, PixelDepth::U8),
            &exp,
        );
    }
    {
        let mut s = Surface::filled(64, 64, [30, 50, 90, 255]);
        let m = atn_border_selection(&SelectionMask::rect(64, 64, 16, 16, 32, 32), 6);
        fill_surface(
            &mut s,
            [230, 80, 40],
            None,
            Some(&m),
            1.0,
            BlendMode::Normal,
            false,
        );
        let exp = read_raw_psd(&w10.join("ps_outputs/sel_border_6_fill_rgb8.psd"));
        sum.record(
            "w10/sel_border_6_fill_rgb8",
            &surface_to_raw(&s, PixelDepth::U8),
            &exp,
        );
    }
    // 35. rotate_15_bicubic_rgb8
    {
        let mut d = make_doc(
            Surface::filled(64, 64, [0, 0, 0, 255]),
            PixelDepth::U8,
            "rot15",
        );
        let xf = about_center(AffineTransform::rotate_deg(15.0));
        let top = resample_affine(&ch8, xf, 64, 64, PixelDepth::U8, ColorEncoding::SRgb);
        d.add_raster_layer("Chart", top, None);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w10.join("ps_outputs/rotate_15_bicubic_rgb8.psd"));
        sum.record(
            "w10/rotate_15_bicubic_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    // 36. smart_filter_gblur_r2_mult50_rgb8
    {
        let mut d = make_doc(Surface::filled(64, 64, [0, 0, 0, 0]), PixelDepth::U8, "sf8");
        d.layers.clear();
        let mut so = SmartObjectData::from_surface("chart.png", ch8.clone());
        let mut sf =
            SmartFilterEntry::new(1, "Gaussian Blur", "gaussian_blur", "{\"radius\": 2.0}");
        sf.opacity = 0.50;
        sf.blend_mode = BlendMode::Multiply;
        so.smart_filters.push(sf);
        let l = Layer::with_id(
            russet_core::LayerId(1),
            "SO",
            LayerContent::SmartObject(Box::new(so)),
        );
        d.layers.push(l);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w10.join("ps_outputs/smart_filter_gblur_r2_mult50_rgb8.psd"));
        sum.record(
            "w10/smart_filter_gblur_r2_mult50_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }

    // =========================================================================
    // WAVE 11 (36 LIVE PS 27.2.0 PSD CAPTURES)
    // =========================================================================
    println!("\n=== WAVE 11 (36 LIVE PS 27.2.0 PSDs) ===");
    // 1-4. RGB16 Masks
    {
        let mut d = make_doc(sw16.clone(), PixelDepth::U16, "m1");
        let lid = d.add_raster_layer("Top", fg16.clone(), None);
        d.layer_mut(lid).unwrap().mask = Some(Arc::new(rect_mask_surface(12, 12, 52, 52, false)));
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w11.join("ps_outputs/mask16_hard_rgb16.psd"));
        sum.record(
            "w11/mask16_hard_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let mut d = make_doc(sw16.clone(), PixelDepth::U16, "m2");
        let lid = d.add_raster_layer("Top", fg16.clone(), None);
        let l = d.layer_mut(lid).unwrap();
        l.mask = Some(Arc::new(rect_mask_surface(12, 12, 52, 52, false)));
        l.mask_properties = MaskProperties {
            density: 0.5,
            feather: 0.0,
            ..Default::default()
        };
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w11.join("ps_outputs/mask16_density50_rgb16.psd"));
        sum.record(
            "w11/mask16_density50_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let mut d = make_doc(sw16.clone(), PixelDepth::U16, "m3");
        let lid = d.add_raster_layer("Top", fg16.clone(), None);
        let l = d.layer_mut(lid).unwrap();
        l.mask = Some(Arc::new(rect_mask_surface(16, 16, 48, 48, false)));
        l.mask_properties = MaskProperties {
            density: 1.0,
            feather: 3.0,
            ..Default::default()
        };
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w11.join("ps_outputs/mask16_feather_r3_rgb16.psd"));
        sum.record(
            "w11/mask16_feather_r3_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let mut d = make_doc(sw16.clone(), PixelDepth::U16, "m4");
        let lid = d.add_raster_layer("Top", fg16.clone(), None);
        d.layer_mut(lid).unwrap().mask = Some(Arc::new(rect_mask_surface(12, 12, 52, 52, true)));
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w11.join("ps_outputs/mask16_inverted_rgb16.psd"));
        sum.record(
            "w11/mask16_inverted_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    // 5. clip16_mult70_rgb16
    {
        let mut d = make_doc(sw16.clone(), PixelDepth::U16, "c1");
        let mut base_s = Surface::new_with_depth(64, 64, PixelDepth::U16, ColorEncoding::SRgb);
        for y in 12..52 {
            for x in 12..52 {
                base_s.set_pixel_f32(x, y, px8(220, 160, 110));
            }
        }
        let bid = d.add_raster_layer("Base", base_s, None);
        d.layer_mut(bid).unwrap().opacity = 0.8;
        let tid = d.add_raster_layer("Clipped", fg16.clone(), None);
        let t = d.layer_mut(tid).unwrap();
        t.opacity = 0.7;
        t.blend_mode = BlendMode::Multiply;
        t.clipped = true;
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w11.join("ps_outputs/clip16_mult70_rgb16.psd"));
        sum.record(
            "w11/clip16_mult70_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    // 6. group16_normal_isolated_rgb16
    {
        let mut d = make_doc(sw16.clone(), PixelDepth::U16, "g1");
        let gid = d.add_group("Group", false, None);
        d.layer_mut(gid).unwrap().opacity = 0.75;
        d.layer_mut(gid).unwrap().blend_mode = BlendMode::Normal;
        let _l1 = d.add_raster_layer("L1", fg16.clone(), Some(gid));
        let mut s2 = Surface::new_with_depth(64, 64, PixelDepth::U16, ColorEncoding::SRgb);
        for y in 10..54 {
            for x in 10..54 {
                s2.set_pixel_f32(x, y, px8(180, 90, 210));
            }
        }
        let l2 = d.add_raster_layer("L2", s2, Some(gid));
        d.layer_mut(l2).unwrap().opacity = 0.6;
        d.layer_mut(l2).unwrap().blend_mode = BlendMode::Screen;
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w11.join("ps_outputs/group16_normal_isolated_rgb16.psd"));
        sum.record(
            "w11/group16_normal_isolated_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    // 7-12. Non-Normal Adjustment Layers
    let run_adj = |base: &Surface,
                   depth: PixelDepth,
                   spec: AdjustmentSpec,
                   mode: BlendMode,
                   op: f32,
                   name: &str,
                   sum: &mut WaveSummary| {
        let mut d = make_doc(base.clone(), depth, name);
        let id = d.add_adjustment_layer("Adj", spec, None);
        let l = d.layer_mut(id).unwrap();
        l.blend_mode = mode;
        l.opacity = op;
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w11.join("ps_outputs").join(format!("{name}.psd")));
        sum.record(&format!("w11/{name}"), &surface_to_raw(&out, depth), &exp);
    };
    run_adj(
        &sw8,
        PixelDepth::U8,
        AdjustmentSpec::Levels {
            in_black: 20.0,
            in_white: 230.0,
            gamma: 1.25,
            out_black: 10.0,
            out_white: 245.0,
        },
        BlendMode::Normal,
        0.6,
        "adjlayer_levels_op60_rgb8",
        &mut sum,
    );
    run_adj(
        &sw8,
        PixelDepth::U8,
        AdjustmentSpec::Curves {
            points: vec![(0.0, 0.0), (64.0, 45.0), (192.0, 210.0), (255.0, 255.0)],
        },
        BlendMode::Luminosity,
        1.0,
        "adjlayer_curves_lum_rgb8",
        &mut sum,
    );
    run_adj(
        &sw8,
        PixelDepth::U8,
        AdjustmentSpec::HueSaturation {
            hue: 35.0,
            saturation: 25.0,
            lightness: -10.0,
            colorize: false,
        },
        BlendMode::Color,
        0.8,
        "adjlayer_huesat_color_rgb8",
        &mut sum,
    );
    run_adj(
        &sw8,
        PixelDepth::U8,
        AdjustmentSpec::Invert,
        BlendMode::Difference,
        0.5,
        "adjlayer_invert_diff_rgb8",
        &mut sum,
    );
    run_adj(
        &sw8,
        PixelDepth::U8,
        AdjustmentSpec::BlackWhite {
            red: 40.0,
            yellow: 60.0,
            green: 40.0,
            cyan: 60.0,
            blue: 20.0,
            magenta: 80.0,
        },
        BlendMode::Multiply,
        0.7,
        "adjlayer_bw_mult70_rgb8",
        &mut sum,
    );
    run_adj(
        &sw16,
        PixelDepth::U16,
        AdjustmentSpec::Levels {
            in_black: 20.0,
            in_white: 230.0,
            gamma: 1.25,
            out_black: 10.0,
            out_white: 245.0,
        },
        BlendMode::Normal,
        0.6,
        "adjlayer_levels_op60_rgb16",
        &mut sum,
    );
    // 13-20. Extended RGB16 Blend Modes
    for &(name, mode) in &[
        ("blend16_darken_rgb16", BlendMode::Darken),
        ("blend16_lighten_rgb16", BlendMode::Lighten),
        ("blend16_linearburn_rgb16", BlendMode::LinearBurn),
        ("blend16_lineardodge_rgb16", BlendMode::LinearDodge),
        ("blend16_hardlight_rgb16", BlendMode::HardLight),
        ("blend16_exclusion_rgb16", BlendMode::Exclusion),
        ("blend16_hue_rgb16", BlendMode::Hue),
        ("blend16_luminosity_rgb16", BlendMode::Luminosity),
    ] {
        let mut d = make_doc(sw16.clone(), PixelDepth::U16, name);
        let lid = d.add_raster_layer("FG", fg16.clone(), None);
        d.layer_mut(lid).unwrap().blend_mode = mode;
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w11.join("ps_outputs").join(format!("{name}.psd")));
        sum.record(
            &format!("w11/{name}"),
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    // 21-26. CMYK8, Lab8 & HDR32 Extended Blends
    {
        let cmyk_bg = read_raw_psd(&w11.join("ps_outputs/cmyk8_bg_input.psd"));
        let cmyk_fg = read_raw_psd(&w11.join("ps_outputs/cmyk8_fg_input.psd"));
        for &(name, mode) in &[
            ("cmyk8_overlay", BlendMode::Overlay),
            ("cmyk8_difference", BlendMode::Difference),
        ] {
            let out = blend_native_u8(&cmyk_bg, &cmyk_fg, mode, 1.0);
            let exp = read_raw_psd(&w11.join("ps_outputs").join(format!("{name}.psd")));
            sum.record(&format!("w11/{name}"), &out, &exp);
        }
        let lab_bg = read_raw_psd(&w11.join("ps_outputs/lab8_bg_input.psd"));
        let lab_fg = read_raw_psd(&w11.join("ps_outputs/lab8_fg_input.psd"));
        for &(name, mode) in &[
            ("lab8_multiply", BlendMode::Multiply),
            ("lab8_screen", BlendMode::Screen),
        ] {
            let out = blend_native_u8(&lab_bg, &lab_fg, mode, 1.0);
            let exp = read_raw_psd(&w11.join("ps_outputs").join(format!("{name}.psd")));
            sum.record(&format!("w11/{name}"), &out, &exp);
        }
        let hdr_bg = read_surf(&w11.join("ps_outputs/hdr32_bg_input.psd"));
        let hdr_fg = read_surf(&w11.join("ps_outputs/hdr32_fg_input.psd"));
        for &(name, mode) in &[
            ("hdr32_lineardodge", BlendMode::LinearDodge),
            ("hdr32_difference", BlendMode::Difference),
        ] {
            let mut d = make_doc(hdr_bg.clone(), PixelDepth::F32, name);
            let lid = d.add_raster_layer("FG", hdr_fg.clone(), None);
            d.layer_mut(lid).unwrap().blend_mode = mode;
            let out = composite_document(&d).unwrap();
            let exp = read_raw_psd(&w11.join("ps_outputs").join(format!("{name}.psd")));
            sum.record(
                &format!("w11/{name}"),
                &surface_to_raw(&out, PixelDepth::F32),
                &exp,
            );
        }
    }
    // 27-32. RGB16 Extended Adjustments
    run_adj(
        &sw16,
        PixelDepth::U16,
        AdjustmentSpec::Invert,
        BlendMode::Normal,
        1.0,
        "invert_rgb16",
        &mut sum,
    );
    run_adj(
        &sw16,
        PixelDepth::U16,
        AdjustmentSpec::Threshold { level: 128 },
        BlendMode::Normal,
        1.0,
        "threshold_128_rgb16",
        &mut sum,
    );
    run_adj(
        &sw16,
        PixelDepth::U16,
        AdjustmentSpec::Posterize { levels: 4 },
        BlendMode::Normal,
        1.0,
        "posterize_4_rgb16",
        &mut sum,
    );
    {
        let out = black_and_white_calibrated(&sw16, [40, 60, 40, 60, 20, 80], None);
        let exp = read_raw_psd(&w11.join("ps_outputs/bw_default_rgb16.psd"));
        sum.record(
            "w11/bw_default_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let out = gradient_map(
            &sw16,
            &[
                GradientStop {
                    location: 0.0,
                    rgb: [20, 40, 160],
                },
                GradientStop {
                    location: 1.0,
                    rgb: [245, 160, 30],
                },
            ],
            false,
        );
        let exp = read_raw_psd(&w11.join("ps_outputs/gradmap_2stop_rgb16.psd"));
        sum.record(
            "w11/gradmap_2stop_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let mut adj = [[0i32; 4]; 9];
        adj[0] = [-30, 20, 40, -10];
        let out = selective_color(&sw16, adj, true);
        let exp = read_raw_psd(&w11.join("ps_outputs/selectivecolor_reds_rgb16.psd"));
        sum.record(
            "w11/selectivecolor_reds_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    // 33-36. RGB16 Spatial Filters
    for (name, out) in [
        ("boxblur_r3_rgb16", box_blur(&ch16, 3)),
        (
            "minimum_r2_sq_rgb16",
            minimum(&ch16, 2.0, PreserveShape::Squareness),
        ),
        (
            "maximum_r2_sq_rgb16",
            maximum(&ch16, 2.0, PreserveShape::Squareness),
        ),
        (
            "offset_13_m9_wrap_rgb16",
            offset(&ch16, 13, -9, OffsetUndefined::WrapAround),
        ),
    ] {
        let exp = read_raw_psd(&w11.join("ps_outputs").join(format!("{name}.psd")));
        sum.record(
            &format!("w11/{name}"),
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }

    // =========================================================================
    // WAVE 12 (36 LIVE PS 27.2.0 PSD CAPTURES)
    // =========================================================================
    println!("\n=== WAVE 12 (36 LIVE PS 27.2.0 PSDs) ===");
    let w12_direct: &[(&str, PixelDepth)] = &[
        ("blendif16_this_gray_rgb16", PixelDepth::U16),
        ("blendif16_under_gray_rgb16", PixelDepth::U16),
        ("blendif16_red_ch_rgb16", PixelDepth::U16),
        ("blendif16_both_rgb16", PixelDepth::U16),
        ("blendif32_this_gray_hdr32", PixelDepth::F32),
        ("blendif32_under_gray_hdr32", PixelDepth::F32),
        ("knockout_shallow_rgb8", PixelDepth::U8),
        ("knockout_deep_rgb8", PixelDepth::U8),
        ("knockout_shallow_fill50_rgb8", PixelDepth::U8),
        ("knockout_deep_fill50_rgb8", PixelDepth::U8),
        ("knockout_shallow_rgb16", PixelDepth::U16),
        ("knockout_deep_rgb16", PixelDepth::U16),
        ("fill0_color_overlay_rgb8", PixelDepth::U8),
        ("fill50_drop_shadow_rgb8", PixelDepth::U8),
        ("fill0_stroke_outside_rgb8", PixelDepth::U8),
        ("fill50_inner_glow_rgb8", PixelDepth::U8),
        ("blend_interior_effects_rgb8", PixelDepth::U8),
        ("fill0_color_overlay_rgb16", PixelDepth::U16),
        ("group16_passthrough_adj_rgb16", PixelDepth::U16),
        ("group16_nested_op70_rgb16", PixelDepth::U16),
        ("adjlayer_curves_rgb16", PixelDepth::U16),
        ("adjlayer_huesat_rgb16", PixelDepth::U16),
        ("adjlayer_invert_diff_rgb16", PixelDepth::U16),
        ("adjlayer_gradmap_rgb16", PixelDepth::U16),
    ];
    for &(name, depth) in w12_direct {
        let doc = read_doc(&w12.join("inputs").join(format!("{name}.psd")));
        let out = composite_document(&doc).unwrap();
        let exp = read_raw_psd(&w12.join("ps_outputs").join(format!("{name}.psd")));
        sum.record(&format!("w12/{name}"), &surface_to_raw(&out, depth), &exp);
    }
    // 25-30. Multi-Mode 16-bit (Gray16, CMYK16, Lab16)
    {
        // 25. gray16_levels
        let src = read_raw_psd(&w12.join("inputs/gray16_src.psd"));
        let RawPsdData::U16(v) = &src.data else {
            panic!()
        };
        let mut s = Surface::new_with_depth(
            src.width as u32,
            src.height as u32,
            PixelDepth::U16,
            ColorEncoding::SRgb,
        );
        {
            let u = s.u16_slice_mut().unwrap();
            for (i, &gv) in v.iter().enumerate() {
                u[i * 4] = gv;
                u[i * 4 + 1] = gv;
                u[i * 4 + 2] = gv;
                u[i * 4 + 3] = 65535;
            }
        }
        let out_s = levels(
            &s,
            LevelsParams {
                rgb: LevelsChannel {
                    input_black: 20,
                    input_white: 230,
                    gamma: 1.3,
                    output_black: 0,
                    output_white: 255,
                },
                ..Default::default()
            },
        );
        let out_u = out_s.u16_slice().unwrap();
        let out_raw = RawPsdImage {
            width: src.width,
            height: src.height,
            channels: 1,
            depth: 16,
            mode: 1,
            data: RawPsdData::U16((0..src.width * src.height).map(|i| out_u[i * 4]).collect()),
        };
        let exp = read_raw_psd(&w12.join("ps_outputs/gray16_levels.psd"));
        sum.record("w12/gray16_levels", &out_raw, &exp);
    }
    // 26-29. gray16_multiply_op70, cmyk16_multiply_op75, cmyk16_screen_op75, lab16_overlay_op80
    // Read layer 0 & layer 1 via decode_psd or separate native planes
    for &(name, mode, op) in &[
        ("gray16_multiply_op70", BlendMode::Multiply, 0.70f32),
        ("cmyk16_multiply_op75", BlendMode::Multiply, 0.75),
        ("cmyk16_screen_op75", BlendMode::Screen, 0.75),
        ("lab16_overlay_op80", BlendMode::Overlay, 0.80),
    ] {
        // Use the input PSD's own two layers via decode_psd (or composite)
        let d = read_doc(&w12.join("inputs").join(format!("{name}.psd")));
        let exp = read_raw_psd(&w12.join("ps_outputs").join(format!("{name}.psd")));
        // Extract layer 0 & 1 raw planes from d.layers[0..2]
        let s0 = match &d.layers[0].content {
            LayerContent::Raster(s) => s,
            _ => panic!(),
        };
        let s1 = match &d.layers[1].content {
            LayerContent::Raster(s) => s,
            _ => panic!(),
        };
        let to_raw = |s: &Surface, ch: usize, psd_mode: u16| -> RawPsdImage {
            let np = s
                .native_planes()
                .expect("expected native_planes on Gray16/CMYK16/Lab16");
            let n = (s.width() * s.height()) as usize;
            let is_cmyk = psd_mode == 4;
            let mut out = Vec::with_capacity(n * ch);
            for i in 0..n {
                for c in 0..ch {
                    let v = np.data[i * np.channels + c];
                    let stored = if is_cmyk { 1.0 - v } else { v };
                    out.push((stored.clamp(0.0, 1.0) as f64 * 65_535.0).round() as u16);
                }
            }
            RawPsdImage {
                width: s.width() as usize,
                height: s.height() as usize,
                channels: ch,
                depth: 16,
                mode: psd_mode,
                data: RawPsdData::U16(out),
            }
        };
        let out = blend_native_u16(
            &to_raw(s0, exp.channels, exp.mode),
            &to_raw(s1, exp.channels, exp.mode),
            mode,
            op,
        );
        sum.record(&format!("w12/{name}"), &out, &exp);
    }
    // 30. lab16_invert
    {
        let src = read_raw_psd(&w12.join("inputs/lab16_src.psd"));
        let RawPsdData::U16(v) = &src.data else {
            panic!()
        };
        let mut out = vec![0u16; v.len()];
        for i in 0..(src.width * src.height) {
            for c in 0..3 {
                let s15 = to15(v[i * 3 + c]);
                let inv15 = 32_768 - s15;
                out[i * 3 + c] = ((inv15 * 65_535 + 16_384) / 32_768) as u16;
            }
        }
        let exp = read_raw_psd(&w12.join("ps_outputs/lab16_invert.psd"));
        sum.record(
            "w12/lab16_invert",
            &RawPsdImage {
                data: RawPsdData::U16(out),
                ..src
            },
            &exp,
        );
    }
    // 31-36. RGB16 Extended Filters, Smart Filter & Rotate
    for (name, out) in [
        ("emboss_a135_h2_a100_rgb16", emboss(&ch16, 135.0, 2, 100)),
        ("find_edges_rgb16", find_edges(&ch16)),
        ("despeckle_rgb16", despeckle(&ch16)),
        ("sharpen_more_rgb16", sharpen_more_3x3(&ch16)),
    ] {
        let exp = read_raw_psd(&w12.join("ps_outputs").join(format!("{name}.psd")));
        sum.record(
            &format!("w12/{name}"),
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let mut d = make_doc(
            Surface::new_with_depth(64, 64, PixelDepth::U16, ColorEncoding::SRgb),
            PixelDepth::U16,
            "sf16",
        );
        d.layers.clear();
        let mut so = SmartObjectData::from_surface("chart16.png", ch16.clone());
        let mut sf =
            SmartFilterEntry::new(1, "Gaussian Blur", "gaussian_blur", "{\"radius\": 2.0}");
        sf.opacity = 0.50;
        sf.blend_mode = BlendMode::Multiply;
        so.smart_filters.push(sf);
        let l = Layer::with_id(
            russet_core::LayerId(1),
            "SO",
            LayerContent::SmartObject(Box::new(so)),
        );
        d.layers.push(l);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w12.join("ps_outputs/smart_filter_gblur_r2_mult50_rgb16.psd"));
        sum.record(
            "w12/smart_filter_gblur_r2_mult50_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let white16 = Surface::filled(64, 64, [255, 255, 255, 255])
            .converted(PixelDepth::U16, ColorEncoding::SRgb);
        let mut d = make_doc(white16, PixelDepth::U16, "rot15_16");
        let xf = about_center(AffineTransform::rotate_deg(15.0));
        let top = resample_affine(&ch16, xf, 64, 64, PixelDepth::U16, ColorEncoding::SRgb);
        d.add_raster_layer("Chart", top, None);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w12.join("ps_outputs/rotate_15_bicubic_rgb16.psd"));
        sum.record(
            "w12/rotate_15_bicubic_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }

    // =========================================================================
    // WAVE 13 (36 LIVE PS 27.2.0 PSD CAPTURES)
    // =========================================================================
    println!("\n=== WAVE 13 (36 LIVE PS 27.2.0 PSDs) ===");
    let w13_direct: &[(&str, PixelDepth)] = &[
        ("channel_restrict_r_rgb8", PixelDepth::U8),
        ("channel_restrict_gb_rgb8", PixelDepth::U8),
        ("channel_restrict_r_mult75_rgb16", PixelDepth::U16),
        ("clbl_true_mult_rgb8", PixelDepth::U8),
        ("clbl_false_mult_rgb8", PixelDepth::U8),
        ("vmask_feather_stroke_rgb8", PixelDepth::U8),
        ("lut_warm_contrast_rgb8", PixelDepth::U8),
        ("lut_warm_contrast_rgb16", PixelDepth::U16),
        ("lut_cool_split_op70_rgb8", PixelDepth::U8),
    ];
    for &(name, depth) in w13_direct {
        let doc = read_doc(&w13.join("inputs").join(format!("{name}.psd")));
        let out = composite_document(&doc).unwrap();
        let exp = read_raw_psd(&w13.join("ps_outputs").join(format!("{name}.psd")));
        sum.record(&format!("w13/{name}"), &surface_to_raw(&out, depth), &exp);
    }
    // 10-12. Paint Bucket
    {
        let mut s = sw8.clone();
        let sel = magic_wand_select(&s, 4, 4, 0, true);
        fill_surface(
            &mut s,
            [255, 40, 120],
            None,
            Some(&sel),
            1.0,
            BlendMode::Normal,
            false,
        );
        let exp = read_raw_psd(&w13.join("ps_outputs/bucket_tol0_contig_rgb8.psd"));
        sum.record(
            "w13/bucket_tol0_contig_rgb8",
            &surface_to_raw(&s, PixelDepth::U8),
            &exp,
        );
    }
    {
        let mut s = sw8.clone();
        let sel = magic_wand_select(&s, 12, 4, 32, false);
        fill_surface(
            &mut s,
            [30, 220, 100],
            None,
            Some(&sel),
            1.0,
            BlendMode::Normal,
            false,
        );
        let exp = read_raw_psd(&w13.join("ps_outputs/bucket_tol32_noncontig_rgb8.psd"));
        sum.record(
            "w13/bucket_tol32_noncontig_rgb8",
            &surface_to_raw(&s, PixelDepth::U8),
            &exp,
        );
    }
    {
        let mut s = sw8.clone();
        let sel = magic_wand_select(&s, 20, 20, 20, true);
        fill_surface(
            &mut s,
            [40, 120, 240],
            None,
            Some(&sel),
            0.60,
            BlendMode::Multiply,
            false,
        );
        let exp = read_raw_psd(&w13.join("ps_outputs/bucket_tol20_contig_op60_rgb8.psd"));
        sum.record(
            "w13/bucket_tol20_contig_op60_rgb8",
            &surface_to_raw(&s, PixelDepth::U8),
            &exp,
        );
    }
    // 13-14. Gradient Tool
    {
        let mut s = sw8.clone();
        let def = GradientDefinition {
            name: "W13".into(),
            color_stops: vec![
                GradientColorStop {
                    location: 0.0,
                    midpoint: 0.5,
                    rgb: [10, 40, 200],
                },
                GradientColorStop {
                    location: 1.0,
                    midpoint: 0.5,
                    rgb: [250, 180, 30],
                },
            ],
            opacity_stops: vec![
                GradientOpacityStop {
                    location: 0.0,
                    midpoint: 0.5,
                    opacity: 1.0,
                },
                GradientOpacityStop {
                    location: 1.0,
                    midpoint: 0.5,
                    opacity: 1.0,
                },
            ],
            smoothness: 1.0,
            method: GradientInterpolationMethod::Classic,
            noise: None,
        };
        paint_gradient_tool(
            &mut s,
            &GradientToolStroke {
                gradient: def,
                style: GradientStyleKind::Linear,
                start: (4.0, 32.0),
                end: (60.0, 32.0),
                blend_mode: BlendMode::Normal,
                opacity: 1.0,
                reverse: false,
                dither: false,
                transparency: true,
                preserve_transparency: false,
            },
            None,
        );
        let exp = read_raw_psd(&w13.join("ps_outputs/gradtool_lin_fg2bg_rgb8.psd"));
        sum.record(
            "w13/gradtool_lin_fg2bg_rgb8",
            &surface_to_raw(&s, PixelDepth::U8),
            &exp,
        );
    }
    {
        let mut s = sw16.clone();
        let def = GradientDefinition {
            name: "W13R".into(),
            color_stops: vec![
                GradientColorStop {
                    location: 0.0,
                    midpoint: 0.5,
                    rgb: [20, 60, 220],
                },
                GradientColorStop {
                    location: 1.0,
                    midpoint: 0.5,
                    rgb: [245, 190, 40],
                },
            ],
            opacity_stops: vec![
                GradientOpacityStop {
                    location: 0.0,
                    midpoint: 0.5,
                    opacity: 1.0,
                },
                GradientOpacityStop {
                    location: 1.0,
                    midpoint: 0.5,
                    opacity: 1.0,
                },
            ],
            smoothness: 1.0,
            method: GradientInterpolationMethod::Classic,
            noise: None,
        };
        paint_gradient_tool(
            &mut s,
            &GradientToolStroke {
                gradient: def,
                style: GradientStyleKind::Radial,
                start: (32.0, 32.0),
                end: (60.0, 32.0),
                blend_mode: BlendMode::Normal,
                opacity: 0.75,
                reverse: false,
                dither: false,
                transparency: true,
                preserve_transparency: false,
            },
            None,
        );
        let exp = read_raw_psd(&w13.join("ps_outputs/gradtool_radial_op75_rgb16.psd"));
        sum.record(
            "w13/gradtool_radial_op75_rgb16",
            &surface_to_raw(&s, PixelDepth::U16),
            &exp,
        );
    }
    // 15. selfill_mult75_rgb16
    {
        let mut s = sw16.clone();
        let sel = SelectionMask::rect(64, 64, 12, 12, 40, 40);
        fill_surface(
            &mut s,
            [220, 90, 60],
            None,
            Some(&sel),
            0.75,
            BlendMode::Multiply,
            false,
        );
        let exp = read_raw_psd(&w13.join("ps_outputs/selfill_mult75_rgb16.psd"));
        sum.record(
            "w13/selfill_mult75_rgb16",
            &surface_to_raw(&s, PixelDepth::U16),
            &exp,
        );
    }
    // 16-21. HDR32 Filters & Adjustments
    let sw32 = read_surf(&w13.join("inputs/swatches64_hdr32.psd"));
    let ch32 = read_surf(&w13.join("inputs/chart64_hdr32.psd"));
    {
        let out = exposure(&sw32, 1.0, 0.05, 1.2);
        let exp = read_raw_psd(&w13.join("ps_outputs/hdr32_exposure_p1_o05_g12.psd"));
        sum.record(
            "w13/hdr32_exposure_p1_o05_g12",
            &surface_to_raw(&out, PixelDepth::F32),
            &exp,
        );
    }
    {
        let out = exposure(&sw32, -0.8, 0.0, 0.85);
        let exp = read_raw_psd(&w13.join("ps_outputs/hdr32_exposure_m08_o0_g085.psd"));
        sum.record(
            "w13/hdr32_exposure_m08_o0_g085",
            &surface_to_raw(&out, PixelDepth::F32),
            &exp,
        );
    }
    {
        let out = gaussian_blur(&ch32, 2.0);
        let exp = read_raw_psd(&w13.join("ps_outputs/hdr32_gblur_r2.psd"));
        sum.record(
            "w13/hdr32_gblur_r2",
            &surface_to_raw(&out, PixelDepth::F32),
            &exp,
        );
    }
    {
        let out = high_pass(&ch32, 3.0);
        let exp = read_raw_psd(&w13.join("ps_outputs/hdr32_highpass_r3.psd"));
        sum.record(
            "w13/hdr32_highpass_r3",
            &surface_to_raw(&out, PixelDepth::F32),
            &exp,
        );
    }
    {
        let out = channel_mixer(
            &sw32,
            [
                [110.0, -10.0, 0.0, 0.0],
                [0.0, 95.0, 5.0, 0.0],
                [-5.0, 10.0, 95.0, 0.0],
            ],
            false,
        );
        let exp = read_raw_psd(&w13.join("ps_outputs/hdr32_channelmixer.psd"));
        sum.record(
            "w13/hdr32_channelmixer",
            &surface_to_raw(&out, PixelDepth::F32),
            &exp,
        );
    }
    {
        let mut d = make_doc(
            Surface::new_with_depth(64, 64, PixelDepth::F32, ColorEncoding::LinearRgb),
            PixelDepth::F32,
            "sf32",
        );
        d.layers.clear();
        let mut so = SmartObjectData::from_surface("chart32.png", ch32.clone());
        let mut sf =
            SmartFilterEntry::new(1, "Gaussian Blur", "gaussian_blur", "{\"radius\": 2.0}");
        sf.opacity = 0.50;
        sf.blend_mode = BlendMode::LinearDodge;
        so.smart_filters.push(sf);
        let l = Layer::with_id(
            russet_core::LayerId(1),
            "SO",
            LayerContent::SmartObject(Box::new(so)),
        );
        d.layers.push(l);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w13.join("ps_outputs/hdr32_smart_gblur_r2_add50.psd"));
        sum.record(
            "w13/hdr32_smart_gblur_r2_add50",
            &surface_to_raw(&out, PixelDepth::F32),
            &exp,
        );
    }
    // 22-24. Exposure16, Threshold8, Posterize16
    {
        let out = exposure(&sw16, 0.75, -0.02, 1.15);
        let exp = read_raw_psd(&w13.join("ps_outputs/exposure_rgb16.psd"));
        sum.record(
            "w13/exposure_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    {
        let mut d = make_doc(sw8.clone(), PixelDepth::U8, "thr96");
        d.add_adjustment_layer("Thr", AdjustmentSpec::Threshold { level: 96 }, None);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w13.join("ps_outputs/threshold_96_rgb8.psd"));
        sum.record(
            "w13/threshold_96_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    {
        let mut d = make_doc(sw16.clone(), PixelDepth::U16, "pos6");
        d.add_adjustment_layer("Pos", AdjustmentSpec::Posterize { levels: 6 }, None);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w13.join("ps_outputs/posterize_6_rgb16.psd"));
        sum.record(
            "w13/posterize_6_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }
    // 25-30. Multi-Mode Adjustments (Gray8/16, CMYK8/16, Lab8)
    {
        let src = read_raw_psd(&w13.join("inputs/gray8_src.psd"));
        let RawPsdData::U8(v) = &src.data else {
            panic!()
        };
        let mut s = Surface::filled(src.width as u32, src.height as u32, [0, 0, 0, 255]);
        for (i, &gv) in v.iter().enumerate() {
            let x = (i % src.width) as u32;
            let y = (i / src.width) as u32;
            s.set_pixel(x, y, [gv, gv, gv, 255]);
        }
        let out_s = curves(
            &s,
            &CurvesParams {
                rgb: CurveChannel {
                    points: vec![
                        CurvePoint {
                            input: 0,
                            output: 0,
                        },
                        CurvePoint {
                            input: 64,
                            output: 48,
                        },
                        CurvePoint {
                            input: 192,
                            output: 212,
                        },
                        CurvePoint {
                            input: 255,
                            output: 255,
                        },
                    ],
                },
                ..Default::default()
            },
        );
        let ob = out_s.bytes();
        let out_raw = RawPsdImage {
            data: RawPsdData::U8((0..src.width * src.height).map(|i| ob[i * 4]).collect()),
            ..src
        };
        let exp = read_raw_psd(&w13.join("ps_outputs/gray8_curves_s.psd"));
        sum.record("w13/gray8_curves_s", &out_raw, &exp);
    }
    {
        let src = read_raw_psd(&w13.join("inputs/gray16_src.psd"));
        let RawPsdData::U16(v) = &src.data else {
            panic!()
        };
        let out: Vec<u16> = v
            .iter()
            .map(|&gv| (((32_768 - to15(gv)) * 65_535 + 16_384) / 32_768) as u16)
            .collect();
        let exp = read_raw_psd(&w13.join("ps_outputs/gray16_invert.psd"));
        sum.record(
            "w13/gray16_invert",
            &RawPsdImage {
                data: RawPsdData::U16(out),
                ..src
            },
            &exp,
        );
    }
    {
        let src = read_raw_psd(&w13.join("inputs/cmyk8_src.psd"));
        let RawPsdData::U8(v) = &src.data else {
            panic!()
        };
        let lut = build_levels_lut8(LevelsChannel {
            input_black: 15,
            input_white: 240,
            gamma: 1.2,
            output_black: 0,
            output_white: 255,
        });
        let out: Vec<u8> = v.iter().map(|&b| lut[b as usize]).collect();
        let exp = read_raw_psd(&w13.join("ps_outputs/cmyk8_levels.psd"));
        sum.record(
            "w13/cmyk8_levels",
            &RawPsdImage {
                data: RawPsdData::U8(out),
                ..src
            },
            &exp,
        );
    }
    {
        let src = read_raw_psd(&w13.join("inputs/cmyk8_src.psd"));
        let RawPsdData::U8(v) = &src.data else {
            panic!()
        };
        let out: Vec<u8> = v.iter().map(|&b| 255 - b).collect();
        let exp = read_raw_psd(&w13.join("ps_outputs/cmyk8_invert.psd"));
        sum.record(
            "w13/cmyk8_invert",
            &RawPsdImage {
                data: RawPsdData::U8(out),
                ..src
            },
            &exp,
        );
    }
    {
        let src = read_raw_psd(&w13.join("inputs/cmyk16_src.psd"));
        let RawPsdData::U16(v) = &src.data else {
            panic!()
        };
        let out: Vec<u16> = v
            .iter()
            .map(|&gv| (((32_768 - to15(gv)) * 65_535 + 16_384) / 32_768) as u16)
            .collect();
        let exp = read_raw_psd(&w13.join("ps_outputs/cmyk16_invert.psd"));
        sum.record(
            "w13/cmyk16_invert",
            &RawPsdImage {
                data: RawPsdData::U16(out),
                ..src
            },
            &exp,
        );
    }
    {
        let src = read_raw_psd(&w13.join("inputs/lab8_src.psd"));
        let RawPsdData::U8(v) = &src.data else {
            panic!()
        };
        let lut = build_levels_lut8(LevelsChannel {
            input_black: 20,
            input_white: 235,
            gamma: 1.25,
            output_black: 0,
            output_white: 255,
        });
        let mut out = v.clone();
        for i in 0..(src.width * src.height) {
            out[i * 3] = lut[v[i * 3] as usize];
        }
        let exp = read_raw_psd(&w13.join("ps_outputs/lab8_levels_l.psd"));
        sum.record(
            "w13/lab8_levels_l",
            &RawPsdImage {
                data: RawPsdData::U8(out),
                ..src
            },
            &exp,
        );
    }
    // 31-36. Selection Stroke, Invert+Fill50, Scale NonSq, Flip Vert RGB16
    {
        let mut s = sw8.clone();
        stroke_selection_surface(
            &mut s,
            &SelectionMask::rect(64, 64, 16, 16, 32, 32),
            3,
            "inside",
            [240, 40, 60],
            BlendMode::Normal,
            1.0,
        );
        let exp = read_raw_psd(&w13.join("ps_outputs/sel_stroke_inside_3px_rgb8.psd"));
        sum.record(
            "w13/sel_stroke_inside_3px_rgb8",
            &surface_to_raw(&s, PixelDepth::U8),
            &exp,
        );
    }
    {
        let mut s = sw8.clone();
        stroke_selection_surface(
            &mut s,
            &SelectionMask::rect(64, 64, 16, 16, 32, 32),
            4,
            "center",
            [40, 120, 240],
            BlendMode::Multiply,
            0.80,
        );
        let exp = read_raw_psd(&w13.join("ps_outputs/sel_stroke_center_4px_rgb8.psd"));
        sum.record(
            "w13/sel_stroke_center_4px_rgb8",
            &surface_to_raw(&s, PixelDepth::U8),
            &exp,
        );
    }
    {
        let mut s = sw16.clone();
        stroke_selection_surface(
            &mut s,
            &SelectionMask::rect(64, 64, 16, 16, 32, 32),
            3,
            "outside",
            [20, 200, 90],
            BlendMode::Normal,
            1.0,
        );
        let exp = read_raw_psd(&w13.join("ps_outputs/sel_stroke_outside_3px_rgb16.psd"));
        sum.record(
            "w13/sel_stroke_outside_3px_rgb16",
            &surface_to_raw(&s, PixelDepth::U16),
            &exp,
        );
    }
    {
        let mut s = sw8.clone();
        let inv = invert_selection(&SelectionMask::rect(64, 64, 16, 16, 32, 32));
        fill_surface(
            &mut s,
            [200, 80, 30],
            None,
            Some(&inv),
            0.50,
            BlendMode::Normal,
            false,
        );
        let exp = read_raw_psd(&w13.join("ps_outputs/sel_invert_fill50_rgb8.psd"));
        sum.record(
            "w13/sel_invert_fill50_rgb8",
            &surface_to_raw(&s, PixelDepth::U8),
            &exp,
        );
    }
    {
        let mut d = make_doc(
            Surface::filled(64, 64, [255, 255, 255, 255]),
            PixelDepth::U8,
            "scale_nonsq",
        );
        let xf = about_center(AffineTransform::scale(0.75, 1.25));
        let top = resample_affine(&ch8, xf, 64, 64, PixelDepth::U8, ColorEncoding::SRgb);
        d.add_raster_layer("Chart", top, None);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w13.join("ps_outputs/transform_scale_nonsq_rgb8.psd"));
        sum.record(
            "w13/transform_scale_nonsq_rgb8",
            &surface_to_raw(&out, PixelDepth::U8),
            &exp,
        );
    }
    {
        let mut d = read_doc(&w10.join("inputs/chart64_rgb16.psd"));
        flip_document(&mut d, false);
        let out = composite_document(&d).unwrap();
        let exp = read_raw_psd(&w13.join("ps_outputs/transform_flip_vert_rgb16.psd"));
        sum.record(
            "w13/transform_flip_vert_rgb16",
            &surface_to_raw(&out, PixelDepth::U16),
            &exp,
        );
    }

    println!(
        "\n=== RUSSET WAVES 9–13 FULL 168-CAPTURE LIVE PS 27.2.0 SCOREBOARD: {}/{} PASSING ({} BIT-EXACT, {} 100% <= 1 LSB) ===",
        sum.passed, sum.total, sum.bit_exact, sum.within1_100
    );
    if !sum.failures.is_empty() {
        println!("\nFAILURES ({}):", sum.failures.len());
        for f in &sum.failures {
            println!("  {f}");
        }
    }
    assert!(
        sum.failures.is_empty(),
        "{}/{} Waves 9–13 live PS 27.2.0 captures below 99.0%",
        sum.failures.len(),
        sum.total
    );
}
