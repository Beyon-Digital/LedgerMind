//! A logo as a PDF can hold it. Small, bounded, and decoded once when it is
//! saved, so a document never fails to render because of its logo.

use std::io::Cursor;

/// Most pixels on a side; a 40 KB file can otherwise unpack to gigabytes.
const MAX_SIDE: u32 = 2000;

/// Picture data for an image object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// 1 (grey) or 3 (RGB) bytes a pixel.
    pub channels: u8,
    pub data: Pixels,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pixels {
    /// The JPEG file as it is.
    Jpeg(Vec<u8>),
    /// Raw samples, and one alpha byte a pixel when the picture has any.
    Raw {
        samples: Vec<u8>,
        alpha: Option<Vec<u8>>,
    },
}

pub fn decode(mime: &str, bytes: &[u8]) -> Result<Picture, &'static str> {
    let picture = match mime {
        "image/png" => png(bytes)?,
        "image/jpeg" => jpeg(bytes)?,
        _ => return Err("expected_png_or_jpeg"),
    };
    if picture.width == 0 || picture.height == 0 {
        return Err("unreadable");
    }
    Ok(picture)
}

fn within_bounds(width: u32, height: u32) -> Result<(), &'static str> {
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err("too_many_pixels");
    }
    Ok(())
}

fn png(bytes: &[u8]) -> Result<Picture, &'static str> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|_| "unreadable")?;
    let (width, height) = (reader.info().width, reader.info().height);
    within_bounds(width, height)?;
    let mut raw = vec![0; reader.output_buffer_size().ok_or("too_many_pixels")?];
    let frame = reader.next_frame(&mut raw).map_err(|_| "unreadable")?;
    raw.truncate(frame.buffer_size());
    let (channels, has_alpha) = match frame.color_type {
        png::ColorType::Grayscale => (1, false),
        png::ColorType::GrayscaleAlpha => (1, true),
        png::ColorType::Rgb => (3, false),
        png::ColorType::Rgba => (3, true),
        png::ColorType::Indexed => return Err("unreadable"),
    };
    let data = if has_alpha {
        let stride = channels as usize + 1;
        let mut samples = Vec::with_capacity(raw.len());
        let mut alpha = Vec::with_capacity(raw.len() / stride);
        for pixel in raw.chunks_exact(stride) {
            samples.extend_from_slice(&pixel[..stride - 1]);
            alpha.push(pixel[stride - 1]);
        }
        Pixels::Raw {
            samples,
            alpha: Some(alpha),
        }
    } else {
        Pixels::Raw {
            samples: raw,
            alpha: None,
        }
    };
    Ok(Picture {
        width,
        height,
        channels,
        data,
    })
}

/// Size and channels from the JPEG's frame header; the data is embedded as is.
fn jpeg(bytes: &[u8]) -> Result<Picture, &'static str> {
    let mut at = 2;
    loop {
        let marker = bytes.get(at..at + 4).ok_or("unreadable")?;
        if marker[0] != 0xff {
            return Err("unreadable");
        }
        let length = usize::from(u16::from_be_bytes([marker[2], marker[3]]));
        // Start of frame; C4, C8 and CC share the range but are not frames.
        if matches!(marker[1], 0xc0..=0xcf) && !matches!(marker[1], 0xc4 | 0xc8 | 0xcc) {
            let frame = bytes.get(at + 4..at + 10).ok_or("unreadable")?;
            let height = u32::from(u16::from_be_bytes([frame[1], frame[2]]));
            let width = u32::from(u16::from_be_bytes([frame[3], frame[4]]));
            within_bounds(width, height)?;
            if frame[0] != 8 || !matches!(frame[5], 1 | 3) {
                return Err("unsupported_colours");
            }
            return Ok(Picture {
                width,
                height,
                channels: frame[5],
                data: Pixels::Jpeg(bytes.to_vec()),
            });
        }
        if length < 2 {
            return Err("unreadable");
        }
        at += 2 + length;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A PNG of one colour, for tests that need a logo.
    pub(crate) fn sample_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&rgba.repeat((width * height) as usize))
            .unwrap();
        writer.finish().unwrap();
        out
    }

    #[test]
    fn a_png_with_transparency_is_split_into_colour_and_alpha() {
        let picture = decode("image/png", &sample_png(3, 2, [10, 20, 30, 40])).unwrap();
        assert_eq!((picture.width, picture.height, picture.channels), (3, 2, 3));
        assert_eq!(
            picture.data,
            Pixels::Raw {
                samples: [10, 20, 30].repeat(6),
                alpha: Some(vec![40; 6])
            }
        );
    }

    #[test]
    fn a_jpeg_is_measured_and_kept_whole() {
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0];
        jpeg.extend([0xff, 0xc0, 0, 17, 8, 0, 20, 0, 60, 3, 0, 0, 0]);
        let picture = decode("image/jpeg", &jpeg).unwrap();
        assert_eq!((picture.width, picture.height), (60, 20));
        assert_eq!(picture.data, Pixels::Jpeg(jpeg));
    }

    #[test]
    fn broken_or_huge_pictures_are_refused() {
        assert!(decode("image/png", b"\x89PNG\r\n\x1a\nrest").is_err());
        assert!(decode("image/jpeg", &[0xff, 0xd8, 0xff]).is_err());
        assert!(decode("image/jpeg", &[0xff, 0xd8, 0xff, 0xe0, 0, 0, 0, 0]).is_err());
        assert_eq!(
            decode("image/png", &sample_png(2001, 1, [0; 4])),
            Err("too_many_pixels")
        );
    }
}
