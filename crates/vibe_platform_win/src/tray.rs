//! Tray icon and context menu.
//!
//! The tray is the fallback control surface: open the editor, toggle the
//! overlay, or quit. `TrayQuit` is only reported as an event; the composition
//! root performs the actual shutdown (see `ARCHITECTURE.md` §5.6/§5.8).
//!
//! MANUAL TEST (Windows): confirm the icon appears, the menu opens on right
//! click, and all three items emit the expected events.

use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    NOTIFY_ICON_DATA_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, PostMessageW,
    SetForegroundWindow, TrackPopupMenu, HICON, IDI_APPLICATION, MF_SEPARATOR, MF_STRING,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TRACK_POPUP_MENU_FLAGS, WM_NULL,
};

use vibe_core::error::PlatformError;

use crate::win32;

/// A menu action selected from the tray context menu.
pub enum TrayAction {
    OpenEditor,
    ToggleOverlay,
    Quit,
}

const MENU_OPEN_EDITOR: i32 = 1;
const MENU_TOGGLE_OVERLAY: i32 = 2;
const MENU_QUIT: i32 = 3;

pub fn app_icon(instance: HINSTANCE) -> Result<HICON, PlatformError> {
    // Matches the integer icon resource in vibe_app.rc.
    const ICON_RESOURCE: PCWSTR = PCWSTR(101 as *const u16);
    // SAFETY: LoadIconW accepts an integer resource ID encoded as a pointer.
    // The returned handle is shared and the module remains loaded.
    unsafe {
        LoadIconW(Some(instance), ICON_RESOURCE)
            // Standalone platform examples do not link the app's resource.
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .map_err(|error| win32::from_win_error("LoadIconW", error))
    }
}

/// Owns the tray icon registration and removes it on drop.
pub struct TrayIcon {
    hwnd: HWND,
    id: u32,
    added: bool,
}

impl TrayIcon {
    /// Adds the tray icon. `hwnd` must be the platform's hidden top-level window.
    pub fn add(hwnd: HWND, icon: HICON) -> Result<Self, PlatformError> {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: win32::TRAY_ICON_ID,
            uFlags: NOTIFY_ICON_DATA_FLAGS(NIF_MESSAGE.0 | NIF_ICON.0 | NIF_TIP.0),
            uCallbackMessage: win32::WM_TRAYICON,
            hIcon: icon,
            ..Default::default()
        };
        copy_tip(&mut data.szTip, "Vibe Aim");

        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
        if !added.as_bool() {
            return Err(win32::last_error("Shell_NotifyIconW(NIM_ADD)"));
        }

        Ok(Self {
            hwnd,
            id: win32::TRAY_ICON_ID,
            added: true,
        })
    }

    /// Removes the icon if it is currently registered.
    pub fn remove(&mut self) {
        if !self.added {
            return;
        }
        let data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: self.id,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
        self.added = false;
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove();
    }
}

/// Shows the context menu at the cursor and returns the chosen action.
///
/// `TrackPopupMenu` pumps messages, so the caller must not hold a mutable
/// borrow of platform state across this call.
pub fn show_menu(hwnd: HWND) -> Option<TrayAction> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;

        let open = win32::wide("Open editor");
        let toggle = win32::wide("Show/Hide overlay");
        let quit = win32::wide("Quit");

        let _ = AppendMenuW(
            menu,
            MF_STRING,
            MENU_OPEN_EDITOR as usize,
            PCWSTR(open.as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            MENU_TOGGLE_OVERLAY as usize,
            PCWSTR(toggle.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT as usize, PCWSTR(quit.as_ptr()));

        let mut cursor = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut cursor).is_err() {
            let _ = DestroyMenu(menu);
            return None;
        }

        // Required so the menu dismisses when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);

        let flags = TRACK_POPUP_MENU_FLAGS(TPM_RIGHTBUTTON.0 | TPM_RETURNCMD.0 | TPM_NONOTIFY.0);
        let selected = TrackPopupMenu(menu, flags, cursor.x, cursor.y, Some(0), hwnd, None);
        let _ = DestroyMenu(menu);
        // Documented workaround: a stray WM_NULL makes the next menu dismiss.
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));

        match selected.0 {
            MENU_OPEN_EDITOR => Some(TrayAction::OpenEditor),
            MENU_TOGGLE_OVERLAY => Some(TrayAction::ToggleOverlay),
            MENU_QUIT => Some(TrayAction::Quit),
            _ => None,
        }
    }
}

fn copy_tip(destination: &mut [u16], text: &str) {
    if destination.is_empty() {
        return;
    }
    let mut written = 0;
    for unit in text.encode_utf16() {
        if written + 1 >= destination.len() {
            break;
        }
        destination[written] = unit;
        written += 1;
    }
    destination[written] = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_tip_terminates_and_fits() {
        let mut buffer = [0xFFFFu16; 16];
        copy_tip(&mut buffer, "Vibe Aim");
        assert_eq!(
            &buffer[..9],
            &[0x56, 0x69, 0x62, 0x65, 0x20, 0x41, 0x69, 0x6D, 0]
        );
        assert_eq!(buffer[9], 0xFFFF);
    }

    #[test]
    fn copy_tip_truncates_to_leave_room_for_nul() {
        let mut buffer = [0xFFFFu16; 4];
        copy_tip(&mut buffer, "abcdef");
        assert_eq!(buffer, [0x61, 0x62, 0x63, 0]);
    }

    #[test]
    fn copy_tip_handles_empty_destination() {
        let mut buffer: [u16; 0] = [];
        copy_tip(&mut buffer, "text");
    }
}
