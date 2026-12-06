//! Overlay placement math.
//!
//! Composition space is centered on the geometric center of the selected
//! monitor's physical-pixel rectangle (`ARCHITECTURE.md` §5.1). The renderer
//! reports the CS coordinate of the buffer's top-left corner; this module turns
//! that into the integer device-pixel position of the overlay window.

/// Converts a monitor rectangle and a buffer origin offset into the rounded
/// top-left device-pixel position of the overlay window.
///
/// `rect_px` is `(left, top, right, bottom)` in physical pixels. The result is
/// `round(center + origin_offset)`. Non-finite origin components are treated as
/// zero so a hostile or corrupt value cannot produce a nonsense position.
pub fn overlay_top_left(rect_px: (i32, i32, i32, i32), origin_offset: (f32, f32)) -> (i32, i32) {
    let (left, top, right, bottom) = rect_px;
    let width = f64::from(right) - f64::from(left);
    let height = f64::from(bottom) - f64::from(top);
    let center_x = f64::from(left) + width / 2.0;
    let center_y = f64::from(top) + height / 2.0;

    let offset_x = if origin_offset.0.is_finite() {
        f64::from(origin_offset.0)
    } else {
        0.0
    };
    let offset_y = if origin_offset.1.is_finite() {
        f64::from(origin_offset.1)
    } else {
        0.0
    };

    (
        round_to_i32(center_x + offset_x),
        round_to_i32(center_y + offset_y),
    )
}

fn round_to_i32(value: f64) -> i32 {
    if !value.is_finite() {
        return 0;
    }
    let rounded = value.round();
    if rounded >= f64::from(i32::MAX) {
        i32::MAX
    } else if rounded <= f64::from(i32::MIN) {
        i32::MIN
    } else {
        rounded as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_an_even_monitor() {
        assert_eq!(
            overlay_top_left((0, 0, 1920, 1080), (-10.5, -10.5)),
            (950, 530)
        );
    }

    #[test]
    fn centers_an_odd_monitor() {
        assert_eq!(
            overlay_top_left((0, 0, 1921, 1081), (-10.5, -10.5)),
            (950, 530)
        );
    }

    #[test]
    fn handles_negative_monitor_coordinates() {
        assert_eq!(
            overlay_top_left((-1920, -1080, 0, 0), (0.0, 0.0)),
            (-960, -540)
        );
    }

    #[test]
    fn non_finite_origin_falls_back_to_the_center() {
        assert_eq!(
            overlay_top_left((0, 0, 100, 100), (f32::NAN, f32::INFINITY)),
            (50, 50)
        );
    }

    #[test]
    fn fractional_origin_rounds_to_the_nearest_pixel() {
        assert_eq!(overlay_top_left((0, 0, 100, 100), (0.4, -0.6)), (50, 49));
    }
}
