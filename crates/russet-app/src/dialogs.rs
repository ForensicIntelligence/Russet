//! Complete Photoshop 2026 / Photato Build 1089 modal dialogs for Russet:
//! - Two-pane New Document (with automatic Clipboard size preset)
//! - Fill, Image Size (5 Photoshop resamplers), Canvas Size (3x3 Anchor Grid — NEVER zooms!)
//! - All 14 calibrated Adjustments (Levels, Curves, Brightness/Contrast, Exposure, Vibrance,
//!   Color Balance, Photo Filter, 6-Channel Black & White + Tint, Hue/Saturation, Channel Mixer,
//!   Selective Color, Gradient Map, Posterize, Threshold)
//! - All 17 calibrated Filters & Distortions (with Repeat Last Filter `⌃⌘F` recording)
//! - Layer Style (`lfx2`: Drop Shadow, Inner Shadow, Outer Glow, Color Overlay, Stroke) +
//!   Blending Options (`Knockout` None/Shallow/Deep + `Blend If` Gray sliders)
//! - Selection Modify (`Feather`, `Expand`, `Contract`, `Border`), New Guide, Convert to Profile
//!   (ICC Bradford D50), Rename Layer
//! - AI Studio (OpenRouter / OpenUncensored / Custom), Local API Server, System Info & GPU
//!   Compatibility, Artistic Photato Man Splash Screen, and Adobe-style About Russet dialog.

use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use russet_ai::{CloudAiClient, CloudImageProvider, CloudProviderConfig, CredentialStore};
use russet_core::{
    BlendIfBand, BlendIfChannel, BlendIfRange, BlendMode, ColorEncoding, ColorMode, Document,
    Guide, LayerKnockout, PixelDepth, SelectionMask, Surface,
};
use russet_gpu::{ComputeBackend, ComputeEngine, CpuPlatformInfo};
use russet_imaging::{
    black_and_white_calibrated, box_blur, brightness_contrast, build_levels_lut8, channel_mixer,
    color_balance, curves, dust_and_scratches, emboss, exposure, feather_mask, gradient_map,
    hue_saturation, levels, median, polar_coordinates, radial_blur_zoom, resize, ripple,
    selective_color, zigzag, BlackWhiteWeights, ColorBalanceParams, ColorBalanceTriplet,
    ColorOverlayStyle, CurveChannel, CurvePoint, CurvesParams, DropShadowStyle, GradientStop,
    HueSatValues, HueSaturationParams, InnerShadowStyle, LayerStyleSpec, LevelsChannel,
    LevelsParams, OuterGlowStyle, PolarMode, ResamplingMethod, RippleSize, SphereMode,
    StrokePosition, StrokeStyle, ZigZagStyle,
};
use russet_io::{build_icc_v2_profile, convert_surface_profile, RenderingIntent, WorkingSpace};

use crate::gui::RussetApp;
use crate::state::{
    read_clipboard_image, ActiveDialog, DesktopDoc, FillChoice, NewDocBackground,
    SelectionModifyKind, StudioTheme,
};
use crate::workspaces::{
    apply_blur_gallery, apply_camera_raw, apply_content_aware_fill, apply_image_blend,
    apply_liquify_warp, resolve_apply_image_source, show_wave_d_dialog,
};

const SPLASH_JPEG: &[u8] = include_bytes!("../assets/russet_splash.jpg");

pub fn ensure_splash_texture(app: &mut RussetApp, ctx: &egui::Context) -> Option<egui::TextureId> {
    if app.splash.texture.is_none() {
        if let Ok(dec) = russet_io::decode_standard(SPLASH_JPEG, russet_io::ImageFormat::Jpeg) {
            let s = dec.surface;
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [s.width() as usize, s.height() as usize],
                s.bytes(),
            );
            app.splash.texture =
                Some(ctx.load_texture("russet_splash_art", img, egui::TextureOptions::LINEAR));
        }
    }
    app.splash.texture.as_ref().map(|t| t.id())
}

pub fn show_splash_if_visible(app: &mut RussetApp, ctx: &egui::Context) {
    if !app.splash.visible {
        return;
    }
    let elapsed = app.splash.shown_at.elapsed().as_secs_f32();
    if elapsed > 2.4 {
        app.splash.visible = false;
        return;
    }
    ctx.request_repaint();

    let tex_id = ensure_splash_texture(app, ctx);
    let backend_label = format!(
        "{} — {}",
        app.engine.kind().label(),
        app.engine.device_name()
    );

    egui::Area::new(egui::Id::new("russet_splash_overlay"))
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let frame = egui::Frame::window(ui.style())
                .fill(egui::Color32::from_rgb(20, 21, 26))
                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(72, 76, 92)))
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::same(0));
            frame.show(ui, |ui| {
                ui.set_width(580.0);
                if let Some(tid) = tex_id {
                    let resp = ui.add(
                        egui::Image::new(egui::load::SizedTexture::new(
                            tid,
                            egui::vec2(580.0, 326.0),
                        ))
                        .sense(egui::Sense::click()),
                    );
                    if resp.clicked() {
                        app.splash.visible = false;
                    }
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("RUSSET — Photato on Rust")
                                .strong()
                                .size(18.0)
                                .color(egui::Color32::WHITE),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "v{}  •  Native Pure-Rust GPU Engine ({})  •  Zero Electron",
                                env!("CARGO_PKG_VERSION"),
                                backend_label
                            ))
                            .size(11.5)
                            .color(egui::Color32::from_rgb(170, 178, 196)),
                        );
                        ui.label(
                            egui::RichText::new(
                                "© 2026 Forensic Intelligence  •  Photoshop 2026 Calibrated Imaging Engine",
                            )
                            .size(10.5)
                            .color(egui::Color32::from_rgb(125, 132, 148)),
                        );
                    });
                });
                ui.add_space(12.0);
            });
        });

    if ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Space)) {
        app.splash.visible = false;
    }
}

/// Helper: morphological 1-pass circular dilation (max) or erosion (min) on a selection coverage mask.
fn morph_selection(mask: &SelectionMask, radius: i32, dilate: bool) -> SelectionMask {
    let w = mask.width as i32;
    let h = mask.height as i32;
    let r = radius.clamp(1, 64);
    let r2 = r * r;
    let mut out = vec![0u8; mask.coverage.len()];
    for y in 0..h {
        for x in 0..w {
            let mut acc = if dilate { 0u8 } else { 255u8 };
            for dy in -r..=r {
                let ny = y + dy;
                if ny < 0 || ny >= h {
                    if !dilate {
                        acc = 0;
                    }
                    continue;
                }
                for dx in -r..=r {
                    if dx * dx + dy * dy > r2 {
                        continue;
                    }
                    let nx = x + dx;
                    if nx < 0 || nx >= w {
                        if !dilate {
                            acc = 0;
                        }
                        continue;
                    }
                    let v = mask.coverage[(ny * w + nx) as usize];
                    if dilate {
                        acc = acc.max(v);
                    } else {
                        acc = acc.min(v);
                    }
                }
            }
            out[(y * w + x) as usize] = acc;
        }
    }
    SelectionMask {
        width: mask.width,
        height: mask.height,
        coverage: out,
    }
}

type PreviewOp = Box<dyn FnOnce(&ComputeEngine, &mut Surface)>;

/// Builds a real-time GPU/CPU preview closure for all 36 previewable Adjustment, Filter, Distortion & Wave D dialogs.
fn build_dialog_preview_op(app: &RussetApp, dialog: &ActiveDialog) -> Option<PreviewOp> {
    match dialog {
        ActiveDialog::Levels {
            input_black,
            input_white,
            gamma,
            output_black,
            output_white,
        } => {
            let ch = LevelsChannel {
                input_black: *input_black,
                input_white: (*input_white).max(input_black.saturating_add(1)),
                gamma: *gamma,
                output_black: *output_black,
                output_white: *output_white,
            };
            Some(Box::new(move |eng, s| {
                if s.depth() == PixelDepth::U8 {
                    let lut = build_levels_lut8(ch);
                    eng.apply_lut_rgb8(s, &lut, &lut, &lut);
                } else {
                    *s = levels(
                        s,
                        LevelsParams {
                            rgb: ch,
                            ..Default::default()
                        },
                    );
                }
            }))
        }
        ActiveDialog::Curves {
            shadow_out,
            mid_out,
            highlight_out,
        } => {
            let (s0, m0, h0) = (*shadow_out, *mid_out, *highlight_out);
            let params = CurvesParams {
                rgb: CurveChannel {
                    points: vec![
                        CurvePoint {
                            input: 0,
                            output: 0,
                        },
                        CurvePoint {
                            input: 64,
                            output: s0,
                        },
                        CurvePoint {
                            input: 128,
                            output: m0,
                        },
                        CurvePoint {
                            input: 192,
                            output: h0,
                        },
                        CurvePoint {
                            input: 255,
                            output: 255,
                        },
                    ],
                },
                ..Default::default()
            };
            Some(Box::new(move |_, s| *s = curves(s, &params)))
        }
        ActiveDialog::BrightnessContrast {
            brightness,
            contrast,
            legacy,
        } => {
            let (b, c, leg) = (*brightness, *contrast, *legacy);
            Some(Box::new(move |_, s| *s = brightness_contrast(s, b, c, leg)))
        }
        ActiveDialog::Exposure {
            exposure: exp,
            offset,
            gamma,
        } => {
            let (e, o, g) = (*exp, *offset, *gamma);
            Some(Box::new(move |_, s| *s = exposure(s, e, o, g)))
        }
        ActiveDialog::Vibrance {
            vibrance,
            saturation,
        } => {
            let (v, sat) = (*vibrance as f64, *saturation as f64);
            Some(Box::new(move |eng, s| eng.vibrance(s, v, sat)))
        }
        ActiveDialog::ColorBalance {
            cyan_red,
            magenta_green,
            yellow_blue,
            preserve_luminosity,
        } => {
            let p = ColorBalanceParams {
                midtones: ColorBalanceTriplet {
                    cyan_red: *cyan_red,
                    magenta_green: *magenta_green,
                    yellow_blue: *yellow_blue,
                },
                preserve_luminosity: *preserve_luminosity,
                ..Default::default()
            };
            Some(Box::new(move |_, s| *s = color_balance(s, p)))
        }
        ActiveDialog::PhotoFilter {
            rgb,
            density,
            preserve_luminosity,
        } => {
            let (c, d, pres) = (*rgb, *density as f64, *preserve_luminosity);
            Some(Box::new(move |eng, s| eng.photo_filter(s, c, d, pres)))
        }
        ActiveDialog::BlackWhite {
            red,
            yellow,
            green,
            cyan,
            blue,
            magenta,
            tint,
            tint_rgb,
        } => {
            let use_tint = *tint;
            let trgb = *tint_rgb;
            let w = BlackWhiteWeights {
                red: *red,
                yellow: *yellow,
                green: *green,
                cyan: *cyan,
                blue: *blue,
                magenta: *magenta,
            };
            Some(Box::new(move |eng, s| {
                if use_tint {
                    *s = black_and_white_calibrated(
                        s,
                        [
                            w.red.round() as i32,
                            w.yellow.round() as i32,
                            w.green.round() as i32,
                            w.cyan.round() as i32,
                            w.blue.round() as i32,
                            w.magenta.round() as i32,
                        ],
                        Some(trgb),
                    );
                } else {
                    eng.black_white(s, w);
                }
            }))
        }
        ActiveDialog::HueSaturation {
            hue,
            saturation,
            lightness,
            colorize,
        } => {
            let hs = HueSaturationParams {
                master: HueSatValues {
                    hue: *hue,
                    saturation: *saturation,
                    lightness: *lightness,
                },
                colorize: *colorize,
                ..Default::default()
            };
            Some(Box::new(move |_, s| *s = hue_saturation(s, &hs)))
        }
        ActiveDialog::ChannelMixer {
            rr,
            rg,
            rb,
            gr,
            gg,
            gb,
            br,
            bg,
            bb,
            monochrome,
        } => {
            let mat = [
                [*rr as f64, *rg as f64, *rb as f64, 0.0],
                [*gr as f64, *gg as f64, *gb as f64, 0.0],
                [*br as f64, *bg as f64, *bb as f64, 0.0],
            ];
            let mono = *monochrome;
            Some(Box::new(move |_, s| *s = channel_mixer(s, mat, mono)))
        }
        ActiveDialog::SelectiveColor {
            range,
            cyan,
            magenta,
            yellow,
            black,
            relative,
        } => {
            let mut adj = [[0i32; 4]; 9];
            adj[(*range).min(8)] = [*cyan, *magenta, *yellow, *black];
            let rel = *relative;
            Some(Box::new(move |_, s| *s = selective_color(s, adj, rel)))
        }
        ActiveDialog::GradientMap {
            shadow_rgb,
            highlight_rgb,
            reverse,
        } => {
            let stops = [
                GradientStop {
                    location: 0.0,
                    rgb: *shadow_rgb,
                },
                GradientStop {
                    location: 1.0,
                    rgb: *highlight_rgb,
                },
            ];
            let rev = *reverse;
            Some(Box::new(move |_, s| *s = gradient_map(s, &stops, rev)))
        }
        ActiveDialog::Posterize { levels: lv } => {
            let n = (*lv).max(2) as f32;
            let mut lut = [0u8; 256];
            for (i, out) in lut.iter_mut().enumerate() {
                let step = ((i as f32 / 255.0) * (n - 1.0)).round() / (n - 1.0);
                *out = (step * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            Some(Box::new(move |eng, s| {
                eng.apply_lut_rgb8(s, &lut, &lut, &lut)
            }))
        }
        ActiveDialog::Threshold { level } => {
            let t = *level;
            Some(Box::new(move |_, s| {
                if s.depth() == PixelDepth::U8 {
                    for px in s.bytes_mut().chunks_exact_mut(4) {
                        let lum = ((px[0] as u32 * 77 + px[1] as u32 * 150 + px[2] as u32 * 29)
                            >> 8) as u8;
                        let v = if lum >= t { 255 } else { 0 };
                        px[0] = v;
                        px[1] = v;
                        px[2] = v;
                    }
                }
            }))
        }
        ActiveDialog::GaussianBlur { radius } => {
            let r = *radius as f64;
            Some(Box::new(move |eng, s| eng.gaussian_blur(s, r)))
        }
        ActiveDialog::BoxBlur { radius } => {
            let r = *radius;
            Some(Box::new(move |_, s| *s = box_blur(s, r)))
        }
        ActiveDialog::UnsharpMask {
            amount,
            radius,
            threshold,
        } => {
            let (a, r, t) = (*amount as f64, *radius as f64, *threshold);
            Some(Box::new(move |eng, s| eng.unsharp_mask(s, a, r, t)))
        }
        ActiveDialog::HighPass { radius } => {
            let r = *radius as f64;
            Some(Box::new(move |eng, s| eng.high_pass(s, r)))
        }
        ActiveDialog::MotionBlur { angle, distance } => {
            let (a, d) = (*angle as f64, *distance as f64);
            Some(Box::new(move |eng, s| eng.motion_blur(s, a, d)))
        }
        ActiveDialog::RadialBlur { amount } => {
            let a = *amount as f64;
            Some(Box::new(move |_, s| *s = radial_blur_zoom(s, a, 0.5, 0.5)))
        }
        ActiveDialog::SurfaceBlur { radius, threshold } => {
            let (r, t) = (*radius, *threshold);
            Some(Box::new(move |eng, s| eng.surface_blur(s, r, t)))
        }
        ActiveDialog::Median { radius } => {
            let r = *radius;
            Some(Box::new(move |_, s| *s = median(s, r)))
        }
        ActiveDialog::DustAndScratches { radius, threshold } => {
            let (r, t) = (*radius, *threshold);
            Some(Box::new(move |_, s| *s = dust_and_scratches(s, r, t)))
        }
        ActiveDialog::Mosaic { cell_size } => {
            let c = *cell_size;
            Some(Box::new(move |eng, s| eng.mosaic(s, c)))
        }
        ActiveDialog::Emboss {
            angle,
            height,
            amount,
        } => {
            let (a, h, am) = (*angle as f64, *height, *amount);
            Some(Box::new(move |_, s| *s = emboss(s, a, h, am)))
        }
        ActiveDialog::Twirl { angle } => {
            let a = *angle as f64;
            Some(Box::new(move |eng, s| eng.twirl(s, a)))
        }
        ActiveDialog::Spherize { amount, mode } => {
            let (a, m) = (*amount as f64, *mode);
            Some(Box::new(move |eng, s| eng.spherize(s, a, m)))
        }
        ActiveDialog::Pinch { amount } => {
            let a = *amount as f64;
            Some(Box::new(move |eng, s| eng.pinch(s, a)))
        }
        ActiveDialog::PolarCoordinates { mode } => {
            let m = *mode;
            Some(Box::new(move |_, s| *s = polar_coordinates(s, m)))
        }
        ActiveDialog::ZigZag {
            amount,
            ridges,
            style,
        } => {
            let (a, r, st) = (*amount as f64, *ridges as f64, *style);
            Some(Box::new(move |_, s| *s = zigzag(s, a, r, st)))
        }
        ActiveDialog::Ripple { amount, size } => {
            let (a, sz) = (*amount as f64, *size);
            Some(Box::new(move |_, s| *s = ripple(s, a, sz)))
        }
        ActiveDialog::CameraRaw {
            temperature,
            tint,
            exposure,
            contrast,
            highlights,
            shadows,
            whites,
            blacks,
            clarity,
            vibrance,
            saturation,
            vignette,
            grain,
        } => {
            let (t, ti, ex, co, hi, sh, wh, bl, cl, vi, sa, vg, gr) = (
                *temperature,
                *tint,
                *exposure,
                *contrast,
                *highlights,
                *shadows,
                *whites,
                *blacks,
                *clarity,
                *vibrance,
                *saturation,
                *vignette,
                *grain,
            );
            Some(Box::new(move |eng, s| {
                apply_camera_raw(eng, s, t, ti, ex, co, hi, sh, wh, bl, cl, vi, sa, vg, gr)
            }))
        }
        ActiveDialog::BlurGallery {
            is_iris,
            blur_radius,
            center_x,
            center_y,
            focus_size,
            feather,
        } => {
            let (ir, br, cx, cy, fs, fe) = (
                *is_iris,
                *blur_radius,
                *center_x,
                *center_y,
                *focus_size,
                *feather,
            );
            Some(Box::new(move |eng, s| {
                apply_blur_gallery(eng, s, ir, br, cx, cy, fs, fe)
            }))
        }
        ActiveDialog::LiquifyWarp {
            preset,
            strength,
            center_x,
            center_y,
            radius,
        } => {
            let (pr, st, cx, cy, rd) = (*preset, *strength, *center_x, *center_y, *radius);
            Some(Box::new(move |_, s| {
                apply_liquify_warp(s, pr, st, cx, cy, rd)
            }))
        }
        ActiveDialog::ContentAwareFill {
            iterations,
            feather_px,
        } => {
            let mask = app
                .tabs
                .get(app.active_tab)
                .and_then(|t| t.doc.selection.as_deref().cloned())?;
            let (it, fth) = (*iterations, *feather_px);
            Some(Box::new(move |_, s| {
                apply_content_aware_fill(s, &mask, it, fth)
            }))
        }
        ActiveDialog::ApplyImage {
            source_layer_idx,
            channel,
            blend_mode,
            opacity_pct,
            invert,
        } => {
            let src = resolve_apply_image_source(app, *source_layer_idx)?;
            let (ch, bm, op, inv) = (*channel, *blend_mode, *opacity_pct, *invert);
            Some(Box::new(move |_, dst| {
                apply_image_blend(dst, &src, ch, bm, op, inv)
            }))
        }
        _ => None,
    }
}

pub fn show_active_dialog(app: &mut RussetApp, ctx: &egui::Context) {
    let Some(mut dialog) = app.dialog.take() else {
        return;
    };
    let mut keep_open = true;
    let before_sig = format!("{dialog:?}");
    let prev_preview_enabled = app.dialog_preview_enabled;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        keep_open = false;
    }

    if !show_wave_d_dialog(app, ctx, &mut dialog, &mut keep_open)
        && !crate::dialogs_ext::show_wave_r1a_dialog(app, ctx, &mut dialog, &mut keep_open)
    {
        match &mut dialog {
            ActiveDialog::NewDocument {
                name,
                width,
                height,
                dpi,
                depth,
                background,
                custom_bg,
                clipboard_dims,
                paste_clipboard_on_create,
            } => {
                egui::Window::new("New Document")
                    .collapsible(false)
                    .resizable(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .default_width(640.0)
                    .show(ctx, |ui| {
                        ui.columns(2, |cols| {
                            cols[0].heading("Presets");
                            cols[0].separator();
                            if let Some((cw, ch)) = *clipboard_dims {
                                let btn = egui::Button::new(
                                    egui::RichText::new(format!("📋 Clipboard  ({cw} × {ch} px)"))
                                        .strong(),
                                )
                                .fill(StudioTheme::ACCENT);
                                if cols[0].add_sized([280.0, 34.0], btn).clicked() {
                                    *width = cw;
                                    *height = ch;
                                    *dpi = 72.0;
                                    *paste_clipboard_on_create = true;
                                }
                                cols[0].add_space(4.0);
                            } else {
                                cols[0].label(
                                    egui::RichText::new("📋 Clipboard: no image detected")
                                        .weak()
                                        .size(11.5),
                                );
                            }
                            let presets: &[(&str, u32, u32, f32)] = &[
                                ("Default Russet Canvas (1280 × 800)", 1280, 800, 72.0),
                                ("HD 1080p (1920 × 1080)", 1920, 1080, 72.0),
                                ("4K UHD (3840 × 2160)", 3840, 2160, 72.0),
                                ("Benchmark Photo (2400 × 1600)", 2400, 1600, 300.0),
                                ("Photo 6×4 in @ 300 ppi (1800 × 1200)", 1800, 1200, 300.0),
                                ("Social Square (1080 × 1080)", 1080, 1080, 72.0),
                                ("US Letter @ 300 ppi (2550 × 3300)", 2550, 3300, 300.0),
                            ];
                            for &(label, pw, ph, pdpi) in presets {
                                if cols[0]
                                    .add_sized([280.0, 26.0], egui::Button::new(label))
                                    .clicked()
                                {
                                    *width = pw;
                                    *height = ph;
                                    *dpi = pdpi;
                                    *paste_clipboard_on_create = false;
                                }
                            }

                            cols[1].heading("Preset Details");
                            cols[1].separator();
                            cols[1].horizontal(|ui| {
                                ui.label("Name:");
                                ui.text_edit_singleline(name);
                            });
                            cols[1].horizontal(|ui| {
                                ui.label("Width (px):");
                                ui.add(egui::DragValue::new(width).range(1..=30_000));
                                ui.label("Height (px):");
                                ui.add(egui::DragValue::new(height).range(1..=30_000));
                            });
                            cols[1].horizontal(|ui| {
                                ui.label("Resolution (DPI):");
                                ui.add(egui::DragValue::new(dpi).range(1.0..=1200.0).speed(1.0));
                            });
                            cols[1].horizontal(|ui| {
                                ui.label("Bit Depth:");
                                egui::ComboBox::from_id_salt("new_doc_depth")
                                    .selected_text(match depth {
                                        PixelDepth::U8 => "8 bit",
                                        PixelDepth::U16 => "16 bit",
                                        PixelDepth::F32 => "32 bit (HDR)",
                                    })
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(depth, PixelDepth::U8, "8 bit");
                                        ui.selectable_value(depth, PixelDepth::U16, "16 bit");
                                        ui.selectable_value(depth, PixelDepth::F32, "32 bit (HDR)");
                                    });
                            });
                            cols[1].horizontal(|ui| {
                                ui.label("Background:");
                                egui::ComboBox::from_id_salt("new_doc_bg")
                                    .selected_text(format!("{background:?}"))
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            background,
                                            NewDocBackground::White,
                                            "White",
                                        );
                                        ui.selectable_value(
                                            background,
                                            NewDocBackground::Black,
                                            "Black",
                                        );
                                        ui.selectable_value(
                                            background,
                                            NewDocBackground::Transparent,
                                            "Transparent",
                                        );
                                        ui.selectable_value(
                                            background,
                                            NewDocBackground::Custom,
                                            "Custom",
                                        );
                                    });
                                if *background == NewDocBackground::Custom {
                                    ui.color_edit_button_srgb(custom_bg);
                                }
                            });
                            if clipboard_dims.is_some() {
                                cols[1].checkbox(
                                    paste_clipboard_on_create,
                                    "Paste clipboard image into new document",
                                );
                            }
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Create").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let enc = if *depth == PixelDepth::F32 {
                                    ColorEncoding::LinearRgb
                                } else {
                                    ColorEncoding::SRgb
                                };
                                let mut doc = Document::new_with_format(
                                    name.clone(),
                                    (*width).max(1),
                                    (*height).max(1),
                                    ColorMode::Rgb,
                                    *depth,
                                    enc,
                                );
                                doc.dpi = *dpi;
                                let bg_rgba = match background {
                                    NewDocBackground::White => [255, 255, 255, 255],
                                    NewDocBackground::Black => [0, 0, 0, 255],
                                    NewDocBackground::Transparent => [0, 0, 0, 0],
                                    NewDocBackground::Custom => {
                                        [custom_bg[0], custom_bg[1], custom_bg[2], 255]
                                    }
                                };
                                let bg_s = Surface::filled(doc.width, doc.height, bg_rgba);
                                let bg_s = if *depth == PixelDepth::U8 {
                                    bg_s
                                } else {
                                    bg_s.converted(*depth, enc)
                                };
                                if *background == NewDocBackground::Transparent {
                                    doc.add_raster_layer("Layer 1", bg_s, None);
                                } else {
                                    doc.add_background_layer(bg_s);
                                }
                                if *paste_clipboard_on_create {
                                    if let Some(cb_surf) = read_clipboard_image() {
                                        let layer_surf = if *depth == PixelDepth::U8 {
                                            cb_surf
                                        } else {
                                            cb_surf.converted(*depth, enc)
                                        };
                                        doc.add_raster_layer("Clipboard", layer_surf, None);
                                    }
                                }
                                app.open_new_tab(DesktopDoc::new(doc, None));
                                app.status_message =
                                    format!("Created {} ({}×{})", name, width, height);
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Fill {
                contents,
                opacity_pct,
            } => {
                egui::Window::new("Fill")
                    .collapsible(false)
                    .resizable(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Contents:");
                            egui::ComboBox::from_id_salt("fill_choice")
                                .selected_text(format!("{contents:?}"))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        contents,
                                        FillChoice::Foreground,
                                        "Foreground Color",
                                    );
                                    ui.selectable_value(
                                        contents,
                                        FillChoice::Background,
                                        "Background Color",
                                    );
                                    ui.selectable_value(contents, FillChoice::Black, "Black");
                                    ui.selectable_value(contents, FillChoice::Gray50, "50% Gray");
                                    ui.selectable_value(contents, FillChoice::White, "White");
                                });
                        });
                        ui.add(egui::Slider::new(opacity_pct, 1.0..=100.0).text("Opacity %"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let rgb = match contents {
                                    FillChoice::Foreground => app.fg_color,
                                    FillChoice::Background => app.bg_color,
                                    FillChoice::Black => [0, 0, 0],
                                    FillChoice::Gray50 => [128, 128, 128],
                                    FillChoice::White => [255, 255, 255],
                                };
                                let alpha = (*opacity_pct / 100.0).clamp(0.0, 1.0);
                                app.apply_active_layer_op("Fill", move |_, s| {
                                    if s.depth() == PixelDepth::U8 {
                                        let inv = 1.0 - alpha;
                                        for px in s.bytes_mut().chunks_exact_mut(4) {
                                            px[0] = (rgb[0] as f32 * alpha + px[0] as f32 * inv)
                                                .round()
                                                as u8;
                                            px[1] = (rgb[1] as f32 * alpha + px[1] as f32 * inv)
                                                .round()
                                                as u8;
                                            px[2] = (rgb[2] as f32 * alpha + px[2] as f32 * inv)
                                                .round()
                                                as u8;
                                            px[3] = (255.0 * alpha + px[3] as f32 * inv)
                                                .min(255.0)
                                                .round()
                                                as u8;
                                        }
                                    }
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::ImageSize {
                width,
                height,
                constrain,
                aspect,
                method,
            } => {
                egui::Window::new("Image Size")
                    .collapsible(false)
                    .resizable(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Units:");
                            const UNITS: [&str; 4] = ["Pixels", "Inches", "Centimeters", "Percent"];
                            egui::ComboBox::from_id_salt("img_size_units")
                                .selected_text(UNITS[app.dlg_ext.size_unit % 4])
                                .show_ui(ui, |ui| {
                                    for (i, u) in UNITS.iter().enumerate() {
                                        ui.selectable_value(&mut app.dlg_ext.size_unit, i, *u);
                                    }
                                });
                            if let Some(tab) = app.tabs.get(app.active_tab) {
                                ui.label(format!(
                                    "({:.2} × {:.2} in @ {:.0} ppi)",
                                    *width as f32 / tab.doc.dpi.max(1.0),
                                    *height as f32 / tab.doc.dpi.max(1.0),
                                    tab.doc.dpi
                                ));
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Width (px):");
                            if ui
                                .add(egui::DragValue::new(width).range(1..=30_000))
                                .changed()
                                && *constrain
                            {
                                *height = ((*width as f64 / *aspect).round() as u32).max(1);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Height (px):");
                            if ui
                                .add(egui::DragValue::new(height).range(1..=30_000))
                                .changed()
                                && *constrain
                            {
                                *width = ((*height as f64 * *aspect).round() as u32).max(1);
                            }
                        });
                        ui.checkbox(constrain, "Constrain Proportions");
                        ui.horizontal(|ui| {
                            ui.label("Resample:");
                            egui::ComboBox::from_id_salt("resample_method")
                                .selected_text(format!("{method:?}"))
                                .show_ui(ui, |ui| {
                                    for m in [
                                        ResamplingMethod::Bicubic,
                                        ResamplingMethod::BicubicSharper,
                                        ResamplingMethod::BicubicSmoother,
                                        ResamplingMethod::Bilinear,
                                        ResamplingMethod::Nearest,
                                    ] {
                                        ui.selectable_value(method, m, format!("{m:?}"));
                                    }
                                });
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (nw, nh, m) = (*width, *height, *method);
                                let t0 = Instant::now();
                                if let Some(tab) = app.active_tab_mut() {
                                    for layer in &mut tab.doc.layers {
                                        if let russet_core::LayerContent::Raster(s) =
                                            &mut layer.content
                                        {
                                            if let Ok(r) = resize(s, nw, nh, m) {
                                                *s = Arc::new(r);
                                            }
                                        }
                                    }
                                    tab.doc.width = nw;
                                    tab.doc.height = nh;
                                    tab.doc.selection = None;
                                    tab.commit_state(format!("Image Size ({nw}×{nh})"));
                                }
                                app.status_message = format!(
                                    "Image Size ({nw}×{nh}, {m:?}): {:.1} ms",
                                    t0.elapsed().as_secs_f64() * 1000.0
                                );
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::CanvasSize {
                width,
                height,
                anchor_x,
                anchor_y,
            } => {
                egui::Window::new("Canvas Size")
                    .collapsible(false)
                    .resizable(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Width (px):");
                            ui.add(egui::DragValue::new(width).range(1..=30_000));
                            ui.label("Height (px):");
                            ui.add(egui::DragValue::new(height).range(1..=30_000));
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(
                                &mut app.dlg_ext.canvas_relative,
                                "Relative (add to current)",
                            );
                            if let Some(tab) = app.tabs.get(app.active_tab) {
                                ui.label(format!(
                                    "Current: {}×{} px",
                                    tab.doc.width, tab.doc.height
                                ));
                            }
                        });
                        ui.label("Anchor:");
                        egui::Grid::new("canvas_anchor_grid").show(ui, |ui| {
                            for row in 0..3usize {
                                for col in 0..3usize {
                                    let selected = *anchor_x == col && *anchor_y == row;
                                    let sym = if selected { "●" } else { "·" };
                                    if ui
                                        .add_sized(
                                            [28.0, 28.0],
                                            egui::SelectableLabel::new(selected, sym),
                                        )
                                        .clicked()
                                    {
                                        *anchor_x = col;
                                        *anchor_y = row;
                                    }
                                }
                                ui.end_row();
                            }
                        });
                        ui.label(
                            egui::RichText::new(
                                "Note: Viewport zoom remains unchanged (Photoshop parity).",
                            )
                            .weak()
                            .size(11.0),
                        );
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (mut nw, mut nh, ax, ay) =
                                    (*width, *height, *anchor_x, *anchor_y);
                                if app.dlg_ext.canvas_relative {
                                    if let Some(tab) = app.tabs.get(app.active_tab) {
                                        nw = tab.doc.width.saturating_add(nw).max(1);
                                        nh = tab.doc.height.saturating_add(nh).max(1);
                                    }
                                }
                                if let Some(tab) = app.active_tab_mut() {
                                    let ow = tab.doc.width as i32;
                                    let oh = tab.doc.height as i32;
                                    let dx = match ax {
                                        0 => 0,
                                        1 => (nw as i32 - ow) / 2,
                                        _ => nw as i32 - ow,
                                    };
                                    let dy = match ay {
                                        0 => 0,
                                        1 => (nh as i32 - oh) / 2,
                                        _ => nh as i32 - oh,
                                    };
                                    // Preserve exact tab.zoom — NEVER unilaterally zoom!
                                    for layer in &mut tab.doc.layers {
                                        if let russet_core::LayerContent::Raster(s) =
                                            &mut layer.content
                                        {
                                            let mut next = Surface::new_with_depth(
                                                nw,
                                                nh,
                                                s.depth(),
                                                s.color_encoding(),
                                            );
                                            for y in 0..s.height() {
                                                let ty = y as i32 + dy;
                                                if ty < 0 || ty >= nh as i32 {
                                                    continue;
                                                }
                                                for x in 0..s.width() {
                                                    let tx = x as i32 + dx;
                                                    if tx < 0 || tx >= nw as i32 {
                                                        continue;
                                                    }
                                                    next.set_pixel_f32(
                                                        tx as u32,
                                                        ty as u32,
                                                        s.get_pixel_f32(x, y),
                                                    );
                                                }
                                            }
                                            *s = Arc::new(next);
                                        }
                                    }
                                    tab.doc.width = nw;
                                    tab.doc.height = nh;
                                    tab.doc.selection = None;
                                    tab.commit_state(format!("Canvas Size ({nw}×{nh})"));
                                }
                                app.status_message =
                                    format!("Canvas Size set to {nw}×{nh} (zoom preserved)");
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Levels {
                input_black,
                input_white,
                gamma,
                output_black,
                output_white,
            } => {
                egui::Window::new("Levels")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        const CHANS: [&str; 4] = ["RGB", "Red", "Green", "Blue"];
                        ui.horizontal(|ui| {
                            ui.label("Channel:");
                            egui::ComboBox::from_id_salt("levels_ch_sel")
                                .selected_text(CHANS[app.dlg_ext.levels_channel % 4])
                                .show_ui(ui, |ui| {
                                    for (i, c) in CHANS.iter().enumerate() {
                                        ui.selectable_value(&mut app.dlg_ext.levels_channel, i, *c);
                                    }
                                });
                            if ui.small_button("Auto").clicked() {
                                app.apply_active_layer_op("Auto Levels", |_, s| {
                                    *s = russet_imaging::auto_tone_calibrated(s, 0.001);
                                });
                                keep_open = false;
                            }
                        });
                        // Live mini-histogram plot from active document
                        if let Some(tab) = app.tabs.get(app.active_tab) {
                            let (hr, hg, hb) = &tab.histogram;
                            let (rect, _) = ui
                                .allocate_exact_size(egui::vec2(260.0, 68.0), egui::Sense::hover());
                            let p = ui.painter_at(rect);
                            p.rect_filled(rect, 3.0, egui::Color32::from_rgb(28, 28, 32));
                            let vals: [u32; 256] =
                                std::array::from_fn(|i| match app.dlg_ext.levels_channel % 4 {
                                    1 => hr[i],
                                    2 => hg[i],
                                    3 => hb[i],
                                    _ => (hr[i] + hg[i] + hb[i]) / 3,
                                });
                            let peak = vals.iter().copied().max().unwrap_or(1).max(1) as f32;
                            let bar_col = match app.dlg_ext.levels_channel % 4 {
                                1 => egui::Color32::from_rgb(235, 95, 95),
                                2 => egui::Color32::from_rgb(95, 225, 115),
                                3 => egui::Color32::from_rgb(95, 155, 245),
                                _ => egui::Color32::from_rgb(205, 208, 218),
                            };
                            for (i, &v) in vals.iter().enumerate() {
                                let x = rect.left() + (i as f32 / 255.0) * rect.width();
                                let h = (v as f32 / peak) * (rect.height() - 4.0);
                                p.line_segment(
                                    [
                                        egui::pos2(x, rect.bottom()),
                                        egui::pos2(x, rect.bottom() - h),
                                    ],
                                    egui::Stroke::new(1.1_f32, bar_col),
                                );
                            }
                        }
                        ui.add(egui::Slider::new(input_black, 0..=253).text("Input Shadows"));
                        ui.add(egui::Slider::new(gamma, 0.1..=9.99).text("Midtones (Gamma)"));
                        ui.add(egui::Slider::new(input_white, 2..=255).text("Input Highlights"));
                        ui.separator();
                        ui.add(egui::Slider::new(output_black, 0..=255).text("Output Shadows"));
                        ui.add(egui::Slider::new(output_white, 0..=255).text("Output Highlights"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let ch = LevelsChannel {
                                    input_black: *input_black,
                                    input_white: (*input_white).max(input_black.saturating_add(1)),
                                    gamma: *gamma,
                                    output_black: *output_black,
                                    output_white: *output_white,
                                };
                                let ch_idx = app.dlg_ext.levels_channel % 4;
                                app.apply_active_layer_op("Levels", move |eng, s| {
                                    if s.depth() == PixelDepth::U8 && ch_idx == 0 {
                                        let lut = build_levels_lut8(ch);
                                        eng.apply_lut_rgb8(s, &lut, &lut, &lut);
                                    } else {
                                        let mut lp = LevelsParams::default();
                                        match ch_idx {
                                            1 => lp.red = ch,
                                            2 => lp.green = ch,
                                            3 => lp.blue = ch,
                                            _ => lp.rgb = ch,
                                        }
                                        *s = levels(s, lp);
                                    }
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Curves {
                shadow_out,
                mid_out,
                highlight_out,
            } => {
                egui::Window::new("Curves")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            if ui.small_button("Linear").clicked() {
                                *shadow_out = 64;
                                *mid_out = 128;
                                *highlight_out = 192;
                            }
                            if ui.small_button("S-Curve").clicked() {
                                *shadow_out = 48;
                                *mid_out = 128;
                                *highlight_out = 210;
                            }
                            if ui.small_button("Strong Contrast").clicked() {
                                *shadow_out = 36;
                                *mid_out = 128;
                                *highlight_out = 222;
                            }
                            if ui.small_button("Lighter").clicked() {
                                *shadow_out = 84;
                                *mid_out = 152;
                                *highlight_out = 212;
                            }
                            if ui.small_button("Darker").clicked() {
                                *shadow_out = 44;
                                *mid_out = 104;
                                *highlight_out = 172;
                            }
                        });
                        const CHANS: [&str; 4] = ["RGB", "Red", "Green", "Blue"];
                        ui.horizontal(|ui| {
                            ui.label("Channel:");
                            egui::ComboBox::from_id_salt("curves_ch_sel")
                                .selected_text(CHANS[app.dlg_ext.curves_channel % 4])
                                .show_ui(ui, |ui| {
                                    for (i, c) in CHANS.iter().enumerate() {
                                        ui.selectable_value(&mut app.dlg_ext.curves_channel, i, *c);
                                    }
                                });
                        });
                        // Interactive draggable 2D spline curve canvas (click/drag to move Shadows/Midtones/Highlights)
                        let (rect, cresp) = ui.allocate_exact_size(
                            egui::vec2(240.0, 160.0),
                            egui::Sense::click_and_drag(),
                        );
                        if cresp.dragged() || cresp.clicked() {
                            if let Some(pos) = cresp.interact_pointer_pos() {
                                let u =
                                    ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
                                let v = ((rect.bottom() - pos.y) / rect.height().max(1.0))
                                    .clamp(0.0, 1.0);
                                let out_v = (v * 255.0).round() as u8;
                                if u < 0.375 {
                                    *shadow_out = out_v;
                                } else if u < 0.625 {
                                    *mid_out = out_v;
                                } else {
                                    *highlight_out = out_v;
                                }
                            }
                        }
                        let painter = ui.painter_at(rect);
                        painter.rect_filled(rect, 3.0, egui::Color32::from_rgb(32, 32, 36));
                        for k in 1..4 {
                            let f = k as f32 / 4.0;
                            let gx = rect.left() + f * rect.width();
                            let gy = rect.top() + f * rect.height();
                            let gstroke =
                                egui::Stroke::new(0.6_f32, egui::Color32::from_rgb(56, 56, 62));
                            painter.line_segment(
                                [egui::pos2(gx, rect.top()), egui::pos2(gx, rect.bottom())],
                                gstroke,
                            );
                            painter.line_segment(
                                [egui::pos2(rect.left(), gy), egui::pos2(rect.right(), gy)],
                                gstroke,
                            );
                        }
                        let pts = [
                            (0.0f32, 0.0f32),
                            (64.0, *shadow_out as f32),
                            (128.0, *mid_out as f32),
                            (192.0, *highlight_out as f32),
                            (255.0, 255.0),
                        ];
                        let screen_pts: Vec<egui::Pos2> = pts
                            .iter()
                            .map(|(x, y)| {
                                egui::pos2(
                                    rect.left() + (x / 255.0) * rect.width(),
                                    rect.bottom() - (y / 255.0) * rect.height(),
                                )
                            })
                            .collect();
                        painter.line_segment(
                            [rect.left_bottom(), rect.right_top()],
                            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(75, 75, 82)),
                        );
                        let curve_col = match app.dlg_ext.curves_channel % 4 {
                            1 => egui::Color32::from_rgb(240, 85, 85),
                            2 => egui::Color32::from_rgb(85, 225, 110),
                            3 => egui::Color32::from_rgb(85, 155, 245),
                            _ => StudioTheme::ACCENT,
                        };
                        painter.add(egui::Shape::line(
                            screen_pts.clone(),
                            egui::Stroke::new(2.0_f32, curve_col),
                        ));
                        for p in &screen_pts[1..4] {
                            painter.circle_filled(*p, 4.5, egui::Color32::WHITE);
                        }

                        ui.add(egui::Slider::new(shadow_out, 0..=255).text("Shadows (64 → Out)"));
                        ui.add(egui::Slider::new(mid_out, 0..=255).text("Midtones (128 → Out)"));
                        ui.add(
                            egui::Slider::new(highlight_out, 0..=255)
                                .text("Highlights (192 → Out)"),
                        );
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (s0, m0, h0) = (*shadow_out, *mid_out, *highlight_out);
                                let ch_curve = CurveChannel {
                                    points: vec![
                                        CurvePoint {
                                            input: 0,
                                            output: 0,
                                        },
                                        CurvePoint {
                                            input: 64,
                                            output: s0,
                                        },
                                        CurvePoint {
                                            input: 128,
                                            output: m0,
                                        },
                                        CurvePoint {
                                            input: 192,
                                            output: h0,
                                        },
                                        CurvePoint {
                                            input: 255,
                                            output: 255,
                                        },
                                    ],
                                };
                                let mut params = CurvesParams::default();
                                match app.dlg_ext.curves_channel % 4 {
                                    1 => params.red = ch_curve,
                                    2 => params.green = ch_curve,
                                    3 => params.blue = ch_curve,
                                    _ => params.rgb = ch_curve,
                                }
                                app.apply_active_layer_op("Curves", move |_, s| {
                                    *s = curves(s, &params);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::BrightnessContrast {
                brightness,
                contrast,
                legacy,
            } => {
                egui::Window::new("Brightness / Contrast")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(brightness, -150..=150).text("Brightness"));
                        ui.add(egui::Slider::new(contrast, -50..=100).text("Contrast"));
                        ui.checkbox(legacy, "Use Legacy");
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (b, c, leg) = (*brightness, *contrast, *legacy);
                                app.apply_active_layer_op("Brightness/Contrast", move |_eng, s| {
                                    *s = brightness_contrast(s, b, c, leg);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Exposure {
                exposure: exp,
                offset,
                gamma,
            } => {
                egui::Window::new("Exposure")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(exp, -10.0..=10.0).text("Exposure (EV)"));
                        ui.add(egui::Slider::new(offset, -0.5..=0.5).text("Offset"));
                        ui.add(egui::Slider::new(gamma, 0.01..=9.99).text("Gamma Correction"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (e, o, g) = (*exp, *offset, *gamma);
                                app.apply_active_layer_op("Exposure", move |_, s| {
                                    *s = exposure(s, e, o, g);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Vibrance {
                vibrance,
                saturation,
            } => {
                egui::Window::new("Vibrance")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(vibrance, -100.0..=100.0).text("Vibrance"));
                        ui.add(egui::Slider::new(saturation, -100.0..=100.0).text("Saturation"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (v, sat) = (*vibrance as f64, *saturation as f64);
                                app.apply_active_layer_op("Vibrance", move |eng, s| {
                                    eng.vibrance(s, v, sat);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::ColorBalance {
                cyan_red,
                magenta_green,
                yellow_blue,
                preserve_luminosity,
            } => {
                egui::Window::new("Color Balance")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Tone Balance:");
                            ui.radio_value(&mut app.dlg_ext.colorbal_tone, 0, "Shadows");
                            ui.radio_value(&mut app.dlg_ext.colorbal_tone, 1, "Midtones");
                            ui.radio_value(&mut app.dlg_ext.colorbal_tone, 2, "Highlights");
                        });
                        ui.add(egui::Slider::new(cyan_red, -100..=100).text("Cyan ↔ Red"));
                        ui.add(
                            egui::Slider::new(magenta_green, -100..=100).text("Magenta ↔ Green"),
                        );
                        ui.add(egui::Slider::new(yellow_blue, -100..=100).text("Yellow ↔ Blue"));
                        ui.checkbox(preserve_luminosity, "Preserve Luminosity");
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let trip = ColorBalanceTriplet {
                                    cyan_red: *cyan_red,
                                    magenta_green: *magenta_green,
                                    yellow_blue: *yellow_blue,
                                };
                                let mut p = ColorBalanceParams {
                                    preserve_luminosity: *preserve_luminosity,
                                    ..Default::default()
                                };
                                match app.dlg_ext.colorbal_tone % 3 {
                                    0 => p.shadows = trip,
                                    2 => p.highlights = trip,
                                    _ => p.midtones = trip,
                                }
                                app.apply_active_layer_op("Color Balance", move |_, s| {
                                    *s = color_balance(s, p);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::PhotoFilter {
                rgb,
                density,
                preserve_luminosity,
            } => {
                const PHOTO_FILTERS: [(&str, [u8; 3]); 20] = [
                    ("Warming Filter (85)", [236, 138, 0]),
                    ("Warming Filter (LBA)", [250, 150, 0]),
                    ("Warming Filter (81)", [235, 177, 19]),
                    ("Cooling Filter (80)", [0, 109, 255]),
                    ("Cooling Filter (LBB)", [0, 93, 255]),
                    ("Cooling Filter (82)", [0, 181, 255]),
                    ("Red", [234, 26, 26]),
                    ("Orange", [243, 132, 23]),
                    ("Yellow", [249, 227, 28]),
                    ("Green", [25, 201, 25]),
                    ("Cyan", [29, 203, 234]),
                    ("Blue", [29, 53, 234]),
                    ("Violet", [155, 29, 234]),
                    ("Magenta", [227, 24, 227]),
                    ("Sepia", [172, 122, 51]),
                    ("Deep Red", [255, 0, 0]),
                    ("Deep Blue", [0, 34, 205]),
                    ("Deep Emerald", [0, 141, 0]),
                    ("Deep Yellow", [255, 213, 0]),
                    ("Underwater", [0, 194, 177]),
                ];
                egui::Window::new("Photo Filter")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Filter Preset:");
                            let pi = app.dlg_ext.photo_filter_preset % PHOTO_FILTERS.len();
                            egui::ComboBox::from_id_salt("photo_filter_presets_20")
                                .selected_text(PHOTO_FILTERS[pi].0)
                                .show_ui(ui, |ui| {
                                    for (i, (name, col)) in PHOTO_FILTERS.iter().enumerate() {
                                        if ui
                                            .selectable_value(
                                                &mut app.dlg_ext.photo_filter_preset,
                                                i,
                                                *name,
                                            )
                                            .clicked()
                                        {
                                            *rgb = *col;
                                        }
                                    }
                                });
                            ui.color_edit_button_srgb(rgb);
                        });
                        ui.add(egui::Slider::new(density, 1.0..=100.0).text("Density %"));
                        ui.checkbox(preserve_luminosity, "Preserve Luminosity");
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (c, d, pres) = (*rgb, *density as f64, *preserve_luminosity);
                                app.apply_active_layer_op("Photo Filter", move |eng, s| {
                                    eng.photo_filter(s, c, d, pres);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::BlackWhite {
                red,
                yellow,
                green,
                cyan,
                blue,
                magenta,
                tint,
                tint_rgb,
            } => {
                egui::Window::new("Black & White (6-Channel)")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(red, -200.0..=300.0).text("Reds"));
                        ui.add(egui::Slider::new(yellow, -200.0..=300.0).text("Yellows"));
                        ui.add(egui::Slider::new(green, -200.0..=300.0).text("Greens"));
                        ui.add(egui::Slider::new(cyan, -200.0..=300.0).text("Cyans"));
                        ui.add(egui::Slider::new(blue, -200.0..=300.0).text("Blues"));
                        ui.add(egui::Slider::new(magenta, -200.0..=300.0).text("Magentas"));
                        ui.horizontal(|ui| {
                            ui.checkbox(tint, "Tint");
                            if *tint {
                                ui.color_edit_button_srgb(tint_rgb);
                            }
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let use_tint = *tint;
                                let trgb = *tint_rgb;
                                let w = BlackWhiteWeights {
                                    red: *red,
                                    yellow: *yellow,
                                    green: *green,
                                    cyan: *cyan,
                                    blue: *blue,
                                    magenta: *magenta,
                                };
                                app.apply_active_layer_op("Black & White", move |eng, s| {
                                    if use_tint {
                                        *s = black_and_white_calibrated(
                                            s,
                                            [
                                                w.red.round() as i32,
                                                w.yellow.round() as i32,
                                                w.green.round() as i32,
                                                w.cyan.round() as i32,
                                                w.blue.round() as i32,
                                                w.magenta.round() as i32,
                                            ],
                                            Some(trgb),
                                        );
                                    } else {
                                        eng.black_white(s, w);
                                    }
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::HueSaturation {
                hue,
                saturation,
                lightness,
                colorize,
            } => {
                egui::Window::new("Hue / Saturation")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        const RANGES: [(&str, Option<[i32; 4]>); 7] = [
                            ("Master", None),
                            ("Reds", Some([315, 345, 15, 45])),
                            ("Yellows", Some([15, 45, 75, 105])),
                            ("Greens", Some([75, 105, 135, 165])),
                            ("Cyans", Some([135, 165, 195, 225])),
                            ("Blues", Some([195, 225, 255, 285])),
                            ("Magentas", Some([255, 285, 315, 345])),
                        ];
                        let ri = app.dlg_ext.huesat_range % RANGES.len();
                        ui.horizontal(|ui| {
                            ui.label("Range:");
                            egui::ComboBox::from_id_salt("huesat_range_sel")
                                .selected_text(RANGES[ri].0)
                                .show_ui(ui, |ui| {
                                    for (i, (lbl, _)) in RANGES.iter().enumerate() {
                                        ui.selectable_value(&mut app.dlg_ext.huesat_range, i, *lbl);
                                    }
                                });
                        });
                        ui.add(egui::Slider::new(hue, -180..=180).text("Hue"));
                        ui.add(egui::Slider::new(saturation, -100..=100).text("Saturation"));
                        ui.add(egui::Slider::new(lightness, -100..=100).text("Lightness"));
                        ui.checkbox(colorize, "Colorize");
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let vals = HueSatValues {
                                    hue: *hue,
                                    saturation: *saturation,
                                    lightness: *lightness,
                                };
                                let hs = if let Some(bounds) =
                                    RANGES[app.dlg_ext.huesat_range % RANGES.len()].1
                                {
                                    HueSaturationParams {
                                        master: HueSatValues::default(),
                                        colorize: *colorize,
                                        colorization: vals,
                                        ranges: vec![russet_imaging::HueSatRange {
                                            bounds,
                                            values: vals,
                                        }],
                                    }
                                } else {
                                    HueSaturationParams {
                                        master: vals,
                                        colorize: *colorize,
                                        colorization: vals,
                                        ranges: Vec::new(),
                                    }
                                };
                                app.apply_active_layer_op("Hue/Saturation", move |_eng, s| {
                                    *s = hue_saturation(s, &hs);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::ChannelMixer {
                rr,
                rg,
                rb,
                gr,
                gg,
                gb,
                br,
                bg,
                bb,
                monochrome,
            } => {
                egui::Window::new("Channel Mixer")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.checkbox(monochrome, "Monochrome");
                        ui.strong("Red Output Channel");
                        ui.add(egui::Slider::new(rr, -200.0..=200.0).text("Red %"));
                        ui.add(egui::Slider::new(rg, -200.0..=200.0).text("Green %"));
                        ui.add(egui::Slider::new(rb, -200.0..=200.0).text("Blue %"));
                        if !*monochrome {
                            ui.strong("Green Output Channel");
                            ui.add(egui::Slider::new(gr, -200.0..=200.0).text("Red %"));
                            ui.add(egui::Slider::new(gg, -200.0..=200.0).text("Green %"));
                            ui.add(egui::Slider::new(gb, -200.0..=200.0).text("Blue %"));
                            ui.strong("Blue Output Channel");
                            ui.add(egui::Slider::new(br, -200.0..=200.0).text("Red %"));
                            ui.add(egui::Slider::new(bg, -200.0..=200.0).text("Green %"));
                            ui.add(egui::Slider::new(bb, -200.0..=200.0).text("Blue %"));
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let mat = [
                                    [*rr as f64, *rg as f64, *rb as f64, 0.0],
                                    [*gr as f64, *gg as f64, *gb as f64, 0.0],
                                    [*br as f64, *bg as f64, *bb as f64, 0.0],
                                ];
                                let mono = *monochrome;
                                app.apply_active_layer_op("Channel Mixer", move |_, s| {
                                    *s = channel_mixer(s, mat, mono);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::SelectiveColor {
                range,
                cyan,
                magenta,
                yellow,
                black,
                relative,
            } => {
                const RANGES: [&str; 9] = [
                    "Reds", "Yellows", "Greens", "Cyans", "Blues", "Magentas", "Whites",
                    "Neutrals", "Blacks",
                ];
                egui::Window::new("Selective Color")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Colors:");
                            egui::ComboBox::from_id_salt("sel_col_range")
                                .selected_text(RANGES[(*range).min(8)])
                                .show_ui(ui, |ui| {
                                    for (idx, name) in RANGES.iter().enumerate() {
                                        ui.selectable_value(range, idx, *name);
                                    }
                                });
                        });
                        ui.add(egui::Slider::new(cyan, -100..=100).text("Cyan %"));
                        ui.add(egui::Slider::new(magenta, -100..=100).text("Magenta %"));
                        ui.add(egui::Slider::new(yellow, -100..=100).text("Yellow %"));
                        ui.add(egui::Slider::new(black, -100..=100).text("Black %"));
                        ui.checkbox(relative, "Relative (uncheck for Absolute)");
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let mut adj = [[0i32; 4]; 9];
                                adj[(*range).min(8)] = [*cyan, *magenta, *yellow, *black];
                                let rel = *relative;
                                app.apply_active_layer_op("Selective Color", move |_, s| {
                                    *s = selective_color(s, adj, rel);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::GradientMap {
                shadow_rgb,
                highlight_rgb,
                reverse,
            } => {
                egui::Window::new("Gradient Map")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Shadows:");
                            ui.color_edit_button_srgb(shadow_rgb);
                            ui.label("Highlights:");
                            ui.color_edit_button_srgb(highlight_rgb);
                        });
                        ui.checkbox(reverse, "Reverse");
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let stops = [
                                    GradientStop {
                                        location: 0.0,
                                        rgb: *shadow_rgb,
                                    },
                                    GradientStop {
                                        location: 1.0,
                                        rgb: *highlight_rgb,
                                    },
                                ];
                                let rev = *reverse;
                                app.apply_active_layer_op("Gradient Map", move |_, s| {
                                    *s = gradient_map(s, &stops, rev);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Posterize { levels: lv } => {
                egui::Window::new("Posterize")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(lv, 2..=255).text("Levels"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let n = (*lv).max(2) as f32;
                                let mut lut = [0u8; 256];
                                for (i, out) in lut.iter_mut().enumerate() {
                                    let step = ((i as f32 / 255.0) * (n - 1.0)).round() / (n - 1.0);
                                    *out = (step * 255.0).round().clamp(0.0, 255.0) as u8;
                                }
                                app.apply_active_layer_op(
                                    format!("Posterize ({lv})"),
                                    move |eng, s| {
                                        eng.apply_lut_rgb8(s, &lut, &lut, &lut);
                                    },
                                );
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Threshold { level } => {
                egui::Window::new("Threshold")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(level, 1..=255).text("Threshold Level"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let t = *level;
                                app.apply_active_layer_op(
                                    format!("Threshold ({t})"),
                                    move |_, s| {
                                        if s.depth() == PixelDepth::U8 {
                                            for px in s.bytes_mut().chunks_exact_mut(4) {
                                                let lum = ((px[0] as u32 * 77
                                                    + px[1] as u32 * 150
                                                    + px[2] as u32 * 29)
                                                    >> 8)
                                                    as u8;
                                                let v = if lum >= t { 255 } else { 0 };
                                                px[0] = v;
                                                px[1] = v;
                                                px[2] = v;
                                            }
                                        }
                                    },
                                );
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::GaussianBlur { radius } => {
                egui::Window::new("Gaussian Blur")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(radius, 0.1..=40.0).text("Radius (px)"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let r = *radius as f64;
                                let name = format!("Gaussian Blur ({r:.1}px)");
                                app.last_filter = Some((
                                    name.clone(),
                                    Arc::new(move |eng, s| eng.gaussian_blur(s, r)),
                                ));
                                app.apply_active_layer_op(name, move |eng, s| {
                                    eng.gaussian_blur(s, r);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::BoxBlur { radius } => {
                egui::Window::new("Box Blur")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(radius, 1..=50).text("Radius (px)"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let r = *radius;
                                let name = format!("Box Blur ({r}px)");
                                app.last_filter =
                                    Some((name.clone(), Arc::new(move |_, s| *s = box_blur(s, r))));
                                app.apply_active_layer_op(name, move |_, s| {
                                    *s = box_blur(s, r);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::UnsharpMask {
                amount,
                radius,
                threshold,
            } => {
                egui::Window::new("Unsharp Mask")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(amount, 1.0..=500.0).text("Amount %"));
                        ui.add(egui::Slider::new(radius, 0.1..=25.0).text("Radius (px)"));
                        ui.add(egui::Slider::new(threshold, 0..=255).text("Threshold"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (a, r, t) = (*amount as f64, *radius as f64, *threshold);
                                app.last_filter = Some((
                                    "Unsharp Mask".into(),
                                    Arc::new(move |eng, s| eng.unsharp_mask(s, a, r, t)),
                                ));
                                app.apply_active_layer_op("Unsharp Mask", move |eng, s| {
                                    eng.unsharp_mask(s, a, r, t);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::HighPass { radius } => {
                egui::Window::new("High Pass")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(radius, 0.1..=40.0).text("Radius (px)"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let r = *radius as f64;
                                app.last_filter = Some((
                                    "High Pass".into(),
                                    Arc::new(move |eng, s| eng.high_pass(s, r)),
                                ));
                                app.apply_active_layer_op("High Pass", move |eng, s| {
                                    eng.high_pass(s, r);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::MotionBlur { angle, distance } => {
                egui::Window::new("Motion Blur")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(angle, -90.0..=90.0).text("Angle (°)"));
                        ui.add(egui::Slider::new(distance, 1.0..=200.0).text("Distance (px)"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (a, d) = (*angle as f64, *distance as f64);
                                app.last_filter = Some((
                                    "Motion Blur".into(),
                                    Arc::new(move |eng, s| eng.motion_blur(s, a, d)),
                                ));
                                app.apply_active_layer_op("Motion Blur", move |eng, s| {
                                    eng.motion_blur(s, a, d);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::RadialBlur { amount } => {
                egui::Window::new("Radial Blur (Spin / Zoom)")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Blur Method:");
                            ui.radio_value(&mut app.dlg_ext.radial_spin, false, "Zoom");
                            ui.radio_value(&mut app.dlg_ext.radial_spin, true, "Spin");
                        });
                        ui.add(egui::Slider::new(amount, 1.0..=100.0).text("Amount"));
                        ui.add(
                            egui::Slider::new(&mut app.dlg_ext.radial_cx, 0.0..=1.0)
                                .text("Center X"),
                        );
                        ui.add(
                            egui::Slider::new(&mut app.dlg_ext.radial_cy, 0.0..=1.0)
                                .text("Center Y"),
                        );
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let a = *amount as f64;
                                let is_spin = app.dlg_ext.radial_spin;
                                let cx = app.dlg_ext.radial_cx as f64;
                                let cy = app.dlg_ext.radial_cy as f64;
                                let label = if is_spin {
                                    "Radial Blur (Spin)"
                                } else {
                                    "Radial Blur (Zoom)"
                                };
                                app.last_filter = Some((
                                    label.into(),
                                    Arc::new(move |_, s| {
                                        *s = if is_spin {
                                            russet_imaging::radial_blur_spin(s, a, cx, cy)
                                        } else {
                                            radial_blur_zoom(s, a, cx, cy)
                                        };
                                    }),
                                ));
                                app.apply_active_layer_op(label, move |_, s| {
                                    *s = if is_spin {
                                        russet_imaging::radial_blur_spin(s, a, cx, cy)
                                    } else {
                                        radial_blur_zoom(s, a, cx, cy)
                                    };
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::SurfaceBlur { radius, threshold } => {
                egui::Window::new("Surface Blur")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(radius, 1..=30).text("Radius (px)"));
                        ui.add(egui::Slider::new(threshold, 1..=255).text("Threshold"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (r, t) = (*radius, *threshold);
                                app.last_filter = Some((
                                    "Surface Blur".into(),
                                    Arc::new(move |eng, s| eng.surface_blur(s, r, t)),
                                ));
                                app.apply_active_layer_op("Surface Blur", move |eng, s| {
                                    eng.surface_blur(s, r, t);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Median { radius } => {
                egui::Window::new("Noise: Median")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(radius, 1..=12).text("Radius (px)"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let r = *radius;
                                app.last_filter = Some((
                                    "Median".into(),
                                    Arc::new(move |_, s| *s = median(s, r)),
                                ));
                                app.apply_active_layer_op("Median", move |_, s| {
                                    *s = median(s, r);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::DustAndScratches { radius, threshold } => {
                egui::Window::new("Noise: Dust & Scratches")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(radius, 1..=12).text("Radius (px)"));
                        ui.add(egui::Slider::new(threshold, 0..=255).text("Threshold"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (r, t) = (*radius, *threshold);
                                app.last_filter = Some((
                                    "Dust & Scratches".into(),
                                    Arc::new(move |_, s| *s = dust_and_scratches(s, r, t)),
                                ));
                                app.apply_active_layer_op("Dust & Scratches", move |_, s| {
                                    *s = dust_and_scratches(s, r, t);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Mosaic { cell_size } => {
                egui::Window::new("Pixelate: Mosaic")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(cell_size, 2..=128).text("Cell Size (px)"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let c = *cell_size;
                                app.last_filter = Some((
                                    "Mosaic".into(),
                                    Arc::new(move |eng, s| eng.mosaic(s, c)),
                                ));
                                app.apply_active_layer_op("Mosaic", move |eng, s| {
                                    eng.mosaic(s, c);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Emboss {
                angle,
                height,
                amount,
            } => {
                egui::Window::new("Stylize: Emboss")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(angle, -180.0..=180.0).text("Angle (°)"));
                        ui.add(egui::Slider::new(height, 1..=10).text("Height (px)"));
                        ui.add(egui::Slider::new(amount, 1..=500).text("Amount %"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (a, h, am) = (*angle as f64, *height, *amount);
                                app.last_filter = Some((
                                    "Emboss".into(),
                                    Arc::new(move |_, s| *s = emboss(s, a, h, am)),
                                ));
                                app.apply_active_layer_op("Emboss", move |_, s| {
                                    *s = emboss(s, a, h, am);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Twirl { angle } => {
                egui::Window::new("Distort: Twirl")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(angle, -999.0..=999.0).text("Angle (°)"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let a = *angle as f64;
                                app.last_filter =
                                    Some(("Twirl".into(), Arc::new(move |eng, s| eng.twirl(s, a))));
                                app.apply_active_layer_op("Twirl", move |eng, s| {
                                    eng.twirl(s, a);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Spherize { amount, mode } => {
                egui::Window::new("Distort: Spherize")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(amount, -100.0..=100.0).text("Amount %"));
                        ui.horizontal(|ui| {
                            ui.label("Mode:");
                            egui::ComboBox::from_id_salt("spherize_mode")
                                .selected_text(format!("{mode:?}"))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(mode, SphereMode::Normal, "Normal");
                                    ui.selectable_value(
                                        mode,
                                        SphereMode::HorizontalOnly,
                                        "Horizontal Only",
                                    );
                                    ui.selectable_value(
                                        mode,
                                        SphereMode::VerticalOnly,
                                        "Vertical Only",
                                    );
                                });
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (a, m) = (*amount as f64, *mode);
                                app.last_filter = Some((
                                    "Spherize".into(),
                                    Arc::new(move |eng, s| eng.spherize(s, a, m)),
                                ));
                                app.apply_active_layer_op("Spherize", move |eng, s| {
                                    eng.spherize(s, a, m);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Pinch { amount } => {
                egui::Window::new("Distort: Pinch")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(amount, -100.0..=100.0).text("Amount %"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply (GPU)").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let a = *amount as f64;
                                app.last_filter =
                                    Some(("Pinch".into(), Arc::new(move |eng, s| eng.pinch(s, a))));
                                app.apply_active_layer_op("Pinch", move |eng, s| {
                                    eng.pinch(s, a);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::PolarCoordinates { mode } => {
                egui::Window::new("Distort: Polar Coordinates")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.radio_value(mode, PolarMode::RectangularToPolar, "Rectangular to Polar");
                        ui.radio_value(mode, PolarMode::PolarToRectangular, "Polar to Rectangular");
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let m = *mode;
                                app.last_filter = Some((
                                    "Polar Coordinates".into(),
                                    Arc::new(move |_, s| *s = polar_coordinates(s, m)),
                                ));
                                app.apply_active_layer_op("Polar Coordinates", move |_, s| {
                                    *s = polar_coordinates(s, m);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::ZigZag {
                amount,
                ridges,
                style,
            } => {
                egui::Window::new("Distort: ZigZag")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(amount, -100.0..=100.0).text("Amount"));
                        ui.add(egui::Slider::new(ridges, 1.0..=20.0).text("Ridges"));
                        ui.horizontal(|ui| {
                            ui.label("Style:");
                            egui::ComboBox::from_id_salt("zigzag_style")
                                .selected_text(format!("{style:?}"))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        style,
                                        ZigZagStyle::AroundCenter,
                                        "Around Center",
                                    );
                                    ui.selectable_value(
                                        style,
                                        ZigZagStyle::OutFromCenter,
                                        "Out From Center",
                                    );
                                    ui.selectable_value(
                                        style,
                                        ZigZagStyle::PondRipples,
                                        "Pond Ripples",
                                    );
                                });
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (a, r, st) = (*amount as f64, *ridges as f64, *style);
                                app.last_filter = Some((
                                    "ZigZag".into(),
                                    Arc::new(move |_, s| *s = zigzag(s, a, r, st)),
                                ));
                                app.apply_active_layer_op("ZigZag", move |_, s| {
                                    *s = zigzag(s, a, r, st);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::Ripple { amount, size } => {
                egui::Window::new("Distort: Ripple")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(amount, -999.0..=999.0).text("Amount %"));
                        ui.horizontal(|ui| {
                            ui.label("Size:");
                            egui::ComboBox::from_id_salt("ripple_size")
                                .selected_text(format!("{size:?}"))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(size, RippleSize::Small, "Small");
                                    ui.selectable_value(size, RippleSize::Medium, "Medium");
                                    ui.selectable_value(size, RippleSize::Large, "Large");
                                });
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let (a, sz) = (*amount as f64, *size);
                                app.last_filter = Some((
                                    "Ripple".into(),
                                    Arc::new(move |_, s| *s = ripple(s, a, sz)),
                                ));
                                app.apply_active_layer_op("Ripple", move |_, s| {
                                    *s = ripple(s, a, sz);
                                });
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::LayerStyle {
                drop_shadow,
                ds_distance,
                ds_size,
                ds_opacity,
                inner_shadow,
                outer_glow,
                og_color,
                color_overlay,
                co_color,
                stroke,
                stroke_size,
                stroke_pos,
                stroke_color,
                knockout,
                blend_if_this_black,
                blend_if_this_white,
            } => {
                egui::Window::new("Layer Style & Blending Options (lfx2)")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .default_width(440.0)
                    .show(ctx, |ui| {
                        ui.strong("Blending Options");
                        ui.horizontal(|ui| {
                            ui.label("Knockout:");
                            egui::ComboBox::from_id_salt("ls_knockout")
                                .selected_text(match knockout {
                                    None => "None",
                                    Some(LayerKnockout::Shallow) => "Shallow",
                                    Some(LayerKnockout::Deep) => "Deep",
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(knockout, None, "None");
                                    ui.selectable_value(
                                        knockout,
                                        Some(LayerKnockout::Shallow),
                                        "Shallow",
                                    );
                                    ui.selectable_value(
                                        knockout,
                                        Some(LayerKnockout::Deep),
                                        "Deep",
                                    );
                                });
                        });
                        ui.add(
                            egui::Slider::new(blend_if_this_black, 0..=254)
                                .text("Blend If Gray (This Layer Black)"),
                        );
                        ui.add(
                            egui::Slider::new(blend_if_this_white, 1..=255)
                                .text("Blend If Gray (This Layer White)"),
                        );
                        ui.add(
                            egui::Slider::new(&mut app.dlg_ext.ls_blend_if_under_black, 0..=254)
                                .text("Blend If Gray (Underlying Black)"),
                        );
                        ui.add(
                            egui::Slider::new(&mut app.dlg_ext.ls_blend_if_under_white, 1..=255)
                                .text("Blend If Gray (Underlying White)"),
                        );

                        ui.separator();
                        ui.strong("All 10 Photoshop lfx2 Layer Effects");
                        ui.checkbox(drop_shadow, "1. Drop Shadow");
                        if *drop_shadow {
                            ui.add(
                                egui::Slider::new(ds_distance, 0.0..=60.0).text("Distance (px)"),
                            );
                            ui.add(egui::Slider::new(ds_size, 0.0..=60.0).text("Size (px)"));
                            ui.add(egui::Slider::new(ds_opacity, 0.0..=1.0).text("Opacity"));
                        }
                        ui.checkbox(inner_shadow, "2. Inner Shadow");
                        ui.horizontal(|ui| {
                            ui.checkbox(outer_glow, "3. Outer Glow");
                            if *outer_glow {
                                ui.color_edit_button_srgb(og_color);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut app.dlg_ext.ls_inner_glow, "4. Inner Glow");
                            if app.dlg_ext.ls_inner_glow {
                                ui.color_edit_button_srgb(&mut app.dlg_ext.ls_ig_color);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut app.dlg_ext.ls_bevel, "5. Bevel & Emboss");
                            if app.dlg_ext.ls_bevel {
                                ui.add(
                                    egui::DragValue::new(&mut app.dlg_ext.ls_bevel_size)
                                        .range(1.0..=64.0)
                                        .suffix(" px"),
                                );
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut app.dlg_ext.ls_satin, "6. Satin");
                            if app.dlg_ext.ls_satin {
                                ui.color_edit_button_srgb(&mut app.dlg_ext.ls_satin_color);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(color_overlay, "7. Color Overlay");
                            if *color_overlay {
                                ui.color_edit_button_srgb(co_color);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut app.dlg_ext.ls_grad_overlay, "8. Gradient Overlay");
                            if app.dlg_ext.ls_grad_overlay {
                                ui.color_edit_button_srgb(&mut app.dlg_ext.ls_grad_a);
                                ui.color_edit_button_srgb(&mut app.dlg_ext.ls_grad_b);
                            }
                        });
                        ui.checkbox(&mut app.dlg_ext.ls_pat_overlay, "9. Pattern Overlay");
                        ui.horizontal(|ui| {
                            ui.checkbox(stroke, "10. Stroke");
                            if *stroke {
                                ui.add(
                                    egui::DragValue::new(stroke_size).range(1..=40).suffix("px"),
                                );
                                ui.color_edit_button_srgb(stroke_color);
                                egui::ComboBox::from_id_salt("ls_stroke_pos")
                                    .selected_text(format!("{stroke_pos:?}"))
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(
                                            stroke_pos,
                                            StrokePosition::Outside,
                                            "Outside",
                                        );
                                        ui.selectable_value(
                                            stroke_pos,
                                            StrokePosition::Inside,
                                            "Inside",
                                        );
                                        ui.selectable_value(
                                            stroke_pos,
                                            StrokePosition::Center,
                                            "Center",
                                        );
                                    });
                            }
                        });

                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Apply").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let ko = *knockout;
                                let bi_b = *blend_if_this_black;
                                let bi_w = (*blend_if_this_white).max(bi_b.saturating_add(1));
                                let bi_ub = app.dlg_ext.ls_blend_if_under_black;
                                let bi_uw = app
                                    .dlg_ext
                                    .ls_blend_if_under_white
                                    .max(bi_ub.saturating_add(1));
                                let ext = app.dlg_ext.clone();
                                let gl_ang = app.global_light_angle as f64;
                                let gl_alt = app.global_light_altitude as f64;
                                let any_fx = *drop_shadow
                                    || *inner_shadow
                                    || *outer_glow
                                    || ext.ls_inner_glow
                                    || ext.ls_bevel
                                    || ext.ls_satin
                                    || *color_overlay
                                    || ext.ls_grad_overlay
                                    || ext.ls_pat_overlay
                                    || *stroke;
                                let spec = LayerStyleSpec {
                                    enabled: any_fx,
                                    global_light_angle: gl_ang,
                                    global_light_altitude: gl_alt,
                                    drop_shadow: drop_shadow.then_some(DropShadowStyle {
                                        enabled: true,
                                        distance: *ds_distance as f64,
                                        size: *ds_size as f64,
                                        opacity: *ds_opacity,
                                        angle_degrees: gl_ang,
                                        ..Default::default()
                                    }),
                                    inner_shadow: inner_shadow.then_some(InnerShadowStyle {
                                        enabled: true,
                                        blend_mode: BlendMode::Multiply,
                                        color: [0, 0, 0],
                                        opacity: 0.75,
                                        angle_degrees: gl_ang,
                                        distance: 5.0,
                                        choke_percent: 0.0,
                                        size: 6.0,
                                    }),
                                    outer_glow: outer_glow.then_some(OuterGlowStyle {
                                        enabled: true,
                                        blend_mode: BlendMode::Screen,
                                        color: *og_color,
                                        opacity: 0.75,
                                        spread_percent: 0.0,
                                        size: 10.0,
                                    }),
                                    inner_glow: ext.ls_inner_glow.then_some(
                                        russet_core::InnerGlowStyle {
                                            enabled: true,
                                            blend_mode: BlendMode::Screen,
                                            color: ext.ls_ig_color,
                                            opacity: 0.75,
                                            choke_percent: 0.0,
                                            size: 8.0,
                                            source_center: false,
                                        },
                                    ),
                                    bevel_emboss: ext.ls_bevel.then_some(
                                        russet_core::BevelEmbossStyle {
                                            enabled: true,
                                            size: ext.ls_bevel_size as f64,
                                            angle_degrees: gl_ang,
                                            altitude_degrees: gl_alt,
                                            ..Default::default()
                                        },
                                    ),
                                    satin: ext.ls_satin.then_some(russet_core::SatinStyle {
                                        enabled: true,
                                        blend_mode: BlendMode::Multiply,
                                        color: ext.ls_satin_color,
                                        opacity: 0.5,
                                        angle_degrees: 19.0,
                                        distance: 11.0,
                                        size: 14.0,
                                        invert: true,
                                    }),
                                    color_overlay: color_overlay.then_some(ColorOverlayStyle {
                                        enabled: true,
                                        blend_mode: BlendMode::Normal,
                                        color: *co_color,
                                        opacity: 1.0,
                                    }),
                                    gradient_overlay: ext.ls_grad_overlay.then_some(
                                        russet_core::GradientOverlayStyle {
                                            enabled: true,
                                            blend_mode: BlendMode::Normal,
                                            opacity: 1.0,
                                            style: russet_core::GradientOverlayKind::Linear,
                                            angle_degrees: 90.0,
                                            scale_percent: 100.0,
                                            reverse: false,
                                            stops: vec![
                                                (
                                                    0.0,
                                                    [
                                                        ext.ls_grad_a[0],
                                                        ext.ls_grad_a[1],
                                                        ext.ls_grad_a[2],
                                                        255,
                                                    ],
                                                ),
                                                (
                                                    1.0,
                                                    [
                                                        ext.ls_grad_b[0],
                                                        ext.ls_grad_b[1],
                                                        ext.ls_grad_b[2],
                                                        255,
                                                    ],
                                                ),
                                            ],
                                        },
                                    ),
                                    pattern_overlay: ext.ls_pat_overlay.then_some(
                                        russet_core::PatternOverlayStyle {
                                            enabled: true,
                                            blend_mode: BlendMode::Normal,
                                            opacity: 1.0,
                                            scale_percent: 100.0,
                                            offset_x: 0,
                                            offset_y: 0,
                                            tile: None,
                                        },
                                    ),
                                    stroke: stroke.then_some(StrokeStyle {
                                        enabled: true,
                                        size: *stroke_size,
                                        position: *stroke_pos,
                                        blend_mode: BlendMode::Normal,
                                        opacity: 1.0,
                                        color: *stroke_color,
                                    }),
                                    ..Default::default()
                                };

                                if let Some(tab) = app.active_tab_mut() {
                                    if let Some(aid) = tab.doc.active_layer_id {
                                        if let Some(layer) = tab.doc.layer_mut(aid) {
                                            layer.blending.knockout = ko;
                                            if bi_b > 0 || bi_w < 255 || bi_ub > 0 || bi_uw < 255 {
                                                let mut bif =
                                                    layer.blending.blend_if.unwrap_or_default();
                                                bif.set_band(
                                                    BlendIfChannel::Gray,
                                                    BlendIfBand {
                                                        this_layer: BlendIfRange::new(
                                                            bi_b, bi_b, bi_w, bi_w,
                                                        ),
                                                        underlying_layer: BlendIfRange::new(
                                                            bi_ub, bi_ub, bi_uw, bi_uw,
                                                        ),
                                                    },
                                                );
                                                layer.blending.blend_if = Some(bif);
                                            } else {
                                                layer.blending.blend_if = None;
                                            }
                                            if any_fx {
                                                layer.styles = Some(spec);
                                            } else {
                                                layer.styles = None;
                                            }
                                        }
                                        tab.commit_state("Layer Style & Blending Options");
                                    }
                                }
                                app.status_message =
                                    "Applied Layer Style & Blending Options".into();
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::SelectionModify { kind, radius_px } => {
                egui::Window::new(format!("Modify Selection: {kind:?}"))
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.add(egui::Slider::new(radius_px, 1.0..=64.0).text("Radius (px)"));
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let r = *radius_px;
                                let k = *kind;
                                if let Some(tab) = app.active_tab_mut() {
                                    if let Some(sel) = &tab.doc.selection {
                                        let updated = match k {
                                            SelectionModifyKind::Feather => {
                                                let mut surf = Surface::new(sel.width, sel.height);
                                                for (idx, &cov) in sel.coverage.iter().enumerate() {
                                                    let p = idx * 4;
                                                    let b = surf.bytes_mut();
                                                    b[p] = cov;
                                                    b[p + 1] = cov;
                                                    b[p + 2] = cov;
                                                    b[p + 3] = 255;
                                                }
                                                let blurred = feather_mask(&surf, r as f64);
                                                SelectionMask {
                                                    width: sel.width,
                                                    height: sel.height,
                                                    coverage: blurred
                                                        .bytes()
                                                        .chunks_exact(4)
                                                        .map(|p| p[0])
                                                        .collect(),
                                                }
                                            }
                                            SelectionModifyKind::Expand => {
                                                morph_selection(sel, r.round() as i32, true)
                                            }
                                            SelectionModifyKind::Contract => {
                                                morph_selection(sel, r.round() as i32, false)
                                            }
                                            SelectionModifyKind::Border => {
                                                let half = (r * 0.5).max(1.0).round() as i32;
                                                let exp = morph_selection(sel, half, true);
                                                let con = morph_selection(sel, half, false);
                                                let cov = exp
                                                    .coverage
                                                    .iter()
                                                    .zip(con.coverage.iter())
                                                    .map(|(&e, &c)| e.saturating_sub(c))
                                                    .collect();
                                                SelectionMask {
                                                    width: sel.width,
                                                    height: sel.height,
                                                    coverage: cov,
                                                }
                                            }
                                        };
                                        tab.doc.selection = Some(Arc::new(updated));
                                        app.status_message = format!("Selection {k:?} ({r:.1} px)");
                                    }
                                }
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::NewGuide {
                horizontal,
                position,
            } => {
                egui::Window::new("New Guide")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.radio_value(horizontal, true, "Horizontal");
                            ui.radio_value(horizontal, false, "Vertical");
                        });
                        ui.horizontal(|ui| {
                            ui.label("Position (px):");
                            ui.add(egui::DragValue::new(position).range(0.0..=30_000.0));
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let g = if *horizontal {
                                    Guide::Horizontal(*position)
                                } else {
                                    Guide::Vertical(*position)
                                };
                                if let Some(tab) = app.active_tab_mut() {
                                    tab.doc.guides.push(g);
                                    tab.commit_state("New Guide");
                                }
                                app.vis.show_guides = true;
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::ConvertProfile {
                source,
                target,
                intent,
            } => {
                const SPACES: [WorkingSpace; 5] = [
                    WorkingSpace::SRgb,
                    WorkingSpace::DisplayP3,
                    WorkingSpace::AdobeRgb1998,
                    WorkingSpace::ProPhotoRgb,
                    WorkingSpace::LinearSrgb,
                ];
                const INTENTS: [(RenderingIntent, &str); 4] = [
                    (RenderingIntent::Perceptual, "Perceptual"),
                    (
                        RenderingIntent::RelativeColorimetric,
                        "Relative Colorimetric",
                    ),
                    (RenderingIntent::Saturation, "Saturation"),
                    (
                        RenderingIntent::AbsoluteColorimetric,
                        "Absolute Colorimetric",
                    ),
                ];
                egui::Window::new("Convert to Profile (ICC Bradford D50)")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Source Space:");
                            egui::ComboBox::from_id_salt("icc_src")
                                .selected_text(SPACES[(*source).min(4)].description())
                                .show_ui(ui, |ui| {
                                    for (idx, sp) in SPACES.iter().enumerate() {
                                        ui.selectable_value(source, idx, sp.description());
                                    }
                                });
                        });
                        ui.horizontal(|ui| {
                            ui.label("Destination Space:");
                            egui::ComboBox::from_id_salt("icc_dst")
                                .selected_text(SPACES[(*target).min(4)].description())
                                .show_ui(ui, |ui| {
                                    for (idx, sp) in SPACES.iter().enumerate() {
                                        ui.selectable_value(target, idx, sp.description());
                                    }
                                });
                        });
                        ui.horizontal(|ui| {
                            ui.label("Intent:");
                            egui::ComboBox::from_id_salt("icc_intent")
                                .selected_text(INTENTS[(*intent).min(3)].1)
                                .show_ui(ui, |ui| {
                                    for (idx, (_, label)) in INTENTS.iter().enumerate() {
                                        ui.selectable_value(intent, idx, *label);
                                    }
                                });
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("Convert").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                let src_sp = SPACES[(*source).min(4)];
                                let dst_sp = SPACES[(*target).min(4)];
                                let ri = INTENTS[(*intent).min(3)].0;
                                if let Some(tab) = app.active_tab_mut() {
                                    for layer in &mut tab.doc.layers {
                                        if let russet_core::LayerContent::Raster(s) =
                                            &mut layer.content
                                        {
                                            *s = Arc::new(convert_surface_profile(
                                                s, src_sp, dst_sp, ri,
                                            ));
                                        }
                                    }
                                    tab.doc.icc_profile =
                                        Some(Arc::new(build_icc_v2_profile(dst_sp)));
                                    tab.commit_state(format!(
                                        "Convert Profile → {}",
                                        dst_sp.description()
                                    ));
                                }
                                app.status_message =
                                    format!("Converted & embedded ICC: {}", dst_sp.description());
                                keep_open = false;
                            }
                        });
                    });
            }

            ActiveDialog::RenameLayer { name } => {
                egui::Window::new("Rename Layer")
                    .collapsible(false)
                    .movable(true)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .default_pos(ctx.screen_rect().center())
                    .show(ctx, |ui| {
                        let mut commit = false;
                        ui.horizontal(|ui| {
                            ui.label("Layer Name:");
                            let resp = ui.text_edit_singleline(name);
                            if !resp.has_focus() {
                                resp.request_focus();
                            }
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                commit = true;
                            }
                        });
                        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            commit = true;
                        }
                        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            keep_open = false;
                        }
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Cancel").clicked() {
                                keep_open = false;
                            }
                            if ui
                                .add(egui::Button::new("OK").fill(StudioTheme::ACCENT))
                                .clicked()
                            {
                                commit = true;
                            }
                        });
                        if commit {
                            let new_name = name.trim().to_string();
                            if !new_name.is_empty() {
                                if let Some(tab) = app.active_tab_mut() {
                                    if let Some(aid) = tab.doc.active_layer_id {
                                        if let Some(l) = tab.doc.layer_mut(aid) {
                                            l.name = new_name;
                                        }
                                        tab.commit_state("Rename Layer");
                                    }
                                }
                            }
                            keep_open = false;
                        }
                    });
            }

            ActiveDialog::AiStudio {
                provider,
                base_url,
                model,
                api_key,
                prompt,
                feather,
                status,
            } => {
                egui::Window::new("BYOK Generative AI Studio (OpenRouter / OpenUncensored / Custom)")
                .collapsible(false)
                .movable(true)
                .pivot(egui::Align2::CENTER_CENTER)
                .default_pos(ctx.screen_rect().center())
                .default_width(520.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Provider:");
                        for p in CloudImageProvider::ALL {
                            if ui
                                .selectable_label(*provider == p, p.display_name())
                                .clicked()
                            {
                                *provider = p;
                                *base_url = p.default_base_url().to_string();
                                *api_key = app
                                    .credentials
                                    .get_api_key(p)
                                    .ok()
                                    .flatten()
                                    .unwrap_or_default();
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Base URL:");
                        ui.text_edit_singleline(base_url);
                    });
                    ui.horizontal(|ui| {
                        ui.label("API Key:");
                        ui.add(egui::TextEdit::singleline(api_key).password(true));
                        if ui.button("Save Key").clicked() {
                            let _ = app.credentials.set_api_key(*provider, api_key);
                            *status =
                                format!("Saved {} key for this session.", provider.display_name());
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Model ID:");
                        ui.text_edit_singleline(model);
                    });
                    ui.label("Prompt (Generate Image, Prompt to Edit, or Selection-Masked Generative Fill):");
                    ui.text_edit_multiline(prompt);
                    ui.add(
                        egui::Slider::new(feather, 0.0..=20.0).text("Selection Mask Feather (px)"),
                    );
                    if !status.is_empty() {
                        ui.label(
                            egui::RichText::new(status.as_str())
                                .color(egui::Color32::from_rgb(130, 210, 255)),
                        );
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Close").clicked() {
                            keep_open = false;
                        }
                        if ui
                            .add(
                                egui::Button::new("Generative Fill / Edit Active Document")
                                    .fill(StudioTheme::ACCENT),
                            )
                            .clicked()
                        {
                            let cfg = CloudProviderConfig {
                                provider: *provider,
                                base_url: if base_url.trim().is_empty() {
                                    None
                                } else {
                                    Some(base_url.clone())
                                },
                                model: model.clone(),
                                api_key: api_key.clone(),
                            };
                            let client = CloudAiClient::new();
                            let pr = prompt.clone();
                            let fpx = *feather as f64;
                            if let Some(tab) = app.tabs.get_mut(app.active_tab) {
                                let res = app.tokio_rt.block_on(
                                    client.apply_generative_fill_to_document(
                                        &mut tab.doc,
                                        &cfg,
                                        &pr,
                                        fpx,
                                    ),
                                );
                                match res {
                                    Ok(_) => {
                                        tab.commit_state(format!("AI Fill: {pr}"));
                                        *status = "Added non-destructive AI layer!".into();
                                        keep_open = false;
                                    }
                                    Err(e) => *status = format!("Error: {e}"),
                                }
                            }
                        }
                    });
                });
            }

            ActiveDialog::LocalApiServer => {
                egui::Window::new("Local HTTP API & Browser Web Studios")
                .collapsible(false)
                .movable(true)
                .pivot(egui::Align2::CENTER_CENTER)
                .default_pos(ctx.screen_rect().center())
                .default_width(480.0)
                .show(ctx, |ui| {
                    if let Some(srv) = &app.live_server {
                        ui.label(
                            egui::RichText::new("● Running locally on 127.0.0.1 (Loopback Only)")
                                .color(egui::Color32::from_rgb(100, 225, 130))
                                .strong(),
                        );
                        ui.label(format!("Interactive /v1 Web Studio:  {}/studio/v1", srv.url));
                        ui.label(format!("Local Adobe /v2 Studio:      {}/studio/v2", srv.url));
                        ui.horizontal(|ui| {
                            ui.label("Session Bearer Token:");
                            let mut tok = srv.token.clone();
                            ui.text_edit_singleline(&mut tok);
                            if ui.button("Copy Token").clicked() {
                                ctx.copy_text(srv.token.clone());
                            }
                        });
                        if ui.button("Stop Local Server").clicked() {
                            if let Some(s) = app.live_server.take() {
                                s.handle.abort();
                            }
                        }
                    } else {
                        ui.label("Start Russet's authenticated loopback HTTP server to use the /v1 interactive API, drop-in local Adobe /v2 API, and bundled strict-CSP Web Studios.");
                        if ui
                            .add(
                                egui::Button::new("Start Server on 127.0.0.1:8765")
                                    .fill(StudioTheme::ACCENT),
                            )
                            .clicked()
                        {
                            app.start_local_api_server(8765);
                        }
                    }
                    ui.separator();
                    if ui.button("Close").clicked() {
                        keep_open = false;
                    }
                });
            }

            ActiveDialog::SystemInfo => {
                egui::Window::new("System Info & GPU Compatibility")
                .collapsible(false)
                .movable(true)
                .pivot(egui::Align2::CENTER_CENTER)
                .default_pos(ctx.screen_rect().center())
                .default_width(520.0)
                .show(ctx, |ui| {
                    let adapters = ComputeEngine::enumerate_adapters();
                    let native = ComputeEngine::native_runtime_support();
                    let cpu = CpuPlatformInfo::detect();
                    ui.strong(format!(
                        "Russet v{}  •  Photato Build 1091 Parity Baseline",
                        env!("CARGO_PKG_VERSION")
                    ));
                    ui.label(format!("Host CPU: {}", cpu.summary()));
                    ui.label(
                        "Supported Targets: macOS (ARM64 + x64), Windows (x64 + ARM64), Linux (x64 + ARM64)",
                    );
                    ui.label(format!(
                        "Active Compute Backend: {} — {} (Hardware GPU: {})",
                        app.engine.kind().label(),
                        app.engine.device_name(),
                        app.engine.kind().is_gpu()
                    ));
                    ui.label("Universal Shaders: 22 WGSL Compute Pipelines (Metal / Vulkan / DirectX 12)");
                    ui.separator();
                    ui.strong(format!("Detected GPU Adapters ({}):", adapters.len()));
                    for a in &adapters {
                        ui.label(format!(
                            "  • {}  [{:?} | {} | hw={}]",
                            a.name,
                            a.vendor,
                            a.backend.label(),
                            a.is_hardware
                        ));
                    }
                    ui.separator();
                    ui.label(format!(
                        "Vendor Runtimes: CUDA={} | ROCm/HIP={} | Intel Level Zero={} | OpenCL={}",
                        native.cuda_driver_present,
                        native.rocm_hip_present,
                        native.intel_level_zero_present,
                        native.opencl_present
                    ));
                    if let Some(tab) = app.tabs.get(app.active_tab) {
                        ui.separator();
                        ui.label(format!(
                            "Active Document: {}  ({}×{} px @ {:.0} ppi, {:?}/{:?}, {} layers, {} guides)",
                            tab.doc.name,
                            tab.doc.width,
                            tab.doc.height,
                            tab.doc.dpi,
                            tab.doc.color_mode,
                            tab.doc.depth,
                            tab.doc.layers.len(),
                            tab.doc.guides.len()
                        ));
                    }
                    ui.separator();
                    if ui.button("OK").clicked() {
                        keep_open = false;
                    }
                });
            }

            ActiveDialog::About => {
                let tex_id = ensure_splash_texture(app, ctx);
                let mut about_open = keep_open;
                let about_id = egui::Id::new("russet_about_window");
                let opened_key = egui::Id::new("russet_about_opened_frame");
                let seen_key = egui::Id::new("russet_about_last_seen_frame");
                let cur_frame = ctx.cumulative_pass_nr();
                let last_seen: u64 = ctx.data(|d| d.get_temp(seen_key)).unwrap_or(0);
                let opened_frame: u64 = if last_seen == 0 || cur_frame > last_seen.saturating_add(1) {
                    ctx.data_mut(|d| d.insert_temp(opened_key, cur_frame));
                    cur_frame
                } else {
                    ctx.data(|d| d.get_temp(opened_key)).unwrap_or(cur_frame)
                };
                ctx.data_mut(|d| d.insert_temp(seen_key, cur_frame));

                let center = ctx.screen_rect().center();
                let default_pos = egui::pos2(
                    (center.x - 290.0).max(24.0),
                    (center.y - 245.0).max(48.0),
                );
                let win_resp = egui::Window::new("About Russet")
                    .id(about_id)
                    .collapsible(false)
                    .resizable(false)
                    .movable(true)
                    .open(&mut about_open)
                    .default_pos(default_pos)
                    .default_width(580.0)
                    .show(ctx, |ui| {
                        if let Some(tid) = tex_id {
                            ui.add(egui::Image::new(egui::load::SizedTexture::new(
                                tid,
                                egui::vec2(560.0, 315.0),
                            )));
                        }
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new("Russet — Photato on Rust")
                                .strong()
                                .size(18.0),
                        );
                        ui.label(format!(
                            "Version {}  •  Baseline: Photato Build 1091 (411/415 PS 27.2.0 Oracle Parity • 718 Menus • 65 Tools • 369 API Commands)",
                            env!("CARGO_PKG_VERSION")
                        ));
                        ui.label(format!(
                            "Active GPU Compute: {} — {} (22 Universal WGSL Shaders)",
                            app.engine.kind().label(),
                            app.engine.device_name()
                        ));
                        ui.label("100% Pure Rust • Zero Electron • Zero WebView • Cross-Platform Metal / Vulkan / DirectX 12");
                        ui.label("© 2026 Forensic Intelligence  •  https://www.forensicintelligence.ca/photato/");
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("OK").clicked() {
                                keep_open = false;
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.small("Click inside/outside or press Esc to close • Drag to move");
                            });
                        });
                    });
                if !about_open {
                    keep_open = false;
                }
                // After the opening click frame, clicking outside OR plain-clicking inside
                // (without dragging) dismisses the About box just like Photoshop.
                if keep_open && cur_frame > opened_frame.saturating_add(1) {
                    if let Some(resp) = win_resp {
                        let win_rect = resp.response.rect;
                        let clicked_outside = ctx.input(|i| {
                            i.pointer.any_pressed()
                                && i.pointer
                                    .interact_pos()
                                    .map(|p| !win_rect.contains(p))
                                    .unwrap_or(false)
                        });
                        let plain_clicked_inside = ctx.input(|i| {
                            if !i.pointer.primary_released() {
                                return false;
                            }
                            match (i.pointer.press_origin(), i.pointer.interact_pos()) {
                                (Some(origin), Some(pos)) => {
                                    win_rect.contains(origin)
                                        && win_rect.contains(pos)
                                        && origin.distance(pos) < 4.0
                                }
                                _ => false,
                            }
                        });
                        if clicked_outside || plain_clicked_inside {
                            keep_open = false;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    if keep_open {
        let is_previewable = build_dialog_preview_op(app, &dialog).is_some();
        if is_previewable {
            // Live Canvas Preview toggle pill (Photoshop Preview checkbox parity)
            egui::Area::new(egui::Id::new("russet_live_preview_pill"))
                .anchor(egui::Align2::CENTER_TOP, egui::vec2(-110.0, 62.0))
                .order(egui::Order::Foreground)
                .show(ctx, |ui| {
                    egui::Frame::window(ui.style())
                        .fill(StudioTheme::CHROME)
                        .stroke(egui::Stroke::new(1.0_f32, StudioTheme::ACCENT))
                        .corner_radius(egui::CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(10, 4))
                        .show(ui, |ui| {
                            ui.checkbox(
                                &mut app.dialog_preview_enabled,
                                egui::RichText::new("Live Canvas Preview").strong(),
                            );
                        });
                });
            let after_sig = format!("{dialog:?}");
            let needs_update = app.dialog_preview_backup.is_none()
                || after_sig != before_sig
                || app.dialog_preview_enabled != prev_preview_enabled;
            if needs_update {
                if app.dialog_preview_enabled {
                    if let Some(op) = build_dialog_preview_op(app, &dialog) {
                        app.preview_active_layer_op(op);
                    }
                } else {
                    app.cancel_dialog_preview();
                }
            }
        }
        app.dialog = Some(dialog);
    } else {
        // Restore original surface if canceled (no-op if OK already committed & cleared backup)
        app.cancel_dialog_preview();
    }
}
