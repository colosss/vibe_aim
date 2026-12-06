//! Coverage and golden-pixel tests for the CPU renderer.
//!
//! Golden expectations are hand-computable for small presets: every coordinate
//! is a whole or half CS pixel, so the visible result is unambiguous. These
//! tests pin the documented semantics: empty composition, beam geometry, stroke
//! outside fill, image anchor mapping, center-on-top, crisp/AA thresholds,
//! premultiplied output, determinism, and the shared `render`/`render_bounds`
//! layout.

use std::sync::Arc;

use vibe_core::bounds::Bounds;
use vibe_core::ids::{AssetId, ElementId, PresetId};
use vibe_core::image::{AimImage, AssetCache, DecodedImage, RenderError, RenderOptions};
use vibe_core::model::{
    Beam, CenterDot, CenterShape, EdgeMode, Element, ElementKind, ImageBeam, Preset, Stroke,
};
use vibe_core::units::{Rgba, Vec2};

use crate::bounds::validate_work_budget;
use crate::{render, render_bounds};

const RED: Rgba = Rgba {
    r: 255,
    g: 0,
    b: 0,
    a: 255,
};
const GREEN: Rgba = Rgba {
    r: 0,
    g: 255,
    b: 0,
    a: 255,
};
const BLUE: Rgba = Rgba {
    r: 0,
    g: 0,
    b: 255,
    a: 255,
};
const WHITE: Rgba = Rgba {
    r: 255,
    g: 255,
    b: 255,
    a: 255,
};
const CLEAR: Rgba = Rgba {
    r: 0,
    g: 0,
    b: 0,
    a: 0,
};

fn hidden_center() -> CenterDot {
    CenterDot {
        visible: false,
        shape: CenterShape::Ellipse,
        width_px: 0.0,
        height_px: 0.0,
        color: CLEAR,
        opacity: 0.0,
        stroke: None,
    }
}

fn ellipse_center(width_px: f32, height_px: f32, color: Rgba) -> CenterDot {
    CenterDot {
        visible: true,
        shape: CenterShape::Ellipse,
        width_px,
        height_px,
        color,
        opacity: 1.0,
        stroke: None,
    }
}

fn preset(center: CenterDot, elements: Vec<Element>, edge_mode: EdgeMode) -> Preset {
    Preset {
        schema_version: 1,
        id: PresetId("test".to_string()),
        name: "test".to_string(),
        center,
        elements,
        edge_mode,
    }
}

fn beam_element(id: u32, beam: Beam) -> Element {
    Element {
        id: ElementId(id),
        visible: true,
        kind: ElementKind::Beam(beam),
    }
}

fn beam(angle_deg: f32, distance_px: f32, length_px: f32, thickness_px: f32, color: Rgba) -> Beam {
    Beam {
        length_px,
        thickness_px,
        color,
        opacity: 1.0,
        stroke: None,
        angle_deg,
        distance_px,
        rotation_deg: 0.0,
        corner_radius_px: 0.0,
    }
}

fn options(supersample: u8) -> RenderOptions {
    RenderOptions { supersample }
}

fn pixel(image: &AimImage, x: usize, y: usize) -> [u8; 4] {
    let index = (y * image.width as usize + x) * 4;
    [
        image.pixels[index],
        image.pixels[index + 1],
        image.pixels[index + 2],
        image.pixels[index + 3],
    ]
}

#[test]
fn empty_composition_is_transparent_one_pixel() {
    let p = preset(hidden_center(), Vec::new(), EdgeMode::AntiAliased);
    let assets = AssetCache::new();

    let image = render(&p, &options(4), &assets).expect("empty render");
    assert_eq!(image.width, 1);
    assert_eq!(image.height, 1);
    assert_eq!(image.stride, 4);
    assert_eq!(image.pixels, vec![0, 0, 0, 0]);
    assert_eq!(image.origin_offset, (-0.5, -0.5));

    let bounds = render_bounds(&p, &assets).expect("empty bounds");
    assert_eq!(
        bounds,
        Bounds {
            min: Vec2 { x: -0.5, y: -0.5 },
            max: Vec2 { x: 0.5, y: 0.5 },
        }
    );
}

#[test]
fn invisible_elements_are_ignored() {
    let mut element = beam_element(1, beam(0.0, 0.0, 2.0, 2.0, GREEN));
    element.visible = false;
    let p = preset(hidden_center(), vec![element], EdgeMode::AntiAliased);

    let image = render(&p, &options(4), &AssetCache::new()).expect("render");
    assert_eq!((image.width, image.height), (1, 1));
    assert_eq!(image.pixels, vec![0, 0, 0, 0]);
}

#[test]
fn center_ellipse_matches_golden_pixels() {
    let p = preset(ellipse_center(2.0, 2.0, RED), Vec::new(), EdgeMode::Crisp);
    let image = render(&p, &options(1), &AssetCache::new()).expect("render");

    assert_eq!((image.width, image.height), (4, 4));
    assert_eq!(image.origin_offset, (-2.0, -2.0));
    assert_eq!(pixel(&image, 1, 1), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 2, 1), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 1, 2), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 2, 2), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 0, 0), [0, 0, 0, 0]);
    assert_eq!(pixel(&image, 3, 3), [0, 0, 0, 0]);
}

#[test]
fn beam_matches_golden_pixels() {
    let p = preset(
        hidden_center(),
        vec![beam_element(1, beam(0.0, 0.0, 2.0, 2.0, GREEN))],
        EdgeMode::Crisp,
    );
    let image = render(&p, &options(1), &AssetCache::new()).expect("render");

    assert_eq!((image.width, image.height), (4, 4));
    assert_eq!(image.origin_offset, (-1.0, -2.0));
    for y in 1..3 {
        for x in 1..3 {
            assert_eq!(pixel(&image, x, y), [0, 255, 0, 255], "at ({x},{y})");
        }
    }
    assert_eq!(pixel(&image, 0, 1), [0, 0, 0, 0]);
    assert_eq!(pixel(&image, 3, 2), [0, 0, 0, 0]);
}

#[test]
fn stroke_is_drawn_outside_the_fill() {
    let mut b = beam(0.0, 0.0, 2.0, 2.0, GREEN);
    b.stroke = Some(Stroke {
        color: RED,
        opacity: 1.0,
        thickness_px: 1.0,
    });
    let p = preset(hidden_center(), vec![beam_element(1, b)], EdgeMode::Crisp);
    let image = render(&p, &options(1), &AssetCache::new()).expect("render");

    assert_eq!((image.width, image.height), (6, 6));
    assert_eq!(image.origin_offset, (-2.0, -3.0));
    // Fill inside the beam rectangle.
    assert_eq!(pixel(&image, 2, 3), [0, 255, 0, 255]);
    // Stroke below and to the left of the fill.
    assert_eq!(pixel(&image, 2, 4), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 1, 3), [255, 0, 0, 255]);
    // Outside the stroke ring.
    assert_eq!(pixel(&image, 2, 5), [0, 0, 0, 0]);
}

#[test]
fn image_beam_matches_golden_pixels() {
    let id = AssetId(7);
    let mut assets = AssetCache::new();
    let decoded = DecodedImage {
        width: 2,
        height: 2,
        rgba: vec![
            255, 0, 0, 255, // (0, 0) red
            0, 255, 0, 255, // (1, 0) green
            0, 0, 255, 255, // (0, 1) blue
            255, 255, 255, 255, // (1, 1) white
        ],
    };
    assets.insert(id, Arc::new(decoded));

    let image_beam = ImageBeam {
        asset: id,
        size_px: Vec2 { x: 2.0, y: 2.0 },
        anchor_norm: Vec2 { x: 0.5, y: 0.5 },
        position_px: Vec2 { x: 0.0, y: 0.0 },
        rotation_deg: 0.0,
        opacity: 1.0,
    };
    let element = Element {
        id: ElementId(1),
        visible: true,
        kind: ElementKind::ImageBeam(image_beam),
    };
    let p = preset(hidden_center(), vec![element], EdgeMode::Crisp);
    let image = render(&p, &options(1), &assets).expect("render");

    assert_eq!((image.width, image.height), (4, 4));
    assert_eq!(image.origin_offset, (-2.0, -2.0));
    assert_eq!(pixel(&image, 1, 1), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 2, 1), [0, 255, 0, 255]);
    assert_eq!(pixel(&image, 1, 2), [0, 0, 255, 255]);
    assert_eq!(pixel(&image, 2, 2), [255, 255, 255, 255]);
    assert_eq!(pixel(&image, 0, 0), [0, 0, 0, 0]);
}

#[test]
fn image_opacity_scales_alpha() {
    let id = AssetId(9);
    let mut assets = AssetCache::new();
    assets.insert(
        id,
        Arc::new(DecodedImage {
            width: 1,
            height: 1,
            rgba: vec![255, 255, 255, 255],
        }),
    );

    let image_beam = ImageBeam {
        asset: id,
        size_px: Vec2 { x: 2.0, y: 2.0 },
        anchor_norm: Vec2 { x: 0.5, y: 0.5 },
        position_px: Vec2 { x: 0.0, y: 0.0 },
        rotation_deg: 0.0,
        opacity: 0.5,
    };
    let element = Element {
        id: ElementId(1),
        visible: true,
        kind: ElementKind::ImageBeam(image_beam),
    };
    let p = preset(hidden_center(), vec![element], EdgeMode::Crisp);
    let image = render(&p, &options(1), &assets).expect("render");

    // Half-alpha white: premultiplied channels equal alpha.
    assert_eq!(pixel(&image, 1, 1), [128, 128, 128, 128]);
}

#[test]
fn stroke_does_not_fill_the_interior() {
    let mut b = beam(0.0, 0.0, 2.0, 2.0, CLEAR);
    b.stroke = Some(Stroke {
        color: RED,
        opacity: 1.0,
        thickness_px: 1.0,
    });
    let p = preset(hidden_center(), vec![beam_element(1, b)], EdgeMode::Crisp);
    let image = render(&p, &options(1), &AssetCache::new()).expect("render");

    assert_eq!((image.width, image.height), (6, 6));
    // The transparent fill interior stays transparent; only the ring is drawn.
    assert_eq!(pixel(&image, 2, 3), [0, 0, 0, 0]);
    assert_eq!(pixel(&image, 2, 4), [255, 0, 0, 255]);
}

#[test]
fn beam_opacity_scales_fill_alpha() {
    let mut b = beam(0.0, 0.0, 2.0, 2.0, GREEN);
    b.opacity = 0.5;
    let p = preset(hidden_center(), vec![beam_element(1, b)], EdgeMode::Crisp);
    let image = render(&p, &options(1), &AssetCache::new()).expect("render");

    assert_eq!(pixel(&image, 1, 1), [0, 128, 0, 128]);
}

#[test]
fn invisible_missing_asset_is_ignored() {
    let image_beam = ImageBeam {
        asset: AssetId(77),
        size_px: Vec2 { x: 4.0, y: 4.0 },
        anchor_norm: Vec2 { x: 0.5, y: 0.5 },
        position_px: Vec2 { x: 0.0, y: 0.0 },
        rotation_deg: 0.0,
        opacity: 1.0,
    };
    let element = Element {
        id: ElementId(1),
        visible: false,
        kind: ElementKind::ImageBeam(image_beam),
    };
    let p = preset(hidden_center(), vec![element], EdgeMode::AntiAliased);

    let image = render(&p, &options(1), &AssetCache::new()).expect("render");
    assert_eq!((image.width, image.height), (1, 1));
}

#[test]
fn missing_asset_is_reported() {
    let image_beam = ImageBeam {
        asset: AssetId(42),
        size_px: Vec2 { x: 4.0, y: 4.0 },
        anchor_norm: Vec2 { x: 0.5, y: 0.5 },
        position_px: Vec2 { x: 0.0, y: 0.0 },
        rotation_deg: 0.0,
        opacity: 1.0,
    };
    let p = preset(
        hidden_center(),
        vec![Element {
            id: ElementId(1),
            visible: true,
            kind: ElementKind::ImageBeam(image_beam),
        }],
        EdgeMode::AntiAliased,
    );
    let assets = AssetCache::new();

    assert_eq!(
        render(&p, &options(1), &assets),
        Err(RenderError::MissingAsset(AssetId(42)))
    );
    assert_eq!(
        render_bounds(&p, &assets),
        Err(RenderError::MissingAsset(AssetId(42)))
    );
}

#[test]
fn oversized_composition_is_rejected_before_allocation() {
    let p = preset(
        ellipse_center(40_000.0, 10.0, RED),
        Vec::new(),
        EdgeMode::Crisp,
    );
    let assets = AssetCache::new();

    match render(&p, &options(1), &assets) {
        Err(RenderError::TooLarge { .. }) => {}
        other => panic!("expected TooLarge, got {other:?}"),
    }
    match render_bounds(&p, &assets) {
        Err(RenderError::TooLarge { .. }) => {}
        other => panic!("expected TooLarge, got {other:?}"),
    }
}

#[test]
fn invalid_supersample_is_rejected() {
    let p = preset(
        ellipse_center(2.0, 2.0, RED),
        Vec::new(),
        EdgeMode::AntiAliased,
    );
    let assets = AssetCache::new();

    assert_eq!(
        render(&p, &options(0), &assets),
        Err(RenderError::InvalidGeometry {
            field: "supersample"
        })
    );
    assert_eq!(
        render(&p, &options(5), &assets),
        Err(RenderError::InvalidGeometry {
            field: "supersample"
        })
    );
}

#[test]
fn invalid_geometry_is_reported_without_panicking() {
    let mut b = beam(0.0, 0.0, 2.0, 2.0, GREEN);
    b.length_px = f32::NAN;
    let p = preset(
        hidden_center(),
        vec![beam_element(1, b)],
        EdgeMode::AntiAliased,
    );

    assert_eq!(
        render(&p, &options(1), &AssetCache::new()),
        Err(RenderError::InvalidGeometry { field: "length_px" })
    );
}

#[test]
fn anti_aliasing_produces_partial_coverage_and_crisp_thresholds() {
    let b = beam(0.0, 0.25, 1.0, 1.0, GREEN);
    let assets = AssetCache::new();

    let anti_aliased = render(
        &preset(
            hidden_center(),
            vec![beam_element(1, b.clone())],
            EdgeMode::AntiAliased,
        ),
        &options(4),
        &assets,
    )
    .expect("anti-aliased render");
    let crisp = render(
        &preset(hidden_center(), vec![beam_element(1, b)], EdgeMode::Crisp),
        &options(4),
        &assets,
    )
    .expect("crisp render");

    assert_eq!(
        (anti_aliased.width, anti_aliased.height),
        (crisp.width, crisp.height)
    );

    let mut has_partial = false;
    for y in 0..anti_aliased.height as usize {
        for x in 0..anti_aliased.width as usize {
            let alpha = pixel(&anti_aliased, x, y)[3];
            if alpha != 0 && alpha != 255 {
                has_partial = true;
            }
            let crisp_alpha = pixel(&crisp, x, y)[3];
            assert!(
                crisp_alpha == 0 || crisp_alpha == 255,
                "crisp alpha {crisp_alpha} is not binary at ({x},{y})"
            );
        }
    }
    assert!(has_partial, "expected partial alpha in anti-aliased output");
}

#[test]
fn render_is_deterministic_and_premultiplied() {
    let id = AssetId(3);
    let mut assets = AssetCache::new();
    assets.insert(
        id,
        Arc::new(DecodedImage {
            width: 2,
            height: 2,
            rgba: vec![
                200, 100, 50, 128, 10, 20, 30, 255, 255, 255, 255, 64, 0, 0, 0, 0,
            ],
        }),
    );

    let mut b = beam(
        37.0,
        3.0,
        10.0,
        2.0,
        Rgba {
            r: 255,
            g: 0,
            b: 0,
            a: 200,
        },
    );
    b.opacity = 0.5;
    b.corner_radius_px = 1.0;
    b.stroke = Some(Stroke {
        color: BLUE,
        opacity: 0.75,
        thickness_px: 1.5,
    });
    let image_beam = ImageBeam {
        asset: id,
        size_px: Vec2 { x: 6.0, y: 4.0 },
        anchor_norm: Vec2 { x: 0.25, y: 0.75 },
        position_px: Vec2 { x: 2.0, y: -1.0 },
        rotation_deg: 20.0,
        opacity: 0.8,
    };
    let elements = vec![
        beam_element(1, b),
        Element {
            id: ElementId(2),
            visible: true,
            kind: ElementKind::ImageBeam(image_beam),
        },
    ];
    let p = preset(
        ellipse_center(3.0, 2.0, WHITE),
        elements,
        EdgeMode::AntiAliased,
    );

    let first = render(&p, &options(4), &assets).expect("first render");
    let second = render(&p, &options(4), &assets).expect("second render");
    assert_eq!(first, second);

    for chunk in first.pixels.as_chunks::<4>().0 {
        let alpha = chunk[3];
        assert!(
            chunk[0] <= alpha && chunk[1] <= alpha && chunk[2] <= alpha,
            "premultiplied invariant broken: {chunk:?}"
        );
    }
}

#[test]
fn axis_aligned_beam_is_vertically_symmetric() {
    let p = preset(
        hidden_center(),
        vec![beam_element(1, beam(0.0, 0.0, 2.0, 2.0, GREEN))],
        EdgeMode::AntiAliased,
    );
    let image = render(&p, &options(1), &AssetCache::new()).expect("render");

    let width = image.width as usize;
    let height = image.height as usize;
    for y in 0..height {
        for x in 0..width {
            assert_eq!(
                pixel(&image, x, y),
                pixel(&image, x, height - 1 - y),
                "not symmetric at ({x},{y})"
            );
        }
    }
}

#[test]
fn center_is_drawn_on_top_of_elements() {
    let p = preset(
        ellipse_center(2.0, 2.0, GREEN),
        vec![beam_element(1, beam(0.0, -2.0, 4.0, 4.0, RED))],
        EdgeMode::Crisp,
    );
    let image = render(&p, &options(1), &AssetCache::new()).expect("render");

    assert_eq!(image.origin_offset, (-3.0, -3.0));
    // Center wins where both cover the pixel.
    assert_eq!(pixel(&image, 2, 2), [0, 255, 0, 255]);
    // Beam only.
    assert_eq!(pixel(&image, 1, 1), [255, 0, 0, 255]);
}

#[test]
fn render_and_bounds_agree_on_size_and_origin() {
    let p = preset(
        ellipse_center(5.0, 3.0, RED),
        vec![beam_element(1, beam(30.0, 4.0, 6.0, 1.5, GREEN))],
        EdgeMode::AntiAliased,
    );
    let assets = AssetCache::new();
    let bounds = render_bounds(&p, &assets).expect("bounds");

    // Preview and overlay may pick different supersampling factors; the layout
    // must not depend on it.
    for supersample in 1..=4 {
        let image = render(&p, &options(supersample), &assets).expect("render");
        assert_eq!(
            bounds.min.x, image.origin_offset.0,
            "supersample {supersample}"
        );
        assert_eq!(
            bounds.min.y, image.origin_offset.1,
            "supersample {supersample}"
        );
        assert_eq!(
            bounds.max.x - bounds.min.x,
            image.width as f32,
            "supersample {supersample}"
        );
        assert_eq!(
            bounds.max.y - bounds.min.y,
            image.height as f32,
            "supersample {supersample}"
        );
    }
}

#[test]
fn default_options_match_explicit_four_samples() {
    // The overlay renders with `RenderOptions::default()`; the preview can pick
    // the same 4x value explicitly. Both must produce identical bytes.
    let p = preset(
        ellipse_center(2.0, 2.0, RED),
        Vec::new(),
        EdgeMode::AntiAliased,
    );
    let assets = AssetCache::new();

    let default = render(&p, &RenderOptions::default(), &assets).expect("default render");
    let explicit = render(&p, &options(4), &assets).expect("explicit render");
    assert_eq!(default, explicit);
}

#[test]
fn supersample_four_accepts_large_final_buffer() {
    // A 2048 px center aligns to a 2050x2050 final buffer (~16.8 MiB). At 4x
    // supersampling the old phantom-intermediate check would have demanded
    // ~257 MiB and rejected it; the rasterizer only loops samples per pixel.
    // The center is fully transparent, so this exercises allocation and limit
    // checking without per-sample work.
    let p = preset(
        ellipse_center(2048.0, 2048.0, CLEAR),
        Vec::new(),
        EdgeMode::Crisp,
    );
    let image = render(&p, &options(4), &AssetCache::new()).expect("4x render");

    assert_eq!((image.width, image.height), (2050, 2050));
    assert_eq!(image.origin_offset, (-1025.0, -1025.0));
    assert_eq!(image.pixels.len(), 2050 * 2050 * 4);
    assert!(image.pixels.iter().all(|&byte| byte == 0));
}

#[test]
fn overflowing_visible_bounds_are_reported() {
    // Fields are finite, but the computed bounds overflow to infinity. This must
    // stay an error instead of silently collapsing to the empty 1x1 buffer.
    let p = preset(
        hidden_center(),
        vec![beam_element(1, beam(0.0, f32::MAX, f32::MAX, 2.0, GREEN))],
        EdgeMode::Crisp,
    );
    let assets = AssetCache::new();

    assert_eq!(
        render_bounds(&p, &assets),
        Err(RenderError::InvalidGeometry { field: "bounds" })
    );
    assert_eq!(
        render(&p, &options(1), &assets),
        Err(RenderError::InvalidGeometry { field: "bounds" })
    );
}

#[test]
fn render_work_budget_admits_4096_at_4x_with_eight_layers() {
    // 4096² pixels × 4² samples × 8 layers = 2^31 = 2,147,483,648 evaluations,
    // which the documented budget must keep possible. Rasterizing this case is
    // far too slow for a unit test, so the gate is exercised directly.
    assert_eq!(validate_work_budget(4096, 4096, 4, 8), Ok(()));
}

#[test]
fn render_work_budget_rejects_16384_at_4x() {
    // 16384² pixels × 4² samples × 1 layer = 2^32 = 4,294,967,296, above the
    // budget even with a single layer.
    assert!(matches!(
        validate_work_budget(16_384, 16_384, 4, 1),
        Err(RenderError::InvalidGeometry {
            field: "work_budget"
        })
    ));
}

#[test]
fn render_work_budget_uses_checked_arithmetic() {
    // A pathological size must not wrap into a false negative.
    assert!(matches!(
        validate_work_budget(u32::MAX, u32::MAX, 4, usize::MAX),
        Err(RenderError::InvalidGeometry {
            field: "work_budget"
        })
    ));
}

#[test]
fn large_multi_layer_composition_is_rejected_before_rasterization() {
    // A 5000 px center aligns to a 5002x5002 final buffer (~100 MiB, inside the
    // byte limit). With the center fill plus seven beam fills (eight layers) at
    // 4x, the rasterizer would evaluate >3e9 sample-layer tests, so the work
    // budget must reject the render before allocation and rasterization.
    let elements = (0..7)
        .map(|id| beam_element(id, beam(0.0, 0.0, 2.0, 2.0, GREEN)))
        .collect();
    let p = preset(
        ellipse_center(5000.0, 5000.0, RED),
        elements,
        EdgeMode::Crisp,
    );

    assert_eq!(
        render(&p, &options(4), &AssetCache::new()),
        Err(RenderError::InvalidGeometry {
            field: "work_budget"
        })
    );
}
