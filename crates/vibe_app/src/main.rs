//! Vibe Aim binary entry point.

fn main() {
    if let Err(err) = vibe_app::wiring::run() {
        eprintln!("Vibe Aim: {err}");
        std::process::exit(1);
    }
}
