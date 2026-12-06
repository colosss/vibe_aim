//! Domain model for presets, elements, and the center dot.
//!
//! All sizes are physical pixels in composition space. See `ARCHITECTURE.md`
//! §5.1 for the coordinate system and §5.2 for field semantics.

use serde::{Deserialize, Serialize};

use crate::ids::{AssetId, ElementId, PresetId};
use crate::units::{Rgba, Vec2};

/// Optional outline drawn outside a filled shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub color: Rgba,
    /// `0..=1`; effective alpha is `color.a / 255 * opacity`.
    pub opacity: f32,
    pub thickness_px: f32,
}

/// Parametric rectangular beam.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Beam {
    pub length_px: f32,
    pub thickness_px: f32,
    pub color: Rgba,
    /// `0..=1`; effective fill alpha is `color.a / 255 * opacity`.
    pub opacity: f32,
    pub stroke: Option<Stroke>,
    /// `0..360`, `0` = `+X`, increasing clockwise.
    pub angle_deg: f32,
    /// Center to the midpoint of the inner end, excluding the stroke.
    pub distance_px: f32,
    pub rotation_deg: f32,
    pub corner_radius_px: f32,
}

/// A PNG-backed beam imported as an asset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageBeam {
    pub asset: AssetId,
    pub size_px: Vec2,
    /// Normalized anchor point on the image, `0..=1` on each axis.
    pub anchor_norm: Vec2,
    /// Offset of the anchor point from the composition center.
    pub position_px: Vec2,
    pub rotation_deg: f32,
    pub opacity: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ElementKind {
    Beam(Beam),
    ImageBeam(ImageBeam),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Element {
    pub id: ElementId,
    pub visible: bool,
    pub kind: ElementKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CenterShape {
    Ellipse,
    RoundedRect { corner_radius_px: f32 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CenterDot {
    pub visible: bool,
    pub shape: CenterShape,
    pub width_px: f32,
    pub height_px: f32,
    pub color: Rgba,
    pub opacity: f32,
    pub stroke: Option<Stroke>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EdgeMode {
    AntiAliased,
    Crisp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub schema_version: u32,
    pub id: PresetId,
    pub name: String,
    pub center: CenterDot,
    /// Draw order: index 0 is the bottom-most element.
    pub elements: Vec<Element>,
    pub edge_mode: EdgeMode,
}

/// Lightweight preset metadata for list views.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetSummary {
    pub id: PresetId,
    pub name: String,
}
