//! Pure constructors for initial and imported presets.
//!
//! The editor never creates an authoritative preset; the controller does. These
//! builders keep the defaults valid under `vibe_core::validate` and make the
//! start modes (`FourBeams`, `Empty`) explicit.

use vibe_core::events::StartMode;
use vibe_core::ids::{AssetId, ElementId, PresetId};
use vibe_core::image::DecodedImage;
use vibe_core::model::{
    Beam, CenterDot, CenterShape, EdgeMode, Element, ElementKind, ImageBeam, Preset,
};
use vibe_core::schema::CURRENT_SCHEMA_VERSION;
use vibe_core::units::{Rgba, Vec2};

/// A small, visible center dot used by every new preset.
pub fn default_center() -> CenterDot {
    CenterDot {
        visible: true,
        shape: CenterShape::Ellipse,
        width_px: 4.0,
        height_px: 4.0,
        color: Rgba::WHITE,
        opacity: 1.0,
        stroke: None,
    }
}

/// Builds a new preset in the requested start mode.
///
/// `FourBeams` creates four symmetric white beams; `Empty` creates a composition
/// with no elements. Both keep a visible center dot and validate successfully.
pub fn default_preset(id: &PresetId, name: &str, mode: StartMode) -> Preset {
    let elements = match mode {
        StartMode::FourBeams => four_beams(),
        StartMode::Empty => Vec::new(),
    };

    Preset {
        schema_version: CURRENT_SCHEMA_VERSION,
        id: id.clone(),
        name: name.to_string(),
        center: default_center(),
        elements,
        edge_mode: EdgeMode::AntiAliased,
    }
}

fn four_beams() -> Vec<Element> {
    const ANGLES: [f32; 4] = [0.0, 90.0, 180.0, 270.0];

    ANGLES
        .iter()
        .enumerate()
        .map(|(index, angle)| Element {
            id: ElementId::new(index as u32),
            visible: true,
            kind: ElementKind::Beam(Beam {
                length_px: 18.0,
                thickness_px: 2.0,
                color: Rgba::WHITE,
                opacity: 1.0,
                stroke: None,
                angle_deg: *angle,
                distance_px: 6.0,
                rotation_deg: 0.0,
                corner_radius_px: 0.0,
            }),
        })
        .collect()
}

/// Builds an `ImageBeam` element for an imported PNG.
///
/// The image is drawn at its natural pixel size, anchored at its center, and
/// placed at the composition center. Returns `None` if the element-id space is
/// exhausted or the image dimensions are outside the validation range.
pub fn image_beam_element(
    preset: &Preset,
    asset: AssetId,
    image: &DecodedImage,
) -> Option<Element> {
    let id = next_element_id(preset)?;
    let width = image.width as f32;
    let height = image.height as f32;
    if !(1.0..=4096.0).contains(&width) || !(1.0..=4096.0).contains(&height) {
        return None;
    }

    Some(Element {
        id,
        visible: true,
        kind: ElementKind::ImageBeam(ImageBeam {
            asset,
            size_px: Vec2::new(width, height),
            anchor_norm: Vec2::new(0.5, 0.5),
            position_px: Vec2::ZERO,
            rotation_deg: 0.0,
            opacity: 1.0,
        }),
    })
}

fn next_element_id(preset: &Preset) -> Option<ElementId> {
    let max = preset
        .elements
        .iter()
        .map(|element| element.id.0)
        .max()
        .unwrap_or(0);
    let next = if preset.elements.is_empty() {
        0
    } else {
        max.checked_add(1)?
    };
    Some(ElementId::new(next))
}

/// True when a new element can still be assigned an id.
///
/// The controller checks this before importing a PNG so a failed add cannot
/// leave an orphaned staged asset behind.
pub(crate) fn has_element_id_capacity(preset: &Preset) -> bool {
    next_element_id(preset).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vibe_core::ids::AssetId;
    use vibe_core::image::DecodedImage;
    use vibe_core::units::Vec2;
    use vibe_core::validate::validate_preset;

    #[test]
    fn four_beams_is_valid() {
        let preset = default_preset(&PresetId::new("test"), "Test", StartMode::FourBeams);
        assert_eq!(preset.elements.len(), 4);
        assert!(validate_preset(&preset).is_ok());
    }

    #[test]
    fn empty_composition_is_valid() {
        let preset = default_preset(&PresetId::new("test"), "Test", StartMode::Empty);
        assert!(preset.elements.is_empty());
        assert!(validate_preset(&preset).is_ok());
    }

    #[test]
    fn image_beam_uses_the_image_size_and_an_unused_id() {
        let preset = default_preset(&PresetId::new("test"), "Test", StartMode::FourBeams);
        let image = DecodedImage {
            width: 3,
            height: 2,
            rgba: vec![0; 3 * 2 * 4],
        };

        let element = image_beam_element(&preset, AssetId::new(7), &image);
        let Some(element) = element else {
            panic!("expected an image beam element");
        };

        assert_eq!(element.id, ElementId::new(4));
        match element.kind {
            ElementKind::ImageBeam(beam) => {
                assert_eq!(beam.asset, AssetId::new(7));
                assert_eq!(beam.size_px, Vec2::new(3.0, 2.0));
                assert_eq!(beam.anchor_norm, Vec2::new(0.5, 0.5));
            }
            _ => panic!("expected an image beam"),
        }
    }

    #[test]
    fn image_beam_rejects_oversized_images() {
        let preset = default_preset(&PresetId::new("test"), "Test", StartMode::Empty);
        let image = DecodedImage {
            width: 4097,
            height: 1,
            rgba: vec![0; 4097 * 4],
        };
        assert!(image_beam_element(&preset, AssetId::new(1), &image).is_none());
    }

    #[test]
    fn element_id_capacity_detects_exhaustion() {
        let mut preset = default_preset(&PresetId::new("test"), "Test", StartMode::Empty);
        assert!(has_element_id_capacity(&preset));

        let mut element = four_beams().remove(0);
        element.id = ElementId::new(u32::MAX);
        preset.elements.push(element);
        assert!(!has_element_id_capacity(&preset));
    }
}
