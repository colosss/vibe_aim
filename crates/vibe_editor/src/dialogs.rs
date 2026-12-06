//! Modal dialogs: unsaved changes, delete confirmation, name prompts.

use egui::{Button, Color32, Id, Modal, TextEdit};
use vibe_core::ids::PresetId;

use crate::state::{self, ModalState, NameTarget, PendingAction, UiState};
use crate::{EditorEffect, EditorInput};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    Save,
    Discard,
    Cancel,
}

pub fn show(ctx: &egui::Context, state: &mut UiState, input: &EditorInput) {
    let Some(modal) = state.modal.take() else {
        return;
    };

    match modal {
        ModalState::Unsaved(action) => show_unsaved(ctx, state, input, action),
        ModalState::DeletePreset(id) => show_delete(ctx, state, input, id),
        ModalState::Name { target, buffer } => show_name(ctx, state, input, target, buffer),
    }
}

fn show_unsaved(
    ctx: &egui::Context,
    state: &mut UiState,
    input: &EditorInput,
    action: PendingAction,
) {
    let mut decision: Option<Decision> = None;

    let response = Modal::new(Id::unique("va_unsaved_modal")).show(ctx, |ui| {
        ui.heading("Unsaved changes");
        ui.label(format!(
            "Save changes to \"{}\" before continuing?",
            state.working.name
        ));
        ui.add_space(8.0);
        let valid = vibe_core::validate::validate_preset(&state.working).is_ok();
        ui.horizontal(|ui| {
            if ui.add_enabled(valid, Button::new("Save")).clicked() {
                decision = Some(Decision::Save);
            }
            if ui.button("Discard").clicked() {
                decision = Some(Decision::Discard);
            }
            if ui.button("Cancel").clicked() {
                decision = Some(Decision::Cancel);
            }
        });
        if !valid {
            ui.colored_label(
                Color32::from_rgb(235, 100, 100),
                "Fix validation errors before saving, or discard the changes.",
            );
        }
    });

    if decision.is_none() && response.should_close() {
        decision = Some(Decision::Cancel);
    }

    match decision {
        Some(Decision::Save) => {
            let preset = state.working.clone();
            let base_revision = state.synced_revision;
            if state::emit(
                state,
                input,
                EditorEffect::Save {
                    preset,
                    base_revision,
                },
            ) {
                state.prepare_save(input);
                state.awaiting_save = Some((action, input.draft_revision));
            } else {
                // Keep the dialog open so the user can retry once the
                // controller channel is available again.
                state.modal = Some(ModalState::Unsaved(action));
            }
        }
        Some(Decision::Discard) => {
            if state::emit(state, input, EditorEffect::DiscardChanges) {
                state.discard_local(input);
                state::perform_action(state, input, ctx, action);
            } else {
                state.modal = Some(ModalState::Unsaved(action));
            }
        }
        Some(Decision::Cancel) => {
            // Cancel closes the dialog and forgets the deferred action.
        }
        None => {
            state.modal = Some(ModalState::Unsaved(action));
        }
    }
}

fn show_delete(ctx: &egui::Context, state: &mut UiState, input: &EditorInput, id: PresetId) {
    let mut confirm = false;
    let mut cancel = false;
    let deleting_current = state.working.id == id;
    let current_dirty = deleting_current && state.is_dirty();

    let response = Modal::new(Id::unique("va_delete_modal")).show(ctx, |ui| {
        ui.heading("Delete preset");
        ui.label(format!(
            "Delete \"{}\"? This cannot be undone.",
            state.working.name
        ));
        if current_dirty {
            ui.colored_label(
                Color32::from_rgb(230, 190, 80),
                "The current preset has unsaved changes; they will be discarded.",
            );
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Delete").clicked() {
                confirm = true;
            }
            if ui.button("Cancel").clicked() {
                cancel = true;
            }
        });
    });

    let should_close = response.should_close();
    if confirm {
        if current_dirty && !state::emit(state, input, EditorEffect::DiscardChanges) {
            state.modal = Some(ModalState::DeletePreset(id));
            return;
        }
        if current_dirty {
            state.discard_local(input);
        }
        if state::emit(state, input, EditorEffect::Delete(id.clone())) {
            state.modal = None;
        } else {
            state.modal = Some(ModalState::DeletePreset(id));
        }
    } else if cancel || should_close {
        state.modal = None;
    } else {
        state.modal = Some(ModalState::DeletePreset(id));
    }
}

fn show_name(
    ctx: &egui::Context,
    state: &mut UiState,
    input: &EditorInput,
    target: NameTarget,
    buffer: String,
) {
    let mut buffer = buffer;
    let mut accept = false;
    let mut cancel = false;

    let title = match target {
        NameTarget::SaveAs => "Save preset as",
        NameTarget::Rename => "Rename preset",
    };

    let response = Modal::new(Id::unique("va_name_modal")).show(ctx, |ui| {
        ui.heading(title);
        ui.label("Preset name");
        let edit = ui.add(TextEdit::singleline(&mut buffer).hint_text("Preset name"));
        if ui.memory(|memory| memory.focused().is_none()) {
            edit.request_focus();
        }
        let name_validation = vibe_core::validate::validate_preset_name(buffer.trim());
        let valid = name_validation.is_ok();
        ui.horizontal(|ui| {
            if ui.add_enabled(valid, Button::new("OK")).clicked() {
                accept = true;
            }
            if ui.button("Cancel").clicked() {
                cancel = true;
            }
        });
        if let Err(error) = &name_validation {
            ui.colored_label(Color32::from_rgb(235, 100, 100), format!("{error}"));
        }
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        if valid && enter && edit.has_focus() {
            accept = true;
        }
    });

    let should_close = response.should_close();

    if accept {
        let name = buffer.trim().to_string();
        match target {
            NameTarget::SaveAs => {
                let preset = state.working.clone();
                let base_revision = state.synced_revision;
                if state::emit(
                    state,
                    input,
                    EditorEffect::SaveAs {
                        preset,
                        name,
                        base_revision,
                    },
                ) {
                    state.prepare_save_as(input);
                    state.awaiting_save = None;
                    state.modal = None;
                } else {
                    state.modal = Some(ModalState::Name { target, buffer });
                }
            }
            NameTarget::Rename => {
                let id = state.working.id.clone();
                // The controller owns the draft. Do not rename the local copy
                // optimistically: a rejected rename would otherwise diverge
                // from the authoritative preset. The echo updates the mirror.
                if state::emit(state, input, EditorEffect::RenamePreset(id, name)) {
                    state.modal = None;
                } else {
                    state.modal = Some(ModalState::Name { target, buffer });
                }
            }
        }
    } else if cancel || should_close {
        state.modal = None;
    } else {
        state.modal = Some(ModalState::Name { target, buffer });
    }
}
