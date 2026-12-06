//! Preview texture cache and zoom/grid presentation.
//!
//! The preview uses the same `vibe_render::render` output as the overlay, with
//! the same default [`RenderOptions`]. The cache key is
//! `(local_revision, selected_monitor, assets)`; zoom, grid, and 1:1 are
//! presentation-only and never re-render.
//!
//! Display scaling is expressed in physical device pixels: 1:1 shows one
//! rendered pixel per physical screen pixel, and zoom multiplies that by the
//! slider value. egui paints in points, so the physical magnification is
//! divided by `pixels_per_point` before it reaches the painter, the grid, and
//! the click-to-composition mapping.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use egui::{
    Color32, ColorImage, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2,
};
use vibe_core::image::{AimImage, AssetCache, AssetProvider, RenderOptions};
use vibe_core::model::{ElementKind, Preset};
use vibe_core::monitor::MonitorId;
use vibe_core::units::Vec2 as CoreVec2;

use crate::state::UiState;

const PAD: f32 = 24.0;

#[derive(Clone, Debug, PartialEq, Eq)]
struct PreviewKey {
    revision: u64,
    monitor: Option<MonitorId>,
    assets_ptr: usize,
}

/// Cached preview texture plus the composition-space origin of its top-left
/// pixel. `origin` is needed to translate clicks back to composition space.
#[derive(Default)]
pub struct PreviewCache {
    key: Option<PreviewKey>,
    texture: Option<TextureHandle>,
    pub width: u32,
    pub height: u32,
    pub origin: (f32, f32),
    pub error: Option<String>,
}

impl PreviewCache {
    fn ensure(
        &mut self,
        ctx: &egui::Context,
        preset: &Preset,
        assets: &Arc<AssetCache>,
        key: PreviewKey,
    ) {
        if self.key.as_ref() == Some(&key) {
            return;
        }

        let revision = key.revision;
        self.key = Some(key);

        // Use the same options as the controller's overlay render so the
        // preview buffer matches the overlay exactly; there is no preview-only
        // supersample override.
        let options = RenderOptions::default();
        let provider: &dyn AssetProvider = assets.as_ref();

        // The renderer is owned by another crate and may still be a stub during
        // parallel development. Never let that panic the editor process.
        let result = catch_unwind(AssertUnwindSafe(|| {
            vibe_render::render(preset, &options, provider)
        }));

        match result {
            Ok(Ok(image)) => self.upload(ctx, revision, image),
            Ok(Err(error)) => {
                self.texture = None;
                self.error = Some(error.to_string());
            }
            Err(payload) => {
                self.texture = None;
                self.error = Some(format!("Renderer unavailable: {}", panic_message(payload)));
            }
        }
    }

    fn upload(&mut self, ctx: &egui::Context, revision: u64, image: AimImage) {
        let AimImage {
            width,
            height,
            stride,
            pixels: source,
            origin_offset,
            ..
        } = image;

        if width == 0 || height == 0 {
            self.texture = None;
            self.error = Some("Renderer returned an empty image.".to_string());
            return;
        }

        let max_texture_side = ctx.input(|input| input.max_texture_side);
        if width as usize > max_texture_side || height as usize > max_texture_side {
            self.texture = None;
            self.error = Some(format!(
                "Preview is {width}x{height}, larger than the GPU texture limit ({max_texture_side})."
            ));
            return;
        }

        let row_bytes = width as usize * 4;
        let stride = stride as usize;
        let pixels = if stride == row_bytes {
            source
        } else {
            let Some(required) = stride.checked_mul(height as usize) else {
                self.texture = None;
                self.error = Some("Renderer returned an invalid stride.".to_string());
                return;
            };
            if stride < row_bytes || source.len() < required {
                self.texture = None;
                self.error = Some("Renderer returned a truncated buffer.".to_string());
                return;
            }
            let mut packed = Vec::with_capacity(row_bytes * height as usize);
            for row in source.chunks_exact(stride).take(height as usize) {
                packed.extend_from_slice(&row[..row_bytes]);
            }
            packed
        };

        if pixels.len() != row_bytes * height as usize {
            self.texture = None;
            self.error = Some("Renderer returned a buffer with the wrong size.".to_string());
            return;
        }

        // The renderer contract is premultiplied RGBA8, which is exactly what
        // egui's ColorImage expects.
        let color = ColorImage::from_rgba_premultiplied([width as usize, height as usize], &pixels);
        let texture_options = TextureOptions::NEAREST;
        if self.texture.is_none() {
            self.texture = Some(ctx.load_texture(
                format!("vibe-aim-preview-{revision}"),
                color,
                texture_options,
            ));
        } else if let Some(texture) = self.texture.as_mut() {
            texture.set(color, texture_options);
        }

        self.width = width;
        self.height = height;
        self.origin = origin_offset;
        self.error = None;
    }
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&'static str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown renderer panic".to_string()
    }
}

/// Guards against a zero, negative, or non-finite `pixels_per_point` reported
/// by a platform or test backend.
fn normalized_pixels_per_point(pixels_per_point: f32) -> f32 {
    if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
        pixels_per_point
    } else {
        1.0
    }
}

/// Points per rendered image pixel for a physical magnification.
///
/// 1:1 means one physical device pixel per image pixel; the zoom slider scales
/// that by `zoom` physical pixels. egui paints in points, so the physical
/// magnification is divided by `pixels_per_point`.
fn scale_points_per_pixel(one_to_one: bool, zoom: f32, pixels_per_point: f32) -> f32 {
    let magnification = if one_to_one { 1.0 } else { zoom };
    magnification / normalized_pixels_per_point(pixels_per_point)
}

/// Physical zoom (magnification) that fits an image into the available area.
fn fit_zoom(available: Vec2, width_px: f32, height_px: f32, pixels_per_point: f32) -> f32 {
    let pixels_per_point = normalized_pixels_per_point(pixels_per_point);
    let scale_x = (available.x - 2.0 * PAD) / width_px;
    let scale_y = (available.y - 2.0 * PAD) / height_px;
    let points_per_pixel = scale_x.min(scale_y);
    (points_per_pixel * pixels_per_point).clamp(0.1, 16.0)
}

/// Draws the preview and returns a click in composition-space coordinates when
/// the user clicked inside the rendered image.
pub fn show(ui: &mut egui::Ui, state: &mut UiState) -> Option<CoreVec2> {
    let mut fit_clicked = false;

    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut state.one_to_one, "1:1")
            .on_hover_text("Show one rendered pixel per physical screen pixel");
        ui.add_enabled_ui(!state.one_to_one, |ui| {
            ui.add(egui::Slider::new(&mut state.zoom, 0.1..=16.0).text("Zoom"));
        });
        if ui.button("Fit").clicked() {
            fit_clicked = true;
        }
        ui.checkbox(&mut state.show_grid, "Grid")
            .on_hover_text("Pixel grid is drawn when each pixel covers at least 3 physical pixels");
        ui.checkbox(&mut state.show_center_guides, "Guides");
    });

    let key = PreviewKey {
        revision: state.local_revision,
        monitor: state.selected_monitor.clone(),
        assets_ptr: Arc::as_ptr(&state.assets) as usize,
    };

    {
        let preview = &mut state.preview;
        let working = &state.working;
        let assets = &state.assets;
        preview.ensure(ui.ctx(), working, assets, key);
    }

    let width_px = state.preview.width as f32;
    let height_px = state.preview.height as f32;
    let pixels_per_point = normalized_pixels_per_point(ui.ctx().pixels_per_point());

    if fit_clicked && width_px > 0.0 && height_px > 0.0 {
        let available = ui.available_size();
        state.zoom = fit_zoom(available, width_px, height_px, pixels_per_point);
        state.one_to_one = false;
    }

    if let Some(error) = &state.preview.error {
        ui.colored_label(Color32::from_rgb(235, 100, 100), error.as_str());
        return None;
    }

    let Some(texture) = state.preview.texture.as_ref().map(|texture| texture.id()) else {
        ui.label("Preview unavailable.");
        return None;
    };

    if width_px <= 0.0 || height_px <= 0.0 {
        return None;
    }

    let magnification = if state.one_to_one { 1.0 } else { state.zoom };
    let scale = scale_points_per_pixel(state.one_to_one, state.zoom, pixels_per_point);
    let origin = state.preview.origin;
    let show_grid = state.show_grid;
    let show_guides = state.show_center_guides;
    let anchor_active = state.anchor_pick.is_some();
    let anchor_marker = state
        .selected_element()
        .and_then(|element| match &element.kind {
            ElementKind::ImageBeam(beam) => Some((beam.position_px.x, beam.position_px.y)),
            ElementKind::Beam(_) => None,
        });

    egui::ScrollArea::both()
        .id_salt("va_preview_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let view = ui.clip_rect().size();
            let image_size = Vec2::new(width_px * scale, height_px * scale);
            let desired = image_size + Vec2::splat(PAD * 2.0);
            let canvas = desired.max(view);
            let (rect, response) = ui.allocate_exact_size(canvas, Sense::click());

            let offset = ((canvas - desired) * 0.5).max(Vec2::ZERO);
            let image_min = rect.min + offset + Vec2::splat(PAD);
            let image_rect = Rect::from_min_size(image_min, image_size);

            let painter = ui.painter();
            painter.rect_filled(image_rect, 0.0, Color32::from_gray(28));
            draw_checkerboard(painter, image_rect, ui.clip_rect());
            painter.image(
                texture,
                image_rect,
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            painter.rect_stroke(
                image_rect,
                0.0,
                Stroke::new(1.0, Color32::from_gray(90)),
                StrokeKind::Outside,
            );

            if show_grid && magnification >= 3.0 {
                draw_grid(
                    painter,
                    image_rect,
                    scale,
                    state.preview.width,
                    state.preview.height,
                    ui.clip_rect(),
                );
            }
            if show_guides {
                draw_guides(painter, rect, image_min, origin, scale);
            }
            if let Some((anchor_x, anchor_y)) = anchor_marker {
                let point = Pos2::new(
                    image_min.x + (anchor_x - origin.0) * scale,
                    image_min.y + (anchor_y - origin.1) * scale,
                );
                let marker_stroke = Stroke::new(1.5, Color32::from_rgb(255, 150, 40));
                painter.circle_stroke(point, 5.0, marker_stroke);
                painter.line_segment(
                    [point - Vec2::new(8.0, 0.0), point + Vec2::new(8.0, 0.0)],
                    marker_stroke,
                );
                painter.line_segment(
                    [point - Vec2::new(0.0, 8.0), point + Vec2::new(0.0, 8.0)],
                    marker_stroke,
                );
            }
            if anchor_active {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                if let Some(pointer) = response.hover_pos() {
                    let stroke = Stroke::new(1.0, Color32::from_rgb(255, 190, 60));
                    painter.vline(pointer.x, image_rect.y_range(), stroke);
                    painter.hline(image_rect.x_range(), pointer.y, stroke);
                }
            }

            if response.clicked() {
                let pointer = response
                    .interact_pointer_pos()
                    .filter(|pointer| image_rect.contains(*pointer));
                if let Some(pointer) = pointer {
                    return Some(CoreVec2 {
                        x: origin.0 + (pointer.x - image_min.x) / scale,
                        y: origin.1 + (pointer.y - image_min.y) / scale,
                    });
                }
            }
            None
        })
        .inner
}

fn draw_checkerboard(painter: &egui::Painter, image_rect: Rect, clip: Rect) {
    let area = image_rect.intersect(clip);
    if !area.is_positive() {
        return;
    }

    // Avoid a pathological number of quads for very large zoomed buffers.
    if area.width() * area.height() > 2_000_000.0 {
        painter.rect_filled(area, 0.0, Color32::from_gray(36));
        return;
    }

    let cell = 12.0;
    let mut y = area.top();
    let mut row = 0usize;
    while y < area.bottom() {
        let mut x = area.left();
        let mut column = 0usize;
        while x < area.right() {
            let cell_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::splat(cell)).intersect(area);
            if cell_rect.is_positive() {
                let color = if (row + column).is_multiple_of(2) {
                    Color32::from_gray(48)
                } else {
                    Color32::from_gray(36)
                };
                painter.rect_filled(cell_rect, 0.0, color);
            }
            x += cell;
            column += 1;
        }
        y += cell;
        row += 1;
    }
}

fn draw_grid(
    painter: &egui::Painter,
    image_rect: Rect,
    scale: f32,
    width: u32,
    height: u32,
    clip: Rect,
) {
    if width == 0 || height == 0 {
        return;
    }
    let area = image_rect.intersect(clip);
    if !area.is_positive() {
        return;
    }

    let stroke = Stroke::new(1.0, Color32::from_black_alpha(70));

    let first_x = (((area.left() - image_rect.left()) / scale).floor().max(0.0)) as u32;
    let last_x = (((area.right() - image_rect.left()) / scale).ceil()).min(width as f32) as u32;
    if last_x.saturating_sub(first_x) <= 4_000 {
        for index in first_x..=last_x {
            let x = image_rect.left() + index as f32 * scale;
            painter.vline(x, area.y_range(), stroke);
        }
    }

    let first_y = (((area.top() - image_rect.top()) / scale).floor().max(0.0)) as u32;
    let last_y = (((area.bottom() - image_rect.top()) / scale).ceil()).min(height as f32) as u32;
    if last_y.saturating_sub(first_y) <= 4_000 {
        for index in first_y..=last_y {
            let y = image_rect.top() + index as f32 * scale;
            painter.hline(area.x_range(), y, stroke);
        }
    }
}

fn draw_guides(
    painter: &egui::Painter,
    canvas: Rect,
    image_min: Pos2,
    origin: (f32, f32),
    scale: f32,
) {
    let center = Pos2::new(
        image_min.x - origin.0 * scale,
        image_min.y - origin.1 * scale,
    );
    let stroke = Stroke::new(1.0, Color32::from_rgb(80, 160, 255));
    painter.vline(center.x, canvas.y_range(), stroke);
    painter.hline(canvas.x_range(), center.y, stroke);
    painter.circle_filled(center, 2.0, Color32::from_rgb(80, 160, 255));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_to_one_maps_one_image_pixel_to_one_physical_pixel() {
        for pixels_per_point in [1.0_f32, 1.25, 1.5, 2.0] {
            let scale = scale_points_per_pixel(true, 9.0, pixels_per_point);
            let physical = scale * pixels_per_point;
            assert!(
                (physical - 1.0).abs() < 1e-6,
                "ppp {pixels_per_point}: physical {physical}"
            );
        }
    }

    #[test]
    fn zoom_is_a_physical_magnification() {
        for pixels_per_point in [1.0_f32, 1.25, 2.0] {
            let scale = scale_points_per_pixel(false, 4.0, pixels_per_point);
            let physical = scale * pixels_per_point;
            assert!(
                (physical - 4.0).abs() < 1e-6,
                "ppp {pixels_per_point}: physical {physical}"
            );
        }
    }

    #[test]
    fn invalid_pixels_per_point_falls_back_to_one() {
        for pixels_per_point in [0.0_f32, -2.0, f32::NAN, f32::INFINITY] {
            assert_eq!(scale_points_per_pixel(true, 1.0, pixels_per_point), 1.0);
            assert_eq!(scale_points_per_pixel(false, 4.0, pixels_per_point), 4.0);
        }
    }

    #[test]
    fn fit_zoom_fills_the_available_area_in_physical_pixels() {
        // 100x100 image in 200x200 points with PAD 24 leaves 152 usable points.
        let zoom = fit_zoom(Vec2::new(200.0, 200.0), 100.0, 100.0, 2.0);
        let scale = scale_points_per_pixel(false, zoom, 2.0);
        let drawn_points = scale * 100.0;
        assert!(
            (drawn_points - 152.0).abs() < 1e-3,
            "drawn {drawn_points} points"
        );
    }
}
