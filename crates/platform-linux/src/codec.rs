use image::{ColorType, ImageEncoder as _};
use snapline_core::image::{Image, ImageFormat};
use snapline_core::ports::{CodecError, ImageCodec};

#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxCodec;

impl LinuxCodec {
    pub const fn new() -> Self {
        Self
    }
}

impl ImageCodec for LinuxCodec {
    fn encode(
        &self,
        image: &Image,
        format: ImageFormat,
        quality: u8,
    ) -> Result<Vec<u8>, CodecError> {
        let rgba = to_rgba(image);
        let mut out = Vec::new();
        match format {
            ImageFormat::Png => image::codecs::png::PngEncoder::new(&mut out)
                .write_image(
                    &rgba,
                    image.width(),
                    image.height(),
                    ColorType::Rgba8.into(),
                )
                .map_err(|error| CodecError::Encode(error.to_string()))?,
            ImageFormat::Jpeg => {
                let rgb: Vec<u8> = rgba
                    .chunks_exact(4)
                    .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
                    .collect();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100))
                    .write_image(&rgb, image.width(), image.height(), ColorType::Rgb8.into())
                    .map_err(|error| CodecError::Encode(error.to_string()))?;
            }
            ImageFormat::WebP => return Err(CodecError::Unsupported),
        }
        Ok(out)
    }

    fn decode(&self, bytes: &[u8]) -> Result<Image, CodecError> {
        let decoded = image::load_from_memory(bytes)
            .map_err(|error| CodecError::Decode(error.to_string()))?
            .into_rgba8();
        from_rgba(decoded.width(), decoded.height(), decoded.as_raw())
    }
}

pub fn to_rgba(image: &Image) -> Vec<u8> {
    let width = image.width() as usize;
    let mut out = Vec::with_capacity(width * image.height() as usize * 4);
    for y in 0..image.height() {
        let Some(row) = image.row(y) else { break };
        for pixel in row[..width * 4].chunks_exact(4) {
            out.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    out
}

pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Image, CodecError> {
    let bgra: Vec<u8> = rgba
        .chunks_exact(4)
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], pixel[3]])
        .collect();
    Image::new(width, height, width as usize * 4, bgra)
        .map_err(|error| CodecError::Decode(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Image {
        let mut image = Image::bgra(3, 2).expect("image");
        image.set_pixel(0, 0, [10, 20, 30, 255]).expect("pixel");
        image.set_pixel(2, 1, [200, 100, 50, 255]).expect("pixel");
        image
    }

    #[test]
    fn png_round_trips_pixels_and_channel_order() {
        let codec = LinuxCodec::new();
        let bytes = codec
            .encode(&sample(), ImageFormat::Png, 100)
            .expect("encode");
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        let back = codec.decode(&bytes).expect("decode");
        assert_eq!((back.width(), back.height()), (3, 2));
        assert_eq!(back.pixel(0, 0), Ok([10, 20, 30, 255]));
        assert_eq!(back.pixel(2, 1), Ok([200, 100, 50, 255]));
    }

    #[test]
    fn jpeg_encodes_and_decodes_to_the_same_size() {
        let codec = LinuxCodec::new();
        let bytes = codec
            .encode(&sample(), ImageFormat::Jpeg, 80)
            .expect("encode");
        assert!(bytes.starts_with(&[0xff, 0xd8]));
        let back = codec.decode(&bytes).expect("decode");
        assert_eq!((back.width(), back.height()), (3, 2));
    }

    #[test]
    fn webp_encoding_is_reported_unsupported() {
        let codec = LinuxCodec::new();
        assert_eq!(
            codec.encode(&sample(), ImageFormat::WebP, 80),
            Err(CodecError::Unsupported)
        );
    }

    #[test]
    fn garbage_does_not_decode() {
        assert!(matches!(
            LinuxCodec::new().decode(b"not an image"),
            Err(CodecError::Decode(_))
        ));
    }

    #[test]
    fn a_strided_image_is_packed_before_encoding() {
        let pixels = vec![1, 2, 3, 255, 0, 0, 0, 0, 4, 5, 6, 255, 0, 0, 0, 0];
        let image = Image::new(1, 2, 8, pixels).expect("image");
        assert_eq!(to_rgba(&image), [3, 2, 1, 255, 6, 5, 4, 255]);
    }
}
