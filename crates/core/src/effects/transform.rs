use serde::{Deserialize, Serialize};

use crate::image::Image;

use super::pixels::{blank, blit, fill, premultiplied, straight};
use super::{Color, EffectError, Margins, Sides};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoCrop {
    pub sides: Sides,
    pub padding: u32,
}

impl AutoCrop {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        let first = image.pixel(0, 0)?;
        let differs = |x: u32, y: u32| {
            image.pixel(x, y).is_ok_and(|pixel| {
                if first[3] == 0 {
                    pixel[3] != 0
                } else {
                    pixel != first
                }
            })
        };
        let width = image.width();
        let height = image.height();
        let column = |x: u32| (0..height).any(|y| differs(x, y));
        let row = |y: u32| (0..width).any(|x| differs(x, y));
        let Some(first_column) = (0..width).find(|x| column(*x)) else {
            return Ok(image);
        };
        let first_row = (0..height).find(|y| row(*y)).unwrap_or(0);
        let last_column = (0..width).rev().find(|x| column(*x)).unwrap_or(width - 1);
        let last_row = (0..height).rev().find(|y| row(*y)).unwrap_or(height - 1);
        let left = if self.sides.left { first_column } else { 0 };
        let top = if self.sides.top { first_row } else { 0 };
        let right = if self.sides.right {
            last_column + 1
        } else {
            width
        };
        let bottom = if self.sides.bottom {
            last_row + 1
        } else {
            height
        };
        if left == 0 && top == 0 && right == width && bottom == height {
            return Ok(image);
        }
        let padding = i64::from(self.padding);
        let mut output = blank(
            i64::from(right - left) + padding * 2,
            i64::from(bottom - top) + padding * 2,
        )?;
        fill(&mut output, first);
        let mut cropped = blank(i64::from(right - left), i64::from(bottom - top))?;
        blit(&mut cropped, &image, -i64::from(left), -i64::from(top));
        blit(&mut output, &cropped, padding, padding);
        Ok(output)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarginMode {
    #[default]
    Absolute,
    Percentage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Canvas {
    pub margin: Margins,
    pub mode: MarginMode,
    pub color: Color,
}

impl Default for Canvas {
    fn default() -> Self {
        Self {
            margin: Margins::default(),
            mode: MarginMode::Absolute,
            color: Color::TRANSPARENT,
        }
    }
}

impl Canvas {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        let mut margin = self.margin;
        if self.mode == MarginMode::Percentage {
            let of = |percent: i32, size: u32| {
                (f64::from(percent) / 100.0 * f64::from(size)).round() as i32
            };
            margin = Margins {
                left: of(margin.left, image.width()),
                top: of(margin.top, image.height()),
                right: of(margin.right, image.width()),
                bottom: of(margin.bottom, image.height()),
            };
        }
        let width = i64::from(image.width()) + i64::from(margin.left) + i64::from(margin.right);
        let height = i64::from(image.height()) + i64::from(margin.top) + i64::from(margin.bottom);
        if margin == Margins::default() || width < 1 || height < 1 {
            return Ok(image);
        }
        let mut output = blank(width, height)?;
        fill(&mut output, self.color.bgra());
        blit(
            &mut output,
            &image,
            i64::from(margin.left),
            i64::from(margin.top),
        );
        Ok(output)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Crop {
    pub margin: Margins,
}

impl Crop {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        let Margins {
            left,
            top,
            right,
            bottom,
        } = self.margin;
        if left < 0 || top < 0 || right < 0 || bottom < 0 || self.margin == Margins::default() {
            return Ok(image);
        }
        let width = i64::from(image.width()) - i64::from(left) - i64::from(right);
        let height = i64::from(image.height()) - i64::from(top) - i64::from(bottom);
        if width < 1 || height < 1 {
            return Ok(image);
        }
        let mut output = blank(width, height)?;
        blit(&mut output, &image, -i64::from(left), -i64::from(top));
        Ok(output)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Flip {
    pub horizontally: bool,
    pub vertically: bool,
}

impl Flip {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        if !self.horizontally && !self.vertically {
            return Ok(image);
        }
        let (width, height) = (image.width(), image.height());
        let mut output = blank(i64::from(width), i64::from(height))?;
        for y in 0..height {
            let source_y = if self.vertically { height - 1 - y } else { y };
            for x in 0..width {
                let source_x = if self.horizontally { width - 1 - x } else { x };
                output.set_pixel(x, y, image.pixel(source_x, source_y)?)?;
            }
        }
        Ok(output)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProportionMethod {
    #[default]
    Grow,
    Crop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForceProportions {
    pub width: u32,
    pub height: u32,
    pub method: ProportionMethod,
    pub fill: Color,
}

impl Default for ForceProportions {
    fn default() -> Self {
        Self {
            width: 1,
            height: 1,
            method: ProportionMethod::Grow,
            fill: Color::TRANSPARENT,
        }
    }
}

impl ForceProportions {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        let target = f64::from(self.width.max(1)) / f64::from(self.height.max(1));
        let wider = target > f64::from(image.width()) / f64::from(image.height());
        let mut width = i64::from(image.width());
        let mut height = i64::from(image.height());
        let crop = self.method == ProportionMethod::Crop;
        if wider != crop {
            width = (f64::from(image.height()) * target).round() as i64;
        } else {
            height = (f64::from(image.width()) / target).round() as i64;
        }
        let mut output = blank(width, height)?;
        if !crop {
            fill(&mut output, self.fill.bgra());
        }
        let left = (i64::from(output.width()) - i64::from(image.width())) / 2;
        let top = (i64::from(output.height()) - i64::from(image.height())) / 2;
        blit(&mut output, &image, left, top);
        Ok(output)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResizeMode {
    #[default]
    Always,
    IfBigger,
    IfSmaller,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Resize {
    pub width: u32,
    pub height: u32,
    pub mode: ResizeMode,
}

impl Default for Resize {
    fn default() -> Self {
        Self {
            width: 250,
            height: 0,
            mode: ResizeMode::Always,
        }
    }
}

impl Resize {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        if self.width == 0 && self.height == 0 {
            return Ok(image);
        }
        let (width, height) = keep_aspect(i64::from(self.width), i64::from(self.height), &image);
        let (old_width, old_height) = (i64::from(image.width()), i64::from(image.height()));
        let skip = match self.mode {
            ResizeMode::Always => false,
            ResizeMode::IfBigger => old_width <= width && old_height <= height,
            ResizeMode::IfSmaller => old_width >= width && old_height >= height,
        };
        if skip {
            return Ok(image);
        }
        resample(image, width, height)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scale {
    pub width_percentage: f32,
    pub height_percentage: f32,
}

impl Default for Scale {
    fn default() -> Self {
        Self {
            width_percentage: 100.0,
            height_percentage: 0.0,
        }
    }
}

impl Scale {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        if self.width_percentage <= 0.0 && self.height_percentage <= 0.0 {
            return Ok(image);
        }
        let of = |percent: f32, size: u32| {
            (f64::from(percent.max(0.0)) / 100.0 * f64::from(size)).round() as i64
        };
        let (width, height) = keep_aspect(
            of(self.width_percentage, image.width()),
            of(self.height_percentage, image.height()),
            &image,
        );
        resample(image, width, height)
    }
}

fn keep_aspect(width: i64, height: i64, image: &Image) -> (i64, i64) {
    let ratio = f64::from(image.width()) / f64::from(image.height());
    if width == 0 {
        ((height as f64 * ratio).round() as i64, height)
    } else if height == 0 {
        (width, (width as f64 / ratio).round() as i64)
    } else {
        (width, height)
    }
}

struct Taps {
    start: usize,
    weights: Vec<f32>,
}

fn taps(from: u32, to: u32) -> Vec<Taps> {
    let scale = f64::from(from) / f64::from(to);
    let support = scale.max(1.0);
    (0..to)
        .map(|index| {
            let centre = (f64::from(index) + 0.5) * scale - 0.5;
            let start = (centre - support).floor().max(0.0) as usize;
            let end = ((centre + support).ceil() as usize).min(from as usize - 1);
            let mut weights: Vec<f32> = (start..=end)
                .map(|at| (1.0 - (at as f64 - centre).abs() / support).max(0.0) as f32)
                .collect();
            let total: f32 = weights.iter().sum();
            weights.iter_mut().for_each(|weight| *weight /= total);
            Taps { start, weights }
        })
        .collect()
}

fn weighted(values: impl Iterator<Item = ([f32; 4], f32)>) -> [f32; 4] {
    let mut total = [0.0; 4];
    for (value, weight) in values {
        for channel in 0..4 {
            total[channel] += value[channel] * weight;
        }
    }
    total
}

fn resample(image: Image, width: i64, height: i64) -> Result<Image, EffectError> {
    let mut output = blank(width, height)?;
    if output.width() == image.width() && output.height() == image.height() {
        return Ok(image);
    }
    let columns = taps(image.width(), output.width());
    let rows = taps(image.height(), output.height());
    let mut narrowed = blank(i64::from(output.width()), i64::from(image.height()))?;
    for y in 0..image.height() {
        let (Some(from), Some(to)) = (image.row(y), narrowed.row_mut(y)) else {
            continue;
        };
        for (tap, pixel) in columns.iter().zip(to.chunks_exact_mut(4)) {
            let source = from[tap.start * 4..].chunks_exact(4);
            let value = weighted(source.map(premultiplied).zip(tap.weights.iter().copied()));
            pixel.copy_from_slice(&straight(value));
        }
    }
    for (y, tap) in rows.iter().enumerate() {
        let Some(to) = output.row_mut(y as u32) else {
            continue;
        };
        for (x, pixel) in to.chunks_exact_mut(4).enumerate() {
            let value = weighted(
                tap.weights
                    .iter()
                    .enumerate()
                    .filter_map(|(offset, weight)| {
                        let row = narrowed.row((tap.start + offset) as u32)?;
                        Some((premultiplied(&row[x * 4..x * 4 + 4]), *weight))
                    }),
            );
            pixel.copy_from_slice(&straight(value));
        }
    }
    Ok(output)
}

fn sample(image: &Image, x: f64, y: f64) -> [f32; 4] {
    let (left, top) = (x.floor(), y.floor());
    let (along, down) = ((x - left) as f32, (y - top) as f32);
    let at = |dx: i64, dy: i64| {
        let (px, py) = (left as i64 + dx, top as i64 + dy);
        match (u32::try_from(px), u32::try_from(py)) {
            (Ok(px), Ok(py)) => image
                .pixel(px, py)
                .map_or([0.0; 4], |pixel| premultiplied(&pixel)),
            _ => [0.0; 4],
        }
    };
    weighted(
        [
            (at(0, 0), (1.0 - along) * (1.0 - down)),
            (at(1, 0), along * (1.0 - down)),
            (at(0, 1), (1.0 - along) * down),
            (at(1, 1), along * down),
        ]
        .into_iter(),
    )
}

fn warp(
    image: &Image,
    width: i64,
    height: i64,
    source_of: impl Fn(f64, f64) -> (f64, f64),
) -> Result<Image, EffectError> {
    let mut output = blank(width, height)?;
    for y in 0..output.height() {
        let Some(row) = output.row_mut(y) else {
            continue;
        };
        for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
            let (from_x, from_y) = source_of(x as f64 + 0.5, f64::from(y) + 0.5);
            pixel.copy_from_slice(&straight(sample(image, from_x - 0.5, from_y - 0.5)));
        }
    }
    Ok(output)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rotate {
    pub angle: f32,
    pub upsize: bool,
    pub clip: bool,
}

impl Default for Rotate {
    fn default() -> Self {
        Self {
            angle: 0.0,
            upsize: true,
            clip: false,
        }
    }
}

impl Rotate {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        if self.angle % 360.0 == 0.0 || !self.angle.is_finite() {
            return Ok(image);
        }
        let (old_width, old_height) = (f64::from(image.width()), f64::from(image.height()));
        let (sin, cos) = f64::from(self.angle).to_radians().sin_cos();
        let mut width = old_width;
        let mut height = old_height;
        let mut scale = 1.0;
        if self.upsize || !self.clip {
            width = (old_width * cos.abs() + old_height * sin.abs()).round();
            height = (old_width * sin.abs() + old_height * cos.abs()).round();
        }
        if !self.upsize && !self.clip {
            scale = (old_width / width).min(old_height / height);
            width = old_width;
            height = old_height;
        }
        warp(&image, width as i64, height as i64, |x, y| {
            let (x, y) = ((x - width / 2.0) / scale, (y - height / 2.0) / scale);
            (
                x * cos + y * sin + old_width / 2.0,
                y * cos - x * sin + old_height / 2.0,
            )
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Skew {
    pub horizontally: i32,
    pub vertically: i32,
}

impl Skew {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        if self.horizontally == 0 && self.vertically == 0 {
            return Ok(image);
        }
        let (width, height) = (f64::from(image.width()), f64::from(image.height()));
        let across = f64::from(self.horizontally);
        let down = f64::from(self.vertically);
        let shear_x = across / height;
        let shear_y = down / width;
        let determinant = 1.0 - shear_x * shear_y;
        if determinant.abs() < 1e-6 {
            return Ok(image);
        }
        let start_x = (-across).max(0.0);
        let start_y = (-down).max(0.0);
        warp(
            &image,
            i64::from(image.width()) + i64::from(self.horizontally).abs(),
            i64::from(image.height()) + i64::from(self.vertically).abs(),
            |x, y| {
                let (x, y) = (x - start_x, y - start_y);
                (
                    (x - shear_x * y) / determinant,
                    (y - shear_y * x) / determinant,
                )
            },
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoundedCorners {
    pub radius: u32,
}

impl Default for RoundedCorners {
    fn default() -> Self {
        Self { radius: 20 }
    }
}

impl RoundedCorners {
    pub(super) fn apply(&self, image: &mut Image) {
        let (width, height) = (image.width(), image.height());
        let radius = self.radius.min(width / 2).min(height / 2);
        let edge = f64::from(radius);
        for y in 0..radius {
            for x in 0..radius {
                let dx = edge - f64::from(x) - 0.5;
                let dy = edge - f64::from(y) - 0.5;
                let coverage = (edge - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
                for (px, py) in [
                    (x, y),
                    (width - 1 - x, y),
                    (x, height - 1 - y),
                    (width - 1 - x, height - 1 - y),
                ] {
                    if let Ok(mut pixel) = image.pixel(px, py) {
                        pixel[3] = (f64::from(pixel[3]) * coverage).round() as u8;
                        let _ = image.set_pixel(px, py, pixel);
                    }
                }
            }
        }
    }
}
