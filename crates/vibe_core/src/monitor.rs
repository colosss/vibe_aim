//! Monitor identity shared by the platform layer and the editor.

use serde::{Deserialize, Serialize};

/// Session-stable monitor key. In v1 this is the normalized device name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MonitorId(pub String);

impl MonitorId {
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

impl AsRef<str> for MonitorId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl std::fmt::Display for MonitorId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<&str> for MonitorId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl From<String> for MonitorId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: MonitorId,
    /// Human-readable device name, also used as a fallback key.
    pub device_name: String,
    /// `left, top, right, bottom` in physical pixels.
    pub rect_px: (i32, i32, i32, i32),
    pub dpi: u32,
    pub primary: bool,
}

impl MonitorInfo {
    /// Width of the monitor rectangle in physical pixels.
    pub fn width_px(&self) -> i32 {
        self.rect_px.2.saturating_sub(self.rect_px.0)
    }

    /// Height of the monitor rectangle in physical pixels.
    pub fn height_px(&self) -> i32 {
        self.rect_px.3.saturating_sub(self.rect_px.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_id_helpers() {
        let id = MonitorId::new("\\\\.\\DISPLAY1");
        assert_eq!(id.as_str(), "\\\\.\\DISPLAY1");
        assert_eq!(id.as_ref(), "\\\\.\\DISPLAY1");
        assert_eq!(id.to_string(), "\\\\.\\DISPLAY1");
        assert_eq!(MonitorId::from("A"), MonitorId(String::from("A")));
        assert_eq!(
            MonitorId::from(String::from("A")),
            MonitorId(String::from("A"))
        );
        assert_eq!(MonitorId::default().0, "");
    }

    #[test]
    fn monitor_info_size() {
        let info = MonitorInfo {
            id: MonitorId::new("m"),
            device_name: "Monitor".to_owned(),
            rect_px: (10, 20, 110, 220),
            dpi: 96,
            primary: true,
        };
        assert_eq!(info.width_px(), 100);
        assert_eq!(info.height_px(), 200);
    }
}
