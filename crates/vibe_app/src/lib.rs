//! Vibe Aim composition root.
//!
//! `vibe_app` is the only crate that knows every other workspace crate. It
//! resolves the store path, sets per-monitor DPI awareness before any window,
//! starts the Win32 platform, spawns the controller, and runs the hidden eframe
//! editor on the main thread. See `ARCHITECTURE.md` §5.8.

pub mod app_event;
pub mod controller;
pub mod paths;
pub mod placement;
pub mod preset_factory;
pub mod wiring;
