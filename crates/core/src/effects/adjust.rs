use serde::{Deserialize, Serialize};

use crate::image::Image;

use super::pixels::{channel, for_each};
use super::Color;

const RED: f32 = 0.212_671;
const GREEN: f32 = 0.715_160;
const BLUE: f32 = 0.072_169;

type Matrix = [[f32; 5]; 5];

const IDENTITY: Matrix = [
    [1.0, 0.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 0.0, 1.0],
];

fn colours(red: [f32; 3], green: [f32; 3], blue: [f32; 3], offset: [f32; 3]) -> Matrix {
    let mut matrix = IDENTITY;
    for (row, values) in [(0, red), (1, green), (2, blue), (4, offset)] {
        matrix[row][..3].copy_from_slice(&values);
    }
    matrix
}

fn transform(image: &mut Image, matrix: &Matrix) {
    for_each(image, |pixel| {
        let input = [
            f32::from(pixel[2]) / 255.0,
            f32::from(pixel[1]) / 255.0,
            f32::from(pixel[0]) / 255.0,
            f32::from(pixel[3]) / 255.0,
            1.0,
        ];
        let output = |column: usize| {
            let value: f32 = (0..5).map(|row| input[row] * matrix[row][column]).sum();
            channel(value * 255.0)
        };
        let result = [output(2), output(1), output(0), output(3)];
        pixel.copy_from_slice(&result);
    });
}

pub(super) fn black_white(image: &mut Image) {
    transform(image, &colours([1.5; 3], [1.5; 3], [1.5; 3], [-1.0; 3]));
}

pub(super) fn inverse(image: &mut Image) {
    transform(
        image,
        &colours(
            [-1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, -1.0],
            [1.0; 3],
        ),
    );
}

pub(super) fn polaroid(image: &mut Image) {
    transform(
        image,
        &colours(
            [1.438, -0.062, -0.062],
            [-0.122, 1.378, -0.122],
            [-0.016, -0.016, 1.483],
            [-0.03, 0.05, -0.02],
        ),
    );
}

macro_rules! single_value {
    ($name:ident, $default:expr) => {
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct $name {
            pub value: f32,
        }

        impl Default for $name {
            fn default() -> Self {
                Self { value: $default }
            }
        }
    };
}

single_value!(Brightness, 0.0);
single_value!(Contrast, 1.0);
single_value!(Gamma, 1.0);
single_value!(Grayscale, 1.0);
single_value!(Saturation, 1.0);
single_value!(Sepia, 1.0);

impl Brightness {
    pub(super) fn apply(&self, image: &mut Image) {
        let mut matrix = IDENTITY;
        matrix[4][..3].fill(self.value);
        transform(image, &matrix);
    }
}

impl Contrast {
    pub(super) fn apply(&self, image: &mut Image) {
        let value = self.value;
        transform(
            image,
            &colours(
                [value, 0.0, 0.0],
                [0.0, value, 0.0],
                [0.0, 0.0, value],
                [0.0; 3],
            ),
        );
    }
}

impl Gamma {
    pub(super) fn apply(&self, image: &mut Image) {
        let power = 1.0 / f64::from(self.value.clamp(0.1, 5.0));
        let table: [u8; 256] = std::array::from_fn(|index| {
            (255.0 * (index as f64 / 255.0).powf(power))
                .round()
                .clamp(0.0, 255.0) as u8
        });
        for_each(image, |pixel| {
            for value in &mut pixel[..3] {
                *value = table[usize::from(*value)];
            }
        });
    }
}

impl Grayscale {
    pub(super) fn apply(&self, image: &mut Image) {
        let value = self.value;
        transform(
            image,
            &colours(
                [RED * value; 3],
                [GREEN * value; 3],
                [BLUE * value; 3],
                [0.0; 3],
            ),
        );
    }
}

impl Saturation {
    pub(super) fn apply(&self, image: &mut Image) {
        let value = self.value;
        let rest = 1.0 - value;
        transform(
            image,
            &colours(
                [rest * RED + value, rest * RED, rest * RED],
                [rest * GREEN, rest * GREEN + value, rest * GREEN],
                [rest * BLUE, rest * BLUE, rest * BLUE + value],
                [0.0; 3],
            ),
        );
    }
}

impl Sepia {
    pub(super) fn apply(&self, image: &mut Image) {
        let value = self.value;
        transform(
            image,
            &colours(
                [0.393, 0.349, 0.272].map(|part| part * value),
                [0.769, 0.686, 0.534].map(|part| part * value),
                [0.189, 0.168, 0.131].map(|part| part * value),
                [0.0; 3],
            ),
        );
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alpha {
    pub value: f32,
    pub addition: f32,
}

impl Default for Alpha {
    fn default() -> Self {
        Self {
            value: 1.0,
            addition: 0.0,
        }
    }
}

impl Alpha {
    pub(super) fn apply(&self, image: &mut Image) {
        let mut matrix = IDENTITY;
        matrix[3][3] = self.value;
        matrix[4][3] = self.addition;
        transform(image, &matrix);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hue {
    pub angle: f32,
}

impl Hue {
    pub(super) fn apply(&self, image: &mut Image) {
        let (s, c) = self.angle.to_radians().sin_cos();
        transform(
            image,
            &colours(
                [
                    RED + c * (1.0 - RED) - s * RED,
                    RED - c * RED + s * 0.143,
                    RED - c * RED - s * (1.0 - RED),
                ],
                [
                    GREEN - c * GREEN - s * GREEN,
                    GREEN + c * (1.0 - GREEN) + s * 0.14,
                    GREEN - c * GREEN + s * GREEN,
                ],
                [
                    BLUE - c * BLUE + s * (1.0 - BLUE),
                    BLUE - c * BLUE - s * 0.283,
                    BLUE + c * (1.0 - BLUE) + s * BLUE,
                ],
                [0.0; 3],
            ),
        );
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Colorize {
    pub color: Color,
    pub value: f32,
}

impl Default for Colorize {
    fn default() -> Self {
        Self {
            color: Color::RED,
            value: 0.0,
        }
    }
}

impl Colorize {
    pub(super) fn apply(&self, image: &mut Image) {
        let tint = [self.color.0.r, self.color.0.g, self.color.0.b]
            .map(|part| self.value * f32::from(part) / 255.0);
        let rest = 1.0 - self.value;
        transform(
            image,
            &colours(
                [rest + tint[0] * RED, tint[1] * RED, tint[2] * RED],
                [tint[0] * GREEN, rest + tint[1] * GREEN, tint[2] * GREEN],
                [tint[0] * BLUE, tint[1] * BLUE, rest + tint[2] * BLUE],
                [0.0; 3],
            ),
        );
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MatrixColor {
    pub rr: f32,
    pub rg: f32,
    pub rb: f32,
    pub ra: f32,
    pub ro: f32,
    pub gr: f32,
    pub gg: f32,
    pub gb: f32,
    pub ga: f32,
    pub go: f32,
    pub br: f32,
    pub bg: f32,
    pub bb: f32,
    pub ba: f32,
    pub bo: f32,
    pub ar: f32,
    pub ag: f32,
    pub ab: f32,
    pub aa: f32,
    pub ao: f32,
}

impl Default for MatrixColor {
    fn default() -> Self {
        Self {
            rr: 1.0,
            rg: 0.0,
            rb: 0.0,
            ra: 0.0,
            ro: 0.0,
            gr: 0.0,
            gg: 1.0,
            gb: 0.0,
            ga: 0.0,
            go: 0.0,
            br: 0.0,
            bg: 0.0,
            bb: 1.0,
            ba: 0.0,
            bo: 0.0,
            ar: 0.0,
            ag: 0.0,
            ab: 0.0,
            aa: 1.0,
            ao: 0.0,
        }
    }
}

impl MatrixColor {
    pub(super) fn apply(&self, image: &mut Image) {
        transform(
            image,
            &[
                [self.rr, self.gr, self.br, self.ar, 0.0],
                [self.rg, self.gg, self.bg, self.ag, 0.0],
                [self.rb, self.gb, self.bb, self.ab, 0.0],
                [self.ra, self.ga, self.ba, self.aa, 0.0],
                [self.ro, self.go, self.bo, self.ao, 1.0],
            ],
        );
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplaceColor {
    pub source: Color,
    pub auto_source: bool,
    pub target: Color,
    pub threshold: u32,
}

impl Default for ReplaceColor {
    fn default() -> Self {
        Self {
            source: Color::WHITE,
            auto_source: false,
            target: Color::TRANSPARENT,
            threshold: 0,
        }
    }
}

impl ReplaceColor {
    pub(super) fn apply(&self, image: &mut Image) {
        let source = match image.pixel(0, 0) {
            Ok(first) if self.auto_source => first,
            _ => self.source.bgra(),
        };
        let target = self.target.bgra();
        for_each(image, |pixel| {
            let matches = if self.threshold == 0 {
                pixel == source
            } else {
                let difference: u32 = (0..3)
                    .map(|index| u32::from(pixel[index].abs_diff(source[index])))
                    .sum();
                difference <= self.threshold
            };
            if matches {
                pixel.copy_from_slice(&target);
            }
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SelectiveColor {
    pub light: Color,
    pub dark: Color,
    pub palette_size: u32,
}

impl Default for SelectiveColor {
    fn default() -> Self {
        Self {
            light: Color::WHITE,
            dark: Color::BLACK,
            palette_size: 10,
        }
    }
}

fn brightness(red: u8, green: u8, blue: u8) -> i32 {
    let square = |value: u8| f64::from(value) * f64::from(value);
    (square(red) * 0.299 + square(green) * 0.587 + square(blue) * 0.114).sqrt() as i32
}

impl SelectiveColor {
    pub(super) fn apply(&self, image: &mut Image) {
        let size = self.palette_size.clamp(2, 100);
        let palette: Vec<(i32, [u8; 3])> = (0..size)
            .map(|index| {
                let amount = index as f32 / (size - 1) as f32;
                let mix = |from: u8, to: u8| {
                    (f32::from(from) + (f32::from(to) - f32::from(from)) * amount) as u8
                };
                let (light, dark) = (self.light.0, self.dark.0);
                let (red, green, blue) = (
                    mix(light.r, dark.r),
                    mix(light.g, dark.g),
                    mix(light.b, dark.b),
                );
                (brightness(red, green, blue), [blue, green, red])
            })
            .collect();
        for_each(image, |pixel| {
            let level = brightness(pixel[2], pixel[1], pixel[0]);
            if let Some((_, colour)) = palette.iter().min_by_key(|(at, _)| (at - level).abs()) {
                pixel[..3].copy_from_slice(colour);
            }
        });
    }
}
