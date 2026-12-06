//! Win32 platform contract for Vibe Aim.
//!
//! The platform knows nothing about the model, renderer, editor, or store; it
//! receives a ready [`AimImage`] and placement, and emits plain-data events on
//! the single `AppEvent` channel. See `ARCHITECTURE.md` §5.6/§5.8.
//!
//! The real Win32 implementation lives in the sibling modules:
//! - `platform` owns the platform thread, message loop, and window classes.
//! - `overlay` performs the layered-surface blit.
//! - `hotkeys`, `tray`, `dialogs`, `single_instance` cover the per-feature
//!   Win32 work.
//! - `win32` holds panic-free FFI helpers and monitor enumeration.
//!
//! Behaviour marked `MANUAL TEST (Windows)` can only be confirmed on a real
//! desktop; those items remain Windows spikes per `ARCHITECTURE.md` §11.

#![deny(unsafe_op_in_unsafe_fn)]

mod dialogs;
mod hotkeys;
mod overlay;
mod platform;
mod single_instance;
mod tray;
mod win32;

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use vibe_core::error::PlatformError;
use vibe_core::events::AppEvent;
use vibe_core::image::AimImage;
use vibe_core::monitor::MonitorId;
use vibe_core::settings::HotkeyConfig;

pub use vibe_core::events::{FileDialogRequest, HotkeySlot, PlatformEvent, PngIntent};

pub use dialogs::show_startup_error;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformConfig {
    pub hotkeys: HotkeyConfig,
    pub initial_monitor: Option<MonitorId>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OverlayCommand {
    Show {
        image: AimImage,
        top_left_px: (i32, i32),
    },
    Update {
        image: AimImage,
        top_left_px: (i32, i32),
    },
    Hide,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlatformCommand {
    Overlay(OverlayCommand),
    SetHotkeys(HotkeyConfig),
    PickFile { request: FileDialogRequest },
    Shutdown,
}

pub trait Platform {
    /// Starts the platform thread. The platform sends `AppEvent::Platform(..)`
    /// into the shared channel; it does not return a second receiver.
    ///
    /// This is the only place that creates a [`PlatformHandle`]. The thread
    /// holds the completion guard for its whole lifetime so that
    /// [`PlatformHandle::join`] observes normal exit and panics.
    ///
    /// If another instance already owns the single-instance mutex, this returns
    /// a [`PlatformError`] with code `0x5641_0002`; the composition root should
    /// exit quietly in that case.
    fn start(
        cfg: PlatformConfig,
        events: Sender<AppEvent>,
    ) -> Result<PlatformHandle, PlatformError>;
}

/// Concrete Win32 entry point used by the composition root.
pub struct Win32Platform;

impl Platform for Win32Platform {
    fn start(
        cfg: PlatformConfig,
        events: Sender<AppEvent>,
    ) -> Result<PlatformHandle, PlatformError> {
        let (command_tx, command_rx) = mpsc::channel::<PlatformCommand>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<isize, PlatformError>>();
        let (completion, done) = completion_channel();

        let thread = std::thread::Builder::new()
            .name("vibe-platform".to_string())
            .spawn(move || {
                // Declared before the loop body so it drops last: completion is
                // signalled only after runtime cleanup, including on unwind.
                let _completion = completion;
                platform::run(cfg, events, command_rx, ready_tx);
            })
            .map_err(|error| PlatformError {
                code: 0,
                message: format!("failed to spawn platform thread: {error}"),
            })?;

        match ready_rx.recv() {
            Ok(Ok(wake_raw)) => Ok(PlatformHandle::new(
                command_tx,
                WakeHandle::from_raw(wake_raw),
                thread,
                done,
            )),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err(PlatformError {
                    code: 0,
                    message: "platform thread exited before reporting readiness".to_string(),
                })
            }
        }
    }
}

/// Owns the platform thread and its shutdown/join lifecycle; see
/// `ARCHITECTURE.md` §5.6/§5.8.
pub struct PlatformHandle {
    pub commands: Sender<PlatformCommand>,
    pub wake: WakeHandle,
    shutdown: ShutdownHandle,
}

struct ShutdownHandle {
    thread: Option<JoinHandle<()>>,
    done: Receiver<()>,
    requested: AtomicBool,
}

/// Completion signal for the platform thread, sent when the guard is dropped.
///
/// `Platform::start` moves this guard into the platform thread and keeps it
/// alive for the whole message loop, declaring it before other thread-local
/// state so it drops last. Dropping it therefore signals completion only after
/// the loop body and its locals have finished, including while unwinding from a
/// panic.
pub(crate) struct CompletionGuard(Sender<()>);

impl Drop for CompletionGuard {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

/// Creates the completion pair consumed by [`PlatformHandle::new`].
pub(crate) fn completion_channel() -> (CompletionGuard, Receiver<()>) {
    let (done, wait) = mpsc::channel();
    (CompletionGuard(done), wait)
}

impl PlatformHandle {
    /// Builds a handle around an already-spawned platform thread.
    ///
    /// The thread must own the matching [`CompletionGuard`] from
    /// [`completion_channel`] until it is ready to exit. This is an
    /// implementation helper for [`Platform::start`]; other callers use the
    /// handle returned by `Platform::start`.
    pub(crate) fn new(
        commands: Sender<PlatformCommand>,
        wake: WakeHandle,
        thread: JoinHandle<()>,
        done: Receiver<()>,
    ) -> Self {
        Self {
            commands,
            wake,
            shutdown: ShutdownHandle {
                thread: Some(thread),
                done,
                requested: AtomicBool::new(false),
            },
        }
    }

    /// Enqueues [`PlatformCommand::Shutdown`] and wakes the message loop.
    ///
    /// Idempotent: repeated calls are no-ops. A send error means the platform
    /// thread has already exited; that outcome is observed by [`Self::join`]
    /// rather than reported here. `wake` is called only when the command was
    /// actually enqueued.
    pub fn request_shutdown(&self) {
        if self.shutdown.requested.swap(true, Ordering::SeqCst) {
            return;
        }
        if self.commands.send(PlatformCommand::Shutdown).is_ok() {
            self.wake.wake();
        }
    }

    /// Non-blocking polling predicate: `true` once the platform thread has
    /// finished. Does not consume the completion signal, so a subsequent
    /// [`Self::join`] still returns promptly.
    pub fn is_finished(&self) -> bool {
        self.shutdown
            .thread
            .as_ref()
            .is_none_or(|thread| thread.is_finished())
    }

    /// Consumes the handle and waits up to `timeout` for the platform thread to
    /// signal completion. Call [`Self::request_shutdown`] first; `join` itself
    /// does not stop the thread.
    ///
    /// The timeout bounds the completion signal, not
    /// `std::thread::JoinHandle::join` directly. Completion is signaled only
    /// after the platform loop and its locals have finished, so the final
    /// `JoinHandle::join` is expected to return promptly. On
    /// [`PlatformJoinError::Timeout`] the handle is consumed and the thread is
    /// detached; the caller must apply the §5.8 fallback (cleanup, then
    /// `std::process::exit(0)`) and cannot join this thread again. A panic in
    /// the platform thread is reported as [`PlatformJoinError::Poisoned`].
    pub fn join(mut self, timeout: Duration) -> Result<(), PlatformJoinError> {
        match self.shutdown.done.recv_timeout(timeout) {
            Ok(()) => {}
            Err(RecvTimeoutError::Timeout) => return Err(PlatformJoinError::Timeout),
            Err(RecvTimeoutError::Disconnected) => return Err(PlatformJoinError::Poisoned),
        }

        match self.shutdown.thread.take() {
            Some(thread) => thread.join().map_err(|_| PlatformJoinError::Poisoned),
            None => Err(PlatformJoinError::Poisoned),
        }
    }
}

/// Failure modes of [`PlatformHandle::join`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformJoinError {
    /// The platform thread did not signal completion within the timeout.
    ///
    /// The handle has been consumed and the thread detached. The caller must
    /// apply the §5.8 fallback (remove tray/overlay, then
    /// `std::process::exit(0)`).
    Timeout,
    /// The platform thread exited without a normal completion signal (for
    /// example, it panicked).
    Poisoned,
}

impl std::fmt::Display for PlatformJoinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout => f.write_str("platform thread did not stop within the timeout"),
            Self::Poisoned => f.write_str("platform thread panicked"),
        }
    }
}

impl std::error::Error for PlatformJoinError {}

/// Wakes the Win32 message loop after a command is sent. Cheap to clone so
/// controllers can keep a wake handle next to a cloned `commands` sender.
#[derive(Clone)]
pub struct WakeHandle {
    /// Raw `HWND` of the message-only wake window, stored as `isize` so the
    /// handle is `Send + Sync` and can live next to the controller.
    raw: isize,
}

impl WakeHandle {
    pub(crate) fn from_raw(raw: isize) -> Self {
        Self { raw }
    }

    /// Posts `WM_APP_WAKE` to the message-only window. Errors are ignored: the
    /// thread may already be shutting down.
    pub fn wake(&self) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.raw as *mut c_void)),
                win32::WM_APP_WAKE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}
