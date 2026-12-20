//! Native Linux GTK4 modeless movable DialogRenderer (all 80 `DialogSpec` dialogs)
//! AND native movable undecorated `About Russet` Spectrum card (drag >=3px to move,
//! click inside closes, focus-out closes, `Esc` closes).

use std::cell::Cell;
use std::rc::Rc;

use gtk4::cairo;
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Adjustment, Align, Box as GtkBox, Button, CheckButton, ColorDialog, ColorDialogButton,
    DrawingArea, DropDown, Entry, EventControllerFocus, EventControllerKey, GestureClick,
    GestureDrag, Label, Orientation, Picture, Scale, Separator, SpinButton, StringList, Window,
};

use russet_ui_core::{ActiveDialogState, ControlValue, DialogControl, DialogKind};

use super::{close_about_window_safe, with_linux_app};

const SPLASH_JPG: &[u8] = include_bytes!("../../assets/russet_splash.jpg");
const TOUR_JPG: &[u8] = include_bytes!("../../assets/russet_tour.jpg");
const ICON_PNG: &[u8] = include_bytes!("../../assets/russet_icon_256.png");

pub struct GtkDialogHandle {
    pub window: Window,
    pub interactive_areas: Vec<DrawingArea>,
}

/// Builds the native movable borderless startup splash card (shown until app is ready,
/// then smoothly faded out; clicking or pressing `Esc` accelerates fade-out without quitting).
pub fn build_gtk_splash_window(gpu_summary: &str) -> (Window, Rc<Cell<bool>>) {
    let win = Window::builder()
        .title("Russet")
        .decorated(false)
        .resizable(false)
        .modal(false)
        .default_width(620)
        .default_height(460)
        .build();
    win.add_css_class("russet-about-card");

    let root = GtkBox::new(Orientation::Vertical, 8);
    root.set_margin_top(16);
    root.set_margin_bottom(14);
    root.set_margin_start(18);
    root.set_margin_end(18);

    let bytes = gtk4::glib::Bytes::from_static(SPLASH_JPG);
    if let Ok(tex) = gdk::Texture::from_bytes(&bytes) {
        let pic = Picture::for_paintable(&tex);
        pic.set_size_request(600, 338);
        pic.set_can_shrink(true);
        root.append(&pic);
    }

    let brand_row = GtkBox::new(Orientation::Horizontal, 10);
    let icon_bytes = gtk4::glib::Bytes::from_static(ICON_PNG);
    if let Ok(icon_tex) = gdk::Texture::from_bytes(&icon_bytes) {
        let icon_pic = Picture::for_paintable(&icon_tex);
        icon_pic.set_size_request(36, 36);
        icon_pic.set_can_shrink(true);
        brand_row.append(&icon_pic);
    }
    let title = Label::new(Some("Russet  ·  Photato on Rust"));
    title.set_halign(Align::Start);
    title.add_css_class("title-2");
    brand_row.append(&title);
    root.append(&brand_row);

    let ver = Label::new(Some(&format!(
        "Version {}  |  Native Linux GTK4/libadwaita + {}  |  718 PS 27.2.0 Commands",
        env!("CARGO_PKG_VERSION"),
        gpu_summary
    )));
    ver.set_halign(Align::Start);
    ver.add_css_class("dim-label");
    root.append(&ver);

    let hint = Label::new(Some("Starting pure-Rust GPU workspace..."));
    hint.set_halign(Align::Start);
    hint.add_css_class("caption");
    root.append(&hint);

    win.set_child(Some(&root));

    let dismiss_now = Rc::new(Cell::new(false));

    let key_ctrl = EventControllerKey::new();
    let dn_key = dismiss_now.clone();
    key_ctrl.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            dn_key.set(true);
            return gtk4::glib::Propagation::Stop;
        }
        gtk4::glib::Propagation::Proceed
    });
    win.add_controller(key_ctrl);

    let dragged = Rc::new(Cell::new(false));
    let drag = GestureDrag::new();
    let d_begin = dragged.clone();
    drag.connect_drag_begin(move |_, _, _| {
        d_begin.set(false);
    });
    let d_upd = dragged.clone();
    let win_move = win.clone();
    drag.connect_drag_update(move |g, ox, oy| {
        if !d_upd.get() && ox.hypot(oy) >= 3.0 {
            d_upd.set(true);
            if let (Some(surface), Some(dev)) = (win_move.surface(), g.device()) {
                if let Ok(toplevel) = surface.downcast::<gdk::Toplevel>() {
                    let (sx, sy) = g.start_point().unwrap_or((0.0, 0.0));
                    toplevel.begin_move(&dev, 1, sx, sy, g.current_event_time());
                }
            }
        }
    });
    win.add_controller(drag);

    let click = GestureClick::new();
    let d_clk = dragged.clone();
    let dn_clk = dismiss_now.clone();
    click.connect_released(move |_, _, _, _| {
        if !d_clk.get() {
            dn_clk.set(true);
        }
    });
    win.add_controller(click);

    win.set_opacity(1.0);
    win.present();
    (win, dismiss_now)
}

/// Builds the native movable borderless `About Russet` Spectrum card.
pub fn build_gtk_about_window(parent: &impl IsA<Window>, gpu_summary: &str) -> Window {
    let win = Window::builder()
        .title("About Russet")
        .decorated(false)
        .resizable(false)
        .modal(false)
        .default_width(620)
        .default_height(460)
        .transient_for(parent)
        .build();
    win.add_css_class("russet-about-card");

    let root = GtkBox::new(Orientation::Vertical, 8);
    root.set_margin_top(16);
    root.set_margin_bottom(14);
    root.set_margin_start(18);
    root.set_margin_end(18);

    // Embedded Photato Man artwork
    let bytes = gtk4::glib::Bytes::from_static(SPLASH_JPG);
    if let Ok(tex) = gdk::Texture::from_bytes(&bytes) {
        let pic = Picture::for_paintable(&tex);
        pic.set_size_request(600, 338);
        pic.set_can_shrink(true);
        root.append(&pic);
    }

    let brand_row = GtkBox::new(Orientation::Horizontal, 10);
    let icon_bytes = gtk4::glib::Bytes::from_static(ICON_PNG);
    if let Ok(icon_tex) = gdk::Texture::from_bytes(&icon_bytes) {
        let icon_pic = Picture::for_paintable(&icon_tex);
        icon_pic.set_size_request(36, 36);
        icon_pic.set_can_shrink(true);
        brand_row.append(&icon_pic);
    }
    let title = Label::new(Some("Russet  ·  Photato on Rust"));
    title.set_halign(Align::Start);
    title.add_css_class("title-2");
    brand_row.append(&title);
    root.append(&brand_row);

    let ver = Label::new(Some(&format!(
        "Version {}  |  Native Linux GTK4/libadwaita + {}  |  718 PS 27.2.0 Commands",
        env!("CARGO_PKG_VERSION"),
        gpu_summary
    )));
    ver.set_halign(Align::Start);
    ver.add_css_class("dim-label");
    root.append(&ver);

    let hint = Label::new(Some(
        "Drag anywhere to move  |  Click anywhere or press Esc to close",
    ));
    hint.set_halign(Align::Start);
    hint.add_css_class("caption");
    root.append(&hint);

    win.set_child(Some(&root));

    // Esc closes
    let key_ctrl = EventControllerKey::new();
    key_ctrl.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            close_about_window_safe();
            return gtk4::glib::Propagation::Stop;
        }
        gtk4::glib::Propagation::Proceed
    });
    win.add_controller(key_ctrl);

    // Focus-out closes
    let focus_ctrl = EventControllerFocus::new();
    focus_ctrl.connect_leave(move |_| {
        close_about_window_safe();
    });
    win.add_controller(focus_ctrl);

    // Drag >= 3px moves window natively; plain click closes!
    let dragged = Rc::new(Cell::new(false));
    let drag = GestureDrag::new();
    let d_begin = dragged.clone();
    drag.connect_drag_begin(move |_, _, _| {
        d_begin.set(false);
    });
    let d_upd = dragged.clone();
    let win_move = win.clone();
    drag.connect_drag_update(move |g, ox, oy| {
        if !d_upd.get() && ox.hypot(oy) >= 3.0 {
            d_upd.set(true);
            if let (Some(surface), Some(dev)) = (win_move.surface(), g.device()) {
                if let Ok(toplevel) = surface.downcast::<gdk::Toplevel>() {
                    let (sx, sy) = g.start_point().unwrap_or((0.0, 0.0));
                    toplevel.begin_move(&dev, 1, sx, sy, g.current_event_time());
                }
            }
        }
    });
    win.add_controller(drag);

    let click = GestureClick::new();
    let d_clk = dragged.clone();
    click.connect_released(move |_, _, _, _| {
        if !d_clk.get() {
            close_about_window_safe();
        }
    });
    win.add_controller(click);

    win.present();
    win
}

/// Builds a native movable modeless GTK4 `Window` for ANY `ActiveDialogState` (all 80 dialogs).
pub fn build_gtk_dialog_window(
    parent: &impl IsA<Window>,
    dlg: &ActiveDialogState,
) -> GtkDialogHandle {
    let win = Window::builder()
        .title(dlg.spec.title)
        .modal(false)
        .resizable(true)
        .default_width((dlg.spec.width as i32).max(360))
        .transient_for(parent)
        .build();
    win.add_css_class("russet-dialog");

    let root = GtkBox::new(Orientation::Vertical, 8);
    root.set_margin_top(12);
    root.set_margin_bottom(12);
    root.set_margin_start(14);
    root.set_margin_end(14);

    if dlg.spec.kind == DialogKind::WelcomeTour {
        let bytes = gtk4::glib::Bytes::from_static(TOUR_JPG);
        if let Ok(tex) = gdk::Texture::from_bytes(&bytes) {
            let pic = Picture::for_paintable(&tex);
            pic.set_size_request(560, 210);
            pic.set_can_shrink(true);
            root.append(&pic);
        }
    }

    let mut interactive_areas: Vec<DrawingArea> = Vec::new();

    for ctrl in &dlg.spec.controls {
        match ctrl {
            DialogControl::InteractiveCanvas {
                kind,
                width: cw,
                height: ch,
                ..
            } => {
                let da = DrawingArea::new();
                da.set_content_width(*cw as i32);
                da.set_content_height(*ch as i32);
                da.set_halign(Align::Center);
                let kind_val = *kind;
                da.set_draw_func(move |_, cr, w, h| {
                    let iw = w.max(16) as u32;
                    let ih = h.max(16) as u32;
                    let pixels = with_linux_app(|app| {
                        app.session
                            .active_dialog
                            .as_ref()
                            .map(|d| d.render_interactive_canvas(kind_val, iw, ih))
                    })
                    .flatten();
                    if let Some(rgba) = pixels {
                        let mut bgra = vec![0u8; rgba.len()];
                        for (dst, src) in bgra.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
                            dst[0] = src[2];
                            dst[1] = src[1];
                            dst[2] = src[0];
                            dst[3] = 255;
                        }
                        if let Ok(img) = cairo::ImageSurface::create_for_data(
                            bgra,
                            cairo::Format::ARgb32,
                            iw as i32,
                            ih as i32,
                            (iw * 4) as i32,
                        ) {
                            let _ = cr.set_source_surface(&img, 0.0, 0.0);
                            let _ = cr.paint();
                        }
                    }
                });

                let start_pt = Rc::new(Cell::new((0.0_f64, 0.0_f64)));
                let drag = GestureDrag::new();
                let da_b = da.clone();
                let sp_b = start_pt.clone();
                drag.connect_drag_begin(move |_, x, y| {
                    sp_b.set((x, y));
                    let w = da_b.width().max(16) as u32;
                    let h = da_b.height().max(16) as u32;
                    with_linux_app(|app| {
                        let hints = app
                            .session
                            .dialog_canvas_pointer(kind_val, 0, x as f32, y as f32, w, h);
                        app.apply_hints(hints);
                    });
                    da_b.queue_draw();
                });
                let da_u = da.clone();
                let sp_u = start_pt.clone();
                drag.connect_drag_update(move |_, ox, oy| {
                    let (sx, sy) = sp_u.get();
                    let w = da_u.width().max(16) as u32;
                    let h = da_u.height().max(16) as u32;
                    with_linux_app(|app| {
                        let hints = app.session.dialog_canvas_pointer(
                            kind_val,
                            1,
                            (sx + ox) as f32,
                            (sy + oy) as f32,
                            w,
                            h,
                        );
                        app.apply_hints(hints);
                    });
                    da_u.queue_draw();
                });
                let da_e = da.clone();
                let sp_e = start_pt.clone();
                drag.connect_drag_end(move |_, ox, oy| {
                    let (sx, sy) = sp_e.get();
                    let w = da_e.width().max(16) as u32;
                    let h = da_e.height().max(16) as u32;
                    with_linux_app(|app| {
                        let hints = app.session.dialog_canvas_pointer(
                            kind_val,
                            2,
                            (sx + ox) as f32,
                            (sy + oy) as f32,
                            w,
                            h,
                        );
                        app.apply_hints(hints);
                    });
                    da_e.queue_draw();
                });
                da.add_controller(drag);

                let rclick = GestureClick::new();
                rclick.set_button(3);
                let da_r = da.clone();
                rclick.connect_pressed(move |_, _, x, y| {
                    let w = da_r.width().max(16) as u32;
                    let h = da_r.height().max(16) as u32;
                    with_linux_app(|app| {
                        let hints = app
                            .session
                            .dialog_canvas_pointer(kind_val, 3, x as f32, y as f32, w, h);
                        app.apply_hints(hints);
                    });
                    da_r.queue_draw();
                });
                da.add_controller(rclick);

                root.append(&da);
                interactive_areas.push(da);
            }
            DialogControl::Slider {
                key,
                label,
                min,
                max,
                default,
                unit,
                decimals,
            } => {
                let row = GtkBox::new(Orientation::Horizontal, 8);
                let lbl = Label::new(Some(label));
                lbl.set_width_chars(16);
                lbl.set_halign(Align::Start);

                let cur = dlg.float(key, *default);
                let adj = Adjustment::new(cur, *min, *max, 0.1, 1.0, 0.0);
                let scale = Scale::new(Orientation::Horizontal, Some(&adj));
                scale.set_hexpand(true);
                scale.set_draw_value(false);

                let val_lbl = Label::new(Some(
                    format!("{:.*} {}", *decimals as usize, cur, unit).trim(),
                ));
                val_lbl.set_width_chars(9);
                val_lbl.set_halign(Align::End);

                let key_s = (*key).to_string();
                let unit_s = *unit;
                let dec = *decimals as usize;
                let val_lbl_c = val_lbl.clone();
                scale.connect_value_changed(move |sc| {
                    let v = sc.value();
                    val_lbl_c.set_text(format!("{:.*} {}", dec, v, unit_s).trim());
                    with_linux_app(|app| {
                        let hints = app.session.set_dialog_value(&key_s, ControlValue::Float(v));
                        if let Some(d) = app.active_dialog.as_ref() {
                            for da in &d.interactive_areas {
                                da.queue_draw();
                            }
                        }
                        app.apply_hints(hints);
                    });
                });

                row.append(&lbl);
                row.append(&scale);
                row.append(&val_lbl);
                root.append(&row);
            }
            DialogControl::IntField {
                key,
                label,
                min,
                max,
                default,
                unit,
            } => {
                let row = GtkBox::new(Orientation::Horizontal, 8);
                let lbl = Label::new(Some(&format!("{label} ({unit})")));
                lbl.set_width_chars(18);
                lbl.set_halign(Align::Start);

                let cur = dlg.int(key, *default) as f64;
                let adj = Adjustment::new(cur, *min as f64, *max as f64, 1.0, 10.0, 0.0);
                let spin = SpinButton::new(Some(&adj), 1.0, 0);
                spin.set_hexpand(true);
                let key_s = (*key).to_string();
                spin.connect_value_changed(move |sp| {
                    let v = sp.value().round() as i64;
                    with_linux_app(|app| {
                        let hints = app.session.set_dialog_value(&key_s, ControlValue::Int(v));
                        if let Some(d) = app.active_dialog.as_ref() {
                            for da in &d.interactive_areas {
                                da.queue_draw();
                            }
                        }
                        app.apply_hints(hints);
                    });
                });
                row.append(&lbl);
                row.append(&spin);
                root.append(&row);
            }
            DialogControl::Toggle {
                key,
                label,
                default,
            } => {
                let cb = CheckButton::with_label(label);
                cb.set_active(dlg.bool(key, *default));
                let key_s = (*key).to_string();
                cb.connect_toggled(move |b| {
                    let on = b.is_active();
                    with_linux_app(|app| {
                        let hints = app.session.set_dialog_value(&key_s, ControlValue::Bool(on));
                        app.apply_hints(hints);
                    });
                });
                root.append(&cb);
            }
            DialogControl::Dropdown {
                key,
                label,
                options,
                default,
            } => {
                let row = GtkBox::new(Orientation::Horizontal, 8);
                let lbl = Label::new(Some(label));
                lbl.set_width_chars(16);
                lbl.set_halign(Align::Start);

                let list = StringList::new(options);
                let dd = DropDown::new(Some(list), gtk4::Expression::NONE);
                dd.set_selected(dlg.choice(key, *default) as u32);
                dd.set_hexpand(true);
                let key_s = (*key).to_string();
                dd.connect_selected_notify(move |d| {
                    let sel = d.selected() as usize;
                    with_linux_app(|app| {
                        let hints = app
                            .session
                            .set_dialog_value(&key_s, ControlValue::Choice(sel));
                        if let Some(d) = app.active_dialog.as_ref() {
                            for da in &d.interactive_areas {
                                da.queue_draw();
                            }
                        }
                        app.apply_hints(hints);
                    });
                });
                row.append(&lbl);
                row.append(&dd);
                root.append(&row);
            }
            DialogControl::TextField {
                key,
                label,
                default,
            } => {
                let row = GtkBox::new(Orientation::Horizontal, 8);
                let lbl = Label::new(Some(label));
                lbl.set_width_chars(16);
                lbl.set_halign(Align::Start);

                let entry = Entry::new();
                entry.set_text(&dlg.text(key, default));
                entry.set_hexpand(true);
                let key_s = (*key).to_string();
                entry.connect_changed(move |e| {
                    let txt = e.text().to_string();
                    with_linux_app(|app| {
                        let hints = app
                            .session
                            .set_dialog_value(&key_s, ControlValue::Text(txt));
                        app.apply_hints(hints);
                    });
                });
                row.append(&lbl);
                row.append(&entry);
                root.append(&row);
            }
            DialogControl::ColorRgb {
                key,
                label,
                default,
            } => {
                let row = GtkBox::new(Orientation::Horizontal, 8);
                let lbl = Label::new(Some(label));
                lbl.set_width_chars(16);
                lbl.set_halign(Align::Start);

                let rgb = dlg.rgb(key, *default);
                let dialog = ColorDialog::new();
                let btn = ColorDialogButton::new(Some(dialog));
                btn.set_rgba(&gdk::RGBA::new(
                    rgb[0] as f32 / 255.0,
                    rgb[1] as f32 / 255.0,
                    rgb[2] as f32 / 255.0,
                    1.0,
                ));
                let key_s = (*key).to_string();
                btn.connect_rgba_notify(move |b| {
                    let c = b.rgba();
                    let rgb = [
                        (c.red().clamp(0.0, 1.0) * 255.0).round() as u8,
                        (c.green().clamp(0.0, 1.0) * 255.0).round() as u8,
                        (c.blue().clamp(0.0, 1.0) * 255.0).round() as u8,
                    ];
                    with_linux_app(|app| {
                        let hints = app.session.set_dialog_value(&key_s, ControlValue::Rgb(rgb));
                        if let Some(d) = app.active_dialog.as_ref() {
                            for da in &d.interactive_areas {
                                da.queue_draw();
                            }
                        }
                        app.apply_hints(hints);
                    });
                });
                row.append(&lbl);
                row.append(&btn);
                root.append(&row);
            }
            DialogControl::InfoText { text } => {
                let lbl = Label::new(Some(text));
                lbl.set_halign(Align::Start);
                lbl.add_css_class("dim-label");
                root.append(&lbl);
            }
            DialogControl::Separator => {
                root.append(&Separator::new(Orientation::Horizontal));
            }
        }
    }

    root.append(&Separator::new(Orientation::Horizontal));

    let footer = GtkBox::new(Orientation::Horizontal, 8);
    if dlg.spec.previewable {
        let pv = CheckButton::with_label("Preview");
        pv.set_active(dlg.preview_enabled);
        pv.connect_toggled(move |b| {
            let on = b.is_active();
            with_linux_app(|app| {
                let hints = app.session.set_dialog_preview(on);
                app.apply_hints(hints);
            });
        });
        footer.append(&pv);
    }

    let spacer = GtkBox::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    footer.append(&spacer);

    let cancel_btn = Button::with_label("Cancel");
    cancel_btn.connect_clicked(move |_| {
        with_linux_app(|app| {
            let hints = app.session.cancel_dialog();
            app.close_dialog_window();
            app.apply_hints(hints);
        });
    });
    footer.append(&cancel_btn);

    let ok_btn = Button::with_label(dlg.spec.ok_label);
    ok_btn.add_css_class("suggested-action");
    ok_btn.connect_clicked(move |_| {
        with_linux_app(|app| {
            let hints = app.session.commit_dialog();
            app.close_dialog_window();
            app.apply_hints(hints);
        });
    });
    footer.append(&ok_btn);

    root.append(&footer);
    win.set_child(Some(&root));

    // Close button cancels cleanly
    win.connect_close_request(move |_| {
        with_linux_app(|app| {
            let hints = app.session.cancel_dialog();
            app.active_dialog = None;
            app.apply_hints(hints);
        });
        gtk4::glib::Propagation::Proceed
    });

    // Esc cancels, Enter commits
    let key_ctrl = EventControllerKey::new();
    key_ctrl.connect_key_pressed(move |_, key, _, _| match key {
        gdk::Key::Escape => {
            with_linux_app(|app| {
                let hints = app.session.cancel_dialog();
                app.close_dialog_window();
                app.apply_hints(hints);
            });
            gtk4::glib::Propagation::Stop
        }
        gdk::Key::Return | gdk::Key::KP_Enter => {
            with_linux_app(|app| {
                let hints = app.session.commit_dialog();
                app.close_dialog_window();
                app.apply_hints(hints);
            });
            gtk4::glib::Propagation::Stop
        }
        _ => gtk4::glib::Propagation::Proceed,
    });
    win.add_controller(key_ctrl);

    win.present();
    GtkDialogHandle {
        window: win,
        interactive_areas,
    }
}
