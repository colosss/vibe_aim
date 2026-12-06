//! Conversion of UI actions into `EditorEffect` values.
//!
//! Everything the editor wants to happen leaves through here. The editor never
//! touches files, the overlay, or Win32 directly.

use crate::{EditorEffect, EditorInput};

/// Sends one effect into the controller channel.
///
/// Returns `false` when the controller did not attach an event sender or the
/// receiver is gone; callers surface that as a status message.
pub fn emit(input: &EditorInput, effect: EditorEffect) -> bool {
    input.send(effect)
}
