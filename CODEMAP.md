# Code map

## Purpose

Vibe Aim is a Windows desktop application that edits and displays a static crosshair overlay. The app is designed to keep domain data, rendering, persistence, native windows, and UI in separate crates.

## Stack

Rust 2021 workspace; `eframe`/`egui` 0.38; Windows API bindings (`windows` 0.101); `serde`/`serde_json`; `png`. Minimum declared Rust version: 1.95. Intended target: Windows 10/11 x64 MSVC.

## Entry points

- `crates/vibe_app/src/main.rs` — executable entry point.
- `crates/vibe_app/src/wiring.rs` — process startup, platform, controller, editor wiring.
- `crates/vibe_app/src/controller.rs` — authoritative application state and `AppEvent` loop.

## Crates and dependencies

| Path | Responsibility | Depends on |
|---|---|---|
| `crates/vibe_core/` | Domain model, validation, geometry, settings and event contracts | none |
| `crates/vibe_render/` | Deterministic CPU renderer and pixel bounds | `vibe_core` |
| `crates/vibe_store/` | Presets, settings, PNG assets, bundles, recovery | `vibe_core` |
| `crates/vibe_platform_win/` | Win32 overlay, tray, hotkeys, display events and dialogs | `vibe_core` |
| `crates/vibe_editor/` | egui editor, preview, transient editor state | `vibe_core`, `vibe_render` |
| `crates/vibe_app/` | Composition root, controller, startup and monitor placement | all workspace crates |

## Main data flow

`Editor UI → AppEvent::Editor → controller-owned Draft → vibe_render::render → PlatformCommand::Overlay → Win32 layered window`

Persistence stays on the controller path: `controller → vibe_store → user app-data directory`.

## Important constraints

- Preview and overlay use the same renderer and physical-pixel image format.
- Win32-specific calls stay in `vibe_platform_win`; renderer and store do not call the OS directly.
- The overlay does not inject into or inspect games. Do not add game process, memory, frame capture, input automation, or anti-cheat bypass code.
- Automated Windows checks do not prove click-through, focus, tray, hotkey, DPI, or fullscreen behavior; those require manual acceptance.

## Build and checks

```powershell
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo test --workspace --all-targets --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo build --workspace --release --locked
```

See `README.md` for user setup and `CONTRIBUTING.md` for contribution rules.
