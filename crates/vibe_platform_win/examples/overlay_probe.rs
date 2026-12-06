//! Early Win32 overlay probe (T1).
//!
//! Starts the real platform thread, waits for the initial monitor list, and
//! shows a test crosshair centred on the primary monitor. Use the tray menu or
//! the default hotkeys (Ctrl+Alt+H toggles, Ctrl+Alt+E reports "open editor")
//! to drive it.
//!
//! Run manually on Windows 10/11:
//! `cargo run -p vibe_platform_win --example overlay_probe -- --seconds 20`
//!
//! MANUAL TEST (Windows): verify the crosshair is pixel-transparent, clicks
//! pass through to the window underneath, focus is never taken, and the tray
//! icon + hotkeys work. Exclusive fullscreen visibility is not guaranteed
//! (`ARCHITECTURE.md` §11).
//!
//! Per-monitor DPI awareness is applied by the platform thread before it
//! creates any window, matching the `vibe_app::main` ordering contract.

use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use vibe_core::events::PlatformEvent;
use vibe_core::{AimImage, AlphaMode, AppEvent, HotkeyConfig};
use vibe_platform_win::{
    OverlayCommand, Platform, PlatformCommand, PlatformConfig, PlatformHandle, Win32Platform,
};

fn main() {
    let auto_exit = parse_seconds();

    let (events_tx, events_rx) = std::sync::mpsc::channel::<AppEvent>();
    let config = PlatformConfig {
        hotkeys: HotkeyConfig::default(),
        initial_monitor: None,
    };

    let handle = match Win32Platform::start(config, events_tx) {
        Ok(handle) => handle,
        Err(error) if error.code == 0x5641_0002 => {
            println!("another Vibe Aim instance is already running; signalled it and exiting");
            std::process::exit(0);
        }
        Err(error) => {
            eprintln!("platform start failed: {error}");
            std::process::exit(1);
        }
    };

    println!("overlay probe running: Ctrl+Alt+H toggles, Ctrl+Alt+E opens editor, tray Quit exits");

    let image = crosshair(192);
    let mut placement: Option<(i32, i32)> = None;
    let mut visible = false;
    let deadline = auto_exit.map(|seconds| Instant::now() + Duration::from_secs(seconds));

    loop {
        match events_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(AppEvent::Platform(event)) => match event {
                PlatformEvent::DisplaysChanged(monitors) => {
                    let chosen = monitors
                        .iter()
                        .find(|monitor| monitor.primary)
                        .or_else(|| monitors.first());
                    if let Some(monitor) = chosen {
                        let width = monitor.rect_px.2 - monitor.rect_px.0;
                        let height = monitor.rect_px.3 - monitor.rect_px.1;
                        let top_left = (
                            monitor.rect_px.0 + (width - image.width as i32) / 2,
                            monitor.rect_px.1 + (height - image.height as i32) / 2,
                        );
                        let first_placement = placement.is_none();
                        placement = Some(top_left);
                        // Show on the first placement; reposition if already visible.
                        if visible || first_placement {
                            send_show(&handle, &image, top_left);
                            visible = true;
                        }
                    }
                }
                PlatformEvent::HotkeyToggleOverlay | PlatformEvent::TrayToggleOverlay => {
                    visible = !visible;
                    if visible {
                        if let Some(top_left) = placement {
                            send_show(&handle, &image, top_left);
                        }
                    } else {
                        send_hide(&handle);
                    }
                }
                PlatformEvent::HotkeyOpenEditor | PlatformEvent::TrayOpenEditor => {
                    println!("open editor requested");
                }
                PlatformEvent::TrayQuit => {
                    println!("tray quit requested");
                    break;
                }
                PlatformEvent::SecondInstanceLaunched => {
                    println!("second instance launched");
                }
                PlatformEvent::HotkeyConflict { slot, reason } => {
                    eprintln!("hotkey conflict {slot:?}: {reason}");
                }
                PlatformEvent::MonitorLost(id) => {
                    let name = id.0;
                    println!("monitor lost: {name}");
                }
                PlatformEvent::FilePicked { path, request } => {
                    println!("file picked for {request:?}: {path:?}");
                }
                PlatformEvent::Error(error) => eprintln!("platform error: {error}"),
            },
            Ok(AppEvent::Editor(_)) => {}
            Ok(AppEvent::QuitRequested) => break,
            Err(RecvTimeoutError::Timeout) => {
                if let Some(deadline) = deadline {
                    if Instant::now() >= deadline {
                        println!("auto-exit elapsed");
                        break;
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    handle.request_shutdown();
    match handle.join(Duration::from_secs(5)) {
        Ok(()) => println!("platform stopped cleanly"),
        Err(error) => eprintln!("platform join failed: {error}"),
    }
}

fn send_show(handle: &PlatformHandle, image: &AimImage, top_left: (i32, i32)) {
    let command = PlatformCommand::Overlay(OverlayCommand::Show {
        image: image.clone(),
        top_left_px: top_left,
    });
    let _ = handle.commands.send(command);
    handle.wake.wake();
}

fn send_hide(handle: &PlatformHandle) {
    let _ = handle
        .commands
        .send(PlatformCommand::Overlay(OverlayCommand::Hide));
    handle.wake.wake();
}

fn parse_seconds() -> Option<u64> {
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        if argument == "--seconds" {
            if let Some(value) = arguments.next() {
                return value.parse().ok();
            }
        }
    }
    None
}

/// Builds a premultiplied RGBA test crosshair (opaque colours, transparent
/// background, so premultiplied equals straight alpha).
fn crosshair(size: u32) -> AimImage {
    let stride = size * 4;
    let mut pixels = vec![0u8; (stride * size) as usize];
    let center = (size / 2) as i32;

    for y in 0..size {
        for x in 0..size {
            let dx = x as i32 - center;
            let dy = y as i32 - center;
            let distance_squared = dx * dx + dy * dy;

            let color: [u8; 4] = if distance_squared <= 6 * 6 {
                [255, 255, 255, 255]
            } else if (dx.abs() <= 1 && dy.abs() <= 40) || (dy.abs() <= 1 && dx.abs() <= 40) {
                [220, 30, 30, 255]
            } else if (38 * 38..=41 * 41).contains(&distance_squared) {
                [60, 220, 90, 255]
            } else {
                [0, 0, 0, 0]
            };

            let index = ((y * stride) + x * 4) as usize;
            pixels[index..index + 4].copy_from_slice(&color);
        }
    }

    AimImage {
        width: size,
        height: size,
        stride,
        pixels,
        alpha: AlphaMode::Premultiplied,
        origin_offset: (-(size as f32) / 2.0, -(size as f32) / 2.0),
    }
}
