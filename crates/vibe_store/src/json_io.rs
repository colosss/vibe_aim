//! Bounded reads for JSON documents.
//!
//! Settings and preset files are user-writable, so their size is checked from
//! metadata and again while reading *before* any deserialization. A hostile or
//! corrupted multi-gigabyte file is rejected as invalid data instead of being
//! loaded into memory.

use std::fs::File;
use std::io::{self, ErrorKind, Read};
use std::path::Path;

/// Maximum size of `settings.json`.
pub(crate) const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;

/// Maximum size of a `preset.json`. A preset is capped at 256 elements, so this
/// leaves generous headroom while bounding allocation.
pub(crate) const MAX_PRESET_BYTES: u64 = 4 * 1024 * 1024;

/// Reads a JSON document after enforcing `max` bytes.
///
/// Returns `Ok(None)` when the file does not exist. A non-regular file (for
/// example a symlink or directory) or an over-sized document is reported as an
/// `InvalidData` I/O error so callers can map it to a typed invalid-data error.
pub(crate) fn read_json_limited(path: &Path, max: u64) -> io::Result<Option<Vec<u8>>> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    if !meta.file_type().is_file() {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "JSON document is not a regular file",
        ));
    }
    if meta.len() > max {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "JSON document exceeds the size limit",
        ));
    }

    let file = File::open(path)?;
    let mut bytes = Vec::with_capacity(meta.len().min(max) as usize);
    file.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "JSON document exceeds the size limit",
        ));
    }
    Ok(Some(bytes))
}
