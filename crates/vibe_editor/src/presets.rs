//! Preset list and preset-level CRUD controls.

use egui::{Button, Color32, ComboBox, Ui};
use vibe_core::ids::PresetId;
use vibe_core::model::EdgeMode;

use crate::state::{self, ModalState, NameTarget, PendingAction, UiState};
use crate::{EditorEffect, EditorInput, StartMode};

pub fn show(ui: &mut Ui, state: &mut UiState, input: &EditorInput, ctx: &egui::Context) {
    ui.heading("Presets");
    let busy = state.awaiting_save.is_some() || state.save_in_flight;
    let syncing = state.awaiting_echo;
    let valid = vibe_core::validate::validate_preset(&state.working).is_ok();
    ui.label(format!(
        "Current: {} ({})",
        state.working.name, state.working.id.0
    ));
    if state.is_dirty() {
        ui.colored_label(Color32::from_rgb(230, 190, 80), "Unsaved changes");
    }

    let mut edges = state.working.edge_mode;
    ui.add_enabled_ui(!busy, |ui| {
        ui.horizontal(|ui| {
            ui.label("Edges");
            ComboBox::from_id_salt("va_edge_mode")
                .selected_text(match edges {
                    EdgeMode::AntiAliased => "Anti-aliased",
                    EdgeMode::Crisp => "Crisp",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut edges, EdgeMode::AntiAliased, "Anti-aliased");
                    ui.selectable_value(&mut edges, EdgeMode::Crisp, "Crisp");
                });
        });
    });
    if edges != state.working.edge_mode {
        state.working.edge_mode = edges;
        state.mark_edited();
    }

    let current_id = state.working.id.clone();
    let mut open_request: Option<PresetId> = None;

    egui::ScrollArea::vertical()
        .id_salt("va_presets_scroll")
        .max_height(180.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.presets.is_empty() {
                ui.weak("No saved presets yet.");
            }
            for summary in &state.presets {
                let selected = summary.id == current_id;
                let label = if selected && state.is_dirty() {
                    format!("{} *", summary.name)
                } else {
                    summary.name.clone()
                };
                if ui.selectable_label(selected, label).clicked() && !selected {
                    open_request = Some(summary.id.clone());
                }
            }
        });

    if let Some(id) = open_request {
        state::request_action(state, input, ctx, PendingAction::OpenPreset(id));
    }

    let mut save = false;
    let mut save_as = false;
    let mut rename = false;
    let mut duplicate = false;
    let mut delete = false;
    let mut discard = false;
    let mut import = false;
    let mut export = false;
    let mut new_mode: Option<StartMode> = None;

    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(!busy, |ui| {
            if ui
                .add_enabled(valid, Button::new("Save"))
                .on_hover_text("Fix validation errors first")
                .clicked()
            {
                save = true;
            }
            if ui
                .add_enabled(valid, Button::new("Save As…"))
                .on_hover_text("Fix validation errors first")
                .clicked()
            {
                save_as = true;
            }
            if ui.button("Rename…").clicked() {
                rename = true;
            }
            if ui.button("Duplicate").clicked() {
                duplicate = true;
            }
            if ui.button("Delete…").clicked() {
                delete = true;
            }
            if ui
                .add_enabled(state.is_dirty(), Button::new("Discard"))
                .on_hover_text("Discard unsaved changes")
                .clicked()
            {
                discard = true;
            }
        });
    });

    ui.horizontal_wrapped(|ui| {
        ui.add_enabled_ui(!busy, |ui| {
            if ui.button("Import…").clicked() {
                import = true;
            }
            if ui
                .add_enabled(valid && !syncing, Button::new("Export…"))
                .on_hover_text("Export the current draft; waits for pending changes")
                .clicked()
            {
                export = true;
            }
            ui.menu_button("New preset", |ui| {
                if ui.button("Four beams").clicked() {
                    new_mode = Some(StartMode::FourBeams);
                    ui.close();
                }
                if ui.button("Empty composition").clicked() {
                    new_mode = Some(StartMode::Empty);
                    ui.close();
                }
            });
        });
    });

    if save {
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
        }
    }

    if save_as {
        state.modal = Some(ModalState::Name {
            target: NameTarget::SaveAs,
            buffer: format!("{} copy", state.working.name),
        });
    }

    if rename {
        state.modal = Some(ModalState::Name {
            target: NameTarget::Rename,
            buffer: state.working.name.clone(),
        });
    }

    if duplicate {
        let id = state.working.id.clone();
        if state::ensure_delivered_before(
            state,
            input,
            "Apply pending edits before duplicating the preset.",
        ) {
            state::emit(state, input, EditorEffect::Duplicate(id));
        }
    }

    if delete {
        state.modal = Some(ModalState::DeletePreset(state.working.id.clone()));
    }

    if discard && state::emit(state, input, EditorEffect::DiscardChanges) {
        state.discard_local(input);
    }

    if import && !state.save_in_flight && !state.file_dialog_pending {
        // Import adds a preset and never replaces the current draft, so unsaved
        // edits are kept; this only avoids opening a second dialog.
        state::emit(state, input, EditorEffect::ImportPreset);
    }

    if export
        && state::ensure_delivered_before(
            state,
            input,
            "Apply pending edits before exporting the preset.",
        )
    {
        // Export reads the controller's committed draft; `ensure_delivered_before`
        // has already delivered pending local edits. It does not mutate the
        // draft, so editing stays allowed.
        state::emit(state, input, EditorEffect::ExportPreset);
    }

    if let Some(mode) = new_mode {
        state::request_action(state, input, ctx, PendingAction::NewPreset(mode));
    }
}
