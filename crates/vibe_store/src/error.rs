//! Typed store errors.
//!
//! These enums are part of the public contract (`ARCHITECTURE.md` §5.4). They are
//! `#[non_exhaustive]` so new failure causes can be added without a breaking
//! change. Every failure mode is a value: no user data path panics.

use std::fmt;

#[derive(Debug)]
#[non_exhaustive]
pub enum StoreError {
    Io(std::io::Error),
    NotFound,
    TooManyPresets,
    UnsupportedVersion { found: u32, current: u32 },
    InvalidData(String),
}

#[derive(Debug)]
#[non_exhaustive]
pub enum LoadError {
    Io(std::io::Error),
    NotFound,
    UnsupportedVersion { found: u32, current: u32 },
    InvalidData(String),
    MissingAsset(vibe_core::ids::AssetId),
}

#[derive(Debug)]
#[non_exhaustive]
pub enum SaveError {
    Io(std::io::Error),
    MissingAsset(vibe_core::ids::AssetId),
    PresetIdExhausted,
    UnsupportedVersion { found: u32, current: u32 },
    InvalidData(String),
}

#[derive(Debug)]
#[non_exhaustive]
pub enum ImportError {
    Io(std::io::Error),
    InvalidPath,
    PngTooLarge { width: u32, height: u32, bytes: u64 },
    Decode(String),
    UnsupportedVersion { found: u32, current: u32 },
    InvalidData(String),
}

#[derive(Debug)]
#[non_exhaustive]
pub enum ExportError {
    Io(std::io::Error),
    InvalidPath,
    MissingAsset(vibe_core::ids::AssetId),
    InvalidData(String),
}

macro_rules! impl_error {
    ($ty:ty) => {
        impl std::error::Error for $ty {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                match self {
                    Self::Io(err) => Some(err),
                    _ => None,
                }
            }
        }
    };
}

impl_error!(StoreError);
impl_error!(LoadError);
impl_error!(SaveError);
impl_error!(ImportError);
impl_error!(ExportError);

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "store I/O error: {err}"),
            Self::NotFound => write!(f, "store item not found"),
            Self::TooManyPresets => write!(f, "preset limit reached"),
            Self::UnsupportedVersion { found, current } => write!(
                f,
                "unsupported schema version {found} (current is {current})"
            ),
            Self::InvalidData(reason) => write!(f, "invalid store data: {reason}"),
        }
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "load I/O error: {err}"),
            Self::NotFound => write!(f, "file not found"),
            Self::UnsupportedVersion { found, current } => write!(
                f,
                "unsupported schema version {found} (current is {current})"
            ),
            Self::InvalidData(reason) => write!(f, "invalid data: {reason}"),
            Self::MissingAsset(id) => write!(f, "missing asset {}", id.0),
        }
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "save I/O error: {err}"),
            Self::MissingAsset(id) => write!(f, "missing asset {}", id.0),
            Self::PresetIdExhausted => write!(f, "no free preset id"),
            Self::UnsupportedVersion { found, current } => write!(
                f,
                "unsupported schema version {found} (current is {current})"
            ),
            Self::InvalidData(reason) => write!(f, "invalid data: {reason}"),
        }
    }
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "import I/O error: {err}"),
            Self::InvalidPath => write!(f, "invalid import path"),
            Self::PngTooLarge {
                width,
                height,
                bytes,
            } => write!(f, "PNG exceeds limits: {width}x{height}, {bytes} bytes"),
            Self::Decode(reason) => write!(f, "PNG decode failed: {reason}"),
            Self::UnsupportedVersion { found, current } => write!(
                f,
                "unsupported schema version {found} (current is {current})"
            ),
            Self::InvalidData(reason) => write!(f, "invalid import data: {reason}"),
        }
    }
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "export I/O error: {err}"),
            Self::InvalidPath => write!(f, "invalid export path"),
            Self::MissingAsset(id) => write!(f, "missing asset {}", id.0),
            Self::InvalidData(reason) => write!(f, "invalid export data: {reason}"),
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<std::io::Error> for LoadError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<std::io::Error> for SaveError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<std::io::Error> for ImportError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<std::io::Error> for ExportError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

impl StoreError {
    pub(crate) fn into_save(self) -> SaveError {
        match self {
            Self::Io(err) => SaveError::Io(err),
            Self::NotFound => SaveError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "preset not found",
            )),
            Self::TooManyPresets => SaveError::PresetIdExhausted,
            Self::UnsupportedVersion { found, current } => {
                SaveError::UnsupportedVersion { found, current }
            }
            Self::InvalidData(reason) => SaveError::InvalidData(reason),
        }
    }

    pub(crate) fn into_import(self) -> ImportError {
        match self {
            Self::Io(err) => ImportError::Io(err),
            Self::NotFound => ImportError::InvalidData("preset not found".into()),
            Self::TooManyPresets => ImportError::InvalidData("preset limit reached".into()),
            Self::UnsupportedVersion { found, current } => {
                ImportError::UnsupportedVersion { found, current }
            }
            Self::InvalidData(reason) => ImportError::InvalidData(reason),
        }
    }
}
