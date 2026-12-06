//! Vibe Aim domain crate: model, units, bounds, validation, image contract,
//! settings, monitor identity, schema constants, and plain-data events.
//!
//! This crate has no OS, UI, IO, or time dependencies.

pub mod bounds;
pub mod error;
pub mod events;
pub mod geometry;
pub mod ids;
pub mod image;
pub mod model;
pub mod monitor;
pub mod schema;
pub mod settings;
pub mod units;
pub mod validate;

pub use bounds::{checked_buffer_len, Bounds, MAX_BUFFER_BYTES, MAX_SIDE_PX, MAX_SUPERSAMPLE};
pub use error::{PlatformError, ValidationError};
pub use events::{
    AppEvent, EditorEvent, FileDialogRequest, HotkeySlot, PlatformEvent, PngIntent, StartMode,
};
pub use geometry::{
    align_bounds, angle_direction, center_bounds, clamp_corner_radius, element_bounds,
    normalize_angle_deg, normalize_rotation_deg, preset_bounds, rotate_vec, AlignedBounds, CsRect,
};
pub use ids::{AssetId, ElementId, PresetId};
pub use image::{
    validate_render_limits, AimImage, AlphaMode, AssetCache, AssetProvider, DecodedImage,
    RenderError, RenderOptions, SharedImage,
};
pub use model::{
    Beam, CenterDot, CenterShape, EdgeMode, Element, ElementKind, ImageBeam, Preset, PresetSummary,
    Stroke,
};
pub use monitor::{MonitorId, MonitorInfo};
pub use settings::{AppSettings, EditorPrefs, Hotkey, HotkeyConfig, HotkeyModifiers};
pub use units::{Rgba, Vec2};
