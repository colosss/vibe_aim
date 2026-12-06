//! Single-instance guard and second-instance activation signal.
//!
//! The first instance owns the named mutex and creates the named auto-reset
//! activation event. A later instance fails to own the mutex, signals the event,
//! and exits by returning an error from `Platform::start`.
//!
//! The workspace `windows` features do not include `Win32_Security`, which gates
//! `CreateMutexW`/`CreateEventW`. Rather than change the frozen manifest, those
//! two kernel32 entry points are declared directly; the remaining threading
//! APIs come from the `windows` crate.
//!
//! MANUAL TEST (Windows): launch a second copy while the first runs and confirm
//! the first emits `SecondInstanceLaunched` and the second exits without a
//! leftover process. Verify behaviour across sessions (the `Local\` namespace
//! is per-session).

use std::ffi::c_void;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE,
};
use windows::Win32::System::Threading::{
    OpenEventW, ReleaseMutex, SetEvent, Sleep, EVENT_MODIFY_STATE,
};

use vibe_core::error::PlatformError;

use crate::win32;

/// Named mutex held by the first instance.
pub const MUTEX_NAME: &str = "Local\\VibeAim.SingleInstance";
/// Named event used to wake the first instance.
pub const EVENT_NAME: &str = "Local\\VibeAim.Activate";
/// Application-specific error code returned to the second instance.
pub const SECOND_INSTANCE_CODE: u32 = 0x5641_0002;

#[cfg_attr(
    all(windows, target_arch = "x86"),
    link(
        name = "kernel32.dll",
        kind = "raw-dylib",
        modifiers = "+verbatim",
        import_name_type = "undecorated"
    )
)]
#[cfg_attr(
    all(windows, not(target_arch = "x86")),
    link(name = "kernel32.dll", kind = "raw-dylib", modifiers = "+verbatim")
)]
unsafe extern "system" {
    #[link_name = "CreateMutexW"]
    fn create_mutex_w(
        mutex_attributes: *const c_void,
        initial_owner: i32,
        name: *const u16,
    ) -> *mut c_void;
    #[link_name = "CreateEventW"]
    fn create_event_w(
        event_attributes: *const c_void,
        manual_reset: i32,
        initial_state: i32,
        name: *const u16,
    ) -> *mut c_void;
}

/// Outcome of acquiring the single-instance guard.
pub enum Acquire {
    First(SingleInstance),
    Second,
}

/// Owns the first-instance mutex and activation event handles.
pub struct SingleInstance {
    mutex: HANDLE,
    activate: HANDLE,
}

impl SingleInstance {
    /// Handle the platform message loop waits on for second-instance wakeups.
    pub fn activate_handle(&self) -> HANDLE {
        self.activate
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe {
            if !self.activate.0.is_null() {
                let _ = CloseHandle(self.activate);
            }
            if !self.mutex.0.is_null() {
                let _ = ReleaseMutex(self.mutex);
                let _ = CloseHandle(self.mutex);
            }
        }
    }
}

/// Error returned to the composition root when this process is a second instance.
pub fn second_instance_error() -> PlatformError {
    PlatformError {
        code: SECOND_INSTANCE_CODE,
        message: "another Vibe Aim instance is already running".to_string(),
    }
}

/// Tries to become the first instance; otherwise signals the first instance.
pub fn acquire() -> Result<Acquire, PlatformError> {
    let mutex_name = win32::wide(MUTEX_NAME);

    // Clear any stale last-error before checking ERROR_ALREADY_EXISTS.
    unsafe { SetLastError(ERROR_SUCCESS) };
    let mutex_raw = unsafe { create_mutex_w(std::ptr::null(), 1, mutex_name.as_ptr()) };
    if mutex_raw.is_null() {
        return Err(win32::last_error("CreateMutexW"));
    }
    let mutex = HANDLE(mutex_raw);

    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            let _ = CloseHandle(mutex);
        };
        signal_first_instance();
        return Ok(Acquire::Second);
    }

    let event_name = win32::wide(EVENT_NAME);
    let event_raw = unsafe { create_event_w(std::ptr::null(), 0, 0, event_name.as_ptr()) };
    if event_raw.is_null() {
        unsafe {
            let _ = ReleaseMutex(mutex);
            let _ = CloseHandle(mutex);
        };
        return Err(win32::last_error("CreateEventW"));
    }
    let activate = HANDLE(event_raw);

    Ok(Acquire::First(SingleInstance { mutex, activate }))
}

/// Best-effort activation signal. Retries briefly in case the first instance is
/// still creating its event during a near-simultaneous launch.
fn signal_first_instance() {
    let event_name = win32::wide(EVENT_NAME);
    for _ in 0..20 {
        match unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(event_name.as_ptr())) } {
            Ok(event) => {
                unsafe {
                    let _ = SetEvent(event);
                    let _ = CloseHandle(event);
                }
                return;
            }
            Err(_) => unsafe { Sleep(50) },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_instance_error_uses_documented_code() {
        let error = second_instance_error();
        assert_eq!(error.code, SECOND_INSTANCE_CODE);
        assert_eq!(error.code, 0x5641_0002);
        assert!(!error.message.is_empty());
    }

    #[test]
    fn names_use_session_local_namespace() {
        assert!(MUTEX_NAME.starts_with("Local\\"));
        assert!(EVENT_NAME.starts_with("Local\\"));
        assert_ne!(MUTEX_NAME, EVENT_NAME);
    }
}
