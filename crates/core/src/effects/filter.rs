use serde::{Deserialize, Serialize};

use crate::image::Image;

use super::paint::{Gradient, Paint};
use super::pixels::{blank, blit, channel, for_each, over, premultiplied, straight};
use super::shape::{closed_spline, mask};
use super::{Color, EffectError, Offset, Sides, Skew};

const MAX_RADIUS: u32 = 500;
const MAX_OUTLINE: u32 = 100;

fn box_pass(line: &mut [[f32; 4]], radius: usize, scratch: &mut Vec<[f32; 4]>) {
    scratch.clear();
    scratch.extend_from_slice(line);
    let mut total = [0.0_f64; 4];
    let mut count = 0_u32;
    let add = |total: &mut [f64; 4], value: [f32; 4], sign: f64| {
        for index in 0..4 {
            total[index] += f64::from(value[index]) * sign;
        }
    };
    for value in scratch.iter().take(radius + 1) {
        add(&mut total, *value, 1.0);
        count += 1;
    }
    for (index, out) in line.iter_mut().enumerate() {
        *out = std::array::from_fn(|at| (total[at] / f64::from(count)) as f32);
        if let Some(value) = scratch.get(index + radius + 1) {
            add(&mut total, *value, 1.0);
            count += 1;
        }
        if let Some(value) = index.checked_sub(radius).and_then(|at| scratch.get(at)) {
            add(&mut total, *value, -1.0);
            count -= 1;
        }
    }
}

fn lines(image: &mut Image, mut change: impl FnMut(&mut [[f32; 4]])) {
    let (width, height) = (image.width(), image.height());
    let mut line = Vec::new();
    for y in 0..height {
        if let Some(row) = image.row_mut(y) {
            line.clear();
            line.extend(row.chunks_exact(4).map(premultiplied));
            change(&mut line);
            for (pixel, value) in row.chunks_exact_mut(4).zip(&line) {
                pixel.copy_from_slice(&straight(*value));
            }
        }
    }
    for x in 0..width {
        line.clear();
        line.extend((0..height).map(|y| premultiplied(&image.pixel(x, y).unwrap_or_default())));
        change(&mut line);
        for (y, value) in (0..height).zip(&line) {
            let _ = image.set_pixel(x, y, straight(*value));
        }
    }
}

pub(super) fn box_blur(image: &mut Image, radius: u32) {
    let radius = (radius.min(MAX_RADIUS) / 2) as usize;
    if radius == 0 {
        return;
    }
    let mut scratch = Vec::new();
    for _ in 0..2 {
        lines(image, |line| box_pass(line, radius, &mut scratch));
    }
}

fn gaussian_blur(image: &mut Image, radius: u32) {
    let radius = i64::from(radius.min(MAX_RADIUS));
    if radius == 0 {
        return;
    }
    let sigma = radius as f64 / 3.0;
    let mut kernel: Vec<f32> = (-radius..=radius)
        .map(|at| (-((at * at) as f64) / (2.0 * sigma * sigma)).exp() as f32)
        .collect();
    let total: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|weight| *weight /= total);
    let mut scratch: Vec<[f32; 4]> = Vec::new();
    lines(image, |line| {
        scratch.clear();
        scratch.extend_from_slice(line);
        let last = scratch.len() as i64 - 1;
        for (index, out) in line.iter_mut().enumerate() {
            let mut sum = [0.0; 4];
            for (offset, weight) in (-radius..=radius).zip(&kernel) {
                let value = scratch[(index as i64 + offset).clamp(0, last) as usize];
                for at in 0..4 {
                    sum[at] += value[at] * weight;
                }
            }
            *out = sum;
        }
    });
}

pub(super) fn convolve(
    image: &Image,
    kernel: &[f64; 9],
    offset: f64,
) -> Result<Image, EffectError> {
    let mut output = blank(i64::from(image.width()), i64::from(image.height()))?;
    let (last_x, last_y) = (i64::from(image.width()) - 1, i64::from(image.height()) - 1);
    for y in 0..image.height() {
        for x in 0..image.width() {
            let mut sum = [0.0; 3];
            for (index, weight) in kernel.iter().enumerate() {
                let at_x = (i64::from(x) + index as i64 % 3 - 1).clamp(0, last_x) as u32;
                let at_y = (i64::from(y) + index as i64 / 3 - 1).clamp(0, last_y) as u32;
                let pixel = image.pixel(at_x, at_y)?;
                for at in 0..3 {
                    sum[at] += weight * f64::from(pixel[at]);
                }
            }
            let mut pixel = image.pixel(x, y)?;
            for at in 0..3 {
                pixel[at] = channel((sum[at] + offset) as f32);
            }
            output.set_pixel(x, y, pixel)?;
        }
    }
    Ok(output)
}

pub(super) fn smooth(image: &Image) -> Result<Image, EffectError> {
    convolve(image, &[1.0 / 9.0; 9], 0.0)
}

pub(super) fn sharpen(image: &Image) -> Result<Image, EffectError> {
    let side = -2.0 / 3.0;
    convolve(
        image,
        &[0.0, side, 0.0, side, 11.0 / 3.0, side, 0.0, side, 0.0],
        0.0,
    )
}

pub(super) fn mean_removal(image: &Image) -> Result<Image, EffectError> {
    let mut kernel = [-1.0; 9];
    kernel[4] = 9.0;
    convolve(image, &kernel, 0.0)
}

pub(super) fn emboss(image: &Image) -> Result<Image, EffectError> {
    convolve(
        image,
        &[-1.0, 0.0, -1.0, 0.0, 4.0, 0.0, -1.0, 0.0, -1.0],
        127.0,
    )
}

pub(super) fn edge_detect(image: &Image) -> Result<Image, EffectError> {
    convolve(
        image,
        &[-1.0, -1.0, -1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        127.0,
    )
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MatrixConvolution {
    pub matrix: [i32; 9],
    pub factor: f64,
    pub offset: u8,
}

impl Default for MatrixConvolution {
    fn default() -> Self {
        Self {
            matrix: [0, 0, 0, 0, 1, 0, 0, 0, 0],
            factor: 1.0,
            offset: 0,
        }
    }
}

impl MatrixConvolution {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        if self.factor == 0.0 || !self.factor.is_finite() {
            return Ok(image);
        }
        let kernel = self.matrix.map(|value| f64::from(value) / self.factor);
        convolve(&image, &kernel, f64::from(self.offset))
    }
}

macro_rules! radius {
    ($name:ident, $field:ident, $default:expr) => {
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct $name {
            pub $field: u32,
        }

        impl Default for $name {
            fn default() -> Self {
                Self { $field: $default }
            }
        }
    };
}

radius!(Blur, radius, 15);
radius!(GaussianBlur, radius, 15);
radius!(ColorDepth, bits_per_channel, 4);

impl Blur {
    pub(super) fn apply(&self, image: &mut Image) {
        box_blur(image, self.radius);
    }
}

impl GaussianBlur {
    pub(super) fn apply(&self, image: &mut Image) {
        gaussian_blur(image, self.radius);
    }
}

impl ColorDepth {
    pub(super) fn apply(&self, image: &mut Image) {
        if !(1..=8).contains(&self.bits_per_channel) {
            return;
        }
        let step = 255.0 / f64::from((1_u32 << self.bits_per_channel) - 1);
        for_each(image, |pixel| {
            for value in &mut pixel[..3] {
                *value = ((f64::from(*value) / step).round() * step).round() as u8;
            }
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pixelate {
    pub size: u32,
    pub border_size: u32,
    pub border_color: Color,
}

impl Default for Pixelate {
    fn default() -> Self {
        Self {
            size: 10,
            border_size: 0,
            border_color: Color::BLACK,
        }
    }
}

impl Pixelate {
    pub(super) fn apply(&self, image: &mut Image) -> Result<(), EffectError> {
        if self.size <= 1 {
            return Ok(());
        }
        let (width, height) = (image.width(), image.height());
        for top in (0..height).step_by(self.size as usize) {
            for left in (0..width).step_by(self.size as usize) {
                let right = left.saturating_add(self.size).min(width);
                let bottom = top.saturating_add(self.size).min(height);
                let mut sum = [0.0_f64; 4];
                for y in top..bottom {
                    for x in left..right {
                        let pixel = image.pixel(x, y)?;
                        let weight = f64::from(pixel[3]) / 255.0;
                        for at in 0..3 {
                            sum[at] += f64::from(pixel[at]) * weight;
                        }
                        sum[3] += weight;
                    }
                }
                let count = f64::from(right - left) * f64::from(bottom - top);
                let colour = if sum[3] == 0.0 {
                    [0; 4]
                } else {
                    [
                        (sum[0] / sum[3]).round() as u8,
                        (sum[1] / sum[3]).round() as u8,
                        (sum[2] / sum[3]).round() as u8,
                        (sum[3] / count * 255.0).round() as u8,
                    ]
                };
                for y in top..bottom {
                    for x in left..right {
                        image.set_pixel(x, y, colour)?;
                    }
                }
            }
        }
        if self.border_size > 0 && self.border_color.0.a > 0 {
            let edge = f64::from(self.border_size) / 2.0;
            let size = f64::from(self.size);
            let mut grid = blank(i64::from(width), i64::from(height))?;
            let near = |at: u32| {
                let centre = f64::from(at % self.size) + 0.5;
                centre <= edge || centre >= size - edge
            };
            for y in 0..height {
                for x in 0..width {
                    if near(x) || near(y) {
                        grid.set_pixel(x, y, self.border_color.bgra())?;
                    }
                }
            }
            over(image, &grid, 0, 0);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RgbSplit {
    pub red: Offset,
    pub green: Offset,
    pub blue: Offset,
}

impl Default for RgbSplit {
    fn default() -> Self {
        Self {
            red: Offset::new(-5, 0),
            green: Offset::new(0, 0),
            blue: Offset::new(5, 0),
        }
    }
}

impl RgbSplit {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        let mut output = blank(i64::from(image.width()), i64::from(image.height()))?;
        let (last_x, last_y) = (i64::from(image.width()) - 1, i64::from(image.height()) - 1);
        for y in 0..image.height() {
            for x in 0..image.width() {
                let at = |offset: Offset| {
                    image.pixel(
                        (i64::from(x) - i64::from(offset.x)).clamp(0, last_x) as u32,
                        (i64::from(y) - i64::from(offset.y)).clamp(0, last_y) as u32,
                    )
                };
                let (red, green, blue) = (at(self.red)?, at(self.green)?, at(self.blue)?);
                let scaled =
                    |value: u8, alpha: u8| (u16::from(value) * u16::from(alpha) / 255) as u8;
                let alpha = (u16::from(red[3]) + u16::from(green[3]) + u16::from(blue[3])) / 3;
                output.set_pixel(
                    x,
                    y,
                    [
                        scaled(blue[0], blue[3]),
                        scaled(green[1], green[3]),
                        scaled(red[2], red[3]),
                        alpha as u8,
                    ],
                )?;
            }
        }
        Ok(output)
    }
}

fn silhouette(
    image: &Image,
    width: i64,
    height: i64,
    at: i64,
    colour: Color,
) -> Result<Image, EffectError> {
    let mut output = blank(width, height)?;
    blit(&mut output, image, at, at);
    let [blue, green, red, _] = colour.bgra();
    for_each(&mut output, |pixel| {
        let alpha = pixel[3];
        pixel.copy_from_slice(&[blue, green, red, alpha]);
    });
    Ok(output)
}

fn scale_alpha(image: &mut Image, factor: f32) {
    for_each(image, |pixel| {
        pixel[3] = channel(f32::from(pixel[3]) * factor);
    });
}

fn underlay(
    image: &Image,
    under: &Image,
    inset: i64,
    offset: Offset,
) -> Result<Image, EffectError> {
    let (x, y) = (i64::from(offset.x), i64::from(offset.y));
    let mut output = blank(
        i64::from(under.width()) + x.abs(),
        i64::from(under.height()) + y.abs(),
    )?;
    blit(&mut output, under, x.max(0), y.max(0));
    over(
        &mut output,
        image,
        inset.max(inset - x),
        inset.max(inset - y),
    );
    Ok(output)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shadow {
    pub opacity: f32,
    pub size: u32,
    pub darkness: f32,
    pub color: Color,
    pub offset: Offset,
    pub auto_resize: bool,
}

impl Default for Shadow {
    fn default() -> Self {
        Self {
            opacity: 0.6,
            size: 10,
            darkness: 0.0,
            color: Color::BLACK,
            offset: Offset::new(0, 0),
            auto_resize: true,
        }
    }
}

impl Shadow {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        let size = i64::from(self.size.min(MAX_RADIUS));
        let mut shadow = silhouette(
            &image,
            i64::from(image.width()) + size * 2,
            i64::from(image.height()) + size * 2,
            size,
            self.color,
        )?;
        scale_alpha(
            &mut shadow,
            self.opacity.clamp(0.0, 1.0) * f32::from(self.color.0.a) / 255.0,
        );
        box_blur(&mut shadow, self.size);
        if self.darkness > 0.0 {
            scale_alpha(&mut shadow, self.darkness + 1.0);
        }
        if self.auto_resize {
            return underlay(&image, &shadow, size, self.offset);
        }
        let mut output = blank(i64::from(image.width()), i64::from(image.height()))?;
        blit(
            &mut output,
            &shadow,
            i64::from(self.offset.x) - size,
            i64::from(self.offset.y) - size,
        );
        over(&mut output, &image, 0, 0);
        Ok(output)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glow {
    pub size: u32,
    pub strength: f32,
    pub color: Color,
    pub offset: Offset,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient: Option<Gradient>,
}

impl Default for Glow {
    fn default() -> Self {
        Self {
            size: 20,
            strength: 1.0,
            color: Color::WHITE,
            offset: Offset::new(0, 0),
            gradient: None,
        }
    }
}

impl Glow {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        if self.strength < 0.1 {
            return Ok(image);
        }
        let size = i64::from(self.size.min(MAX_RADIUS));
        let mut glow = silhouette(
            &image,
            i64::from(image.width()) + size * 2,
            i64::from(image.height()) + size * 2,
            size,
            self.color,
        )?;
        box_blur(&mut glow, self.size);
        let alpha = match &self.gradient {
            Some(gradient) => {
                let (width, height) = (glow.width(), glow.height());
                Paint::new(self.color, Some(gradient), width, height).through(&mut glow);
                self.strength
            }
            None => self.strength * f32::from(self.color.0.a) / 255.0,
        };
        scale_alpha(&mut glow, alpha);
        underlay(&image, &glow, size, self.offset)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Outline {
    pub size: u32,
    pub padding: u32,
    pub color: Color,
    pub outline_only: bool,
}

impl Default for Outline {
    fn default() -> Self {
        Self {
            size: 1,
            padding: 0,
            color: Color::BLACK,
            outline_only: false,
        }
    }
}

impl Outline {
    pub(super) fn apply(&self, mut image: Image) -> Result<Image, EffectError> {
        let inner = self.padding.min(MAX_OUTLINE);
        let outer = inner + self.size.clamp(1, MAX_OUTLINE) + 1;
        let reach = i64::from(outer);
        let mut offsets: Vec<(f32, i64, i64)> = (-reach..=reach)
            .flat_map(|y| (-reach..=reach).map(move |x| (((x * x + y * y) as f32).sqrt(), x, y)))
            .filter(|(distance, ..)| *distance < outer as f32)
            .collect();
        offsets.sort_by(|a, b| a.0.total_cmp(&b.0));
        let opaque = |x: i64, y: i64| match (u32::try_from(x), u32::try_from(y)) {
            (Ok(x), Ok(y)) => image.pixel(x, y).is_ok_and(|pixel| pixel[3] == 255),
            _ => false,
        };
        let mut outline = blank(i64::from(image.width()), i64::from(image.height()))?;
        let [blue, green, red, alpha] = self.color.bgra();
        for y in 0..image.height() {
            for x in 0..image.width() {
                let nearest = offsets
                    .iter()
                    .find(|(_, dx, dy)| opaque(i64::from(x) + dx, i64::from(y) + dy));
                let Some((distance, ..)) = nearest else {
                    continue;
                };
                let coverage = (distance - inner as f32)
                    .min(outer as f32 - distance)
                    .clamp(0.0, 1.0);
                if coverage > 0.0 {
                    let alpha = channel(f32::from(alpha) * coverage);
                    outline.set_pixel(x, y, [blue, green, red, alpha])?;
                }
            }
        }
        if self.outline_only {
            return Ok(outline);
        }
        over(&mut image, &outline, 0, 0);
        Ok(image)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reflection {
    pub percentage: u32,
    pub max_alpha: u8,
    pub min_alpha: u8,
    pub offset: i32,
    pub skew: bool,
    pub skew_size: i32,
}

impl Default for Reflection {
    fn default() -> Self {
        Self {
            percentage: 20,
            max_alpha: 255,
            min_alpha: 0,
            offset: 0,
            skew: false,
            skew_size: 25,
        }
    }
}

impl Reflection {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        let percentage = u64::from(self.percentage.clamp(1, 100));
        let rows = (u64::from(image.height()) * percentage / 100).max(1) as u32;
        let mut reflection = blank(i64::from(image.width()), i64::from(rows))?;
        for y in 0..rows {
            let along = y as f32 / (rows.max(2) - 1) as f32;
            let fade = f32::from(self.max_alpha)
                + (f32::from(self.min_alpha) - f32::from(self.max_alpha)) * along;
            for x in 0..image.width() {
                let mut pixel = image.pixel(x, image.height() - 1 - y)?;
                pixel[3] = channel(f32::from(pixel[3]) * fade / 255.0);
                reflection.set_pixel(x, y, pixel)?;
            }
        }
        if self.skew {
            reflection = Skew {
                horizontally: self.skew_size,
                vertically: 0,
            }
            .apply(reflection)?;
        }
        let top = i64::from(image.height()) + i64::from(self.offset);
        let mut output = blank(
            i64::from(reflection.width()),
            top + i64::from(reflection.height()),
        )?;
        blit(&mut output, &image, 0, 0);
        over(&mut output, &reflection, 0, top);
        Ok(output)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Slice {
    pub min_height: u32,
    pub max_height: u32,
    pub min_shift: u32,
    pub max_shift: u32,
}

impl Default for Slice {
    fn default() -> Self {
        Self {
            min_height: 10,
            max_height: 100,
            min_shift: 0,
            max_shift: 10,
        }
    }
}

fn between(one: u32, other: u32) -> u32 {
    rand::random_range(one.min(other)..=one.max(other))
}

impl Slice {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        let mut output = blank(i64::from(image.width()), i64::from(image.height()))?;
        let mut top = 0;
        while top < image.height() {
            let rows = between(self.min_height, self.max_height).max(1);
            let shift = i64::from(between(self.min_shift, self.max_shift));
            let shift = if rand::random::<bool>() {
                shift
            } else {
                -shift
            };
            let bottom = top.saturating_add(rows).min(image.height());
            for y in top..bottom {
                for x in 0..image.width() {
                    let from = i64::from(x) - shift;
                    if let Ok(from) = u32::try_from(from) {
                        if let Ok(pixel) = image.pixel(from, y) {
                            output.set_pixel(x, y, pixel)?;
                        }
                    }
                }
            }
            top = bottom;
        }
        Ok(output)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TornEdge {
    pub depth: u32,
    pub range: u32,
    pub sides: Sides,
    pub curved: bool,
}

impl Default for TornEdge {
    fn default() -> Self {
        Self {
            depth: 15,
            range: 20,
            sides: Sides::default(),
            curved: true,
        }
    }
}

impl TornEdge {
    pub(super) fn apply(&self, image: &mut Image) {
        if self.depth == 0 || self.range == 0 {
            return;
        }
        let (width, height) = (f64::from(image.width()), f64::from(image.height()));
        let depth = f64::from(self.depth).min(width / 2.0).min(height / 2.0);
        let range = f64::from(self.range);
        let across = (width / range).floor() > 1.0;
        let down = (height / range).floor() > 1.0;
        let sides = Sides {
            top: self.sides.top && across,
            bottom: self.sides.bottom && across,
            left: self.sides.left && down,
            right: self.sides.right && down,
        };
        if sides == Sides::none() {
            return;
        }
        let points = outline_points(width, height, depth, range, sides, |_| {
            rand::random_range(0.0..=depth)
        });
        let points = if self.curved {
            closed_spline(&points)
        } else {
            points
        };
        mask(image, &points);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WaveEdge {
    pub depth: u32,
    pub range: u32,
    pub sides: Sides,
}

impl Default for WaveEdge {
    fn default() -> Self {
        Self {
            depth: 15,
            range: 20,
            sides: Sides::default(),
        }
    }
}

impl WaveEdge {
    pub(super) fn apply(&self, image: &mut Image) {
        if self.depth == 0 || self.range == 0 || self.sides == Sides::none() {
            return;
        }
        let (width, height) = (f64::from(image.width()), f64::from(image.height()));
        let depth = f64::from(self.depth).min(width / 2.0).min(height / 2.0);
        let range = f64::from(self.range);
        let step = (range / depth).floor().clamp(1.0, 10.0);
        let wave = |length: f64| {
            let count = ((length / range + 1.0) / 2.0)
                .floor()
                .mul_add(2.0, 0.0)
                .max(2.0)
                - 1.0;
            length / count
        };
        let across = wave(width);
        let down = wave(height);
        let points = outline_points(width, height, depth, step, self.sides, |(at, vertical)| {
            let half = if vertical { down } else { across };
            (1.0 - (at * std::f64::consts::PI / half).cos()) * depth / 2.0
        });
        mask(image, &points);
    }
}

fn outline_points(
    width: f64,
    height: f64,
    depth: f64,
    step: f64,
    sides: Sides,
    mut inset: impl FnMut((f64, bool)) -> f64,
) -> Vec<(f64, f64)> {
    let along = |from: f64, to: f64| {
        let count = ((to - from) / step).ceil().max(1.0) as usize;
        (0..count).map(move |index| (from + index as f64 * step).min(to))
    };
    let start = |on: bool| if on { depth } else { 0.0 };
    let (left, right) = (start(sides.left), width - start(sides.right));
    let (top, bottom) = (start(sides.top), height - start(sides.bottom));
    let mut points = Vec::new();
    if sides.top {
        points.extend(along(left, right).map(|x| (x, inset((x, false)))));
    } else {
        points.push((left, 0.0));
    }
    if sides.right {
        points.extend(along(top, bottom).map(|y| (width - depth + inset((y, true)), y)));
    } else {
        points.push((width, top));
    }
    if sides.bottom {
        points.extend(
            along(left, right)
                .map(|x| left + right - x)
                .map(|x| (x, height - depth + inset((x, false)))),
        );
    } else {
        points.push((right, height));
    }
    if sides.left {
        points.extend(
            along(top, bottom)
                .map(|y| top + bottom - y)
                .map(|y| (inset((y, true)), y)),
        );
    } else {
        points.push((0.0, bottom));
    }
    points
}
