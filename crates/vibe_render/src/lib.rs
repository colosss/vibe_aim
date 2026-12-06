//! CPU rasterizer for Vibe Aim.
//!
//! The renderer is pure and deterministic: no OS, IO, time, or randomness. It
//! produces the single premultiplied RGBA8 buffer shared by the overlay and the
//! editor preview (ARCHITECTURE §5.1, §5.3). Zoom and the editor pixel grid are
//! presentation-only and never enter the buffer.
//!
//! `render` and `render_bounds` share `bounds::compute_layout`, which delegates
//! all geometry and alignment to `vibe_core::geometry`. The buffer size and
//! `origin_offset` therefore cannot diverge. The final 1:1 buffer is limit-checked
//! through `vibe_core::bounds::checked_buffer_len` before allocation; the
//! supersampling factor is range-checked separately because the rasterizer never
//! allocates an intermediate supersampled buffer. Finally, the total per-sample
//! work (`pixels × samples² × prepared layers`) is budget-checked before
//! allocation and rasterization so a large, many-layer composition cannot stall
//! the caller.

mod bounds;
mod layers;
mod raster;

#[cfg(test)]
mod tests;

use vibe_core::bounds::Bounds;
use vibe_core::image::{AimImage, AlphaMode, AssetProvider, RenderError, RenderOptions};
use vibe_core::model::Preset;

use crate::bounds::{compute_layout, validate_supersample, validate_work_budget};
use crate::layers::prepare_layers;
use crate::raster::{allocate_buffer, rasterize};

/// Renders a preset at 1:1 physical pixels.
///
/// The result is a premultiplied RGBA8 buffer whose `origin_offset` is the CS
/// coordinate of its top-left pixel corner. An empty composition (no visible
/// elements and a hidden center) yields a transparent `1×1` buffer as
/// documented in ARCHITECTURE §5.3. Zoom and the editor pixel grid never enter
/// the returned buffer.
pub fn render(
    preset: &Preset,
    options: &RenderOptions,
    assets: &dyn AssetProvider,
) -> Result<AimImage, RenderError> {
    let layout = compute_layout(preset, assets)?;
    validate_supersample(options.supersample)?;

    // Prepare layers first so the work budget charges the real number of shape
    // passes (visible fills, strokes, images, and the center), not the raw
    // element count. This runs before allocation and rasterization.
    let prepared = prepare_layers(preset, assets)?;
    validate_work_budget(
        layout.width,
        layout.height,
        options.supersample,
        prepared.len(),
    )?;

    let mut pixels = allocate_buffer(layout.width, layout.height)?;
    rasterize(
        &layout,
        &prepared,
        preset.edge_mode,
        options.supersample,
        &mut pixels,
    );

    let stride = layout.width.checked_mul(4).ok_or(RenderError::TooLarge {
        width: layout.width,
        height: layout.height,
        bytes: u64::MAX,
    })?;

    Ok(AimImage {
        width: layout.width,
        height: layout.height,
        stride,
        pixels,
        alpha: AlphaMode::Premultiplied,
        origin_offset: layout.origin_offset,
    })
}

/// Computes the composition-space bounds used by [`render`].
///
/// The rectangle is the visible content expanded by 1 px and aligned outward to
/// whole CS coordinates; for an empty composition it is the `1×1` empty-buffer
/// rectangle centered on the origin. `render` produces an image with exactly
/// these dimensions and this `origin_offset`.
pub fn render_bounds(preset: &Preset, assets: &dyn AssetProvider) -> Result<Bounds, RenderError> {
    Ok(compute_layout(preset, assets)?.rect.into())
}
