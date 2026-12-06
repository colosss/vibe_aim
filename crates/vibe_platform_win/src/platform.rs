//! Platform thread: window classes, message loop, wake, tray, hotkeys, dialogs.
//!
//! One thread owns all Win32 state. It blocks in `MsgWaitForMultipleObjects`
//! (waiting on the second-instance event plus the message queue) and only
//! touches the overlay on demand: commands arrive over the `mpsc` channel and a
//! `WM_APP_WAKE` message wakes the loop. There is no repaint timer.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WAIT_FAILED, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, LoadCursorW,
    MsgWaitForMultipleObjects, PeekMessageW, PostMessageW, RegisterClassW, RegisterWindowMessageW,
    TranslateMessage, HTTRANSPARENT, HWND_MESSAGE, IDC_ARROW, MA_NOACTIVATE, MSG, PM_REMOVE,
    QS_ALLINPUT, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_CONTEXTMENU, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_HOTKEY, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_QUIT, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use vibe_core::error::PlatformError;
use vibe_core::events::{AppEvent, PlatformEvent};
use vibe_core::image::AimImage;
use vibe_core::monitor::MonitorInfo;
use vibe_core::settings::HotkeyConfig;

use crate::dialogs;
use crate::hotkeys::HotkeyManager;
use crate::overlay;
use crate::single_instance::{self, Acquire, SingleInstance};
use crate::tray::{self, TrayAction, TrayIcon};
use crate::win32;
use crate::{OverlayCommand, PlatformCommand, PlatformConfig};

thread_local! {
    // Pointer to the runtime owned by the platform thread. All windows are
    // created and dispatched on this thread, so a thread-local is the simplest
    // correct hand-off to `wndproc` (and avoids the x64-only
    // `GetWindowLongPtrW`/`SetWindowLongPtrW` window user-data path).
    static RUNTIME: Cell<*mut PlatformRuntime> = const { Cell::new(std::ptr::null_mut()) };
}

fn current_runtime() -> *mut PlatformRuntime {
    RUNTIME.with(|cell| cell.get())
}

fn set_current_runtime(runtime: *mut PlatformRuntime) {
    RUNTIME.with(|cell| cell.set(runtime));
}

struct PlatformRuntime {
    events: Sender<AppEvent>,
    commands: Receiver<PlatformCommand>,
    hinstance: HINSTANCE,
    wake_hwnd: HWND,
    hidden_hwnd: HWND,
    overlay_hwnd: Option<HWND>,
    overlay_surface: Option<overlay::LayeredSurface>,
    hotkeys: HotkeyManager,
    tray: Option<TrayIcon>,
    taskbar_created: u32,
    single: Option<SingleInstance>,
    monitors: Vec<MonitorInfo>,
}

impl PlatformRuntime {
    fn start(
        config: PlatformConfig,
        events: Sender<AppEvent>,
        commands: Receiver<PlatformCommand>,
    ) -> Result<Box<Self>, PlatformError> {
        // Box first: window callbacks read this thread-local for the whole
        // platform thread, so the allocation must not move afterwards.
        let mut runtime = Box::new(Self::new(events, commands));
        set_current_runtime(&mut *runtime as *mut Self);
        if let Err(error) = runtime.initialize(config) {
            set_current_runtime(std::ptr::null_mut());
            return Err(error);
        }
        Ok(runtime)
    }

    fn new(events: Sender<AppEvent>, commands: Receiver<PlatformCommand>) -> Self {
        Self {
            events,
            commands,
            hinstance: HINSTANCE(std::ptr::null_mut()),
            wake_hwnd: HWND(std::ptr::null_mut()),
            hidden_hwnd: HWND(std::ptr::null_mut()),
            overlay_hwnd: None,
            overlay_surface: None,
            hotkeys: HotkeyManager::new(),
            tray: None,
            taskbar_created: 0,
            single: None,
            monitors: Vec::new(),
        }
    }

    fn initialize(&mut self, config: PlatformConfig) -> Result<(), PlatformError> {
        // DPI awareness must be settled before any window is created.
        win32::ensure_dpi_awareness()?;

        match single_instance::acquire()? {
            Acquire::First(guard) => self.single = Some(guard),
            Acquire::Second => return Err(single_instance::second_instance_error()),
        }

        let instance = module_instance()?;
        self.hinstance = instance;
        self.register_class(instance)?;
        // SAFETY: The message name is a static, NUL-terminated string.
        self.taskbar_created =
            unsafe { RegisterWindowMessageW(windows::core::w!("TaskbarCreated")) };
        self.create_windows(instance)?;

        // The tray is a fallback control surface; report a failure but keep the
        // overlay/hotkeys usable (for example on a session without Explorer).
        if let Err(error) = self.register_tray() {
            self.emit(PlatformEvent::Error(error));
            self.emit(PlatformEvent::TrayOpenEditor);
        }

        // Initial hotkey conflicts are reported but do not abort startup; there
        // is no previous working set to restore on the first application.
        if let Err((slot, error)) = self.hotkeys.apply(self.hidden_hwnd, config.hotkeys) {
            self.emit(PlatformEvent::HotkeyConflict {
                slot,
                reason: error.message,
            });
        }

        // `config.initial_monitor` is a controller-side selection hint; the
        // platform only enumerates and reports monitors.
        Ok(())
    }

    fn register_tray(&mut self) -> Result<(), PlatformError> {
        // Explorer can discard the registration and broadcast TaskbarCreated.
        // Drop the previous registration before adding the icon with the same ID.
        drop(self.tray.take());
        let icon = tray::app_icon(self.hinstance)?;
        self.tray = Some(TrayIcon::add(self.hidden_hwnd, icon)?);
        Ok(())
    }

    fn register_class(&mut self, instance: HINSTANCE) -> Result<(), PlatformError> {
        let class = win32::wide(win32::CLASS_NAME);
        let window_class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hIcon: tray::app_icon(instance)?,
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };

        let atom = unsafe { RegisterClassW(&window_class) };
        if atom == 0 {
            // 1410 = ERROR_CLASS_ALREADY_EXISTS; the class is process-wide and
            // may already be registered if the platform is started again.
            if unsafe { GetLastError() }.0 == 1410 {
                return Ok(());
            }
            return Err(win32::last_error("RegisterClassW"));
        }
        Ok(())
    }

    fn create_windows(&mut self, instance: HINSTANCE) -> Result<(), PlatformError> {
        let class = win32::wide(win32::CLASS_NAME);
        let class_name = PCWSTR(class.as_ptr());

        let wake = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )
            .map_err(|error| win32::from_win_error("CreateWindowExW(wake)", error))?
        };
        self.wake_hwnd = wake;

        // Hidden top-level window: receives broadcast display changes and owns
        // modal file dialogs. It is never shown.
        let hidden = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )
            .map_err(|error| win32::from_win_error("CreateWindowExW(hidden)", error))?
        };
        self.hidden_hwnd = hidden;

        Ok(())
    }

    fn emit(&self, event: PlatformEvent) {
        let _ = self.events.send(AppEvent::Platform(event));
    }

    fn publish_initial_monitors(&mut self) {
        match win32::enumerate_monitors() {
            Ok(monitors) => {
                self.monitors = monitors.clone();
                self.emit(PlatformEvent::DisplaysChanged(monitors));
            }
            Err(error) => self.emit(PlatformEvent::Error(error)),
        }
    }

    fn refresh_monitors(&mut self) {
        match win32::enumerate_monitors() {
            Ok(monitors) => {
                let diff = win32::diff_monitors(&self.monitors, &monitors);
                if diff.changed {
                    for id in diff.lost {
                        self.emit(PlatformEvent::MonitorLost(id));
                    }
                    self.monitors = monitors.clone();
                    self.emit(PlatformEvent::DisplaysChanged(monitors));
                }
            }
            Err(error) => self.emit(PlatformEvent::Error(error)),
        }
    }

    fn apply_hotkeys(&mut self, config: HotkeyConfig) {
        if let Err((slot, error)) = self.hotkeys.apply(self.hidden_hwnd, config) {
            self.emit(PlatformEvent::HotkeyConflict {
                slot,
                reason: error.message,
            });
        }
    }

    fn emit_file_picked(
        &mut self,
        request: vibe_core::events::FileDialogRequest,
        result: Result<Option<PathBuf>, PlatformError>,
    ) {
        match result {
            Ok(path) => self.emit(PlatformEvent::FilePicked { path, request }),
            Err(error) => {
                self.emit(PlatformEvent::Error(error));
                self.emit(PlatformEvent::FilePicked {
                    path: None,
                    request,
                });
            }
        }
    }

    fn handle_overlay(&mut self, command: OverlayCommand) {
        match command {
            OverlayCommand::Show { image, top_left_px }
            | OverlayCommand::Update { image, top_left_px } => {
                if let Err(error) = self.show_overlay(&image, top_left_px) {
                    self.emit(PlatformEvent::Error(error));
                }
            }
            OverlayCommand::Hide => self.hide_overlay(),
        }
    }

    fn show_overlay(
        &mut self,
        image: &AimImage,
        top_left_px: (i32, i32),
    ) -> Result<(), PlatformError> {
        let (width, height) = overlay::validate_image(image)?;

        if self.overlay_hwnd.is_none() {
            let hwnd = self.create_overlay_window(width, height, top_left_px)?;
            self.overlay_hwnd = Some(hwnd);
        }

        let needs_surface = match &self.overlay_surface {
            Some(surface) => surface.size() != (image.width, image.height),
            None => true,
        };
        if needs_surface {
            self.overlay_surface = Some(overlay::LayeredSurface::new(image.width, image.height)?);
        }

        let surface = self.overlay_surface.as_mut().ok_or_else(|| PlatformError {
            code: 0,
            message: "overlay surface was not created".to_string(),
        })?;
        surface.write_rgba(image)?;

        let hwnd = self.overlay_hwnd.ok_or_else(|| PlatformError {
            code: 0,
            message: "overlay window was not created".to_string(),
        })?;
        overlay::update_layered(hwnd, surface, width, height, top_left_px)?;
        overlay::show(hwnd);
        Ok(())
    }

    fn create_overlay_window(
        &mut self,
        width: i32,
        height: i32,
        top_left_px: (i32, i32),
    ) -> Result<HWND, PlatformError> {
        let class = win32::wide(win32::CLASS_NAME);
        let ex_style = WINDOW_EX_STYLE(
            WS_EX_LAYERED.0
                | WS_EX_TRANSPARENT.0
                | WS_EX_NOACTIVATE.0
                | WS_EX_TOOLWINDOW.0
                | WS_EX_TOPMOST.0,
        );

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                PCWSTR(class.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                top_left_px.0,
                top_left_px.1,
                width,
                height,
                None,
                None,
                Some(self.hinstance),
                None,
            )
            .map_err(|error| win32::from_win_error("CreateWindowExW(overlay)", error))?
        };
        Ok(hwnd)
    }

    fn hide_overlay(&mut self) {
        if let Some(hwnd) = self.overlay_hwnd.take() {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
        self.overlay_surface = None;
    }

    fn activate_handle(&self) -> Option<HANDLE> {
        self.single.as_ref().map(|guard| guard.activate_handle())
    }

    /// Releases every Win32 resource. Idempotent; also used from `Drop` so a
    /// failed or panicking startup does not leak windows, tray, or mutexes.
    fn shutdown(&mut self) {
        if let Some(mut tray) = self.tray.take() {
            tray.remove();
        }
        if !self.hidden_hwnd.0.is_null() {
            self.hotkeys.clear(self.hidden_hwnd);
        }
        self.hide_overlay();
        if !self.hidden_hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hidden_hwnd);
            }
            self.hidden_hwnd = HWND(std::ptr::null_mut());
        }
        if !self.wake_hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.wake_hwnd);
            }
            self.wake_hwnd = HWND(std::ptr::null_mut());
        }
        self.single = None;
    }
}

impl Drop for PlatformRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn module_instance() -> Result<HINSTANCE, PlatformError> {
    unsafe {
        GetModuleHandleW(PCWSTR::null())
            .map(|module| HINSTANCE(module.0))
            .map_err(|error| win32::from_win_error("GetModuleHandleW", error))
    }
}

/// Runs the platform thread body: initialise, report readiness, then loop.
pub fn run(
    config: PlatformConfig,
    events: Sender<AppEvent>,
    commands: Receiver<PlatformCommand>,
    ready: Sender<Result<isize, PlatformError>>,
) {
    match PlatformRuntime::start(config, events, commands) {
        Ok(mut runtime) => {
            let wake_raw = runtime.wake_hwnd.0 as isize;
            if ready.send(Ok(wake_raw)).is_err() {
                runtime.shutdown();
                set_current_runtime(std::ptr::null_mut());
                return;
            }

            runtime.publish_initial_monitors();

            // Pass a raw pointer so no `&mut` is held across message dispatch;
            // `wndproc` re-enters through the thread-local on this thread only.
            let runtime_ptr: *mut PlatformRuntime = &mut *runtime;
            unsafe {
                message_loop(runtime_ptr);
            }
            runtime.shutdown();
            set_current_runtime(std::ptr::null_mut());
        }
        Err(error) => {
            let _ = ready.send(Err(error));
        }
    }
}

unsafe fn message_loop(runtime: *mut PlatformRuntime) {
    loop {
        let wait = match unsafe { (*runtime).activate_handle() } {
            Some(handle) => unsafe {
                MsgWaitForMultipleObjects(Some(&[handle]), false, u32::MAX, QS_ALLINPUT)
            },
            None => unsafe { MsgWaitForMultipleObjects(None, false, u32::MAX, QS_ALLINPUT) },
        };

        if wait == WAIT_OBJECT_0 {
            unsafe { (*runtime).emit(PlatformEvent::SecondInstanceLaunched) };
            continue;
        }

        // WAIT_OBJECT_0 + nHandles (one handle) means queued input is available.
        if wait.0 == WAIT_OBJECT_0.0 + 1 {
            let mut quit = false;
            loop {
                let mut message = MSG::default();
                let has_message = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) };
                if !has_message.as_bool() {
                    break;
                }
                if message.message == WM_QUIT {
                    quit = true;
                    break;
                }
                unsafe {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }

            if quit {
                break;
            }
            if unsafe { drain_commands(runtime) } {
                break;
            }
            continue;
        }

        if wait == WAIT_FAILED {
            unsafe {
                (*runtime).emit(PlatformEvent::Error(PlatformError {
                    code: 0,
                    message: "MsgWaitForMultipleObjects failed".to_string(),
                }));
            }
            break;
        }
        // A timeout is impossible with an infinite wait; loop defensively.
    }
}

/// Drains queued commands. Returns `true` when the loop should stop.
///
/// File dialogs pump messages internally, so the runtime borrow is released
/// around `dialogs::pick_file` to avoid aliasing the `wndproc` re-entry.
unsafe fn drain_commands(runtime: *mut PlatformRuntime) -> bool {
    loop {
        let command = match unsafe { (*runtime).commands.try_recv() } {
            Ok(command) => command,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => return true,
        };

        match command {
            PlatformCommand::Overlay(command) => unsafe { (*runtime).handle_overlay(command) },
            PlatformCommand::SetHotkeys(config) => unsafe { (*runtime).apply_hotkeys(config) },
            PlatformCommand::PickFile { request } => {
                let owner = unsafe { (*runtime).hidden_hwnd };
                let result = dialogs::pick_file(owner, request);
                unsafe { (*runtime).emit_file_picked(request, result) };
            }
            PlatformCommand::Shutdown => return true,
        }
    }
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Wake is handled before touching state: the message-only window may fire
    // while the runtime pointer is not needed.
    if message == win32::WM_APP_WAKE {
        return LRESULT(0);
    }

    let runtime = current_runtime();
    if runtime.is_null() {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }

    // SAFETY: The runtime belongs to this window thread and is live until
    // callbacks are detached. Only the hidden top-level window owns the tray.
    let restore_tray = unsafe {
        (*runtime).taskbar_created != 0
            && message == (*runtime).taskbar_created
            && hwnd == (*runtime).hidden_hwnd
    };
    if restore_tray {
        // SAFETY: As above. No runtime borrow is retained after registration.
        unsafe {
            if let Err(error) = (*runtime).register_tray() {
                (*runtime).emit(PlatformEvent::Error(error));
            }
        }
        return LRESULT(0);
    }

    match message {
        WM_NCHITTEST => {
            if unsafe { (*runtime).overlay_hwnd } == Some(hwnd) {
                return LRESULT(HTTRANSPARENT as isize);
            }
        }
        WM_MOUSEACTIVATE => {
            if unsafe { (*runtime).overlay_hwnd } == Some(hwnd) {
                return LRESULT(MA_NOACTIVATE as isize);
            }
        }
        WM_HOTKEY => {
            let event = match wparam.0 as i32 {
                win32::HOTKEY_OPEN_EDITOR => Some(PlatformEvent::HotkeyOpenEditor),
                win32::HOTKEY_TOGGLE_OVERLAY => Some(PlatformEvent::HotkeyToggleOverlay),
                _ => None,
            };
            if let Some(event) = event {
                unsafe { (*runtime).emit(event) };
            }
            return LRESULT(0);
        }
        win32::WM_TRAYICON => {
            // Only react to a right click / context request; the callback fires
            // for every mouse event otherwise.
            let code = lparam.0 as u32;
            if code == WM_RBUTTONUP || code == WM_CONTEXTMENU {
                // `TrackPopupMenu` pumps messages; do not hold a runtime borrow.
                let hidden = unsafe { (*runtime).hidden_hwnd };
                if let Some(action) = tray::show_menu(hidden) {
                    let event = match action {
                        TrayAction::OpenEditor => PlatformEvent::TrayOpenEditor,
                        TrayAction::ToggleOverlay => PlatformEvent::TrayToggleOverlay,
                        TrayAction::Quit => PlatformEvent::TrayQuit,
                    };
                    unsafe { (*runtime).emit(event) };
                }
            }
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            unsafe { (*runtime).refresh_monitors() };
        }
        WM_DPICHANGED => {
            // WM_DPICHANGED can be sent synchronously while an overlay command
            // still holds the runtime borrow; defer the refresh to the pump.
            unsafe {
                let _ = PostMessageW(Some(hwnd), win32::WM_APP_REFRESH, WPARAM(0), LPARAM(0));
            }
            return LRESULT(0);
        }
        win32::WM_APP_REFRESH => {
            unsafe { (*runtime).refresh_monitors() };
            return LRESULT(0);
        }
        WM_CLOSE => {
            // Closing the hidden/overlay windows is never a quit request; the
            // controller drives shutdown through `PlatformCommand::Shutdown`.
            return LRESULT(0);
        }
        _ => {}
    }

    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}
