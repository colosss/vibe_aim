//! Plain-data event re-exports used by the composition root.
//!
//! The events themselves live in `vibe_core::events` so the platform, editor,
//! and app layers share one channel without depending on each other.

pub use vibe_core::events::{
    AppEvent, EditorEvent, FileDialogRequest, HotkeySlot, PlatformEvent, PngIntent, StartMode,
};
