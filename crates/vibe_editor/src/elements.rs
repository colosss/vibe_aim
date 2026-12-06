//! Element list UI: selection, ordering, visibility, add/remove/duplicate.

use egui::Button;
use vibe_core::model::{Element, ElementKind};

use crate::state::{self, Selection, UiState};
use crate::{EditorEffect, EditorInput, PngIntent};

pub fn show(ui: &mut egui::Ui, state: &mut UiState, input: &EditorInput) {
    ui.heading("Elements");

    let selection = state.selection;
    let mut toggle_visibility: Option<usize> = None;
    let mut move_action: Option<(usize, bool)> = None;
    let mut select: Option<Selection> = None;
    let mut center_visibility: Option<bool> = None;

    egui::ScrollArea::vertical()
        .id_salt("va_elements_scroll")
        .max_height(240.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.working.elements.is_empty() {
                ui.weak("No elements. Add a beam or a PNG.");
            }
            // Draw order: index 0 is bottom-most, so show the top-most first.
            let len = state.working.elements.len();
            for (index, element) in state.working.elements.iter().enumerate().rev() {
                let (id, visible, label) = (element.id, element.visible, element_label(element));
                ui.horizontal(|ui| {
                    let mut is_visible = visible;
                    if ui
                        .checkbox(&mut is_visible, "")
                        .on_hover_text("Visible")
                        .changed()
                    {
                        toggle_visibility = Some(index);
                    }
                    if ui
                        .selectable_label(selection == Selection::Element(id), label)
                        .clicked()
                    {
                        select = Some(Selection::Element(id));
                    }
                    if ui
                        .add_enabled(index + 1 < len, Button::new("Up").small())
                        .on_hover_text("Raise draw order")
                        .clicked()
                    {
                        move_action = Some((index, true));
                    }
                    if ui
                        .add_enabled(index > 0, Button::new("Dn").small())
                        .on_hover_text("Lower draw order")
                        .clicked()
                    {
                        move_action = Some((index, false));
                    }
                });
            }
        });

    ui.horizontal(|ui| {
        let mut is_visible = state.working.center.visible;
        if ui
            .checkbox(&mut is_visible, "")
            .on_hover_text("Center dot visible")
            .changed()
        {
            center_visibility = Some(is_visible);
        }
        if ui
            .selectable_label(selection == Selection::Center, "Center dot")
            .clicked()
        {
            select = Some(Selection::Center);
        }
    });

    let mut add_beam = false;
    let mut add_png = false;
    ui.horizontal_wrapped(|ui| {
        if ui
            .button("+ Beam")
            .on_hover_text("Add a parametric beam")
            .clicked()
        {
            add_beam = true;
        }
        if ui
            .button("+ PNG")
            .on_hover_text("Import a PNG as a new image beam")
            .clicked()
        {
            add_png = true;
        }
    });

    let mut duplicate = false;
    let mut delete = false;
    let mut toggle_selected = false;
    ui.horizontal_wrapped(|ui| {
        let has_element = matches!(state.selection, Selection::Element(_));
        if ui
            .add_enabled(has_element, Button::new("Duplicate"))
            .clicked()
        {
            duplicate = true;
        }
        if ui.add_enabled(has_element, Button::new("Delete")).clicked() {
            delete = true;
        }
        let label = if state.selected_visible() {
            "Hide"
        } else {
            "Show"
        };
        if ui.button(label).clicked() {
            toggle_selected = true;
        }
    });

    if let Some(selection) = select {
        if state.selection != selection {
            state.anchor_pick = None;
        }
        state.selection = selection;
    }

    if let Some(index) = toggle_visibility {
        let mut now_visible = None;
        let mut toggled_id = None;
        if let Some(element) = state.working.elements.get_mut(index) {
            element.visible = !element.visible;
            now_visible = Some(element.visible);
            toggled_id = Some(element.id);
        }
        if now_visible.is_some() {
            if now_visible == Some(false) && state.anchor_pick == toggled_id {
                state.anchor_pick = None;
            }
            state.mark_edited();
            state::commit_now_emit(state, input);
        }
    }

    if let Some((index, raise)) = move_action {
        if state.move_element(index, raise) {
            state.mark_edited();
            state::commit_now_emit(state, input);
        }
    }

    if let Some(visible) = center_visibility {
        state.working.center.visible = visible;
        state.mark_edited();
        state::commit_now_emit(state, input);
    }

    if add_beam {
        state.add_beam();
        state.mark_edited();
        state::commit_now_emit(state, input);
    }

    if add_png
        && state::ensure_delivered_before(
            state,
            input,
            "Apply pending edits before adding a PNG from a file.",
        )
    {
        state.begin_file_dialog();
        state::emit(state, input, EditorEffect::PickPng(PngIntent::Add));
    }

    if duplicate && state.duplicate_selected() {
        state.mark_edited();
        state::commit_now_emit(state, input);
    }

    if delete && state.remove_selected() {
        state.mark_edited();
        state::commit_now_emit(state, input);
    }

    if toggle_selected && state.toggle_selected_visible() {
        state.mark_edited();
        state::commit_now_emit(state, input);
    }
}

fn element_label(element: &Element) -> String {
    let kind = match &element.kind {
        ElementKind::Beam(_) => "Beam",
        ElementKind::ImageBeam(_) => "Image",
    };
    if element.visible {
        format!("{kind} #{}", element.id.0)
    } else {
        format!("{kind} #{} (hidden)", element.id.0)
    }
}
