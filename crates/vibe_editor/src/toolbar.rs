//! Top toolbar: preset identity, monitor, overlay toggle, hotkeys, close.

use egui::{Color32, ComboBox, Ui};

use crate::state::{self, PendingAction, UiState};
use crate::{EditorEffect, EditorInput};

pub fn show(ui: &mut Ui, state: &mut UiState, input: &EditorInput, ctx: &egui::Context) {
    ui.horizontal_wrapped(|ui| {
        ui.heading("Vibe Aim");
        ui.separator();
        ui.label(format!("Preset: {}", state.working.name));
        if state.awaiting_save.is_some() || state.save_in_flight {
            ui.weak("Saving…");
        } else if state.is_dirty() {
            ui.colored_label(Color32::from_rgb(230, 190, 80), "• Unsaved");
        } else {
            ui.weak("Saved");
        }

        ui.separator();
        let selected_text = match &state.selected_monitor {
            Some(id) => state
                .monitors
                .iter()
                .find(|monitor| &monitor.id == id)
                .map(|monitor| monitor.device_name.clone())
                .unwrap_or_else(|| id.0.clone()),
            None => "Primary monitor".to_string(),
        };

        let mut monitor_pick = None;
        ComboBox::from_id_salt("va_monitor")
            .selected_text(selected_text)
            .show_ui(ui, |ui| {
                if state.monitors.is_empty() {
                    ui.weak("No monitors reported");
                }
                for monitor in &state.monitors {
                    let label = format!(
                        "{} — {}×{}{}",
                        monitor.device_name,
                        monitor.width_px(),
                        monitor.height_px(),
                        if monitor.primary { " (primary)" } else { "" }
                    );
                    if ui
                        .selectable_label(
                            state.selected_monitor.as_ref() == Some(&monitor.id),
                            label,
                        )
                        .clicked()
                    {
                        monitor_pick = Some(monitor.id.clone());
                    }
                }
            });
        if let Some(id) = monitor_pick {
            state::emit(state, input, EditorEffect::SelectMonitor(id));
        }

        ui.separator();
        let overlay_label = if state.overlay_visible {
            "Hide overlay"
        } else {
            "Show overlay"
        };
        if ui.button(overlay_label).clicked() {
            let next = !state.overlay_visible;
            state::emit(state, input, EditorEffect::ToggleOverlay(next));
        }
        if ui.button("Hotkeys…").clicked() {
            state.show_hotkeys = true;
        }
        if ui.button("Close").clicked() {
            state::request_action(state, input, ctx, PendingAction::Close);
        }
    });

    if let Some(error) = &state.platform_error {
        ui.colored_label(Color32::from_rgb(235, 100, 100), error.as_str());
    }
    if let Some(error) = &state.last_emit_error {
        ui.colored_label(Color32::from_rgb(235, 100, 100), error.as_str());
    }
    if let Some(status) = &state.status {
        ui.colored_label(Color32::from_rgb(230, 190, 80), status.as_str());
    }
}
