//! Stable, typed identifiers used across the Vibe Aim workspace.

use serde::{Deserialize, Serialize};

/// Identifies an element inside a preset.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct ElementId(pub u32);

impl ElementId {
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Identifies a PNG asset owned by a preset draft or saved preset.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct AssetId(pub u32);

impl AssetId {
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u32 {
        self.0
    }
}

/// Stable ASCII slug identifying a preset.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PresetId(pub String);

impl PresetId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl AsRef<str> for PresetId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl std::fmt::Display for PresetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<&str> for PresetId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl From<String> for PresetId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_id_helpers() {
        let id = PresetId::new("aim-1");
        assert_eq!(id.as_str(), "aim-1");
        assert_eq!(id.as_ref(), "aim-1");
        assert_eq!(id.to_string(), "aim-1");
        assert_eq!(PresetId::from("aim-1"), id);
        assert_eq!(PresetId::from(String::from("aim-1")), id);
        assert_eq!(PresetId::default().0, "");
        assert_eq!(PresetId::new("x").into_string(), "x");
    }

    #[test]
    fn numeric_ids() {
        assert_eq!(ElementId::new(7).get(), 7);
        assert_eq!(AssetId::new(9).get(), 9);
        assert_eq!(ElementId::default(), ElementId(0));
        assert_eq!(AssetId::default(), AssetId(0));
        assert!(ElementId::new(1) < ElementId::new(2));
        assert!(AssetId::new(1) < AssetId::new(2));
    }
}
