//! Geometry helpers for composition-space math.
//!
//! These are the shared normalization/rotation/radius/bounds primitives. The
//! renderer, store, and editor use them instead of duplicating the math. See
//! `ARCHITECTURE.md` §5.1 (angles/coordinate system), §5.2 (beam geometry), and
//! §5.5 (normalization ranges).
//!
//! All functions are pure and must never panic on hostile user data. Angles that
//! are not finite are treated as `0°`; bounds built from non-finite fields are
//! reported as "no bounds" internally and fall back to a finite empty rectangle
//! in the public [`element_bounds`]/[`center_bounds`] entry points.

use crate::model::{Beam, CenterDot, Element, ElementKind, ImageBeam, Preset};
use crate::units::Vec2;

/// Normalizes an angle in degrees into `[0, 360)`.
///
/// `0°` is `+X` and positive angles grow clockwise (see §5.1). Non-finite input
/// (NaN or infinity) is treated as `0°` so it can never poison downstream math.
pub fn normalize_angle_deg(angle_deg: f32) -> f32 {
    if !angle_deg.is_finite() {
        return 0.0;
    }
    angle_deg.rem_euclid(360.0)
}

/// Normalizes a rotation in degrees into `(-180, 180]`.
///
/// `180°` is kept as `180°`; `-180°` maps to `180°`. Non-finite input is treated
/// as `0°`.
pub fn normalize_rotation_deg(rotation_deg: f32) -> f32 {
    if !rotation_deg.is_finite() {
        return 0.0;
    }
    let wrapped = rotation_deg.rem_euclid(360.0);
    if wrapped > 180.0 {
        wrapped - 360.0
    } else {
        wrapped
    }
}

/// Unit direction for an angle in degrees: `(cos θ, sin θ)`.
///
/// With `+Y` down this rotates clockwise, matching §5.1.
pub fn angle_direction(angle_deg: f32) -> Vec2 {
    let rad = normalize_angle_deg(angle_deg).to_radians();
    Vec2 {
        x: rad.cos(),
        y: rad.sin(),
    }
}

/// Rotates a composition-space vector clockwise by `rotation_deg`.
///
/// A non-finite rotation is treated as no rotation; non-finite vectors stay
/// non-finite and are rejected by the bounds helpers.
pub fn rotate_vec(v: Vec2, rotation_deg: f32) -> Vec2 {
    if !rotation_deg.is_finite() {
        return v;
    }
    let (sin, cos) = rotation_deg.to_radians().sin_cos();
    Vec2 {
        x: v.x * cos - v.y * sin,
        y: v.x * sin + v.y * cos,
    }
}

/// Clamps a corner radius into `0..=min(a, b) / 2`.
///
/// Used for both beam corners (`length`, `thickness`) and the rounded center
/// rectangle (`width`, `height`); see §5.2/§5.5. Hostile values never panic:
/// NaN maps to `0`, `+∞` maps to the radius limit, `-∞` maps to `0`.
pub fn clamp_corner_radius(radius_px: f32, a_px: f32, b_px: f32) -> f32 {
    let limit = a_px.min(b_px);
    let max = if limit.is_nan() {
        0.0
    } else if limit == f32::INFINITY {
        f32::INFINITY
    } else {
        limit.max(0.0) * 0.5
    };

    if radius_px.is_nan() {
        return 0.0;
    }
    if radius_px == f32::INFINITY {
        return max;
    }
    if radius_px == f32::NEG_INFINITY {
        return 0.0;
    }
    radius_px.clamp(0.0, max)
}

/// Axis-aligned rectangle in composition space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CsRect {
    pub min: Vec2,
    pub max: Vec2,
}

impl CsRect {
    pub const fn new(min: Vec2, max: Vec2) -> Self {
        Self { min, max }
    }

    /// Returns a rectangle with `min <= max` on each axis.
    pub fn normalized(self) -> Self {
        Self {
            min: Vec2::new(self.min.x.min(self.max.x), self.min.y.min(self.max.y)),
            max: Vec2::new(self.min.x.max(self.max.x), self.min.y.max(self.max.y)),
        }
    }

    /// Returns `true` when both corners are finite.
    pub fn is_finite(self) -> bool {
        self.min.is_finite() && self.max.is_finite()
    }

    /// Smallest rectangle containing both inputs.
    pub fn union(self, other: Self) -> Self {
        Self {
            min: Vec2::new(self.min.x.min(other.min.x), self.min.y.min(other.min.y)),
            max: Vec2::new(self.max.x.max(other.max.x), self.max.y.max(other.max.y)),
        }
    }

    /// Expands the rectangle by `px` on every side.
    pub fn expand(self, px: f32) -> Self {
        Self {
            min: Vec2::new(self.min.x - px, self.min.y - px),
            max: Vec2::new(self.max.x + px, self.max.y + px),
        }
    }

    pub fn width(self) -> f32 {
        self.max.x - self.min.x
    }

    pub fn height(self) -> f32 {
        self.max.y - self.min.y
    }

    /// Axis-aligned bounds of a point set. Returns `None` when the set is empty
    /// or contains any non-finite point, so callers never propagate NaN.
    fn from_points(points: &[Vec2]) -> Option<Self> {
        let mut min = Vec2::new(f32::INFINITY, f32::INFINITY);
        let mut max = Vec2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
        let mut any = false;

        for point in points {
            if !point.is_finite() {
                return None;
            }
            any = true;
            min.x = min.x.min(point.x);
            min.y = min.y.min(point.y);
            max.x = max.x.max(point.x);
            max.y = max.y.max(point.y);
        }

        any.then_some(Self { min, max })
    }
}

/// Composition-space bounds of a single element, including stroke and rotation.
///
/// Visibility is intentionally not checked here: [`preset_bounds`] filters by
/// `Element::visible`. Invalid (non-finite) geometry yields a finite empty
/// rectangle rather than a panic.
pub fn element_bounds(el: &Element) -> CsRect {
    element_bounds_opt(el).unwrap_or_default()
}

/// Composition-space bounds of the center dot, including its stroke.
///
/// Visibility is intentionally not checked here: [`preset_bounds`] filters by
/// `CenterDot::visible`.
pub fn center_bounds(center: &CenterDot) -> CsRect {
    center_bounds_opt(center).unwrap_or_default()
}

/// Union of the bounds of all visible elements plus the visible center dot.
///
/// Returns `None` when nothing is visible (the empty composition). A visible
/// element or center with invalid geometry is skipped instead of poisoning the
/// union.
pub fn preset_bounds(preset: &Preset) -> Option<CsRect> {
    let mut acc: Option<CsRect> = None;

    for element in &preset.elements {
        if !element.visible {
            continue;
        }
        if let Some(rect) = element_bounds_opt(element) {
            acc = Some(acc.map_or(rect, |current| current.union(rect)));
        }
    }

    if preset.center.visible {
        if let Some(rect) = center_bounds_opt(&preset.center) {
            acc = Some(acc.map_or(rect, |current| current.union(rect)));
        }
    }

    acc
}

/// Integer-aligned buffer rectangle plus its composition-space placement.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AlignedBounds {
    /// Aligned rectangle in composition space (`min`/`max` are whole numbers).
    pub rect: CsRect,
    /// Composition-space coordinate of the buffer's top-left corner.
    pub origin_offset: (f32, f32),
    pub width: u32,
    pub height: u32,
}

impl AlignedBounds {
    /// The empty-composition buffer: `1×1` fully transparent pixels whose single
    /// pixel center coincides with the composition origin (§5.3).
    pub fn empty() -> Self {
        Self {
            rect: CsRect::new(Vec2::new(-0.5, -0.5), Vec2::new(0.5, 0.5)),
            origin_offset: (-0.5, -0.5),
            width: 1,
            height: 1,
        }
    }
}

/// Expands `rect` by 1 px (anti-aliasing margin) and rounds outward to whole
/// composition-space coordinates, producing the final buffer size and origin.
///
/// A non-finite rectangle falls back to a finite empty rectangle. Width and
/// height are always at least `1`; an oversized span saturates to `u32::MAX` so
/// that [`crate::bounds::validate_render_limits`] rejects it before allocation.
pub fn align_bounds(rect: CsRect) -> AlignedBounds {
    let rect = if rect.is_finite() {
        rect.normalized()
    } else {
        CsRect::default()
    };

    let min = Vec2::new((rect.min.x - 1.0).floor(), (rect.min.y - 1.0).floor());
    let max = Vec2::new((rect.max.x + 1.0).ceil(), (rect.max.y + 1.0).ceil());

    AlignedBounds {
        rect: CsRect::new(min, max),
        origin_offset: (min.x, min.y),
        width: span_to_u32(max.x - min.x),
        height: span_to_u32(max.y - min.y),
    }
}

fn span_to_u32(span: f32) -> u32 {
    if span.is_nan() || span <= 0.0 {
        1
    } else if span >= u32::MAX as f32 {
        u32::MAX
    } else {
        span as u32
    }
}

fn element_bounds_opt(el: &Element) -> Option<CsRect> {
    match &el.kind {
        ElementKind::Beam(beam) => beam_bounds(beam),
        ElementKind::ImageBeam(beam) => image_beam_bounds(beam),
    }
}

fn beam_bounds(beam: &Beam) -> Option<CsRect> {
    let direction = angle_direction(beam.angle_deg);
    let anchor = direction * beam.distance_px;
    let dir = rotate_vec(direction, beam.rotation_deg);
    let perp = dir.perp();

    let stroke = beam
        .stroke
        .as_ref()
        .map_or(0.0, |stroke| stroke.thickness_px);
    let stroke = if stroke.is_finite() {
        stroke.max(0.0)
    } else {
        0.0
    };

    let half = beam.thickness_px * 0.5 + stroke;
    let inner = -stroke;
    let outer = beam.length_px + stroke;

    let corners = [
        anchor + dir * inner + perp * half,
        anchor + dir * inner - perp * half,
        anchor + dir * outer + perp * half,
        anchor + dir * outer - perp * half,
    ];

    CsRect::from_points(&corners)
}

fn image_beam_bounds(beam: &ImageBeam) -> Option<CsRect> {
    let size = beam.size_px;
    let anchor = beam.position_px;
    let local_anchor = Vec2::new(beam.anchor_norm.x * size.x, beam.anchor_norm.y * size.y);
    let top_left = anchor - local_anchor;
    let bottom_right = top_left + size;

    let corners = [
        top_left,
        Vec2::new(bottom_right.x, top_left.y),
        Vec2::new(top_left.x, bottom_right.y),
        bottom_right,
    ];

    let rotated = corners.map(|corner| rotate_around(corner, anchor, beam.rotation_deg));
    CsRect::from_points(&rotated)
}

fn rotate_around(point: Vec2, center: Vec2, rotation_deg: f32) -> Vec2 {
    center + rotate_vec(point - center, rotation_deg)
}

fn center_bounds_opt(center: &CenterDot) -> Option<CsRect> {
    let stroke = center
        .stroke
        .as_ref()
        .map_or(0.0, |stroke| stroke.thickness_px);
    let stroke = if stroke.is_finite() {
        stroke.max(0.0)
    } else {
        0.0
    };

    let half_width = center.width_px * 0.5 + stroke;
    let half_height = center.height_px * 0.5 + stroke;

    let corners = [
        Vec2::new(-half_width, -half_height),
        Vec2::new(half_width, -half_height),
        Vec2::new(-half_width, half_height),
        Vec2::new(half_width, half_height),
    ];

    CsRect::from_points(&corners)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{AssetId, ElementId, PresetId};
    use crate::model::{CenterShape, EdgeMode, Stroke};
    use crate::units::Rgba;

    fn approx(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-4,
            "expected {expected}, got {actual}"
        );
    }

    fn sample_stroke(thickness_px: f32) -> Stroke {
        Stroke {
            color: Rgba::BLACK,
            opacity: 1.0,
            thickness_px,
        }
    }

    fn sample_beam() -> Beam {
        Beam {
            length_px: 10.0,
            thickness_px: 2.0,
            color: Rgba::WHITE,
            opacity: 1.0,
            stroke: None,
            angle_deg: 0.0,
            distance_px: 0.0,
            rotation_deg: 0.0,
            corner_radius_px: 0.0,
        }
    }

    fn sample_center(visible: bool) -> CenterDot {
        CenterDot {
            visible,
            shape: CenterShape::Ellipse,
            width_px: 10.0,
            height_px: 4.0,
            color: Rgba::WHITE,
            opacity: 1.0,
            stroke: None,
        }
    }

    fn empty_preset() -> Preset {
        Preset {
            schema_version: crate::schema::CURRENT_SCHEMA_VERSION,
            id: PresetId::new("test"),
            name: "Test".to_owned(),
            center: sample_center(false),
            elements: Vec::new(),
            edge_mode: EdgeMode::AntiAliased,
        }
    }

    fn element(beam: Beam, visible: bool) -> Element {
        Element {
            id: ElementId::new(1),
            visible,
            kind: ElementKind::Beam(beam),
        }
    }

    #[test]
    fn normalizes_angles_into_range() {
        approx(normalize_angle_deg(0.0), 0.0);
        approx(normalize_angle_deg(360.0), 0.0);
        approx(normalize_angle_deg(370.0), 10.0);
        approx(normalize_angle_deg(-10.0), 350.0);
        approx(normalize_angle_deg(720.0), 0.0);
        assert_eq!(normalize_angle_deg(f32::NAN), 0.0);
        assert_eq!(normalize_angle_deg(f32::INFINITY), 0.0);
        assert_eq!(normalize_angle_deg(f32::NEG_INFINITY), 0.0);
    }

    #[test]
    fn normalizes_rotation_into_half_open_range() {
        approx(normalize_rotation_deg(0.0), 0.0);
        approx(normalize_rotation_deg(180.0), 180.0);
        approx(normalize_rotation_deg(-180.0), 180.0);
        approx(normalize_rotation_deg(181.0), -179.0);
        approx(normalize_rotation_deg(359.0), -1.0);
        approx(normalize_rotation_deg(360.0), 0.0);
        assert_eq!(normalize_rotation_deg(f32::NAN), 0.0);
        assert_eq!(normalize_rotation_deg(f32::INFINITY), 0.0);
    }

    #[test]
    fn angle_direction_matches_screen_space() {
        let right = angle_direction(0.0);
        approx(right.x, 1.0);
        approx(right.y, 0.0);

        let down = angle_direction(90.0);
        approx(down.x, 0.0);
        approx(down.y, 1.0);

        let left = angle_direction(180.0);
        approx(left.x, -1.0);
        approx(left.y, 0.0);
    }

    #[test]
    fn rotates_vectors_clockwise() {
        let right = Vec2::new(1.0, 0.0);

        let down = rotate_vec(right, 90.0);
        approx(down.x, 0.0);
        approx(down.y, 1.0);

        let left = rotate_vec(right, 180.0);
        approx(left.x, -1.0);
        approx(left.y, 0.0);

        let unchanged = rotate_vec(right, f32::NAN);
        approx(unchanged.x, 1.0);
        approx(unchanged.y, 0.0);
    }

    #[test]
    fn clamps_corner_radius_safely() {
        approx(clamp_corner_radius(-1.0, 10.0, 4.0), 0.0);
        approx(clamp_corner_radius(1.0, 10.0, 4.0), 1.0);
        approx(clamp_corner_radius(3.0, 10.0, 4.0), 2.0);
        approx(clamp_corner_radius(f32::NAN, 10.0, 4.0), 0.0);
        approx(clamp_corner_radius(f32::INFINITY, 10.0, 4.0), 2.0);
        approx(clamp_corner_radius(f32::NEG_INFINITY, 10.0, 4.0), 0.0);
        approx(clamp_corner_radius(f32::NAN, f32::NAN, f32::NAN), 0.0);
    }

    #[test]
    fn beam_bounds_axis_aligned() {
        let rect = element_bounds(&element(sample_beam(), true));
        approx(rect.min.x, 0.0);
        approx(rect.min.y, -1.0);
        approx(rect.max.x, 10.0);
        approx(rect.max.y, 1.0);
    }

    #[test]
    fn beam_bounds_include_stroke() {
        let mut beam = sample_beam();
        beam.stroke = Some(sample_stroke(1.0));

        let rect = beam_bounds(&beam).expect("finite beam");
        approx(rect.min.x, -1.0);
        approx(rect.min.y, -2.0);
        approx(rect.max.x, 11.0);
        approx(rect.max.y, 2.0);
    }

    #[test]
    fn beam_bounds_follow_angle_and_distance() {
        let mut beam = sample_beam();
        beam.angle_deg = 90.0;
        beam.distance_px = 5.0;

        let rect = beam_bounds(&beam).expect("finite beam");
        approx(rect.min.x, -1.0);
        approx(rect.max.x, 1.0);
        approx(rect.min.y, 5.0);
        approx(rect.max.y, 15.0);
    }

    #[test]
    fn beam_bounds_apply_rotation() {
        let mut beam = sample_beam();
        beam.rotation_deg = 90.0;

        let rect = beam_bounds(&beam).expect("finite beam");
        approx(rect.min.x, -1.0);
        approx(rect.max.x, 1.0);
        approx(rect.min.y, 0.0);
        approx(rect.max.y, 10.0);
    }

    #[test]
    fn beam_bounds_reject_non_finite_fields() {
        let mut beam = sample_beam();
        beam.length_px = f32::NAN;
        assert!(beam_bounds(&beam).is_none());

        let mut beam = sample_beam();
        beam.thickness_px = f32::INFINITY;
        assert!(beam_bounds(&beam).is_none());

        let mut beam = sample_beam();
        beam.distance_px = f32::NAN;
        assert!(beam_bounds(&beam).is_none());

        let mut beam = sample_beam();
        beam.rotation_deg = f32::NAN;
        // Non-finite rotation is treated as zero, so the bounds stay finite.
        assert!(beam_bounds(&beam).is_some());
    }

    #[test]
    fn image_beam_bounds_rotate_around_anchor() {
        let beam = ImageBeam {
            asset: AssetId::new(1),
            size_px: Vec2::new(4.0, 2.0),
            anchor_norm: Vec2::new(0.5, 0.5),
            position_px: Vec2::new(0.0, 0.0),
            rotation_deg: 0.0,
            opacity: 1.0,
        };
        let rect = image_beam_bounds(&beam).expect("finite image beam");
        approx(rect.min.x, -2.0);
        approx(rect.max.x, 2.0);
        approx(rect.min.y, -1.0);
        approx(rect.max.y, 1.0);

        let mut rotated = beam;
        rotated.rotation_deg = 90.0;
        let rect = image_beam_bounds(&rotated).expect("finite image beam");
        approx(rect.min.x, -1.0);
        approx(rect.max.x, 1.0);
        approx(rect.min.y, -2.0);
        approx(rect.max.y, 2.0);
    }

    #[test]
    fn center_bounds_include_stroke() {
        let center = sample_center(true);
        let rect = center_bounds(&center);
        approx(rect.min.x, -5.0);
        approx(rect.max.x, 5.0);
        approx(rect.min.y, -2.0);
        approx(rect.max.y, 2.0);

        let mut stroked = sample_center(true);
        stroked.stroke = Some(sample_stroke(1.0));
        let rect = center_bounds(&stroked);
        approx(rect.min.x, -6.0);
        approx(rect.max.x, 6.0);
        approx(rect.min.y, -3.0);
        approx(rect.max.y, 3.0);
    }

    #[test]
    fn empty_preset_has_no_bounds() {
        let preset = empty_preset();
        assert!(preset_bounds(&preset).is_none());
    }

    #[test]
    fn visible_center_produces_bounds() {
        let mut preset = empty_preset();
        preset.center.visible = true;
        assert!(preset_bounds(&preset).is_some());
    }

    #[test]
    fn hidden_elements_are_ignored() {
        let mut preset = empty_preset();
        preset.elements.push(element(sample_beam(), false));
        assert!(preset_bounds(&preset).is_none());

        preset.elements[0].visible = true;
        assert!(preset_bounds(&preset).is_some());
    }

    #[test]
    fn non_finite_element_is_skipped_in_union() {
        let mut preset = empty_preset();
        let mut beam = sample_beam();
        beam.length_px = f32::NAN;
        preset.elements.push(element(beam, true));
        preset.elements.push(element(sample_beam(), true));

        let rect = preset_bounds(&preset).expect("one valid element");
        approx(rect.min.x, 0.0);
        approx(rect.max.x, 10.0);
    }

    #[test]
    fn aligns_bounds_outward() {
        let aligned = align_bounds(CsRect::new(Vec2::new(-0.2, -0.2), Vec2::new(10.2, 5.2)));
        assert_eq!(aligned.origin_offset, (-2.0, -2.0));
        assert_eq!(aligned.width, 14);
        assert_eq!(aligned.height, 9);
        assert_eq!(aligned.rect.min, Vec2::new(-2.0, -2.0));
        assert_eq!(aligned.rect.max, Vec2::new(12.0, 7.0));
    }

    #[test]
    fn aligns_integer_bounds() {
        let aligned = align_bounds(CsRect::new(Vec2::ZERO, Vec2::new(10.0, 10.0)));
        assert_eq!(aligned.origin_offset, (-1.0, -1.0));
        assert_eq!(aligned.width, 12);
        assert_eq!(aligned.height, 12);
    }

    #[test]
    fn align_degenerate_and_non_finite() {
        let point = align_bounds(CsRect::new(Vec2::ZERO, Vec2::ZERO));
        assert_eq!(point.width, 2);
        assert_eq!(point.height, 2);

        let hostile = align_bounds(CsRect::new(Vec2::new(f32::NAN, 0.0), Vec2::new(1.0, 1.0)));
        assert!(hostile.rect.is_finite());
        assert!(hostile.width >= 1);
        assert!(hostile.height >= 1);
    }

    #[test]
    fn empty_aligned_bounds_are_one_pixel() {
        let empty = AlignedBounds::empty();
        assert_eq!(empty.width, 1);
        assert_eq!(empty.height, 1);
        assert_eq!(empty.origin_offset, (-0.5, -0.5));
        assert_eq!(empty.rect.min, Vec2::new(-0.5, -0.5));
        assert_eq!(empty.rect.max, Vec2::new(0.5, 0.5));
    }
}
