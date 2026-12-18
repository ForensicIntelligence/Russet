//! Native Linux GTK4/libadwaita Photoshop 2026 Home Screen (with live file drag-and-drop)
//! AND 8-tab `New Document` window (with 4-column preset tiles and full `PRESET DETAILS` sidebar).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::gdk;
use gtk4::gio;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, ColorDialog, ColorDialogButton, DrawingArea,
    DropDown, DropTarget, Entry, EventControllerKey, Expander, GestureClick, Label, Orientation,
    ScrolledWindow, Separator, StringList, Window,
};

use russet_ui_core::{
    format_dim, BackgroundChoice, BitDepthChoice, ColorModeChoice, ColorProfileChoice,
    DimensionUnit, NewDocCategory, NewDocDraft, NewDocPreset, PixelAspectRatioChoice,
    ResolutionUnit,
};

use super::with_linux_app;

/// Builds the native GTK4 Photoshop 2026 Home Screen with drag-and-drop file opening.
pub fn build_gtk_home_screen() -> GtkBox {
    let outer = GtkBox::new(Orientation::Vertical, 0);
    outer.add_css_class("russet-home-bg");
    outer.set_hexpand(true);
    outer.set_vexpand(true);

    // Top Header Bar (#262626) with blue "Ru" monogram on left & search icon on right
    let header = GtkBox::new(Orientation::Horizontal, 8);
    header.add_css_class("russet-home-header");
    header.set_size_request(-1, 44);
    header.set_margin_start(12);
    header.set_margin_end(12);

    let badge = Button::with_label("Ru");
    badge.add_css_class("russet-home-badge");
    badge.set_valign(Align::Center);
    badge.set_tooltip_text(Some("Return to Editor Workspace"));
    badge.connect_clicked(|_| {
        with_linux_app(|st| {
            if !st.session.tabs.is_empty() {
                st.session.set_home_visible(false);
                st.refresh_chrome();
                st.invalidate_all_canvases();
            }
        });
    });
    header.append(&badge);

    let spacer = GtkBox::new(Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    header.append(&spacer);

    let search_btn = Button::from_icon_name("system-search-symbolic");
    search_btn.add_css_class("flat");
    search_btn.set_valign(Align::Center);
    search_btn.set_tooltip_text(Some("Search Commands"));
    search_btn.connect_clicked(|_| {
        with_linux_app(|st| {
            let (out, hints) = st.session.execute_command("ps.edit.search");
            st.handle_command_outcome(out, hints);
        });
    });
    header.append(&search_btn);
    outer.append(&header);

    // Body: Left sidebar + Right welcome drop zone
    let body = GtkBox::new(Orientation::Horizontal, 0);
    body.set_hexpand(true);
    body.set_vexpand(true);

    // Left Sidebar (#1C1C1C)
    let sidebar = GtkBox::new(Orientation::Vertical, 8);
    sidebar.add_css_class("russet-home-sidebar");
    sidebar.set_size_request(176, -1);
    sidebar.set_margin_top(24);
    sidebar.set_margin_start(14);
    sidebar.set_margin_end(14);

    let new_btn = Button::with_label("New file");
    new_btn.add_css_class("suggested-action");
    new_btn.add_css_class("pill");
    new_btn.set_halign(Align::Start);
    new_btn.connect_clicked(|_| {
        with_linux_app(|st| st.open_new_document_window());
    });
    sidebar.append(&new_btn);

    let open_btn = Button::with_label("Open");
    open_btn.add_css_class("flat");
    open_btn.set_halign(Align::Start);
    open_btn.connect_clicked(|_| {
        with_linux_app(|st| st.run_open_dialog());
    });
    sidebar.append(&open_btn);

    let div = Separator::new(Orientation::Horizontal);
    div.set_margin_top(8);
    div.set_margin_bottom(8);
    sidebar.append(&div);

    let home_row = GtkBox::new(Orientation::Horizontal, 8);
    let indicator = GtkBox::new(Orientation::Vertical, 0);
    indicator.set_size_request(3, 18);
    indicator.add_css_class("russet-home-indicator");
    home_row.append(&indicator);
    let home_lbl = Label::new(Some("Home"));
    home_lbl.add_css_class("heading");
    home_row.append(&home_lbl);
    sidebar.append(&home_row);

    body.append(&sidebar);

    // Right Main Content Area
    let main_col = GtkBox::new(Orientation::Vertical, 18);
    main_col.set_hexpand(true);
    main_col.set_vexpand(true);
    main_col.set_margin_top(42);
    main_col.set_margin_start(48);
    main_col.set_margin_end(48);

    let title = Label::new(Some("Welcome to Russet"));
    title.add_css_class("title-1");
    title.set_halign(Align::Center);
    main_col.append(&title);

    // Large centered dashed drop zone matching Photoshop 2026
    let dz_box = GtkBox::new(Orientation::Vertical, 10);
    dz_box.add_css_class("russet-home-dropzone");
    dz_box.set_size_request(-1, 260);
    dz_box.set_hexpand(true);
    dz_box.set_valign(Align::Start);

    let dz_icon = DrawingArea::new();
    dz_icon.set_content_width(72);
    dz_icon.set_content_height(76);
    dz_icon.set_halign(Align::Center);
    dz_icon.set_margin_top(52);
    dz_icon.set_draw_func(|_, cr, w, h| {
        let cx = w as f64 * 0.5;
        let cy = h as f64 * 0.42;
        cr.set_source_rgba(0.64, 0.64, 0.64, 1.0);
        cr.set_line_width(1.6);
        // Back stacked card edges
        cr.move_to(cx - 22.0, cy - 22.0);
        cr.line_to(cx + 22.0, cy - 22.0);
        cr.move_to(cx - 16.0, cy - 28.0);
        cr.line_to(cx + 16.0, cy - 28.0);
        let _ = cr.stroke();
        // Front photo frame
        cr.rectangle(cx - 30.0, cy - 16.0, 60.0, 40.0);
        let _ = cr.stroke();
        // Sun + mountain
        cr.arc(cx + 12.0, cy - 5.0, 4.5, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
        cr.move_to(cx - 29.0, cy + 18.0);
        cr.line_to(cx - 10.0, cy);
        cr.line_to(cx + 3.0, cy + 13.0);
        cr.line_to(cx + 12.0, cy + 5.0);
        cr.line_to(cx + 29.0, cy + 20.0);
        let _ = cr.stroke();
        // Down arrow
        cr.move_to(cx, cy + 16.0);
        cr.line_to(cx, cy + 36.0);
        cr.move_to(cx - 6.0, cy + 30.0);
        cr.line_to(cx, cy + 36.0);
        cr.line_to(cx + 6.0, cy + 30.0);
        let _ = cr.stroke();
    });
    dz_box.append(&dz_icon);

    let dz_title = Label::new(Some("Drag and drop a file"));
    dz_title.add_css_class("heading");
    dz_title.set_halign(Align::Center);
    dz_box.append(&dz_title);

    let dz_sub = Label::new(None);
    dz_sub.set_markup(
        "Or <span foreground=\"#388FFA\"><b>select one</b></span> from your computer to get started.",
    );
    dz_sub.set_halign(Align::Center);
    dz_sub.set_margin_bottom(48);
    dz_box.append(&dz_sub);

    // Click anywhere inside drop zone opens native file chooser
    let dz_click = GestureClick::new();
    dz_click.connect_released(|_, _, _, _| {
        with_linux_app(|st| st.run_open_dialog());
    });
    dz_box.add_controller(dz_click);

    // Real GTK4 file drag-and-drop
    let drop_target = DropTarget::new(gio::File::static_type(), gdk::DragAction::COPY);
    drop_target.connect_drop(|_, val, _, _| {
        if let Ok(file) = val.get::<gio::File>() {
            if let Some(path) = file.path() {
                with_linux_app(|st| {
                    let _ = st.session.open_file(&path);
                    st.sync_floating_windows();
                    st.refresh_chrome();
                    st.invalidate_all_canvases();
                });
                return true;
            }
        }
        false
    });
    dz_box.add_controller(drop_target);

    main_col.append(&dz_box);
    body.append(&main_col);
    outer.append(&body);
    outer
}

/// Builds the native GTK4 8-tab Photoshop 2026 `New Document` dialog.
pub fn build_gtk_new_doc_window(parent: &impl IsA<Window>, default_name: String) -> Window {
    let win = Window::builder()
        .title("New Document")
        .modal(false)
        .resizable(false)
        .default_width(960)
        .default_height(640)
        .transient_for(parent)
        .build();
    win.add_css_class("russet-dialog");

    let root = GtkBox::new(Orientation::Vertical, 0);

    let category = Rc::new(Cell::new(NewDocCategory::Recent));
    let draft = Rc::new(RefCell::new(NewDocDraft {
        name: default_name.clone(),
        ..Default::default()
    }));
    let presets_state: Rc<RefCell<Vec<NewDocPreset>>> = Rc::new(RefCell::new(Vec::new()));

    // ── Top 8-Tab Category Bar ──────────────────────────────────────────────────────────────
    let tab_bar = GtkBox::new(Orientation::Horizontal, 6);
    tab_bar.add_css_class("russet-home-header");
    tab_bar.set_margin_start(12);
    tab_bar.set_margin_end(12);
    tab_bar.set_margin_top(6);
    tab_bar.set_margin_bottom(6);

    let mut tab_btns: Vec<(NewDocCategory, Button)> = Vec::new();
    for &cat in NewDocCategory::ALL {
        let lbl = if cat == NewDocCategory::Recent {
            format!("◷ {}", cat.label())
        } else {
            cat.label().to_string()
        };
        let b = Button::with_label(&lbl);
        b.add_css_class("flat");
        if cat == NewDocCategory::Recent {
            b.add_css_class("russet-newdoc-tab-active");
        }
        tab_bar.append(&b);
        tab_btns.push((cat, b));
    }
    let tab_btns = Rc::new(tab_btns);
    root.append(&tab_bar);
    root.append(&Separator::new(Orientation::Horizontal));

    // ── Body Split: Left Preset Grid + Right PRESET DETAILS ─────────────────────────────────
    let body = GtkBox::new(Orientation::Horizontal, 0);
    body.set_vexpand(true);

    // Left pane
    let left_col = GtkBox::new(Orientation::Vertical, 8);
    left_col.set_size_request(636, -1);
    left_col.set_hexpand(true);
    left_col.set_vexpand(true);

    let header_lbl = Label::new(Some("YOUR RECENT ITEMS (0)"));
    header_lbl.set_halign(Align::Start);
    header_lbl.add_css_class("dim-label");
    header_lbl.set_margin_top(10);
    header_lbl.set_margin_start(16);
    left_col.append(&header_lbl);

    let grid_area = DrawingArea::new();
    grid_area.set_content_width(612);
    grid_area.set_content_height(480);

    let p_draw = presets_state.clone();
    let d_draw = draft.clone();
    grid_area.set_draw_func(move |_, cr, w, h| {
        cr.set_source_rgb(0.118, 0.118, 0.118);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();

        let presets = p_draw.borrow();
        let sel_id = d_draw.borrow().selected_preset_id.clone();

        let cols = 4usize;
        let tw = 140.0;
        let th = 134.0;
        let gap = 10.0;
        let pad_x = 14.0;
        let pad_y = 6.0;

        for (idx, p) in presets.iter().enumerate() {
            let col = idx % cols;
            let row = idx / cols;
            let tx = pad_x + col as f64 * (tw + gap);
            let ty = pad_y + row as f64 * (th + gap);
            let is_sel = p.id == sel_id;

            if is_sel {
                cr.set_source_rgb(0.145, 0.157, 0.176);
                cr.rectangle(tx, ty, tw, th);
                let _ = cr.fill();
                cr.set_source_rgb(0.149, 0.502, 0.922);
                cr.set_line_width(2.0);
                cr.rectangle(tx + 1.0, ty + 1.0, tw - 2.0, th - 2.0);
                let _ = cr.stroke();
            }

            let icx = tx + tw * 0.5;
            let icy = ty + 46.0;
            cr.set_source_rgb(0.68, 0.68, 0.68);
            cr.set_line_width(1.4);

            if p.is_clipboard {
                let bw = 44.0;
                let bh = 54.0;
                cr.rectangle(icx - bw * 0.5, icy - bh * 0.5 + 3.0, bw, bh);
                let _ = cr.stroke();
                cr.rectangle(icx - 10.0, icy - bh * 0.5 - 1.0, 20.0, 7.0);
                let _ = cr.stroke();
            } else {
                let aspect = p.aspect_ratio();
                let (pw, ph) = if aspect >= 54.0 / 48.0 {
                    (54.0, (54.0 / aspect).clamp(22.0, 48.0))
                } else {
                    ((48.0 * aspect).clamp(24.0, 54.0), 48.0)
                };
                let px = icx - pw * 0.5;
                let py = icy - ph * 0.5 + 3.0;
                let fold = 10.0f64.min(pw * 0.3).min(ph * 0.3);

                // Top-left crosshair crop marks
                cr.move_to(px - 9.0, py);
                cr.line_to(px - 3.0, py);
                cr.move_to(px, py - 9.0);
                cr.line_to(px, py - 3.0);
                let _ = cr.stroke();

                // Folded-corner page
                cr.move_to(px, py);
                cr.line_to(px + pw - fold, py);
                cr.line_to(px + pw, py + fold);
                cr.line_to(px + pw, py + ph);
                cr.line_to(px, py + ph);
                cr.close_path();
                let _ = cr.stroke();
                cr.move_to(px + pw - fold, py);
                cr.line_to(px + pw - fold, py + fold);
                cr.line_to(px + pw, py + fold);
                let _ = cr.stroke();
            }

            cr.set_source_rgb(0.95, 0.95, 0.95);
            cr.set_font_size(11.5);
            if let Ok(ext) = cr.text_extents(&p.name) {
                cr.move_to(tx + (tw - ext.width()).max(4.0) * 0.5, ty + 102.0);
                let _ = cr.show_text(&p.name);
            }
            let sub = p.subtitle();
            cr.set_source_rgb(0.66, 0.66, 0.66);
            cr.set_font_size(9.5);
            if let Ok(ext) = cr.text_extents(&sub) {
                cr.move_to(tx + (tw - ext.width()).max(4.0) * 0.5, ty + 118.0);
                let _ = cr.show_text(&sub);
            }
        }
    });

    let scroll = ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_child(Some(&grid_area));
    left_col.append(&scroll);

    let filter_entry = Entry::new();
    filter_entry.set_placeholder_text(Some("Filter presets (e.g. 1080, A4, iPhone, 4K)..."));
    filter_entry.set_margin_start(14);
    filter_entry.set_margin_end(14);
    filter_entry.set_margin_bottom(10);
    left_col.append(&filter_entry);

    body.append(&left_col);
    body.append(&Separator::new(Orientation::Vertical));

    // ── Right PRESET DETAILS Panel ──────────────────────────────────────────────────────────
    let right_col = GtkBox::new(Orientation::Vertical, 8);
    right_col.set_size_request(320, -1);
    right_col.set_margin_top(12);
    right_col.set_margin_bottom(12);
    right_col.set_margin_start(16);
    right_col.set_margin_end(16);

    let pd_hdr = Label::new(Some("PRESET DETAILS"));
    pd_hdr.set_halign(Align::Start);
    pd_hdr.add_css_class("dim-label");
    right_col.append(&pd_hdr);

    let name_row = GtkBox::new(Orientation::Horizontal, 6);
    let name_entry = Entry::new();
    name_entry.set_text(&default_name);
    name_entry.set_hexpand(true);
    let save_preset_btn = Button::with_label("⇩");
    save_preset_btn.set_tooltip_text(Some("Save Preset to Saved tab"));
    name_row.append(&name_entry);
    name_row.append(&save_preset_btn);
    right_col.append(&name_row);

    // Width + Units
    let w_lbl = Label::new(Some("Width"));
    w_lbl.set_halign(Align::Start);
    right_col.append(&w_lbl);
    let w_row = GtkBox::new(Orientation::Horizontal, 6);
    let width_entry = Entry::new();
    width_entry.set_width_chars(8);
    let unit_dd = DropDown::new(
        Some(StringList::new(
            &DimensionUnit::ALL
                .iter()
                .map(|u| u.label())
                .collect::<Vec<_>>(),
        )),
        gtk4::Expression::NONE,
    );
    unit_dd.set_hexpand(true);
    w_row.append(&width_entry);
    w_row.append(&unit_dd);
    right_col.append(&w_row);

    // Height + Orientation + Artboards
    let h_lbl = Label::new(Some("Height / Orientation / Artboards"));
    h_lbl.set_halign(Align::Start);
    right_col.append(&h_lbl);
    let h_row = GtkBox::new(Orientation::Horizontal, 6);
    let height_entry = Entry::new();
    height_entry.set_width_chars(8);
    let portrait_btn = Button::with_label("▯");
    portrait_btn.set_tooltip_text(Some("Portrait"));
    let landscape_btn = Button::with_label("▭");
    landscape_btn.set_tooltip_text(Some("Landscape"));
    let artboards_chk = CheckButton::with_label("Artboards");
    h_row.append(&height_entry);
    h_row.append(&portrait_btn);
    h_row.append(&landscape_btn);
    h_row.append(&artboards_chk);
    right_col.append(&h_row);

    // Resolution + Unit
    let r_lbl = Label::new(Some("Resolution"));
    r_lbl.set_halign(Align::Start);
    right_col.append(&r_lbl);
    let r_row = GtkBox::new(Orientation::Horizontal, 6);
    let res_entry = Entry::new();
    res_entry.set_width_chars(8);
    let res_unit_dd = DropDown::new(
        Some(StringList::new(
            &ResolutionUnit::ALL
                .iter()
                .map(|r| r.label())
                .collect::<Vec<_>>(),
        )),
        gtk4::Expression::NONE,
    );
    res_unit_dd.set_hexpand(true);
    r_row.append(&res_entry);
    r_row.append(&res_unit_dd);
    right_col.append(&r_row);

    // Color Mode + Depth
    let m_lbl = Label::new(Some("Color Mode"));
    m_lbl.set_halign(Align::Start);
    right_col.append(&m_lbl);
    let m_row = GtkBox::new(Orientation::Horizontal, 6);
    let mode_dd = DropDown::new(
        Some(StringList::new(
            &ColorModeChoice::ALL
                .iter()
                .map(|m| m.label())
                .collect::<Vec<_>>(),
        )),
        gtk4::Expression::NONE,
    );
    mode_dd.set_hexpand(true);
    let depth_dd = DropDown::new(
        Some(StringList::new(
            &BitDepthChoice::ALL
                .iter()
                .map(|d| d.label())
                .collect::<Vec<_>>(),
        )),
        gtk4::Expression::NONE,
    );
    m_row.append(&mode_dd);
    m_row.append(&depth_dd);
    right_col.append(&m_row);

    // Background Contents + Color Swatch
    let bg_lbl = Label::new(Some("Background Contents"));
    bg_lbl.set_halign(Align::Start);
    right_col.append(&bg_lbl);
    let bg_row = GtkBox::new(Orientation::Horizontal, 6);
    let bg_dd = DropDown::new(
        Some(StringList::new(
            &BackgroundChoice::ALL
                .iter()
                .map(|b| b.label())
                .collect::<Vec<_>>(),
        )),
        gtk4::Expression::NONE,
    );
    bg_dd.set_hexpand(true);
    let bg_color_btn = ColorDialogButton::new(Some(ColorDialog::new()));
    bg_color_btn.set_rgba(&gdk::RGBA::new(1.0, 1.0, 1.0, 1.0));
    bg_row.append(&bg_dd);
    bg_row.append(&bg_color_btn);
    right_col.append(&bg_row);

    // Collapsible Advanced Options
    let adv_exp = Expander::new(Some("Advanced Options"));
    let adv_box = GtkBox::new(Orientation::Vertical, 6);
    let prof_dd = DropDown::new(
        Some(StringList::new(
            &ColorProfileChoice::ALL
                .iter()
                .map(|p| p.label())
                .collect::<Vec<_>>(),
        )),
        gtk4::Expression::NONE,
    );
    let par_dd = DropDown::new(
        Some(StringList::new(
            &PixelAspectRatioChoice::ALL
                .iter()
                .map(|p| p.label())
                .collect::<Vec<_>>(),
        )),
        gtk4::Expression::NONE,
    );
    adv_box.append(&Label::new(Some("Color Profile")));
    adv_box.append(&prof_dd);
    adv_box.append(&Label::new(Some("Pixel Aspect Ratio")));
    adv_box.append(&par_dd);
    adv_exp.set_child(Some(&adv_box));
    right_col.append(&adv_exp);

    let vsp = GtkBox::new(Orientation::Vertical, 0);
    vsp.set_vexpand(true);
    right_col.append(&vsp);

    // Bottom Close + Create buttons
    let footer = GtkBox::new(Orientation::Horizontal, 10);
    footer.set_halign(Align::End);
    let close_btn = Button::with_label("Close");
    close_btn.add_css_class("pill");
    let create_btn = Button::with_label("Create");
    create_btn.add_css_class("suggested-action");
    create_btn.add_css_class("pill");
    footer.append(&close_btn);
    footer.append(&create_btn);
    right_col.append(&footer);

    body.append(&right_col);
    root.append(&body);
    win.set_child(Some(&root));

    // Helper: push draft -> controls
    let push_controls = {
        let draft = draft.clone();
        let width_entry = width_entry.clone();
        let height_entry = height_entry.clone();
        let unit_dd = unit_dd.clone();
        let res_entry = res_entry.clone();
        let res_unit_dd = res_unit_dd.clone();
        let artboards_chk = artboards_chk.clone();
        let mode_dd = mode_dd.clone();
        let depth_dd = depth_dd.clone();
        let bg_dd = bg_dd.clone();
        let portrait_btn = portrait_btn.clone();
        let landscape_btn = landscape_btn.clone();
        Rc::new(move || {
            let d = draft.borrow();
            width_entry.set_text(&format_dim(d.width));
            height_entry.set_text(&format_dim(d.height));
            if let Some(i) = DimensionUnit::ALL.iter().position(|&u| u == d.unit) {
                unit_dd.set_selected(i as u32);
            }
            res_entry.set_text(&format_dim(d.resolution));
            if let Some(i) = ResolutionUnit::ALL.iter().position(|&r| r == d.res_unit) {
                res_unit_dd.set_selected(i as u32);
            }
            artboards_chk.set_active(d.artboards);
            if let Some(i) = ColorModeChoice::ALL.iter().position(|&m| m == d.color_mode) {
                mode_dd.set_selected(i as u32);
            }
            if let Some(i) = BitDepthChoice::ALL.iter().position(|&b| b == d.depth) {
                depth_dd.set_selected(i as u32);
            }
            if let Some(i) = BackgroundChoice::ALL
                .iter()
                .position(|&b| b == d.background)
            {
                bg_dd.set_selected(i as u32);
            }
            if d.is_landscape() {
                landscape_btn.add_css_class("suggested-action");
                portrait_btn.remove_css_class("suggested-action");
            } else {
                portrait_btn.add_css_class("suggested-action");
                landscape_btn.remove_css_class("suggested-action");
            }
        })
    };

    // Helper: pull controls -> draft
    let pull_controls = {
        let draft = draft.clone();
        let name_entry = name_entry.clone();
        let width_entry = width_entry.clone();
        let height_entry = height_entry.clone();
        let res_entry = res_entry.clone();
        let artboards_chk = artboards_chk.clone();
        let mode_dd = mode_dd.clone();
        let depth_dd = depth_dd.clone();
        let bg_dd = bg_dd.clone();
        let bg_color_btn = bg_color_btn.clone();
        let prof_dd = prof_dd.clone();
        let par_dd = par_dd.clone();
        Rc::new(move || {
            let mut d = draft.borrow_mut();
            d.name = name_entry.text().to_string();
            if let Ok(w) = width_entry.text().trim().parse::<f64>() {
                if w > 0.0 {
                    d.width = w;
                }
            }
            if let Ok(h) = height_entry.text().trim().parse::<f64>() {
                if h > 0.0 {
                    d.height = h;
                }
            }
            if let Ok(r) = res_entry.text().trim().parse::<f64>() {
                if r > 0.0 {
                    d.resolution = r;
                }
            }
            d.artboards = artboards_chk.is_active();
            if let Some(&m) = ColorModeChoice::ALL.get(mode_dd.selected() as usize) {
                d.color_mode = m;
            }
            if let Some(&b) = BitDepthChoice::ALL.get(depth_dd.selected() as usize) {
                d.depth = b;
            }
            if let Some(&bg) = BackgroundChoice::ALL.get(bg_dd.selected() as usize) {
                d.background = bg;
            }
            if let Some(&cp) = ColorProfileChoice::ALL.get(prof_dd.selected() as usize) {
                d.profile = cp;
            }
            if let Some(&par) = PixelAspectRatioChoice::ALL.get(par_dd.selected() as usize) {
                d.par = par;
            }
            let c = bg_color_btn.rgba();
            d.custom_bg = [
                (c.red() * 255.0).round().clamp(0.0, 255.0) as u8,
                (c.green() * 255.0).round().clamp(0.0, 255.0) as u8,
                (c.blue() * 255.0).round().clamp(0.0, 255.0) as u8,
            ];
        })
    };

    // Helper: reload grid
    let refresh_grid = {
        let category = category.clone();
        let presets_state = presets_state.clone();
        let header_lbl = header_lbl.clone();
        let grid_area = grid_area.clone();
        let filter_entry = filter_entry.clone();
        let tab_btns = tab_btns.clone();
        Rc::new(move || {
            let cat = category.get();
            let q = filter_entry.text().to_string();
            let list = with_linux_app(|st| st.session.new_doc_catalog.presets_for(cat, None, &q))
                .unwrap_or_default();
            let rows = list.len().div_ceil(4).max(1);
            grid_area.set_content_height((rows as i32 * 146 + 24).max(460));
            header_lbl.set_text(&cat.section_header(list.len()));
            *presets_state.borrow_mut() = list;
            grid_area.queue_draw();
            for (c, b) in tab_btns.iter() {
                if *c == cat {
                    b.add_css_class("russet-newdoc-tab-active");
                } else {
                    b.remove_css_class("russet-newdoc-tab-active");
                }
            }
        })
    };

    // Helper: commit create
    let commit_create = {
        let pull_controls = pull_controls.clone();
        let draft = draft.clone();
        let win = win.clone();
        Rc::new(move || {
            pull_controls();
            let d = draft.borrow().clone();
            with_linux_app(|st| {
                st.new_doc_window = None;
                let idx = st.session.create_document_from_draft(&d);
                let vw = st.main_canvas.width().max(640) as f32;
                let vh = st.main_canvas.height().max(480) as f32;
                st.session
                    .fit_tab_to_viewport(idx, russet_ui_core::Vec2::new(vw, vh));
                st.sync_floating_windows();
                st.refresh_chrome();
                st.invalidate_all_canvases();
            });
            win.close();
        })
    };

    // Wire category tabs
    for &(cat, ref btn) in tab_btns.iter() {
        let category = category.clone();
        let refresh_grid = refresh_grid.clone();
        btn.connect_clicked(move |_| {
            category.set(cat);
            refresh_grid();
        });
    }

    // Wire filter
    {
        let refresh_grid = refresh_grid.clone();
        filter_entry.connect_changed(move |_| refresh_grid());
    }

    // Wire grid single & double click
    {
        let click = GestureClick::new();
        let presets_state = presets_state.clone();
        let draft = draft.clone();
        let push_controls = push_controls.clone();
        let grid_area_c = grid_area.clone();
        let commit_create = commit_create.clone();
        click.connect_pressed(move |_, n_press, x, y| {
            let col = ((x - 14.0) / 150.0).floor() as isize;
            let row = ((y - 6.0) / 144.0).floor() as isize;
            if !(0..4).contains(&col) || row < 0 {
                return;
            }
            let idx = (row as usize) * 4 + (col as usize);
            let chosen = presets_state.borrow().get(idx).cloned();
            if let Some(p) = chosen {
                draft.borrow_mut().apply_preset(&p);
                push_controls();
                grid_area_c.queue_draw();
                if n_press >= 2 {
                    commit_create();
                }
            }
        });
        grid_area.add_controller(click);
    }

    // Wire orientation buttons
    {
        let pull = pull_controls.clone();
        let push = push_controls.clone();
        let d = draft.clone();
        portrait_btn.connect_clicked(move |_| {
            pull();
            d.borrow_mut().set_orientation(false);
            push();
        });
    }
    {
        let pull = pull_controls.clone();
        let push = push_controls.clone();
        let d = draft.clone();
        landscape_btn.connect_clicked(move |_| {
            pull();
            d.borrow_mut().set_orientation(true);
            push();
        });
    }

    // Wire unit conversion dropdowns
    {
        let pull = pull_controls.clone();
        let push = push_controls.clone();
        let d = draft.clone();
        unit_dd.connect_selected_notify(move |dd| {
            if let Some(&u) = DimensionUnit::ALL.get(dd.selected() as usize) {
                if d.borrow().unit != u {
                    pull();
                    d.borrow_mut().set_unit(u);
                    push();
                }
            }
        });
    }
    {
        let pull = pull_controls.clone();
        let push = push_controls.clone();
        let d = draft.clone();
        res_unit_dd.connect_selected_notify(move |dd| {
            if let Some(&ru) = ResolutionUnit::ALL.get(dd.selected() as usize) {
                if d.borrow().res_unit != ru {
                    pull();
                    d.borrow_mut().set_res_unit(ru);
                    push();
                }
            }
        });
    }

    // Wire Save Preset button
    {
        let pull = pull_controls.clone();
        let d = draft.clone();
        let category = category.clone();
        let refresh = refresh_grid.clone();
        save_preset_btn.connect_clicked(move |_| {
            pull();
            let preset = {
                let mut dr = d.borrow_mut();
                let p = dr.to_custom_preset(&dr.name, true);
                dr.selected_preset_id = p.id.clone();
                p
            };
            with_linux_app(|st| st.session.new_doc_catalog.save_custom(preset));
            category.set(NewDocCategory::Saved);
            refresh();
        });
    }

    // Wire Close + Create + Esc
    {
        let win_c = win.clone();
        close_btn.connect_clicked(move |_| {
            with_linux_app(|st| st.new_doc_window = None);
            win_c.close();
        });
    }
    {
        let cc = commit_create.clone();
        create_btn.connect_clicked(move |_| cc());
    }
    {
        let kc = EventControllerKey::new();
        let win_k = win.clone();
        let cc = commit_create.clone();
        kc.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                with_linux_app(|st| st.new_doc_window = None);
                win_k.close();
                return gtk4::glib::Propagation::Stop;
            }
            if key == gdk::Key::Return || key == gdk::Key::KP_Enter {
                cc();
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
        win.add_controller(kc);
    }

    push_controls();
    refresh_grid();
    win.present();
    win
}
