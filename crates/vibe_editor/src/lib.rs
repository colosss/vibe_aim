//! Editor UI contract for Vibe Aim.
//!
//! The editor is a pure egui layer over controller-owned state. It performs no
//! file IO and never calls Win32 directly. All side effects leave the editor as
//! [`EditorEffect`] values carried over the shared `AppEvent` channel.

use std::sync::mpsc::Sender;
use std::sync::Arc;

use vibe_core::events::AppEvent;
use vibe_core::image::AssetCache;
use vibe_core::model::{Preset, PresetSummary};
use vibe_core::monitor::{MonitorId, MonitorInfo};
use vibe_core::settings::HotkeyConfig;

pub use vibe_core::events::{EditorEvent as EditorEffect, PngIntent, StartMode};

/// Snapshot published by the controller for the editor frame.
///
/// `preset`, `draft_revision`, `assets`, and the settings mirrors are the
/// authoritative draft. The editor keeps a transient working copy and commits
/// changes back through [`EditorEffect`].
#[derive(Clone, Debug)]
pub struct EditorInput {
    pub preset: Preset,
    /// Monotonic controller revision. A change means the draft was replaced.
    pub draft_revision: u64,
    /// Shared decoded-asset cache. Clones are cheap `Arc` clones.
    pub assets: Arc<AssetCache>,
    pub presets: Vec<PresetSummary>,
    pub monitors: Vec<MonitorInfo>,
    pub selected_monitor: Option<MonitorId>,
    pub overlay_visible: bool,
    /// Controller-side unsaved-changes flag.
    pub dirty: bool,
    pub platform_error: Option<String>,
    /// Current global hotkey configuration (mirror of `AppSettings`).
    pub hotkeys: HotkeyConfig,
    /// Sender for editor effects. The controller supplies a clone of the
    /// single `AppEvent` channel sender; `None` disables outgoing effects
    /// (useful for isolated tests).
    pub events: Option<EditorEventSender>,
}

impl EditorInput {
    /// Sends an editor effect into the shared `AppEvent` channel.
    ///
    /// Returns `false` when no sender was supplied or the controller receiver
    /// is gone. The editor surfaces that as a status message instead of
    /// panicking.
    pub fn send(&self, effect: EditorEffect) -> bool {
        match &self.events {
            Some(sender) => sender.send(effect),
            None => false,
        }
    }

    /// Convenience for the controller wiring: attach the shared sender.
    #[must_use]
    pub fn with_events(mut self, sender: Sender<AppEvent>) -> Self {
        self.events = Some(EditorEventSender::new(sender));
        self
    }
}

/// Typed sender for editor effects.
///
/// The editor never sees the receiver; the controller owns the single
/// `Receiver<AppEvent>` and dispatches `AppEvent::Editor(..)`.
#[derive(Clone)]
pub struct EditorEventSender(Sender<AppEvent>);

impl EditorEventSender {
    pub fn new(sender: Sender<AppEvent>) -> Self {
        Self(sender)
    }

    pub fn send(&self, effect: EditorEffect) -> bool {
        self.0.send(AppEvent::Editor(effect)).is_ok()
    }
}

impl std::fmt::Debug for EditorEventSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EditorEventSender")
    }
}

pub mod bridge;
pub use bridge::EditorBridge;

pub mod app;
pub mod dialogs;
pub mod effects;
pub mod elements;
pub mod hotkeys;
pub mod presets;
pub mod preview;
pub mod properties;
pub mod state;
pub mod toolbar;
