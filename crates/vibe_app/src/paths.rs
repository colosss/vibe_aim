//! Store-root resolution.
//!
//! The preferred root is `%APPDATA%\VibeAim` (`ARCHITECTURE.md` §5.4/§5.8). We
//! avoid the `directories` crate and resolve the location from environment
//! variables, with conservative fallbacks for environments that do not export
//! `APPDATA`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Failure to resolve a usable application data directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathError {
    /// Neither `APPDATA`, `USERPROFILE`, nor the executable directory was
    /// available.
    NoAppData,
}

impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoAppData => f.write_str("no APPDATA, USERPROFILE, or executable directory"),
        }
    }
}

impl std::error::Error for PathError {}

/// Resolves the store root from explicit inputs.
///
/// This is the pure, testable part of [`appdata_root`]:
///
/// 1. `%APPDATA%\VibeAim`
/// 2. `%USERPROFILE%\AppData\Roaming\VibeAim`
/// 3. `<exe dir>\VibeAimData`
pub fn resolve_root(
    appdata: Option<&OsStr>,
    user_profile: Option<&OsStr>,
    exe_dir: Option<&Path>,
) -> Result<PathBuf, PathError> {
    if let Some(dir) = appdata.filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(dir).join("VibeAim"));
    }
    if let Some(dir) = user_profile.filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(dir)
            .join("AppData")
            .join("Roaming")
            .join("VibeAim"));
    }
    if let Some(dir) = exe_dir {
        return Ok(dir.join("VibeAimData"));
    }
    Err(PathError::NoAppData)
}

/// Resolves the store root from the current process environment.
pub fn appdata_root() -> Result<PathBuf, PathError> {
    let appdata = std::env::var_os("APPDATA");
    let user_profile = std::env::var_os("USERPROFILE");
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf));

    resolve_root(
        appdata.as_deref(),
        user_profile.as_deref(),
        exe_dir.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appdata_takes_precedence() {
        let root = resolve_root(
            Some(OsStr::new("appdata")),
            Some(OsStr::new("profile")),
            Some(Path::new("exe")),
        );
        assert_eq!(root.ok(), Some(Path::new("appdata").join("VibeAim")));
    }

    #[test]
    fn user_profile_is_the_second_choice() {
        let root = resolve_root(None, Some(OsStr::new("profile")), Some(Path::new("exe")));
        assert_eq!(
            root.ok(),
            Some(
                Path::new("profile")
                    .join("AppData")
                    .join("Roaming")
                    .join("VibeAim")
            )
        );
    }

    #[test]
    fn executable_directory_is_the_last_choice() {
        let root = resolve_root(None, None, Some(Path::new("exe")));
        assert_eq!(root.ok(), Some(Path::new("exe").join("VibeAimData")));
    }

    #[test]
    fn missing_everything_is_an_error() {
        assert!(matches!(
            resolve_root(None, None, None),
            Err(PathError::NoAppData)
        ));
    }

    #[test]
    fn empty_environment_values_are_ignored() {
        let root = resolve_root(Some(OsStr::new("")), Some(OsStr::new("profile")), None);
        assert_eq!(
            root.ok(),
            Some(
                Path::new("profile")
                    .join("AppData")
                    .join("Roaming")
                    .join("VibeAim")
            )
        );
    }
}
