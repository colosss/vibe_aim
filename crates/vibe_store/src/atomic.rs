//! Atomic file replacement and temporary-file hygiene.
//!
//! The write path follows `ARCHITECTURE.md` §5.4: serialize in memory, write a
//! sibling temporary file, `flush` + `sync_all`, then rename over the target.
//! On Windows `std::fs::rename` uses `MOVEFILE_REPLACE_EXISTING`, so the target
//! is replaced atomically and never observed half-written. Any failure leaves
//! the previous target untouched and removes the temporary file.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn parent_dir(dest: &Path) -> &Path {
    dest.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn temp_path(dest: &Path) -> PathBuf {
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    parent_dir(dest).join(format!(".tmp-{name}-{pid}-{counter}"))
}

/// Creates a fresh sibling temporary file for `dest`.
///
/// Returns the temporary path and an open handle. The caller owns the handle;
/// on Windows it must be dropped before `commit_temp` renames the file.
pub(crate) fn create_temp(dest: &Path) -> io::Result<(PathBuf, File)> {
    for _ in 0..32 {
        let path = temp_path(dest);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a temporary file",
    ))
}

fn backup_existing(dest: &Path) {
    if !dest.is_file() {
        return;
    }
    let mut backup = dest.as_os_str().to_owned();
    backup.push(".bak");
    let _ = fs::copy(dest, PathBuf::from(backup));
}

/// Renames a closed temporary file over `dest`, optionally keeping the previous
/// version as `<dest>.bak` (best effort).
pub(crate) fn commit_temp(tmp: &Path, dest: &Path, backup: bool) -> io::Result<()> {
    if backup {
        backup_existing(dest);
    }
    fs::rename(tmp, dest)
}

/// Removes a temporary file, ignoring "not found".
pub(crate) fn abort_temp(tmp: &Path) {
    let _ = fs::remove_file(tmp);
}

/// Copies `src` to `dest` durably (streaming, `flush` + `sync_all`, then an
/// atomic rename). Used to snapshot an asset or manifest into a new preset
/// directory without loading it fully into memory.
pub(crate) fn copy_file_durable(src: &Path, dest: &Path) -> io::Result<()> {
    let (tmp, mut out) = create_temp(dest)?;
    let result = (|| -> io::Result<()> {
        let mut input = File::open(src)?;
        io::copy(&mut input, &mut out)?;
        out.flush()?;
        out.sync_all()
    })();
    drop(out);

    if let Err(err) = result {
        abort_temp(&tmp);
        return Err(err);
    }
    if let Err(err) = commit_temp(&tmp, dest, false) {
        abort_temp(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Atomically writes `bytes` to `dest`.
pub(crate) fn atomic_write_bytes(dest: &Path, bytes: &[u8], backup: bool) -> io::Result<()> {
    let (tmp, mut file) = create_temp(dest)?;
    let write_result = (|| -> io::Result<()> {
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()
    })();
    drop(file);

    if let Err(err) = write_result {
        abort_temp(&tmp);
        return Err(err);
    }

    if let Err(err) = commit_temp(&tmp, dest, backup) {
        abort_temp(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Removes orphaned `.tmp-*` files left behind by a crashed write.
///
/// The walk is depth-limited and does not follow symlinked directories.
pub(crate) fn cleanup_temp_files(root: &Path) {
    let mut stack = vec![(root.to_path_buf(), 0u32)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 8 {
            continue;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if file_type.is_file() && name.starts_with(".tmp-") {
                let _ = fs::remove_file(entry.path());
            } else if file_type.is_dir() {
                stack.push((entry.path(), depth + 1));
            }
        }
    }
}
