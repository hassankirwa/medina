//! Raster images for the shared PDF layout (finance gaps G5): the organization's logo on a
//! branded invoice. A JPEG goes in as is (`DCTDecode`); a PNG is decoded, any transparency
//! flattened on white, and written back as zlib-compressed RGB (`FlateDecode`). Sizes are
//! whole points (the workspace denies float arithmetic).

use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use medina_domain::organization::documents::MAX_LOGO_PIXELS;
use pdf_writer::{Filter, Name, Pdf, Ref};

/// An image ready to be written as an XObject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// 1 (grey) or 3 (RGB); a CMYK JPEG is 4.
    pub components: u8,
    pub filter: ImageFilter,
    /// An Adobe CMYK JPEG (APP14 "Adobe" marker) stores its channels inverted: written with a
    /// `/Decode [1 0 1 0 1 0 1 0]` so it doesn't print as a negative.
    pub inverted: bool,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFilter {
    Dct,
    Flate,
}

impl Image {
    /// A PNG or JPEG of at most `MAX_LOGO_PIXELS` each way (checked before decoding); `None`
    /// when it can't be read or is larger.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            jpeg(bytes)
        } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
            png_rgb(bytes)
        } else {
            None
        }
    }

    /// The largest width × height that fits `max_w` × `max_h` points, keeping the aspect.
    pub fn fit(&self, max_w: i16, max_h: i16) -> (i16, i16) {
        let (w, h) = (i64::from(self.width.max(1)), i64::from(self.height.max(1)));
        let (mw, mh) = (i64::from(max_w), i64::from(max_h));
        // Scale to the width, unless that makes it too tall.
        let (fw, fh) = if w * mh >= h * mw {
            (mw, (h * mw / w).max(1))
        } else {
            ((w * mh / h).max(1), mh)
        };
        (
            i16::try_from(fw).unwrap_or(max_w),
            i16::try_from(fh).unwrap_or(max_h),
        )
    }

    /// Writes the image as XObject `id`.
    pub fn write(&self, pdf: &mut Pdf, id: Ref) {
        let mut x = pdf.image_xobject(id, &self.data);
        x.width(i32::try_from(self.width).unwrap_or(1));
        x.height(i32::try_from(self.height).unwrap_or(1));
        match self.components {
            1 => x.color_space().device_gray(),
            4 => x.color_space().device_cmyk(),
            _ => x.color_space().device_rgb(),
        };
        x.bits_per_component(8);
        if self.inverted {
            x.decode([1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
        }
        x.filter(match self.filter {
            ImageFilter::Dct => Filter::DctDecode,
            ImageFilter::Flate => Filter::FlateDecode,
        });
    }
}

/// The name pages use for the logo.
pub const LOGO: Name<'static> = Name(b"Im1");

/// A baseline or progressive JPEG: its size and components from the first SOF marker.
fn jpeg(bytes: &[u8]) -> Option<Image> {
    let mut i = 2;
    let mut adobe = false;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        let marker = bytes[i + 1];
        // Fill bytes and markers without a length.
        if marker == 0xFF {
            i += 1;
            continue;
        }
        if (0xD0..=0xD9).contains(&marker) || marker == 0x01 {
            i += 2;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]));
        // APP14 "Adobe": Photoshop's CMYK JPEGs are stored inverted.
        if marker == 0xEE && bytes.get(i + 4..i + 9) == Some(b"Adobe".as_slice()) {
            adobe = true;
        }
        // SOF0..SOF15 except DHT (C4), JPG (C8) and DAC (CC).
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            let seg = bytes.get(i + 4..i + 2 + len)?;
            let height = u32::from(u16::from_be_bytes([*seg.get(1)?, *seg.get(2)?]));
            let width = u32::from(u16::from_be_bytes([*seg.get(3)?, *seg.get(4)?]));
            let components = *seg.get(5)?;
            if width == 0
                || height == 0
                || width > MAX_LOGO_PIXELS
                || height > MAX_LOGO_PIXELS
                || ![1, 3, 4].contains(&components)
            {
                return None;
            }
            return Some(Image {
                width,
                height,
                components,
                filter: ImageFilter::Dct,
                inverted: adobe && components == 4,
                data: bytes.to_vec(),
            });
        }
        i += 2 + len;
    }
    None
}

/// Blends a channel over white by its alpha: c·a + 255·(255 − a), over 255.
fn on_white(c: u8, a: u8) -> u8 {
    let (c, a) = (u32::from(c), u32::from(a));
    u8::try_from((c * a + 255 * (255 - a) + 127) / 255).unwrap_or(255)
}

fn png_rgb(bytes: &[u8]) -> Option<Image> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    // Never allocate for an image larger than a logo may be (a small file can be a huge image).
    let (w, h) = (reader.info().width, reader.info().height);
    if w > MAX_LOGO_PIXELS || h > MAX_LOGO_PIXELS {
        return None;
    }
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let pixels = &buf[..info.buffer_size()];
    let mut rgb = Vec::with_capacity(pixels.len());
    match info.color_type {
        png::ColorType::Rgb => rgb.extend_from_slice(pixels),
        png::ColorType::Rgba => {
            for p in pixels.as_chunks::<4>().0 {
                rgb.extend(p[..3].iter().map(|&c| on_white(c, p[3])));
            }
        }
        png::ColorType::Grayscale => {
            for &g in pixels {
                rgb.extend([g, g, g]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for p in pixels.as_chunks::<2>().0 {
                let g = on_white(p[0], p[1]);
                rgb.extend([g, g, g]);
            }
        }
        // Expanded by the transformation above.
        png::ColorType::Indexed => return None,
    }
    let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
    z.write_all(&rgb).ok()?;
    Some(Image {
        width: info.width,
        height: info.height,
        components: 3,
        filter: ImageFilter::Flate,
        inverted: false,
        data: z.finish().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1×1 grey-and-alpha PNG (the documents settings test's sample).
    pub const PNG_1PX: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xB5,
        0x1C, 0x0C, 0x02, 0x00, 0x00, 0x00, 0x0B, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0x64,
        0x60, 0x00, 0x00, 0x00, 0x06, 0x00, 0x02, 0x30, 0x81, 0xD0, 0x2F, 0x00, 0x00, 0x00, 0x00,
        0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn reads_a_png_with_alpha_on_white() {
        let img = Image::from_bytes(PNG_1PX).expect("png");
        assert_eq!((img.width, img.height, img.components), (1, 1, 3));
        assert_eq!(img.filter, ImageFilter::Flate);
        assert_eq!(on_white(0, 0), 255, "fully transparent is white");
        assert_eq!(on_white(10, 255), 10, "opaque keeps its colour");
    }

    #[test]
    fn reads_a_jpeg_size_from_its_frame() {
        // SOI, an APP0 of length 4, SOF0 (8 bits, 20 high, 40 wide, 3 components), EOI.
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00,
            0x14, 0x00, 0x28, 0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01, 0xFF,
            0xD9,
        ];
        let img = Image::from_bytes(&jpeg).expect("jpeg");
        assert_eq!((img.width, img.height, img.components), (40, 20, 3));
        assert_eq!(img.filter, ImageFilter::Dct);
        assert_eq!(img.fit(60, 60), (60, 30));
        assert!(Image::from_bytes(b"GIF89a").is_none());
        assert!(!img.inverted);
    }

    #[test]
    fn an_adobe_cmyk_jpeg_is_written_inverted() {
        // SOI, APP14 "Adobe" (length 14), SOF0 (20 high, 40 wide, 4 components), EOI.
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xEE, 0x00, 0x0E];
        jpeg.extend_from_slice(b"Adobe");
        jpeg.extend_from_slice(&[0x00, 0x64, 0x00, 0x00, 0x00, 0x00, 0x02]);
        jpeg.extend_from_slice(&[
            0xFF, 0xC0, 0x00, 0x14, 0x08, 0x00, 0x14, 0x00, 0x28, 0x04, 0x01, 0x11, 0x00, 0x02,
            0x11, 0x00, 0x03, 0x11, 0x00, 0x04, 0x11, 0x00, 0xFF, 0xD9,
        ]);
        let img = Image::from_bytes(&jpeg).expect("cmyk jpeg");
        assert_eq!(img.components, 4);
        assert!(img.inverted);
        let mut pdf = Pdf::new();
        img.write(&mut pdf, Ref::new(1));
        let out = pdf.finish();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("/Decode [1 0 1 0 1 0 1 0]"), "{text}");
    }

    #[test]
    fn refuses_an_image_larger_than_a_logo() {
        // A PNG header 3000 wide: refused before any pixel buffer is made.
        let wide = [
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x0B, 0xB8, 0x00, 0x00, 0x00, 0x0A, 0x08, 0x02, 0x00, 0x00,
            0x00, 0xAB, 0x72, 0x84, 0xAA,
        ];
        assert!(Image::from_bytes(&wide).is_none());
        // A JPEG 3000 wide.
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x14, 0x0B, 0xB8, 0x03, 0x01, 0x22,
            0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01, 0xFF, 0xD9,
        ];
        assert!(Image::from_bytes(&jpeg).is_none());
    }
}
