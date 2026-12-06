//! Shared render image contract. The implementation lives in `vibe_render`.
//!
//! See `ARCHITECTURE.md` §5.3 for buffer limits, alpha semantics, and the
//! single-buffer rule shared by the overlay and the editor preview.

use std::collections::HashMap;
use std::sync::Arc;

use crate::ids::AssetId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaMode {
    Premultiplied,
}

/// RGBA8 premultiplied image produced by the renderer.
#[derive(Clone, Debug, PartialEq)]
pub struct AimImage {
    pub width: u32,
    pub height: u32,
    /// Bytes per row, equal to `width * 4`.
    pub stride: u32,
    pub pixels: Vec<u8>,
    pub alpha: AlphaMode,
    /// Composition-space coordinate of the top-left corner of pixel `(0, 0)`.
    pub origin_offset: (f32, f32),
}

/// Straight RGBA8 image decoded from a PNG.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub type SharedImage = Arc<DecodedImage>;

/// Shared decoded-asset cache. Clones are cheap `Arc` clones.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AssetCache {
    images: HashMap<AssetId, SharedImage>,
}

impl AssetCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, id: AssetId, image: SharedImage) -> Option<SharedImage> {
        self.images.insert(id, image)
    }

    pub fn get(&self, id: AssetId) -> Option<SharedImage> {
        self.images.get(&id).cloned()
    }

    pub fn len(&self) -> usize {
        self.images.len()
    }

    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }
}

pub trait AssetProvider {
    fn image(&self, id: AssetId) -> Option<SharedImage>;
}

impl AssetProvider for AssetCache {
    fn image(&self, id: AssetId) -> Option<SharedImage> {
        self.get(id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderOptions {
    /// Samples per axis, `1..=4`. The default is 4.
    pub supersample: u8,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self { supersample: 4 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderError {
    TooLarge { width: u32, height: u32, bytes: u64 },
    MissingAsset(AssetId),
    InvalidGeometry { field: &'static str },
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge {
                width,
                height,
                bytes,
            } => write!(
                f,
                "render target too large: {width}x{height}, {bytes} bytes"
            ),
            Self::MissingAsset(id) => write!(f, "missing asset {}", id.0),
            Self::InvalidGeometry { field } => write!(f, "invalid geometry: {field}"),
        }
    }
}

impl std::error::Error for RenderError {}

/// Common hard-limit check shared by `vibe_core` and `vibe_render`.
///
/// The architecture requires limits to be checked before any allocation
/// (`ARCHITECTURE.md` §5.3): each buffer side is `<= 16384 px`, the RGBA8
/// buffer and the intermediate supersampled buffer are `<= 256 MiB`, and
/// `supersample` is `1..=4`. All size math uses `checked_*`; overflow maps to
/// [`RenderError::TooLarge`].
pub fn validate_render_limits(width: u32, height: u32, supersample: u8) -> Result<(), RenderError> {
    const MAX_SIDE: u32 = 16_384;
    const MAX_BYTES: u64 = 256 * 1024 * 1024;

    if !(1..=4).contains(&supersample) {
        return Err(RenderError::InvalidGeometry {
            field: "supersample",
        });
    }
    if width == 0 {
        return Err(RenderError::InvalidGeometry { field: "width" });
    }
    if height == 0 {
        return Err(RenderError::InvalidGeometry { field: "height" });
    }

    let base_bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|px| px.checked_mul(4));

    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(RenderError::TooLarge {
            width,
            height,
            bytes: base_bytes.unwrap_or(u64::MAX),
        });
    }

    let base_bytes = base_bytes.ok_or(RenderError::TooLarge {
        width,
        height,
        bytes: u64::MAX,
    })?;
    if base_bytes > MAX_BYTES {
        return Err(RenderError::TooLarge {
            width,
            height,
            bytes: base_bytes,
        });
    }

    let scale = u64::from(supersample);
    let supersampled_bytes = u64::from(width)
        .checked_mul(scale)
        .and_then(|w| {
            u64::from(height)
                .checked_mul(scale)
                .and_then(|h| w.checked_mul(h))
        })
        .and_then(|px| px.checked_mul(4))
        .ok_or(RenderError::TooLarge {
            width,
            height,
            bytes: u64::MAX,
        })?;
    if supersampled_bytes > MAX_BYTES {
        return Err(RenderError::TooLarge {
            width,
            height,
            bytes: supersampled_bytes,
        });
    }

    Ok(())
}
