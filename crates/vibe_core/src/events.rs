//! Plain-data events shared by the platform, editor, and composition root.
//!
//! No OS, UI, IO, or behavior belongs here. Events are constructed by the
//! platform/editor/app layers and carried over the single `AppEvent` channel.

use std::path::PathBuf;

use crate::error::PlatformError;
use crate::ids::{ElementId, PresetId};
use crate::model::Preset;
use crate::monitor::{MonitorId, MonitorInfo};
use crate::settings::HotkeyConfig;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeySlot {
    OpenEditor,
    ToggleOverlay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PngIntent {
    Add,
    Replace(ElementId),
}

/// Generic file-dialog request handled on the platform thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileDialogRequest {
    OpenPng(PngIntent),
    OpenBundle,
    SaveBundle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartMode {
    FourBeams,
    Empty,
}

/// Editor-to-controller effects. Also re-exported as `vibe_editor::EditorEffect`.
///
/// `Save`, `SaveAs`, and `OverlayDirty` carry the controller draft revision the
/// editor's working copy is based on. The controller applies such a full-preset
/// write only when `base_revision == draft.revision`; otherwise it rejects it
/// as stale and republishes its authoritative snapshot. This makes a lost
/// update impossible: a write based on an older draft can never overwrite a
/// newer controller change.
#[derive(Clone, Debug, PartialEq)]
pub enum EditorEvent {
    Save {
        preset: Preset,
        base_revision: u64,
    },
    SaveAs {
        preset: Preset,
        name: String,
        base_revision: u64,
    },
    RenamePreset(PresetId, String),
    ExportPreset,
    ImportPreset,
    NewPreset(StartMode),
    OpenPreset(PresetId),
    Duplicate(PresetId),
    Delete(PresetId),
    PickPng(PngIntent),
    AddAsset(PathBuf),
    ReplaceAsset {
        element: ElementId,
        path: PathBuf,
    },
    SelectMonitor(MonitorId),
    SetHotkeys(HotkeyConfig),
    ToggleOverlay(bool),
    OverlayDirty {
        preset: Preset,
        base_revision: u64,
    },
    DiscardChanges,
    Close,
}

/// Platform-to-controller events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlatformEvent {
    HotkeyOpenEditor,
    HotkeyToggleOverlay,
    TrayOpenEditor,
    TrayToggleOverlay,
    TrayQuit,
    DisplaysChanged(Vec<MonitorInfo>),
    MonitorLost(MonitorId),
    SecondInstanceLaunched,
    FilePicked {
        path: Option<PathBuf>,
        request: FileDialogRequest,
    },
    HotkeyConflict {
        slot: HotkeySlot,
        reason: String,
    },
    Error(PlatformError),
}

/// The single event channel consumed by the controller.
#[derive(Clone, Debug, PartialEq)]
pub enum AppEvent {
    Platform(PlatformEvent),
    Editor(EditorEvent),
    QuitRequested,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CenterDot, CenterShape, EdgeMode};
    use crate::units::Rgba;

    fn preset() -> Preset {
        Preset {
            schema_version: 1,
            id: PresetId::new("test"),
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

    #[test]
    fn full_draft_events_carry_a_base_revision() {
        let preset = preset();

        let dirty = EditorEvent::OverlayDirty {
            preset: preset.clone(),
            base_revision: 7,
        };
        assert_eq!(
            dirty,
            EditorEvent::OverlayDirty {
                preset: preset.clone(),
                base_revision: 7,
            }
        );
        assert_ne!(
            dirty,
            EditorEvent::OverlayDirty {
                preset: preset.clone(),
                base_revision: 8,
            }
        );

        let save = EditorEvent::Save {
            preset: preset.clone(),
            base_revision: 3,
        };
        assert_ne!(
            save,
            EditorEvent::Save {
                preset: preset.clone(),
                base_revision: 4,
            }
        );

        let save_as = EditorEvent::SaveAs {
            preset: preset.clone(),
            name: "Copy".to_string(),
            base_revision: 5,
        };
        assert_ne!(
            save_as,
            EditorEvent::SaveAs {
                preset,
                name: "Copy".to_string(),
                base_revision: 6,
            }
        );
    }
}
