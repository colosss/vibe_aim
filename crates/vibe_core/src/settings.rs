//! Persisted application settings schema.

use serde::{Deserialize, Serialize};

use crate::ids::PresetId;
use crate::monitor::MonitorId;
use crate::schema::CURRENT_SCHEMA_VERSION;

/// Modifier keys for a global hotkey.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyModifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl HotkeyModifiers {
    pub const NONE: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
    };

    pub const CTRL: Self = Self {
        ctrl: true,
        alt: false,
        shift: false,
        win: false,
    };

    pub const ALT: Self = Self {
        ctrl: false,
        alt: true,
        shift: false,
        win: false,
    };

    pub const SHIFT: Self = Self {
        ctrl: false,
        alt: false,
        shift: true,
        win: false,
    };

    pub const WIN: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
        win: true,
    };
}

/// A global hotkey expressed as modifiers plus a Win32 virtual-key code.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    pub modifiers: HotkeyModifiers,
    pub vk: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyConfig {
    pub open_editor: Hotkey,
    pub toggle_overlay: Hotkey,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        let ctrl_alt = HotkeyModifiers {
            ctrl: true,
            alt: true,
            ..HotkeyModifiers::NONE
        };
        Self {
            // Ctrl+Alt+E
            open_editor: Hotkey {
                modifiers: ctrl_alt,
                vk: 0x45,
            },
            // Ctrl+Alt+H
            toggle_overlay: Hotkey {
                modifiers: ctrl_alt,
                vk: 0x48,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditorPrefs {
    pub zoom: f32,
    pub show_grid: bool,
    pub show_center_guides: bool,
}

impl Default for EditorPrefs {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            show_grid: true,
            show_center_guides: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    pub schema_version: u32,
    pub last_preset: Option<PresetId>,
    pub selected_monitor: Option<MonitorId>,
    /// Fallback heuristic if the monitor id is no longer present.
    pub selected_monitor_rect: Option<(i32, i32, i32, i32)>,
    pub overlay_visible: bool,
    pub hotkeys: HotkeyConfig,
    pub editor: EditorPrefs,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            last_preset: None,
            selected_monitor: None,
            selected_monitor_rect: None,
            overlay_visible: true,
            hotkeys: HotkeyConfig::default(),
            editor: EditorPrefs::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::validate_settings;

    #[test]
    fn default_settings_values() {
        let settings = AppSettings::default();
        assert_eq!(settings.schema_version, CURRENT_SCHEMA_VERSION);
        assert!(settings.overlay_visible);
        assert_eq!(settings.last_preset, None);
        assert_eq!(settings.selected_monitor, None);
        assert_eq!(settings.selected_monitor_rect, None);
        assert!(validate_settings(&settings).is_ok());
    }

    #[test]
    fn default_hotkeys_are_ctrl_alt() {
        let hotkeys = HotkeyConfig::default();

        assert!(hotkeys.open_editor.modifiers.ctrl);
        assert!(hotkeys.open_editor.modifiers.alt);
        assert!(!hotkeys.open_editor.modifiers.shift);
        assert!(!hotkeys.open_editor.modifiers.win);
        assert_eq!(hotkeys.open_editor.vk, 0x45);

        assert!(hotkeys.toggle_overlay.modifiers.ctrl);
        assert!(hotkeys.toggle_overlay.modifiers.alt);
        assert_eq!(hotkeys.toggle_overlay.vk, 0x48);
        assert_ne!(hotkeys.open_editor, hotkeys.toggle_overlay);
    }

    #[test]
    fn modifier_constants() {
        const {
            assert!(!HotkeyModifiers::NONE.ctrl);
            assert!(!HotkeyModifiers::NONE.alt);
            assert!(!HotkeyModifiers::NONE.shift);
            assert!(!HotkeyModifiers::NONE.win);

            assert!(HotkeyModifiers::CTRL.ctrl);
            assert!(!HotkeyModifiers::CTRL.alt);

            assert!(HotkeyModifiers::ALT.alt);
            assert!(HotkeyModifiers::SHIFT.shift);
            assert!(HotkeyModifiers::WIN.win);
        }
    }

    #[test]
    fn editor_prefs_defaults() {
        let prefs = EditorPrefs::default();
        assert_eq!(prefs.zoom, 1.0);
        assert!(prefs.show_grid);
        assert!(prefs.show_center_guides);
    }
}
