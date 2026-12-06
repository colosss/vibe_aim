//! Vibe Aim binary entry point.

#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    if let Err(err) = vibe_app::wiring::run() {
        vibe_platform_win::show_startup_error(&err.to_string());
        std::process::exit(1);
    }
}
