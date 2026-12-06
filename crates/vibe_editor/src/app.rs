//! eframe application shell and editor layout.
//!
//! The editor keeps a transient mirror in [`UiState`]. The controller publishes
//! authoritative snapshots through [`EditorBridge`]; the editor commits local
//! edits with `EditorEffect::OverlayDirty`.

use std::path::PathBuf;

use eframe::egui;
use vibe_core::geometry;
use vibe_core::ids::ElementId;
use vibe_core::model::ElementKind;
use vibe_core::units::Vec2;

use crate::state::{self, PendingAction, UiState};
use crate::{dialogs, elements, hotkeys, presets, preview, properties, toolbar};
use crate::{EditorBridge, EditorInput};

/// eframe application shell for the editor.
pub struct EditorApp {
    bridge: EditorBridge,
    state: Option<UiState>,
    quitting: bool,
    /// Tracks that we have asked the OS window to stay hidden until the first
    /// snapshot is published. `eframe` shows a window after its first painted
    /// frame regardless of `ViewportBuilder::with_visible(false)`, so the
    /// editor must explicitly re-hide itself until there is state to draw.
    window_hidden: bool,
}

impl EditorApp {
    /// Builds the app around the bridge created in the eframe creation hook.
    pub fn new(bridge: EditorBridge) -> Self {
        Self {
            bridge,
            state: None,
            quitting: false,
            window_hidden: false,
        }
    }
}

impl eframe::App for EditorApp {
    /// Runs before every `ui` and also while the window is hidden when a
    /// repaint was requested (for example by `EditorBridge::publish`).
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let show = self.bridge.take_show();
        if self.bridge.take_quit() {
            self.quitting = true;
        }

        if self.quitting {
            if !ctx.input(|i| i.viewport().close_requested()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }

        let snapshot = self.bridge.snapshot();
        match visibility_command(show, snapshot.is_some(), self.window_hidden) {
            Some(true) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                // While hidden, eframe only runs `logic`; ask for a full pass so
                // the now-visible window is painted with the editor instead of
                // waiting for an unrelated input event.
                ctx.request_repaint();
                self.window_hidden = false;
            }
            Some(false) => {
                // No controller snapshot yet. eframe makes the freshly created
                // window visible after the first painted frame even though it
                // was built with `with_visible(false)`, which would otherwise
                // leave the user staring at an empty (black) editor. Keep it
                // hidden until the first `publish` so the window only appears
                // with real content.
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                self.window_hidden = true;
            }
            None => {}
        }

        let Some(input) = snapshot else {
            return;
        };

        let close_requested = ctx.input(|i| i.viewport().close_requested());

        let state = self.state.get_or_insert_with(|| UiState::new(&input));
        // Compute before `sync`: "active editing" means a text field owns focus
        // and keyboard input arrived this frame. Persistent egui focus alone
        // would otherwise keep a controller echo from ever being applied.
        state.editing_text = ctx.egui_wants_keyboard_input()
            && ctx.input(|input_state| {
                input_state.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key { pressed: true, .. }
                            | egui::Event::Text(_)
                            | egui::Event::Paste(_)
                    )
                })
            });
        state.publish_generation = self.bridge.publish_generation();
        state.sync(&input);
        state.observe_publish(self.bridge.publish_generation());

        if let Some(action) = state.take_resolved_save(&input) {
            state::perform_action(state, &input, ctx, action);
        }

        if close_requested {
            // A user close hides the editor; the process stays in the tray.
            // `EditorBridge::request_quit` bypasses this path. While a modal is
            // open, keep it and ignore the window close so the user's pending
            // decision is not replaced by a different dialog.
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if state.modal.is_none() {
                state::request_action(state, &input, ctx, PendingAction::Close);
            }
        }
    }

    /// Visible path: only paint once the controller has published input.
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.quitting {
            return;
        }

        let Some(input) = self.bridge.snapshot() else {
            // The window is hidden until the first publish, but if it is shown
            // before then, paint an explicit diagnostic instead of a black
            // surface so a missing handoff is visible rather than silent.
            show_waiting(ui);
            return;
        };
        let state = self.state.get_or_insert_with(|| UiState::new(&input));
        state.publish_generation = self.bridge.publish_generation();

        show_editor(ui, state, &input);
    }
}

/// Decides the OS-window visibility command for this frame.
///
/// Returns `Some(true)` to show the window, `Some(false)` to hide it, or
/// `None` to leave it unchanged. The editor must never be presented before the
/// controller has published a snapshot, otherwise eframe's automatic first-show
/// leaves an empty black surface on screen.
fn visibility_command(show: bool, has_snapshot: bool, window_hidden: bool) -> Option<bool> {
    if !has_snapshot {
        if window_hidden {
            None
        } else {
            Some(false)
        }
    } else if show || window_hidden {
        Some(true)
    } else {
        None
    }
}

/// Paints a fallback message when the controller has not published input yet.
fn show_waiting(ui: &mut egui::Ui) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.centered_and_justified(|ui| {
            ui.label("Vibe Aim — waiting for editor state…");
        });
    });
}

/// Lays out the full editor: toolbar, preset/object panels, preview, and
/// properties. Split out of [`EditorApp::ui`] so it can be exercised headlessly
/// in tests without an `eframe::Frame`.
fn show_editor(ui: &mut egui::Ui, state: &mut UiState, input: &EditorInput) {
    let ctx = ui.ctx().clone();

    egui::Panel::top("va_toolbar").show(ui, |ui| {
        toolbar::show(ui, state, input, &ctx);
    });

    egui::Panel::bottom("va_status").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Draft revision {}", state.synced_revision));
            ui.separator();
            ui.label(format!(
                "Preview {}×{}",
                state.preview.width, state.preview.height
            ));
            ui.separator();
            ui.label(format!("{} element(s)", state.working.elements.len()));
            if let Err(error) = vibe_core::validate::validate_preset(&state.working) {
                ui.separator();
                ui.colored_label(
                    egui::Color32::from_rgb(235, 100, 100),
                    format!("Invalid draft: {error}"),
                );
            }
            if let Some(error) = &state.last_emit_error {
                ui.separator();
                ui.colored_label(egui::Color32::from_rgb(235, 100, 100), error.as_str());
            }
            if let Some(status) = &state.status {
                ui.separator();
                ui.colored_label(egui::Color32::from_rgb(230, 190, 80), status.as_str());
            }
        });
    });

    egui::Panel::left("va_left")
        .resizable(true)
        .default_size(280.0)
        .min_size(220.0)
        .max_size(460.0)
        .show(ui, |ui| {
            presets::show(ui, state, input, &ctx);
            ui.separator();
            let editable = state.can_edit();
            ui.add_enabled_ui(editable, |ui| elements::show(ui, state, input));
        });

    egui::Panel::right("va_right")
        .resizable(true)
        .default_size(320.0)
        .min_size(240.0)
        .max_size(520.0)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("va_properties_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let editable = state.can_edit();
                    ui.add_enabled_ui(editable, |ui| properties::show(ui, state, input));
                });
        });

    let clicked = egui::CentralPanel::default()
        .show(ui, |ui| preview::show(ui, state))
        .inner;
    if state.can_edit() {
        if let (Some(composition), Some(id)) = (clicked, state.anchor_pick) {
            apply_anchor_click(state, input, id, composition);
            // The click was handled after the preview was painted; repaint
            // so the moved anchor is visible immediately.
            ctx.request_repaint();
        }
    }

    hotkeys::show_window(&ctx, state, input);
    dialogs::show(&ctx, state, input);

    if state.modal.is_none() && state.can_edit() {
        let dropped: Vec<PathBuf> = ctx.input(|input_state| {
            input_state
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty()
            && state::ensure_delivered_before(
                state,
                input,
                "Apply pending edits before adding a PNG from a file.",
            )
        {
            // Adding an asset is an asynchronous file operation; block
            // editing until the controller applies it so a stale full-preset
            // commit cannot overwrite the new element.
            state.begin_direct_file_op();
            for path in dropped {
                state::emit(state, input, crate::EditorEffect::AddAsset(path));
            }
        }
    }

    state::flush_commit(state, input, &ctx);
}

/// Applies a click in composition space to the selected image's anchor.
///
/// The click is inverse-rotated around the current position and converted to a
/// normalized image coordinate. Only `anchor_norm` changes, matching the
/// specification's click-to-pick behavior.
fn apply_anchor_click(state: &mut UiState, input: &EditorInput, id: ElementId, composition: Vec2) {
    let mut changed = false;

    if let Some(element) = state
        .working
        .elements
        .iter_mut()
        .find(|element| element.id == id)
    {
        if let ElementKind::ImageBeam(beam) = &mut element.kind {
            if beam.size_px.x > 0.0 && beam.size_px.y > 0.0 {
                let relative = Vec2 {
                    x: composition.x - beam.position_px.x,
                    y: composition.y - beam.position_px.y,
                };
                let local = geometry::rotate_vec(relative, -beam.rotation_deg);
                beam.anchor_norm = Vec2 {
                    x: (beam.anchor_norm.x + local.x / beam.size_px.x).clamp(0.0, 1.0),
                    y: (beam.anchor_norm.y + local.y / beam.size_px.y).clamp(0.0, 1.0),
                };
                changed = true;
            }
        }
    }

    if changed {
        state.anchor_pick = None;
        state.mark_edited();
        state::commit_now_emit(state, input);
    }
}

/// Creation hook: builds the [`EditorBridge`] from the fresh
/// `egui::Context`, hands a clone to `on_bridge` for the controller, and
/// returns the [`EditorApp`]. The bridge exists before the first frame and
/// before `on_bridge` returns.
pub fn app_creator(on_bridge: impl FnOnce(EditorBridge) + 'static) -> eframe::AppCreator<'static> {
    Box::new(move |cc| {
        let bridge = EditorBridge::new(cc.egui_ctx.clone());
        on_bridge(bridge.clone());
        let app: Box<dyn eframe::App> = Box::new(EditorApp::new(bridge));
        Ok(app)
    })
}

/// Native options for a hidden editor window. It becomes visible on the
/// first publish via `ViewportCommand::Visible(true)`.
fn hidden_native_options() -> eframe::Result<eframe::NativeOptions> {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/vibe-aim.png"))
        .map_err(|error| eframe::Error::AppCreation(Box::new(error)))?;
    Ok(eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Vibe Aim")
            .with_icon(icon)
            .with_visible(false)
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([800.0, 600.0]),
        ..Default::default()
    })
}

/// Launches the hidden editor window through eframe 0.38.
pub fn run_hidden(
    app_name: &str,
    on_bridge: impl FnOnce(EditorBridge) + 'static,
) -> eframe::Result {
    eframe::run_native(app_name, hidden_native_options()?, app_creator(on_bridge))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use vibe_core::ids::PresetId;
    use vibe_core::image::AssetCache;
    use vibe_core::model::{Beam, CenterDot, CenterShape, EdgeMode, Element, Preset};
    use vibe_core::settings::HotkeyConfig;
    use vibe_core::units::Rgba;

    fn sample_preset() -> Preset {
        Preset {
            schema_version: 1,
            id: PresetId("test".to_string()),
            name: "Test".to_string(),
            center: CenterDot {
                visible: true,
                shape: CenterShape::Ellipse,
                width_px: 4.0,
                height_px: 4.0,
                color: Rgba {
                    r: 255,
                    g: 255,
                    b: 255,
                    a: 255,
                },
                opacity: 1.0,
                stroke: None,
            },
            elements: vec![Element {
                id: ElementId::new(1),
                visible: true,
                kind: ElementKind::Beam(Beam {
                    length_px: 12.0,
                    thickness_px: 2.0,
                    color: Rgba {
                        r: 255,
                        g: 255,
                        b: 255,
                        a: 255,
                    },
                    opacity: 1.0,
                    stroke: None,
                    angle_deg: 0.0,
                    distance_px: 4.0,
                    rotation_deg: 0.0,
                    corner_radius_px: 0.0,
                }),
            }],
            edge_mode: EdgeMode::AntiAliased,
        }
    }

    fn sample_input() -> EditorInput {
        EditorInput {
            preset: sample_preset(),
            draft_revision: 1,
            assets: Arc::new(AssetCache::new()),
            presets: Vec::new(),
            monitors: Vec::new(),
            selected_monitor: None,
            overlay_visible: true,
            dirty: false,
            platform_error: None,
            hotkeys: HotkeyConfig::default(),
            events: None,
        }
    }

    fn collect_text(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
        shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_string()),
                _ => None,
            })
            .collect()
    }

    /// Regression guard for the black-window symptom: a published snapshot must
    /// lay out and paint the real editor (toolbar, preset/object panels, preview,
    /// properties), not an empty surface.
    #[test]
    fn published_state_lays_out_all_editor_panels() {
        let input = sample_input();
        let mut state = UiState::new(&input);
        let ctx = egui::Context::default();
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
        let raw = egui::RawInput {
            screen_rect: Some(viewport),
            max_texture_side: Some(8192),
            ..Default::default()
        };

        let mut output = ctx.run_ui(raw, |ui| show_editor(ui, &mut state, &input));
        // Headless test: there is no renderer to apply the atlas updates, so
        // drop them explicitly instead of tripping the `TexturesDelta` guard.
        output.textures_delta.clear();

        assert!(
            !output.shapes.is_empty(),
            "editor frame produced no shapes (black surface)"
        );

        let texts = collect_text(&output.shapes);
        for expected in [
            "Vibe Aim",
            "Presets",
            "Elements",
            "Properties",
            "Draft revision",
        ] {
            assert!(
                texts.iter().any(|text| text.contains(expected)),
                "missing `{expected}` in editor text: {texts:?}"
            );
        }

        // Each panel must reserve and paint its own band of the viewport.
        let paints_in = |band: &dyn Fn(egui::Rect) -> bool| {
            output
                .shapes
                .iter()
                .any(|clipped| band(clipped.shape.visual_bounding_rect()))
        };
        assert!(
            paints_in(&|rect| rect.min.y < 60.0),
            "no toolbar content in the top band"
        );
        assert!(
            paints_in(&|rect| rect.min.x < 60.0),
            "no preset/object panel content in the left band"
        );
        assert!(
            paints_in(&|rect| rect.max.x > viewport.max.x - 60.0),
            "no properties content in the right band"
        );
        assert!(
            paints_in(&|rect| rect.max.y > viewport.max.y - 40.0),
            "no status bar in the bottom band"
        );
    }

    /// The window must stay hidden until the first snapshot is published, then
    /// be shown and repainted. Otherwise eframe's automatic first-show presents
    /// an empty editor before any state exists.
    #[test]
    fn visibility_is_hidden_until_published() {
        // No snapshot yet: hide once, then leave it hidden.
        assert_eq!(visibility_command(false, false, false), Some(false));
        assert_eq!(visibility_command(false, false, true), None);
        // First publish while hidden: show (even if the show flag was already
        // consumed on an earlier logic pass).
        assert_eq!(visibility_command(true, true, true), Some(true));
        assert_eq!(visibility_command(false, true, true), Some(true));
        // Already visible: do not resend the command on a plain logic pass.
        assert_eq!(visibility_command(false, true, false), None);
        // A publish always (re)shows the window, e.g. after the user closed it.
        assert_eq!(visibility_command(true, true, false), Some(true));
    }
}
