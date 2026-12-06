//! Editor-local transient mirror state (`UiState`) and commit/debounce logic.
//!
//! The controller owns the authoritative draft. This module keeps the working
//! copy used for immediate preview and commits changes back with
//! `EditorEffect::OverlayDirty` after a short debounce or an explicit
//! confirmation (focus loss, Enter, structural edit).

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::Context;
use vibe_core::events::HotkeySlot;
use vibe_core::ids::{ElementId, PresetId};
use vibe_core::image::AssetCache;
use vibe_core::model::{
    Beam, CenterDot, CenterShape, Element, ElementKind, ImageBeam, Preset, PresetSummary,
};
use vibe_core::monitor::{MonitorId, MonitorInfo};
use vibe_core::settings::HotkeyConfig;
use vibe_core::units::{Rgba, Vec2};

use crate::preview::PreviewCache;
use crate::{EditorEffect, EditorInput, StartMode};

/// How long a continuous edit (drag, typing) waits before it is committed.
const COMMIT_DEBOUNCE: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Center,
    Element(ElementId),
}

/// Action that was deferred because the draft has unsaved changes.
#[derive(Clone, Debug, PartialEq)]
pub enum PendingAction {
    OpenPreset(PresetId),
    NewPreset(StartMode),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameTarget {
    SaveAs,
    Rename,
}

/// Currently open modal dialog, if any.
#[derive(Clone, Debug)]
pub enum ModalState {
    Unsaved(PendingAction),
    DeletePreset(PresetId),
    Name { target: NameTarget, buffer: String },
}

/// Transient editor mirror. This is not persisted and never authoritative.
pub struct UiState {
    pub working: Preset,
    pub assets: Arc<AssetCache>,
    pub presets: Vec<PresetSummary>,
    pub monitors: Vec<MonitorInfo>,
    pub selected_monitor: Option<MonitorId>,
    pub overlay_visible: bool,
    pub dirty: bool,
    pub platform_error: Option<String>,

    pub hotkeys: HotkeyConfig,
    /// Config sent to the controller but not echoed back yet.
    pub hotkeys_pending: Option<HotkeyConfig>,
    pub hotkey_capture: Option<HotkeySlot>,
    pub show_hotkeys: bool,

    pub selection: Selection,
    pub anchor_pick: Option<ElementId>,
    /// High-water mark for locally allocated element ids. It never decreases,
    /// so a pending PNG replace request cannot target a reused id.
    pub next_element_id: u32,

    /// Monotonic local version used as the preview cache key.
    pub local_revision: u64,
    /// Monotonic local edit sequence.
    pub local_seq: u64,
    /// Sequence of the last `OverlayDirty` commit.
    pub committed_seq: u64,
    /// Last controller revision observed; the base revision for the next
    /// full-preset write. It advances even when local edits are kept, so the
    /// next commit carries the controller's latest revision.
    pub synced_revision: u64,
    /// A commit was sent and its echo has not arrived yet.
    pub awaiting_echo: bool,
    /// The controller rejected the last delivered draft (a commit or a save)
    /// without applying it, so the working copy is still an undelivered local
    /// draft.
    pub failed_commit: bool,
    pub commit_due: Option<Instant>,
    pub editing_text: bool,

    pub modal: Option<ModalState>,
    /// Pending action to execute after a successful Save.
    pub awaiting_save: Option<(PendingAction, u64)>,
    /// `platform_error` value observed when the pending save started. It lets
    /// the editor tell a real save rejection apart from an unrelated error that
    /// happens to arrive while the save is in flight.
    pub save_start_error: Option<String>,
    /// A Save/SaveAs was sent and its success has not been echoed yet. The draft
    /// stays dirty until the controller confirms it.
    pub save_in_flight: bool,
    /// Draft revision captured when the in-flight save started. The controller
    /// bumps it on success and leaves it unchanged on rejection.
    pub save_start_revision: u64,
    /// A PNG add/replace or drag-drop import is in flight. Editing is blocked
    /// while it is set so the controller's draft cannot change under a picker and
    /// then be overwritten by a stale full-preset commit.
    pub file_dialog_pending: bool,
    /// Publish generation observed when a dialog picker was requested, or `None`
    /// for a direct (drag-drop) import that has no request publish.
    pub file_dialog_since: Option<u64>,
    /// Extra publishes expected before a picker resolves because an in-flight
    /// commit echoes first.
    pub file_dialog_extra: u64,
    /// Asset-cache pointer at request time. A successful add/replace swaps the
    /// cache, which is how the editor notices the operation landed.
    pub file_dialog_assets_ptr: usize,
    /// Latest `EditorBridge` publish generation, refreshed each frame.
    pub publish_generation: u64,
    pub last_platform_error: Option<String>,
    pub last_emit_error: Option<String>,
    /// Transient, non-error message (for example "apply pending edits first").
    pub status: Option<String>,

    pub zoom: f32,
    pub one_to_one: bool,
    pub show_grid: bool,
    pub show_center_guides: bool,

    pub preview: PreviewCache,
}

impl UiState {
    pub fn new(input: &EditorInput) -> Self {
        let mut state = Self {
            working: input.preset.clone(),
            assets: input.assets.clone(),
            presets: input.presets.clone(),
            monitors: input.monitors.clone(),
            selected_monitor: input.selected_monitor.clone(),
            overlay_visible: input.overlay_visible,
            dirty: input.dirty,
            platform_error: input.platform_error.clone(),

            hotkeys: input.hotkeys,
            hotkeys_pending: None,
            hotkey_capture: None,
            show_hotkeys: false,

            selection: Selection::Center,
            anchor_pick: None,
            next_element_id: 1,

            local_revision: 0,
            local_seq: 0,
            committed_seq: 0,
            synced_revision: input.draft_revision,
            awaiting_echo: false,
            failed_commit: false,
            commit_due: None,
            editing_text: false,

            modal: None,
            awaiting_save: None,
            save_start_error: None,
            save_in_flight: false,
            save_start_revision: 0,
            file_dialog_pending: false,
            file_dialog_since: None,
            file_dialog_extra: 0,
            file_dialog_assets_ptr: 0,
            publish_generation: 0,
            last_platform_error: input.platform_error.clone(),
            last_emit_error: None,
            status: None,

            zoom: 4.0,
            one_to_one: false,
            show_grid: true,
            show_center_guides: true,

            preview: PreviewCache::default(),
        };
        state.bump_next_element_id();
        state
    }

    /// Applies a new controller snapshot without losing local edits.
    ///
    /// The draft is only replaced when no field is being edited, no local edit
    /// is waiting to be committed, and no save is in flight.
    pub fn sync(&mut self, input: &EditorInput) {
        self.presets = input.presets.clone();
        self.monitors = input.monitors.clone();
        self.selected_monitor = input.selected_monitor.clone();
        self.overlay_visible = input.overlay_visible;
        self.dirty = input.dirty;
        self.platform_error = input.platform_error.clone();
        self.assets = input.assets.clone();

        if self.hotkey_capture.is_none() {
            match self.hotkeys_pending {
                Some(pending) if input.hotkeys == pending => {
                    self.hotkeys = input.hotkeys;
                    self.hotkeys_pending = None;
                }
                Some(_) if input.platform_error.is_some() => {
                    // Conflict or rejection: keep the controller's working config.
                    // If the request is accepted later, the echoed config still
                    // reaches the editor through the `None` branch below.
                    self.hotkeys = input.hotkeys;
                    self.hotkeys_pending = None;
                }
                Some(_) => {}
                None => self.hotkeys = input.hotkeys,
            }
        }

        let error_changed = input.platform_error != self.last_platform_error;
        if error_changed {
            if let Some(error) = input.platform_error.as_deref() {
                // Only a rejected commit (`on_overlay_dirty` reports it as
                // "Edit rejected: ..." without a revision bump) concerns the
                // in-flight commit. Every other error is unrelated and must not
                // disturb the commit, a pending save, or the unsaved dialog.
                if self.awaiting_echo && is_edit_error(error) {
                    self.failed_commit = true;
                    self.awaiting_echo = false;
                    // Avoid resending the same rejected working copy in a loop.
                    self.commit_due = None;
                }
            }
            self.last_platform_error = input.platform_error.clone();
        }

        let revision_changed = input.draft_revision != self.synced_revision;
        let preset_changed = input.preset.id != self.working.id;

        // Resolve an in-flight Save/SaveAs before touching the draft. The draft
        // stays dirty (`save_in_flight`) until the controller echoes success, so
        // a slow or failed save is never reported as "Saved" prematurely.
        if self.save_in_flight {
            let advanced = input.draft_revision != self.save_start_revision;
            if !input.dirty && advanced {
                // Success: the controller persisted the draft we sent.
                self.save_in_flight = false;
                self.failed_commit = false;
                self.committed_seq = self.local_seq;
            } else if self.save_failed(input) {
                // Rejected: keep the working copy as an undelivered draft.
                self.save_in_flight = false;
                self.failed_commit = true;
                self.awaiting_save = None;
                self.save_start_error = None;
            }
        }

        // A picker/import resolves on an error, a preset change, or a swapped
        // asset cache. Cancelling a dialog has none of these, so it is handled
        // by `observe_publish`.
        let assets_changed = Arc::as_ptr(&input.assets) as usize != self.file_dialog_assets_ptr;
        if self.file_dialog_pending && (error_changed || preset_changed || assets_changed) {
            self.file_dialog_pending = false;
            self.file_dialog_since = None;
        }

        // While the save result is still outstanding, keep the working copy and
        // do not apply controller revisions over the draft being saved.
        if !self.save_in_flight && (revision_changed || preset_changed) {
            // Undelivered local edits: either a sequence the controller has not
            // seen yet, or a commit it rejected (`failed_commit`) whose content
            // still lives only in the working copy. Both must survive a preset
            // switch instead of being overwritten by `apply_preset`.
            let has_local = self.local_seq != self.committed_seq || self.failed_commit;
            if self.awaiting_echo {
                // The controller advanced past our in-flight commit. If newer
                // local edits exist, keep them and resync the revision so the
                // next commit carries the complete working copy.
                self.awaiting_echo = false;
                if has_local || self.awaiting_save.is_some() {
                    self.synced_revision = input.draft_revision;
                    if preset_changed && self.awaiting_save.is_none() {
                        self.merge_local_into(input);
                    }
                } else if !self.editing_text || preset_changed {
                    self.apply_preset(input);
                }
            } else {
                let can_apply = (!self.editing_text || preset_changed)
                    && !has_local
                    && self.awaiting_save.is_none();
                if can_apply {
                    self.apply_preset(input);
                } else if has_local || self.awaiting_save.is_some() {
                    self.synced_revision = input.draft_revision;
                    if preset_changed && self.awaiting_save.is_none() {
                        self.merge_local_into(input);
                    }
                }
            }
        }

        // Clear a transient "wait for pending edits" message once the commit
        // has been echoed and there is nothing left to deliver.
        if !self.awaiting_echo && self.local_seq == self.committed_seq && !self.failed_commit {
            self.status = None;
        }
    }

    /// Carries local composition edits over to a newly opened preset while
    /// keeping the controller-provided identity and name.
    ///
    /// The carried-over composition is still an undelivered local draft for the
    /// new preset, so it is marked edited and scheduled for commit. Without
    /// this the preserved edits would be stranded (never committed) and the
    /// editor would report the draft as clean.
    fn merge_local_into(&mut self, input: &EditorInput) {
        let mut merged = input.preset.clone();
        merged.center = self.working.center.clone();
        merged.elements = self.working.elements.clone();
        merged.edge_mode = self.working.edge_mode;
        self.working = merged;
        self.synced_revision = input.draft_revision;
        self.local_revision = self.local_revision.wrapping_add(1);
        self.bump_next_element_id();
        self.anchor_pick = None;
        self.hotkey_capture = None;
        self.modal = None;
        self.failed_commit = false;
        self.local_seq = self.local_seq.wrapping_add(1);
        self.commit_due = Some(Instant::now() + COMMIT_DEBOUNCE);
        self.validate_selection();
    }

    fn apply_preset(&mut self, input: &EditorInput) {
        let previous_id = self.working.id.clone();
        self.working = input.preset.clone();
        self.synced_revision = input.draft_revision;
        self.local_revision = self.local_revision.wrapping_add(1);
        self.bump_next_element_id();
        self.awaiting_echo = false;
        self.failed_commit = false;
        self.commit_due = None;
        self.committed_seq = self.local_seq;

        if previous_id != self.working.id {
            self.selection = Selection::Center;
            self.anchor_pick = None;
            self.hotkey_capture = None;
            self.modal = None;
        }
        self.validate_selection();
    }

    fn validate_selection(&mut self) {
        if let Selection::Element(id) = self.selection {
            if !self.working.elements.iter().any(|element| element.id == id) {
                self.selection = Selection::Center;
            }
        }
        if let Some(id) = self.anchor_pick {
            let still_image = self.working.elements.iter().any(|element| {
                element.id == id && matches!(&element.kind, ElementKind::ImageBeam(_))
            });
            if !still_image {
                self.anchor_pick = None;
            }
        }
    }

    /// True when the controller draft or the local mirror has unsaved changes.
    pub fn is_dirty(&self) -> bool {
        self.dirty
            || self.local_seq != self.committed_seq
            || self.awaiting_echo
            || self.failed_commit
            || self.save_in_flight
    }

    /// True when the editor may mutate the draft. Editing is blocked while a
    /// save is in flight (so the dirty flag stays honest) and while a file
    /// dialog is open (so the controller's draft cannot change under a picker).
    pub fn can_edit(&self) -> bool {
        self.awaiting_save.is_none() && !self.save_in_flight && !self.file_dialog_pending
    }

    /// Records that a PNG picker was requested. Editing stays blocked until the
    /// controller adds the asset, reports an error, or publishes enough to show
    /// the dialog was cancelled.
    pub fn begin_file_dialog(&mut self) {
        self.file_dialog_pending = true;
        self.file_dialog_since = Some(self.publish_generation);
        self.file_dialog_extra = if self.awaiting_echo { 1 } else { 0 };
        self.file_dialog_assets_ptr = Arc::as_ptr(&self.assets) as usize;
    }

    /// Records a direct drag-drop import, which has no request publish.
    pub fn begin_direct_file_op(&mut self) {
        self.file_dialog_pending = true;
        self.file_dialog_since = None;
        self.file_dialog_extra = 0;
        self.file_dialog_assets_ptr = Arc::as_ptr(&self.assets) as usize;
    }

    /// Clears a finished picker once the controller has published both the
    /// request and its resolution (a path or a cancel).
    pub fn observe_publish(&mut self, generation: u64) {
        if let Some(since) = self.file_dialog_since {
            if generation
                >= since
                    .saturating_add(2)
                    .saturating_add(self.file_dialog_extra)
            {
                self.file_dialog_pending = false;
                self.file_dialog_since = None;
            }
        }
    }

    /// Marks a local edit and schedules a debounced commit.
    pub fn mark_edited(&mut self) {
        self.local_revision = self.local_revision.wrapping_add(1);
        self.local_seq = self.local_seq.wrapping_add(1);
        self.commit_due = Some(Instant::now() + COMMIT_DEBOUNCE);
    }

    /// Commits the local working copy now, if it has uncommitted edits.
    pub fn commit_now(&mut self) -> Option<EditorEffect> {
        // Do not race a Save that is being acknowledged; its echo advances the
        // committed sequence.
        if self.save_in_flight {
            return None;
        }
        if self.committed_seq == self.local_seq {
            return None;
        }
        // Serialize commits: wait for the controller to echo the previous one
        // before sending another. Local edits keep accumulating meanwhile.
        if self.awaiting_echo {
            return None;
        }
        // Keep invalid intermediate values local; the status bar explains why
        // the commit is withheld. The controller would reject them anyway.
        if vibe_core::validate::validate_preset(&self.working).is_err() {
            return None;
        }
        self.committed_seq = self.local_seq;
        self.commit_due = None;
        self.awaiting_echo = true;
        self.failed_commit = false;
        Some(EditorEffect::OverlayDirty {
            preset: self.working.clone(),
            base_revision: self.synced_revision,
        })
    }

    /// Begins a Save. The draft stays dirty until the controller echoes success;
    /// `committed_seq` is advanced only in [`Self::sync`].
    pub fn prepare_save(&mut self, input: &EditorInput) {
        self.begin_save(input);
    }

    /// Begins a Save As; the controller will echo a new preset id on success.
    pub fn prepare_save_as(&mut self, input: &EditorInput) {
        self.begin_save(input);
    }

    fn begin_save(&mut self, input: &EditorInput) {
        self.save_in_flight = true;
        self.save_start_error = input.platform_error.clone();
        self.save_start_revision = input.draft_revision;
        self.commit_due = None;
    }

    /// Throws away local edits and returns to the last controller snapshot.
    pub fn discard_local(&mut self, input: &EditorInput) {
        self.working = input.preset.clone();
        self.synced_revision = input.draft_revision;
        self.local_seq = self.committed_seq;
        self.awaiting_echo = false;
        self.failed_commit = false;
        self.commit_due = None;
        self.awaiting_save = None;
        self.save_start_error = None;
        self.save_in_flight = false;
        self.file_dialog_pending = false;
        self.file_dialog_since = None;
        self.local_revision = self.local_revision.wrapping_add(1);
        self.validate_selection();
        self.bump_next_element_id();
    }

    /// Returns the deferred action once a Save has been confirmed.
    pub fn take_resolved_save(&mut self, input: &EditorInput) -> Option<PendingAction> {
        let (action, revision) = self.awaiting_save.clone()?;
        if !input.dirty
            && (input.draft_revision != revision || self.local_seq == self.committed_seq)
        {
            self.awaiting_save = None;
            self.save_start_error = None;
            return Some(action);
        }
        None
    }

    /// True when an in-flight Save/SaveAs was rejected by the controller.
    ///
    /// `platform_error` carries every failure, so its mere presence must not
    /// cancel a pending save. A rejection is recognized only when a *new*
    /// save-prefixed error appears and the revision has not advanced past the
    /// save (a successful save bumps the revision and clears the dirty flag).
    fn save_failed(&self, input: &EditorInput) -> bool {
        let Some(error) = input.platform_error.as_deref() else {
            return false;
        };
        if self.save_start_error.as_deref() == Some(error) {
            return false;
        }
        // A stale full-preset write is rejected at any revision: the controller
        // may have advanced past `save_start_revision` between the request and
        // the rejection, so the same-revision check below does not apply.
        if is_stale_revision_error(error) {
            return true;
        }
        input.draft_revision == self.save_start_revision && is_save_error(error)
    }

    pub fn selected_element(&self) -> Option<&Element> {
        match self.selection {
            Selection::Center => None,
            Selection::Element(id) => self
                .working
                .elements
                .iter()
                .find(|element| element.id == id),
        }
    }

    pub fn selected_element_mut(&mut self) -> Option<&mut Element> {
        match self.selection {
            Selection::Center => None,
            Selection::Element(id) => self
                .working
                .elements
                .iter_mut()
                .find(|element| element.id == id),
        }
    }

    pub fn selected_visible(&self) -> bool {
        match self.selection {
            Selection::Center => self.working.center.visible,
            Selection::Element(id) => self
                .working
                .elements
                .iter()
                .find(|element| element.id == id)
                .is_some_and(|element| element.visible),
        }
    }

    pub fn add_beam(&mut self) -> ElementId {
        let id = self.allocate_element_id();
        self.working.elements.push(default_beam(id));
        self.selection = Selection::Element(id);
        self.anchor_pick = None;
        id
    }

    pub fn duplicate_selected(&mut self) -> bool {
        let Selection::Element(id) = self.selection else {
            return false;
        };
        let Some(index) = self
            .working
            .elements
            .iter()
            .position(|element| element.id == id)
        else {
            return false;
        };

        let new_id = self.allocate_element_id();
        let mut copy = self.working.elements[index].clone();
        copy.id = new_id;
        self.working.elements.insert(index + 1, copy);
        self.selection = Selection::Element(new_id);
        self.anchor_pick = None;
        true
    }

    pub fn remove_selected(&mut self) -> bool {
        let Selection::Element(id) = self.selection else {
            return false;
        };
        let before = self.working.elements.len();
        self.working.elements.retain(|element| element.id != id);
        if self.working.elements.len() == before {
            return false;
        }
        self.selection = Selection::Center;
        if self.anchor_pick == Some(id) {
            self.anchor_pick = None;
        }
        true
    }

    /// Moves an element one step in draw order. `raise = true` moves it toward
    /// the top (higher index); `false` moves it toward the bottom.
    pub fn move_element(&mut self, index: usize, raise: bool) -> bool {
        let len = self.working.elements.len();
        if index >= len {
            return false;
        }
        if raise {
            if index + 1 >= len {
                return false;
            }
            self.working.elements.swap(index, index + 1);
        } else {
            if index == 0 {
                return false;
            }
            self.working.elements.swap(index, index - 1);
        }
        true
    }

    pub fn toggle_selected_visible(&mut self) -> bool {
        match self.selection {
            Selection::Center => {
                self.working.center.visible = !self.working.center.visible;
                true
            }
            Selection::Element(id) => {
                let now_visible = self
                    .working
                    .elements
                    .iter_mut()
                    .find(|element| element.id == id)
                    .map(|element| {
                        element.visible = !element.visible;
                        element.visible
                    });
                match now_visible {
                    Some(false) => {
                        // Picking an anchor on a hidden image is meaningless.
                        if self.anchor_pick == Some(id) {
                            self.anchor_pick = None;
                        }
                        true
                    }
                    Some(true) => true,
                    None => false,
                }
            }
        }
    }

    fn allocate_element_id(&mut self) -> ElementId {
        let id = ElementId(self.next_element_id);
        self.next_element_id = self.next_element_id.saturating_add(1);
        id
    }

    fn bump_next_element_id(&mut self) {
        let max = self
            .working
            .elements
            .iter()
            .map(|element| element.id.0)
            .max()
            .unwrap_or(0);
        self.next_element_id = self.next_element_id.max(max.saturating_add(1));
    }
}

fn default_beam(id: ElementId) -> Element {
    Element {
        id,
        visible: true,
        kind: ElementKind::Beam(Beam {
            length_px: 48.0,
            thickness_px: 4.0,
            color: Rgba {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
            opacity: 1.0,
            stroke: None,
            angle_deg: 0.0,
            distance_px: 12.0,
            rotation_deg: 0.0,
            corner_radius_px: 0.0,
        }),
    }
}

/// Builds a default center dot for previews/tests where the controller did not
/// provide one. The controller normally supplies the real value.
#[allow(dead_code)]
pub(crate) fn default_center() -> CenterDot {
    CenterDot {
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
    }
}

/// Builds a default image beam for tests and drag-drop placeholders.
#[allow(dead_code)]
pub(crate) fn default_image_beam(asset: vibe_core::ids::AssetId) -> ImageBeam {
    ImageBeam {
        asset,
        size_px: Vec2 { x: 64.0, y: 64.0 },
        anchor_norm: Vec2 { x: 0.5, y: 0.5 },
        position_px: Vec2::default(),
        rotation_deg: 0.0,
        opacity: 1.0,
    }
}

/// Commit rejections from `on_overlay_dirty` are reported with this prefix.
fn is_edit_error(message: &str) -> bool {
    message.starts_with("Edit rejected")
}

/// Save rejections/failures from `on_save`/`on_save_as` use a `Save`-prefixed
/// message. Other failures (monitor, hotkey, renderer, settings) use different
/// prefixes, which lets the editor avoid cancelling a pending save on an
/// unrelated error. The successful "Saved as ..." warning does not match
/// because it has no space after `Save`.
fn is_save_error(message: &str) -> bool {
    message.starts_with("Save ")
}

/// A full-preset write rejected because its `base_revision` was stale. The
/// controller emits this for `OverlayDirty`, `Save`, and `SaveAs`, so a save
/// rejection must be recognized regardless of its message prefix.
fn is_stale_revision_error(message: &str) -> bool {
    message.starts_with("Edit rejected: stale revision")
}

/// Sends one effect and records a visible error if the channel is missing.
pub fn emit(state: &mut UiState, input: &EditorInput, effect: EditorEffect) -> bool {
    if crate::effects::emit(input, effect) {
        state.last_emit_error = None;
        true
    } else {
        state.last_emit_error =
            Some("Editor event channel is unavailable; changes are not being sent.".to_string());
        false
    }
}

/// Commits the local mirror immediately.
pub fn commit_now_emit(state: &mut UiState, input: &EditorInput) {
    let previous_committed = state.committed_seq;
    if let Some(effect) = state.commit_now() {
        if !emit(state, input, effect) {
            // Roll back the local commit marker so the edit remains dirty and
            // can be retried (for example after the controller reconnects).
            state.awaiting_echo = false;
            state.committed_seq = previous_committed;
            state.commit_due = None;
        }
    }
}

/// Delivers pending local edits before an action the controller applies to its
/// committed draft (PNG add/replace, drag-drop, export, duplicate).
///
/// Returns `true` when the editor is in sync and the caller may emit the action;
/// otherwise sets `message` and returns `false`. A stale full-preset commit after
/// the controller already mutated the draft would overwrite that mutation, so the
/// action is withheld until the editor is caught up.
pub fn ensure_delivered_before(state: &mut UiState, input: &EditorInput, message: &str) -> bool {
    if state.save_in_flight || state.file_dialog_pending {
        state.status = Some(message.to_string());
        return false;
    }
    let was_awaiting = state.awaiting_echo;
    if state.local_seq != state.committed_seq {
        commit_now_emit(state, input);
    }
    if was_awaiting || state.local_seq != state.committed_seq || state.failed_commit {
        state.status = Some(message.to_string());
        false
    } else {
        state.status = None;
        true
    }
}

/// Debounced commit driver. Called once per visible frame.
pub fn flush_commit(state: &mut UiState, input: &EditorInput, ctx: &Context) {
    let Some(due) = state.commit_due else {
        return;
    };

    let now = Instant::now();
    let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
    let pointer_down = ctx.input(|i| i.pointer.any_down());

    // Commit after the debounce even while a widget still owns keyboard focus:
    // egui keeps focus on a `DragValue` after typing, and every keystroke
    // already resets `commit_due` through `mark_edited`. Holding the pointer
    // down (drag/slider) is the only reason to keep the edit local.
    if enter || (due <= now && !pointer_down) {
        commit_now_emit(state, input);
    } else if due > now && !pointer_down {
        // No interaction is in progress: wake up exactly when the debounce
        // expires. While dragging, the next input event repaints.
        ctx.request_repaint_after(due.saturating_duration_since(now));
    }
}

/// Runs an action immediately or opens the unsaved-changes dialog.
pub fn request_action(
    state: &mut UiState,
    input: &EditorInput,
    ctx: &Context,
    action: PendingAction,
) {
    // A save with a deferred action is already in flight. Closing is still
    // allowed (it cancels the deferred action); other actions wait for it.
    if state.awaiting_save.is_some() {
        if matches!(&action, PendingAction::Close) {
            state.awaiting_save = None;
            state.save_start_error = None;
            perform_action(state, input, ctx, action);
        }
        return;
    }
    if state.is_dirty() {
        state.modal = Some(ModalState::Unsaved(action));
    } else {
        perform_action(state, input, ctx, action);
    }
}

/// Executes a confirmed action.
pub fn perform_action(
    state: &mut UiState,
    input: &EditorInput,
    ctx: &Context,
    action: PendingAction,
) {
    state.modal = None;
    state.anchor_pick = None;
    state.hotkey_capture = None;
    match action {
        PendingAction::Close => {
            if emit(state, input, EditorEffect::Close) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        }
        PendingAction::OpenPreset(id) => {
            emit(state, input, EditorEffect::OpenPreset(id));
        }
        PendingAction::NewPreset(mode) => {
            emit(state, input, EditorEffect::NewPreset(mode));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vibe_core::model::EdgeMode;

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
            elements: Vec::new(),
            edge_mode: EdgeMode::AntiAliased,
        }
    }

    fn sample_input(preset: Preset) -> EditorInput {
        EditorInput {
            preset,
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

    fn preset_with_id(id: &str, name: &str) -> Preset {
        let mut preset = sample_preset();
        preset.id = PresetId(id.to_string());
        preset.name = name.to_string();
        preset
    }

    #[test]
    fn commit_emits_overlay_dirty_once() {
        let mut state = UiState::new(&sample_input(sample_preset()));
        state.mark_edited();

        let effect = state.commit_now().expect("dirty state must commit");
        assert!(matches!(effect, EditorEffect::OverlayDirty { .. }));
        assert_eq!(state.local_seq, state.committed_seq);
        assert!(state.awaiting_echo);
        assert!(state.commit_now().is_none());
    }

    #[test]
    fn commit_carries_the_last_controller_revision() {
        let mut input = sample_input(sample_preset());
        input.draft_revision = 5;
        let mut state = UiState::new(&input);
        state.mark_edited();

        match state.commit_now().expect("dirty state must commit") {
            EditorEffect::OverlayDirty { base_revision, .. } => assert_eq!(base_revision, 5),
            other => panic!("expected OverlayDirty, got {other:?}"),
        }
    }

    #[test]
    fn stale_rejection_keeps_local_edits_and_advances_the_base_revision() {
        let mut input = sample_input(sample_preset());
        input.draft_revision = 1;
        let mut state = UiState::new(&input);
        state.working.center.width_px = 21.0;
        state.mark_edited();

        match state.commit_now().expect("dirty state must commit") {
            EditorEffect::OverlayDirty { base_revision, .. } => assert_eq!(base_revision, 1),
            other => panic!("expected OverlayDirty, got {other:?}"),
        }

        // The controller advanced to revision 2 and rejected the base-1 write.
        let mut rejected = sample_input(sample_preset());
        rejected.draft_revision = 2;
        rejected.dirty = true;
        rejected.platform_error = Some("Edit rejected: stale revision 1 (current 2).".to_string());
        state.sync(&rejected);

        assert!(state.failed_commit);
        assert!(!state.awaiting_echo);
        // Local edits survive the stale rejection.
        assert_eq!(state.working.center.width_px, 21.0);
        assert_eq!(state.synced_revision, 2);

        // The retry is based on the new controller revision.
        state.mark_edited();
        match state.commit_now().expect("retry must commit") {
            EditorEffect::OverlayDirty { base_revision, .. } => assert_eq!(base_revision, 2),
            other => panic!("expected OverlayDirty, got {other:?}"),
        }
    }

    #[test]
    fn stale_save_rejection_keeps_the_pending_edit() {
        let base = sample_input(sample_preset());
        let mut state = UiState::new(&base);
        state.working.center.width_px = 33.0;
        state.mark_edited();
        state.prepare_save(&base);

        // A controller mutation advanced the draft while the save was in flight.
        let mut rejected = sample_input(sample_preset());
        rejected.draft_revision = 2;
        rejected.dirty = true;
        rejected.platform_error = Some("Edit rejected: stale revision 1 (current 2).".to_string());
        state.sync(&rejected);

        assert!(!state.save_in_flight);
        assert!(state.failed_commit);
        assert_eq!(state.working.center.width_px, 33.0);
        assert_eq!(state.synced_revision, 2);
    }

    #[test]
    fn add_beam_selects_new_element() {
        let mut state = UiState::new(&sample_input(sample_preset()));
        let id = state.add_beam();
        assert_eq!(state.working.elements.len(), 1);
        assert_eq!(state.selection, Selection::Element(id));
    }

    #[test]
    fn sync_applies_clean_revision() {
        let mut state = UiState::new(&sample_input(sample_preset()));
        let mut input = sample_input(sample_preset());
        input.draft_revision = 2;
        input.preset.name = "Remote".to_string();

        state.sync(&input);
        assert_eq!(state.working.name, "Remote");
        assert_eq!(state.synced_revision, 2);
    }

    #[test]
    fn sync_keeps_uncommitted_local_edits() {
        let mut state = UiState::new(&sample_input(sample_preset()));
        state.working.name = "Local".to_string();
        state.mark_edited();

        let mut input = sample_input(sample_preset());
        input.draft_revision = 2;
        input.preset.name = "Remote".to_string();

        state.sync(&input);
        assert_eq!(state.working.name, "Local");
    }

    #[test]
    fn discard_local_returns_to_controller_snapshot() {
        let mut state = UiState::new(&sample_input(sample_preset()));
        state.working.name = "Local".to_string();
        state.mark_edited();

        let input = sample_input(sample_preset());
        state.discard_local(&input);
        assert_eq!(state.working.name, "Test");
        assert_eq!(state.local_seq, state.committed_seq);
        assert!(!state.awaiting_echo);
    }

    #[test]
    fn sync_applies_a_different_preset_when_clean() {
        let mut state = UiState::new(&sample_input(sample_preset()));
        let mut input = sample_input(preset_with_id("other", "Other"));
        input.draft_revision = 2;

        state.sync(&input);
        assert_eq!(state.working.id, PresetId("other".to_string()));
    }

    #[test]
    fn unrelated_platform_error_keeps_pending_save() {
        let base = sample_input(sample_preset());
        let mut state = UiState::new(&base);
        state.awaiting_save = Some((PendingAction::Close, base.draft_revision));
        state.prepare_save(&base);

        let mut input = sample_input(sample_preset());
        input.dirty = true;
        input.platform_error = Some("Platform error: monitor disconnected".to_string());

        state.sync(&input);
        assert!(state.save_in_flight);
        assert!(state.take_resolved_save(&input).is_none());
        assert!(state.awaiting_save.is_some());
    }

    #[test]
    fn preexisting_platform_error_does_not_cancel_pending_save() {
        let mut base = sample_input(sample_preset());
        base.platform_error = Some("Platform error: monitor disconnected".to_string());
        let mut state = UiState::new(&base);
        state.awaiting_save = Some((PendingAction::Close, base.draft_revision));
        state.prepare_save(&base);

        let mut input = sample_input(sample_preset());
        input.dirty = true;
        input.platform_error = Some("Platform error: monitor disconnected".to_string());

        state.sync(&input);
        assert!(state.save_in_flight);
        assert!(state.take_resolved_save(&input).is_none());
        assert!(state.awaiting_save.is_some());
    }

    #[test]
    fn save_failure_clears_pending_save() {
        let base = sample_input(sample_preset());
        let mut state = UiState::new(&base);
        state.awaiting_save = Some((PendingAction::Close, base.draft_revision));
        state.prepare_save(&base);

        let mut input = sample_input(sample_preset());
        input.dirty = true;
        input.platform_error = Some("Save rejected: missing asset 3".to_string());

        state.sync(&input);
        assert!(!state.save_in_flight);
        assert!(state.awaiting_save.is_none());
        assert!(state.take_resolved_save(&input).is_none());
        // The rejected draft stays dirty and is not shown as saved.
        assert!(state.failed_commit);
        assert!(state.is_dirty());
    }

    #[test]
    fn save_in_flight_keeps_dirty_until_success_echo() {
        let base = sample_input(sample_preset());
        let mut state = UiState::new(&base);
        state.working.center.width_px = 12.0;
        state.mark_edited();
        let local_seq = state.local_seq;

        state.prepare_save(&base);
        // Dirty must remain: the controller has not acknowledged the save yet.
        assert!(state.save_in_flight);
        assert!(state.is_dirty());
        assert_eq!(state.committed_seq, local_seq - 1);

        // Success echo: revision advanced and the controller reports clean.
        let mut echo = sample_input(sample_preset());
        echo.preset.center.width_px = 12.0;
        echo.draft_revision = 2;
        echo.dirty = false;
        state.sync(&echo);

        assert!(!state.save_in_flight);
        assert!(!state.is_dirty());
        assert_eq!(state.committed_seq, local_seq);
        assert_eq!(state.working.center.width_px, 12.0);
    }

    #[test]
    fn save_as_success_adopts_the_new_preset() {
        let base = sample_input(sample_preset());
        let mut state = UiState::new(&base);
        state.working.center.width_px = 30.0;
        state.mark_edited();
        state.prepare_save_as(&base);
        assert!(state.is_dirty());

        let mut echo = sample_input(preset_with_id("copy", "Copy"));
        echo.preset.center.width_px = 30.0;
        echo.draft_revision = 2;
        echo.dirty = false;
        state.sync(&echo);

        assert!(!state.save_in_flight);
        assert!(!state.is_dirty());
        assert_eq!(state.working.id, PresetId("copy".to_string()));
        assert_eq!(state.working.center.width_px, 30.0);
    }

    #[test]
    fn unrelated_platform_error_keeps_unsaved_modal() {
        let mut state = UiState::new(&sample_input(sample_preset()));
        state.modal = Some(ModalState::Unsaved(PendingAction::Close));

        let mut input = sample_input(sample_preset());
        input.platform_error = Some("Platform error: monitor disconnected".to_string());

        state.sync(&input);
        assert!(matches!(state.modal, Some(ModalState::Unsaved(_))));
    }

    #[test]
    fn rejected_local_draft_survives_preset_switch() {
        let mut state = UiState::new(&sample_input(sample_preset()));
        // A local composition edit, delivered but rejected by the controller.
        state.working.center.width_px = 42.0;
        state.mark_edited();
        assert!(state.commit_now().is_some());

        let mut rejected = sample_input(sample_preset());
        rejected.dirty = true;
        rejected.platform_error = Some("Edit rejected: missing asset 3".to_string());
        state.sync(&rejected);
        assert!(state.failed_commit);

        // The controller switches to a different preset. The undelivered local
        // edit must be carried over instead of being replaced by the new one.
        let mut switched = sample_input(preset_with_id("other", "Other"));
        switched.draft_revision = 2;
        switched.dirty = true;
        state.sync(&switched);

        assert_eq!(state.working.id, PresetId("other".to_string()));
        assert_eq!(state.working.center.width_px, 42.0);
        assert!(state.commit_due.is_some());
        assert!(state.local_seq != state.committed_seq);
    }

    #[test]
    fn ensure_delivered_before_commits_pending_edits() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let input = sample_input(sample_preset()).with_events(tx);
        let mut state = UiState::new(&input);
        state.working.center.width_px = 7.0;
        state.mark_edited();

        assert!(ensure_delivered_before(&mut state, &input, "msg"));
        assert_eq!(state.local_seq, state.committed_seq);
        assert!(state.awaiting_echo);
        assert!(state.status.is_none());
    }

    #[test]
    fn ensure_delivered_before_blocks_while_save_in_flight() {
        let input = sample_input(sample_preset());
        let mut state = UiState::new(&input);
        state.save_in_flight = true;

        assert!(!ensure_delivered_before(&mut state, &input, "blocked"));
        assert_eq!(state.status.as_deref(), Some("blocked"));
    }

    #[test]
    fn ensure_delivered_before_blocks_a_rejected_draft() {
        let input = sample_input(sample_preset());
        let mut state = UiState::new(&input);
        state.failed_commit = true;

        assert!(!ensure_delivered_before(&mut state, &input, "blocked"));
    }

    #[test]
    fn file_dialog_blocks_editing_until_two_publishes() {
        let input = sample_input(sample_preset());
        let mut state = UiState::new(&input);
        state.publish_generation = 5;
        state.begin_file_dialog();
        assert!(!state.can_edit());

        state.observe_publish(6);
        assert!(!state.can_edit(), "one publish is the request itself");
        state.observe_publish(7);
        assert!(state.can_edit(), "two publishes mean the dialog closed");
    }

    #[test]
    fn file_dialog_waits_for_an_extra_publish_when_a_commit_echoes_first() {
        let input = sample_input(sample_preset());
        let mut state = UiState::new(&input);
        state.awaiting_echo = true;
        state.publish_generation = 10;
        state.begin_file_dialog();
        assert_eq!(state.file_dialog_extra, 1);

        // Request + commit echo, but the picker has not resolved yet.
        state.observe_publish(12);
        assert!(!state.can_edit());
        state.observe_publish(13);
        assert!(state.can_edit());
    }

    #[test]
    fn file_dialog_clears_when_the_asset_cache_changes() {
        let input = sample_input(sample_preset());
        let mut state = UiState::new(&input);
        state.begin_file_dialog();
        assert!(!state.can_edit());

        // A swapped asset cache means the add/replace landed.
        let added = sample_input(sample_preset());
        state.sync(&added);
        assert!(state.can_edit());
    }
}
