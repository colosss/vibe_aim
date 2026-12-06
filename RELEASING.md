# Build, test, and release

## Supported build target

The application targets Windows 10/11 x64 with the MSVC Rust toolchain. GitHub Actions runs the automated Rust checks on `windows-latest`.

## Local development

Install Rust stable with `x86_64-pc-windows-msvc`, Visual Studio Build Tools (Desktop development with C++), and a Windows SDK. Then run from the repository root:

```powershell
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo test --workspace --all-targets --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo build --workspace --release --locked
```

Run the application with:

```powershell
.\target\release\vibe_app.exe
```

## Manual native acceptance

Automated checks do not validate native window semantics. Before publishing a release, manually verify on supported Windows systems:

- editor stays hidden until requested and actually paints all controls;
- overlay is transparent, click-through, no-activate, and correctly positioned;
- tray open/toggle/exit and global hotkey conflict rollback;
- second-instance activation and no leftover process after exit;
- file-dialog open/save/cancel flows;
- display changes, monitor removal/reconnect, DPI scaling;
- windowed and borderless behavior, with exclusive fullscreen limitations documented.

Record OS version, display scale, monitor layout, and test result. Do not label an untested Windows version as verified.

## Release packaging

There is currently no installer, signing, or release automation. A Windows executable can be built with `cargo build --release --locked -p vibe_app` and is placed at `target/release/vibe_app.exe`. A future release should include an executable, checksum, release notes, supported Windows target, known limitations, and a clear statement about game-specific rules.
