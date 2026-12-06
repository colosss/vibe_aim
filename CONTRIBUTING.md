# Contributing to Vibe Aim

Thanks for considering a contribution. Vibe Aim targets Windows 10/11 and is split into small Rust crates so platform, rendering, storage, editor, and application wiring remain independently understandable.

## Before opening a change

- Check the current README status and [`APP_SPEC.md`](APP_SPEC.md).
- Keep Windows-specific code inside `crates/vibe_platform_win`.
- Keep the renderer deterministic and share its output between preview and overlay.
- Do not add game-process access, injection, frame capture, input automation, game-file access, render interception, or anti-cheat bypasses. These are explicitly out of scope.
- Avoid unrelated refactors. Add or update tests for behavioral changes.

## Local checks

Use Windows with the MSVC Rust toolchain for target-platform validation:

```powershell
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo test --workspace --all-targets --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo build --workspace --release --locked
```

Automated checks cannot prove native overlay behavior. Changes to Win32 windows, focus, click-through, DPI, monitor notifications, tray, hotkeys, dialogs, or shutdown should include manual Windows test notes.

## Pull requests

Please include:

1. A concise problem statement and scope.
2. The modules and user-visible behavior affected.
3. Commands run and their actual results.
4. Manual Windows results when native window behavior changed.
5. Known limitations or follow-up work.

Do not include `target/`, local settings, credentials, personal agent archives, or generated binaries. Do not claim a game or anti-cheat permits the overlay without a current authoritative source.

## License

The project has not selected a license yet. Please do not redistribute or relicense contributions until maintainers add a project license and contribution terms.
