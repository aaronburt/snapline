use crate::annotate::{Canvas, Glyphs, Raster, Rgba};
use crate::geometry::{Point, Px};
use crate::image::Image;

use super::{EffectError, Font};

pub trait Resources {
    fn image(&self, path: &str) -> Result<Image, EffectError> {
        Err(EffectError::Missing(path.to_owned()))
    }

    fn images_in(&self, folder: &str) -> Result<Vec<String>, EffectError> {
        Err(EffectError::Missing(folder.to_owned()))
    }

    fn text(&self, text: &str, font: &Font) -> Result<Image, EffectError> {
        bitmap_text(text, font)
    }

    fn expand(&self, text: &str, _width: u32, _height: u32) -> String {
        text.to_owned()
    }
}

pub trait TextRenderer: Send + Sync {
    fn render(&self, text: &str, font: &Font) -> Result<Image, EffectError>;
}

pub struct NoResources;

impl Resources for NoResources {}

const ADVANCE: u32 = 6;
const LINE: u32 = 9;
const HEIGHT: u32 = 7;

pub fn bitmap_text(text: &str, font: &Font) -> Result<Image, EffectError> {
    let longest = text.lines().map(|line| line.chars().count()).max();
    let columns = longest.unwrap_or(0).min(2_000) as u32;
    let lines = text.lines().count().clamp(1, 200) as u32;
    let width = (columns * ADVANCE).max(1);
    let height = lines * LINE - (LINE - HEIGHT);
    let mut raster = Raster::from_image(super::pixels::blank(i64::from(width), i64::from(height))?);
    for (index, line) in text.lines().take(200).enumerate() {
        let origin = Point::new(Px(0), Px((index as u32 * LINE) as i32));
        raster.text(
            origin,
            line,
            Glyphs {
                size: Px(HEIGHT as i32),
                bold: font.bold,
                italic: false,
            },
            Rgba::new(255, 255, 255, 255),
        );
    }
    let small = raster.into_image();
    let scale = (font.pixels() / HEIGHT).max(1);
    let mut output = super::pixels::blank(
        i64::from(width) * i64::from(scale),
        i64::from(height) * i64::from(scale),
    )?;
    for y in 0..output.height() {
        for x in 0..output.width() {
            output.set_pixel(x, y, small.pixel(x / scale, y / scale)?)?;
        }
    }
    Ok(output)
}
