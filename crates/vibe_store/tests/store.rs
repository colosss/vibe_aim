//! Integration tests for `vibe_store`.
//!
//! These use only `std` for temporary directories because the crate has no
//! `tempfile` dev-dependency (and manifests must not change).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use vibe_core::ids::{AssetId, ElementId, PresetId};
use vibe_core::image::{AssetCache, DecodedImage};
use vibe_core::model::{
    Beam, CenterDot, CenterShape, EdgeMode, Element, ElementKind, ImageBeam, Preset, PresetSummary,
};
use vibe_core::schema::CURRENT_SCHEMA_VERSION;
use vibe_core::settings::AppSettings;
use vibe_core::units::{Rgba, Vec2};
use vibe_store::{ExportError, ImportError, LoadError, SaveError, Store, StoreError};

// ---------------------------------------------------------------------------
// Test harness
// ---------------------------------------------------------------------------

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "vibe_store_it_{}_{}_{}_{}",
            std::process::id(),
            nanos,
            counter,
            tag
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        TempDir { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn join(&self, child: impl AsRef<Path>) -> PathBuf {
        self.path.join(child)
    }

    fn store(&self) -> Store {
        Store::open(self.path.clone()).expect("open store")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(rgba).expect("png data");
        writer.finish().expect("png finish");
    }
    out
}

fn solid_png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let pixels = (width as usize) * (height as usize);
    let mut data = Vec::with_capacity(pixels * 4);
    for _ in 0..pixels {
        data.extend_from_slice(&color);
    }
    encode_png(width, height, &data)
}

fn base_preset(id: &str, name: &str) -> Preset {
    Preset {
        schema_version: CURRENT_SCHEMA_VERSION,
        id: PresetId(id.to_string()),
        name: name.to_string(),
        center: CenterDot {
            visible: true,
            shape: CenterShape::Ellipse,
            width_px: 4.0,
            height_px: 4.0,
            color: Rgba {
                r: 255,
                g: 0,
                b: 0,
                a: 255,
            },
            opacity: 1.0,
            stroke: None,
        },
        elements: Vec::new(),
        edge_mode: EdgeMode::AntiAliased,
    }
}

fn image_preset(id: &str, name: &str, asset: AssetId) -> Preset {
    let mut preset = base_preset(id, name);
    preset.elements.push(Element {
        id: ElementId(1),
        visible: true,
        kind: ElementKind::ImageBeam(ImageBeam {
            asset,
            size_px: Vec2 { x: 8.0, y: 8.0 },
            anchor_norm: Vec2 { x: 0.5, y: 0.5 },
            position_px: Vec2 { x: 0.0, y: 0.0 },
            rotation_deg: 0.0,
            opacity: 1.0,
        }),
    });
    preset
}

fn make_container(manifest: &[u8], assets: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"VAIM");
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
    out.extend_from_slice(manifest);
    for (id, bytes) in assets {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(bytes);
    }
    out
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

#[test]
fn settings_default_when_missing() {
    let dir = TempDir::new("settings_default");
    let store = dir.store();
    assert_eq!(store.load_settings().unwrap(), AppSettings::default());
}

#[test]
fn settings_round_trip() {
    let dir = TempDir::new("settings_roundtrip");
    let store = dir.store();

    let settings = AppSettings {
        last_preset: Some(PresetId("my-aim".into())),
        overlay_visible: false,
        ..AppSettings::default()
    };

    store.save_settings(&settings).unwrap();
    assert!(dir.join("settings.json").is_file());
    assert_eq!(store.load_settings().unwrap(), settings);
}

#[test]
fn corrupt_settings_are_not_overwritten() {
    let dir = TempDir::new("settings_corrupt");
    let store = dir.store();
    let path = dir.join("settings.json");
    let raw = b"{ this is not json";
    fs::write(&path, raw).unwrap();

    assert!(matches!(
        store.load_settings(),
        Err(LoadError::InvalidData(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), raw);
}

#[test]
fn unsupported_settings_version_keeps_file() {
    let dir = TempDir::new("settings_version");
    let store = dir.store();
    let path = dir.join("settings.json");
    let raw = br#"{"schema_version": 999}"#;
    fs::write(&path, raw).unwrap();

    match store.load_settings() {
        Err(LoadError::UnsupportedVersion { found, current }) => {
            assert_eq!(found, 999);
            assert_eq!(current, CURRENT_SCHEMA_VERSION);
        }
        other => panic!("expected UnsupportedVersion, got {other:?}"),
    }
    assert_eq!(fs::read(&path).unwrap(), raw);
}

#[test]
fn settings_save_rejects_newer_and_invalid() {
    let dir = TempDir::new("settings_save_reject");
    let store = dir.store();

    let newer = AppSettings {
        schema_version: CURRENT_SCHEMA_VERSION + 1,
        ..AppSettings::default()
    };
    assert!(matches!(
        store.save_settings(&newer),
        Err(SaveError::UnsupportedVersion { .. })
    ));

    let mut invalid = AppSettings::default();
    invalid.hotkeys.open_editor.vk = 0;
    assert!(matches!(
        store.save_settings(&invalid),
        Err(SaveError::InvalidData(_))
    ));
    assert!(!dir.join("settings.json").exists());
}

// ---------------------------------------------------------------------------
// Presets
// ---------------------------------------------------------------------------

#[test]
fn preset_round_trip_and_listing() {
    let dir = TempDir::new("preset_roundtrip");
    let store = dir.store();

    let id = store.allocate_preset_id("My Aim").unwrap();
    assert_eq!(id.0, "my-aim");

    let preset = base_preset(&id.0, "My Aim");
    store.save_preset(&preset).unwrap();

    let loaded = store.load_preset(&id).unwrap();
    assert_eq!(loaded.preset, preset);
    assert!(loaded.assets.is_empty());
    assert_eq!(
        store.list_presets().unwrap(),
        vec![PresetSummary {
            id: id.clone(),
            name: "My Aim".into()
        }]
    );
}

#[test]
fn preset_id_collisions_get_suffixes() {
    let dir = TempDir::new("preset_collision");
    let store = dir.store();

    let first = store.allocate_preset_id("Aim").unwrap();
    assert_eq!(first.0, "aim");
    store.save_preset(&base_preset(&first.0, "Aim")).unwrap();

    let second = store.allocate_preset_id("Aim").unwrap();
    assert_eq!(second.0, "aim-2");
}

#[test]
fn unsafe_ids_are_rejected() {
    let dir = TempDir::new("preset_unsafe");
    let store = dir.store();

    let bad = PresetId("../evil".into());
    assert!(matches!(
        store.load_preset(&bad),
        Err(LoadError::InvalidData(_))
    ));
    assert!(matches!(
        store.save_preset(&base_preset("../evil", "Evil")),
        Err(SaveError::InvalidData(_))
    ));
    assert!(matches!(
        store.delete_preset(&bad),
        Err(StoreError::InvalidData(_))
    ));

    let generated = store.allocate_preset_id("../../evil").unwrap();
    assert!(generated
        .0
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    assert!(!generated.0.contains(".."));
}

#[test]
fn corrupt_preset_is_not_overwritten() {
    let dir = TempDir::new("preset_corrupt");
    let store = dir.store();
    let id = store.allocate_preset_id("Corrupt").unwrap();
    store.save_preset(&base_preset(&id.0, "Corrupt")).unwrap();

    let path = dir.join("presets").join(&id.0).join("preset.json");
    fs::write(&path, b"garbage").unwrap();

    assert!(matches!(
        store.load_preset(&id),
        Err(LoadError::InvalidData(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), b"garbage");
}

#[test]
fn unsupported_preset_version_keeps_file() {
    let dir = TempDir::new("preset_version");
    let store = dir.store();
    let id = store.allocate_preset_id("Future").unwrap();
    let path = dir.join("presets").join(&id.0).join("preset.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let raw = br#"{"schema_version": 999}"#;
    fs::write(&path, raw).unwrap();

    match store.load_preset(&id) {
        Err(LoadError::UnsupportedVersion { found, current }) => {
            assert_eq!(found, 999);
            assert_eq!(current, CURRENT_SCHEMA_VERSION);
        }
        other => panic!("expected UnsupportedVersion, got {other:?}"),
    }
    assert_eq!(fs::read(&path).unwrap(), raw);
}

#[test]
fn save_reports_missing_asset() {
    let dir = TempDir::new("preset_missing_asset");
    let store = dir.store();
    let id = store.allocate_preset_id("Missing").unwrap();
    let preset = image_preset(&id.0, "Missing", AssetId(7));

    match store.save_preset(&preset) {
        Err(SaveError::MissingAsset(asset)) => assert_eq!(asset, AssetId(7)),
        other => panic!("expected MissingAsset, got {other:?}"),
    }
    assert!(!dir.join("presets").join(&id.0).join("preset.json").exists());
}

// ---------------------------------------------------------------------------
// PNG assets
// ---------------------------------------------------------------------------

#[test]
fn png_import_save_and_load() {
    let dir = TempDir::new("png_roundtrip");
    let store = dir.store();
    let id = store.allocate_preset_id("With Asset").unwrap();

    let png = solid_png(2, 2, [10, 20, 30, 255]);
    let (asset, image) = store.import_png(&id, &png).unwrap();
    assert_eq!((image.width, image.height), (2, 2));
    assert_eq!(&image.rgba[0..4], &[10, 20, 30, 255]);

    let preset = image_preset(&id.0, "With Asset", asset);
    store.save_preset(&preset).unwrap();

    let loaded = store.load_preset(&id).unwrap();
    let stored = loaded.assets.get(asset).expect("asset present");
    assert_eq!((stored.width, stored.height), (2, 2));

    let asset_path = dir
        .join("presets")
        .join(&id.0)
        .join("assets")
        .join(format!("{}.png", asset.0));
    assert!(asset_path.is_file());
    assert!(!dir.join("drafts").join(&id.0).exists());
}

#[test]
fn replace_png_updates_bytes_and_keeps_asset_id() {
    let dir = TempDir::new("png_replace");
    let store = dir.store();
    let id = store.allocate_preset_id("Replace").unwrap();

    let (asset, _) = store
        .import_png(&id, &solid_png(2, 2, [1, 1, 1, 255]))
        .unwrap();
    let preset = image_preset(&id.0, "Replace", asset);
    store.save_preset(&preset).unwrap();

    let replaced = store
        .replace_png(&id, asset, &solid_png(3, 1, [2, 2, 2, 255]))
        .unwrap();
    assert_eq!(replaced.width, 3);

    store.save_preset(&preset).unwrap();
    let loaded = store.load_preset(&id).unwrap();
    assert_eq!(loaded.assets.get(asset).unwrap().width, 3);
}

#[test]
fn discard_draft_removes_staging() {
    let dir = TempDir::new("png_discard");
    let store = dir.store();
    let id = store.allocate_preset_id("Draft").unwrap();

    store
        .import_png(&id, &solid_png(1, 1, [0, 0, 0, 255]))
        .unwrap();
    let draft = dir.join("drafts").join(&id.0);
    assert!(draft.exists());

    store.discard_draft(&id).unwrap();
    assert!(!draft.exists());
}

#[test]
fn png_dimension_limit_is_checked_before_decode() {
    let dir = TempDir::new("png_limits");
    let store = dir.store();
    let id = store.allocate_preset_id("Big").unwrap();

    let png = solid_png(4097, 1, [0, 0, 0, 0]);
    match store.import_png(&id, &png) {
        Err(ImportError::PngTooLarge { width, height, .. }) => {
            assert_eq!(width, 4097);
            assert_eq!(height, 1);
        }
        other => panic!("expected PngTooLarge, got {other:?}"),
    }
}

#[test]
fn import_from_path_validates_path() {
    let dir = TempDir::new("png_paths");
    let store = dir.store();
    let id = store.allocate_preset_id("Paths").unwrap();

    let missing = dir.join("missing.png");
    assert!(matches!(
        store.import_png_from_path(&id, &missing),
        Err(ImportError::InvalidPath)
    ));

    let subdir = dir.join("subdir");
    fs::create_dir_all(&subdir).unwrap();
    assert!(matches!(
        store.import_png_from_path(&id, &subdir),
        Err(ImportError::InvalidPath)
    ));

    let ok = dir.join("ok.png");
    fs::write(&ok, solid_png(1, 1, [3, 4, 5, 255])).unwrap();
    let (_, image) = store.import_png_from_path(&id, &ok).unwrap();
    assert_eq!(image.width, 1);
}

// ---------------------------------------------------------------------------
// Save-as / duplicate / rename / delete
// ---------------------------------------------------------------------------

#[test]
fn save_as_duplicate_rename_delete() {
    let dir = TempDir::new("preset_ops");
    let store = dir.store();
    let id = store.allocate_preset_id("Original").unwrap();

    let (asset, _) = store
        .import_png(&id, &solid_png(2, 2, [9, 9, 9, 255]))
        .unwrap();
    let preset = image_preset(&id.0, "Original", asset);
    store.save_preset(&preset).unwrap();

    let copy_id = store.save_preset_as(&preset, "Copy Name").unwrap();
    assert_eq!(copy_id.0, "copy-name");
    let copy = store.load_preset(&copy_id).unwrap();
    assert_eq!(copy.preset.name, "Copy Name");
    assert!(copy.assets.get(asset).is_some());
    assert_eq!(store.load_preset(&id).unwrap().preset.name, "Original");

    let duplicate_id = store.duplicate_preset(&id, "Duplicated").unwrap();
    let duplicate = store.load_preset(&duplicate_id).unwrap();
    assert!(duplicate.assets.get(asset).is_some());

    store.rename_preset(&duplicate_id, "Renamed").unwrap();
    let renamed = store.load_preset(&duplicate_id).unwrap();
    assert_eq!(renamed.preset.name, "Renamed");
    assert_eq!(renamed.preset.id, duplicate_id);

    store.delete_preset(&duplicate_id).unwrap();
    assert!(matches!(
        store.load_preset(&duplicate_id),
        Err(LoadError::NotFound)
    ));
}

// ---------------------------------------------------------------------------
// Bundles
// ---------------------------------------------------------------------------

#[test]
fn bundle_export_import_is_self_contained() {
    let dir = TempDir::new("bundle_source");
    let store = dir.store();
    let id = store.allocate_preset_id("Export").unwrap();
    let (asset, _) = store
        .import_png(&id, &solid_png(4, 4, [5, 6, 7, 255]))
        .unwrap();
    let preset = image_preset(&id.0, "Export", asset);
    store.save_preset(&preset).unwrap();

    let loaded = store.load_preset(&id).unwrap();
    let dest = dir.join("export.vaim");
    store
        .export_preset(&loaded.preset, &loaded.assets, &dest)
        .unwrap();
    assert!(dest.is_file());

    // Import into a clean store; the original PNG directory is not used.
    let other = TempDir::new("bundle_target");
    let target = other.store();
    let imported_id = target.import_preset(&dest).unwrap();
    let imported = target.load_preset(&imported_id).unwrap();
    assert_eq!(imported.preset.name, "Export");
    let image = imported.assets.get(asset).expect("asset present");
    assert_eq!((image.width, image.height), (4, 4));
    assert_eq!(&image.rgba[0..4], &[5, 6, 7, 255]);
}

#[test]
fn bundle_export_works_for_cache_only_assets() {
    let dir = TempDir::new("bundle_cache");
    let store = dir.store();

    let image = Arc::new(DecodedImage {
        width: 1,
        height: 1,
        rgba: vec![9, 8, 7, 255],
    });
    let mut cache = AssetCache::new();
    cache.insert(AssetId(5), image);

    let preset = image_preset("cache-only", "Cache Only", AssetId(5));
    let dest = dir.join("cache.vaim");
    store.export_preset(&preset, &cache, &dest).unwrap();

    let other = TempDir::new("bundle_cache_target");
    let target = other.store();
    let imported_id = target.import_preset(&dest).unwrap();
    let imported = target.load_preset(&imported_id).unwrap();
    let stored = imported.assets.get(AssetId(5)).expect("asset present");
    assert_eq!(stored.rgba, vec![9, 8, 7, 255]);
}

#[test]
fn bundle_import_ignores_manifest_id_and_stays_inside_root() {
    let dir = TempDir::new("bundle_traversal");
    let store = dir.store();

    let evil = base_preset("../../evil", "Evil");
    let manifest = serde_json::to_vec(&evil).unwrap();
    let container = make_container(&manifest, &[]);
    let path = dir.join("evil.vaim");
    fs::write(&path, container).unwrap();

    let new_id = store.import_preset(&path).unwrap();
    assert_eq!(new_id.0, "evil");
    assert!(dir
        .join("presets")
        .join(&new_id.0)
        .join("preset.json")
        .is_file());
}

#[test]
fn bundle_rejects_bad_magic_and_future_version() {
    let dir = TempDir::new("bundle_bad");
    let store = dir.store();

    let bad = dir.join("bad.vaim");
    fs::write(&bad, b"NOPE not a bundle").unwrap();
    assert!(matches!(
        store.import_preset(&bad),
        Err(ImportError::InvalidData(_))
    ));

    let future = dir.join("future.vaim");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"VAIM");
    bytes.extend_from_slice(&2u16.to_le_bytes());
    fs::write(&future, bytes).unwrap();
    match store.import_preset(&future) {
        Err(ImportError::UnsupportedVersion { found, current }) => {
            assert_eq!(found, 2);
            assert_eq!(current, 1);
        }
        other => panic!("expected UnsupportedVersion, got {other:?}"),
    }
}

#[test]
fn bundle_import_rejects_missing_path_and_directory_export() {
    let dir = TempDir::new("bundle_paths");
    let store = dir.store();

    assert!(matches!(
        store.import_preset(&dir.join("nope.vaim")),
        Err(ImportError::InvalidPath)
    ));

    let out_dir = dir.join("outdir");
    fs::create_dir_all(&out_dir).unwrap();
    let cache = AssetCache::new();
    assert!(matches!(
        store.export_preset(&base_preset("x", "X"), &cache, &out_dir),
        Err(ExportError::InvalidPath)
    ));
}

#[test]
fn directory_bundle_import() {
    let bundle = TempDir::new("bundle_dir");
    let preset = image_preset("dir-bundle", "Dir Bundle", AssetId(3));
    fs::write(
        bundle.join("manifest.json"),
        serde_json::to_vec(&preset).unwrap(),
    )
    .unwrap();
    fs::create_dir_all(bundle.join("assets")).unwrap();
    fs::write(
        bundle.join("assets").join("3.png"),
        solid_png(2, 3, [1, 2, 3, 255]),
    )
    .unwrap();

    let dir = TempDir::new("bundle_dir_target");
    let store = dir.store();
    let new_id = store.import_preset(bundle.path()).unwrap();
    let loaded = store.load_preset(&new_id).unwrap();
    let image = loaded.assets.get(AssetId(3)).expect("asset present");
    assert_eq!((image.width, image.height), (2, 3));
}

// ---------------------------------------------------------------------------
// Startup hygiene
// ---------------------------------------------------------------------------

#[test]
fn cleanup_after_startup_removes_orphaned_temp_files() {
    let dir = TempDir::new("temp_cleanup");
    let nested = dir.join("presets").join("x");
    fs::create_dir_all(&nested).unwrap();
    let stale = nested.join(".tmp-stale");
    fs::write(&stale, b"stale").unwrap();

    let store = dir.store();
    assert!(stale.exists(), "open must not delete in-flight files");
    store.cleanup_after_startup().unwrap();
    assert!(!stale.exists());
}

#[test]
fn open_is_non_destructive_for_a_second_instance() {
    let dir = TempDir::new("open_nondestructive");
    fs::create_dir_all(dir.join("presets")).unwrap();
    fs::create_dir_all(dir.join("drafts").join("orphan").join("assets")).unwrap();
    fs::write(
        dir.join("drafts")
            .join("orphan")
            .join("assets")
            .join("0.png"),
        solid_png(1, 1, [1, 1, 1, 255]),
    )
    .unwrap();
    let stale = dir.join("presets").join(".tmp-stale");
    fs::write(&stale, b"stale").unwrap();
    let abandoned = dir.join("presets").join(".new-x");
    fs::create_dir_all(&abandoned).unwrap();
    let previous = dir.join("presets").join(".old-y");
    fs::create_dir_all(&previous).unwrap();

    // Opening (as a would-be second instance) must not touch any of these.
    let store = dir.store();
    assert!(dir.join("drafts").join("orphan").exists());
    assert!(stale.exists());
    assert!(abandoned.exists());
    assert!(previous.exists());

    // The primary instance runs cleanup once it owns the store.
    store.cleanup_after_startup().unwrap();
    assert!(!dir.join("drafts").join("orphan").exists());
    assert!(!stale.exists());
    assert!(!abandoned.exists());
    // `.old-y` with no live `y` is a rollback: `y` is restored.
    assert!(!previous.exists());
    assert!(dir.join("presets").join("y").exists());
}

// ---------------------------------------------------------------------------
// Data-safety findings
// ---------------------------------------------------------------------------

#[test]
fn oversized_settings_are_rejected_before_deserialize() {
    let dir = TempDir::new("settings_oversize");
    let store = dir.store();
    let path = dir.join("settings.json");

    // Valid JSON padded with trailing whitespace to exceed the size cap. Without
    // the limit this document would deserialize successfully.
    let mut bytes = serde_json::to_vec(&AppSettings::default()).unwrap();
    bytes.resize(2 * 1024 * 1024, b' ');
    fs::write(&path, &bytes).unwrap();

    assert!(matches!(
        store.load_settings(),
        Err(LoadError::InvalidData(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn oversized_preset_is_rejected_before_deserialize() {
    let dir = TempDir::new("preset_oversize");
    let store = dir.store();
    let id = store.allocate_preset_id("Oversize").unwrap();
    store.save_preset(&base_preset(&id.0, "Oversize")).unwrap();

    let path = dir.join("presets").join(&id.0).join("preset.json");
    let mut bytes = fs::read(&path).unwrap();
    bytes.resize(5 * 1024 * 1024, b' ');
    fs::write(&path, &bytes).unwrap();

    assert!(matches!(
        store.load_preset(&id),
        Err(LoadError::InvalidData(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn duplicate_element_ids_are_rejected_on_save_and_load() {
    let dir = TempDir::new("preset_dup_element");
    let store = dir.store();

    let id = store.allocate_preset_id("Dup").unwrap();
    let mut preset = image_preset(&id.0, "Dup", AssetId(1));
    preset.elements.push(preset.elements[0].clone());
    assert!(matches!(
        store.save_preset(&preset),
        Err(SaveError::InvalidData(_))
    ));
    assert!(!dir.join("presets").join(&id.0).join("preset.json").exists());

    // A hand-written file with duplicate ids is rejected on load as well.
    let mut loaded = image_preset("dup-load", "Dup Load", AssetId(1));
    loaded.elements.push(loaded.elements[0].clone());
    let loaded_dir = dir.join("presets").join("dup-load");
    fs::create_dir_all(&loaded_dir).unwrap();
    fs::write(
        loaded_dir.join("preset.json"),
        serde_json::to_vec(&loaded).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        store.load_preset(&PresetId("dup-load".into())),
        Err(LoadError::InvalidData(_))
    ));
}

#[test]
fn save_preset_rejects_out_of_range_beam() {
    let dir = TempDir::new("preset_core_validation");
    let store = dir.store();
    let id = store.allocate_preset_id("Range").unwrap();

    let mut preset = base_preset(&id.0, "Range");
    preset.elements.push(Element {
        id: ElementId(1),
        visible: true,
        kind: ElementKind::Beam(Beam {
            length_px: 9000.0, // core limit is 4096
            thickness_px: 2.0,
            color: Rgba {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
            opacity: 1.0,
            stroke: None,
            angle_deg: 0.0,
            distance_px: 10.0,
            rotation_deg: 0.0,
            corner_radius_px: 0.0,
        }),
    });

    assert!(matches!(
        store.save_preset(&preset),
        Err(SaveError::InvalidData(_))
    ));
}

#[test]
fn settings_reject_duplicate_hotkeys() {
    let dir = TempDir::new("settings_dup_hotkeys");
    let store = dir.store();

    let mut settings = AppSettings::default();
    settings.hotkeys.toggle_overlay = settings.hotkeys.open_editor;
    assert!(matches!(
        store.save_settings(&settings),
        Err(SaveError::InvalidData(_))
    ));
    assert!(!dir.join("settings.json").exists());
}

#[test]
fn save_preset_enforces_max_presets() {
    let dir = TempDir::new("preset_max");
    let store = dir.store();

    let presets_dir = dir.join("presets");
    for index in 0..512 {
        fs::create_dir_all(presets_dir.join(format!("p{index}"))).unwrap();
    }

    match store.save_preset(&base_preset("overflow", "Overflow")) {
        Err(SaveError::PresetIdExhausted) => {}
        other => panic!("expected PresetIdExhausted, got {other:?}"),
    }
    assert!(!presets_dir.join("overflow").exists());
}

#[test]
fn cleanup_after_startup_cleans_orphan_drafts_but_keeps_drafts_for_saved_presets() {
    let dir = TempDir::new("draft_cleanup");
    let store = dir.store();

    let saved = store.allocate_preset_id("Saved").unwrap();
    store.save_preset(&base_preset(&saved.0, "Saved")).unwrap();
    // A draft that still belongs to a saved preset (pending asset edits).
    store
        .import_png(&saved, &solid_png(1, 1, [1, 1, 1, 255]))
        .unwrap();

    // An orphan draft with no matching saved preset.
    let orphan = dir.join("drafts").join("orphan");
    fs::create_dir_all(orphan.join("assets")).unwrap();
    fs::write(
        orphan.join("assets").join("0.png"),
        solid_png(1, 1, [2, 2, 2, 255]),
    )
    .unwrap();

    let reopened = dir.store();
    reopened.cleanup_after_startup().unwrap();
    assert!(
        !orphan.exists(),
        "orphan draft should be removed by cleanup_after_startup"
    );
    assert!(
        dir.join("drafts").join(&saved.0).exists(),
        "draft for a saved preset should be kept"
    );
}

#[test]
fn recovery_rolls_back_interrupted_swap() {
    let dir = TempDir::new("recovery_rollback");
    let store = dir.store();
    let id = store.allocate_preset_id("Recover").unwrap();

    let v1 = solid_png(2, 2, [10, 20, 30, 255]);
    let (asset, _) = store.import_png(&id, &v1).unwrap();
    let preset = image_preset(&id.0, "Recover", asset);
    store.save_preset(&preset).unwrap();

    let preset_dir = dir.join("presets").join(&id.0);
    let old_dir = dir.join("presets").join(format!(".old-{}", id.0));
    let new_dir = dir.join("presets").join(format!(".new-{}", id.0));

    // Simulate a crash after the previous directory was moved aside but before
    // the new directory was swapped in. The new directory holds uncommitted
    // (newer) asset bytes that must be discarded on rollback.
    fs::rename(&preset_dir, &old_dir).unwrap();
    let v2 = solid_png(2, 2, [200, 100, 50, 255]);
    fs::create_dir_all(new_dir.join("assets")).unwrap();
    fs::write(new_dir.join("assets").join(format!("{}.png", asset.0)), &v2).unwrap();
    fs::write(new_dir.join("preset.json"), b"{\"schema_version\":1}").unwrap();

    let reopened = dir.store();
    reopened.cleanup_after_startup().unwrap();

    assert!(!old_dir.exists());
    assert!(!new_dir.exists());
    let loaded = reopened.load_preset(&id).unwrap();
    assert_eq!(loaded.preset.name, "Recover");
    assert_eq!(
        fs::read(preset_dir.join("assets").join(format!("{}.png", asset.0))).unwrap(),
        v1,
        "rollback must restore the previous asset bytes"
    );
}

#[test]
fn recovery_keeps_committed_swap() {
    let dir = TempDir::new("recovery_commit");
    let store = dir.store();
    let id = store.allocate_preset_id("Commit").unwrap();

    let v1 = solid_png(2, 2, [10, 20, 30, 255]);
    let (asset, _) = store.import_png(&id, &v1).unwrap();
    let preset = image_preset(&id.0, "Commit", asset);
    store.save_preset(&preset).unwrap();

    let preset_dir = dir.join("presets").join(&id.0);
    let old_dir = dir.join("presets").join(format!(".old-{}", id.0));
    let new_dir = dir.join("presets").join(format!(".new-{}", id.0));

    // Simulate a crash after the new directory was swapped in but before the
    // previous directory was deleted: the new data is authoritative.
    fs::rename(&preset_dir, &old_dir).unwrap();
    let v2 = solid_png(2, 2, [200, 100, 50, 255]);
    let mut updated = preset.clone();
    updated.name = "Committed".into();
    fs::create_dir_all(new_dir.join("assets")).unwrap();
    fs::write(new_dir.join("assets").join(format!("{}.png", asset.0)), &v2).unwrap();
    fs::write(
        new_dir.join("preset.json"),
        serde_json::to_vec(&updated).unwrap(),
    )
    .unwrap();
    fs::rename(&new_dir, &preset_dir).unwrap();

    let reopened = dir.store();
    reopened.cleanup_after_startup().unwrap();

    assert!(!old_dir.exists());
    let loaded = reopened.load_preset(&id).unwrap();
    assert_eq!(loaded.preset.name, "Committed");
    assert_eq!(
        fs::read(preset_dir.join("assets").join(format!("{}.png", asset.0))).unwrap(),
        v2
    );
}

#[test]
fn recovery_discards_abandoned_new_dir() {
    let dir = TempDir::new("recovery_abandoned");
    let store = dir.store();
    let id = store.allocate_preset_id("Abandoned").unwrap();
    store.save_preset(&base_preset(&id.0, "Abandoned")).unwrap();

    let new_dir = dir.join("presets").join(format!(".new-{}", id.0));
    fs::create_dir_all(new_dir.join("assets")).unwrap();
    fs::write(new_dir.join("preset.json"), b"garbage").unwrap();

    let reopened = dir.store();
    reopened.cleanup_after_startup().unwrap();

    assert!(!new_dir.exists());
    let loaded = reopened.load_preset(&id).unwrap();
    assert_eq!(loaded.preset.name, "Abandoned");
}

#[test]
fn save_preset_preserves_unreferenced_asset_files() {
    let dir = TempDir::new("preserve_assets");
    let store = dir.store();
    let id = store.allocate_preset_id("Preserve").unwrap();

    let (asset, _) = store
        .import_png(&id, &solid_png(1, 1, [1, 1, 1, 255]))
        .unwrap();
    let preset = image_preset(&id.0, "Preserve", asset);
    store.save_preset(&preset).unwrap();

    // A prior asset file that the preset no longer references must survive the
    // directory swap, so a save never silently discards existing data.
    let stray = dir
        .join("presets")
        .join(&id.0)
        .join("assets")
        .join("99.png");
    let stray_bytes = solid_png(1, 1, [9, 9, 9, 255]);
    fs::write(&stray, &stray_bytes).unwrap();

    store.save_preset(&preset).unwrap();
    assert!(stray.is_file());
    assert_eq!(fs::read(&stray).unwrap(), stray_bytes);
}
