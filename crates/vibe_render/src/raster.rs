//! Deterministic CPU rasterizer.
//!
//! The buffer is rendered at 1:1 physical pixels. Each target pixel is sampled
//! on an `S×S` sub-grid; per-layer coverage drives anti-aliasing or the `Crisp`
//! threshold. Layers are composited in straight sRGB alpha and the whole buffer
//! is premultiplied exactly once at the end (§5.2, §5.3).
//!
//! There is no OS, IO, time, or randomness here: the same input yields the same
//! bytes on the same target.

use vibe_core::geometry::AlignedBounds;
use vibe_core::image::RenderError;
use vibe_core::model::EdgeMode;
use vibe_core::units::Vec2;

use crate::layers::Layer;

/// Allocates the final straight-buffer with checked arithmetic.
///
/// Called only after [`vibe_core::bounds::checked_buffer_len`], but the
/// multiplication is still checked so a future caller cannot wrap.
pub(crate) fn allocate_buffer(width: u32, height: u32) -> Result<Vec<u8>, RenderError> {
    let len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(RenderError::TooLarge {
            width,
            height,
            bytes: u64::MAX,
        })?;
    Ok(vec![0u8; len])
}

/// Rasterizes `layers` into `out`, which must be `width * height * 4` bytes.
pub(crate) fn rasterize(
    layout: &AlignedBounds,
    layers: &[Layer],
    edge_mode: EdgeMode,
    supersample: u8,
    out: &mut [u8],
) {
    let width = layout.width as usize;
    let height = layout.height as usize;
    let stride = width * 4;
    let samples = supersample.max(1) as usize;
    let sample_count = (samples * samples) as f32;
    let inverse_sample_count = 1.0 / sample_count;

    for y in 0..height {
        for x in 0..width {
            // Straight RGBA accumulator: rgb in 0..=1, a in 0..=1.
            let mut dst = [0.0f32; 4];

            for layer in layers {
                let mut sum_premultiplied = [0.0f32; 3];
                let mut sum_alpha = 0.0f32;
                let mut covered = 0u32;

                for sy in 0..samples {
                    let sample_y =
                        layout.origin_offset.1 + y as f32 + (sy as f32 + 0.5) / samples as f32;
                    for sx in 0..samples {
                        let sample_x =
                            layout.origin_offset.0 + x as f32 + (sx as f32 + 0.5) / samples as f32;
                        if let Some(sample) = layer.sample(Vec2 {
                            x: sample_x,
                            y: sample_y,
                        }) {
                            sum_premultiplied[0] += sample.rgb[0] * sample.alpha;
                            sum_premultiplied[1] += sample.rgb[1] * sample.alpha;
                            sum_premultiplied[2] += sample.rgb[2] * sample.alpha;
                            sum_alpha += sample.alpha;
                            covered += 1;
                        }
                    }
                }

                if covered == 0 || sum_alpha <= 0.0 {
                    continue;
                }

                let (source_alpha, source_rgb) = match edge_mode {
                    EdgeMode::Crisp => {
                        let coverage = covered as f32 * inverse_sample_count;
                        if coverage >= 0.5 {
                            (
                                sum_alpha / covered as f32,
                                straight_color(sum_premultiplied, sum_alpha),
                            )
                        } else {
                            (0.0, [0.0f32; 3])
                        }
                    }
                    EdgeMode::AntiAliased => (
                        sum_alpha * inverse_sample_count,
                        straight_color(sum_premultiplied, sum_alpha),
                    ),
                };

                if source_alpha <= 0.0 {
                    continue;
                }

                // Source-over in straight alpha (§5.2).
                let alpha = source_alpha.clamp(0.0, 1.0);
                let destination_alpha = dst[3];
                let out_alpha = alpha + destination_alpha * (1.0 - alpha);
                if out_alpha <= 0.0 {
                    continue;
                }
                let weight = destination_alpha * (1.0 - alpha);
                for (dst_channel, source_channel) in dst.iter_mut().zip(source_rgb.iter()) {
                    *dst_channel = (*source_channel * alpha + *dst_channel * weight) / out_alpha;
                }
                dst[3] = out_alpha;
            }

            // Premultiply once, then clamp channels to alpha to keep the
            // premultiplied invariant after rounding.
            let alpha_f = dst[3].clamp(0.0, 1.0);
            let alpha = to_u8(alpha_f);
            let offset = y * stride + x * 4;
            out[offset] = to_u8(dst[0] * alpha_f).min(alpha);
            out[offset + 1] = to_u8(dst[1] * alpha_f).min(alpha);
            out[offset + 2] = to_u8(dst[2] * alpha_f).min(alpha);
            out[offset + 3] = alpha;
        }
    }
}

fn straight_color(sum_premultiplied: [f32; 3], sum_alpha: f32) -> [f32; 3] {
    if sum_alpha <= 0.0 {
        return [0.0; 3];
    }
    [
        sum_premultiplied[0] / sum_alpha,
        sum_premultiplied[1] / sum_alpha,
        sum_premultiplied[2] / sum_alpha,
    ]
}

fn to_u8(value: f32) -> u8 {
    if value.is_finite() {
        (value.clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        0
    }
}
