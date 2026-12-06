//! Global hotkey registration with "conflict keeps the old registration".
//!
//! `RegisterHotKey` can reject a combination (already taken, reserved, invalid
//! virtual key). On failure the platform restores the previous working set and
//! reports [`PlatformEvent::HotkeyConflict`](vibe_core::events::PlatformEvent).

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};

use vibe_core::error::PlatformError;
use vibe_core::events::HotkeySlot;
use vibe_core::settings::{Hotkey, HotkeyConfig, HotkeyModifiers};

use crate::win32;

fn to_modifiers(modifiers: HotkeyModifiers) -> HOT_KEY_MODIFIERS {
    let mut raw = MOD_NOREPEAT.0;
    if modifiers.ctrl {
        raw |= MOD_CONTROL.0;
    }
    if modifiers.alt {
        raw |= MOD_ALT.0;
    }
    if modifiers.shift {
        raw |= MOD_SHIFT.0;
    }
    if modifiers.win {
        raw |= MOD_WIN.0;
    }
    HOT_KEY_MODIFIERS(raw)
}

unsafe fn register_one(hwnd: HWND, id: i32, hotkey: Hotkey) -> Result<(), PlatformError> {
    if hotkey.vk == 0 {
        return Err(PlatformError {
            code: 87, // ERROR_INVALID_PARAMETER
            message: "hotkey has no virtual-key code".to_string(),
        });
    }
    let modifiers = to_modifiers(hotkey.modifiers);
    unsafe { RegisterHotKey(Some(hwnd), id, modifiers, hotkey.vk) }
        .map_err(|error| win32::from_win_error(&format!("RegisterHotKey(id {id})"), error))
}

unsafe fn register_all(
    hwnd: HWND,
    config: HotkeyConfig,
) -> Result<(), (HotkeySlot, PlatformError)> {
    unsafe { register_one(hwnd, win32::HOTKEY_OPEN_EDITOR, config.open_editor) }
        .map_err(|error| (HotkeySlot::OpenEditor, error))?;

    if let Err(error) =
        unsafe { register_one(hwnd, win32::HOTKEY_TOGGLE_OVERLAY, config.toggle_overlay) }
    {
        // Roll back the slot that did register; the caller restores the old set.
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), win32::HOTKEY_OPEN_EDITOR);
        }
        return Err((HotkeySlot::ToggleOverlay, error));
    }

    Ok(())
}

unsafe fn unregister_all(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd), win32::HOTKEY_OPEN_EDITOR);
        let _ = UnregisterHotKey(Some(hwnd), win32::HOTKEY_TOGGLE_OVERLAY);
    }
}

/// Tracks the currently registered hotkey set so a failed update can restore it.
#[derive(Default)]
pub struct HotkeyManager {
    current: Option<HotkeyConfig>,
}

impl HotkeyManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Unregisters the current set, registers `config`, and restores the old set
    /// on any failure. Returns the failing slot and reason for `HotkeyConflict`.
    pub fn apply(
        &mut self,
        hwnd: HWND,
        config: HotkeyConfig,
    ) -> Result<(), (HotkeySlot, PlatformError)> {
        unsafe { unregister_all(hwnd) };

        match unsafe { register_all(hwnd, config) } {
            Ok(()) => {
                self.current = Some(config);
                Ok(())
            }
            Err((slot, error)) => {
                unsafe { unregister_all(hwnd) };
                if let Some(previous) = self.current {
                    // Best effort: if the old set cannot be restored there is
                    // nothing more the platform can do without a working set.
                    if unsafe { register_all(hwnd, previous) }.is_err() {
                        self.current = None;
                    }
                }
                Err((slot, error))
            }
        }
    }

    /// Unregisters everything (shutdown path).
    pub fn clear(&mut self, hwnd: HWND) {
        unsafe { unregister_all(hwnd) };
        self.current = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_modifiers_still_requests_no_repeat() {
        let raw = to_modifiers(HotkeyModifiers::NONE).0;
        assert_eq!(raw, MOD_NOREPEAT.0);
    }

    #[test]
    fn every_modifier_maps_to_its_win32_flag() {
        let modifiers = HotkeyModifiers {
            ctrl: true,
            alt: true,
            shift: true,
            win: true,
        };
        let raw = to_modifiers(modifiers).0;
        assert_ne!(raw & MOD_CONTROL.0, 0);
        assert_ne!(raw & MOD_ALT.0, 0);
        assert_ne!(raw & MOD_SHIFT.0, 0);
        assert_ne!(raw & MOD_WIN.0, 0);
        assert_ne!(raw & MOD_NOREPEAT.0, 0);
    }

    #[test]
    fn individual_modifiers_do_not_leak() {
        assert_eq!(
            to_modifiers(HotkeyModifiers::CTRL).0,
            MOD_NOREPEAT.0 | MOD_CONTROL.0
        );
        assert_eq!(
            to_modifiers(HotkeyModifiers::ALT).0,
            MOD_NOREPEAT.0 | MOD_ALT.0
        );
        assert_eq!(
            to_modifiers(HotkeyModifiers::SHIFT).0,
            MOD_NOREPEAT.0 | MOD_SHIFT.0
        );
        assert_eq!(
            to_modifiers(HotkeyModifiers::WIN).0,
            MOD_NOREPEAT.0 | MOD_WIN.0
        );
    }
}
