//! Settings persistence.

use std::io::ErrorKind;

use vibe_core::schema::CURRENT_SCHEMA_VERSION;
use vibe_core::settings::AppSettings;

use crate::error::{LoadError, SaveError};
use crate::{atomic, json_io, validate, version, Store};

pub(crate) fn load(store: &Store) -> Result<AppSettings, LoadError> {
    let path = store.settings_path();
    let bytes = match json_io::read_json_limited(&path, json_io::MAX_SETTINGS_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(AppSettings::default()),
        Err(err) if err.kind() == ErrorKind::InvalidData => {
            return Err(LoadError::InvalidData(err.to_string()))
        }
        Err(err) => return Err(LoadError::Io(err)),
    };

    let found = version::probe_schema_version(&bytes).map_err(LoadError::InvalidData)?;
    let current = CURRENT_SCHEMA_VERSION;
    if found > current {
        return Err(LoadError::UnsupportedVersion { found, current });
    }

    let mut settings: AppSettings = serde_json::from_slice(&bytes)
        .map_err(|err| LoadError::InvalidData(format!("settings JSON: {err}")))?;
    if found < current {
        // No structural change between the known versions; adopt the current tag.
        settings.schema_version = current;
    }
    validate::validate_settings(&settings)
        .map_err(|err| LoadError::InvalidData(err.to_string()))?;
    Ok(settings)
}

pub(crate) fn save(store: &Store, settings: &AppSettings) -> Result<(), SaveError> {
    let current = CURRENT_SCHEMA_VERSION;
    if settings.schema_version > current {
        return Err(SaveError::UnsupportedVersion {
            found: settings.schema_version,
            current,
        });
    }

    let mut upgraded = settings.clone();
    upgraded.schema_version = current;
    validate::validate_settings(&upgraded)
        .map_err(|err| SaveError::InvalidData(err.to_string()))?;

    let bytes = serde_json::to_vec_pretty(&upgraded)
        .map_err(|err| SaveError::InvalidData(format!("settings serialize: {err}")))?;
    let round_trip: AppSettings = serde_json::from_slice(&bytes)
        .map_err(|err| SaveError::InvalidData(format!("settings round-trip: {err}")))?;
    if round_trip != upgraded {
        return Err(SaveError::InvalidData(
            "settings round-trip mismatch".into(),
        ));
    }

    atomic::atomic_write_bytes(&store.settings_path(), &bytes, false).map_err(SaveError::Io)
}
