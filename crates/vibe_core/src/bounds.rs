//! Render bounds and hard buffer limits in composition space.
//!
//! The constants and [`checked_buffer_len`] are the single source of truth for
//! render-buffer limits; [`validate_render_limits`] is re-exported from
//! [`crate::image`] so both `vibe_core::bounds::validate_render_limits` and
//! `vibe_core::image::validate_render_limits` resolve to the same function.

use serde::{Deserialize, Serialize};

use crate::geometry::CsRect;
use crate::image::RenderError;
use crate::units::Vec2;

/// Maximum buffer side in physical pixels.
pub const MAX_SIDE_PX: u32 = 16_384;
/// Maximum RGBA8 buffer size in bytes (256 MiB).
pub const MAX_BUFFER_BYTES: u64 = 256 * 1024 * 1024;
/// Maximum supersampling factor per axis.
pub const MAX_SUPERSAMPLE: u8 = 4;

/// Re-export of the shared render-limit validator (see [`crate::image`]).
pub use crate::image::validate_render_limits;

/// Axis-aligned bounds in composition space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub min: Vec2,
    pub max: Vec2,
}

impl Bounds {
    pub fn width(self) -> f32 {
        self.max.x - self.min.x
    }

    pub fn height(self) -> f32 {
        self.max.y - self.min.y
    }

    pub fn is_finite(self) -> bool {
        self.min.is_finite() && self.max.is_finite()
    }
}

impl From<CsRect> for Bounds {
    fn from(rect: CsRect) -> Self {
        Self {
            min: rect.min,
            max: rect.max,
        }
    }
}

impl From<Bounds> for CsRect {
    fn from(bounds: Bounds) -> Self {
        Self {
            min: bounds.min,
            max: bounds.max,
        }
    }
}

/// Returns the RGBA8 byte length of a `width × height` buffer after checking the
/// hard limits, using `checked_*` arithmetic throughout.
///
/// Zero dimensions are rejected as invalid geometry; sides over [`MAX_SIDE_PX`],
/// byte sizes over [`MAX_BUFFER_BYTES`], or arithmetic overflow map to
/// [`RenderError::TooLarge`]. Callers must invoke this before allocating.
pub fn checked_buffer_len(width: u32, height: u32) -> Result<usize, RenderError> {
    if width == 0 {
        return Err(RenderError::InvalidGeometry { field: "width" });
    }
    if height == 0 {
        return Err(RenderError::InvalidGeometry { field: "height" });
    }

    if width > MAX_SIDE_PX || height > MAX_SIDE_PX {
        return Err(RenderError::TooLarge {
            width,
            height,
            bytes: u64::MAX,
        });
    }

    let bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(RenderError::TooLarge {
            width,
            height,
            bytes: u64::MAX,
        })?;

    if bytes > MAX_BUFFER_BYTES {
        return Err(RenderError::TooLarge {
            width,
            height,
            bytes,
        });
    }

    usize::try_from(bytes).map_err(|_| RenderError::TooLarge {
        width,
        height,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_constants() {
        assert_eq!(MAX_SIDE_PX, 16_384);
        assert_eq!(MAX_BUFFER_BYTES, 256 * 1024 * 1024);
        assert_eq!(MAX_SUPERSAMPLE, 4);
    }

    #[test]
    fn checked_buffer_len_accepts_valid_sizes() {
        assert_eq!(checked_buffer_len(1, 1), Ok(4));
        assert_eq!(checked_buffer_len(8000, 8000), Ok(256_000_000));
    }

    #[test]
    fn checked_buffer_len_rejects_zero_dimensions() {
        assert!(matches!(
            checked_buffer_len(0, 1),
            Err(RenderError::InvalidGeometry { field: "width" })
        ));
        assert!(matches!(
            checked_buffer_len(1, 0),
            Err(RenderError::InvalidGeometry { field: "height" })
        ));
    }

    #[test]
    fn checked_buffer_len_rejects_oversized_buffers() {
        assert!(matches!(
            checked_buffer_len(MAX_SIDE_PX + 1, 1),
            Err(RenderError::TooLarge { .. })
        ));
        assert!(matches!(
            checked_buffer_len(1, MAX_SIDE_PX + 1),
            Err(RenderError::TooLarge { .. })
        ));
        assert!(matches!(
            checked_buffer_len(MAX_SIDE_PX, MAX_SIDE_PX),
            Err(RenderError::TooLarge { .. })
        ));
    }

    #[test]
    fn validate_render_limits_is_shared() {
        assert!(validate_render_limits(100, 100, 4).is_ok());
        assert!(matches!(
            validate_render_limits(100, 100, 0),
            Err(RenderError::InvalidGeometry {
                field: "supersample"
            })
        ));
        assert!(matches!(
            validate_render_limits(100, 100, 5),
            Err(RenderError::InvalidGeometry {
                field: "supersample"
            })
        ));
        assert!(matches!(
            validate_render_limits(MAX_SIDE_PX + 1, 1, 4),
            Err(RenderError::TooLarge { .. })
        ));
    }

    #[test]
    fn bounds_conversions_round_trip() {
        let rect = CsRect::new(Vec2::new(-1.0, -2.0), Vec2::new(3.0, 4.0));
        let bounds: Bounds = rect.into();
        assert_eq!(bounds.min, Vec2::new(-1.0, -2.0));
        assert_eq!(bounds.max, Vec2::new(3.0, 4.0));
        assert_eq!(bounds.width(), 4.0);
        assert_eq!(bounds.height(), 6.0);

        let back: CsRect = bounds.into();
        assert_eq!(back, rect);
    }
}
