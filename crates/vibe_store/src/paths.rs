//! Filesystem layout helpers and safe identifier handling.
//!
//! Preset ids become directory names, so anything that reaches a `join` must be
//! a conservative ASCII slug. User data (imported manifests, names) is never
//! trusted as a path component.

use std::ffi::OsStr;
use std::path::PathBuf;

use vibe_core::ids::{AssetId, PresetId};

/// Maximum number of saved presets (`ARCHITECTURE.md` §5.5).
pub(crate) const MAX_PRESETS: usize = 512;

/// Maximum preset id length. Generated ids are far shorter.
pub(crate) const MAX_PRESET_ID_CHARS: usize = 64;

/// Longest slug base; leaves room for a `-NNN` collision suffix.
const MAX_SLUG_BASE: usize = 48;

/// Returns whether `id` is safe to use as a single directory component.
///
/// The generated ids always satisfy this. Ids that arrive from callers or from
/// on-disk JSON are checked before being joined into a path, which rules out
/// path traversal and Windows device names.
pub(crate) fn is_safe_slug(id: &str) -> bool {
    if id.is_empty() || id.len() > MAX_PRESET_ID_CHARS {
        return false;
    }
    if id == "." || id == ".." {
        return false;
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return false;
    }
    !is_windows_reserved(id)
}

/// Converts a display name into a deterministic, filesystem-safe slug base.
///
/// Non-ASCII and punctuation collapse into single dashes, so a name made only
/// of unsupported characters still yields a usable id (`preset`).
pub(crate) fn slugify(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut pending_dash = false;
    for ch in name.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() || lower == '_' {
            out.push(lower);
            pending_dash = false;
        } else if !out.is_empty() && !pending_dash {
            out.push('-');
            pending_dash = true;
        }
    }

    let mut base = out.trim_matches('-').to_string();
    if base.len() > MAX_SLUG_BASE {
        base.truncate(MAX_SLUG_BASE);
        base = base.trim_end_matches('-').to_string();
    }
    if base.is_empty() {
        base.push_str("preset");
    }
    if is_windows_reserved(&base) {
        base.push_str("-preset");
    }
    base
}

fn is_windows_reserved(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if matches!(lower.as_str(), "con" | "prn" | "aux" | "nul") {
        return true;
    }
    let bytes = lower.as_bytes();
    if bytes.len() == 4 {
        let prefix = &lower[..3];
        let digit = bytes[3];
        if (prefix == "com" || prefix == "lpt") && digit.is_ascii_digit() {
            return true;
        }
    }
    false
}

pub(crate) fn asset_filename(id: AssetId) -> String {
    format!("{}.png", id.0)
}

pub(crate) fn asset_path(assets_dir: &std::path::Path, id: AssetId) -> PathBuf {
    assets_dir.join(asset_filename(id))
}

/// Parses a canonical `<u32>.png` asset filename. Non-canonical spellings (for
/// example `007.png`) are ignored so id allocation stays deterministic.
pub(crate) fn parse_asset_id(name: &OsStr) -> Option<u32> {
    let name = name.to_str()?;
    let stem = name.strip_suffix(".png")?;
    let id: u32 = stem.parse().ok()?;
    if stem != id.to_string() {
        return None;
    }
    Some(id)
}

/// Asserts a preset id is safe before it is used as a path component.
pub(crate) fn require_safe_id(id: &PresetId) -> Result<(), String> {
    if is_safe_slug(&id.0) {
        Ok(())
    } else {
        Err(format!("unsafe preset id: {:?}", id.0))
    }
}
