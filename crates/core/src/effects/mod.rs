mod adjust;
mod pixels;
mod transform;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::annotate::Rgba;
use crate::image::{Image, ImageError};

pub use adjust::{
    Alpha, Brightness, Colorize, Contrast, Gamma, Grayscale, Hue, MatrixColor, ReplaceColor,
    Saturation, SelectiveColor, Sepia,
};
pub use transform::{
    AutoCrop, Canvas, Crop, Flip, ForceProportions, MarginMode, ProportionMethod, Resize,
    ResizeMode, Rotate, RoundedCorners, Scale, Skew,
};

pub const MAX_SIDE: u32 = 32_767;
pub const MAX_PIXELS: u64 = 100_000_000;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum EffectError {
    #[error("The effect would make the image too large.")]
    TooLarge,
    #[error(transparent)]
    Image(#[from] ImageError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Color(pub Rgba);

impl Color {
    pub const TRANSPARENT: Self = Self::new(0, 0, 0, 0);
    pub const BLACK: Self = Self::new(0, 0, 0, 255);
    pub const WHITE: Self = Self::new(255, 255, 255, 255);
    pub const RED: Self = Self::new(255, 0, 0, 255);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self(Rgba::new(r, g, b, a))
    }

    pub(crate) const fn bgra(self) -> [u8; 4] {
        [self.0.b, self.0.g, self.0.r, self.0.a]
    }
}

impl From<Color> for String {
    fn from(color: Color) -> Self {
        let Rgba { r, g, b, a } = color.0;
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

impl TryFrom<String> for Color {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let invalid = || format!("'{text}' is not a colour");
        let hex = text.strip_prefix('#').ok_or_else(invalid)?;
        if !(hex.len() == 6 || hex.len() == 8) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(invalid());
        }
        let channel = |index: usize| u8::from_str_radix(&hex[index..index + 2], 16);
        let alpha = if hex.len() == 8 {
            channel(6).map_err(|_| invalid())?
        } else {
            255
        };
        Ok(Self::new(
            channel(0).map_err(|_| invalid())?,
            channel(2).map_err(|_| invalid())?,
            channel(4).map_err(|_| invalid())?,
            alpha,
        ))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Margins {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Margins {
    pub const fn all(value: i32) -> Self {
        Self {
            left: value,
            top: value,
            right: value,
            bottom: value,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sides {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

impl Default for Sides {
    fn default() -> Self {
        Self {
            top: true,
            bottom: true,
            left: true,
            right: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "effect", rename_all = "snake_case")]
pub enum Effect {
    AutoCrop(AutoCrop),
    Canvas(Canvas),
    Crop(Crop),
    Flip(Flip),
    ForceProportions(ForceProportions),
    Resize(Resize),
    Rotate(Rotate),
    RoundedCorners(RoundedCorners),
    Scale(Scale),
    Skew(Skew),
    Alpha(Alpha),
    BlackWhite,
    Brightness(Brightness),
    Colorize(Colorize),
    Contrast(Contrast),
    Gamma(Gamma),
    Grayscale(Grayscale),
    Hue(Hue),
    Inverse,
    MatrixColor(MatrixColor),
    Polaroid,
    ReplaceColor(ReplaceColor),
    Saturation(Saturation),
    SelectiveColor(SelectiveColor),
    Sepia(Sepia),
}

impl Effect {
    pub fn apply(&self, mut image: Image) -> Result<Image, EffectError> {
        match self {
            Self::AutoCrop(effect) => effect.apply(image),
            Self::Canvas(effect) => effect.apply(image),
            Self::Crop(effect) => effect.apply(image),
            Self::Flip(effect) => effect.apply(image),
            Self::ForceProportions(effect) => effect.apply(image),
            Self::Resize(effect) => effect.apply(image),
            Self::Rotate(effect) => effect.apply(image),
            Self::RoundedCorners(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
            Self::Scale(effect) => effect.apply(image),
            Self::Skew(effect) => effect.apply(image),
            Self::Alpha(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
            Self::BlackWhite => {
                adjust::black_white(&mut image);
                Ok(image)
            }
            Self::Brightness(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
            Self::Colorize(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
            Self::Contrast(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
            Self::Gamma(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
            Self::Grayscale(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
            Self::Hue(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
            Self::Inverse => {
                adjust::inverse(&mut image);
                Ok(image)
            }
            Self::MatrixColor(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
            Self::Polaroid => {
                adjust::polaroid(&mut image);
                Ok(image)
            }
            Self::ReplaceColor(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
            Self::Saturation(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
            Self::SelectiveColor(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
            Self::Sepia(effect) => {
                effect.apply(&mut image);
                Ok(image)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    #[serde(default = "enabled", skip_serializing_if = "Clone::clone")]
    pub enabled: bool,
    #[serde(flatten)]
    pub effect: Effect,
}

const fn enabled() -> bool {
    true
}

impl From<Effect> for Item {
    fn from(effect: Effect) -> Self {
        Self {
            enabled: true,
            effect,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    pub name: String,
    pub effects: Vec<Item>,
}

impl Preset {
    pub fn apply(&self, image: Image) -> Result<Image, EffectError> {
        self.effects
            .iter()
            .filter(|item| item.enabled)
            .try_fold(image, |image, item| item.effect.apply(image))
    }
}

#[cfg(test)]
mod tests;
