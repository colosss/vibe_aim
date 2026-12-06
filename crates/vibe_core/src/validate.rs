//! Shared validation entry points.
//!
//! Validation is used by the editor for live feedback and by the store before
//! writing. It checks syntax and ranges only; asset existence is checked by
//! `vibe_render`/`vibe_store`/the controller.
//!
//! Validation never panics on user data. Non-finite floats (NaN, ±infinity) are
//! rejected before any range comparison, so hostile values always surface as
//! [`ValidationError`] values.

use std::collections::HashSet;

use crate::error::ValidationError;
use crate::ids::PresetId;
use crate::model::{Beam, CenterDot, CenterShape, ElementKind, ImageBeam, Preset, Stroke};
use crate::settings::{AppSettings, Hotkey};

fn error(field: &str, reason: impl Into<String>) -> ValidationError {
    ValidationError {
        field: field.to_owned(),
        reason: reason.into(),
    }
}

fn prefixed(mut error: ValidationError, prefix: &str) -> ValidationError {
    let field = error.field;
    error.field = format!("{prefix}.{field}");
    error
}

fn check_finite(field: &str, value: f32) -> Result<(), ValidationError> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(error(field, "must be finite (no NaN or infinity)"))
    }
}

fn check_range(field: &str, value: f32, min: f32, max: f32) -> Result<(), ValidationError> {
    check_finite(field, value)?;
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(error(field, format!("must be within {min}..={max}")))
    }
}

/// Validates a preset id slug (ASCII letters, digits, `-`, `_`).
pub fn validate_preset_id(id: &PresetId) -> Result<(), ValidationError> {
    let value = id.as_str();
    if value.is_empty() {
        return Err(error("id", "must not be empty"));
    }
    if value.len() > 128 {
        return Err(error("id", "must be at most 128 bytes"));
    }
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(error(
            "id",
            "must be an ASCII slug using letters, digits, '-' or '_'",
        ));
    }
    Ok(())
}

pub fn validate_preset(preset: &Preset) -> Result<(), ValidationError> {
    validate_preset_id(&preset.id).map_err(|err| prefixed(err, "preset"))?;
    validate_preset_name(&preset.name).map_err(|err| prefixed(err, "preset"))?;

    if preset.elements.len() > 256 {
        return Err(error("elements", "must contain at most 256 elements"));
    }

    validate_center(&preset.center).map_err(|err| prefixed(err, "center"))?;

    let mut seen_ids = HashSet::with_capacity(preset.elements.len());
    for (index, element) in preset.elements.iter().enumerate() {
        let prefix = format!("elements[{index}]");

        if !seen_ids.insert(element.id) {
            return Err(prefixed(error("id", "duplicate element id"), &prefix));
        }

        match &element.kind {
            ElementKind::Beam(beam) => {
                validate_beam(beam).map_err(|err| prefixed(err, &prefix))?;
            }
            ElementKind::ImageBeam(beam) => {
                validate_image_beam(beam).map_err(|err| prefixed(err, &prefix))?;
            }
        }
    }

    Ok(())
}

pub fn validate_center(center: &CenterDot) -> Result<(), ValidationError> {
    check_range("width_px", center.width_px, 0.0, 1024.0)?;
    check_range("height_px", center.height_px, 0.0, 1024.0)?;
    check_range("opacity", center.opacity, 0.0, 1.0)?;

    if let CenterShape::RoundedRect { corner_radius_px } = &center.shape {
        let max = center.width_px.min(center.height_px) * 0.5;
        check_range("corner_radius_px", *corner_radius_px, 0.0, max)?;
    }

    if let Some(stroke) = &center.stroke {
        validate_stroke(stroke).map_err(|err| prefixed(err, "stroke"))?;
    }

    Ok(())
}

pub fn validate_beam(beam: &Beam) -> Result<(), ValidationError> {
    check_range("length_px", beam.length_px, 0.0, 4096.0)?;
    check_range("thickness_px", beam.thickness_px, 1.0, 512.0)?;
    check_range("distance_px", beam.distance_px, 0.0, 8192.0)?;
    check_finite("angle_deg", beam.angle_deg)?;
    check_finite("rotation_deg", beam.rotation_deg)?;
    check_range("opacity", beam.opacity, 0.0, 1.0)?;

    let max_radius = beam.length_px.min(beam.thickness_px) * 0.5;
    check_range("corner_radius_px", beam.corner_radius_px, 0.0, max_radius)?;

    if let Some(stroke) = &beam.stroke {
        validate_stroke(stroke).map_err(|err| prefixed(err, "stroke"))?;
    }

    Ok(())
}

pub fn validate_image_beam(beam: &ImageBeam) -> Result<(), ValidationError> {
    check_range("size_px.x", beam.size_px.x, 1.0, 4096.0)?;
    check_range("size_px.y", beam.size_px.y, 1.0, 4096.0)?;
    check_range("anchor_norm.x", beam.anchor_norm.x, 0.0, 1.0)?;
    check_range("anchor_norm.y", beam.anchor_norm.y, 0.0, 1.0)?;
    check_finite("position_px.x", beam.position_px.x)?;
    check_finite("position_px.y", beam.position_px.y)?;
    check_finite("rotation_deg", beam.rotation_deg)?;
    check_range("opacity", beam.opacity, 0.0, 1.0)?;

    // `AssetId` is a `u32`, so every value is in range. Existence is checked by
    // render/store/controller (see ARCHITECTURE.md §5.3/§5.5).
    Ok(())
}

pub fn validate_stroke(stroke: &Stroke) -> Result<(), ValidationError> {
    check_range("opacity", stroke.opacity, 0.0, 1.0)?;
    check_range("thickness_px", stroke.thickness_px, 0.0, 64.0)?;
    Ok(())
}

pub fn validate_preset_name(name: &str) -> Result<(), ValidationError> {
    let length = name.chars().count();
    if length == 0 || name.trim().is_empty() {
        return Err(error("name", "must not be empty"));
    }
    if length > 64 {
        return Err(error("name", "must be at most 64 characters"));
    }
    Ok(())
}

/// Returns `true` for virtual-key codes that `RegisterHotKey` accepts as the
/// non-modifier key of a hotkey.
///
/// Mouse buttons, modifier-only keys, and unassigned codes are rejected.
pub fn is_valid_vk(vk: u32) -> bool {
    matches!(
        vk,
        0x03
            | 0x08
            | 0x09
            | 0x0C
            | 0x0D
            | 0x13
            | 0x14
            | 0x15..=0x1F
            | 0x20..=0x2F
            | 0x30..=0x39
            | 0x41..=0x5A
            | 0x5D
            | 0x5F
            | 0x60..=0x6F
            | 0x70..=0x87
            | 0x90..=0x91
            | 0xA6..=0xB9
            | 0xBA..=0xC0
            | 0xDB..=0xDF
            | 0xE1..=0xE7
            | 0xE9..=0xF5
            | 0xF6..=0xFE
    )
}

pub fn validate_hotkey(hotkey: &Hotkey) -> Result<(), ValidationError> {
    if is_valid_vk(hotkey.vk) {
        Ok(())
    } else {
        let vk = hotkey.vk;
        Err(error("vk", format!("invalid virtual-key code 0x{vk:02X}")))
    }
}

pub fn validate_settings(settings: &AppSettings) -> Result<(), ValidationError> {
    validate_hotkey(&settings.hotkeys.open_editor)
        .map_err(|err| prefixed(err, "hotkeys.open_editor"))?;
    validate_hotkey(&settings.hotkeys.toggle_overlay)
        .map_err(|err| prefixed(err, "hotkeys.toggle_overlay"))?;

    if settings.hotkeys.open_editor == settings.hotkeys.toggle_overlay {
        return Err(error(
            "hotkeys",
            "open_editor and toggle_overlay must differ",
        ));
    }

    if let Some(id) = &settings.last_preset {
        validate_preset_id(id).map_err(|err| prefixed(err, "last_preset"))?;
    }

    if let Some(monitor) = &settings.selected_monitor {
        if monitor.as_str().is_empty() {
            return Err(error("selected_monitor", "must not be empty"));
        }
    }

    if let Some((left, top, right, bottom)) = settings.selected_monitor_rect {
        if right <= left || bottom <= top {
            return Err(error(
                "selected_monitor_rect",
                "must have positive width and height",
            ));
        }
    }

    if !settings.editor.zoom.is_finite() || settings.editor.zoom <= 0.0 {
        return Err(error("editor.zoom", "must be a positive finite number"));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{AssetId, ElementId};
    use crate::model::{EdgeMode, Element};
    use crate::settings::{HotkeyConfig, HotkeyModifiers};
    use crate::units::{Rgba, Vec2};

    fn valid_stroke() -> Stroke {
        Stroke {
            color: Rgba::BLACK,
            opacity: 1.0,
            thickness_px: 2.0,
        }
    }

    fn valid_beam() -> Beam {
        Beam {
            length_px: 100.0,
            thickness_px: 4.0,
            color: Rgba::WHITE,
            opacity: 1.0,
            stroke: Some(valid_stroke()),
            angle_deg: 45.0,
            distance_px: 10.0,
            rotation_deg: 0.0,
            corner_radius_px: 1.0,
        }
    }

    fn valid_center() -> CenterDot {
        CenterDot {
            visible: true,
            shape: CenterShape::Ellipse,
            width_px: 8.0,
            height_px: 8.0,
            color: Rgba::WHITE,
            opacity: 1.0,
            stroke: Some(valid_stroke()),
        }
    }

    fn valid_image_beam() -> ImageBeam {
        ImageBeam {
            asset: AssetId::new(1),
            size_px: Vec2::new(32.0, 16.0),
            anchor_norm: Vec2::new(0.5, 0.5),
            position_px: Vec2::new(0.0, 0.0),
            rotation_deg: 0.0,
            opacity: 1.0,
        }
    }

    fn valid_preset() -> Preset {
        Preset {
            schema_version: crate::schema::CURRENT_SCHEMA_VERSION,
            id: PresetId::new("test-preset"),
            name: "Test".to_owned(),
            center: valid_center(),
            elements: vec![Element {
                id: ElementId::new(1),
                visible: true,
                kind: ElementKind::Beam(valid_beam()),
            }],
            edge_mode: EdgeMode::AntiAliased,
        }
    }

    #[test]
    fn empty_preset_is_valid() {
        let mut preset = valid_preset();
        preset.elements.clear();
        assert!(validate_preset(&preset).is_ok());
    }

    #[test]
    fn too_many_elements_rejected() {
        let mut preset = valid_preset();
        let element = preset.elements[0].clone();
        preset.elements = vec![element; 257];
        assert_eq!(validate_preset(&preset).unwrap_err().field, "elements");
    }

    #[test]
    fn duplicate_element_ids_rejected() {
        let mut preset = valid_preset();
        let duplicate = preset.elements[0].clone();
        preset.elements.push(duplicate);

        let err = validate_preset(&preset).unwrap_err();
        assert_eq!(err.field, "elements[1].id");
        assert!(err.reason.contains("duplicate"));
    }

    #[test]
    fn preset_name_rules() {
        assert!(validate_preset_name("").is_err());
        assert!(validate_preset_name("   ").is_err());
        assert!(validate_preset_name("Aim").is_ok());
        assert!(validate_preset_name(&"a".repeat(64)).is_ok());
        assert!(validate_preset_name(&"a".repeat(65)).is_err());
    }

    #[test]
    fn preset_id_rules() {
        assert!(validate_preset_id(&PresetId::new("abc-123_XYZ")).is_ok());
        assert!(validate_preset_id(&PresetId::new("")).is_err());
        assert!(validate_preset_id(&PresetId::new("bad id")).is_err());
        assert!(validate_preset_id(&PresetId::new("bad/id")).is_err());
        assert!(validate_preset_id(&PresetId::new("a".repeat(129))).is_err());
    }

    #[test]
    fn beam_rejects_non_finite_and_out_of_range() {
        let mut beam = valid_beam();
        beam.length_px = f32::NAN;
        assert_eq!(validate_beam(&beam).unwrap_err().field, "length_px");

        let mut beam = valid_beam();
        beam.length_px = 4096.1;
        assert_eq!(validate_beam(&beam).unwrap_err().field, "length_px");

        let mut beam = valid_beam();
        beam.thickness_px = 0.0;
        assert_eq!(validate_beam(&beam).unwrap_err().field, "thickness_px");

        let mut beam = valid_beam();
        beam.distance_px = 8192.1;
        assert_eq!(validate_beam(&beam).unwrap_err().field, "distance_px");

        let mut beam = valid_beam();
        beam.angle_deg = f32::INFINITY;
        assert_eq!(validate_beam(&beam).unwrap_err().field, "angle_deg");

        let mut beam = valid_beam();
        beam.rotation_deg = f32::NAN;
        assert_eq!(validate_beam(&beam).unwrap_err().field, "rotation_deg");

        let mut beam = valid_beam();
        beam.opacity = 1.5;
        assert_eq!(validate_beam(&beam).unwrap_err().field, "opacity");

        let mut beam = valid_beam();
        beam.corner_radius_px = 3.0;
        assert_eq!(validate_beam(&beam).unwrap_err().field, "corner_radius_px");

        let mut beam = valid_beam();
        beam.stroke = Some(Stroke {
            thickness_px: 65.0,
            ..valid_stroke()
        });
        assert_eq!(
            validate_beam(&beam).unwrap_err().field,
            "stroke.thickness_px"
        );
    }

    #[test]
    fn center_rejects_non_finite_and_out_of_range() {
        let mut center = valid_center();
        center.width_px = 1025.0;
        assert_eq!(validate_center(&center).unwrap_err().field, "width_px");

        let mut center = valid_center();
        center.height_px = f32::NAN;
        assert_eq!(validate_center(&center).unwrap_err().field, "height_px");

        let mut center = valid_center();
        center.opacity = -0.1;
        assert_eq!(validate_center(&center).unwrap_err().field, "opacity");

        let mut center = valid_center();
        center.shape = CenterShape::RoundedRect {
            corner_radius_px: 5.0,
        };
        assert_eq!(
            validate_center(&center).unwrap_err().field,
            "corner_radius_px"
        );

        let mut center = valid_center();
        center.stroke = Some(Stroke {
            opacity: 2.0,
            ..valid_stroke()
        });
        assert_eq!(
            validate_center(&center).unwrap_err().field,
            "stroke.opacity"
        );
    }

    #[test]
    fn image_beam_rejects_non_finite_and_out_of_range() {
        let mut beam = valid_image_beam();
        beam.size_px.x = 0.0;
        assert_eq!(validate_image_beam(&beam).unwrap_err().field, "size_px.x");

        let mut beam = valid_image_beam();
        beam.size_px.y = 4097.0;
        assert_eq!(validate_image_beam(&beam).unwrap_err().field, "size_px.y");

        let mut beam = valid_image_beam();
        beam.anchor_norm.y = 1.1;
        assert_eq!(
            validate_image_beam(&beam).unwrap_err().field,
            "anchor_norm.y"
        );

        let mut beam = valid_image_beam();
        beam.position_px.x = f32::INFINITY;
        assert_eq!(
            validate_image_beam(&beam).unwrap_err().field,
            "position_px.x"
        );

        let mut beam = valid_image_beam();
        beam.rotation_deg = f32::NAN;
        assert_eq!(
            validate_image_beam(&beam).unwrap_err().field,
            "rotation_deg"
        );

        let mut beam = valid_image_beam();
        beam.opacity = 1.5;
        assert_eq!(validate_image_beam(&beam).unwrap_err().field, "opacity");
    }

    #[test]
    fn preset_reports_prefixed_fields() {
        let mut preset = valid_preset();
        preset.name = String::new();
        assert_eq!(validate_preset(&preset).unwrap_err().field, "preset.name");

        let mut preset = valid_preset();
        preset.id = PresetId::new("");
        assert_eq!(validate_preset(&preset).unwrap_err().field, "preset.id");

        let mut preset = valid_preset();
        preset.elements[0].kind = ElementKind::Beam(Beam {
            thickness_px: 0.0,
            ..valid_beam()
        });
        assert_eq!(
            validate_preset(&preset).unwrap_err().field,
            "elements[0].thickness_px"
        );

        let mut preset = valid_preset();
        preset.center.width_px = f32::NAN;
        assert_eq!(
            validate_preset(&preset).unwrap_err().field,
            "center.width_px"
        );

        let mut preset = valid_preset();
        preset.elements[0].kind = ElementKind::ImageBeam(valid_image_beam());
        assert!(validate_preset(&preset).is_ok());
    }

    #[test]
    fn hotkey_vk_rules() {
        assert!(validate_hotkey(&HotkeyConfig::default().open_editor).is_ok());
        assert!(validate_hotkey(&Hotkey {
            modifiers: HotkeyModifiers::CTRL,
            vk: 0x41,
        })
        .is_ok());
        assert!(validate_hotkey(&Hotkey {
            modifiers: HotkeyModifiers::CTRL,
            vk: 0,
        })
        .is_err());
        assert!(validate_hotkey(&Hotkey {
            modifiers: HotkeyModifiers::CTRL,
            vk: 0x10,
        })
        .is_err());
        assert!(validate_hotkey(&Hotkey {
            modifiers: HotkeyModifiers::CTRL,
            vk: 0x01,
        })
        .is_err());
        assert!(validate_hotkey(&Hotkey {
            modifiers: HotkeyModifiers::CTRL,
            vk: 0xFF,
        })
        .is_err());

        assert!(is_valid_vk(0x20));
        assert!(is_valid_vk(0x30));
        assert!(is_valid_vk(0x70));
        assert!(!is_valid_vk(0x00));
        assert!(!is_valid_vk(0x0A));
        assert!(!is_valid_vk(0x5B));
        assert!(!is_valid_vk(0xA0));
    }

    #[test]
    fn default_settings_are_valid() {
        assert!(validate_settings(&AppSettings::default()).is_ok());
    }

    #[test]
    fn settings_reject_duplicate_hotkeys() {
        let mut settings = AppSettings::default();
        settings.hotkeys.toggle_overlay = settings.hotkeys.open_editor;
        assert_eq!(validate_settings(&settings).unwrap_err().field, "hotkeys");
    }

    #[test]
    fn settings_reject_invalid_hotkey_slot() {
        let mut settings = AppSettings::default();
        settings.hotkeys.open_editor.vk = 0;
        assert_eq!(
            validate_settings(&settings).unwrap_err().field,
            "hotkeys.open_editor.vk"
        );
    }

    #[test]
    fn settings_reject_invalid_zoom() {
        let mut settings = AppSettings::default();
        settings.editor.zoom = 0.0;
        assert_eq!(
            validate_settings(&settings).unwrap_err().field,
            "editor.zoom"
        );

        settings.editor.zoom = f32::NAN;
        assert_eq!(
            validate_settings(&settings).unwrap_err().field,
            "editor.zoom"
        );

        settings.editor.zoom = f32::INFINITY;
        assert_eq!(
            validate_settings(&settings).unwrap_err().field,
            "editor.zoom"
        );
    }

    #[test]
    fn settings_reject_invalid_last_preset() {
        let settings = AppSettings {
            last_preset: Some(PresetId::new("bad id")),
            ..AppSettings::default()
        };
        assert_eq!(
            validate_settings(&settings).unwrap_err().field,
            "last_preset.id"
        );
    }

    #[test]
    fn settings_reject_invalid_monitor_fallback() {
        let settings = AppSettings {
            selected_monitor_rect: Some((0, 0, 0, 100)),
            ..AppSettings::default()
        };
        assert_eq!(
            validate_settings(&settings).unwrap_err().field,
            "selected_monitor_rect"
        );
    }
}
