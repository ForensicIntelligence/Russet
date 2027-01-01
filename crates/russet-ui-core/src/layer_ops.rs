//! Complete Photoshop-calibrated non-destructive Layer Stack, Mask, Group, Smart Object,
//! Align/Distribute, Paste Special, Trim/Reveal, and Selection Grow/Similar operations
//! for `RussetSession` (Wave P1 parity with Photato & Photoshop 27.2.0).

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

use russet_core::{
    AdjustmentSpec, AffineTransform, ColorEncoding, Document, GradientDefinition, GradientFillSpec,
    GradientStyleKind, Layer, LayerContent, LayerId, Pixel, PixelDepth, SelectionMask,
    SmartObjectData, SmartObjectSource, Surface,
};
use russet_imaging::composite_document;

use crate::session::{DocTab, RussetSession};

/// Photoshop Layer Align target (`Layer > Align`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerAlignKind {
    TopEdges,
    VerticalCenters,
    BottomEdges,
    LeftEdges,
    HorizontalCenters,
    RightEdges,
}

/// Photoshop Layer Distribute target (`Layer > Distribute`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerDistributeKind {
    TopEdges,
    VerticalCenters,
    BottomEdges,
    LeftEdges,
    HorizontalCenters,
    RightEdges,
}

/// Photoshop Smart Object Stack Mode (`Layer > Smart Objects > Stack Mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartStackMode {
    Mean,
    Median,
    Minimum,
    Maximum,
    Range,
    Summation,
    Variance,
    StandardDeviation,
}

/// Compact badge metadata for rendering non-destructive layers in native OS Layers panels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerRowMeta {
    pub id: LayerId,
    pub depth: u8,
    pub is_group: bool,
    pub group_expanded: bool,
    pub clipped: bool,
    pub has_mask: bool,
    pub mask_enabled: bool,
    pub is_locked: bool,
    pub kind_tag: &'static str,
}

impl RussetSession {
    /// Returns visible layer rows in top-to-bottom Photoshop display order, respecting
    /// collapsed `LayerContent::Group` folders and computing nesting depth for indentation.
    pub fn visible_layer_rows(&self) -> Vec<LayerRowMeta> {
        let Some(tab) = self.active_tab_ref() else {
            return Vec::new();
        };
        let layers = &tab.doc.layers;
        let by_id = |id: LayerId| layers.iter().find(|l| l.id == id);

        let mut rows = Vec::with_capacity(layers.len());
        for layer in layers.iter().rev() {
            // Skip layers inside any collapsed ancestor group
            let mut hidden_by_collapsed = false;
            let mut depth: u8 = 0;
            let mut cur_parent = layer.parent_id;
            while let Some(pid) = cur_parent {
                if depth >= 16 {
                    break;
                }
                depth += 1;
                if let Some(p) = by_id(pid) {
                    if !p.group_expanded {
                        hidden_by_collapsed = true;
                        break;
                    }
                    cur_parent = p.parent_id;
                } else {
                    break;
                }
            }
            if hidden_by_collapsed {
                continue;
            }
            let (is_group, kind_tag) = match &layer.content {
                LayerContent::Group { .. } => (true, "Grp"),
                LayerContent::Adjustment(_) => (false, "Adj"),
                LayerContent::SmartObject(_) => (false, "SO"),
                LayerContent::Text(_) => (false, "T"),
                LayerContent::VectorShape(_) => (false, "Shp"),
                LayerContent::SolidFill(_) => (false, "Fill"),
                LayerContent::GradientFill(_) => (false, "Grad"),
                LayerContent::Raster(_) | LayerContent::PagedRaster(_) => (false, ""),
            };
            rows.push(LayerRowMeta {
                id: layer.id,
                depth,
                is_group,
                group_expanded: layer.group_expanded,
                clipped: layer.clipped,
                has_mask: layer.mask.is_some(),
                mask_enabled: layer.mask_properties.enabled,
                is_locked: layer.locks.lock_all
                    || layer.locks.lock_image_pixels
                    || layer.locks.lock_position,
                kind_tag,
            });
        }
        rows
    }

    // ── 1. Non-Destructive Adjustment & Fill Layers ─────────────────────────────────────────────

    /// Inserts a real non-destructive `LayerContent::Adjustment` layer directly above the active
    /// layer. If a selection is active, automatically converts it into the layer's Pixel Mask
    /// and clears the marching ants (exact Adobe Photoshop behavior).
    pub fn add_adjustment_layer(
        &mut self,
        name: impl Into<String>,
        spec: AdjustmentSpec,
    ) -> Option<LayerId> {
        let name = name.into();
        let tab = self.active_tab_mut()?;
        let new_id = tab.doc.alloc_layer_id();
        let mut layer = Layer::with_id(new_id, name.clone(), LayerContent::Adjustment(spec));
        if let Some(sel) = tab.doc.selection.take() {
            tab.last_selection = Some((*sel).clone());
            layer.mask = Some(Arc::new(selection_to_mask_surface(&sel, false)));
            tab.selection_contour.clear();
            tab.clear_contour_cache();
        }
        let insert_idx = insert_above_active_index(&tab.doc);
        if let Some(aid) = tab.doc.active_layer_id {
            layer.parent_id = tab.doc.layer(aid).and_then(|l| l.parent_id);
        }
        tab.doc.layers.insert(insert_idx, layer);
        tab.doc.active_layer_id = Some(new_id);
        tab.selected_layers.clear();
        tab.selected_layers.insert(new_id);
        tab.editing_mask = false;
        tab.commit_state(format!("New {name} Adjustment Layer"));
        self.status_message = format!("Added non-destructive {name} Adjustment Layer");
        Some(new_id)
    }

    /// Creates a non-destructive Solid Color Fill layer (`Layer > New Fill Layer > Solid Color…`).
    pub fn add_solid_fill_layer(&mut self, rgb: [u8; 3]) -> Option<LayerId> {
        let tab = self.active_tab_mut()?;
        let new_id = tab.doc.alloc_layer_id();
        let n = tab.doc.layers.len() + 1;
        let pix = Pixel::new(
            rgb[0] as f32 / 255.0,
            rgb[1] as f32 / 255.0,
            rgb[2] as f32 / 255.0,
            1.0,
        );
        let mut layer = Layer::with_id(
            new_id,
            format!("Color Fill {n}"),
            LayerContent::SolidFill(pix),
        );
        if let Some(sel) = tab.doc.selection.take() {
            tab.last_selection = Some((*sel).clone());
            layer.mask = Some(Arc::new(selection_to_mask_surface(&sel, false)));
            tab.selection_contour.clear();
            tab.clear_contour_cache();
        }
        let insert_idx = insert_above_active_index(&tab.doc);
        tab.doc.layers.insert(insert_idx, layer);
        tab.doc.active_layer_id = Some(new_id);
        tab.selected_layers.clear();
        tab.selected_layers.insert(new_id);
        tab.editing_mask = false;
        tab.commit_state("New Solid Color Fill Layer");
        self.status_message = format!(
            "Added Solid Color Fill RGB({},{},{})",
            rgb[0], rgb[1], rgb[2]
        );
        Some(new_id)
    }

    /// Creates a non-destructive calibrated Gradient Fill layer (`Layer > New Fill Layer > Gradient…`).
    pub fn add_gradient_fill_layer(&mut self) -> Option<LayerId> {
        let fg = self.fg_color;
        let bg = self.bg_color;
        let grad = self
            .custom_gradient
            .clone()
            .unwrap_or_else(|| GradientDefinition::two_color("Foreground to Background", fg, bg));
        let spec = GradientFillSpec {
            gradient: grad,
            style: GradientStyleKind::Linear,
            angle_degrees: 90.0,
            scale_percent: 100.0,
            reverse: self.grad_opts.reverse,
            dither: self.grad_opts.dither,
            align_with_layer: true,
            offset_x: 0.0,
            offset_y: 0.0,
        };
        let tab = self.active_tab_mut()?;
        let new_id = tab.doc.alloc_layer_id();
        let n = tab.doc.layers.len() + 1;
        let mut layer = Layer::with_id(
            new_id,
            format!("Gradient Fill {n}"),
            LayerContent::GradientFill(Box::new(spec)),
        );
        if let Some(sel) = tab.doc.selection.take() {
            tab.last_selection = Some((*sel).clone());
            layer.mask = Some(Arc::new(selection_to_mask_surface(&sel, false)));
            tab.selection_contour.clear();
            tab.clear_contour_cache();
        }
        let insert_idx = insert_above_active_index(&tab.doc);
        tab.doc.layers.insert(insert_idx, layer);
        tab.doc.active_layer_id = Some(new_id);
        tab.selected_layers.clear();
        tab.selected_layers.insert(new_id);
        tab.editing_mask = false;
        tab.commit_state("New Gradient Fill Layer");
        self.status_message = "Added non-destructive Gradient Fill Layer".into();
        Some(new_id)
    }

    /// Creates a non-destructive Pattern Fill raster layer (`Layer > New Fill Layer > Pattern…`).
    pub fn add_pattern_fill_layer(&mut self) -> Option<LayerId> {
        let fg = self.fg_color;
        let bg = self.bg_color;
        let tab = self.active_tab_mut()?;
        let (w, h) = (tab.doc.width, tab.doc.height);
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        for y in 0..h {
            for x in 0..w {
                let c = if ((x / 16) + (y / 16)) % 2 == 0 {
                    fg
                } else {
                    bg
                };
                let p = ((y * w + x) as usize) * 4;
                rgba[p] = c[0];
                rgba[p + 1] = c[1];
                rgba[p + 2] = c[2];
                rgba[p + 3] = 255;
            }
        }
        let surf = Surface::from_rgba8(w, h, rgba).ok()?;
        let new_id = tab.doc.alloc_layer_id();
        let n = tab.doc.layers.len() + 1;
        let mut layer = Layer::with_id(
            new_id,
            format!("Pattern Fill {n}"),
            LayerContent::Raster(Arc::new(surf)),
        );
        if let Some(sel) = tab.doc.selection.take() {
            tab.last_selection = Some((*sel).clone());
            layer.mask = Some(Arc::new(selection_to_mask_surface(&sel, false)));
            tab.selection_contour.clear();
            tab.clear_contour_cache();
        }
        let insert_idx = insert_above_active_index(&tab.doc);
        tab.doc.layers.insert(insert_idx, layer);
        tab.doc.active_layer_id = Some(new_id);
        tab.selected_layers.clear();
        tab.selected_layers.insert(new_id);
        tab.editing_mask = false;
        tab.commit_state("New Pattern Fill Layer");
        self.status_message = "Added Pattern Fill Layer".into();
        Some(new_id)
    }

    // ── 2. Layer Masks & Clipping Masks ─────────────────────────────────────────────────────────

    /// Adds a Layer Mask to the active layer:
    /// - `mode == 0`: Reveal All (white)
    /// - `mode == 1`: Hide All (black)
    /// - `mode == 2`: Reveal Selection (falls back to Reveal All if no selection)
    /// - `mode == 3`: Hide Selection (falls back to Hide All if no selection)
    /// - `mode == 4`: From Transparency (extracts active layer alpha channel into mask)
    pub fn add_layer_mask(&mut self, mode: u8) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let (dw, dh) = (tab.doc.width, tab.doc.height);
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let sel = tab.doc.selection.clone();
        let Some(layer) = tab.doc.layer_mut(aid) else {
            return false;
        };

        let mask_surf = match mode {
            1 => Surface::filled(dw, dh, [0, 0, 0, 255]),
            2 => {
                if let Some(s) = sel.as_ref() {
                    selection_to_mask_surface(s, false)
                } else {
                    Surface::filled(dw, dh, [255, 255, 255, 255])
                }
            }
            3 => {
                if let Some(s) = sel.as_ref() {
                    selection_to_mask_surface(s, true)
                } else {
                    Surface::filled(dw, dh, [0, 0, 0, 255])
                }
            }
            4 => {
                let mut rgba = vec![255u8; (dw as usize) * (dh as usize) * 4];
                if let Some(rs) = layer.raster_surface() {
                    let s8 = if rs.depth() == PixelDepth::U8 {
                        rs.clone()
                    } else {
                        rs.converted(PixelDepth::U8, ColorEncoding::SRgb)
                    };
                    let (sw, sh) = (s8.width(), s8.height());
                    let sb = s8.bytes();
                    for y in 0..dh {
                        for x in 0..dw {
                            let sx = x as i32 - layer.offset_x;
                            let sy = y as i32 - layer.offset_y;
                            let a = if sx >= 0 && sy >= 0 && (sx as u32) < sw && (sy as u32) < sh {
                                sb[((sy as u32 * sw + sx as u32) as usize) * 4 + 3]
                            } else {
                                0
                            };
                            let dp = ((y * dw + x) as usize) * 4;
                            rgba[dp] = a;
                            rgba[dp + 1] = a;
                            rgba[dp + 2] = a;
                            rgba[dp + 3] = 255;
                        }
                    }
                }
                Surface::from_rgba8(dw, dh, rgba)
                    .unwrap_or_else(|_| Surface::filled(dw, dh, [255, 255, 255, 255]))
            }
            _ => Surface::filled(dw, dh, [255, 255, 255, 255]),
        };

        layer.mask = Some(Arc::new(mask_surf));
        layer.mask_properties.enabled = true;
        if matches!(mode, 2 | 3) {
            if let Some(prev) = tab.doc.selection.take() {
                tab.last_selection = Some((*prev).clone());
            }
            tab.selection_contour.clear();
            tab.clear_contour_cache();
        }
        tab.editing_mask = true;
        tab.commit_state("Add Layer Mask");
        self.status_message = "Added Layer Mask (painting grayscale into mask)".into();
        true
    }

    pub fn delete_layer_mask(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let Some(layer) = tab.doc.layer_mut(aid) else {
            return false;
        };
        if layer.mask.take().is_none() {
            return false;
        }
        tab.editing_mask = false;
        tab.commit_state("Delete Layer Mask");
        self.status_message = "Deleted Layer Mask".into();
        true
    }

    /// Permanently bakes the Layer Mask into the active raster layer's alpha channel and removes the mask.
    pub fn apply_layer_mask(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let Some(layer) = tab.doc.layer_mut(aid) else {
            return false;
        };
        let Some(mask_arc) = layer.mask.take() else {
            return false;
        };
        let inverted = layer.mask_properties.inverted;
        let density = layer.mask_properties.density.clamp(0.0, 1.0);
        let (ox, oy) = (layer.offset_x, layer.offset_y);
        if let LayerContent::Raster(ref mut arc_surf) = layer.content {
            let surf = Arc::make_mut(arc_surf);
            if surf.depth() == PixelDepth::U8 {
                let (w, h) = (surf.width(), surf.height());
                let (mw, mh) = (mask_arc.width(), mask_arc.height());
                let mb = mask_arc.bytes();
                let sb = surf.bytes_mut();
                for y in 0..h {
                    for x in 0..w {
                        let mx = x as i32 + ox;
                        let my = y as i32 + oy;
                        let mut m = if mx >= 0 && my >= 0 && (mx as u32) < mw && (my as u32) < mh {
                            mb[((my as u32 * mw + mx as u32) as usize) * 4] as f32 / 255.0
                        } else {
                            0.0
                        };
                        if inverted {
                            m = 1.0 - m;
                        }
                        let eff = 1.0 - density * (1.0 - m);
                        let p = ((y * w + x) as usize) * 4;
                        sb[p + 3] = ((sb[p + 3] as f32) * eff).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
        tab.editing_mask = false;
        tab.commit_state("Apply Layer Mask");
        self.status_message = "Applied Layer Mask to layer alpha".into();
        true
    }

    pub fn toggle_layer_mask_enabled(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let Some(layer) = tab.doc.layer_mut(aid) else {
            return false;
        };
        if layer.mask.is_none() {
            return false;
        }
        layer.mask_properties.enabled = !layer.mask_properties.enabled;
        let state = if layer.mask_properties.enabled {
            "enabled"
        } else {
            "disabled"
        };
        tab.commit_state("Toggle Layer Mask");
        self.status_message = format!("Layer Mask {state}");
        true
    }

    pub fn toggle_layer_mask_linked(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let Some(layer) = tab.doc.layer_mut(aid) else {
            return false;
        };
        if layer.mask.is_none() {
            return false;
        }
        layer.mask_properties.inverted = !layer.mask_properties.inverted;
        let state = if layer.mask_properties.inverted {
            "inverted"
        } else {
            "normal"
        };
        tab.commit_state("Toggle Mask Invert");
        self.status_message = format!("Layer Mask {state}");
        true
    }

    /// Switches target between editing the layer's RGB pixels vs its grayscale Layer Mask.
    pub fn select_layer_mask_target(&mut self, id: LayerId, edit_mask: bool) {
        if let Some(tab) = self.active_tab_mut() {
            let has_mask = tab.doc.layer(id).is_some_and(|l| l.mask.is_some());
            tab.doc.active_layer_id = Some(id);
            tab.selected_layers.clear();
            tab.selected_layers.insert(id);
            tab.editing_mask = edit_mask && has_mask;
            self.status_message = if tab.editing_mask {
                "Editing Layer Mask (White reveals, Black conceals)".into()
            } else {
                "Editing Layer RGB Pixels".into()
            };
        }
    }

    /// Toggles Clipping Mask on the active layer (`⌥⌘G` / `Layer > Create Clipping Mask`).
    pub fn toggle_clipping_mask(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let Some(layer) = tab.doc.layer_mut(aid) else {
            return false;
        };
        layer.clipped = !layer.clipped;
        let msg = if layer.clipped {
            "Created Clipping Mask"
        } else {
            "Released Clipping Mask"
        };
        tab.commit_state(msg);
        self.status_message = msg.into();
        true
    }

    // ── 3. Layer Groups, Visibility, Locks, Merge Visible & Layer via Cut ───────────────────────

    /// Groups all currently selected layers (or the active layer) into a new `Pass Through` Group (`⌘G`).
    pub fn group_selected_layers(&mut self) -> Option<LayerId> {
        let tab = self.active_tab_mut()?;
        let mut ids: HashSet<LayerId> = tab.selected_layers.clone();
        if ids.is_empty() {
            if let Some(aid) = tab.doc.active_layer_id {
                ids.insert(aid);
            }
        }
        if ids.is_empty() {
            return None;
        }
        // Find top-most selected index so the new Group is inserted cleanly above its children
        let top_idx = tab
            .doc
            .layers
            .iter()
            .rposition(|l| ids.contains(&l.id))
            .unwrap_or(tab.doc.layers.len().saturating_sub(1));
        let common_parent = tab.doc.layers[top_idx].parent_id;
        let group_id = tab.doc.alloc_layer_id();
        let group_num = tab
            .doc
            .layers
            .iter()
            .filter(|l| matches!(l.content, LayerContent::Group { .. }))
            .count()
            + 1;
        let mut group = Layer::with_id(
            group_id,
            format!("Group {group_num}"),
            LayerContent::Group { pass_through: true },
        );
        group.parent_id = common_parent;
        group.group_expanded = true;

        for l in &mut tab.doc.layers {
            if ids.contains(&l.id) && l.id != group_id {
                l.parent_id = Some(group_id);
            }
        }
        tab.doc
            .layers
            .insert((top_idx + 1).min(tab.doc.layers.len()), group);
        tab.doc.active_layer_id = Some(group_id);
        tab.selected_layers.clear();
        tab.selected_layers.insert(group_id);
        tab.editing_mask = false;
        tab.commit_state("Group Layers");
        self.status_message = format!("Grouped {} layer(s) into Group {group_num}", ids.len());
        Some(group_id)
    }

    /// Ungroups the active Group layer (or the parent Group of the active layer) (`⇧⌘G`).
    pub fn ungroup_active_layer(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let target_group = match tab.doc.layer(aid) {
            Some(l) if matches!(l.content, LayerContent::Group { .. }) => aid,
            Some(l) => match l.parent_id {
                Some(pid) => pid,
                None => return false,
            },
            None => return false,
        };
        let grandparent = tab.doc.layer(target_group).and_then(|g| g.parent_id);
        let mut first_child: Option<LayerId> = None;
        for l in &mut tab.doc.layers {
            if l.parent_id == Some(target_group) {
                l.parent_id = grandparent;
                if first_child.is_none() {
                    first_child = Some(l.id);
                }
            }
        }
        tab.doc.layers.retain(|l| l.id != target_group);
        tab.selected_layers.clear();
        if let Some(cid) = first_child.or_else(|| tab.doc.layers.last().map(|l| l.id)) {
            tab.doc.active_layer_id = Some(cid);
            tab.selected_layers.insert(cid);
        }
        tab.commit_state("Ungroup Layers");
        self.status_message = "Ungrouped layers".into();
        true
    }

    pub fn toggle_group_expanded(&mut self, id: LayerId) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(l) = tab.doc.layer_mut(id) {
                if matches!(l.content, LayerContent::Group { .. }) {
                    l.group_expanded = !l.group_expanded;
                }
            }
        }
    }

    /// `⇧⌘J` Layer via Cut: cuts selected pixels onto a new raster layer above the active layer.
    pub fn layer_via_cut(&mut self) -> Option<LayerId> {
        let prev_clip = self.clipboard.clone();
        let ok = self.cut_selection();
        let res = if ok { self.paste_clipboard(true) } else { None };
        self.clipboard = prev_clip;
        if res.is_some() {
            self.status_message = "Created Layer via Cut".into();
        }
        res
    }

    /// `⇧⌘E` Merge Visible (or `⌥⇧⌘E` Stamp Visible when `stamp == true`).
    pub fn merge_visible(&mut self, stamp: bool) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Ok(flat) = composite_document(&tab.doc) else {
            return false;
        };
        if stamp {
            let new_id = tab.doc.alloc_layer_id();
            let n = tab.doc.layers.len() + 1;
            let layer = Layer::with_id(
                new_id,
                format!("Merged Layer {n}"),
                LayerContent::Raster(Arc::new(flat)),
            );
            tab.doc.layers.push(layer);
            tab.doc.active_layer_id = Some(new_id);
            tab.selected_layers.clear();
            tab.selected_layers.insert(new_id);
            tab.commit_state("Stamp Visible");
            self.status_message = "Stamped visible layers onto new top layer".into();
        } else {
            tab.doc.layers.retain(|l| !l.visible);
            let new_id = tab.doc.alloc_layer_id();
            let layer = Layer::with_id(
                new_id,
                "Merged Visible",
                LayerContent::Raster(Arc::new(flat)),
            );
            tab.doc.layers.push(layer);
            tab.doc.active_layer_id = Some(new_id);
            tab.selected_layers.clear();
            tab.selected_layers.insert(new_id);
            tab.commit_state("Merge Visible");
            self.status_message = "Merged visible layers".into();
        }
        true
    }

    pub fn toggle_selected_layers_visibility(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let mut ids = tab.selected_layers.clone();
            if ids.is_empty() {
                if let Some(aid) = tab.doc.active_layer_id {
                    ids.insert(aid);
                }
            }
            let any_visible = tab
                .doc
                .layers
                .iter()
                .any(|l| ids.contains(&l.id) && l.visible);
            for l in &mut tab.doc.layers {
                if ids.contains(&l.id) {
                    l.visible = !any_visible;
                }
            }
            tab.commit_state(if any_visible {
                "Hide Layers"
            } else {
                "Show Layers"
            });
            self.status_message = if any_visible {
                "Hid selected layers".into()
            } else {
                "Showed selected layers".into()
            };
        }
    }

    pub fn toggle_selected_layers_lock(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let mut ids = tab.selected_layers.clone();
            if ids.is_empty() {
                if let Some(aid) = tab.doc.active_layer_id {
                    ids.insert(aid);
                }
            }
            let any_locked = tab
                .doc
                .layers
                .iter()
                .any(|l| ids.contains(&l.id) && l.locks.lock_all);
            for l in &mut tab.doc.layers {
                if ids.contains(&l.id) {
                    l.locks.lock_all = !any_locked;
                }
            }
            tab.commit_state("Toggle Layer Lock");
            self.status_message = if any_locked {
                "Unlocked selected layers".into()
            } else {
                "Locked selected layers".into()
            };
        }
    }

    pub fn reverse_selected_layers(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            let indices: Vec<usize> = tab
                .doc
                .layers
                .iter()
                .enumerate()
                .filter(|(_, l)| tab.selected_layers.contains(&l.id))
                .map(|(i, _)| i)
                .collect();
            if indices.len() < 2 {
                return;
            }
            let n = indices.len();
            for k in 0..(n / 2) {
                tab.doc.layers.swap(indices[k], indices[n - 1 - k]);
            }
            tab.commit_state("Reverse Layer Order");
            self.status_message = format!("Reversed order of {n} layers");
        }
    }

    pub fn select_all_layers(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            tab.selected_layers.clear();
            for l in &tab.doc.layers {
                if !l.is_background {
                    tab.selected_layers.insert(l.id);
                }
            }
            if tab.selected_layers.is_empty() {
                if let Some(first) = tab.doc.layers.first() {
                    tab.selected_layers.insert(first.id);
                }
            }
            self.status_message = format!("Selected {} layer(s)", tab.selected_layers.len());
        }
    }

    pub fn deselect_layers(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            tab.selected_layers.clear();
            self.status_message = "Deselected layers".into();
        }
    }

    pub fn convert_background_from_layer(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(aid) = tab.doc.active_layer_id {
                if let Some(pos) = tab.doc.layers.iter().position(|l| l.id == aid) {
                    let mut l = tab.doc.layers.remove(pos);
                    l.is_background = true;
                    l.name = "Background".into();
                    l.opacity = 1.0;
                    l.parent_id = None;
                    tab.doc.layers.insert(0, l);
                    tab.commit_state("Background from Layer");
                    self.status_message = "Converted layer to Background".into();
                }
            }
        }
    }

    // ── 4. Smart Objects & Rasterization ────────────────────────────────────────────────────────

    /// Wraps the active layer (or all selected layers as an embedded `Document`) into a non-destructive
    /// `LayerContent::SmartObject`.
    pub fn convert_to_smart_object(&mut self) -> Option<LayerId> {
        let tab = self.active_tab_mut()?;
        let (dw, dh, depth, enc) = (
            tab.doc.width,
            tab.doc.height,
            tab.doc.depth,
            tab.doc.color_encoding,
        );
        let mut ids: HashSet<LayerId> = tab.selected_layers.clone();
        if ids.is_empty() {
            if let Some(aid) = tab.doc.active_layer_id {
                ids.insert(aid);
            }
        }
        if ids.is_empty() {
            return None;
        }
        let selected: Vec<Layer> = tab
            .doc
            .layers
            .iter()
            .filter(|l| ids.contains(&l.id))
            .cloned()
            .collect();
        if selected.is_empty() {
            return None;
        }
        let base_name = selected
            .last()
            .map(|l| l.name.clone())
            .unwrap_or_else(|| "Smart Object".into());
        let mut embedded = Document::new(format!("{base_name}.psb"), dw, dh);
        embedded.depth = depth;
        embedded.color_encoding = enc;
        embedded.layers = selected;
        embedded.active_layer_id = embedded.layers.last().map(|l| l.id);
        let rendered = composite_document(&embedded).ok();

        let so = SmartObjectData::from_document(base_name.clone(), embedded, rendered);
        let insert_idx = tab
            .doc
            .layers
            .iter()
            .position(|l| ids.contains(&l.id))
            .unwrap_or(0);
        tab.doc.layers.retain(|l| !ids.contains(&l.id));

        let new_id = tab.doc.alloc_layer_id();
        let so_layer = Layer::with_id(
            new_id,
            base_name.clone(),
            LayerContent::SmartObject(Box::new(so)),
        );
        let idx = insert_idx.min(tab.doc.layers.len());
        tab.doc.layers.insert(idx, so_layer);
        tab.doc.active_layer_id = Some(new_id);
        tab.selected_layers.clear();
        tab.selected_layers.insert(new_id);
        tab.editing_mask = false;
        tab.commit_state("Convert to Smart Object");
        self.status_message = format!("Converted '{base_name}' to Smart Object");
        Some(new_id)
    }

    pub fn new_smart_object_via_copy(&mut self) -> Option<LayerId> {
        let tab = self.active_tab_mut()?;
        let aid = tab.doc.active_layer_id?;
        let layer = tab.doc.layer(aid)?.clone();
        if !matches!(layer.content, LayerContent::SmartObject(_)) {
            return self.duplicate_active_layer();
        }
        let new_id = tab.doc.alloc_layer_id();
        let mut copy = layer;
        copy.id = new_id;
        copy.name = format!("{} copy", copy.name);
        let idx = insert_above_active_index(&tab.doc);
        tab.doc.layers.insert(idx, copy);
        tab.doc.active_layer_id = Some(new_id);
        tab.selected_layers.clear();
        tab.selected_layers.insert(new_id);
        tab.commit_state("New Smart Object via Copy");
        self.status_message = "Created independent Smart Object via Copy".into();
        Some(new_id)
    }

    /// Opens the active Smart Object's embedded contents in a dedicated child tab; saving or
    /// syncing updates the parent Smart Object live!
    pub fn edit_smart_object_contents(&mut self) -> Option<usize> {
        let parent_tab = self.active_tab_ref()?;
        let parent_uid = parent_tab.uid;
        let aid = parent_tab.doc.active_layer_id?;
        let layer = parent_tab.doc.layer(aid)?;
        let LayerContent::SmartObject(so) = &layer.content else {
            self.status_message = "Active layer is not a Smart Object".into();
            return None;
        };
        let so_name = so.source_name.clone();
        let child_doc = match &so.source {
            SmartObjectSource::EmbeddedDocument(doc) => (**doc).clone(),
            SmartObjectSource::RasterSource(surf) => {
                let mut d = Document::new(format!("{so_name}.psb"), surf.width(), surf.height());
                d.add_raster_layer(so_name.clone(), (**surf).clone(), None);
                d
            }
            SmartObjectSource::LinkedFile {
                cached_surface: Some(surf),
                ..
            } => {
                let mut d = Document::new(format!("{so_name}.psb"), surf.width(), surf.height());
                d.add_raster_layer(so_name.clone(), (**surf).clone(), None);
                d
            }
            _ => return None,
        };
        let mut child_tab = DocTab::from_document(child_doc, None);
        child_tab.smart_object_parent = Some((parent_uid, aid));
        self.tabs.push(child_tab);
        let new_idx = self.tabs.len() - 1;
        self.active_tab = new_idx;
        self.show_home_screen = false;
        self.status_message =
            format!("Editing Smart Object '{so_name}' (Save ⌘S to update parent document)");
        Some(new_idx)
    }

    /// If the active tab is an edited Smart Object child tab, writes its updated document &
    /// rendered raster cache back into the parent document's Smart Object layer.
    pub fn sync_smart_object_tab_to_parent(&mut self) -> bool {
        let Some((parent_uid, layer_id, child_doc)) = self.active_tab_ref().and_then(|t| {
            t.smart_object_parent
                .map(|(pu, lid)| (pu, lid, t.doc.clone()))
        }) else {
            return false;
        };
        let rendered = composite_document(&child_doc).ok().map(Arc::new);
        if let Some(parent_tab) = self.tabs.iter_mut().find(|t| t.uid == parent_uid) {
            if let Some(layer) = parent_tab.doc.layer_mut(layer_id) {
                if let LayerContent::SmartObject(so) = &mut layer.content {
                    so.original_width = child_doc.width;
                    so.original_height = child_doc.height;
                    so.source = SmartObjectSource::EmbeddedDocument(Box::new(child_doc));
                    so.raster_cache = rendered;
                    parent_tab.commit_state("Update Smart Object Contents");
                    if let Some(ct) = self.active_tab_mut() {
                        ct.dirty = false;
                    }
                    self.status_message = "Updated parent Smart Object contents".into();
                    return true;
                }
            }
        }
        false
    }

    pub fn reset_smart_object_transform(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let Some(layer) = tab.doc.layer_mut(aid) else {
            return false;
        };
        if let LayerContent::SmartObject(so) = &mut layer.content {
            so.transform = AffineTransform::IDENTITY;
            tab.commit_state("Reset Smart Object Transform");
            self.status_message = "Reset Smart Object transform to identity".into();
            return true;
        }
        false
    }

    pub fn convert_smart_object_to_layers(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let Some(pos) = tab.doc.layers.iter().position(|l| l.id == aid) else {
            return false;
        };
        let LayerContent::SmartObject(so) = &tab.doc.layers[pos].content else {
            return false;
        };
        let extracted: Vec<Layer> = match &so.source {
            SmartObjectSource::EmbeddedDocument(doc) => doc.layers.clone(),
            SmartObjectSource::RasterSource(surf) => {
                vec![Layer::new(so.source_name.clone(), (**surf).clone())]
            }
            _ => return false,
        };
        tab.doc.layers.remove(pos);
        let mut last_id = None;
        for (i, mut l) in extracted.into_iter().enumerate() {
            let nid = tab.doc.alloc_layer_id();
            l.id = nid;
            l.parent_id = None;
            tab.doc.layers.insert(pos + i, l);
            last_id = Some(nid);
        }
        if let Some(id) = last_id {
            tab.doc.active_layer_id = Some(id);
            tab.selected_layers.clear();
            tab.selected_layers.insert(id);
        }
        tab.commit_state("Convert Smart Object to Layers");
        self.status_message = "Unpacked Smart Object into layers".into();
        true
    }

    /// Computes Photoshop Smart Object Stack Mode (Mean, Median, Min, Max, Range, Summation,
    /// Variance, Standard Deviation) across the Smart Object's embedded layers!
    pub fn apply_smart_object_stack_mode(&mut self, mode: SmartStackMode) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let Some(layer) = tab.doc.layer_mut(aid) else {
            return false;
        };
        let LayerContent::SmartObject(so) = &mut layer.content else {
            self.status_message =
                "Convert layers to a Smart Object before applying Stack Mode".into();
            return false;
        };
        let SmartObjectSource::EmbeddedDocument(ref doc) = so.source else {
            return false;
        };
        let frames: Vec<Surface> = doc
            .layers
            .iter()
            .filter(|l| l.visible)
            .filter_map(|l| l.raster_surface())
            .map(|s| {
                if s.depth() == PixelDepth::U8 {
                    s.clone()
                } else {
                    s.converted(PixelDepth::U8, ColorEncoding::SRgb)
                }
            })
            .collect();
        if frames.is_empty() {
            return false;
        }
        let (w, h) = (doc.width, doc.height);
        let count = (w as usize) * (h as usize);
        let mut out = vec![0u8; count * 4];
        let mut vals = Vec::with_capacity(frames.len());
        for px in 0..count {
            let base = px * 4;
            for ch in 0..4 {
                vals.clear();
                for f in &frames {
                    if base + ch < f.bytes().len() {
                        vals.push(f.bytes()[base + ch] as f32);
                    }
                }
                if vals.is_empty() {
                    continue;
                }
                let v = match mode {
                    SmartStackMode::Mean => vals.iter().sum::<f32>() / vals.len() as f32,
                    SmartStackMode::Median => {
                        vals.sort_by(|a, b| a.total_cmp(b));
                        let m = vals.len() / 2;
                        if vals.len() % 2 == 1 {
                            vals[m]
                        } else {
                            0.5 * (vals[m - 1] + vals[m])
                        }
                    }
                    SmartStackMode::Minimum => vals.iter().copied().fold(255.0_f32, f32::min),
                    SmartStackMode::Maximum => vals.iter().copied().fold(0.0_f32, f32::max),
                    SmartStackMode::Range => {
                        let lo = vals.iter().copied().fold(255.0_f32, f32::min);
                        let hi = vals.iter().copied().fold(0.0_f32, f32::max);
                        hi - lo
                    }
                    SmartStackMode::Summation => vals.iter().sum::<f32>().min(255.0),
                    SmartStackMode::Variance | SmartStackMode::StandardDeviation => {
                        let mean = vals.iter().sum::<f32>() / vals.len() as f32;
                        let var = vals.iter().map(|&x| (x - mean) * (x - mean)).sum::<f32>()
                            / vals.len() as f32;
                        if mode == SmartStackMode::Variance {
                            (var / 255.0).min(255.0)
                        } else {
                            var.sqrt().min(255.0)
                        }
                    }
                };
                out[base + ch] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
        if let Ok(surf) = Surface::from_rgba8(w, h, out) {
            so.raster_cache = Some(Arc::new(surf));
            tab.commit_state(format!("Smart Object Stack Mode: {mode:?}"));
            self.status_message = format!("Applied Smart Object Stack Mode ({mode:?})");
            return true;
        }
        false
    }

    pub fn toggle_smart_filters_enabled(&mut self) {
        let mut new_state = None;
        if let Some(tab) = self.active_tab_mut() {
            if let Some(aid) = tab.doc.active_layer_id {
                if let Some(l) = tab.doc.layer_mut(aid) {
                    if let LayerContent::SmartObject(so) = &mut l.content {
                        so.smart_filters_enabled = !so.smart_filters_enabled;
                        new_state = Some(so.smart_filters_enabled);
                    }
                }
            }
            if new_state.is_some() {
                tab.commit_state("Toggle Smart Filters");
            }
        }
        if let Some(on) = new_state {
            self.status_message = if on {
                "Enabled Smart Filters".into()
            } else {
                "Disabled Smart Filters".into()
            };
        }
    }

    pub fn clear_smart_filters(&mut self) {
        if let Some(tab) = self.active_tab_mut() {
            if let Some(aid) = tab.doc.active_layer_id {
                if let Some(l) = tab.doc.layer_mut(aid) {
                    if let LayerContent::SmartObject(so) = &mut l.content {
                        so.smart_filters.clear();
                        tab.commit_state("Clear Smart Filters");
                        self.status_message = "Cleared Smart Filters".into();
                    }
                }
            }
        }
    }

    /// Rasterizes the active layer (Smart Object, Text, Vector Shape, Solid/Gradient Fill, or Style)
    /// into a standard editable `LayerContent::Raster` layer.
    pub fn rasterize_active_layer(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        let Some(layer) = tab.doc.layer(aid).cloned() else {
            return false;
        };
        if matches!(layer.content, LayerContent::Raster(_)) && layer.styles.is_none() {
            return false;
        }
        // Render the single layer cleanly through the calibrated compositor
        let mut solo = Document::new("Solo", tab.doc.width, tab.doc.height);
        solo.depth = tab.doc.depth;
        solo.color_encoding = tab.doc.color_encoding;
        let mut clone_l = layer;
        clone_l.parent_id = None;
        clone_l.visible = true;
        clone_l.opacity = 1.0;
        clone_l.mask = None;
        solo.layers.push(clone_l);
        let Ok(baked) = composite_document(&solo) else {
            return false;
        };
        if let Some(target) = tab.doc.layer_mut(aid) {
            target.content = LayerContent::Raster(Arc::new(baked));
            target.offset_x = 0;
            target.offset_y = 0;
            target.styles = None;
        }
        tab.commit_state("Rasterize Layer");
        self.status_message = "Rasterized active layer".into();
        true
    }

    pub fn rasterize_all_layers(&mut self) {
        let ids: Vec<LayerId> = self
            .active_tab_ref()
            .map(|t| t.doc.layers.iter().map(|l| l.id).collect())
            .unwrap_or_default();
        let prev = self.active_tab_ref().and_then(|t| t.doc.active_layer_id);
        for id in ids {
            if let Some(tab) = self.active_tab_mut() {
                tab.doc.active_layer_id = Some(id);
            }
            self.rasterize_active_layer();
        }
        if let Some(tab) = self.active_tab_mut() {
            tab.doc.active_layer_id = prev;
        }
        self.status_message = "Rasterized all layers".into();
    }

    // ── 5. Layer Style Clipboard ────────────────────────────────────────────────────────────────

    pub fn copy_layer_style(&mut self) -> bool {
        let style = self
            .active_tab_ref()
            .and_then(|t| t.doc.active_layer_id.and_then(|id| t.doc.layer(id)))
            .and_then(|l| l.styles.clone());
        if let Some(s) = style {
            self.style_clipboard = Some(s);
            self.status_message = "Copied Layer Style".into();
            true
        } else {
            self.status_message = "Active layer has no Layer Style to copy".into();
            false
        }
    }

    pub fn paste_layer_style(&mut self) -> bool {
        let Some(style) = self.style_clipboard.clone() else {
            self.status_message = "No Layer Style in clipboard".into();
            return false;
        };
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        if let Some(l) = tab.doc.layer_mut(aid) {
            l.styles = Some(style);
            tab.commit_state("Paste Layer Style");
            self.status_message = "Pasted Layer Style".into();
            return true;
        }
        false
    }

    pub fn clear_layer_style(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(aid) = tab.doc.active_layer_id else {
            return false;
        };
        if let Some(l) = tab.doc.layer_mut(aid) {
            if l.styles.take().is_some() {
                tab.commit_state("Clear Layer Style");
                self.status_message = "Cleared Layer Style".into();
                return true;
            }
        }
        false
    }

    // ── 6. Layer Align & Distribute ─────────────────────────────────────────────────────────────

    pub fn align_selected_layers(&mut self, kind: LayerAlignKind) -> bool {
        let align_to_canvas = self.align_to_canvas;
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let (dw, dh) = (tab.doc.width as i32, tab.doc.height as i32);
        let mut ids: Vec<LayerId> = tab
            .doc
            .layers
            .iter()
            .filter(|l| tab.selected_layers.contains(&l.id))
            .map(|l| l.id)
            .collect();
        if ids.is_empty() {
            if let Some(aid) = tab.doc.active_layer_id {
                ids.push(aid);
            }
        }
        if ids.is_empty() {
            return false;
        }
        // Reference bounds: Canvas when align_to_canvas is enabled, else active selection if present,
        // else union of selected layers (or canvas if 1 layer).
        let ref_bounds = if align_to_canvas {
            (0, 0, dw, dh)
        } else if let Some(sel) = tab.doc.selection.as_ref() {
            selection_bounds(sel).unwrap_or((0, 0, dw, dh))
        } else if ids.len() == 1 {
            (0, 0, dw, dh)
        } else {
            let mut min_x = i32::MAX;
            let mut min_y = i32::MAX;
            let mut max_x = i32::MIN;
            let mut max_y = i32::MIN;
            for &id in &ids {
                if let Some(l) = tab.doc.layer(id) {
                    let (lx0, ly0, lx1, ly1) = layer_pixel_bounds(l, dw, dh);
                    min_x = min_x.min(lx0);
                    min_y = min_y.min(ly0);
                    max_x = max_x.max(lx1);
                    max_y = max_y.max(ly1);
                }
            }
            (min_x, min_y, max_x, max_y)
        };
        let (rx0, ry0, rx1, ry1) = ref_bounds;
        for &id in &ids {
            if let Some(l) = tab.doc.layer_mut(id) {
                if l.locks.lock_all || l.locks.lock_position {
                    continue;
                }
                let (lx0, ly0, lx1, ly1) = layer_pixel_bounds(l, dw, dh);
                match kind {
                    LayerAlignKind::TopEdges => l.offset_y += ry0 - ly0,
                    LayerAlignKind::BottomEdges => l.offset_y += ry1 - ly1,
                    LayerAlignKind::VerticalCenters => {
                        l.offset_y += (ry0 + ry1) / 2 - (ly0 + ly1) / 2;
                    }
                    LayerAlignKind::LeftEdges => l.offset_x += rx0 - lx0,
                    LayerAlignKind::RightEdges => l.offset_x += rx1 - lx1,
                    LayerAlignKind::HorizontalCenters => {
                        l.offset_x += (rx0 + rx1) / 2 - (lx0 + lx1) / 2;
                    }
                }
            }
        }
        tab.commit_state(format!("Align {kind:?}"));
        self.status_message = format!(
            "Aligned {} layer(s) ({kind:?}{})",
            ids.len(),
            if self.align_to_canvas {
                " to Canvas"
            } else {
                ""
            }
        );
        true
    }

    /// Reorders `src` immediately above (`above == true`) or below (`above == false`) `target`
    /// in the bottom-to-top layer stack, protecting any locked Background layer at index 0.
    pub fn reorder_layer_relative(&mut self, src: LayerId, target: LayerId, above: bool) -> bool {
        if src == target {
            return false;
        }
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(src_idx) = tab.doc.layers.iter().position(|l| l.id == src) else {
            return false;
        };
        if tab.doc.layers[src_idx].is_background || tab.doc.layers[src_idx].locks.lock_all {
            return false;
        }
        let Some(tgt_orig) = tab.doc.layers.iter().position(|l| l.id == target) else {
            return false;
        };
        if !above && tab.doc.layers[tgt_orig].is_background {
            return false;
        }
        let moving = tab.doc.layers.remove(src_idx);
        let Some(tgt_idx) = tab.doc.layers.iter().position(|l| l.id == target) else {
            tab.doc
                .layers
                .insert(src_idx.min(tab.doc.layers.len()), moving);
            return false;
        };
        let mut insert_idx = if above { tgt_idx + 1 } else { tgt_idx };
        if tab.doc.layers.first().is_some_and(|l| l.is_background) && insert_idx == 0 {
            insert_idx = 1;
        }
        tab.doc
            .layers
            .insert(insert_idx.min(tab.doc.layers.len()), moving);
        tab.doc.active_layer_id = Some(src);
        tab.doc.revision += 1;
        tab.dirty = true;
        tab.commit_state("Reorder Layer");
        self.status_message = "Reordered layer".to_string();
        true
    }

    pub fn distribute_selected_layers(&mut self, kind: LayerDistributeKind) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let (dw, dh) = (tab.doc.width as i32, tab.doc.height as i32);
        let mut items: Vec<(LayerId, (i32, i32, i32, i32))> = tab
            .doc
            .layers
            .iter()
            .filter(|l| tab.selected_layers.contains(&l.id))
            .map(|l| (l.id, layer_pixel_bounds(l, dw, dh)))
            .collect();
        if items.len() < 3 {
            self.status_message = "Select at least 3 layers to distribute".into();
            return false;
        }
        let key = |b: (i32, i32, i32, i32)| -> i32 {
            match kind {
                LayerDistributeKind::TopEdges => b.1,
                LayerDistributeKind::VerticalCenters => (b.1 + b.3) / 2,
                LayerDistributeKind::BottomEdges => b.3,
                LayerDistributeKind::LeftEdges => b.0,
                LayerDistributeKind::HorizontalCenters => (b.0 + b.2) / 2,
                LayerDistributeKind::RightEdges => b.2,
            }
        };
        items.sort_by_key(|&(_, b)| key(b));
        let first_v = key(items[0].1) as f32;
        let last_v = key(items[items.len() - 1].1) as f32;
        let denom = (items.len() - 1) as f32;
        for (i, &(id, b)) in items.iter().enumerate() {
            let target = (first_v + (last_v - first_v) * (i as f32 / denom)).round() as i32;
            let delta = target - key(b);
            if let Some(l) = tab.doc.layer_mut(id) {
                match kind {
                    LayerDistributeKind::TopEdges
                    | LayerDistributeKind::VerticalCenters
                    | LayerDistributeKind::BottomEdges => l.offset_y += delta,
                    LayerDistributeKind::LeftEdges
                    | LayerDistributeKind::HorizontalCenters
                    | LayerDistributeKind::RightEdges => l.offset_x += delta,
                }
            }
        }
        tab.commit_state(format!("Distribute {kind:?}"));
        self.status_message = format!("Distributed {} layers ({kind:?})", items.len());
        true
    }

    // ── 7. Paste Special (Paste Into / Paste Outside), Trim, Reveal All, Select Grow/Similar ───

    /// Pastes clipboard onto a new layer masked by the active selection (`Paste Into`, or inverted
    /// mask for `Paste Outside`).
    pub fn paste_into_selection(&mut self, invert_mask: bool) -> Option<LayerId> {
        let sel = self.active_tab_ref().and_then(|t| t.doc.selection.clone());
        let new_id = self.paste_clipboard(true)?;
        if let (Some(sel), Some(tab)) = (sel, self.active_tab_mut()) {
            if let Some(l) = tab.doc.layer_mut(new_id) {
                l.mask = Some(Arc::new(selection_to_mask_surface(&sel, invert_mask)));
                l.mask_properties.enabled = true;
            }
            tab.commit_state(if invert_mask {
                "Paste Outside"
            } else {
                "Paste Into"
            });
            self.status_message = if invert_mask {
                "Pasted Outside selection (inverted layer mask)".into()
            } else {
                "Pasted Into selection (unlinked layer mask)".into()
            };
        }
        Some(new_id)
    }

    /// Trims transparent borders (or top-left matching background borders) from the canvas (`Image > Trim…`).
    pub fn trim_document(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Ok(comp) = composite_document(&tab.doc) else {
            return false;
        };
        let s8 = if comp.depth() == PixelDepth::U8 {
            comp
        } else {
            comp.converted(PixelDepth::U8, ColorEncoding::SRgb)
        };
        let (w, h) = (s8.width(), s8.height());
        let b = s8.bytes();
        // Prefer trimming transparent edges if any transparent border pixels exist; otherwise top-left color.
        let has_transparent = b.chunks_exact(4).any(|p| p[3] == 0);
        let bg = [b[0], b[1], b[2], b[3]];
        let is_bg = |p: &[u8]| -> bool {
            if has_transparent {
                p[3] == 0
            } else {
                p[0] == bg[0] && p[1] == bg[1] && p[2] == bg[2] && p[3] == bg[3]
            }
        };
        let mut min_x = w;
        let mut min_y = h;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) as usize) * 4;
                if !is_bg(&b[off..off + 4]) {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        if min_x > max_x || min_y > max_y {
            self.status_message = "Nothing to trim".into();
            return false;
        }
        let nw = max_x - min_x + 1;
        let nh = max_y - min_y + 1;
        if nw == w && nh == h {
            self.status_message = "Image already tightly trimmed".into();
            return false;
        }
        tab.doc.width = nw;
        tab.doc.height = nh;
        for l in &mut tab.doc.layers {
            l.offset_x -= min_x as i32;
            l.offset_y -= min_y as i32;
        }
        tab.doc.selection = None;
        tab.selection_contour.clear();
        tab.clear_contour_cache();
        tab.commit_state("Trim");
        self.status_message = format!("Trimmed canvas to {nw}×{nh} px");
        true
    }

    /// Expands canvas bounds so every layer's full extent (including negative offsets) is visible (`Image > Reveal All`).
    pub fn reveal_all(&mut self) -> bool {
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let mut min_x = 0i32;
        let mut min_y = 0i32;
        let mut max_x = tab.doc.width as i32;
        let mut max_y = tab.doc.height as i32;
        for l in &tab.doc.layers {
            if let Some(s) = l.raster_surface() {
                min_x = min_x.min(l.offset_x);
                min_y = min_y.min(l.offset_y);
                max_x = max_x.max(l.offset_x + s.width() as i32);
                max_y = max_y.max(l.offset_y + s.height() as i32);
            }
        }
        let nw = (max_x - min_x).max(1) as u32;
        let nh = (max_y - min_y).max(1) as u32;
        if min_x == 0 && min_y == 0 && nw == tab.doc.width && nh == tab.doc.height {
            self.status_message = "All layer pixels are already within canvas bounds".into();
            return false;
        }
        tab.doc.width = nw;
        tab.doc.height = nh;
        for l in &mut tab.doc.layers {
            l.offset_x -= min_x;
            l.offset_y -= min_y;
        }
        tab.commit_state("Reveal All");
        self.status_message = format!("Revealed all layers ({nw}×{nh} px)");
        true
    }

    /// `Select > Grow` (contiguous color-tolerance expansion from current selection) and
    /// `Select > Similar` (global color-tolerance selection matching selected pixels).
    pub fn select_grow_or_similar(&mut self, contiguous: bool) -> bool {
        let tol = self.sel_opts.tolerance as i32;
        let Some(tab) = self.active_tab_mut() else {
            return false;
        };
        let Some(sel) = tab.doc.selection.clone() else {
            self.status_message = "Make a selection first".into();
            return false;
        };
        let Some(comp) = tab.ensure_composite_rgba8().cloned() else {
            return false;
        };
        let (w, h) = (comp.width(), comp.height());
        if sel.width != w || sel.height != h {
            return false;
        }
        let b = comp.bytes();
        // Compute mean RGB of currently selected pixels
        let mut sum = [0u64; 3];
        let mut cnt = 0u64;
        for (i, &cov) in sel
            .coverage
            .iter()
            .enumerate()
            .take(w as usize * h as usize)
        {
            if cov > 127 {
                let p = i * 4;
                sum[0] += b[p] as u64;
                sum[1] += b[p + 1] as u64;
                sum[2] += b[p + 2] as u64;
                cnt += 1;
            }
        }
        if cnt == 0 {
            return false;
        }
        let mean = [
            (sum[0] / cnt) as i32,
            (sum[1] / cnt) as i32,
            (sum[2] / cnt) as i32,
        ];
        let matches_tol = |idx: usize| -> bool {
            let p = idx * 4;
            (b[p] as i32 - mean[0]).abs() <= tol
                && (b[p + 1] as i32 - mean[1]).abs() <= tol
                && (b[p + 2] as i32 - mean[2]).abs() <= tol
        };

        let mut cov = sel.coverage.clone();
        if contiguous {
            let mut q = VecDeque::new();
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) as usize;
                    if cov[i] > 127 {
                        q.push_back((x, y));
                    }
                }
            }
            while let Some((x, y)) = q.pop_front() {
                for (dx, dy) in [(-1i32, 0), (1, 0), (0, -1), (0, 1)] {
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx >= 0 && ny >= 0 && (nx as u32) < w && (ny as u32) < h {
                        let ni = (ny as u32 * w + nx as u32) as usize;
                        if cov[ni] == 0 && matches_tol(ni) {
                            cov[ni] = 255;
                            q.push_back((nx as u32, ny as u32));
                        }
                    }
                }
            }
        } else {
            for (i, slot) in cov.iter_mut().enumerate() {
                if *slot == 0 && matches_tol(i) {
                    *slot = 255;
                }
            }
        }
        tab.doc.selection = Some(Arc::new(SelectionMask {
            width: w,
            height: h,
            coverage: cov,
        }));
        tab.ensure_selection_contour();
        self.status_message = if contiguous {
            "Grew selection".into()
        } else {
            "Selected similar colors".into()
        };
        true
    }

    /// `Edit > Purge > Clipboard / Histories / All`.
    pub fn purge_cache(&mut self, kind: &str) {
        match kind {
            "clipboard" => {
                self.clipboard = None;
                self.style_clipboard = None;
                self.status_message = "Purged clipboard".into();
            }
            "histories" => {
                for tab in &mut self.tabs {
                    tab.history = russet_core::HistoryStack::new("Purged", tab.doc.clone());
                }
                self.status_message = "Purged all document histories".into();
            }
            _ => {
                self.clipboard = None;
                self.style_clipboard = None;
                for tab in &mut self.tabs {
                    tab.history = russet_core::HistoryStack::new("Purged", tab.doc.clone());
                    tab.cached_rgba8 = None;
                }
                self.status_message = "Purged clipboard, histories, and caches".into();
            }
        }
    }
}

fn insert_above_active_index(doc: &Document) -> usize {
    doc.active_layer_id
        .and_then(|aid| doc.layers.iter().position(|l| l.id == aid))
        .map(|i| i + 1)
        .unwrap_or(doc.layers.len())
}

fn selection_to_mask_surface(sel: &SelectionMask, invert: bool) -> Surface {
    let mut rgba = Vec::with_capacity((sel.width as usize) * (sel.height as usize) * 4);
    for &c in &sel.coverage {
        let v = if invert { 255 - c } else { c };
        rgba.extend_from_slice(&[v, v, v, 255]);
    }
    Surface::from_rgba8(sel.width, sel.height, rgba)
        .unwrap_or_else(|_| Surface::filled(sel.width, sel.height, [255, 255, 255, 255]))
}

fn selection_bounds(sel: &SelectionMask) -> Option<(i32, i32, i32, i32)> {
    let mut min_x = sel.width;
    let mut min_y = sel.height;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    for y in 0..sel.height {
        let row = (y * sel.width) as usize;
        for x in 0..sel.width {
            if sel.coverage[row + x as usize] > 0 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if min_x <= max_x && min_y <= max_y {
        Some((
            min_x as i32,
            min_y as i32,
            (max_x + 1) as i32,
            (max_y + 1) as i32,
        ))
    } else {
        None
    }
}

fn layer_pixel_bounds(layer: &Layer, doc_w: i32, doc_h: i32) -> (i32, i32, i32, i32) {
    if let Some(s) = layer.raster_surface() {
        if s.depth() == PixelDepth::U8 {
            let (w, h) = (s.width(), s.height());
            let b = s.bytes();
            let mut min_x = w;
            let mut min_y = h;
            let mut max_x = 0u32;
            let mut max_y = 0u32;
            for y in 0..h {
                for x in 0..w {
                    if b[((y * w + x) as usize) * 4 + 3] > 0 {
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                }
            }
            if min_x <= max_x && min_y <= max_y {
                return (
                    layer.offset_x + min_x as i32,
                    layer.offset_y + min_y as i32,
                    layer.offset_x + (max_x + 1) as i32,
                    layer.offset_y + (max_y + 1) as i32,
                );
            }
        }
        return (
            layer.offset_x,
            layer.offset_y,
            layer.offset_x + s.width() as i32,
            layer.offset_y + s.height() as i32,
        );
    }
    (
        layer.offset_x,
        layer.offset_y,
        layer.offset_x + doc_w,
        layer.offset_y + doc_h,
    )
}
