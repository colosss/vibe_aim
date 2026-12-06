//! Self-contained preset bundles.
//!
//! The on-disk format is the single-file container proposed in
//! `ARCHITECTURE.md` §5.4 and needs no extra dependency:
//!
//! ```text
//! "VAIM" | u16 format_version | u32 manifest_len | manifest JSON
//!        | repeated: u32 asset_id | u32 png_len | png bytes
//! ```
//!
//! Import also accepts the directory alternative (`manifest.json` + `assets/`)
//! for robustness. Only numeric asset ids from the manifest are ever used to
//! build paths, so a bundle cannot direct reads or writes outside its tree.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

use vibe_core::ids::{AssetId, PresetId};
use vibe_core::image::AssetCache;
use vibe_core::model::Preset;
use vibe_core::schema::CURRENT_SCHEMA_VERSION;

use crate::error::{ExportError, ImportError, StoreError};
use crate::preset_io;
use crate::{atomic, paths, png_io, validate, version, Store};

const BUNDLE_MAGIC: [u8; 4] = *b"VAIM";
const BUNDLE_FORMAT_VERSION: u16 = 1;
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
const MAX_BUNDLE_ASSETS: usize = 4096;
/// Upper bound on the total declared asset payload we are willing to stream.
const MAX_BUNDLE_BYTES: u64 = 1024 * 1024 * 1024;

fn is_regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_file())
        .unwrap_or(false)
}

fn parse_preset_bytes(bytes: &[u8]) -> Result<Preset, ImportError> {
    let found = version::probe_schema_version(bytes).map_err(ImportError::InvalidData)?;
    let current = CURRENT_SCHEMA_VERSION;
    if found > current {
        return Err(ImportError::UnsupportedVersion { found, current });
    }

    let mut preset: Preset = serde_json::from_slice(bytes)
        .map_err(|err| ImportError::InvalidData(format!("preset JSON: {err}")))?;
    if found < current {
        preset.schema_version = current;
    }
    // The manifest id is never trusted: `import_preset` allocates a fresh id and
    // overwrites it. Validate the remaining fields against a safe placeholder so
    // a bundle cannot smuggle a path-like id past validation.
    if !paths::is_safe_slug(&preset.id.0) {
        preset.id = PresetId::new("imported");
    }
    validate::validate_preset(&preset).map_err(|err| ImportError::InvalidData(err.to_string()))?;
    Ok(preset)
}

fn validate_export_dest(dest: &Path) -> Result<PathBuf, ExportError> {
    let file_name = dest.file_name().ok_or(ExportError::InvalidPath)?;
    if file_name.is_empty() {
        return Err(ExportError::InvalidPath);
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent_meta = std::fs::metadata(parent).map_err(|_| ExportError::InvalidPath)?;
    if !parent_meta.is_dir() {
        return Err(ExportError::InvalidPath);
    }
    let canonical_parent = std::fs::canonicalize(parent).map_err(|_| ExportError::InvalidPath)?;
    let target = canonical_parent.join(file_name);

    match std::fs::symlink_metadata(&target) {
        Ok(meta) => {
            let kind = meta.file_type();
            if kind.is_symlink() || kind.is_dir() {
                return Err(ExportError::InvalidPath);
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(ExportError::InvalidPath),
    }
    Ok(target)
}

fn asset_bytes_for_export(
    store: &Store,
    id: &PresetId,
    asset: AssetId,
    cache: &AssetCache,
) -> Result<Vec<u8>, ExportError> {
    // Prefer the stored original bytes: they were already bounded on import and
    // preserve the user's encoding. Fall back to encoding the decoded image for
    // in-memory-only assets (for example an unsaved draft built by a test).
    for dir in [store.draft_assets_dir(id), store.preset_assets_dir(id)] {
        let path = paths::asset_path(&dir, asset);
        if let Ok(bytes) = png_io::read_asset_png(&path) {
            if png_io::decode_png_bytes(&bytes).is_ok() {
                return Ok(bytes);
            }
        }
    }

    let image = cache.get(asset).ok_or(ExportError::MissingAsset(asset))?;
    let bytes = png_io::encode_png(&image).map_err(ExportError::InvalidData)?;
    if bytes.len() as u64 > png_io::MAX_PNG_BYTES {
        return Err(ExportError::InvalidData(format!(
            "asset {} exceeds the PNG byte limit",
            asset.0
        )));
    }
    Ok(bytes)
}

fn write_container<W: Write>(
    writer: &mut W,
    manifest: &[u8],
    assets: &[(AssetId, Vec<u8>)],
) -> std::io::Result<()> {
    writer.write_all(&BUNDLE_MAGIC)?;
    writer.write_all(&BUNDLE_FORMAT_VERSION.to_le_bytes())?;

    let manifest_len = u32::try_from(manifest.len())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "manifest too large"))?;
    writer.write_all(&manifest_len.to_le_bytes())?;
    writer.write_all(manifest)?;

    for (asset, bytes) in assets {
        let len = u32::try_from(bytes.len())
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "asset too large"))?;
        writer.write_all(&asset.0.to_le_bytes())?;
        writer.write_all(&len.to_le_bytes())?;
        writer.write_all(bytes)?;
    }
    Ok(())
}

pub(crate) fn export_preset(
    store: &Store,
    preset: &Preset,
    assets: &AssetCache,
    dest: &Path,
) -> Result<(), ExportError> {
    paths::require_safe_id(&preset.id).map_err(ExportError::InvalidData)?;

    let current = CURRENT_SCHEMA_VERSION;
    if preset.schema_version > current {
        return Err(ExportError::InvalidData(format!(
            "unsupported schema version {}",
            preset.schema_version
        )));
    }
    let mut preset = preset.clone();
    preset.schema_version = current;
    validate::validate_preset(&preset).map_err(|err| ExportError::InvalidData(err.to_string()))?;

    let target = validate_export_dest(dest)?;

    let manifest = preset_io::serialize_preset(&preset).map_err(ExportError::InvalidData)?;
    if manifest.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(ExportError::InvalidData("manifest too large".into()));
    }

    let mut prepared: Vec<(AssetId, Vec<u8>)> = Vec::new();
    for asset in preset_io::referenced_assets(&preset) {
        let bytes = asset_bytes_for_export(store, &preset.id, asset, assets)?;
        if bytes.len() as u64 > png_io::MAX_PNG_BYTES {
            return Err(ExportError::InvalidData(format!(
                "asset {} exceeds the PNG byte limit",
                asset.0
            )));
        }
        prepared.push((asset, bytes));
    }

    let (tmp, mut file) = atomic::create_temp(&target).map_err(ExportError::Io)?;
    let write_result = (|| -> std::io::Result<()> {
        write_container(&mut file, &manifest, &prepared)?;
        file.flush()?;
        file.sync_all()
    })();
    drop(file);

    if let Err(err) = write_result {
        atomic::abort_temp(&tmp);
        return Err(ExportError::Io(err));
    }
    if let Err(err) = atomic::commit_temp(&tmp, &target, false) {
        atomic::abort_temp(&tmp);
        return Err(ExportError::Io(err));
    }
    Ok(())
}

fn read_exact_or_eof<R: Read>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<bool> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => {
                if filled == 0 {
                    return Ok(false);
                }
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "truncated bundle section",
                ));
            }
            Ok(count) => filled += count,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(true)
}

fn map_bundle_io(err: std::io::Error) -> ImportError {
    if err.kind() == std::io::ErrorKind::UnexpectedEof {
        ImportError::InvalidData("truncated bundle".into())
    } else {
        ImportError::Io(err)
    }
}

fn read_container_bundle(path: &Path) -> Result<(Preset, BTreeMap<AssetId, Vec<u8>>), ImportError> {
    let file = File::open(path).map_err(ImportError::Io)?;
    let mut reader = BufReader::new(file);

    let mut magic = [0u8; 4];
    reader.read_exact(&mut magic).map_err(map_bundle_io)?;
    if magic != BUNDLE_MAGIC {
        return Err(ImportError::InvalidData(
            "not a Vibe Aim bundle (bad magic)".into(),
        ));
    }

    let mut format_version_bytes = [0u8; 2];
    reader
        .read_exact(&mut format_version_bytes)
        .map_err(map_bundle_io)?;
    let format_version = u16::from_le_bytes(format_version_bytes);
    if format_version > BUNDLE_FORMAT_VERSION {
        return Err(ImportError::UnsupportedVersion {
            found: u32::from(format_version),
            current: u32::from(BUNDLE_FORMAT_VERSION),
        });
    }
    if format_version == 0 {
        return Err(ImportError::InvalidData("bundle format version 0".into()));
    }

    let mut manifest_len_bytes = [0u8; 4];
    reader
        .read_exact(&mut manifest_len_bytes)
        .map_err(map_bundle_io)?;
    let manifest_len = u64::from(u32::from_le_bytes(manifest_len_bytes));
    if manifest_len > MAX_MANIFEST_BYTES {
        return Err(ImportError::InvalidData("bundle manifest too large".into()));
    }

    let mut manifest = vec![0u8; manifest_len as usize];
    reader.read_exact(&mut manifest).map_err(map_bundle_io)?;
    let preset = parse_preset_bytes(&manifest)?;
    let referenced = preset_io::referenced_assets(&preset);

    let mut assets = BTreeMap::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut count = 0usize;
    let mut total_bytes = 0u64;
    loop {
        let mut id_bytes = [0u8; 4];
        if !read_exact_or_eof(&mut reader, &mut id_bytes).map_err(map_bundle_io)? {
            break;
        }
        let asset_id = u32::from_le_bytes(id_bytes);

        let mut len_bytes = [0u8; 4];
        reader.read_exact(&mut len_bytes).map_err(map_bundle_io)?;
        let len = u64::from(u32::from_le_bytes(len_bytes));
        if len > png_io::MAX_PNG_BYTES {
            return Err(ImportError::PngTooLarge {
                width: 0,
                height: 0,
                bytes: len,
            });
        }
        total_bytes = total_bytes
            .checked_add(len)
            .ok_or_else(|| ImportError::InvalidData("bundle size overflow".into()))?;
        if total_bytes > MAX_BUNDLE_BYTES {
            return Err(ImportError::InvalidData("bundle is too large".into()));
        }

        if !seen.insert(asset_id) {
            return Err(ImportError::InvalidData(format!(
                "duplicate asset {asset_id} in bundle"
            )));
        }

        if referenced.contains(&AssetId(asset_id)) {
            let mut bytes = vec![0u8; len as usize];
            reader.read_exact(&mut bytes).map_err(map_bundle_io)?;
            assets.insert(AssetId(asset_id), bytes);
        } else {
            // Unreferenced payloads are skipped without allocating.
            let skipped = std::io::copy(&mut reader.by_ref().take(len), &mut std::io::sink())
                .map_err(map_bundle_io)?;
            if skipped != len {
                return Err(ImportError::InvalidData("truncated bundle".into()));
            }
        }

        count += 1;
        if count > MAX_BUNDLE_ASSETS {
            return Err(ImportError::InvalidData("too many assets in bundle".into()));
        }
    }

    Ok((preset, assets))
}

fn read_limited_file(path: &Path, max: u64) -> Result<Vec<u8>, ImportError> {
    let meta = std::fs::symlink_metadata(path).map_err(ImportError::Io)?;
    if !meta.file_type().is_file() {
        return Err(ImportError::InvalidData(
            "bundle manifest is not a regular file".into(),
        ));
    }
    if meta.len() > max {
        return Err(ImportError::InvalidData("bundle manifest too large".into()));
    }
    let file = File::open(path).map_err(ImportError::Io)?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(ImportError::Io)?;
    if bytes.len() as u64 > max {
        return Err(ImportError::InvalidData("bundle manifest too large".into()));
    }
    Ok(bytes)
}

fn read_dir_bundle(dir: &Path) -> Result<(Preset, BTreeMap<AssetId, Vec<u8>>), ImportError> {
    let manifest_path = if is_regular_file(&dir.join("manifest.json")) {
        dir.join("manifest.json")
    } else if is_regular_file(&dir.join("preset.json")) {
        dir.join("preset.json")
    } else {
        return Err(ImportError::InvalidData("bundle manifest not found".into()));
    };

    let manifest = read_limited_file(&manifest_path, MAX_MANIFEST_BYTES)?;
    let preset = parse_preset_bytes(&manifest)?;

    let assets_dir = dir.join("assets");
    let mut assets = BTreeMap::new();
    for asset in preset_io::referenced_assets(&preset) {
        let path = paths::asset_path(&assets_dir, asset);
        let bytes = png_io::read_asset_png(&path).map_err(|err| match err {
            ImportError::Io(io_err) if io_err.kind() == std::io::ErrorKind::NotFound => {
                ImportError::InvalidData(format!("missing asset {} in bundle", asset.0))
            }
            ImportError::InvalidPath => {
                ImportError::InvalidData(format!("missing asset {} in bundle", asset.0))
            }
            other => other,
        })?;
        assets.insert(asset, bytes);
    }
    Ok((preset, assets))
}

pub(crate) fn import_preset(store: &Store, src: &Path) -> Result<PresetId, ImportError> {
    let canonical = std::fs::canonicalize(src).map_err(|_| ImportError::InvalidPath)?;
    let meta = std::fs::metadata(&canonical).map_err(|_| ImportError::InvalidPath)?;

    let (mut preset, assets) = if meta.is_dir() {
        read_dir_bundle(&canonical)?
    } else if meta.is_file() {
        read_container_bundle(&canonical)?
    } else {
        return Err(ImportError::InvalidPath);
    };

    validate::validate_name(&preset.name)
        .map_err(|err| ImportError::InvalidData(err.to_string()))?;

    let new_id =
        preset_io::allocate_preset_id(store, &preset.name).map_err(StoreError::into_import)?;
    preset.id = new_id.clone();
    preset.schema_version = CURRENT_SCHEMA_VERSION;

    let new_dir = store.preset_dir(&new_id);
    let new_assets = store.preset_assets_dir(&new_id);

    let result = (|| -> Result<(), ImportError> {
        std::fs::create_dir_all(&new_assets).map_err(ImportError::Io)?;
        for asset in preset_io::referenced_assets(&preset) {
            let bytes = assets.get(&asset).ok_or_else(|| {
                ImportError::InvalidData(format!("missing asset {} in bundle", asset.0))
            })?;
            png_io::decode_png_bytes(bytes)?;
            let dest = paths::asset_path(&new_assets, asset);
            atomic::atomic_write_bytes(&dest, bytes, false).map_err(ImportError::Io)?;
        }
        let manifest = preset_io::serialize_preset(&preset).map_err(ImportError::InvalidData)?;
        atomic::atomic_write_bytes(&store.preset_json(&new_id), &manifest, false)
            .map_err(ImportError::Io)?;
        Ok(())
    })();

    if result.is_err() {
        let _ = std::fs::remove_dir_all(&new_dir);
    }
    result.map(|_| new_id)
}
