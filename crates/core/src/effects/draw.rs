use serde::{Deserialize, Serialize};

use crate::image::Image;

use super::paint::{Gradient, GradientDirection, Paint};
use super::pixels::{blank, blit, for_each, over};
use super::shape::mask;
use super::{
    AutoCrop, Color, EffectError, Margins, Offset, Resize, Resources, Rotate, RoundedCorners,
    Shadow,
};

const MAX_BORDER: u32 = 500;
const MAX_PARTICLES: u32 = 1_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    #[default]
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    MiddleCenter,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl Placement {
    pub(super) fn position(
        self,
        offset: Offset,
        outer: (u32, u32),
        inner: (u32, u32),
    ) -> (i64, i64) {
        use Placement::{
            BottomCenter, BottomLeft, BottomRight, MiddleCenter, MiddleLeft, MiddleRight,
            TopCenter, TopLeft, TopRight,
        };
        let spare = |outer: u32, inner: u32| i64::from(outer) - i64::from(inner);
        let (x, y) = (i64::from(offset.x), i64::from(offset.y));
        let left = match self {
            TopLeft | MiddleLeft | BottomLeft => x,
            TopCenter | MiddleCenter | BottomCenter => spare(outer.0, inner.0) / 2 + x,
            TopRight | MiddleRight | BottomRight => spare(outer.0, inner.0) - x,
        };
        let top = match self {
            TopLeft | TopCenter | TopRight => y,
            MiddleLeft | MiddleCenter | MiddleRight => spare(outer.1, inner.1) / 2 + y,
            BottomLeft | BottomCenter | BottomRight => spare(outer.1, inner.1) - y,
        };
        (left, top)
    }
}

fn behind(image: &Image, backdrop: &mut Image) {
    over(backdrop, image, 0, 0);
}

fn same_size(image: &Image) -> Result<Image, EffectError> {
    blank(i64::from(image.width()), i64::from(image.height()))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Background {
    pub color: Color,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient: Option<Gradient>,
}

impl Default for Background {
    fn default() -> Self {
        Self {
            color: Color::BLACK,
            gradient: None,
        }
    }
}

impl Background {
    pub(super) fn apply(&self, image: &Image) -> Result<Image, EffectError> {
        let mut output = same_size(image)?;
        Paint::new(
            self.color,
            self.gradient.as_ref(),
            image.width(),
            image.height(),
        )
        .fill(&mut output);
        behind(image, &mut output);
        Ok(output)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundImage {
    pub path: String,
    pub center: bool,
    pub tile: bool,
}

impl Default for BackgroundImage {
    fn default() -> Self {
        Self {
            path: String::new(),
            center: true,
            tile: false,
        }
    }
}

impl BackgroundImage {
    pub(super) fn apply(
        &self,
        image: Image,
        resources: &dyn Resources,
    ) -> Result<Image, EffectError> {
        if self.path.is_empty() {
            return Ok(image);
        }
        let backdrop = resources.image(&self.path)?;
        let mut output = same_size(&image)?;
        if self.tile {
            tile(&mut output, &backdrop);
        } else {
            let (left, top) = if self.center {
                Placement::MiddleCenter.position(
                    Offset::default(),
                    (image.width(), image.height()),
                    (backdrop.width(), backdrop.height()),
                )
            } else {
                (0, 0)
            };
            over(&mut output, &backdrop, left, top);
        }
        behind(&image, &mut output);
        Ok(output)
    }
}

fn tile(target: &mut Image, source: &Image) {
    for top in (0..target.height()).step_by(source.height() as usize) {
        for left in (0..target.width()).step_by(source.width() as usize) {
            over(target, source, i64::from(left), i64::from(top));
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BorderKind {
    #[default]
    Outside,
    Inside,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DashStyle {
    #[default]
    Solid,
    Dash,
    Dot,
    DashDot,
}

impl DashStyle {
    fn covers(self, along: u32, size: u32) -> bool {
        let pattern: &[u32] = match self {
            Self::Solid => return true,
            Self::Dash => &[3, 1],
            Self::Dot => &[1, 1],
            Self::DashDot => &[3, 1, 1, 1],
        };
        let total: u32 = pattern.iter().sum::<u32>() * size;
        let mut at = along % total;
        for (index, length) in pattern.iter().enumerate() {
            if at < length * size {
                return index % 2 == 0;
            }
            at -= length * size;
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Border {
    pub kind: BorderKind,
    pub size: u32,
    pub dash: DashStyle,
    pub color: Color,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient: Option<Gradient>,
}

impl Default for Border {
    fn default() -> Self {
        Self {
            kind: BorderKind::Outside,
            size: 1,
            dash: DashStyle::Solid,
            color: Color::BLACK,
            gradient: None,
        }
    }
}

impl Border {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        let size = self.size.min(MAX_BORDER);
        if size == 0 {
            return Ok(image);
        }
        let mut output = match self.kind {
            BorderKind::Inside => image,
            BorderKind::Outside => {
                let grow = i64::from(size) * 2;
                let mut output = blank(
                    i64::from(image.width()) + grow,
                    i64::from(image.height()) + grow,
                )?;
                blit(&mut output, &image, i64::from(size), i64::from(size));
                output
            }
        };
        let (width, height) = (output.width(), output.height());
        let paint = Paint::new(self.color, self.gradient.as_ref(), width, height);
        let mut frame = blank(i64::from(width), i64::from(height))?;
        for y in 0..height {
            for x in 0..width {
                let across = y < size || y >= height.saturating_sub(size);
                let down = x < size || x >= width.saturating_sub(size);
                let along = if across { x } else { y };
                if (across || down) && self.dash.covers(along, size) {
                    frame.set_pixel(x, y, paint.at(x, y))?;
                }
            }
        }
        over(&mut output, &frame, 0, 0);
        Ok(output)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checkerboard {
    pub size: u32,
    pub color: Color,
    pub color2: Color,
}

impl Default for Checkerboard {
    fn default() -> Self {
        Self {
            size: 10,
            color: Color::new(211, 211, 211, 255),
            color2: Color::WHITE,
        }
    }
}

impl Checkerboard {
    pub(super) fn apply(&self, image: &Image) -> Result<Image, EffectError> {
        let size = self.size.max(1);
        let mut output = same_size(image)?;
        for y in 0..output.height() {
            for x in 0..output.width() {
                let first = (x / size + y / size).is_multiple_of(2);
                let colour = if first { self.color } else { self.color2 };
                output.set_pixel(x, y, colour.bgra())?;
            }
        }
        behind(image, &mut output);
        Ok(output)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SizeMode {
    #[default]
    Original,
    Absolute,
    PercentageOfWatermark,
    PercentageOfCanvas,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turn {
    #[default]
    None,
    Right,
    Half,
    Left,
    FlipHorizontal,
    FlipVertical,
    Transpose,
    Transverse,
}

impl Turn {
    fn apply(self, image: Image) -> Result<Image, EffectError> {
        let (angle, mirror) = match self {
            Self::None => (0.0, false),
            Self::Right => (90.0, false),
            Self::Half => (180.0, false),
            Self::Left => (270.0, false),
            Self::FlipHorizontal => (0.0, true),
            Self::FlipVertical => (180.0, true),
            Self::Transpose => (90.0, true),
            Self::Transverse => (270.0, true),
        };
        let turned = Rotate {
            angle,
            ..Rotate::default()
        }
        .apply(image)?;
        super::Flip {
            horizontally: mirror,
            vertically: false,
        }
        .apply(turned)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Watermark {
    pub path: String,
    pub placement: Placement,
    pub offset: Offset,
    pub size_mode: SizeMode,
    pub width: u32,
    pub height: u32,
    pub turn: Turn,
    pub tile: bool,
    pub auto_hide: bool,
    pub replace_pixels: bool,
    pub opacity: u32,
}

impl Default for Watermark {
    fn default() -> Self {
        Self {
            path: String::new(),
            placement: Placement::TopLeft,
            offset: Offset::default(),
            size_mode: SizeMode::Original,
            width: 0,
            height: 0,
            turn: Turn::None,
            tile: false,
            auto_hide: false,
            replace_pixels: false,
            opacity: 100,
        }
    }
}

fn fade(image: &mut Image, percent: u32) {
    let percent = percent.min(100);
    for_each(image, |pixel| {
        pixel[3] = (u32::from(pixel[3]) * percent / 100) as u8;
    });
}

impl Watermark {
    fn sized(&self, mark: Image, canvas: (u32, u32)) -> Result<Image, EffectError> {
        let percent = |part: u32, of: u32| (u64::from(of) * u64::from(part) / 100) as u32;
        let (width, height) = match self.size_mode {
            SizeMode::Original => return Ok(mark),
            SizeMode::Absolute => (self.width, self.height),
            SizeMode::PercentageOfWatermark => (
                percent(self.width, mark.width()),
                percent(self.height, mark.height()),
            ),
            SizeMode::PercentageOfCanvas => (
                percent(self.width, canvas.0),
                percent(self.height, canvas.1),
            ),
        };
        Resize {
            width,
            height,
            ..Resize::default()
        }
        .apply(mark)
    }

    pub(super) fn apply(
        &self,
        mut image: Image,
        resources: &dyn Resources,
    ) -> Result<Image, EffectError> {
        if self.path.is_empty() || self.opacity == 0 {
            return Ok(image);
        }
        let canvas = (image.width(), image.height());
        let mut mark = self.sized(resources.image(&self.path)?, canvas)?;
        mark = self.turn.apply(mark)?;
        if self.auto_hide && (mark.width() > canvas.0 || mark.height() > canvas.1) {
            return Ok(image);
        }
        fade(&mut mark, self.opacity);
        let place = if self.replace_pixels { blit } else { over };
        if self.tile {
            for top in (0..canvas.1).step_by(mark.height() as usize) {
                for left in (0..canvas.0).step_by(mark.width() as usize) {
                    place(&mut image, &mark, i64::from(left), i64::from(top));
                }
            }
        } else {
            let (left, top) =
                self.placement
                    .position(self.offset, canvas, (mark.width(), mark.height()));
            place(&mut image, &mark, left, top);
        }
        Ok(image)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Particles {
    pub folder: String,
    pub count: u32,
    pub background: bool,
    pub random_size: bool,
    pub size_min: u32,
    pub size_max: u32,
    pub random_angle: bool,
    pub angle_min: i32,
    pub angle_max: i32,
    pub random_opacity: bool,
    pub opacity_min: u32,
    pub opacity_max: u32,
    pub no_overlap: bool,
    pub no_overlap_offset: i32,
    pub edge_overlap: bool,
}

impl Default for Particles {
    fn default() -> Self {
        Self {
            folder: String::new(),
            count: 1,
            background: false,
            random_size: false,
            size_min: 64,
            size_max: 128,
            random_angle: false,
            angle_min: 0,
            angle_max: 360,
            random_opacity: false,
            opacity_min: 0,
            opacity_max: 100,
            no_overlap: false,
            no_overlap_offset: 0,
            edge_overlap: false,
        }
    }
}

impl Particles {
    fn particle(&self, path: &str, resources: &dyn Resources) -> Result<Image, EffectError> {
        let mut particle = resources.image(path)?;
        if self.random_size {
            let size = rand::random_range(
                self.size_min.min(self.size_max)..=self.size_min.max(self.size_max),
            )
            .max(1);
            let wide = particle.width() >= particle.height();
            particle = Resize {
                width: if wide { size } else { 0 },
                height: if wide { 0 } else { size },
                ..Resize::default()
            }
            .apply(particle)?;
        }
        if self.random_angle {
            let angle = rand::random_range(
                self.angle_min.min(self.angle_max)..=self.angle_min.max(self.angle_max),
            );
            particle = Rotate {
                angle: angle as f32,
                ..Rotate::default()
            }
            .apply(particle)?;
        }
        if self.random_opacity {
            let opacity = rand::random_range(
                self.opacity_min.min(self.opacity_max)..=self.opacity_min.max(self.opacity_max),
            );
            fade(&mut particle, opacity);
        }
        Ok(particle)
    }

    pub(super) fn apply(
        &self,
        image: Image,
        resources: &dyn Resources,
    ) -> Result<Image, EffectError> {
        if self.folder.is_empty() || self.count == 0 {
            return Ok(image);
        }
        let files = resources.images_in(&self.folder)?;
        if files.is_empty() {
            return Ok(image);
        }
        let mut layer = same_size(&image)?;
        let mut taken: Vec<(i64, i64, i64, i64)> = Vec::new();
        for _ in 0..self.count.min(MAX_PARTICLES) {
            let path = &files[rand::random_range(0..files.len())];
            let particle = self.particle(path, resources)?;
            let (width, height) = (i64::from(particle.width()), i64::from(particle.height()));
            let range = |outer: u32, inner: i64| {
                let outer = i64::from(outer);
                if self.edge_overlap {
                    (-inner + 1).min(outer - 1)..=outer - 1
                } else {
                    0..=(outer - inner).max(0)
                }
            };
            for _ in 0..1_000 {
                let left = rand::random_range(range(image.width(), width));
                let top = rand::random_range(range(image.height(), height));
                let gap = i64::from(self.no_overlap_offset);
                let clear = taken.iter().all(|(x, y, w, h)| {
                    left >= x + w + gap
                        || *x >= left + width + gap
                        || top >= y + h + gap
                        || *y >= top + height + gap
                });
                if !self.no_overlap || clear {
                    over(&mut layer, &particle, left, top);
                    taken.push((left, top, width, height));
                    break;
                }
            }
        }
        if self.background {
            over(&mut layer, &image, 0, 0);
            return Ok(layer);
        }
        let mut output = image;
        over(&mut output, &layer, 0, 0);
        Ok(output)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Font {
    pub family: String,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
}

impl Default for Font {
    fn default() -> Self {
        Self::arial(11.25)
    }
}

impl Font {
    pub fn arial(size: f32) -> Self {
        Self {
            family: "Arial".to_owned(),
            size,
            bold: false,
            italic: false,
        }
    }

    pub fn pixels(&self) -> u32 {
        (self.size * 96.0 / 72.0).round().clamp(1.0, 1_000.0) as u32
    }
}

fn stamp(mask: &Image, color: Color, gradient: Option<&Gradient>) -> Image {
    let mut output = mask.clone();
    Paint::new(color, gradient, mask.width(), mask.height()).through(&mut output);
    output
}

fn rounded(width: u32, height: u32, radius: u32) -> Vec<(f64, f64)> {
    let (width, height) = (f64::from(width), f64::from(height));
    let radius = f64::from(radius).min(width / 2.0).min(height / 2.0);
    let corners = [
        (width - radius, radius, -90.0_f64),
        (width - radius, height - radius, 0.0),
        (radius, height - radius, 90.0),
        (radius, radius, 180.0),
    ];
    corners
        .iter()
        .flat_map(|&(x, y, start)| {
            (0..=12).map(move |step| {
                let angle = (start + f64::from(step) * 7.5).to_radians();
                (x + radius * angle.cos(), y + radius * angle.sin())
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextWatermark {
    pub text: String,
    pub placement: Placement,
    pub offset: Offset,
    pub auto_hide: bool,
    pub font: Font,
    pub color: Color,
    pub shadow: bool,
    pub shadow_color: Color,
    pub shadow_offset: Offset,
    pub corner_radius: u32,
    pub padding: Margins,
    pub border: bool,
    pub border_color: Color,
    pub border_size: u32,
    pub background: bool,
    pub background_color: Color,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient: Option<Gradient>,
}

impl Default for TextWatermark {
    fn default() -> Self {
        Self {
            text: "Text watermark".to_owned(),
            placement: Placement::BottomRight,
            offset: Offset::new(5, 5),
            auto_hide: false,
            font: Font::default(),
            color: Color::new(235, 235, 235, 255),
            shadow: true,
            shadow_color: Color::BLACK,
            shadow_offset: Offset::new(-1, -1),
            corner_radius: 4,
            padding: Margins::all(5),
            border: true,
            border_color: Color::BLACK,
            border_size: 1,
            background: true,
            background_color: Color::new(42, 47, 56, 255),
            gradient: None,
        }
    }
}

impl TextWatermark {
    fn label(&self, glyphs: &Image) -> Result<Image, EffectError> {
        let side = |value: i32| value.clamp(0, 1_000);
        let padding = self.padding;
        let width = i64::from(glyphs.width())
            + i64::from(side(padding.left))
            + i64::from(side(padding.right));
        let height = i64::from(glyphs.height())
            + i64::from(side(padding.top))
            + i64::from(side(padding.bottom));
        let mut label = blank(width, height)?;
        let (width, height) = (label.width(), label.height());
        let outline = rounded(width, height, self.corner_radius);
        if self.background {
            Paint::new(self.background_color, self.gradient.as_ref(), width, height)
                .fill(&mut label);
            mask(&mut label, &outline);
        }
        if self.border && self.border_size > 0 {
            let size = self.border_size.min(width / 2).min(height / 2);
            let mut ring = blank(i64::from(width), i64::from(height))?;
            Paint::new(self.border_color, None, width, height).fill(&mut ring);
            mask(&mut ring, &outline);
            if width > size * 2 && height > size * 2 {
                let inner: Vec<(f64, f64)> = rounded(
                    width - size * 2,
                    height - size * 2,
                    self.corner_radius.saturating_sub(size),
                )
                .into_iter()
                .map(|(x, y)| (x + f64::from(size), y + f64::from(size)))
                .collect();
                let mut hole = blank(i64::from(width), i64::from(height))?;
                Paint::new(Color::BLACK, None, width, height).fill(&mut hole);
                mask(&mut hole, &inner);
                for y in 0..height {
                    for x in 0..width {
                        let mut pixel = ring.pixel(x, y)?;
                        let cut = u16::from(255 - hole.pixel(x, y)?[3]);
                        pixel[3] = (u16::from(pixel[3]) * cut / 255) as u8;
                        ring.set_pixel(x, y, pixel)?;
                    }
                }
            }
            over(&mut label, &ring, 0, 0);
        }
        let (left, top) = (i64::from(side(padding.left)), i64::from(side(padding.top)));
        if self.shadow {
            over(
                &mut label,
                &stamp(glyphs, self.shadow_color, None),
                left + i64::from(self.shadow_offset.x),
                top + i64::from(self.shadow_offset.y),
            );
        }
        over(&mut label, &stamp(glyphs, self.color, None), left, top);
        Ok(label)
    }

    pub(super) fn apply(
        &self,
        mut image: Image,
        resources: &dyn Resources,
    ) -> Result<Image, EffectError> {
        let text = resources.expand(&self.text, image.width(), image.height());
        if text.is_empty() {
            return Ok(image);
        }
        let label = self.label(&resources.text(&text, &self.font)?)?;
        let canvas = (image.width(), image.height());
        if self.auto_hide && (label.width() > canvas.0 || label.height() > canvas.1) {
            return Ok(image);
        }
        let (left, top) =
            self.placement
                .position(self.offset, canvas, (label.width(), label.height()));
        over(&mut image, &label, left, top);
        Ok(image)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Text {
    pub text: String,
    pub placement: Placement,
    pub offset: Offset,
    pub angle: i32,
    pub auto_hide: bool,
    pub font: Font,
    pub color: Color,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient: Option<Gradient>,
    pub outline: bool,
    pub outline_size: u32,
    pub outline_color: Color,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline_gradient: Option<Gradient>,
    pub shadow: bool,
    pub shadow_offset: Offset,
    pub shadow_color: Color,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow_gradient: Option<Gradient>,
}

impl Default for Text {
    fn default() -> Self {
        Self {
            text: "Text".to_owned(),
            placement: Placement::TopLeft,
            offset: Offset::default(),
            angle: 0,
            auto_hide: false,
            font: Font::arial(36.0),
            color: Color::new(235, 235, 235, 255),
            gradient: None,
            outline: false,
            outline_size: 5,
            outline_color: Color::new(235, 0, 0, 255),
            outline_gradient: None,
            shadow: false,
            shadow_offset: Offset::new(0, 5),
            shadow_color: Color::new(0, 0, 0, 125),
            shadow_gradient: None,
        }
    }
}

fn dilate(source: &Image, radius: u32) -> Result<Image, EffectError> {
    let reach = i64::from(radius);
    let mut output = blank(
        i64::from(source.width()) + reach * 2,
        i64::from(source.height()) + reach * 2,
    )?;
    let disc: Vec<(i64, i64, f32)> = (-reach..=reach)
        .flat_map(|y| (-reach..=reach).map(move |x| (x, y)))
        .filter_map(|(x, y)| {
            let cover = (radius as f32 + 0.5 - ((x * x + y * y) as f32).sqrt()).clamp(0.0, 1.0);
            (cover > 0.0).then_some((x, y, cover))
        })
        .collect();
    for y in 0..source.height() {
        for x in 0..source.width() {
            let alpha = source.pixel(x, y)?[3];
            if alpha == 0 {
                continue;
            }
            for &(dx, dy, cover) in &disc {
                let at = (
                    (i64::from(x) + reach + dx) as u32,
                    (i64::from(y) + reach + dy) as u32,
                );
                let grown = (f32::from(alpha) * cover).round() as u8;
                if output.pixel(at.0, at.1)?[3] < grown {
                    output.set_pixel(at.0, at.1, [255, 255, 255, grown])?;
                }
            }
        }
    }
    Ok(output)
}

impl Text {
    fn layer(&self, glyphs: &Image) -> Result<Image, EffectError> {
        let grow = if self.outline {
            self.outline_size.min(100).div_ceil(2)
        } else {
            0
        };
        let outline = if grow > 0 {
            Some(stamp(
                &dilate(glyphs, grow)?,
                self.outline_color,
                self.outline_gradient.as_ref(),
            ))
        } else {
            None
        };
        let shadow = self.shadow.then_some(self.shadow_offset);
        let spread = shadow.unwrap_or_default();
        let grow = i64::from(grow);
        let width = i64::from(glyphs.width()) + grow * 2 + i64::from(spread.x).abs();
        let height = i64::from(glyphs.height()) + grow * 2 + i64::from(spread.y).abs();
        let mut layer = blank(width, height)?;
        let (left, top) = (
            i64::from(spread.x).min(0).abs(),
            i64::from(spread.y).min(0).abs(),
        );
        let fill = stamp(glyphs, self.color, self.gradient.as_ref());
        if shadow.is_some() {
            let shape = match &outline {
                Some(outline) => stamp(outline, Color::BLACK, None),
                None => glyphs.clone(),
            };
            over(
                &mut layer,
                &stamp(&shape, self.shadow_color, self.shadow_gradient.as_ref()),
                left + i64::from(spread.x),
                top + i64::from(spread.y),
            );
        }
        if let Some(outline) = &outline {
            over(&mut layer, outline, left, top);
        }
        over(&mut layer, &fill, left + grow, top + grow);
        Ok(layer)
    }

    pub(super) fn apply(
        &self,
        mut image: Image,
        resources: &dyn Resources,
    ) -> Result<Image, EffectError> {
        let text = resources.expand(&self.text, image.width(), image.height());
        if text.is_empty() {
            return Ok(image);
        }
        let mut layer = self.layer(&resources.text(&text, &self.font)?)?;
        layer = Rotate {
            angle: self.angle as f32,
            ..Rotate::default()
        }
        .apply(layer)?;
        let canvas = (image.width(), image.height());
        if self.auto_hide && (layer.width() > canvas.0 || layer.height() > canvas.1) {
            return Ok(image);
        }
        let (left, top) =
            self.placement
                .position(self.offset, canvas, (layer.width(), layer.height()));
        over(&mut image, &layer, left, top);
        Ok(image)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Beautify {
    pub margin: u32,
    pub padding: u32,
    pub smart_padding: bool,
    pub corner_radius: u32,
    pub shadow_size: u32,
    pub shadow_opacity: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient: Option<Gradient>,
    pub color: Color,
}

impl Default for Beautify {
    fn default() -> Self {
        Self {
            margin: 80,
            padding: 40,
            smart_padding: true,
            corner_radius: 20,
            shadow_size: 30,
            shadow_opacity: 0.6,
            gradient: Some(Gradient::between(
                GradientDirection::ForwardDiagonal,
                Color::new(0, 144, 255, 255),
                Color::new(142, 78, 198, 255),
            )),
            color: Color::new(240, 240, 240, 255),
        }
    }
}

impl Beautify {
    pub(super) fn apply(&self, image: Image) -> Result<Image, EffectError> {
        let mut content = if self.smart_padding {
            AutoCrop::default().apply(image)?
        } else {
            image
        };
        let padding = self.padding.min(MAX_BORDER);
        if padding > 0 {
            let edge = content.pixel(0, 0)?;
            let grow = i64::from(padding) * 2;
            let mut padded = blank(
                i64::from(content.width()) + grow,
                i64::from(content.height()) + grow,
            )?;
            super::pixels::fill(&mut padded, edge);
            blit(
                &mut padded,
                &content,
                i64::from(padding),
                i64::from(padding),
            );
            content = padded;
        }
        RoundedCorners {
            radius: self.corner_radius,
        }
        .apply(&mut content);
        let margin = i64::from(self.margin.min(MAX_BORDER));
        let mut output = blank(
            i64::from(content.width()) + margin * 2,
            i64::from(content.height()) + margin * 2,
        )?;
        Paint::new(
            self.color,
            self.gradient.as_ref(),
            output.width(),
            output.height(),
        )
        .fill(&mut output);
        if self.shadow_size > 0 {
            let size = self.shadow_size.min(MAX_BORDER);
            let shadow = Shadow {
                opacity: self.shadow_opacity,
                size,
                offset: Offset::new(0, 0),
                ..Shadow::default()
            }
            .apply(content)?;
            let spread = margin - i64::from(size);
            over(&mut output, &shadow, spread, spread);
        } else {
            over(&mut output, &content, margin, margin);
        }
        Ok(output)
    }
}
