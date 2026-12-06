//! PNG asset import/replace against the draft staging area.

use vibe_core::ids::{AssetId, PresetId};
use vibe_core::image::SharedImage;

use crate::error::ImportError;
use crate::{atomic, paths, png_io, Store};

fn allocate_asset_id(store: &Store, id: &PresetId) -> Result<AssetId, ImportError> {
    let mut max = None;
    for dir in [store.draft_assets_dir(id), store.preset_assets_dir(id)] {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            if let Some(value) = paths::parse_asset_id(&entry.file_name()) {
                max = Some(max.map_or(value, |current: u32| current.max(value)));
            }
        }
    }

    let next = match max {
        None => 0,
        Some(value) => value
            .checked_add(1)
            .ok_or_else(|| ImportError::InvalidData("asset id space exhausted".into()))?,
    };
    Ok(AssetId(next))
}

fn write_draft_asset(
    store: &Store,
    id: &PresetId,
    asset: AssetId,
    bytes: &[u8],
) -> Result<(), ImportError> {
    let dir = store.draft_assets_dir(id);
    std::fs::create_dir_all(&dir).map_err(ImportError::Io)?;
    let dest = paths::asset_path(&dir, asset);
    atomic::atomic_write_bytes(&dest, bytes, false).map_err(ImportError::Io)
}

pub(crate) fn import_png(
    store: &Store,
    id: &PresetId,
    bytes: &[u8],
) -> Result<(AssetId, SharedImage), ImportError> {
    paths::require_safe_id(id).map_err(ImportError::InvalidData)?;
    let image = png_io::decode_png_bytes(bytes)?;
    let asset = allocate_asset_id(store, id)?;
    write_draft_asset(store, id, asset, bytes)?;
    Ok((asset, image))
}

pub(crate) fn replace_png(
    store: &Store,
    id: &PresetId,
    asset: AssetId,
    bytes: &[u8],
) -> Result<SharedImage, ImportError> {
    paths::require_safe_id(id).map_err(ImportError::InvalidData)?;
    let image = png_io::decode_png_bytes(bytes)?;
    write_draft_asset(store, id, asset, bytes)?;
    Ok(image)
}

pub(crate) fn import_png_from_path(
    store: &Store,
    id: &PresetId,
    src: &std::path::Path,
) -> Result<(AssetId, SharedImage), ImportError> {
    paths::require_safe_id(id).map_err(ImportError::InvalidData)?;
    let bytes = png_io::read_user_png_file(src)?;
    import_png(store, id, &bytes)
}

pub(crate) fn replace_png_from_path(
    store: &Store,
    id: &PresetId,
    asset: AssetId,
    src: &std::path::Path,
) -> Result<SharedImage, ImportError> {
    paths::require_safe_id(id).map_err(ImportError::InvalidData)?;
    let bytes = png_io::read_user_png_file(src)?;
    replace_png(store, id, asset, &bytes)
}
