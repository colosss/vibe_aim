//! Startup wiring: DPI, store, platform, controller, and the hidden editor.
//!
//! The actual order is:
//! 1. per-monitor DPI awareness v2 (before any window),
//! 2. non-destructive store open and settings restore,
//! 3. platform start (single-instance check, tray/hotkeys/overlay thread),
//! 4. destructive store maintenance (`Store::cleanup_after_startup`) once this
//!    process is confirmed as the single instance,
//! 5. controller thread with the single `AppEvent` receiver,
//! 6. hidden eframe editor on the main thread with the bridge handoff.
//!
//! This deliberately differs from the `ARCHITECTURE.md` §5.8 (B6) ordering,
//! which lists eframe before the platform and controller. The platform is
//! started before any editor window so the single-instance result is known
//! first, and its own DPI check runs before the editor. Destructive store
//! maintenance runs only after that single-instance success: `Store::open` is
//! non-destructive, so a second instance that merely opens the store cannot
//! delete this instance's in-flight files. The controller thread also starts
//! before eframe, but it does not publish any editor state until it receives the
//! one-shot bridge handoff, preserving the intent of B6.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use vibe_core::error::PlatformError;
use vibe_core::events::AppEvent;
use vibe_core::settings::AppSettings;
use vibe_editor::EditorBridge;
use vibe_platform_win::{Platform, PlatformCommand, PlatformConfig, Win32Platform};
use vibe_store::Store;

use crate::controller::{self, ControllerConfig};
use crate::paths;

const APP_NAME: &str = "Vibe Aim";

/// Mirrors `vibe_platform_win::single_instance::SECOND_INSTANCE_CODE`, which is
/// not re-exported by the platform crate. A second instance exits quietly.
const SECOND_INSTANCE_CODE: u32 = 0x5641_0002;

/// Grace period before the watchdog terminates a process whose controller has
/// finished but whose eframe loop did not close.
const WATCHDOG_GRACE: Duration = Duration::from_secs(6);

/// Upper bound on the orderly platform-thread join during a startup failure.
const STARTUP_JOIN_TIMEOUT: Duration = Duration::from_secs(3);

/// Startup failures that should be reported by the binary.
#[derive(Debug)]
pub enum AppError {
    Path(paths::PathError),
    Store(vibe_store::StoreError),
    Cleanup(vibe_store::StoreError),
    Platform(PlatformError),
    Thread(std::io::Error),
    Eframe(String),
    ControllerPanic,
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Path(err) => {
                write!(f, "could not resolve the application data directory: {err}")
            }
            Self::Store(err) => write!(f, "could not open the preset store: {err}"),
            Self::Cleanup(err) => {
                write!(f, "could not finish startup store maintenance: {err}")
            }
            Self::Platform(err) => write!(f, "could not start the platform: {err}"),
            Self::Thread(err) => write!(f, "could not start a worker thread: {err}"),
            Self::Eframe(err) => write!(f, "the editor window failed: {err}"),
            Self::ControllerPanic => f.write_str("the controller thread stopped unexpectedly"),
        }
    }
}

impl std::error::Error for AppError {}

/// Runs the application on the calling (main) thread.
///
/// Returns `Ok(())` for a normal quit and for a detected second instance. A
/// second instance has already signalled the first one and must exit quietly.
pub fn run() -> Result<(), AppError> {
    dpi::ensure_per_monitor_v2();

    let root = paths::appdata_root().map_err(AppError::Path)?;
    let store = Store::open(root).map_err(AppError::Store)?;

    let (settings, settings_error) = match store.load_settings() {
        Ok(settings) => (settings, None),
        Err(err) => (
            AppSettings::default(),
            Some(format!("Failed to load settings: {err}. Using defaults.")),
        ),
    };

    let (tx, rx) = mpsc::channel::<AppEvent>();
    let platform_config = PlatformConfig {
        hotkeys: settings.hotkeys,
        initial_monitor: settings.selected_monitor.clone(),
    };

    let platform = match Win32Platform::start(platform_config, tx.clone()) {
        Ok(platform) => platform,
        Err(err) if err.code == SECOND_INSTANCE_CODE => return Ok(()),
        Err(err) => return Err(AppError::Platform(err)),
    };

    // Destructive store maintenance is deferred until single-instance ownership
    // is confirmed. `Store::open` above is non-destructive, so a second instance
    // that merely opened the store cannot delete this instance's in-flight files
    // and exits at the platform start above without reaching this cleanup.
    // Settings were read before the platform because it needs the saved hotkeys;
    // that read is safe, and the controller loads presets only after cleanup.
    if let Err(err) = store.cleanup_after_startup() {
        platform.request_shutdown();
        let _ = platform.join(STARTUP_JOIN_TIMEOUT);
        return Err(AppError::Cleanup(err));
    }

    // Keep a fallback path in case the controller thread cannot be spawned.
    let fallback_commands = platform.commands.clone();
    let fallback_wake = platform.wake.clone();

    let (bridge_tx, bridge_rx) = mpsc::channel::<EditorBridge>();
    let (done_tx, done_rx) = mpsc::channel::<bool>();
    let quit_flag = Arc::new(AtomicBool::new(false));

    let controller_config = ControllerConfig {
        store,
        settings,
        settings_error,
        platform,
        events: tx.clone(),
        rx,
        bridge_rx,
        quit_flag: quit_flag.clone(),
    };

    let controller_thread = match std::thread::Builder::new()
        .name("vibe-controller".to_string())
        .spawn(move || {
            let _done = ControllerDoneGuard(done_tx);
            controller::run(controller_config);
        }) {
        Ok(thread) => thread,
        Err(err) => {
            let _ = fallback_commands.send(PlatformCommand::Shutdown);
            fallback_wake.wake();
            return Err(AppError::Thread(err));
        }
    };

    // The fallback command sender is only needed for the spawn-failure path.
    // Dropping it now means a controller panic also disconnects the command
    // channel, letting the platform thread exit on its own. `fallback_wake` is
    // a plain wake capability, not an owned RAII resource, so it can stay alive
    // until `run` returns; it is only used to wake the platform on spawn failure.
    drop(fallback_commands);

    // The watchdog only starts once the controller exits. On a normal quit the
    // main thread returns before the grace period; if eframe fails to close, the
    // process still terminates instead of leaving a hidden window behind.
    let _ = std::thread::Builder::new()
        .name("vibe-watchdog".to_string())
        .spawn(move || {
            let panicked = done_rx.recv().unwrap_or(true);
            std::thread::sleep(WATCHDOG_GRACE);
            std::process::exit(if panicked { 1 } else { 0 });
        });

    // A tray quit can arrive before eframe starts. Do not launch a hidden
    // window that nobody can close.
    if quit_flag.load(Ordering::SeqCst) {
        drop(bridge_tx);
        let _ = tx.send(AppEvent::QuitRequested);
        let _ = controller_thread.join();
        return Ok(());
    }

    let editor_quit_flag = quit_flag.clone();
    let run_result = vibe_editor::app::run_hidden(APP_NAME, move |bridge| {
        let sent = bridge_tx.send(bridge.clone()).is_ok();
        // Close the freshly created window if the controller has already begun
        // shutdown or its receiver is gone (for example, after a panic).
        if !sent || editor_quit_flag.load(Ordering::SeqCst) {
            bridge.request_quit();
        }
    });

    // Read the flag before sending our own cleanup request: the controller sets
    // it for any `QuitRequested`, including the one below.
    let quit_requested = quit_flag.load(Ordering::SeqCst);

    // Ensure the controller stops even if eframe returned on its own.
    let _ = tx.send(AppEvent::QuitRequested);
    let controller_join = controller_thread.join();

    match run_result {
        Ok(()) => {}
        Err(err) => {
            if !quit_requested {
                return Err(AppError::Eframe(err.to_string()));
            }
        }
    }

    if controller_join.is_err() {
        return Err(AppError::ControllerPanic);
    }
    Ok(())
}

/// Signals controller completion to the watchdog. `std::thread::panicking()`
/// distinguishes a normal return from an unwind.
struct ControllerDoneGuard(mpsc::Sender<bool>);

impl Drop for ControllerDoneGuard {
    fn drop(&mut self) {
        let _ = self.0.send(std::thread::panicking());
    }
}

#[cfg(windows)]
mod dpi {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetProcessDpiAwarenessContext(value: isize) -> i32;
    }

    /// Sets per-monitor DPI awareness v2 on the main thread before any window.
    ///
    /// The platform thread re-checks the process awareness and refuses to run
    /// downgraded; this call is the composition-root side of that contract
    /// (`ARCHITECTURE.md` §5.6/§5.8). A failure is left for the platform to
    /// report, because an already-set awareness also returns an error.
    pub fn ensure_per_monitor_v2() {
        const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
    }
}

#[cfg(not(windows))]
mod dpi {
    pub fn ensure_per_monitor_v2() {}
}
