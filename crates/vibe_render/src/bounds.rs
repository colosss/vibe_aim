//! Composition-space layout shared by [`crate::render`] and
//! [`crate::render_bounds`].
//!
//! All geometry and alignment lives in `vibe_core::geometry`
//! (`preset_bounds` → `align_bounds` → `AlignedBounds`); this module only adds
//! the renderer-specific checks that core cannot perform:
//!
//! * non-finite fields become [`RenderError::InvalidGeometry`] (the core bounds
//!   helpers treat them as "no bounds"),
//! * visible `ImageBeam` assets must exist in the [`AssetProvider`]
//!   ([`RenderError::MissingAsset`]),
//! * the final 1:1 RGBA8 buffer must fit the hard limits
//!   ([`vibe_core::bounds::checked_buffer_len`]),
//! * the total per-sample work (`pixels × samples² × layers`) must stay under
//!   [`MAX_RENDER_WORK`] so a large, many-layer composition cannot stall the
//!   caller before rasterization.
//!
//! Both entry points go through [`compute_layout`], so the buffer size and
//! `origin_offset` can never diverge. All geometry is in composition-space
//! physical pixels: `+X` right, `+Y` down, angles clockwise from `+X` (§5.1).

use vibe_core::bounds::{checked_buffer_len, MAX_SUPERSAMPLE};
use vibe_core::geometry::{align_bounds, preset_bounds, AlignedBounds};
use vibe_core::image::{AssetProvider, RenderError};
use vibe_core::model::{Beam, CenterDot, CenterShape, ElementKind, ImageBeam, Preset};

/// Computes the single layout shared by `render` and `render_bounds`.
///
/// Path: renderer-specific validation → `vibe_core::geometry::preset_bounds` →
/// `align_bounds` → final-buffer limit check. Empty compositions yield the
/// documented transparent `1×1` layout via [`AlignedBounds::empty`].
pub(crate) fn compute_layout(
    preset: &Preset,
    assets: &dyn AssetProvider,
) -> Result<AlignedBounds, RenderError> {
    validate_preset(preset, assets)?;

    let has_visible_content = preset.center.visible || preset.elements.iter().any(|el| el.visible);

    let layout = match preset_bounds(preset) {
        Some(rect) => align_bounds(rect),
        // Validation rejects non-finite fields, so `None` here means either an
        // empty composition or finite input whose bounds overflowed to
        // infinity. Keep the renderer contract: the former is the documented
        // `1×1` buffer, the latter is invalid geometry rather than a silent
        // empty image.
        None if has_visible_content => {
            return Err(RenderError::InvalidGeometry { field: "bounds" });
        }
        None => AlignedBounds::empty(),
    };

    // Only the final 1:1 RGBA8 buffer is allocated. Supersampling is evaluated
    // in per-pixel subsample loops (`raster::rasterize`), so no intermediate
    // supersampled buffer is allocated or size-checked.
    checked_buffer_len(layout.width, layout.height)?;

    Ok(layout)
}

/// Validates the supersampling factor independently of buffer size.
///
/// [`vibe_core::image::validate_render_limits`] also charges a hypothetical
/// `(width*s)×(height*s)` intermediate buffer against `MAX_BUFFER_BYTES`. The
/// rasterizer never allocates such a buffer, so calling that function with the
/// real supersample would reject valid final images (for example `4096×4096`
/// at `4×` is a 64 MiB result, but the phantom intermediate would be 1 GiB).
/// Keep only the range check here; [`compute_layout`] enforces the real
/// final-buffer limits through [`checked_buffer_len`].
pub(crate) fn validate_supersample(supersample: u8) -> Result<(), RenderError> {
    if (1..=MAX_SUPERSAMPLE).contains(&supersample) {
        Ok(())
    } else {
        Err(RenderError::InvalidGeometry {
            field: "supersample",
        })
    }
}

/// Ceiling on the number of per-sample layer evaluations in one render.
///
/// The rasterizer performs `pixels × samples² × layers` shape tests, where
/// `samples` is the supersampling factor per axis. A composition can sit inside
/// the byte limits yet still stall the UI: `8192×8192` at `4×` with three layers
/// is ~3.2e9 evaluations. This budget keeps the documented worst case
/// `4096×4096` at `4×` with eight layers (2^31 = 2,147,483,648) renderable while
/// rejecting a `16384×16384` target at `4×` (≥ 2^32 = 4,294,967,296) even with a
/// single layer.
pub(crate) const MAX_RENDER_WORK: u64 = 3_000_000_000;

/// Rejects compositions whose rasterization work exceeds [`MAX_RENDER_WORK`].
///
/// `layer_count` must be the actual number of prepared layers from
/// [`crate::layers::prepare_layers`] (visible fills, strokes, images, and the
/// center), not the raw element count, because every prepared layer is sampled
/// once per sample point. All arithmetic is checked so a pathological size
/// cannot wrap into a false negative.
///
/// `RenderError` lives in `vibe_core`, so a dedicated budget variant cannot be
/// added from this crate. The budget is reported through the existing typed
/// [`RenderError::InvalidGeometry`] with `field: "work_budget"`.
pub(crate) fn validate_work_budget(
    width: u32,
    height: u32,
    supersample: u8,
    layer_count: usize,
) -> Result<(), RenderError> {
    let samples = u64::from(supersample.max(1));
    let layers = u64::try_from(layer_count).map_err(|_| RenderError::InvalidGeometry {
        field: "work_budget",
    })?;

    let work = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(samples))
        .and_then(|samples_total| samples_total.checked_mul(samples))
        .and_then(|total| total.checked_mul(layers))
        .ok_or(RenderError::InvalidGeometry {
            field: "work_budget",
        })?;

    if work > MAX_RENDER_WORK {
        return Err(RenderError::InvalidGeometry {
            field: "work_budget",
        });
    }
    Ok(())
}

fn validate_preset(preset: &Preset, assets: &dyn AssetProvider) -> Result<(), RenderError> {
    for element in &preset.elements {
        if !element.visible {
            continue;
        }
        match &element.kind {
            ElementKind::Beam(beam) => validate_beam(beam)?,
            ElementKind::ImageBeam(beam) => {
                validate_image_beam(beam)?;
                assets
                    .image(beam.asset)
                    .ok_or(RenderError::MissingAsset(beam.asset))?;
            }
        }
    }

    if preset.center.visible {
        validate_center(&preset.center)?;
    }

    Ok(())
}

fn validate_beam(beam: &Beam) -> Result<(), RenderError> {
    check_finite("length_px", beam.length_px)?;
    check_finite("thickness_px", beam.thickness_px)?;
    check_finite("angle_deg", beam.angle_deg)?;
    check_finite("distance_px", beam.distance_px)?;
    check_finite("rotation_deg", beam.rotation_deg)?;
    check_finite("corner_radius_px", beam.corner_radius_px)?;
    check_finite("opacity", beam.opacity)?;

    if beam.length_px < 0.0 {
        return Err(RenderError::InvalidGeometry { field: "length_px" });
    }
    if beam.thickness_px < 0.0 {
        return Err(RenderError::InvalidGeometry {
            field: "thickness_px",
        });
    }
    if beam.corner_radius_px < 0.0 {
        return Err(RenderError::InvalidGeometry {
            field: "corner_radius_px",
        });
    }
    if let Some(stroke) = &beam.stroke {
        check_finite("stroke.thickness_px", stroke.thickness_px)?;
        check_finite("stroke.opacity", stroke.opacity)?;
        if stroke.thickness_px < 0.0 {
            return Err(RenderError::InvalidGeometry {
                field: "stroke.thickness_px",
            });
        }
    }
    Ok(())
}

fn validate_image_beam(beam: &ImageBeam) -> Result<(), RenderError> {
    check_finite("size_px.x", beam.size_px.x)?;
    check_finite("size_px.y", beam.size_px.y)?;
    check_finite("anchor_norm.x", beam.anchor_norm.x)?;
    check_finite("anchor_norm.y", beam.anchor_norm.y)?;
    check_finite("position_px.x", beam.position_px.x)?;
    check_finite("position_px.y", beam.position_px.y)?;
    check_finite("rotation_deg", beam.rotation_deg)?;
    check_finite("opacity", beam.opacity)?;

    if beam.size_px.x < 0.0 {
        return Err(RenderError::InvalidGeometry { field: "size_px.x" });
    }
    if beam.size_px.y < 0.0 {
        return Err(RenderError::InvalidGeometry { field: "size_px.y" });
    }
    Ok(())
}

fn validate_center(center: &CenterDot) -> Result<(), RenderError> {
    check_finite("width_px", center.width_px)?;
    check_finite("height_px", center.height_px)?;
    check_finite("opacity", center.opacity)?;

    if center.width_px < 0.0 {
        return Err(RenderError::InvalidGeometry { field: "width_px" });
    }
    if center.height_px < 0.0 {
        return Err(RenderError::InvalidGeometry { field: "height_px" });
    }
    if let CenterShape::RoundedRect { corner_radius_px } = &center.shape {
        check_finite("corner_radius_px", *corner_radius_px)?;
        if *corner_radius_px < 0.0 {
            return Err(RenderError::InvalidGeometry {
                field: "corner_radius_px",
            });
        }
    }
    if let Some(stroke) = &center.stroke {
        check_finite("stroke.thickness_px", stroke.thickness_px)?;
        check_finite("stroke.opacity", stroke.opacity)?;
        if stroke.thickness_px < 0.0 {
            return Err(RenderError::InvalidGeometry {
                field: "stroke.thickness_px",
            });
        }
    }
    Ok(())
}

fn check_finite(field: &'static str, value: f32) -> Result<(), RenderError> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(RenderError::InvalidGeometry { field })
    }
}
