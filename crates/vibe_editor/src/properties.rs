//! Selected-element property UI.

use std::ops::RangeInclusive;

use egui::{Color32, ComboBox, DragValue, RichText, Slider, Ui};
use vibe_core::geometry;
use vibe_core::image::AssetCache;
use vibe_core::model::{Beam, CenterDot, CenterShape, ElementKind, ImageBeam, Stroke};
use vibe_core::units::Rgba;

use crate::state::{self, Selection, UiState};
use crate::{EditorEffect, EditorInput, PngIntent};

pub fn show(ui: &mut Ui, state: &mut UiState, input: &EditorInput) {
    ui.heading("Properties");

    let selection = state.selection;
    let anchor_active = match selection {
        Selection::Element(id) => state.anchor_pick == Some(id),
        Selection::Center => false,
    };
    let mut changed = false;
    let mut replace_png = false;
    let mut pick_anchor = false;

    {
        let UiState {
            working, assets, ..
        } = &mut *state;

        match selection {
            Selection::Center => {
                changed = center_ui(ui, &mut working.center);
            }
            Selection::Element(id) => {
                if let Some(element) = working.elements.iter_mut().find(|element| element.id == id)
                {
                    if ui.checkbox(&mut element.visible, "Visible").changed() {
                        changed = true;
                    }
                    ui.separator();
                    match &mut element.kind {
                        ElementKind::Beam(beam) => {
                            changed |= beam_ui(ui, beam);
                        }
                        ElementKind::ImageBeam(beam) => {
                            let result = image_ui(ui, beam, assets, anchor_active);
                            changed |= result.changed;
                            replace_png = result.replace;
                            pick_anchor = result.pick;
                        }
                    }
                } else {
                    ui.colored_label(
                        Color32::from_rgb(235, 100, 100),
                        "Selected element no longer exists.",
                    );
                }
            }
        }
    }

    if changed {
        state.mark_edited();
    }

    if let Selection::Element(id) = selection {
        if !state.selected_visible() && state.anchor_pick == Some(id) {
            state.anchor_pick = None;
        }
        if pick_anchor {
            let visible = state.selected_visible();
            state.anchor_pick = if anchor_active || !visible {
                None
            } else {
                Some(id)
            };
        }
        if replace_png
            && state::ensure_delivered_before(
                state,
                input,
                "Apply pending edits before replacing the PNG.",
            )
        {
            state.begin_file_dialog();
            state::emit(state, input, EditorEffect::PickPng(PngIntent::Replace(id)));
        }
    }
}

fn center_ui(ui: &mut Ui, center: &mut CenterDot) -> bool {
    let mut changed = false;

    changed |= ui.checkbox(&mut center.visible, "Visible").changed();
    ui.separator();

    let previous_kind = if matches!(&center.shape, CenterShape::Ellipse) {
        0
    } else {
        1
    };
    let mut kind = previous_kind;
    ui.horizontal(|ui| {
        ui.label("Shape");
        ComboBox::from_id_salt("va_center_shape")
            .selected_text(if kind == 0 { "Ellipse" } else { "Rounded rect" })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut kind, 0, "Ellipse");
                ui.selectable_value(&mut kind, 1, "Rounded rect");
            });
    });

    if kind != previous_kind {
        changed = true;
        center.shape = if kind == 0 {
            CenterShape::Ellipse
        } else {
            let radius = match &center.shape {
                CenterShape::RoundedRect { corner_radius_px } => *corner_radius_px,
                CenterShape::Ellipse => 0.0,
            };
            CenterShape::RoundedRect {
                corner_radius_px: radius,
            }
        };
    }

    changed |= drag(ui, "Width (px)", &mut center.width_px, 0.5, 0.0..=1_024.0);
    changed |= drag(ui, "Height (px)", &mut center.height_px, 0.5, 0.0..=1_024.0);

    let width = center.width_px;
    let height = center.height_px;
    if let CenterShape::RoundedRect { corner_radius_px } = &mut center.shape {
        changed |= drag(
            ui,
            "Corner radius (px)",
            corner_radius_px,
            0.5,
            0.0..=1_024.0,
        );
        *corner_radius_px = geometry::clamp_corner_radius(*corner_radius_px, width, height);
    }

    ui.separator();
    changed |= edit_color(ui, "Color", &mut center.color);
    changed |= slider(ui, "Opacity", &mut center.opacity, 0.0..=1.0);
    ui.separator();
    changed |= stroke_ui(ui, &mut center.stroke);

    changed
}

fn beam_ui(ui: &mut Ui, beam: &mut Beam) -> bool {
    let mut changed = false;

    changed |= drag(ui, "Length (px)", &mut beam.length_px, 0.5, 0.0..=4_096.0);
    changed |= drag(
        ui,
        "Thickness (px)",
        &mut beam.thickness_px,
        0.25,
        1.0..=512.0,
    );
    changed |= drag(ui, "Angle (deg)", &mut beam.angle_deg, 0.5, 0.0..=360.0);
    changed |= drag(
        ui,
        "Distance (px)",
        &mut beam.distance_px,
        0.5,
        0.0..=8_192.0,
    );
    changed |= drag(
        ui,
        "Rotation (deg)",
        &mut beam.rotation_deg,
        0.5,
        -180.0..=180.0,
    );
    changed |= drag(
        ui,
        "Corner radius (px)",
        &mut beam.corner_radius_px,
        0.5,
        0.0..=4_096.0,
    );

    if changed {
        beam.angle_deg = geometry::normalize_angle_deg(beam.angle_deg);
        beam.rotation_deg = geometry::normalize_rotation_deg(beam.rotation_deg);
        beam.corner_radius_px =
            geometry::clamp_corner_radius(beam.corner_radius_px, beam.length_px, beam.thickness_px);
    }

    ui.separator();
    changed |= edit_color(ui, "Color", &mut beam.color);
    changed |= slider(ui, "Opacity", &mut beam.opacity, 0.0..=1.0);
    ui.separator();
    changed |= stroke_ui(ui, &mut beam.stroke);

    changed
}

struct ImageEditResult {
    changed: bool,
    replace: bool,
    pick: bool,
}

fn image_ui(
    ui: &mut Ui,
    beam: &mut ImageBeam,
    assets: &AssetCache,
    anchor_active: bool,
) -> ImageEditResult {
    let mut changed = false;
    let mut replace = false;
    let mut pick = false;

    changed |= drag(ui, "Width (px)", &mut beam.size_px.x, 0.5, 1.0..=4_096.0);
    changed |= drag(ui, "Height (px)", &mut beam.size_px.y, 0.5, 1.0..=4_096.0);
    changed |= drag(
        ui,
        "Position X (px)",
        &mut beam.position_px.x,
        0.5,
        -8_192.0..=8_192.0,
    );
    changed |= drag(
        ui,
        "Position Y (px)",
        &mut beam.position_px.y,
        0.5,
        -8_192.0..=8_192.0,
    );
    changed |= drag(
        ui,
        "Rotation (deg)",
        &mut beam.rotation_deg,
        0.5,
        -180.0..=180.0,
    );
    changed |= slider(ui, "Opacity", &mut beam.opacity, 0.0..=1.0);

    ui.separator();
    ui.label(RichText::new("Anchor (normalized)").strong());
    changed |= drag(ui, "Anchor X", &mut beam.anchor_norm.x, 0.01, 0.0..=1.0);
    changed |= drag(ui, "Anchor Y", &mut beam.anchor_norm.y, 0.01, 0.0..=1.0);

    if changed {
        beam.rotation_deg = geometry::normalize_rotation_deg(beam.rotation_deg);
        beam.anchor_norm.x = beam.anchor_norm.x.clamp(0.0, 1.0);
        beam.anchor_norm.y = beam.anchor_norm.y.clamp(0.0, 1.0);
    }

    let anchor_label = if anchor_active {
        "Cancel anchor pick"
    } else {
        "Pick anchor on preview"
    };
    if ui.button(anchor_label).clicked() {
        pick = true;
    }
    if ui.button("Replace PNG…").clicked() {
        replace = true;
    }

    ui.separator();
    if let Some(image) = assets.get(beam.asset) {
        ui.label(format!("Source: {}×{} px", image.width, image.height));
    } else {
        ui.colored_label(Color32::from_rgb(235, 100, 100), "PNG asset is not loaded.");
    }
    ui.label(format!("Asset #{}", beam.asset.0));

    ImageEditResult {
        changed,
        replace,
        pick,
    }
}

fn stroke_ui(ui: &mut Ui, stroke: &mut Option<Stroke>) -> bool {
    let mut changed = false;

    let mut enabled = stroke.is_some();
    if ui.checkbox(&mut enabled, "Stroke").changed() {
        *stroke = if enabled {
            Some(default_stroke())
        } else {
            None
        };
        changed = true;
    }

    if let Some(stroke) = stroke {
        changed |= edit_color(ui, "Stroke color", &mut stroke.color);
        changed |= slider(ui, "Stroke opacity", &mut stroke.opacity, 0.0..=1.0);
        changed |= drag(
            ui,
            "Stroke thickness (px)",
            &mut stroke.thickness_px,
            0.1,
            0.0..=64.0,
        );
    }

    changed
}

fn default_stroke() -> Stroke {
    Stroke {
        color: Rgba {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        },
        opacity: 1.0,
        thickness_px: 1.0,
    }
}

fn edit_color(ui: &mut Ui, label: &str, color: &mut Rgba) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        let mut srgba = Color32::from_rgba_unmultiplied(color.r, color.g, color.b, color.a);
        let response = egui::color_picker::color_edit_button_srgba(
            ui,
            &mut srgba,
            egui::color_picker::Alpha::OnlyBlend,
        );
        if response.changed() {
            let [r, g, b, a] = srgba.to_srgba_unmultiplied();
            *color = Rgba { r, g, b, a };
            true
        } else {
            false
        }
    })
    .inner
}

fn slider(ui: &mut Ui, label: &str, value: &mut f32, range: RangeInclusive<f32>) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(Slider::new(value, range).show_value(true)).changed()
    })
    .inner
}

fn drag(ui: &mut Ui, label: &str, value: &mut f32, speed: f64, range: RangeInclusive<f32>) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(
            DragValue::new(value)
                .speed(speed)
                .range(range)
                .clamp_existing_to_range(false)
                .max_decimals(2),
        )
        .changed()
    })
    .inner
}
