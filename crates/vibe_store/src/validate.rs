//! Store-side validation.
//!
//! Field/range validation is delegated to `vibe_core::validate` (the single
//! source of truth described in `ARCHITECTURE.md` §5.5) so the store and the
//! editor can never drift apart. The store adds only the integrity checks it is
//! uniquely positioned to enforce before writing:
//!
//! - unique `ElementId` values within a preset, and
//! - safe preset ids as path components (via `paths::require_safe_id`, applied
//!   by the callers).
//!
//! Nothing here panics on user data; every violation is a `ValidationError`.

use std::collections::BTreeSet;

use vibe_core::error::ValidationError;
use vibe_core::model::Preset;
use vibe_core::settings::AppSettings;

pub(crate) fn validate_name(name: &str) -> Result<(), ValidationError> {
    vibe_core::validate::validate_preset_name(name)
}

pub(crate) fn validate_preset(preset: &Preset) -> Result<(), ValidationError> {
    vibe_core::validate::validate_preset(preset)?;

    let mut seen = BTreeSet::new();
    for element in &preset.elements {
        if !seen.insert(element.id) {
            return Err(ValidationError {
                field: "elements".to_string(),
                reason: format!("duplicate element id {}", element.id.0),
            });
        }
    }
    Ok(())
}

pub(crate) fn validate_settings(settings: &AppSettings) -> Result<(), ValidationError> {
    vibe_core::validate::validate_settings(settings)
}
