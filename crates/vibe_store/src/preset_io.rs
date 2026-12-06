//! Preset listing, load/save, id allocation, and draft staging.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use vibe_core::ids::{AssetId, PresetId};
use vibe_core::image::AssetCache;
use vibe_core::model::{ElementKind, Preset, PresetSummary};
use vibe_core::schema::CURRENT_SCHEMA_VERSION;

use crate::error::{ImportError, LoadError, SaveError, StoreError};
use crate::{atomic, json_io, paths, png_io, validate, version, LoadedPreset, Store};

pub(crate) fn referenced_assets(preset: &Preset) -> BTreeSet<AssetId> {
    let mut set = BTreeSet::new();
    for element in &preset.elements {
        if let ElementKind::ImageBeam(beam) = &element.kind {
            set.insert(beam.asset);
        }
    }
    set
}

pub(crate) fn serialize_preset(preset: &Preset) -> Result<Vec<u8>, String> {
    let bytes =
        serde_json::to_vec_pretty(preset).map_err(|err| format!("preset serialize: {err}"))?;
    let round_trip: Preset =
        serde_json::from_slice(&bytes).map_err(|err| format!("preset round-trip: {err}"))?;
    if round_trip != *preset {
        return Err("preset round-trip mismatch".into());
    }
    Ok(bytes)
}

enum ReadPresetError {
    NotFound,
    Io(std::io::Error),
    UnsupportedVersion { found: u32, current: u32 },
    InvalidData(String),
}

impl ReadPresetError {
    fn into_load(self) -> LoadError {
        match self {
            Self::NotFound => LoadError::NotFound,
            Self::Io(err) => LoadError::Io(err),
            Self::UnsupportedVersion { found, current } => {
                LoadError::UnsupportedVersion { found, current }
            }
            Self::InvalidData(reason) => LoadError::InvalidData(reason),
        }
    }

    fn into_store(self) -> StoreError {
        match self {
            Self::NotFound => StoreError::NotFound,
            Self::Io(err) => StoreError::Io(err),
            Self::UnsupportedVersion { found, current } => {
                StoreError::UnsupportedVersion { found, current }
            }
            Self::InvalidData(reason) => StoreError::InvalidData(reason),
        }
    }

    fn into_save(self) -> SaveError {
        match self {
            Self::NotFound => SaveError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "preset not found",
            )),
            Self::Io(err) => SaveError::Io(err),
            Self::UnsupportedVersion { found, current } => {
                SaveError::UnsupportedVersion { found, current }
            }
            Self::InvalidData(reason) => SaveError::InvalidData(reason),
        }
    }
}

fn read_preset_file(path: &Path) -> Result<Preset, ReadPresetError> {
    let bytes = match json_io::read_json_limited(path, json_io::MAX_PRESET_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Err(ReadPresetError::NotFound),
        Err(err) if err.kind() == std::io::ErrorKind::InvalidData => {
            return Err(ReadPresetError::InvalidData(err.to_string()))
        }
        Err(err) => return Err(ReadPresetError::Io(err)),
    };

    let found = version::probe_schema_version(&bytes).map_err(ReadPresetError::InvalidData)?;
    let current = CURRENT_SCHEMA_VERSION;
    if found > current {
        return Err(ReadPresetError::UnsupportedVersion { found, current });
    }

    let mut preset: Preset = serde_json::from_slice(&bytes)
        .map_err(|err| ReadPresetError::InvalidData(format!("preset JSON: {err}")))?;
    if found < current {
        preset.schema_version = current;
    }
    validate::validate_preset(&preset)
        .map_err(|err| ReadPresetError::InvalidData(err.to_string()))?;
    if !paths::is_safe_slug(&preset.id.0) {
        return Err(ReadPresetError::InvalidData(format!(
            "unsafe preset id: {:?}",
            preset.id.0
        )));
    }
    Ok(preset)
}

fn is_regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_file())
        .unwrap_or(false)
}

fn is_directory(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_dir())
        .unwrap_or(false)
}

fn path_exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn count_presets(store: &Store) -> Result<usize, StoreError> {
    let entries = match std::fs::read_dir(store.presets_dir()) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(StoreError::Io(err)),
    };
    let mut count = 0;
    for entry in entries.flatten() {
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if !file_type.is_dir() {
            continue;
        }
        // Ignore internal swap directories (`.new-*` / `.old-*`) and any other
        // non-slug entry: they are not saved presets.
        let name = entry.file_name().to_string_lossy().into_owned();
        if paths::is_safe_slug(&name) {
            count += 1;
        }
    }
    Ok(count)
}

pub(crate) fn list_presets(store: &Store) -> Result<Vec<PresetSummary>, StoreError> {
    let entries = match std::fs::read_dir(store.presets_dir()) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(StoreError::Io(err)),
    };

    let mut summaries = Vec::new();
    for entry in entries.flatten() {
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if !file_type.is_dir() {
            continue;
        }
        let id_str = entry.file_name().to_string_lossy().into_owned();
        if !paths::is_safe_slug(&id_str) {
            continue;
        }
        let id = PresetId(id_str);
        let preset = match read_preset_file(&store.preset_json(&id)) {
            Ok(preset) => preset,
            Err(_) => continue,
        };
        if preset.id != id {
            continue;
        }
        summaries.push(PresetSummary {
            id: preset.id,
            name: preset.name,
        });
    }
    summaries.sort_by(|a, b| a.id.0.cmp(&b.id.0));
    Ok(summaries)
}

pub(crate) fn allocate_preset_id(store: &Store, name: &str) -> Result<PresetId, StoreError> {
    if count_presets(store)? >= paths::MAX_PRESETS {
        return Err(StoreError::TooManyPresets);
    }

    let base = paths::slugify(name);
    for attempt in 1..=paths::MAX_PRESETS + 1 {
        let candidate = if attempt == 1 {
            base.clone()
        } else {
            format!("{base}-{attempt}")
        };
        if candidate.len() > paths::MAX_PRESET_ID_CHARS {
            continue;
        }
        let id = PresetId(candidate);
        if !path_exists(&store.preset_dir(&id)) && !path_exists(&store.draft_dir(&id)) {
            return Ok(id);
        }
    }
    Err(StoreError::TooManyPresets)
}

pub(crate) fn load_preset(store: &Store, id: &PresetId) -> Result<LoadedPreset, LoadError> {
    paths::require_safe_id(id).map_err(LoadError::InvalidData)?;

    let preset = read_preset_file(&store.preset_json(id)).map_err(ReadPresetError::into_load)?;
    if preset.id != *id {
        return Err(LoadError::InvalidData(
            "preset id does not match its directory".into(),
        ));
    }

    let assets_dir = store.preset_assets_dir(id);
    let mut cache = AssetCache::new();
    for asset in referenced_assets(&preset) {
        let path = paths::asset_path(&assets_dir, asset);
        let bytes = png_io::read_asset_png(&path).map_err(|err| map_asset_error(asset, err))?;
        let image = png_io::decode_png_bytes(&bytes)
            .map_err(|err| LoadError::InvalidData(format!("asset {}: {err}", asset.0)))?;
        cache.insert(asset, image);
    }

    Ok(LoadedPreset {
        preset,
        assets: Arc::new(cache),
    })
}

fn map_asset_error(asset: AssetId, err: ImportError) -> LoadError {
    match err {
        ImportError::Io(err) if err.kind() == std::io::ErrorKind::NotFound => {
            LoadError::MissingAsset(asset)
        }
        ImportError::Io(err) => LoadError::Io(err),
        ImportError::InvalidPath => LoadError::MissingAsset(asset),
        other => LoadError::InvalidData(format!("asset {}: {other}", asset.0)),
    }
}

/// Reads a stored PNG after bounding its size and rejecting symlinks.
fn read_stored_png(path: &Path, asset: AssetId) -> Result<Vec<u8>, SaveError> {
    png_io::read_asset_png(path).map_err(|err| match err {
        ImportError::Io(err) => SaveError::Io(err),
        ImportError::PngTooLarge {
            width,
            height,
            bytes,
        } => SaveError::InvalidData(format!(
            "asset {} exceeds PNG limits: {width}x{height}, {bytes} bytes",
            asset.0
        )),
        other => SaveError::InvalidData(format!("asset {}: {other}", asset.0)),
    })
}

/// Removes a file or directory tree, ignoring errors.
fn remove_entry(path: &Path) {
    if std::fs::remove_dir_all(path).is_err() {
        let _ = std::fs::remove_file(path);
    }
}

/// Links `src` into `dest`, falling back to a durable copy when the filesystem
/// does not support hard links.
fn link_or_copy(src: &Path, dest: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(src, dest) {
        Ok(()) => Ok(()),
        Err(_) => atomic::copy_file_durable(src, dest),
    }
}

/// Builds a complete replacement preset directory at `new_dir`.
///
/// Every existing asset file is preserved (hard-linked when possible) so a save
/// never discards prior data, then pending draft assets are written over it. The
/// live preset directory is not touched here.
fn build_preset_dir(
    store: &Store,
    preset: &Preset,
    pending: &BTreeMap<AssetId, Vec<u8>>,
    json_bytes: &[u8],
    new_dir: &Path,
    old_assets: &Path,
) -> Result<(), SaveError> {
    let new_assets = new_dir.join("assets");
    std::fs::create_dir_all(&new_assets).map_err(SaveError::Io)?;

    if let Ok(entries) = std::fs::read_dir(old_assets) {
        for entry in entries.flatten() {
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            if !file_type.is_file() {
                continue;
            }
            let name = entry.file_name();
            if paths::parse_asset_id(&name).is_none() {
                continue;
            }
            link_or_copy(&entry.path(), &new_assets.join(&name)).map_err(SaveError::Io)?;
        }
    }

    // Overlay new/replaced asset bytes from the draft.
    for (asset, bytes) in pending {
        let dest = paths::asset_path(&new_assets, *asset);
        atomic::atomic_write_bytes(&dest, bytes, false).map_err(SaveError::Io)?;
    }

    // Every referenced asset must now exist in the new directory.
    for asset in referenced_assets(preset) {
        if !is_regular_file(&paths::asset_path(&new_assets, asset)) {
            return Err(SaveError::MissingAsset(asset));
        }
    }

    // Keep the previous manifest as `preset.json.bak` (best effort, per layout).
    let old_json = store.preset_json(&preset.id);
    if is_regular_file(&old_json) {
        let _ = atomic::copy_file_durable(&old_json, &new_dir.join("preset.json.bak"));
    }

    atomic::atomic_write_bytes(&new_dir.join("preset.json"), json_bytes, false)
        .map_err(SaveError::Io)?;
    Ok(())
}

/// Swaps `new_dir` in as `presets/<id>`.
///
/// The previous directory is moved to `.old-<id>` first, so a crash before the
/// new directory is in place leaves the prior preset recoverable. After a
/// successful swap the `.old-<id>` copy is removed (best effort).
fn swap_in_preset(store: &Store, id: &PresetId, new_dir: &Path) -> std::io::Result<()> {
    let preset_dir = store.preset_dir(id);
    let old_dir = store.presets_dir().join(format!(".old-{}", id.0));
    remove_entry(&old_dir);

    if is_directory(&preset_dir) {
        std::fs::rename(&preset_dir, &old_dir)?;
        match std::fs::rename(new_dir, &preset_dir) {
            Ok(()) => {
                remove_entry(&old_dir);
                Ok(())
            }
            Err(err) => {
                // Restore the previous preset and drop the new directory.
                let _ = std::fs::rename(&old_dir, &preset_dir);
                remove_entry(new_dir);
                Err(err)
            }
        }
    } else {
        std::fs::rename(new_dir, &preset_dir)?;
        Ok(())
    }
}

/// Recovers one preset id from an interrupted directory swap.
///
/// - `.old-<id>` with `presets/<id>` present: the swap completed, drop the copy.
/// - `.old-<id>` with `presets/<id>` absent: the swap was interrupted, restore
///   the previous directory.
/// - `.new-<id>`: an unfinished build; always discard it (the live directory,
///   if any, is authoritative).
fn recover_preset_swap(store: &Store, id: &PresetId) -> std::io::Result<()> {
    let presets_dir = store.presets_dir();
    let old_dir = presets_dir.join(format!(".old-{}", id.0));
    let new_dir = presets_dir.join(format!(".new-{}", id.0));
    let preset_dir = store.preset_dir(id);

    if path_exists(&old_dir) {
        if is_directory(&preset_dir) {
            // The swap completed; the live directory is authoritative.
            remove_entry(&old_dir);
        } else {
            // The live directory is absent (or is not a valid directory). Clear
            // any non-directory entry and restore the previous directory so a
            // crash cannot lose the prior preset.
            if path_exists(&preset_dir) {
                remove_entry(&preset_dir);
            }
            std::fs::rename(&old_dir, &preset_dir)?;
        }
    }
    remove_entry(&new_dir);
    Ok(())
}

/// Recovers every preset left mid-swap by a previous crash.
pub(crate) fn recover_pending_swaps(store: &Store) -> Result<(), StoreError> {
    let entries = match std::fs::read_dir(store.presets_dir()) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(StoreError::Io(err)),
    };

    let mut ids: BTreeSet<String> = BTreeSet::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let id = name
            .strip_prefix(".old-")
            .or_else(|| name.strip_prefix(".new-"));
        if let Some(id) = id {
            if paths::is_safe_slug(id) {
                ids.insert(id.to_string());
            }
        }
    }

    for id in ids {
        recover_preset_swap(store, &PresetId(id)).map_err(StoreError::Io)?;
    }
    Ok(())
}

pub(crate) fn save_preset(store: &Store, preset: &Preset) -> Result<(), SaveError> {
    paths::require_safe_id(&preset.id).map_err(SaveError::InvalidData)?;

    let current = CURRENT_SCHEMA_VERSION;
    if preset.schema_version > current {
        return Err(SaveError::UnsupportedVersion {
            found: preset.schema_version,
            current,
        });
    }

    let mut preset = preset.clone();
    preset.schema_version = current;
    validate::validate_preset(&preset).map_err(|err| SaveError::InvalidData(err.to_string()))?;

    // Finish any interrupted swap for this id before starting a new one.
    recover_preset_swap(store, &preset.id).map_err(SaveError::Io)?;

    // A direct `save_preset` of a brand-new id must respect the preset cap even
    // if the caller skipped `allocate_preset_id`.
    if !is_directory(&store.preset_dir(&preset.id)) {
        let count = count_presets(store).map_err(StoreError::into_save)?;
        if count >= paths::MAX_PRESETS {
            return Err(SaveError::PresetIdExhausted);
        }
    }

    // Serialize before touching any file: a serialization failure must leave the
    // previous preset untouched.
    let bytes = serialize_preset(&preset).map_err(SaveError::InvalidData)?;

    let draft_assets = store.draft_assets_dir(&preset.id);
    let old_assets = store.preset_assets_dir(&preset.id);

    // Collect new asset bytes from the draft and verify every referenced asset
    // has a source (draft or committed) before building anything.
    let mut pending: BTreeMap<AssetId, Vec<u8>> = BTreeMap::new();
    for asset in referenced_assets(&preset) {
        let draft_path = paths::asset_path(&draft_assets, asset);
        if is_regular_file(&draft_path) {
            let bytes = read_stored_png(&draft_path, asset)?;
            png_io::decode_png_bytes(&bytes)
                .map_err(|err| SaveError::InvalidData(format!("asset {}: {err}", asset.0)))?;
            pending.insert(asset, bytes);
        } else if is_regular_file(&paths::asset_path(&old_assets, asset)) {
            // Unchanged committed asset; it will be linked into the new dir.
        } else {
            return Err(SaveError::MissingAsset(asset));
        }
    }

    // Build a complete replacement directory, then swap it in. The live preset
    // directory is never mutated before the swap, so a failure keeps the
    // previous working preset intact; a crash is recovered from `.old-<id>` on
    // the next `cleanup_after_startup`.
    let new_dir = store.presets_dir().join(format!(".new-{}", preset.id.0));
    if let Err(err) = build_preset_dir(store, &preset, &pending, &bytes, &new_dir, &old_assets) {
        remove_entry(&new_dir);
        return Err(err);
    }
    if let Err(err) = swap_in_preset(store, &preset.id, &new_dir) {
        remove_entry(&new_dir);
        return Err(SaveError::Io(err));
    }

    let _ = std::fs::remove_dir_all(store.draft_dir(&preset.id));
    Ok(())
}

pub(crate) fn save_preset_as(
    store: &Store,
    preset: &Preset,
    new_name: &str,
) -> Result<PresetId, SaveError> {
    validate::validate_name(new_name).map_err(|err| SaveError::InvalidData(err.to_string()))?;
    paths::require_safe_id(&preset.id).map_err(SaveError::InvalidData)?;

    let current = CURRENT_SCHEMA_VERSION;
    if preset.schema_version > current {
        return Err(SaveError::UnsupportedVersion {
            found: preset.schema_version,
            current,
        });
    }

    let new_id = allocate_preset_id(store, new_name).map_err(StoreError::into_save)?;

    let mut copy = preset.clone();
    copy.schema_version = current;
    copy.id = new_id.clone();
    copy.name = new_name.to_string();
    validate::validate_preset(&copy).map_err(|err| SaveError::InvalidData(err.to_string()))?;

    let old_draft = store.draft_assets_dir(&preset.id);
    let old_preset = store.preset_assets_dir(&preset.id);
    let new_dir = store.preset_dir(&new_id);
    let new_assets = store.preset_assets_dir(&new_id);

    let mut pending: Vec<(AssetId, Vec<u8>)> = Vec::new();
    for asset in referenced_assets(&copy) {
        let mut found = None;
        for dir in [&old_draft, &old_preset] {
            let path = paths::asset_path(dir, asset);
            if is_regular_file(&path) {
                found = Some(read_stored_png(&path, asset)?);
                break;
            }
        }
        let bytes = match found {
            Some(bytes) => bytes,
            None => return Err(SaveError::MissingAsset(asset)),
        };
        png_io::decode_png_bytes(&bytes)
            .map_err(|err| SaveError::InvalidData(format!("asset {}: {err}", asset.0)))?;
        pending.push((asset, bytes));
    }

    let result = (|| -> Result<(), SaveError> {
        std::fs::create_dir_all(&new_assets).map_err(SaveError::Io)?;
        for (asset, bytes) in &pending {
            let dest = paths::asset_path(&new_assets, *asset);
            atomic::atomic_write_bytes(&dest, bytes, false).map_err(SaveError::Io)?;
        }
        let bytes = serialize_preset(&copy).map_err(SaveError::InvalidData)?;
        atomic::atomic_write_bytes(&store.preset_json(&new_id), &bytes, false)
            .map_err(SaveError::Io)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_dir_all(&new_dir);
    }
    result.map(|_| new_id)
}

pub(crate) fn rename_preset(store: &Store, id: &PresetId, new_name: &str) -> Result<(), SaveError> {
    paths::require_safe_id(id).map_err(SaveError::InvalidData)?;
    validate::validate_name(new_name).map_err(|err| SaveError::InvalidData(err.to_string()))?;

    let mut preset =
        read_preset_file(&store.preset_json(id)).map_err(ReadPresetError::into_save)?;
    if preset.id != *id {
        return Err(SaveError::InvalidData(
            "preset id does not match its directory".into(),
        ));
    }
    preset.name = new_name.to_string();
    preset.schema_version = CURRENT_SCHEMA_VERSION;
    validate::validate_preset(&preset).map_err(|err| SaveError::InvalidData(err.to_string()))?;

    let bytes = serialize_preset(&preset).map_err(SaveError::InvalidData)?;
    atomic::atomic_write_bytes(&store.preset_json(id), &bytes, true).map_err(SaveError::Io)
}

pub(crate) fn delete_preset(store: &Store, id: &PresetId) -> Result<(), StoreError> {
    paths::require_safe_id(id).map_err(StoreError::InvalidData)?;

    let dir = store.preset_dir(id);
    if !is_directory(&dir) {
        return Err(StoreError::NotFound);
    }
    std::fs::remove_dir_all(&dir).map_err(StoreError::Io)?;
    let _ = std::fs::remove_dir_all(store.draft_dir(id));
    Ok(())
}

pub(crate) fn duplicate_preset(
    store: &Store,
    id: &PresetId,
    new_name: &str,
) -> Result<PresetId, StoreError> {
    paths::require_safe_id(id).map_err(StoreError::InvalidData)?;
    validate::validate_name(new_name).map_err(|err| StoreError::InvalidData(err.to_string()))?;

    let source = read_preset_file(&store.preset_json(id)).map_err(ReadPresetError::into_store)?;
    if source.id != *id {
        return Err(StoreError::InvalidData(
            "preset id does not match its directory".into(),
        ));
    }

    let new_id = allocate_preset_id(store, new_name)?;
    let mut copy = source;
    copy.id = new_id.clone();
    copy.name = new_name.to_string();
    copy.schema_version = CURRENT_SCHEMA_VERSION;
    validate::validate_preset(&copy).map_err(|err| StoreError::InvalidData(err.to_string()))?;

    let new_dir = store.preset_dir(&new_id);
    let new_assets = store.preset_assets_dir(&new_id);
    let source_assets = store.preset_assets_dir(id);

    let result = (|| -> Result<(), StoreError> {
        std::fs::create_dir_all(&new_assets).map_err(StoreError::Io)?;
        if let Ok(entries) = std::fs::read_dir(&source_assets) {
            for entry in entries.flatten() {
                let file_type = entry.file_type().map_err(StoreError::Io)?;
                if !file_type.is_file() {
                    continue;
                }
                let name = entry.file_name();
                if paths::parse_asset_id(&name).is_none() {
                    continue;
                }
                std::fs::copy(entry.path(), new_assets.join(&name)).map_err(StoreError::Io)?;
            }
        }
        for asset in referenced_assets(&copy) {
            if !is_regular_file(&paths::asset_path(&new_assets, asset)) {
                return Err(StoreError::InvalidData(format!(
                    "source preset is missing asset {}",
                    asset.0
                )));
            }
        }
        let bytes = serialize_preset(&copy).map_err(StoreError::InvalidData)?;
        atomic::atomic_write_bytes(&store.preset_json(&new_id), &bytes, false)
            .map_err(StoreError::Io)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_dir_all(&new_dir);
    }
    result.map(|_| new_id)
}

pub(crate) fn discard_draft(store: &Store, id: &PresetId) -> Result<(), StoreError> {
    paths::require_safe_id(id).map_err(StoreError::InvalidData)?;
    let dir = store.draft_dir(id);
    if is_directory(&dir) {
        std::fs::remove_dir_all(&dir).map_err(StoreError::Io)?;
    }
    Ok(())
}

/// Removes draft directories that no longer belong to any saved preset.
///
/// A draft for a saved preset is kept: it may hold pending asset edits and its
/// id is already taken by the preset, so it cannot block id allocation. A draft
/// with no matching `presets/<id>` is unreachable (nothing persisted can load
/// it) and would otherwise let stale directories exhaust the id space. Cleanup
/// is best effort and never follows symlinks; entries with unsafe names are
/// skipped rather than traversed.
pub(crate) fn cleanup_orphan_drafts(store: &Store) {
    let entries = match std::fs::read_dir(store.drafts_dir()) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            continue;
        }
        let id_str = entry.file_name().to_string_lossy().into_owned();
        if !paths::is_safe_slug(&id_str) {
            continue;
        }
        let id = PresetId(id_str);
        if path_exists(&store.preset_dir(&id)) {
            continue;
        }
        if file_type.is_dir() {
            let _ = std::fs::remove_dir_all(entry.path());
        } else if file_type.is_file() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}
