//! Controller thread: the authoritative draft, store operations, overlay
//! rendering, and editor-effect dispatch.
//!
//! The controller owns the single `Receiver<AppEvent>` and the only `Store`.
//! It renders the committed draft with the same `vibe_render::render` used by
//! the editor preview, sends overlay commands to the platform thread, and
//! publishes editor snapshots through `EditorBridge`.

use std::collections::{BTreeMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

use vibe_core::events::{
    AppEvent, EditorEvent, FileDialogRequest, HotkeySlot, PlatformEvent, PngIntent, StartMode,
};
use vibe_core::ids::{AssetId, ElementId, PresetId};
use vibe_core::image::{AssetCache, AssetProvider, RenderOptions};
use vibe_core::model::{Element, ElementKind, Preset, PresetSummary};
use vibe_core::monitor::{MonitorId, MonitorInfo};
use vibe_core::schema::CURRENT_SCHEMA_VERSION;
use vibe_core::settings::{AppSettings, HotkeyConfig};
use vibe_editor::{EditorBridge, EditorInput};
use vibe_platform_win::{OverlayCommand, PlatformCommand, PlatformHandle};
use vibe_store::{LoadError, Store};

use crate::placement;
use crate::preset_factory;

/// How often the controller wakes to pick up the one-shot bridge handoff.
const POLL_INTERVAL: Duration = Duration::from_millis(50);
/// Idle health-check interval once the editor bridge is available. This is not
/// a render loop: it only lets the controller notice a dead platform thread.
const PLATFORM_CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// Upper bound on the orderly platform-thread join.
const PLATFORM_JOIN_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a quit waits for eframe to hand off the bridge before terminating.
const BRIDGE_HANDOFF_TIMEOUT: Duration = Duration::from_secs(2);

/// Inputs required to start the controller thread.
pub struct ControllerConfig {
    pub store: Store,
    pub settings: AppSettings,
    /// A settings-load failure to surface in the editor. The controller keeps
    /// working on defaults and does not overwrite the corrupt file.
    pub settings_error: Option<String>,
    pub platform: PlatformHandle,
    /// Sender for editor effects (a clone of the single `AppEvent` sender).
    pub events: Sender<AppEvent>,
    /// The single event receiver owned by the controller.
    pub rx: Receiver<AppEvent>,
    /// One-shot bridge handoff from the eframe creation closure.
    pub bridge_rx: Receiver<EditorBridge>,
    /// Set once the controller begins an orderly shutdown.
    pub quit_flag: Arc<AtomicBool>,
}

/// The authoritative working state (`ARCHITECTURE.md` §5.7/§5.8).
struct Draft {
    preset: Preset,
    assets: Arc<AssetCache>,
    dirty: bool,
    revision: u64,
    /// True when the preset exists in the store (not just in memory).
    saved: bool,
}

/// A file dialog the controller asked the platform to show, together with the
/// draft that was current at request time.
struct PendingPick {
    request: FileDialogRequest,
    draft_id: PresetId,
}

struct Controller {
    store: Store,
    settings: AppSettings,
    draft: Draft,
    /// Elements added by the controller (`AddAsset`) that the editor may not
    /// have seen yet. `base_revision` is the primary lost-update guard; this map
    /// is a secondary rebase aid for the same-id resync gap after a stale
    /// rejection, so a just-added image beam is not dropped.
    controller_added: BTreeMap<ElementId, Element>,
    presets: Vec<PresetSummary>,
    monitors: Vec<MonitorInfo>,
    selected_monitor: Option<MonitorId>,
    /// Set when the selected monitor disappears; the overlay stays hidden until
    /// it returns or the user selects another monitor.
    monitor_lost: Option<MonitorId>,
    platform_error: Option<String>,
    hotkey_rollback: Option<HotkeyConfig>,
    pending_picks: VecDeque<PendingPick>,
    editor_open: bool,
    bridge: Option<EditorBridge>,
    bridge_rx: Receiver<EditorBridge>,
    events: Sender<AppEvent>,
    rx: Receiver<AppEvent>,
    platform: Option<PlatformHandle>,
    overlay_shown: bool,
    quitting: bool,
    settings_load_failed: bool,
    quit_flag: Arc<AtomicBool>,
}

/// Runs the controller loop until an orderly shutdown or channel disconnect.
pub fn run(config: ControllerConfig) {
    let mut controller = Controller::new(config);
    controller.run_loop();
}

impl Controller {
    fn new(config: ControllerConfig) -> Self {
        let ControllerConfig {
            store,
            settings,
            settings_error,
            platform,
            events,
            rx,
            bridge_rx,
            quit_flag,
        } = config;

        let settings_load_failed = settings_error.is_some();
        let placeholder_id = PresetId::new("default");
        let draft = Draft {
            preset: preset_factory::default_preset(
                &placeholder_id,
                "Default",
                StartMode::FourBeams,
            ),
            assets: Arc::new(AssetCache::new()),
            dirty: true,
            revision: 0,
            saved: false,
        };

        let mut controller = Self {
            store,
            settings,
            draft,
            controller_added: BTreeMap::new(),
            presets: Vec::new(),
            monitors: Vec::new(),
            selected_monitor: None,
            monitor_lost: None,
            platform_error: settings_error,
            hotkey_rollback: None,
            pending_picks: VecDeque::new(),
            editor_open: false,
            bridge: None,
            bridge_rx,
            events,
            rx,
            platform: Some(platform),
            overlay_shown: false,
            quitting: false,
            settings_load_failed,
            quit_flag,
        };

        controller.selected_monitor = controller.settings.selected_monitor.clone();
        controller.initialize();
        controller
    }

    fn initialize(&mut self) {
        match self.store.list_presets() {
            Ok(list) => self.presets = list,
            Err(err) => self.push_error(format!("Failed to list presets: {err}")),
        }

        let mut loaded = None;

        if let Some(id) = self.settings.last_preset.clone() {
            let result = self.store.load_preset(&id);
            match result {
                Ok(preset) => loaded = Some(preset),
                Err(err) => {
                    self.push_error(format!("Failed to load last preset '{}': {err}", id));
                }
            }
        }

        if loaded.is_none() {
            let candidates = self.presets.clone();
            for summary in candidates {
                let result = self.store.load_preset(&summary.id);
                match result {
                    Ok(preset) => {
                        loaded = Some(preset);
                        break;
                    }
                    Err(err) => {
                        self.push_error(format!("Failed to load preset '{}': {err}", summary.id));
                    }
                }
            }
        }

        match loaded {
            Some(preset) => {
                self.draft = Draft {
                    preset: preset.preset,
                    assets: preset.assets,
                    dirty: false,
                    revision: 0,
                    saved: true,
                };
                if self.settings.last_preset.as_ref() != Some(&self.draft.preset.id) {
                    self.settings.last_preset = Some(self.draft.preset.id.clone());
                    self.persist_settings(false);
                }
            }
            None => self.create_initial_default(),
        }
    }

    fn create_initial_default(&mut self) {
        match self.store.allocate_preset_id("Default") {
            Ok(id) => {
                let preset = preset_factory::default_preset(&id, "Default", StartMode::FourBeams);
                match self.store.save_preset(&preset) {
                    Ok(()) => {
                        self.draft = Draft {
                            preset,
                            assets: Arc::new(AssetCache::new()),
                            dirty: false,
                            revision: 0,
                            saved: true,
                        };
                        self.settings.last_preset = Some(id);
                        self.persist_settings(false);
                        self.refresh_presets_quiet();
                    }
                    Err(err) => {
                        self.push_error(format!("Failed to save the default preset: {err}"));
                        self.draft = Draft {
                            preset,
                            assets: Arc::new(AssetCache::new()),
                            dirty: true,
                            revision: 0,
                            saved: false,
                        };
                    }
                }
            }
            Err(err) => {
                self.push_error(format!("Failed to allocate a preset id: {err}"));
                let id = self.unique_fallback_preset_id();
                let preset = preset_factory::default_preset(&id, "Default", StartMode::FourBeams);
                self.draft = Draft {
                    preset,
                    assets: Arc::new(AssetCache::new()),
                    dirty: true,
                    revision: 0,
                    saved: false,
                };
            }
        }
    }

    fn run_loop(&mut self) {
        loop {
            // The platform thread only exits normally after our shutdown
            // request. Check on every iteration so a dead platform is noticed
            // even during a burst of editor events.
            if !self.quitting {
                let platform_finished = self
                    .platform
                    .as_ref()
                    .is_none_or(|platform| platform.is_finished());
                if platform_finished {
                    self.set_error("The platform thread stopped unexpectedly.".to_string());
                    self.begin_shutdown();
                    break;
                }
            }

            if self.bridge.is_none() {
                match self.bridge_rx.try_recv() {
                    Ok(bridge) => {
                        self.bridge = Some(bridge);
                        if self.editor_open {
                            self.publish_editor();
                        }
                    }
                    Err(TryRecvError::Empty | TryRecvError::Disconnected) => {}
                }
            }

            let timeout = if self.bridge.is_none() {
                POLL_INTERVAL
            } else {
                PLATFORM_CHECK_INTERVAL
            };

            match self.rx.recv_timeout(timeout) {
                Ok(event) => {
                    if self.handle_event(event) {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.quitting {
                        break;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    if !self.quitting {
                        self.begin_shutdown();
                    }
                    break;
                }
            }
        }
    }

    fn handle_event(&mut self, event: AppEvent) -> bool {
        let stop = match event {
            AppEvent::Platform(event) => self.handle_platform(event),
            AppEvent::Editor(effect) => {
                self.handle_editor(effect);
                false
            }
            AppEvent::QuitRequested => {
                self.begin_shutdown();
                true
            }
        };

        if !stop {
            self.publish_if_open();
        }
        stop
    }

    fn handle_platform(&mut self, event: PlatformEvent) -> bool {
        match event {
            PlatformEvent::HotkeyOpenEditor
            | PlatformEvent::TrayOpenEditor
            | PlatformEvent::SecondInstanceLaunched => {
                self.open_editor();
                false
            }
            PlatformEvent::HotkeyToggleOverlay | PlatformEvent::TrayToggleOverlay => {
                self.toggle_overlay();
                false
            }
            PlatformEvent::TrayQuit => {
                self.begin_shutdown();
                true
            }
            PlatformEvent::DisplaysChanged(monitors) => {
                self.on_displays_changed(monitors);
                false
            }
            PlatformEvent::MonitorLost(id) => {
                self.on_monitor_lost(id);
                false
            }
            PlatformEvent::FilePicked { path, request } => {
                self.on_file_picked(path, request);
                false
            }
            PlatformEvent::HotkeyConflict { slot, reason } => {
                self.on_hotkey_conflict(slot, reason);
                false
            }
            PlatformEvent::Error(err) => {
                self.set_error(format!("Platform error: {err}"));
                false
            }
        }
    }

    fn handle_editor(&mut self, effect: EditorEvent) {
        match effect {
            EditorEvent::Save {
                preset,
                base_revision,
            } => self.on_save(preset, base_revision),
            EditorEvent::SaveAs {
                preset,
                name,
                base_revision,
            } => self.on_save_as(preset, name, base_revision),
            EditorEvent::RenamePreset(id, name) => self.on_rename(id, name),
            EditorEvent::ExportPreset => self.request_pick(FileDialogRequest::SaveBundle),
            EditorEvent::ImportPreset => self.request_pick(FileDialogRequest::OpenBundle),
            EditorEvent::NewPreset(mode) => self.on_new_preset(mode),
            EditorEvent::OpenPreset(id) => self.on_open_preset(id),
            EditorEvent::Duplicate(id) => self.on_duplicate(id),
            EditorEvent::Delete(id) => self.on_delete(id),
            EditorEvent::PickPng(intent) => {
                self.request_pick(FileDialogRequest::OpenPng(intent));
            }
            EditorEvent::AddAsset(path) => self.on_add_asset(path),
            EditorEvent::ReplaceAsset { element, path } => self.on_replace_asset(element, path),
            EditorEvent::SelectMonitor(id) => self.on_select_monitor(id),
            EditorEvent::SetHotkeys(config) => self.on_set_hotkeys(config),
            EditorEvent::ToggleOverlay(visible) => self.set_overlay_visible(visible),
            EditorEvent::OverlayDirty {
                preset,
                base_revision,
            } => self.on_overlay_dirty(preset, base_revision),
            EditorEvent::DiscardChanges => self.on_discard_changes(),
            EditorEvent::Close => {
                // The editor already hid itself; the process stays in the tray.
                self.editor_open = false;
            }
        }
    }

    fn request_pick(&mut self, request: FileDialogRequest) {
        let draft_id = self.draft.preset.id.clone();
        if self.send_command(PlatformCommand::PickFile { request }) {
            self.pending_picks
                .push_back(PendingPick { request, draft_id });
        }
    }

    fn open_editor(&mut self) {
        // `handle_event` publishes the snapshot after the event. If the bridge
        // has not been handed off yet, `run_loop` publishes when it arrives.
        self.editor_open = true;
    }

    fn publish_if_open(&self) {
        if self.editor_open {
            self.publish_editor();
        }
    }

    fn publish_editor(&self) {
        let Some(bridge) = self.bridge.as_ref() else {
            return;
        };

        let input = EditorInput {
            preset: self.draft.preset.clone(),
            draft_revision: self.draft.revision,
            assets: self.draft.assets.clone(),
            presets: self.presets.clone(),
            monitors: self.monitors.clone(),
            selected_monitor: self.selected_monitor.clone(),
            overlay_visible: self.settings.overlay_visible,
            dirty: self.draft.dirty,
            platform_error: self.platform_error.clone(),
            hotkeys: self.settings.hotkeys,
            events: None,
        }
        .with_events(self.events.clone());

        bridge.publish(input);
    }

    fn on_displays_changed(&mut self, monitors: Vec<MonitorInfo>) {
        let first_report = self.monitors.is_empty();
        self.monitors = monitors;

        if first_report || self.selected_monitor.is_none() {
            self.resolve_initial_selection();
        } else if let Some(id) = self.selected_monitor.clone() {
            if self.find_monitor(&id).is_some() {
                // The id is still present. A resolution change only updates the
                // rectangle below; it is not a monitor loss.
                self.monitor_lost = None;
            } else {
                // The device name may have changed (for example after a
                // reconnect), so try the saved-rectangle fallback before
                // declaring the monitor lost.
                self.adopt_or_lose_monitor(id);
            }
        }

        if let Some(rect) = self.selected_monitor_info().map(|monitor| monitor.rect_px) {
            if self.settings.selected_monitor_rect != Some(rect) {
                self.settings.selected_monitor_rect = Some(rect);
                self.persist_settings(false);
            }
        }

        self.update_overlay();
    }

    /// Re-resolves a selected monitor whose id disappeared: adopt a monitor that
    /// matches the saved rectangle (a renamed device) or keep the preference as
    /// lost so the overlay stays hidden until it returns.
    fn adopt_or_lose_monitor(&mut self, id: MonitorId) {
        match resolve_monitor_choice(
            &self.monitors,
            Some(&id),
            self.settings.selected_monitor_rect,
        ) {
            MonitorChoice::Adopted(new_id) => {
                self.selected_monitor = Some(new_id.clone());
                self.monitor_lost = None;
                self.settings.selected_monitor = Some(new_id);
                self.persist_settings(false);
            }
            // `Present` is impossible here (the caller checked) and
            // `Default`/`None`/`Lost` all mean the saved monitor is gone with no
            // rectangle match.
            _ => {
                self.selected_monitor = Some(id.clone());
                self.monitor_lost = Some(id);
            }
        }
    }

    fn resolve_initial_selection(&mut self) {
        let choice = resolve_monitor_choice(
            &self.monitors,
            self.settings.selected_monitor.as_ref(),
            self.settings.selected_monitor_rect,
        );

        match choice {
            MonitorChoice::Present(id) => {
                self.selected_monitor = Some(id);
                self.monitor_lost = None;
            }
            MonitorChoice::Adopted(id) | MonitorChoice::Default(id) => {
                self.selected_monitor = Some(id.clone());
                self.monitor_lost = None;
                self.settings.selected_monitor = Some(id);
                self.persist_settings(false);
            }
            MonitorChoice::Lost(id) => {
                // Keep the saved preference. The overlay stays hidden until the
                // monitor returns or the user selects another one.
                self.selected_monitor = Some(id.clone());
                self.monitor_lost = Some(id);
            }
            MonitorChoice::None => {}
        }
    }

    fn on_monitor_lost(&mut self, id: MonitorId) {
        if self.selected_monitor.as_ref() == Some(&id) {
            self.monitor_lost = Some(id);
            self.update_overlay();
        }
    }

    fn on_select_monitor(&mut self, id: MonitorId) {
        let monitor = self.find_monitor(&id).cloned();
        let Some(monitor) = monitor else {
            self.set_error(format!("Monitor is not available: {id}"));
            return;
        };

        self.selected_monitor = Some(id.clone());
        self.monitor_lost = None;
        self.settings.selected_monitor = Some(id);
        self.settings.selected_monitor_rect = Some(monitor.rect_px);
        self.platform_error = None;
        self.persist_settings(true);
        self.update_overlay();
    }

    fn find_monitor(&self, id: &MonitorId) -> Option<&MonitorInfo> {
        self.monitors.iter().find(|monitor| &monitor.id == id)
    }

    fn selected_monitor_info(&self) -> Option<&MonitorInfo> {
        let id = self.selected_monitor.as_ref()?;
        self.find_monitor(id)
    }

    fn update_overlay(&mut self) {
        if !self.overlay_should_show() {
            self.hide_overlay();
            return;
        }

        let monitor = self.selected_monitor_info().cloned();
        let Some(monitor) = monitor else {
            self.hide_overlay();
            return;
        };

        let rendered = {
            let provider: &dyn AssetProvider = self.draft.assets.as_ref();
            // The renderer is pure and deterministic, but it lives in another
            // crate. A panic must not take down the controller and leave the
            // process without its tray/hotkey owner.
            catch_unwind(AssertUnwindSafe(|| {
                vibe_render::render(&self.draft.preset, &RenderOptions::default(), provider)
            }))
        };

        let image = match rendered {
            Ok(Ok(image)) => image,
            Ok(Err(err)) => {
                self.set_error(format!("Failed to render the overlay: {err}"));
                // Never leave a stale frame on screen after a failed render.
                self.hide_overlay();
                return;
            }
            Err(_) => {
                self.set_error("The renderer panicked; the overlay was not updated.".to_string());
                self.hide_overlay();
                return;
            }
        };

        let top_left = placement::overlay_top_left(monitor.rect_px, image.origin_offset);
        let command = if self.overlay_shown {
            OverlayCommand::Update {
                image,
                top_left_px: top_left,
            }
        } else {
            OverlayCommand::Show {
                image,
                top_left_px: top_left,
            }
        };

        self.send_overlay(command);
        self.overlay_shown = true;
    }

    fn overlay_should_show(&self) -> bool {
        self.settings.overlay_visible
            && self.monitor_lost.is_none()
            && self.selected_monitor_info().is_some()
    }

    fn hide_overlay(&mut self) {
        if self.overlay_shown {
            self.send_overlay(OverlayCommand::Hide);
            self.overlay_shown = false;
        }
    }

    fn send_overlay(&mut self, command: OverlayCommand) {
        self.send_command(PlatformCommand::Overlay(command));
    }

    fn send_command(&mut self, command: PlatformCommand) -> bool {
        let pair = self
            .platform
            .as_ref()
            .map(|platform| (platform.commands.clone(), platform.wake.clone()));
        let Some((commands, wake)) = pair else {
            return false;
        };

        if commands.send(command).is_ok() {
            wake.wake();
            true
        } else {
            if !self.quitting {
                self.set_error(
                    "The platform thread is not available; the command was not delivered."
                        .to_string(),
                );
            }
            false
        }
    }

    fn set_overlay_visible(&mut self, visible: bool) {
        self.settings.overlay_visible = visible;
        self.platform_error = None;
        self.persist_settings(true);
        self.update_overlay();
    }

    fn toggle_overlay(&mut self) {
        let next = !self.settings.overlay_visible;
        self.set_overlay_visible(next);
    }

    fn on_file_picked(&mut self, path: Option<PathBuf>, request: FileDialogRequest) {
        // A `FilePicked` must answer a request this controller issued. A late or
        // duplicate event with no pending request is stale and is ignored.
        let Some(pending) = self.take_pending_pick(request) else {
            return;
        };

        let Some(path) = path else {
            return;
        };

        match request {
            FileDialogRequest::OpenPng(PngIntent::Add) => {
                if self.pending_matches_draft(&pending) {
                    self.on_add_asset(path);
                }
            }
            FileDialogRequest::OpenPng(PngIntent::Replace(element)) => {
                if self.pending_matches_draft(&pending) {
                    self.on_replace_asset(element, path);
                }
            }
            FileDialogRequest::OpenBundle => self.on_import_bundle(path),
            FileDialogRequest::SaveBundle => {
                if self.pending_matches_draft(&pending) {
                    self.on_export_bundle(path);
                }
            }
        }
    }

    fn take_pending_pick(&mut self, request: FileDialogRequest) -> Option<PendingPick> {
        let index = self
            .pending_picks
            .iter()
            .position(|pending| pending.request == request);
        index.and_then(|index| self.pending_picks.remove(index))
    }

    fn pending_matches_draft(&mut self, pending: &PendingPick) -> bool {
        if pending.draft_id != self.draft.preset.id {
            self.set_error(
                "The preset changed while the file dialog was open; the operation was cancelled."
                    .to_string(),
            );
            false
        } else {
            true
        }
    }

    fn on_import_bundle(&mut self, path: PathBuf) {
        let result = self.store.import_preset(&path);
        match result {
            Ok(_new_id) => {
                // Import adds a preset; it must not replace the current draft and
                // silently discard unsaved edits. The user can open it from the
                // preset list, which routes through the unsaved-changes dialog.
                self.platform_error = None;
                self.refresh_presets();
            }
            Err(err) => self.set_error(format!("Preset import failed: {err}")),
        }
    }

    fn on_export_bundle(&mut self, path: PathBuf) {
        let result =
            self.store
                .export_preset(&self.draft.preset, self.draft.assets.as_ref(), &path);
        match result {
            Ok(()) => self.platform_error = None,
            Err(err) => self.set_error(format!("Preset export failed: {err}")),
        }
    }

    fn on_save(&mut self, mut preset: Preset, base_revision: u64) {
        if let Err(message) = check_base_revision(base_revision, self.draft.revision) {
            self.set_error(message);
            return;
        }
        if preset.id != self.draft.preset.id {
            self.set_error(
                "Save rejected: the preset id does not match the current draft.".to_string(),
            );
            return;
        }
        self.merge_controller_additions(&mut preset);
        // The editor never edits the name directly; `RenamePreset` updates the
        // controller first. If a rename happened while local edits were pending,
        // the editor's working copy still carries the old name. Keep the
        // authoritative draft name so the rename is not lost.
        if preset.name != self.draft.preset.name {
            preset.name = self.draft.preset.name.clone();
        }
        if let Err(err) = vibe_core::validate::validate_preset(&preset) {
            self.set_error(format!("Save rejected: {err}"));
            return;
        }
        if let Some(asset) = missing_asset(&preset, &self.draft.assets) {
            self.set_error(format!("Save rejected: missing asset {}", asset.0));
            return;
        }

        let result = self.store.save_preset(&preset);
        match result {
            Ok(()) => {
                let mut saved = preset;
                saved.schema_version = CURRENT_SCHEMA_VERSION;
                self.draft.preset = saved;
                self.draft.dirty = false;
                self.draft.saved = true;
                self.controller_added.clear();
                self.draft.revision = self.draft.revision.wrapping_add(1);
                self.settings.last_preset = Some(self.draft.preset.id.clone());
                self.platform_error = None;
                self.persist_settings(false);
                self.refresh_presets();
                self.update_overlay();
            }
            Err(err) => self.set_error(format!("Save failed: {err}")),
        }
    }

    fn on_save_as(&mut self, mut preset: Preset, new_name: String, base_revision: u64) {
        if let Err(message) = check_base_revision(base_revision, self.draft.revision) {
            self.set_error(message);
            return;
        }
        if preset.id != self.draft.preset.id {
            self.set_error(
                "Save As rejected: the preset id does not match the current draft.".to_string(),
            );
            return;
        }
        self.merge_controller_additions(&mut preset);
        if let Err(err) = vibe_core::validate::validate_preset(&preset) {
            self.set_error(format!("Save As rejected: {err}"));
            return;
        }
        if let Err(err) = vibe_core::validate::validate_preset_name(&new_name) {
            self.set_error(format!("Save As rejected: {err}"));
            return;
        }
        if let Some(asset) = missing_asset(&preset, &self.draft.assets) {
            self.set_error(format!("Save As rejected: missing asset {}", asset.0));
            return;
        }

        let result = self.store.save_preset_as(&preset, &new_name);
        match result {
            Ok(new_id) => {
                let old_id = self.draft.preset.id.clone();
                let next_revision = self.draft.revision.wrapping_add(1);
                let old_assets = self.draft.assets.clone();
                let load_result = self.store.load_preset(&new_id);
                match load_result {
                    Ok(loaded) => {
                        self.draft = Draft {
                            preset: loaded.preset,
                            assets: loaded.assets,
                            dirty: false,
                            revision: next_revision,
                            saved: true,
                        };
                        if old_id != self.draft.preset.id {
                            let _ = self.store.discard_draft(&old_id);
                        }
                        self.controller_added.clear();
                        self.settings.last_preset = Some(self.draft.preset.id.clone());
                        self.platform_error = None;
                        self.persist_settings(false);
                        self.refresh_presets();
                        self.update_overlay();
                    }
                    Err(err) => {
                        let adopted_id = new_id.clone();
                        let mut adopted = preset;
                        adopted.id = adopted_id;
                        adopted.name = new_name;
                        adopted.schema_version = CURRENT_SCHEMA_VERSION;
                        self.draft = Draft {
                            preset: adopted,
                            assets: old_assets,
                            // The write succeeded but reloading failed, so the
                            // in-memory copy is unverified: keep it dirty so a
                            // retry can reconcile it with the store instead of
                            // silently treating it as saved.
                            dirty: true,
                            revision: next_revision,
                            saved: true,
                        };
                        if old_id != new_id {
                            let _ = self.store.discard_draft(&old_id);
                        }
                        self.controller_added.clear();
                        self.settings.last_preset = Some(new_id);
                        self.persist_settings(false);
                        self.refresh_presets();
                        let id = self.draft.preset.id.clone();
                        self.set_error(format!("Saved as '{id}', but reloading it failed: {err}"));
                        self.update_overlay();
                    }
                }
            }
            Err(err) => self.set_error(format!("Save As failed: {err}")),
        }
    }

    fn on_rename(&mut self, id: PresetId, new_name: String) {
        if let Err(err) = vibe_core::validate::validate_preset_name(&new_name) {
            self.set_error(format!("Rename rejected: {err}"));
            return;
        }

        if self.draft.preset.id == id && !self.draft.saved {
            // The draft has never been written; rename it locally. The store
            // cannot rename a preset that does not exist yet.
            self.draft.preset.name = new_name;
            self.draft.dirty = true;
            self.draft.revision = self.draft.revision.wrapping_add(1);
            self.platform_error = None;
            return;
        }

        let result = self.store.rename_preset(&id, &new_name);
        match result {
            Ok(()) => {
                if self.draft.preset.id == id {
                    self.draft.preset.name = new_name;
                    self.draft.revision = self.draft.revision.wrapping_add(1);
                }
                self.platform_error = None;
                self.refresh_presets();
            }
            Err(err) => self.set_error(format!("Rename failed: {err}")),
        }
    }

    fn on_duplicate(&mut self, id: PresetId) {
        let base_name = self
            .presets
            .iter()
            .find(|summary| summary.id == id)
            .map(|summary| summary.name.as_str())
            .or_else(|| {
                if self.draft.preset.id == id {
                    Some(self.draft.preset.name.as_str())
                } else {
                    None
                }
            });
        let name = duplicate_name(base_name);

        if self.draft.preset.id == id && (self.draft.dirty || !self.draft.saved) {
            // Duplicate the in-memory working copy so committed unsaved edits
            // are included, and do not switch away from the current draft.
            let result = self.store.save_preset_as(&self.draft.preset, &name);
            match result {
                Ok(_new_id) => {
                    self.platform_error = None;
                    self.refresh_presets();
                }
                Err(err) => self.set_error(format!("Duplicate failed: {err}")),
            }
            return;
        }

        let result = self.store.duplicate_preset(&id, &name);
        match result {
            Ok(_new_id) => {
                self.platform_error = None;
                self.refresh_presets();
            }
            Err(err) => self.set_error(format!("Duplicate failed: {err}")),
        }
    }

    fn on_delete(&mut self, id: PresetId) {
        if self.draft.preset.id == id && !self.draft.saved {
            // Deleting an unsaved draft is a discard; there is no stored preset
            // to delete.
            let _ = self.store.discard_draft(&id);
            self.platform_error = None;
            self.refresh_presets();
            self.choose_fallback_after_delete();
            return;
        }

        let result = self.store.delete_preset(&id);
        match result {
            Ok(()) => {
                self.platform_error = None;
                self.refresh_presets();
                if self.draft.preset.id == id {
                    self.choose_fallback_after_delete();
                }
            }
            Err(err) => self.set_error(format!("Delete failed: {err}")),
        }
    }

    fn choose_fallback_after_delete(&mut self) {
        let candidates: Vec<PresetId> = self
            .presets
            .iter()
            .map(|summary| summary.id.clone())
            .collect();

        for id in candidates {
            let result = self.store.load_preset(&id);
            match result {
                Ok(loaded) => {
                    let next_revision = self.draft.revision.wrapping_add(1);
                    self.draft = Draft {
                        preset: loaded.preset,
                        assets: loaded.assets,
                        dirty: false,
                        revision: next_revision,
                        saved: true,
                    };
                    self.settings.last_preset = Some(id);
                    self.platform_error = None;
                    self.persist_settings(false);
                    self.update_overlay();
                    return;
                }
                Err(err) => {
                    self.push_error(format!("Failed to load preset '{}': {err}", id));
                }
            }
        }

        self.create_replacement_default();
    }

    fn create_replacement_default(&mut self) {
        let next_revision = self.draft.revision.wrapping_add(1);
        self.controller_added.clear();

        match self.store.allocate_preset_id("Default") {
            Ok(id) => {
                let preset = preset_factory::default_preset(&id, "Default", StartMode::FourBeams);
                let saved = match self.store.save_preset(&preset) {
                    Ok(()) => {
                        self.settings.last_preset = Some(id);
                        self.persist_settings(false);
                        self.refresh_presets_quiet();
                        true
                    }
                    Err(err) => {
                        self.push_error(format!("Failed to save the default preset: {err}"));
                        false
                    }
                };

                self.draft = Draft {
                    preset,
                    assets: Arc::new(AssetCache::new()),
                    dirty: !saved,
                    revision: next_revision,
                    saved,
                };
                self.update_overlay();
            }
            Err(err) => {
                self.push_error(format!("Failed to allocate a preset id: {err}"));
                let id = self.unique_fallback_preset_id();
                let preset = preset_factory::default_preset(&id, "Default", StartMode::FourBeams);
                self.draft = Draft {
                    preset,
                    assets: Arc::new(AssetCache::new()),
                    dirty: true,
                    revision: next_revision,
                    saved: false,
                };
                self.update_overlay();
            }
        }
    }

    fn on_open_preset(&mut self, id: PresetId) {
        let result = self.store.load_preset(&id);
        match result {
            Ok(loaded) => {
                let old_id = self.draft.preset.id.clone();
                let next_revision = self.draft.revision.wrapping_add(1);
                self.draft = Draft {
                    preset: loaded.preset,
                    assets: loaded.assets,
                    dirty: false,
                    revision: next_revision,
                    saved: true,
                };
                self.controller_added.clear();
                if old_id != id {
                    let _ = self.store.discard_draft(&old_id);
                }
                self.settings.last_preset = Some(id);
                self.platform_error = None;
                self.persist_settings(false);
                self.refresh_presets();
                self.update_overlay();
            }
            Err(err) => self.set_error(format!("Open preset failed: {err}")),
        }
    }

    fn on_new_preset(&mut self, mode: StartMode) {
        let result = self.store.allocate_preset_id("Untitled");
        match result {
            Ok(id) => {
                let old_id = self.draft.preset.id.clone();
                let next_revision = self.draft.revision.wrapping_add(1);
                let preset = preset_factory::default_preset(&id, "Untitled", mode);
                self.draft = Draft {
                    preset,
                    assets: Arc::new(AssetCache::new()),
                    dirty: true,
                    revision: next_revision,
                    saved: false,
                };
                self.controller_added.clear();
                if old_id != id {
                    let _ = self.store.discard_draft(&old_id);
                }
                self.platform_error = None;
                self.update_overlay();
            }
            Err(err) => self.set_error(format!("New preset failed: {err}")),
        }
    }

    fn on_add_asset(&mut self, path: PathBuf) {
        if self.draft.preset.elements.len() >= 256 {
            self.set_error("Cannot add an image: the preset already has 256 elements.".to_string());
            return;
        }
        // Reject before importing when no element id is available: importing
        // first would stage a PNG that a failed add can never reference, leaving
        // an orphaned draft asset behind.
        if !preset_factory::has_element_id_capacity(&self.draft.preset) {
            self.set_error("Cannot add an image: the element id space is exhausted.".to_string());
            return;
        }

        let id = self.draft.preset.id.clone();
        let result = self.store.import_png_from_path(&id, &path);
        match result {
            Ok((asset, image)) => {
                let element =
                    preset_factory::image_beam_element(&self.draft.preset, asset, image.as_ref());
                match element {
                    Some(element) => {
                        let mut cache = (*self.draft.assets).clone();
                        cache.insert(asset, image);
                        self.draft.assets = Arc::new(cache);
                        self.controller_added.insert(element.id, element.clone());
                        self.draft.preset.elements.push(element);
                        self.draft.dirty = true;
                        self.draft.revision = self.draft.revision.wrapping_add(1);
                        self.platform_error = None;
                        self.update_overlay();
                    }
                    None => {
                        // Unreachable after the capacity check and the image
                        // limits enforced by the store; report without mutating
                        // the draft.
                        self.set_error(
                            "Cannot add an image: the imported image was rejected.".to_string(),
                        );
                    }
                }
            }
            Err(err) => self.set_error(format!("PNG import failed: {err}")),
        }
    }

    fn on_replace_asset(&mut self, element_id: ElementId, path: PathBuf) {
        let target = replace_asset_target(&self.draft.preset, element_id);
        let asset = match target {
            Ok(asset) => asset,
            Err(message) => {
                self.set_error(message.to_string());
                return;
            }
        };

        let id = self.draft.preset.id.clone();
        let result = self.store.replace_png_from_path(&id, asset, &path);
        match result {
            Ok(image) => {
                let mut cache = (*self.draft.assets).clone();
                cache.insert(asset, image);
                self.draft.assets = Arc::new(cache);
                self.draft.dirty = true;
                self.draft.revision = self.draft.revision.wrapping_add(1);
                self.platform_error = None;
                self.update_overlay();
            }
            Err(err) => self.set_error(format!("PNG replace failed: {err}")),
        }
    }

    fn on_overlay_dirty(&mut self, mut preset: Preset, base_revision: u64) {
        if let Err(message) = check_base_revision(base_revision, self.draft.revision) {
            self.set_error(message);
            return;
        }
        if preset.id != self.draft.preset.id {
            self.set_error(
                "Edit rejected: the preset id does not match the current draft.".to_string(),
            );
            return;
        }
        self.merge_controller_additions(&mut preset);
        // Preserve a controller-side rename that the editor's working copy has
        // not seen yet (see `on_save`).
        if preset.name != self.draft.preset.name {
            preset.name = self.draft.preset.name.clone();
        }
        if let Err(err) = vibe_core::validate::validate_preset(&preset) {
            self.set_error(format!("Edit rejected: {err}"));
            return;
        }
        if let Some(asset) = missing_asset(&preset, &self.draft.assets) {
            self.set_error(format!("Edit rejected: missing asset {}", asset.0));
            return;
        }

        self.draft.preset = preset;
        self.draft.dirty = true;
        self.draft.revision = self.draft.revision.wrapping_add(1);
        self.controller_added.clear();
        self.platform_error = None;
        self.update_overlay();
    }

    /// Merges controller-added elements into a full-preset editor write. This is
    /// a secondary rebase aid: `base_revision` already rejects a write based on
    /// an older draft, but the editor's working copy can lag one same-id
    /// revision after it resyncs, so the missing controller additions are
    /// appended. The editor remains the owner of every element it already
    /// carries.
    fn merge_controller_additions(&self, preset: &mut Preset) {
        merge_additions(preset, &self.controller_added);
    }

    fn on_discard_changes(&mut self) {
        let id = self.draft.preset.id.clone();
        let next_revision = self.draft.revision.wrapping_add(1);
        let load_result = self.store.load_preset(&id);

        match load_result {
            Ok(loaded) => {
                let _ = self.store.discard_draft(&id);
                self.draft = Draft {
                    preset: loaded.preset,
                    assets: loaded.assets,
                    dirty: false,
                    revision: next_revision,
                    saved: true,
                };
                self.controller_added.clear();
                self.platform_error = None;
                self.update_overlay();
            }
            Err(LoadError::NotFound) => {
                // The draft was never saved. Discard its staging and replace it
                // with a clean default of the same id.
                let _ = self.store.discard_draft(&id);
                let name = self.draft.preset.name.clone();
                let preset = preset_factory::default_preset(&id, &name, StartMode::FourBeams);
                self.draft = Draft {
                    preset,
                    assets: Arc::new(AssetCache::new()),
                    dirty: false,
                    revision: next_revision,
                    saved: false,
                };
                self.controller_added.clear();
                self.platform_error = None;
                self.update_overlay();
            }
            Err(err) => {
                // Do not discard staging or the in-memory draft: the saved
                // preset could not be reloaded, and keeping the working state
                // lets the user save it instead of losing data.
                self.set_error(format!(
                    "Discard failed: could not reload preset '{}': {err}",
                    id
                ));
            }
        }
    }

    fn on_set_hotkeys(&mut self, config: HotkeyConfig) {
        if let Err(message) = validate_hotkeys_pair(&config) {
            self.set_error(message);
            return;
        }

        // Deliver first. Settings are adopted and persisted only once the
        // platform accepted the command; the actual re-registration is
        // asynchronous, so a later `HotkeyConflict` rolls the settings back.
        if !self.send_command(PlatformCommand::SetHotkeys(config)) {
            return;
        }

        let previous = self.settings.hotkeys;
        self.settings.hotkeys = config;
        self.hotkey_rollback = Some(previous);
        self.platform_error = None;
        self.persist_settings(true);
    }

    fn on_hotkey_conflict(&mut self, slot: HotkeySlot, reason: String) {
        let label = match slot {
            HotkeySlot::OpenEditor => "Open editor",
            HotkeySlot::ToggleOverlay => "Toggle overlay",
        };

        if let Some(previous) = self.hotkey_rollback.take() {
            self.settings.hotkeys = previous;
            self.persist_settings(true);
        }

        self.set_error(format!("Hotkey conflict ({label}): {reason}"));
    }

    fn begin_shutdown(&mut self) {
        if self.quitting {
            return;
        }
        self.quitting = true;
        self.quit_flag.store(true, Ordering::SeqCst);

        if self.bridge.is_none() {
            match self.bridge_rx.recv_timeout(BRIDGE_HANDOFF_TIMEOUT) {
                Ok(bridge) => {
                    self.bridge = Some(bridge);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    // eframe is not running; the composition root owns process
                    // exit and error reporting.
                }
                Err(RecvTimeoutError::Timeout) => {
                    // eframe is starting but has not handed off the bridge.
                    // Stop the platform and terminate to avoid a hidden window
                    // that can never be closed.
                    if let Some(platform) = self.platform.take() {
                        platform.request_shutdown();
                        let _ = platform.join(PLATFORM_JOIN_TIMEOUT);
                    }
                    std::process::exit(0);
                }
            }
        }

        if let Some(bridge) = self.bridge.as_ref() {
            bridge.request_quit();
        }

        if let Some(platform) = self.platform.take() {
            platform.request_shutdown();
            let _ = platform.join(PLATFORM_JOIN_TIMEOUT);
        }
    }

    fn persist_settings(&mut self, allow_after_load_failure: bool) -> bool {
        if self.settings_load_failed && !allow_after_load_failure {
            return true;
        }

        match self.store.save_settings(&self.settings) {
            Ok(()) => {
                self.settings_load_failed = false;
                true
            }
            Err(err) => {
                self.set_error(format!("Failed to save settings: {err}"));
                false
            }
        }
    }

    fn refresh_presets(&mut self) {
        match self.store.list_presets() {
            Ok(list) => self.presets = list,
            Err(err) => self.set_error(format!("Failed to list presets: {err}")),
        }
    }

    fn refresh_presets_quiet(&mut self) {
        if let Ok(list) = self.store.list_presets() {
            self.presets = list;
        }
    }

    /// Picks a fallback preset id that does not collide with an existing preset,
    /// so a later save cannot overwrite one.
    fn unique_fallback_preset_id(&self) -> PresetId {
        let base = fallback_preset_id();
        let existing: Vec<PresetId> = match self.store.list_presets() {
            Ok(list) => list.into_iter().map(|summary| summary.id).collect(),
            Err(_) => self
                .presets
                .iter()
                .map(|summary| summary.id.clone())
                .collect(),
        };

        let mut candidate = base.clone();
        let mut suffix = 0u32;
        while existing.contains(&candidate) {
            suffix = suffix.saturating_add(1);
            candidate = PresetId::new(format!("{}-{suffix}", base.0));
            if suffix >= 10_000 {
                break;
            }
        }
        candidate
    }

    fn set_error(&mut self, message: String) {
        self.platform_error = Some(message);
    }

    fn push_error(&mut self, message: String) {
        match self.platform_error.as_mut() {
            Some(existing) => {
                if !existing.is_empty() {
                    existing.push('\n');
                }
                existing.push_str(&message);
            }
            None => self.platform_error = Some(message),
        }
    }
}

/// Outcome of resolving the selected monitor from a fresh snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MonitorChoice {
    /// The saved monitor is present.
    Present(MonitorId),
    /// The saved id is gone but a monitor with the saved rectangle exists; the
    /// device name probably changed.
    Adopted(MonitorId),
    /// The saved monitor is absent and no fallback matched; keep the preference
    /// and hide the overlay.
    Lost(MonitorId),
    /// No monitor was saved; use the primary (or first) monitor.
    Default(MonitorId),
    /// No monitors were reported.
    None,
}

/// Chooses a monitor without mutating any state.
pub(crate) fn resolve_monitor_choice(
    monitors: &[MonitorInfo],
    preferred: Option<&MonitorId>,
    fallback_rect: Option<(i32, i32, i32, i32)>,
) -> MonitorChoice {
    if monitors.is_empty() {
        return MonitorChoice::None;
    }

    if let Some(id) = preferred {
        if monitors.iter().any(|monitor| &monitor.id == id) {
            return MonitorChoice::Present(id.clone());
        }
        if let Some(rect) = fallback_rect {
            if let Some(monitor) = monitors.iter().find(|monitor| monitor.rect_px == rect) {
                return MonitorChoice::Adopted(monitor.id.clone());
            }
        }
        return MonitorChoice::Lost(id.clone());
    }

    monitors
        .iter()
        .find(|monitor| monitor.primary)
        .or_else(|| monitors.first())
        .map(|monitor| MonitorChoice::Default(monitor.id.clone()))
        .unwrap_or(MonitorChoice::None)
}

/// Appends controller-added elements that are missing from `preset`.
///
/// `base_revision` rejects a write based on an older draft, but the editor's
/// working copy can lag one same-id revision after it resyncs. Re-appending the
/// controller's additions keeps the authoritative draft intact in that window;
/// elements already present are left to the editor, which owns their latest
/// definition.
fn merge_additions(preset: &mut Preset, additions: &BTreeMap<ElementId, Element>) {
    for (id, element) in additions {
        if preset.elements.iter().any(|existing| existing.id == *id) {
            continue;
        }
        preset.elements.push(element.clone());
    }
}

/// Validates the editor's base revision against the authoritative draft.
///
/// A full-preset editor write is applied only when it is based on the current
/// draft revision. A mismatch is a stale write: the caller must not mutate any
/// state, and the next `publish_if_open` sends a fresh authoritative snapshot
/// so the editor resyncs.
fn check_base_revision(base_revision: u64, draft_revision: u64) -> Result<(), String> {
    if base_revision == draft_revision {
        Ok(())
    } else {
        Err(format!(
            "Edit rejected: stale revision {base_revision} (current {draft_revision})."
        ))
    }
}

/// Returns the first `ImageBeam` asset referenced by the preset that is absent
/// from the cache.
fn missing_asset(preset: &Preset, assets: &AssetCache) -> Option<AssetId> {
    preset
        .elements
        .iter()
        .find_map(|element| match &element.kind {
            ElementKind::ImageBeam(beam) if assets.get(beam.asset).is_none() => Some(beam.asset),
            _ => None,
        })
}

/// Resolves the asset id of an element that can be replaced by a PNG.
fn replace_asset_target(preset: &Preset, element_id: ElementId) -> Result<AssetId, &'static str> {
    match preset
        .elements
        .iter()
        .find(|element| element.id == element_id)
    {
        Some(element) => match &element.kind {
            ElementKind::ImageBeam(beam) => Ok(beam.asset),
            _ => Err("Replace rejected: the selected element is not an image beam."),
        },
        None => Err("Replace rejected: the element was not found."),
    }
}

fn validate_hotkeys_pair(config: &HotkeyConfig) -> Result<(), String> {
    vibe_core::validate::validate_hotkey(&config.open_editor)
        .map_err(|err| format!("Open editor hotkey: {err}"))?;
    vibe_core::validate::validate_hotkey(&config.toggle_overlay)
        .map_err(|err| format!("Toggle overlay hotkey: {err}"))?;

    if config.open_editor == config.toggle_overlay {
        return Err("Open editor and toggle overlay hotkeys must differ.".to_string());
    }
    Ok(())
}

fn duplicate_name(base: Option<&str>) -> String {
    let candidate = match base {
        Some(name) if !name.trim().is_empty() => format!("{} copy", name.trim()),
        _ => "Copy".to_string(),
    };
    candidate.chars().take(64).collect()
}

/// A collision-resistant safe slug used only when preset-id allocation fails.
///
/// The timestamp, process id, and a process-wide counter keep repeated calls
/// from producing the same id; callers additionally check the store for an
/// existing preset before using it.
fn fallback_preset_id() -> PresetId {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_micros())
        .unwrap_or(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    PresetId::new(format!("default-{micros}-{pid}-{counter}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use vibe_core::ids::AssetId;
    use vibe_core::image::{DecodedImage, SharedImage};
    use vibe_core::model::{Beam, Element, ElementKind, ImageBeam};
    use vibe_core::settings::{Hotkey, HotkeyModifiers};
    use vibe_core::units::{Rgba, Vec2};

    fn monitor(id: &str, rect: (i32, i32, i32, i32), primary: bool) -> MonitorInfo {
        MonitorInfo {
            id: MonitorId::new(id),
            device_name: id.to_string(),
            rect_px: rect,
            dpi: 96,
            primary,
        }
    }

    fn image() -> SharedImage {
        Arc::new(DecodedImage {
            width: 1,
            height: 1,
            rgba: vec![0, 0, 0, 0],
        })
    }

    fn preset_with_image_asset(asset: AssetId) -> Preset {
        let mut preset =
            preset_factory::default_preset(&PresetId::new("test"), "Test", StartMode::Empty);
        preset.elements.push(Element {
            id: ElementId::new(10),
            visible: true,
            kind: ElementKind::ImageBeam(ImageBeam {
                asset,
                size_px: Vec2::new(1.0, 1.0),
                anchor_norm: Vec2::new(0.5, 0.5),
                position_px: Vec2::ZERO,
                rotation_deg: 0.0,
                opacity: 1.0,
            }),
        });
        preset
    }

    #[test]
    fn resolves_the_preferred_monitor_when_present() {
        let monitors = vec![
            monitor("A", (0, 0, 100, 100), false),
            monitor("B", (100, 0, 200, 100), true),
        ];
        assert_eq!(
            resolve_monitor_choice(&monitors, Some(&MonitorId::new("A")), None),
            MonitorChoice::Present(MonitorId::new("A"))
        );
    }

    #[test]
    fn adopts_a_monitor_with_the_saved_rectangle() {
        let monitors = vec![
            monitor("A", (0, 0, 100, 100), false),
            monitor("B", (100, 0, 200, 100), true),
        ];
        assert_eq!(
            resolve_monitor_choice(
                &monitors,
                Some(&MonitorId::new("missing")),
                Some((100, 0, 200, 100))
            ),
            MonitorChoice::Adopted(MonitorId::new("B"))
        );
    }

    #[test]
    fn keeps_a_missing_preferred_monitor_lost() {
        let monitors = vec![
            monitor("A", (0, 0, 100, 100), false),
            monitor("B", (100, 0, 200, 100), true),
        ];
        assert_eq!(
            resolve_monitor_choice(
                &monitors,
                Some(&MonitorId::new("missing")),
                Some((1, 2, 3, 4))
            ),
            MonitorChoice::Lost(MonitorId::new("missing"))
        );
    }

    #[test]
    fn picks_the_primary_monitor_without_a_preference() {
        let monitors = vec![
            monitor("A", (0, 0, 100, 100), false),
            monitor("B", (100, 0, 200, 100), true),
        ];
        assert_eq!(
            resolve_monitor_choice(&monitors, None, None),
            MonitorChoice::Default(MonitorId::new("B"))
        );
        assert_eq!(
            resolve_monitor_choice(&[], Some(&MonitorId::new("A")), None),
            MonitorChoice::None
        );
    }

    #[test]
    fn hotkey_pair_must_differ() {
        let mut config = HotkeyConfig::default();
        assert!(validate_hotkeys_pair(&config).is_ok());

        config.toggle_overlay = config.open_editor;
        assert!(validate_hotkeys_pair(&config).is_err());
    }

    #[test]
    fn hotkey_pair_rejects_invalid_virtual_keys() {
        let config = HotkeyConfig {
            open_editor: Hotkey {
                modifiers: HotkeyModifiers::CTRL,
                vk: 0x01,
            },
            ..HotkeyConfig::default()
        };
        assert!(validate_hotkeys_pair(&config).is_err());
    }

    #[test]
    fn missing_assets_are_detected() {
        let preset = preset_with_image_asset(AssetId::new(3));
        let empty = AssetCache::new();
        assert_eq!(missing_asset(&preset, &empty), Some(AssetId::new(3)));

        let mut cache = AssetCache::new();
        cache.insert(AssetId::new(3), image());
        assert_eq!(missing_asset(&preset, &cache), None);
    }

    #[test]
    fn replace_target_requires_an_image_beam() {
        let mut preset = preset_with_image_asset(AssetId::new(5));
        assert_eq!(
            replace_asset_target(&preset, ElementId::new(10)),
            Ok(AssetId::new(5))
        );
        assert!(replace_asset_target(&preset, ElementId::new(99)).is_err());

        preset.elements.push(Element {
            id: ElementId::new(11),
            visible: true,
            kind: ElementKind::Beam(Beam {
                length_px: 1.0,
                thickness_px: 1.0,
                color: Rgba::WHITE,
                opacity: 1.0,
                stroke: None,
                angle_deg: 0.0,
                distance_px: 0.0,
                rotation_deg: 0.0,
                corner_radius_px: 0.0,
            }),
        });
        assert!(replace_asset_target(&preset, ElementId::new(11)).is_err());
    }

    #[test]
    fn duplicate_names_are_bounded() {
        assert_eq!(duplicate_name(Some("Aim")), "Aim copy");
        assert_eq!(duplicate_name(None), "Copy");
        assert_eq!(duplicate_name(Some("   ")), "Copy");

        let long = "x".repeat(100);
        assert_eq!(duplicate_name(Some(&long)).chars().count(), 64);
    }

    #[test]
    fn merge_additions_restores_a_missing_controller_element() {
        let controller = preset_with_image_asset(AssetId::new(1));
        let element = controller.elements[0].clone();
        let id = element.id;

        // A stale full-preset editor write predates the controller addition.
        let mut incoming =
            preset_factory::default_preset(&PresetId::new("test"), "Test", StartMode::Empty);
        assert!(incoming.elements.is_empty());

        let mut additions = std::collections::BTreeMap::new();
        additions.insert(id, element);
        merge_additions(&mut incoming, &additions);

        assert_eq!(incoming.elements.len(), 1);
        assert_eq!(incoming.elements[0].id, id);
    }

    #[test]
    fn merge_additions_does_not_duplicate_a_present_element() {
        let controller = preset_with_image_asset(AssetId::new(1));
        let element = controller.elements[0].clone();
        let id = element.id;

        let mut incoming = controller.clone();
        let mut additions = std::collections::BTreeMap::new();
        additions.insert(id, element);
        merge_additions(&mut incoming, &additions);

        assert_eq!(incoming.elements.len(), 1);
    }

    #[test]
    fn fallback_ids_are_unique_within_a_process() {
        let first = fallback_preset_id();
        let second = fallback_preset_id();
        assert_ne!(first, second);
    }

    #[test]
    fn matching_base_revision_is_accepted() {
        assert!(check_base_revision(7, 7).is_ok());
    }

    #[test]
    fn stale_base_revision_is_rejected_with_a_clear_message() {
        let message = check_base_revision(2, 3).expect_err("stale base must be rejected");
        assert!(message.starts_with("Edit rejected: stale revision"));
        assert!(message.contains("stale revision 2"));
        assert!(message.contains("current 3"));
    }
}
