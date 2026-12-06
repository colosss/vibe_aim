//! Generic open/save dialogs on the platform thread.
//!
//! `GetOpenFileNameW`/`GetSaveFileNameW` are modal and block the platform
//! thread while open; the controller is not blocked because the result is
//! reported later as `PlatformEvent::FilePicked`. The platform only returns a
//! path; validation and import/export belong to `vibe_store`.
//!
//! MANUAL TEST (Windows): confirm dialogs are owned by the hidden top-level
//! window, appear above normal windows, can be cancelled, and do not deadlock
//! the platform thread.

use std::mem::size_of;
use std::path::PathBuf;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST,
    OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    OPEN_FILENAME_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

use vibe_core::error::PlatformError;
use vibe_core::events::FileDialogRequest;

use crate::win32;

const FILE_BUFFER_LEN: usize = 1024;

/// Reports a fatal error when startup may not have created an editor window.
pub fn show_startup_error(message: &str) {
    let title = win32::wide("Vibe Aim");
    let message = win32::wide(message);
    // SAFETY: Both strings are NUL-terminated and live through the modal call.
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(message.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// Shows the dialog for `request` and returns the chosen path, or `None` when
/// the user cancelled.
pub fn pick_file(
    owner: HWND,
    request: FileDialogRequest,
) -> Result<Option<PathBuf>, PlatformError> {
    let (filter, title, default_extension, save) = match request {
        FileDialogRequest::OpenPng(_) => (png_filter(), "Open PNG", "", false),
        FileDialogRequest::OpenBundle => (bundle_filter(), "Open Vibe Aim preset", "", false),
        FileDialogRequest::SaveBundle => (bundle_filter(), "Save Vibe Aim preset", "vaim", true),
    };

    let title = win32::wide(title);
    let extension = if default_extension.is_empty() {
        Vec::new()
    } else {
        win32::wide(default_extension)
    };
    let mut file_buffer = vec![0u16; FILE_BUFFER_LEN];

    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file_buffer.as_mut_ptr()),
        nMaxFile: file_buffer.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        lpstrDefExt: if extension.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR(extension.as_ptr())
        },
        Flags: OPEN_FILENAME_FLAGS(dialog_flags(save)),
        ..Default::default()
    };

    let accepted = unsafe {
        if save {
            GetSaveFileNameW(&mut dialog)
        } else {
            GetOpenFileNameW(&mut dialog)
        }
    };

    if !accepted.as_bool() {
        let error = unsafe { CommDlgExtendedError() };
        let code = error.0;
        if code != 0 {
            return Err(PlatformError {
                code,
                message: format!("file dialog failed (common dialog error {code})"),
            });
        }
        return Ok(None);
    }

    let end = file_buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(file_buffer.len());
    if end == 0 {
        return Ok(None);
    }

    Ok(Some(PathBuf::from(String::from_utf16_lossy(
        &file_buffer[..end],
    ))))
}

fn png_filter() -> Vec<u16> {
    filter_pairs(&[("PNG images", "*.png"), ("All files", "*.*")])
}

fn bundle_filter() -> Vec<u16> {
    filter_pairs(&[("Vibe Aim preset", "*.vaim"), ("All files", "*.*")])
}

/// Common dialog flags. Save must allow a new file name; open must require an
/// existing file.
fn dialog_flags(save: bool) -> u32 {
    let mut flags = OFN_EXPLORER.0 | OFN_PATHMUSTEXIST.0 | OFN_NOCHANGEDIR.0 | OFN_HIDEREADONLY.0;
    if save {
        flags |= OFN_OVERWRITEPROMPT.0;
    } else {
        flags |= OFN_FILEMUSTEXIST.0;
    }
    flags
}

/// Builds the double-NUL-terminated Win32 filter string.
fn filter_pairs(pairs: &[(&str, &str)]) -> Vec<u16> {
    let mut buffer = Vec::new();
    for (label, pattern) in pairs {
        buffer.extend(label.encode_utf16());
        buffer.push(0);
        buffer.extend(pattern.encode_utf16());
        buffer.push(0);
    }
    buffer.push(0);
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_pairs_are_double_nul_terminated() {
        assert_eq!(
            filter_pairs(&[("A", "*.a")]),
            vec![0x41, 0, 0x2A, 0x2E, 0x61, 0, 0]
        );
        assert_eq!(
            filter_pairs(&[("PNG", "*.png"), ("All", "*.*")]),
            vec![
                0x50, 0x4E, 0x47, 0, 0x2A, 0x2E, 0x70, 0x6E, 0x67, 0, 0x41, 0x6C, 0x6C, 0, 0x2A,
                0x2E, 0x2A, 0, 0,
            ]
        );
    }

    #[test]
    fn filters_include_expected_patterns() {
        let png = String::from_utf16_lossy(&png_filter());
        assert!(png.contains("*.png"));
        assert!(png.contains("*.*"));

        let bundle = String::from_utf16_lossy(&bundle_filter());
        assert!(bundle.contains("*.vaim"));
        assert!(bundle.contains("*.*"));
    }

    #[test]
    fn save_flags_do_not_require_an_existing_file() {
        let open = dialog_flags(false);
        let save = dialog_flags(true);

        assert_ne!(open & OFN_FILEMUSTEXIST.0, 0);
        assert_eq!(save & OFN_FILEMUSTEXIST.0, 0);
        assert_ne!(save & OFN_OVERWRITEPROMPT.0, 0);
        assert_eq!(open & OFN_OVERWRITEPROMPT.0, 0);
        assert_ne!(save & OFN_PATHMUSTEXIST.0, 0);
    }
}
