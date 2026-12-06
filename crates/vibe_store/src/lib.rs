//! Local persistence contract for Vibe Aim.
//!
//! The store knows nothing about Windows: its root directory is injected by
//! `vibe_app`. It owns the on-disk layout, schema versions, atomic writes, PNG
//! asset staging, and self-contained preset bundles described in
//! `ARCHITECTURE.md` §5.4.
//!
//! User data is never trusted as a path component: preset ids must be safe ASCII
//! slugs, asset files are addressed by numeric id, and every failure is a typed
//! error rather than a panic.

mod atomic;
mod bundle;
mod error;
mod json_io;
mod paths;
mod png_io;
mod png_ops;
mod preset_io;
mod settings_io;
mod validate;
mod version;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use vibe_core::ids::{AssetId, PresetId};
use vibe_core::image::{AssetCache, SharedImage};
use vibe_core::model::{Preset, PresetSummary};
use vibe_core::settings::AppSettings;

pub use error::{ExportError, ImportError, LoadError, SaveError, StoreError};

/// A loaded preset together with its decoded assets.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedPreset {
    pub preset: Preset,
    pub assets: Arc<AssetCache>,
}

/// File-backed preset/settings store rooted at an injected directory.
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// Opens (and creates if needed) the store layout under `root`.
    ///
    /// This is deliberately non-destructive: it never deletes temporary files,
    /// draft directories, or interrupted-save artifacts. Destructive maintenance
    /// is deferred to [`Store::cleanup_after_startup`] so a second instance that
    /// merely opens the store cannot clobber a primary instance's in-flight
    /// files. Call `cleanup_after_startup` once single-instance ownership is
    /// confirmed and before loading settings or presets.
    pub fn open(root: PathBuf) -> Result<Store, StoreError> {
        match std::fs::metadata(&root) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(StoreError::InvalidData(
                    "store root is not a directory".into(),
                ))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir_all(&root).map_err(StoreError::Io)?;
            }
            Err(err) => return Err(StoreError::Io(err)),
        }

        std::fs::create_dir_all(root.join("presets")).map_err(StoreError::Io)?;
        std::fs::create_dir_all(root.join("drafts")).map_err(StoreError::Io)?;

        Ok(Store { root })
    }

    /// Performs destructive startup maintenance.
    ///
    /// - Recovers presets left mid-swap by a hard crash: an interrupted save is
    ///   rolled back to the previous working directory, a completed swap is
    ///   finalized. This is what preserves the prior preset across a crash
    ///   between asset replacement and `preset.json` replacement.
    /// - Removes orphaned draft directories (no matching saved preset).
    /// - Deletes stale `.tmp-*` files from a crashed write.
    ///
    /// Call only after the process has confirmed it is the single running
    /// instance (for example, after acquiring the single-instance lock) and
    /// before loading settings or presets. Opening the store does not clean up,
    /// so a second instance cannot delete a primary instance's in-flight files.
    pub fn cleanup_after_startup(&self) -> Result<(), StoreError> {
        preset_io::recover_pending_swaps(self)?;
        preset_io::cleanup_orphan_drafts(self);
        atomic::cleanup_temp_files(&self.root);
        Ok(())
    }

    pub fn load_settings(&self) -> Result<AppSettings, LoadError> {
        settings_io::load(self)
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<(), SaveError> {
        settings_io::save(self, settings)
    }

    pub fn list_presets(&self) -> Result<Vec<PresetSummary>, StoreError> {
        preset_io::list_presets(self)
    }

    pub fn load_preset(&self, id: &PresetId) -> Result<LoadedPreset, LoadError> {
        preset_io::load_preset(self, id)
    }

    pub fn allocate_preset_id(&self, name: &str) -> Result<PresetId, StoreError> {
        preset_io::allocate_preset_id(self, name)
    }

    pub fn save_preset(&self, preset: &Preset) -> Result<(), SaveError> {
        preset_io::save_preset(self, preset)
    }

    pub fn save_preset_as(&self, preset: &Preset, new_name: &str) -> Result<PresetId, SaveError> {
        preset_io::save_preset_as(self, preset, new_name)
    }

    pub fn rename_preset(&self, id: &PresetId, new_name: &str) -> Result<(), SaveError> {
        preset_io::rename_preset(self, id, new_name)
    }

    pub fn delete_preset(&self, id: &PresetId) -> Result<(), StoreError> {
        preset_io::delete_preset(self, id)
    }

    pub fn duplicate_preset(&self, id: &PresetId, new_name: &str) -> Result<PresetId, StoreError> {
        preset_io::duplicate_preset(self, id, new_name)
    }

    pub fn import_png_from_path(
        &self,
        id: &PresetId,
        src: &Path,
    ) -> Result<(AssetId, SharedImage), ImportError> {
        png_ops::import_png_from_path(self, id, src)
    }

    pub fn replace_png_from_path(
        &self,
        id: &PresetId,
        asset: AssetId,
        src: &Path,
    ) -> Result<SharedImage, ImportError> {
        png_ops::replace_png_from_path(self, id, asset, src)
    }

    pub fn import_png(
        &self,
        id: &PresetId,
        bytes: &[u8],
    ) -> Result<(AssetId, SharedImage), ImportError> {
        png_ops::import_png(self, id, bytes)
    }

    pub fn replace_png(
        &self,
        id: &PresetId,
        asset: AssetId,
        bytes: &[u8],
    ) -> Result<SharedImage, ImportError> {
        png_ops::replace_png(self, id, asset, bytes)
    }

    pub fn discard_draft(&self, id: &PresetId) -> Result<(), StoreError> {
        preset_io::discard_draft(self, id)
    }

    pub fn export_preset(
        &self,
        preset: &Preset,
        assets: &AssetCache,
        dest: &Path,
    ) -> Result<(), ExportError> {
        bundle::export_preset(self, preset, assets, dest)
    }

    pub fn import_preset(&self, src: &Path) -> Result<PresetId, ImportError> {
        bundle::import_preset(self, src)
    }

    pub(crate) fn settings_path(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    pub(crate) fn presets_dir(&self) -> PathBuf {
        self.root.join("presets")
    }

    pub(crate) fn drafts_dir(&self) -> PathBuf {
        self.root.join("drafts")
    }

    pub(crate) fn preset_dir(&self, id: &PresetId) -> PathBuf {
        self.presets_dir().join(&id.0)
    }

    pub(crate) fn preset_json(&self, id: &PresetId) -> PathBuf {
        self.preset_dir(id).join("preset.json")
    }

    pub(crate) fn preset_assets_dir(&self, id: &PresetId) -> PathBuf {
        self.preset_dir(id).join("assets")
    }

    pub(crate) fn draft_dir(&self, id: &PresetId) -> PathBuf {
        self.drafts_dir().join(&id.0)
    }

    pub(crate) fn draft_assets_dir(&self, id: &PresetId) -> PathBuf {
        self.draft_dir(id).join("assets")
    }
}
