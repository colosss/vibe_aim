//! Prepared draw layers and per-sample shape tests.
//!
//! A preset is flattened once into an ordered list of layers. Order matches the
//! model: `elements[0]` is bottom-most, fill before stroke inside one element,
//! and the center dot is appended last so it is drawn on top (§5.2).
//!
//! Every layer reports a straight (non-premultiplied) color and a source alpha
//! for a single CS sample point. The rasterizer owns coverage, edge mode, and
//! compositing; this module only answers "what is here at this point".

use vibe_core::geometry::{angle_direction, clamp_corner_radius, rotate_vec};
use vibe_core::image::{AssetProvider, DecodedImage, RenderError, SharedImage};
use vibe_core::model::{Beam, CenterDot, CenterShape, ElementKind, ImageBeam, Preset};
use vibe_core::units::{Rgba, Vec2};

/// Straight color and source alpha contributed at one sample point.
pub(crate) struct Sample {
    pub rgb: [f32; 3],
    pub alpha: f32,
}

/// One drawable layer, already ordered.
pub(crate) enum Layer {
    /// A solid fill or stroke ring.
    Solid {
        shape: SolidShape,
        rgb: [f32; 3],
        alpha: f32,
    },
    /// A PNG asset scaled/rotated around its anchor.
    Image {
        image: SharedImage,
        transform: ImageTransform,
        opacity: f32,
    },
}

impl Layer {
    pub(crate) fn sample(&self, point: Vec2) -> Option<Sample> {
        match self {
            Layer::Solid { shape, rgb, alpha } => {
                if *alpha <= 0.0 || !shape.contains(point) {
                    None
                } else {
                    Some(Sample {
                        rgb: *rgb,
                        alpha: *alpha,
                    })
                }
            }
            Layer::Image {
                image,
                transform,
                opacity,
            } => transform.sample(image.as_ref(), point, *opacity),
        }
    }
}

/// Solid shapes in their own local frame.
pub(crate) enum SolidShape {
    /// Beam rectangle; `stroke == 0` draws the fill, `stroke > 0` draws the ring
    /// outside the fill.
    Beam {
        anchor: Vec2,
        dir: Vec2,
        perp: Vec2,
        length: f32,
        half_thickness: f32,
        radius: f32,
        stroke: f32,
    },
    /// Center ellipse; `stroke > 0` selects the outer ring.
    Ellipse { rx: f32, ry: f32, stroke: f32 },
    /// Center rounded rectangle; `stroke > 0` selects the outer ring.
    RoundRect {
        half_w: f32,
        half_h: f32,
        radius: f32,
        stroke: f32,
    },
}

impl SolidShape {
    fn contains(&self, point: Vec2) -> bool {
        match self {
            SolidShape::Beam {
                anchor,
                dir,
                perp,
                length,
                half_thickness,
                radius,
                stroke,
            } => {
                let rel = Vec2 {
                    x: point.x - anchor.x,
                    y: point.y - anchor.y,
                };
                let u = rel.x * dir.x + rel.y * dir.y;
                let v = rel.x * perp.x + rel.y * perp.y;
                let inner = in_rounded_rect(
                    u,
                    v,
                    0.0,
                    *length,
                    -*half_thickness,
                    *half_thickness,
                    *radius,
                );
                if *stroke <= 0.0 {
                    inner
                } else {
                    let s = *stroke;
                    let outer_radius = clamp_corner_radius(
                        *radius + s,
                        *length + 2.0 * s,
                        2.0 * (*half_thickness + s),
                    );
                    let outer = in_rounded_rect(
                        u,
                        v,
                        -s,
                        *length + s,
                        -(*half_thickness + s),
                        *half_thickness + s,
                        outer_radius,
                    );
                    outer && !inner
                }
            }
            SolidShape::Ellipse { rx, ry, stroke } => {
                let inner = in_ellipse(point.x, point.y, *rx, *ry);
                if *stroke <= 0.0 {
                    inner
                } else {
                    in_ellipse(point.x, point.y, *rx + *stroke, *ry + *stroke) && !inner
                }
            }
            SolidShape::RoundRect {
                half_w,
                half_h,
                radius,
                stroke,
            } => {
                let inner = in_rounded_rect(
                    point.x, point.y, -*half_w, *half_w, -*half_h, *half_h, *radius,
                );
                if *stroke <= 0.0 {
                    inner
                } else {
                    let s = *stroke;
                    let outer_radius =
                        clamp_corner_radius(*radius + s, 2.0 * (*half_w + s), 2.0 * (*half_h + s));
                    let outer = in_rounded_rect(
                        point.x,
                        point.y,
                        -(*half_w + s),
                        *half_w + s,
                        -(*half_h + s),
                        *half_h + s,
                        outer_radius,
                    );
                    outer && !inner
                }
            }
        }
    }
}

/// CS→image mapping for an [`ImageBeam`].
pub(crate) struct ImageTransform {
    position: Vec2,
    inverse_rotation_deg: f32,
    size: Vec2,
    /// Anchor in image-local pixels measured from the top-left corner.
    anchor: Vec2,
}

impl ImageTransform {
    fn sample(&self, image: &DecodedImage, point: Vec2, opacity: f32) -> Option<Sample> {
        // Reject NaN explicitly (`!is_finite`) and non-positive extents so the
        // mapping math below cannot see an unusable size or opacity.
        if image.width == 0
            || image.height == 0
            || !self.size.x.is_finite()
            || self.size.x <= 0.0
            || !self.size.y.is_finite()
            || self.size.y <= 0.0
            || !opacity.is_finite()
            || opacity <= 0.0
        {
            return None;
        }

        let rel = Vec2 {
            x: point.x - self.position.x,
            y: point.y - self.position.y,
        };
        let local = rotate_vec(rel, self.inverse_rotation_deg);
        let u = local.x + self.anchor.x;
        let v = local.y + self.anchor.y;
        if !(0.0..=self.size.x).contains(&u) || !(0.0..=self.size.y).contains(&v) {
            return None;
        }

        // Nearest-neighbour sampling keeps the renderer deterministic; the
        // supersampling grid provides edge coverage.
        let source_x = ((u / self.size.x) * image.width as f32).floor() as i64;
        let source_y = ((v / self.size.y) * image.height as f32).floor() as i64;
        let x = source_x.clamp(0, image.width as i64 - 1) as usize;
        let y = source_y.clamp(0, image.height as i64 - 1) as usize;
        // Checked arithmetic: a malformed `DecodedImage` must not panic here.
        let offset = y
            .checked_mul(image.width as usize)?
            .checked_add(x)?
            .checked_mul(4)?;
        let end = offset.checked_add(4)?;
        let pixel = image.rgba.get(offset..end)?;

        Some(Sample {
            rgb: [
                f32::from(pixel[0]) / 255.0,
                f32::from(pixel[1]) / 255.0,
                f32::from(pixel[2]) / 255.0,
            ],
            alpha: (f32::from(pixel[3]) / 255.0) * opacity,
        })
    }
}

/// Flattens a preset into ordered layers. Visible elements only, bottom to top,
/// then the center dot. Asset existence is re-checked for safety even though
/// `crate::bounds::compute_layout` already validated it.
pub(crate) fn prepare_layers(
    preset: &Preset,
    assets: &dyn AssetProvider,
) -> Result<Vec<Layer>, RenderError> {
    let mut layers = Vec::with_capacity(preset.elements.len().saturating_add(2));

    for element in &preset.elements {
        if !element.visible {
            continue;
        }
        match &element.kind {
            ElementKind::Beam(beam) => prepare_beam(beam, &mut layers),
            ElementKind::ImageBeam(image_beam) => {
                let image = assets
                    .image(image_beam.asset)
                    .ok_or(RenderError::MissingAsset(image_beam.asset))?;
                prepare_image(image_beam, image, &mut layers);
            }
        }
    }

    if preset.center.visible {
        prepare_center(&preset.center, &mut layers);
    }

    Ok(layers)
}

fn prepare_beam(beam: &Beam, layers: &mut Vec<Layer>) {
    if beam.length_px <= 0.0 || beam.thickness_px <= 0.0 {
        return;
    }

    let dir = angle_direction(beam.angle_deg);
    let rotated = rotate_vec(dir, beam.rotation_deg);
    let perp = Vec2 {
        x: -rotated.y,
        y: rotated.x,
    };
    let anchor = Vec2 {
        x: dir.x * beam.distance_px,
        y: dir.y * beam.distance_px,
    };
    let half_thickness = beam.thickness_px * 0.5;
    let radius = clamp_corner_radius(beam.corner_radius_px, beam.length_px, beam.thickness_px);

    let fill_alpha = effective_alpha(beam.color, beam.opacity);
    if fill_alpha > 0.0 {
        layers.push(Layer::Solid {
            shape: SolidShape::Beam {
                anchor,
                dir: rotated,
                perp,
                length: beam.length_px,
                half_thickness,
                radius,
                stroke: 0.0,
            },
            rgb: color_rgb(beam.color),
            alpha: fill_alpha,
        });
    }

    if let Some(stroke) = &beam.stroke {
        let s = stroke.thickness_px;
        let stroke_alpha = effective_alpha(stroke.color, stroke.opacity);
        if s > 0.0 && stroke_alpha > 0.0 {
            layers.push(Layer::Solid {
                shape: SolidShape::Beam {
                    anchor,
                    dir: rotated,
                    perp,
                    length: beam.length_px,
                    half_thickness,
                    radius,
                    stroke: s,
                },
                rgb: color_rgb(stroke.color),
                alpha: stroke_alpha,
            });
        }
    }
}

fn prepare_image(beam: &ImageBeam, image: SharedImage, layers: &mut Vec<Layer>) {
    let opacity = beam.opacity.clamp(0.0, 1.0);
    if opacity <= 0.0 || beam.size_px.x <= 0.0 || beam.size_px.y <= 0.0 {
        return;
    }

    layers.push(Layer::Image {
        image,
        transform: ImageTransform {
            position: beam.position_px,
            inverse_rotation_deg: -beam.rotation_deg,
            size: beam.size_px,
            anchor: Vec2 {
                x: beam.anchor_norm.x * beam.size_px.x,
                y: beam.anchor_norm.y * beam.size_px.y,
            },
        },
        opacity,
    });
}

fn prepare_center(center: &CenterDot, layers: &mut Vec<Layer>) {
    let half_w = center.width_px * 0.5;
    let half_h = center.height_px * 0.5;
    if half_w <= 0.0 || half_h <= 0.0 {
        return;
    }

    let fill_alpha = effective_alpha(center.color, center.opacity);
    if fill_alpha > 0.0 {
        layers.push(Layer::Solid {
            shape: center_shape(center, 0.0),
            rgb: color_rgb(center.color),
            alpha: fill_alpha,
        });
    }

    if let Some(stroke) = &center.stroke {
        let s = stroke.thickness_px;
        let stroke_alpha = effective_alpha(stroke.color, stroke.opacity);
        if s > 0.0 && stroke_alpha > 0.0 {
            layers.push(Layer::Solid {
                shape: center_shape(center, s),
                rgb: color_rgb(stroke.color),
                alpha: stroke_alpha,
            });
        }
    }
}

fn center_shape(center: &CenterDot, stroke: f32) -> SolidShape {
    let half_w = center.width_px * 0.5;
    let half_h = center.height_px * 0.5;
    match &center.shape {
        CenterShape::Ellipse => SolidShape::Ellipse {
            rx: half_w,
            ry: half_h,
            stroke,
        },
        CenterShape::RoundedRect { corner_radius_px } => SolidShape::RoundRect {
            half_w,
            half_h,
            radius: clamp_corner_radius(*corner_radius_px, center.width_px, center.height_px),
            stroke,
        },
    }
}

fn effective_alpha(color: Rgba, opacity: f32) -> f32 {
    (f32::from(color.a) / 255.0) * opacity.clamp(0.0, 1.0)
}

fn color_rgb(color: Rgba) -> [f32; 3] {
    [
        f32::from(color.r) / 255.0,
        f32::from(color.g) / 255.0,
        f32::from(color.b) / 255.0,
    ]
}

/// Point-in-rounded-rectangle test for an axis-aligned box.
fn in_rounded_rect(u: f32, v: f32, u0: f32, u1: f32, v0: f32, v1: f32, radius: f32) -> bool {
    let half_u = (u1 - u0) * 0.5;
    let half_v = (v1 - v0) * 0.5;
    // Reject NaN (`!is_finite`) and non-positive extents explicitly so the
    // later clamp cannot see a NaN or infinite bound.
    if !half_u.is_finite() || half_u <= 0.0 || !half_v.is_finite() || half_v <= 0.0 {
        return false;
    }

    let center_u = (u0 + u1) * 0.5;
    let center_v = (v0 + v1) * 0.5;
    let r = radius.clamp(0.0, half_u.min(half_v));
    let qx = (u - center_u).abs() - (half_u - r);
    let qy = (v - center_v).abs() - (half_v - r);
    let outside_x = qx.max(0.0);
    let outside_y = qy.max(0.0);
    let distance = (outside_x * outside_x + outside_y * outside_y).sqrt() + qx.max(qy).min(0.0) - r;
    distance <= 0.0
}

fn in_ellipse(x: f32, y: f32, rx: f32, ry: f32) -> bool {
    // Reject NaN (`!is_finite`) and non-positive radii explicitly.
    if !rx.is_finite() || rx <= 0.0 || !ry.is_finite() || ry <= 0.0 {
        return false;
    }
    let nx = x / rx;
    let ny = y / ry;
    nx * nx + ny * ny <= 1.0
}
