//! PNG decoding/encoding with limits enforced before large allocations.
//!
//! Limits come from `ARCHITECTURE.md` §5.5: each side `1..=4096`, encoded bytes
//! `<= 8 MiB`, decoded RGBA `<= 64 MiB`. The header is read first, dimensions
//! and the output size are checked, and only then is the pixel buffer allocated.

use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::Arc;

use vibe_core::image::{DecodedImage, SharedImage};

use crate::error::ImportError;

pub(crate) const MAX_PNG_BYTES: u64 = 8 * 1024 * 1024;
pub(crate) const MAX_DECODED_BYTES: u64 = 64 * 1024 * 1024;
pub(crate) const MAX_PNG_SIDE: u32 = 4096;

const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

fn has_png_magic(bytes: &[u8]) -> bool {
    bytes.len() >= PNG_MAGIC.len() && bytes[..PNG_MAGIC.len()] == PNG_MAGIC
}

fn rgba_byte_len(width: u32, height: u32) -> Option<u64> {
    u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|px| px.checked_mul(4))
}

fn too_large(width: u32, height: u32) -> ImportError {
    ImportError::PngTooLarge {
        width,
        height,
        bytes: rgba_byte_len(width, height).unwrap_or(u64::MAX),
    }
}

/// Decodes a PNG into straight RGBA8, enforcing byte and dimension limits
/// before allocating the output buffer.
pub(crate) fn decode_png_bytes(bytes: &[u8]) -> Result<SharedImage, ImportError> {
    if bytes.len() as u64 > MAX_PNG_BYTES {
        return Err(ImportError::PngTooLarge {
            width: 0,
            height: 0,
            bytes: bytes.len() as u64,
        });
    }
    if !has_png_magic(bytes) {
        return Err(ImportError::Decode("not a PNG file".into()));
    }

    let limits = png::Limits {
        bytes: (MAX_DECODED_BYTES as usize).saturating_add(16 * 1024 * 1024),
    };
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), limits);
    decoder.set_transformations(png::Transformations::normalize_to_color8());

    let mut reader = decoder
        .read_info()
        .map_err(|err| ImportError::Decode(err.to_string()))?;

    let (width, height) = {
        let info = reader.info();
        (info.width, info.height)
    };
    if width == 0 || height == 0 {
        return Err(ImportError::Decode("PNG has zero dimensions".into()));
    }
    if width > MAX_PNG_SIDE || height > MAX_PNG_SIDE {
        return Err(too_large(width, height));
    }
    let rgba_len = rgba_byte_len(width, height).ok_or_else(|| too_large(width, height))?;
    if rgba_len > MAX_DECODED_BYTES {
        return Err(too_large(width, height));
    }

    let buffer_size = reader
        .output_buffer_size()
        .ok_or_else(|| ImportError::Decode("unsupported PNG layout".into()))?;
    if buffer_size as u64 > MAX_DECODED_BYTES {
        return Err(too_large(width, height));
    }

    let mut buffer = vec![0u8; buffer_size];
    let output = reader
        .next_frame(&mut buffer)
        .map_err(|err| ImportError::Decode(err.to_string()))?;
    buffer.truncate(output.buffer_size());

    if output.bit_depth != png::BitDepth::Eight {
        return Err(ImportError::Decode(format!(
            "unexpected output bit depth {:?}",
            output.bit_depth
        )));
    }

    let rgba = convert_to_rgba(&buffer, &output).map_err(ImportError::Decode)?;
    Ok(Arc::new(DecodedImage {
        width: output.width,
        height: output.height,
        rgba,
    }))
}

fn convert_to_rgba(buffer: &[u8], output: &png::OutputInfo) -> Result<Vec<u8>, String> {
    let width = output.width as usize;
    let height = output.height as usize;
    let line = output.line_size;
    let capacity = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "decoded image is too large".to_string())?;
    let mut rgba = Vec::with_capacity(capacity);

    let bpp = match output.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        png::ColorType::Indexed => {
            return Err("indexed PNG was not expanded".into());
        }
    };

    for row in 0..height {
        let row_start = row
            .checked_mul(line)
            .ok_or_else(|| "row offset overflow".to_string())?;
        for col in 0..width {
            let within_row = col
                .checked_mul(bpp)
                .ok_or_else(|| "pixel offset overflow".to_string())?;
            let offset = row_start
                .checked_add(within_row)
                .ok_or_else(|| "pixel offset overflow".to_string())?;
            let pixel = buffer
                .get(offset..offset + bpp)
                .ok_or_else(|| "truncated PNG scanline".to_string())?;
            match bpp {
                4 => rgba.extend_from_slice(pixel),
                3 => {
                    rgba.extend_from_slice(pixel);
                    rgba.push(0xFF);
                }
                2 => {
                    rgba.push(pixel[0]);
                    rgba.push(pixel[0]);
                    rgba.push(pixel[0]);
                    rgba.push(pixel[1]);
                }
                1 => {
                    rgba.push(pixel[0]);
                    rgba.push(pixel[0]);
                    rgba.push(pixel[0]);
                    rgba.push(0xFF);
                }
                _ => return Err("unsupported output color type".into()),
            }
        }
    }

    if rgba.len() != capacity {
        return Err("decoded size mismatch".into());
    }
    Ok(rgba)
}

/// Encodes straight RGBA8 into a PNG byte vector.
pub(crate) fn encode_png(image: &DecodedImage) -> Result<Vec<u8>, String> {
    let expected = rgba_byte_len(image.width, image.height)
        .ok_or_else(|| "image dimensions overflow".to_string())?;
    if image.rgba.len() as u64 != expected {
        return Err("RGBA buffer does not match image dimensions".into());
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|err| format!("PNG header: {err}"))?;
        writer
            .write_image_data(&image.rgba)
            .map_err(|err| format!("PNG data: {err}"))?;
        writer
            .finish()
            .map_err(|err| format!("PNG finish: {err}"))?;
    }
    Ok(out)
}

/// Reads a user-selected PNG path after canonicalizing it.
pub(crate) fn read_user_png_file(src: &Path) -> Result<Vec<u8>, ImportError> {
    let canonical = std::fs::canonicalize(src).map_err(|_| ImportError::InvalidPath)?;
    let meta = std::fs::metadata(&canonical).map_err(|_| ImportError::InvalidPath)?;
    if !meta.is_file() {
        return Err(ImportError::InvalidPath);
    }
    if meta.len() > MAX_PNG_BYTES {
        return Err(ImportError::PngTooLarge {
            width: 0,
            height: 0,
            bytes: meta.len(),
        });
    }

    let file = File::open(&canonical).map_err(ImportError::Io)?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_PNG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(ImportError::Io)?;
    if bytes.len() as u64 > MAX_PNG_BYTES {
        return Err(ImportError::PngTooLarge {
            width: 0,
            height: 0,
            bytes: bytes.len() as u64,
        });
    }
    if !has_png_magic(&bytes) {
        return Err(ImportError::Decode("not a PNG file".into()));
    }
    Ok(bytes)
}

/// Reads a stored asset file. Symlinks are rejected so a bundle or preset
/// directory cannot redirect reads outside its own tree.
pub(crate) fn read_asset_png(path: &Path) -> Result<Vec<u8>, ImportError> {
    let meta = std::fs::symlink_metadata(path).map_err(ImportError::Io)?;
    if !meta.file_type().is_file() {
        return Err(ImportError::InvalidPath);
    }
    if meta.len() > MAX_PNG_BYTES {
        return Err(ImportError::PngTooLarge {
            width: 0,
            height: 0,
            bytes: meta.len(),
        });
    }

    let file = File::open(path).map_err(ImportError::Io)?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_PNG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(ImportError::Io)?;
    if bytes.len() as u64 > MAX_PNG_BYTES {
        return Err(ImportError::PngTooLarge {
            width: 0,
            height: 0,
            bytes: bytes.len() as u64,
        });
    }
    if !has_png_magic(&bytes) {
        return Err(ImportError::Decode("not a PNG file".into()));
    }
    Ok(bytes)
}
