//! Layered overlay surface: premultiplied RGBA -> BGRA DIB -> `UpdateLayeredWindow`.
//!
//! The platform receives an already-positioned [`AimImage`] and a whole-pixel
//! top-left placement from the controller (see `ARCHITECTURE.md` §5.1/§5.6), so
//! it only converts channels and blits; it never recomputes the centre.

use std::ffi::c_void;

use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, ShowWindow, UpdateLayeredWindow, HWND_TOPMOST, SET_WINDOW_POS_FLAGS,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_SHOWNA, ULW_ALPHA,
};

use vibe_core::error::PlatformError;
use vibe_core::image::{validate_render_limits, AimImage};

use crate::win32;

fn invalid(field: &str) -> PlatformError {
    PlatformError {
        code: 87, // ERROR_INVALID_PARAMETER
        message: format!("invalid overlay image: {field}"),
    }
}

/// Enforces the shared render-size limits before any DIB/GDI allocation.
fn check_limits(width: u32, height: u32) -> Result<(), PlatformError> {
    validate_render_limits(width, height, 1).map_err(|error| PlatformError {
        code: 87, // ERROR_INVALID_PARAMETER
        message: format!("invalid overlay image: {error}"),
    })
}

/// Validates an [`AimImage`] before any allocation or GDI call.
///
/// This guards against malformed input (zero sizes, oversized surfaces,
/// inconsistent stride, short buffer) so a caller cannot trigger a panic or an
/// unbounded allocation in the platform layer.
pub fn validate_image(image: &AimImage) -> Result<(i32, i32), PlatformError> {
    check_limits(image.width, image.height)?;

    let width = i32::try_from(image.width).map_err(|_| invalid("width"))?;
    let height = i32::try_from(image.height).map_err(|_| invalid("height"))?;
    if width <= 0 || height <= 0 {
        return Err(invalid("size"));
    }

    let row_bytes = u64::from(image.width) * 4;
    if u64::from(image.stride) < row_bytes {
        return Err(invalid("stride"));
    }
    let needed = u64::from(image.stride)
        .checked_mul(u64::from(image.height))
        .ok_or_else(|| invalid("buffer"))?;
    if (image.pixels.len() as u64) < needed {
        return Err(invalid("buffer"));
    }

    Ok((width, height))
}

/// A 32-bpp top-down DIB section selected into a memory DC.
///
/// The buffer is reused while the overlay size is unchanged and freed as soon
/// as the overlay is hidden, keeping the hidden overlay from holding a
/// multi-megabyte surface.
pub struct LayeredSurface {
    hdc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    width: u32,
    height: u32,
}

impl LayeredSurface {
    pub fn new(width: u32, height: u32) -> Result<Self, PlatformError> {
        check_limits(width, height)?;
        if width == 0 || height == 0 {
            return Err(invalid("size"));
        }
        let pixel_width = i32::try_from(width).map_err(|_| invalid("width"))?;
        let pixel_height = i32::try_from(height).map_err(|_| invalid("height"))?;

        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = pixel_width;
        // Negative height requests a top-down DIB, matching row-major RGBA.
        info.bmiHeader.biHeight = -pixel_height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB.0;

        let mut bits: *mut c_void = std::ptr::null_mut();
        unsafe {
            let hdc = CreateCompatibleDC(None);
            if hdc.0.is_null() {
                return Err(win32::last_error("CreateCompatibleDC"));
            }

            let bitmap = match CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    let _ = DeleteDC(hdc);
                    return Err(win32::from_win_error("CreateDIBSection", error));
                }
            };

            if bits.is_null() {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(hdc);
                return Err(PlatformError {
                    code: 0,
                    message: "CreateDIBSection returned a null pixel pointer".to_string(),
                });
            }

            let previous = SelectObject(hdc, HGDIOBJ(bitmap.0));
            if previous.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(hdc);
                return Err(win32::last_error("SelectObject"));
            }
            Ok(Self {
                hdc,
                bitmap,
                previous,
                bits: bits.cast::<u8>(),
                width,
                height,
            })
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn hdc(&self) -> HDC {
        self.hdc
    }

    /// Converts premultiplied RGBA8 into the BGRA byte order expected by the
    /// layered window API, copying row by row to honour `AimImage::stride`.
    pub fn write_rgba(&mut self, image: &AimImage) -> Result<(), PlatformError> {
        validate_image(image)?;
        if image.width != self.width || image.height != self.height {
            return Err(invalid("size"));
        }

        let row_bytes = (self.width as usize)
            .checked_mul(4)
            .ok_or_else(|| invalid("buffer"))?;
        let total = row_bytes
            .checked_mul(self.height as usize)
            .ok_or_else(|| invalid("buffer"))?;
        let stride = image.stride as usize;
        if stride < row_bytes {
            return Err(invalid("stride"));
        }
        let needed = stride
            .checked_mul(self.height as usize)
            .ok_or_else(|| invalid("buffer"))?;
        if image.pixels.len() < needed {
            return Err(invalid("buffer"));
        }

        let destination = unsafe { std::slice::from_raw_parts_mut(self.bits, total) };
        for (row, destination_row) in destination.chunks_exact_mut(row_bytes).enumerate() {
            let source_start = row.checked_mul(stride).ok_or_else(|| invalid("buffer"))?;
            let source_end = source_start
                .checked_add(row_bytes)
                .ok_or_else(|| invalid("buffer"))?;
            let source_row = image
                .pixels
                .get(source_start..source_end)
                .ok_or_else(|| invalid("buffer"))?;

            copy_rgba_row_to_bgra(source_row, destination_row);
        }

        unsafe {
            let _ = GdiFlush();
        }
        Ok(())
    }
}

/// Swaps the red and blue channels of one tightly packed RGBA row in place.
fn copy_rgba_row_to_bgra(source: &[u8], destination: &mut [u8]) {
    for (source_pixel, target_pixel) in source
        .as_chunks::<4>()
        .0
        .iter()
        .zip(destination.as_chunks_mut::<4>().0.iter_mut())
    {
        target_pixel[0] = source_pixel[2];
        target_pixel[1] = source_pixel[1];
        target_pixel[2] = source_pixel[0];
        target_pixel[3] = source_pixel[3];
    }
}

impl Drop for LayeredSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.0.is_null() {
                let _ = SelectObject(self.hdc, self.previous);
            }
            if !self.bitmap.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            }
            if !self.hdc.0.is_null() {
                let _ = DeleteDC(self.hdc);
            }
        }
    }
}

/// Pushes the surface to the layered window and positions it.
///
/// MANUAL TEST (Windows): confirm the overlay is pixel-transparent, click-
/// through, never activates, and stays topmost over normal and borderless
/// windows. Exclusive fullscreen is not guaranteed (spec §11).
pub fn update_layered(
    hwnd: HWND,
    surface: &LayeredSurface,
    width: i32,
    height: i32,
    top_left_px: (i32, i32),
) -> Result<(), PlatformError> {
    if width <= 0 || height <= 0 || (width as u32, height as u32) != surface.size() {
        return Err(invalid("size"));
    }
    let destination = POINT {
        x: top_left_px.0,
        y: top_left_px.1,
    };
    let size = SIZE {
        cx: width,
        cy: height,
    };
    let source = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };

    unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            Some(&destination as *const POINT),
            Some(&size as *const SIZE),
            Some(surface.hdc()),
            Some(&source as *const POINT),
            COLORREF(0),
            Some(&blend as *const BLENDFUNCTION),
            ULW_ALPHA,
        )
        .map_err(|error| win32::from_win_error("UpdateLayeredWindow", error))
    }
}

/// Shows the overlay without activating or stealing focus.
pub fn show(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNA);
        let flags =
            SET_WINDOW_POS_FLAGS(SWP_NOMOVE.0 | SWP_NOSIZE.0 | SWP_NOACTIVATE.0 | SWP_SHOWWINDOW.0);
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vibe_core::image::AlphaMode;

    fn image(width: u32, height: u32, stride: u32, pixels: usize) -> AimImage {
        AimImage {
            width,
            height,
            stride,
            pixels: vec![0; pixels],
            alpha: AlphaMode::Premultiplied,
            origin_offset: (0.0, 0.0),
        }
    }

    #[test]
    fn accepts_minimal_image() {
        assert_eq!(validate_image(&image(2, 2, 8, 16)), Ok((2, 2)));
    }

    #[test]
    fn accepts_stride_padding() {
        assert_eq!(validate_image(&image(2, 2, 12, 24)), Ok((2, 2)));
    }

    #[test]
    fn rejects_zero_size() {
        assert!(validate_image(&image(0, 2, 8, 16)).is_err());
        assert!(validate_image(&image(2, 0, 8, 16)).is_err());
    }

    #[test]
    fn rejects_short_stride() {
        assert!(validate_image(&image(2, 2, 7, 100)).is_err());
    }

    #[test]
    fn rejects_short_buffer() {
        assert!(validate_image(&image(2, 2, 8, 15)).is_err());
    }

    #[test]
    fn rejects_oversized_side() {
        assert!(validate_image(&image(16_385, 1, 16_385 * 4, 0)).is_err());
    }

    #[test]
    fn rejects_oversized_buffer() {
        assert!(validate_image(&image(16_384, 16_384, 16_384 * 4, 0)).is_err());
    }

    #[test]
    fn surface_limits_are_checked_before_gdi_allocation() {
        assert!(LayeredSurface::new(0, 1).is_err());
        assert!(LayeredSurface::new(16_385, 1).is_err());
        assert!(LayeredSurface::new(16_384, 16_384).is_err());
    }

    #[test]
    fn copies_rgba_row_to_bgra() {
        let source = [1u8, 2, 3, 4, 5, 6, 7, 8];
        let mut destination = [0u8; 8];
        copy_rgba_row_to_bgra(&source, &mut destination);
        assert_eq!(destination, [3, 2, 1, 4, 7, 6, 5, 8]);
    }

    #[test]
    fn bgra_copy_ignores_incomplete_trailing_bytes() {
        let source = [1u8, 2, 3, 4, 5];
        let mut destination = [0u8; 5];
        copy_rgba_row_to_bgra(&source, &mut destination);
        assert_eq!(destination, [3, 2, 1, 4, 0]);
    }
}
