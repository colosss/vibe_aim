# Vibe Aim

**A lightweight Windows desktop overlay for building and displaying a custom crosshair.** Design a reticle from editable beam elements, preview it at pixel scale, save presets, and use the same rendered image in the overlay.

> **Development status:** early preview. The application builds and its automated test suite passes, but interactive Windows acceptance is still in progress. No signed installer or public release is available yet. Use the source-build instructions below until a release is published.

> **Game compatibility and rules:** Vibe Aim is a normal desktop overlay. It does not inject into games, read or modify game memory, capture or inspect frames, intercept rendering, automate input, access game files, or bypass anti-cheat. Whether an overlay is allowed depends on each game, server, and platform. Check their current rules before use. Windowed and borderless modes are the intended first-version targets; exclusive fullscreen may not show the overlay. No universal approval for CS2 or DayZ is claimed.

## What it does

- Displays a static, transparent, click-through crosshair over the desktop.
- Edits a crosshair using independently configurable beams and a center shape.
- Imports individual transparent PNG images as beam elements.
- Saves, duplicates, imports, and exports self-contained presets.
- Provides a pixel-scale preview with zoom and a pixel grid.
- Selects a monitor and supports global shortcuts and a system-tray workflow.
- Stores presets and settings locally; core editing does not require an internet connection.

## Current limitations

- Windows 10/11 x64 is the target. Windows runtime behavior still needs broader manual testing.
- Exclusive fullscreen behavior depends on Windows and the game; it is not guaranteed.
- A crosshair at the monitor center may not match the game window center or aim direction.
- The editor's zoom/grid preferences are not yet persisted.
- There is no installer, code-signing certificate, or published binary release at this time.

## Try it

### Download

When a binary is published, download it from the project's [Releases](../../releases) page. **There are no published releases yet.** Do not download binaries from unofficial mirrors.

### Build from source (Windows)

Requirements:

- Windows 10 or 11, x64
- Rust stable with the `x86_64-pc-windows-msvc` target ([rustup](https://rustup.rs/))
- Visual Studio Build Tools with **Desktop development with C++**, MSVC, and a Windows SDK

In PowerShell, from the repository root:

```powershell
cargo build --release --locked -p vibe_app
```

Run the resulting executable:

```powershell
.\target\release\vibe_app.exe
```

The app may start in the system tray. Use **Ctrl+Alt+E** to open the editor and **Ctrl+Alt+H** to toggle overlay visibility. The same actions are available from the tray menu. Choose **Exit** in the tray menu to quit.

The first run creates application data under the current user's roaming application-data directory. Presets and settings are kept there, not beside the executable.

## Using the editor

1. Open Vibe Aim and choose **Open editor** from the tray, or press **Ctrl+Alt+E**.
2. Create a preset or edit the current one. Add, remove, duplicate, hide, reorder, and configure individual elements.
3. Use the preview to inspect the crosshair. Import a transparent PNG to add a drawn beam; imported images are copied into the preset's data.
4. Save the preset. Export creates a self-contained preset bundle that can be imported on another computer.
5. Select the target monitor and toggle the overlay from the editor, tray, or **Ctrl+Alt+H**.

## Safety and compatibility

Vibe Aim only draws its own Windows overlay. It does not interact with game processes. This design does **not** make the software automatically permitted by a game or anti-cheat. Users are responsible for checking applicable rules and local requirements. The project makes no guarantee about acceptance in online matches.

For technical behavior and known risks, see [`APP_SPEC.md`](APP_SPEC.md) and [`ARCHITECTURE.md`](ARCHITECTURE.md). These are engineering documents and may describe planned or unverified behavior; the status note above takes precedence for release readiness.

## Development

```powershell
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo test --workspace --all-targets --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo build --workspace --release --locked
```

The Windows GitHub Actions workflow runs formatting, checks, tests, Clippy, and a release build on Windows. Automated checks do not replace manual verification of click-through, focus behavior, tray actions, hotkeys, display changes, and fullscreen compatibility.

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for repository workflow and [`docs/README.ru.md`](docs/README.ru.md) for the Russian-language guide.

## License

Vibe Aim is distributed under the [MIT License](LICENSE). The license does not grant permission to use the overlay in any particular game or online service; users must follow the rules that apply to them.
