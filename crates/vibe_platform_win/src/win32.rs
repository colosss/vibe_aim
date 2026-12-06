//! Thin, panic-free helpers over the raw `windows` bindings.
//!
//! Everything here is called on the platform thread. User-supplied data never
//! reaches an `unwrap`/`expect`; failures are mapped to [`PlatformError`].

use windows::core::{BOOL, HRESULT};
use windows::Win32::Foundation::{GetLastError, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, GetDpiForMonitor, GetDpiForSystem, GetThreadDpiAwarenessContext,
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

use vibe_core::error::PlatformError;
use vibe_core::monitor::{MonitorId, MonitorInfo};

/// Custom wake message posted to the message-only window (`WM_APP + 1`).
pub const WM_APP_WAKE: u32 = 0x8000 + 1;
/// Tray callback message (`WM_APP + 2`).
pub const WM_TRAYICON: u32 = 0x8000 + 2;
/// Deferred monitor refresh (`WM_APP + 3`), posted from `WM_DPICHANGED` so the
/// refresh never runs synchronously inside an overlay command.
pub const WM_APP_REFRESH: u32 = 0x8000 + 3;

/// Hotkey id for `HotkeySlot::OpenEditor`.
pub const HOTKEY_OPEN_EDITOR: i32 = 1;
/// Hotkey id for `HotkeySlot::ToggleOverlay`.
pub const HOTKEY_TOGGLE_OVERLAY: i32 = 2;

/// Tray icon id (single icon per process).
pub const TRAY_ICON_ID: u32 = 1;

/// Window class shared by the message-only, hidden top-level, and overlay windows.
pub const CLASS_NAME: &str = "VibeAim.Platform";

/// Encodes `text` as a NUL-terminated UTF-16 buffer.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Decodes a NUL-terminated UTF-16 buffer (or the whole buffer if unterminated).
pub fn utf16_to_string(buffer: &[u16]) -> String {
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// Builds a [`PlatformError`] from the thread's last Win32 error.
pub fn last_error(context: &str) -> PlatformError {
    let code = unsafe { GetLastError() };
    let raw = code.0;
    PlatformError {
        code: raw,
        message: format!("{context} failed (Win32 error {raw})"),
    }
}

/// Builds a [`PlatformError`] from a `windows`-crate error.
pub fn from_win_error(context: &str, error: windows::core::Error) -> PlatformError {
    let message = format!("{context}: {error}");
    let hresult = HRESULT::from(error);
    PlatformError {
        code: hresult.0 as u32,
        message,
    }
}

/// Ensures the process is per-monitor DPI aware v2.
///
/// `vibe_app::main` is expected to call `SetProcessDpiAwarenessContext` before
/// any window. The platform re-checks it here (still before creating windows)
/// and refuses to run downgraded; it never lowers the awareness.
///
/// MANUAL TEST (Windows): confirm the process reports per-monitor v2 at
/// 100/125/150/200% scaling and that `MonitorInfo.rect_px` stays in physical
/// pixels.
pub fn ensure_dpi_awareness() -> Result<(), PlatformError> {
    // HRESULT_FROM_WIN32(ERROR_ACCESS_DENIED): awareness was already set.
    const ACCESS_DENIED_HRESULT: i32 = 0x8007_0005u32 as i32;

    unsafe {
        if let Err(error) =
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
        {
            let message = format!("SetProcessDpiAwarenessContext: {error}");
            let hresult = HRESULT::from(error);
            // ERROR_ACCESS_DENIED means awareness was already set (for example
            // by the composition root); that is fine as long as it is v2.
            if hresult.0 != ACCESS_DENIED_HRESULT {
                return Err(PlatformError {
                    code: hresult.0 as u32,
                    message,
                });
            }
        }

        let context = GetThreadDpiAwarenessContext();
        if AreDpiAwarenessContextsEqual(context, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            .as_bool()
        {
            Ok(())
        } else {
            Err(PlatformError {
                code: 0,
                message: "process is not per-monitor DPI aware v2; set it before creating windows"
                    .to_string(),
            })
        }
    }
}

/// Enumerates monitors in physical pixels, sorted deterministically.
///
/// MANUAL TEST (Windows): verify device names, `rect_px`, DPI, and `primary`
/// on a multi-monitor setup, and after resolution/DPI changes.
pub fn enumerate_monitors() -> Result<Vec<MonitorInfo>, PlatformError> {
    let mut monitors: Vec<MonitorInfo> = Vec::new();
    let data = &mut monitors as *mut Vec<MonitorInfo> as isize;

    let enumerated =
        unsafe { EnumDisplayMonitors(None, None, Some(enum_monitor_cb), LPARAM(data)) };
    if !enumerated.as_bool() {
        return Err(last_error("EnumDisplayMonitors"));
    }

    monitors.sort_by(|left, right| {
        left.rect_px
            .0
            .cmp(&right.rect_px.0)
            .then(left.rect_px.1.cmp(&right.rect_px.1))
            .then(left.id.0.cmp(&right.id.0))
    });
    Ok(monitors)
}

unsafe extern "system" fn enum_monitor_cb(
    monitor: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let monitors = unsafe { &mut *(data.0 as *mut Vec<MonitorInfo>) };

    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;

    let got_info = unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo as *mut MONITORINFO) };
    if got_info.as_bool() {
        let device_name = utf16_to_string(&info.szDevice);
        let rect = info.monitorInfo.rcMonitor;

        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let dpi =
            match unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) } {
                Ok(()) if dpi_x != 0 => dpi_x,
                _ => unsafe { GetDpiForSystem() },
            };

        monitors.push(MonitorInfo {
            id: MonitorId(device_name.clone()),
            device_name,
            rect_px: (rect.left, rect.top, rect.right, rect.bottom),
            dpi,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }

    BOOL(1)
}

/// Result of comparing two monitor snapshots.
pub struct MonitorDiff {
    /// True when the set, rectangles, DPI, or primary flag changed.
    pub changed: bool,
    /// Monitors present before but absent now.
    pub lost: Vec<MonitorId>,
}

/// Compares an old and a new monitor snapshot.
pub fn diff_monitors(old: &[MonitorInfo], new: &[MonitorInfo]) -> MonitorDiff {
    let lost = old
        .iter()
        .filter(|previous| !new.iter().any(|current| current.id == previous.id))
        .map(|previous| previous.id.clone())
        .collect();
    MonitorDiff {
        changed: old != new,
        lost,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(id: &str, rect_px: (i32, i32, i32, i32)) -> MonitorInfo {
        MonitorInfo {
            id: MonitorId::new(id),
            device_name: id.to_string(),
            rect_px,
            dpi: 96,
            primary: false,
        }
    }

    #[test]
    fn wide_appends_nul() {
        assert_eq!(wide("ab"), vec![0x61, 0x62, 0]);
        assert_eq!(wide(""), vec![0]);
    }

    #[test]
    fn utf16_decodes_terminated_and_unterminated() {
        assert_eq!(utf16_to_string(&[0x61, 0x62, 0]), "ab");
        assert_eq!(utf16_to_string(&[0x61, 0x62]), "ab");
        assert_eq!(utf16_to_string(&[]), "");
    }

    #[test]
    fn diff_reports_no_change_for_identical_snapshots() {
        let old = vec![monitor("A", (0, 0, 100, 100))];
        let new = old.clone();
        let diff = diff_monitors(&old, &new);
        assert!(!diff.changed);
        assert!(diff.lost.is_empty());
    }

    #[test]
    fn diff_reports_lost_monitor_and_change() {
        let old = vec![
            monitor("A", (0, 0, 100, 100)),
            monitor("B", (100, 0, 200, 100)),
        ];
        let new = vec![monitor("A", (0, 0, 100, 100))];
        let diff = diff_monitors(&old, &new);
        assert!(diff.changed);
        assert_eq!(diff.lost, vec![MonitorId::new("B")]);
    }

    #[test]
    fn diff_reports_geometry_change_without_lost_monitor() {
        let old = vec![monitor("A", (0, 0, 100, 100))];
        let new = vec![monitor("A", (0, 0, 120, 100))];
        let diff = diff_monitors(&old, &new);
        assert!(diff.changed);
        assert!(diff.lost.is_empty());
    }
}
