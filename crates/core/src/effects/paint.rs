use serde::{Deserialize, Serialize};

use crate::image::Image;

use super::pixels::{channel, for_each};
use super::Color;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradientDirection {
    Horizontal,
    #[default]
    Vertical,
    ForwardDiagonal,
    BackwardDiagonal,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    pub at: f32,
    pub color: Color,
}

impl Default for Color {
    fn default() -> Self {
        Self::TRANSPARENT
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gradient {
    pub direction: GradientDirection,
    pub stops: Vec<Stop>,
}

impl Gradient {
    pub fn between(direction: GradientDirection, from: Color, to: Color) -> Self {
        Self {
            direction,
            stops: vec![
                Stop {
                    at: 0.0,
                    color: from,
                },
                Stop { at: 1.0, color: to },
            ],
        }
    }

    fn sorted(&self) -> Vec<Stop> {
        let mut stops = self.stops.clone();
        stops.sort_by(|a, b| a.at.total_cmp(&b.at));
        stops
    }
}

fn mix(stops: &[Stop], along: f32) -> [u8; 4] {
    let Some(first) = stops.first() else {
        return [0; 4];
    };
    let mut before = *first;
    for stop in stops {
        if stop.at >= along {
            let span = stop.at - before.at;
            let amount = if span > 0.0 {
                ((along - before.at) / span).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let (from, to) = (before.color.bgra(), stop.color.bgra());
            return std::array::from_fn(|index| {
                let start = f32::from(from[index]);
                channel(start + (f32::from(to[index]) - start) * amount)
            });
        }
        before = *stop;
    }
    before.color.bgra()
}

pub(super) struct Paint {
    color: Color,
    stops: Vec<Stop>,
    direction: GradientDirection,
    width: f32,
    height: f32,
}

impl Paint {
    pub(super) fn new(color: Color, gradient: Option<&Gradient>, width: u32, height: u32) -> Self {
        Self {
            color,
            stops: gradient.map(Gradient::sorted).unwrap_or_default(),
            direction: gradient.map(|g| g.direction).unwrap_or_default(),
            width: width as f32,
            height: height as f32,
        }
    }

    pub(super) fn at(&self, x: u32, y: u32) -> [u8; 4] {
        if self.stops.is_empty() {
            return self.color.bgra();
        }
        let across = (x as f32 + 0.5) / self.width.max(1.0);
        let down = (y as f32 + 0.5) / self.height.max(1.0);
        let along = match self.direction {
            GradientDirection::Horizontal => across,
            GradientDirection::Vertical => down,
            GradientDirection::ForwardDiagonal => (across + down) / 2.0,
            GradientDirection::BackwardDiagonal => (1.0 - across + down) / 2.0,
        };
        mix(&self.stops, along)
    }

    pub(super) fn fill(&self, image: &mut Image) {
        for y in 0..image.height() {
            for x in 0..image.width() {
                let _ = image.set_pixel(x, y, self.at(x, y));
            }
        }
    }

    pub(super) fn through(&self, mask: &mut Image) {
        let mut position = 0;
        let width = mask.width();
        for_each(mask, |pixel| {
            let colour = self.at(position % width, position / width);
            let alpha = u16::from(colour[3]) * u16::from(pixel[3]) / 255;
            pixel.copy_from_slice(&[colour[0], colour[1], colour[2], alpha as u8]);
            position += 1;
        });
    }
}
