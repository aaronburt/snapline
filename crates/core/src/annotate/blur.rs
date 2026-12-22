use crate::geometry::Rect;
use crate::image::Image;

const RADIUS: usize = 6;
const PASSES: usize = 2;

pub fn smooth_blur(source: &Image, rect: Rect) -> Option<(Image, Rect)> {
    let full = Rect::new(
        crate::geometry::Px::ZERO,
        crate::geometry::Px::ZERO,
        crate::geometry::Px(i32::try_from(source.width()).ok()?),
        crate::geometry::Px(i32::try_from(source.height()).ok()?),
    );
    let area = rect.intersection(full)?;
    if area.is_empty() {
        return None;
    }
    let width = usize::try_from(area.width.0).ok()?;
    let height = usize::try_from(area.height.0).ok()?;
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..area.height.0 {
        for x in 0..area.width.0 {
            let pixel = source
                .pixel((area.x.0 + x) as u32, (area.y.0 + y) as u32)
                .ok()?;
            pixels.push(pixel);
        }
    }
    let mut line = Vec::new();
    for _ in 0..PASSES {
        for row in 0..height {
            blur_line(&mut pixels, row * width, 1, width, &mut line);
        }
        for column in 0..width {
            blur_line(&mut pixels, column, width, height, &mut line);
        }
    }
    let mut output = Image::bgra(width as u32, height as u32).ok()?;
    for (index, pixel) in pixels.into_iter().enumerate() {
        output
            .set_pixel((index % width) as u32, (index / width) as u32, pixel)
            .ok()?;
    }
    Some((output, area))
}

fn blur_line(
    pixels: &mut [[u8; 4]],
    start: usize,
    step: usize,
    length: usize,
    line: &mut Vec<[u8; 4]>,
) {
    line.clear();
    line.extend((0..length).map(|index| pixels[start + index * step]));
    let last = length - 1;
    let at = |index: isize| line[index.clamp(0, last as isize) as usize];
    let reach = RADIUS as isize;
    let count = (RADIUS * 2 + 1) as u32;
    let mut total = [0_u32; 4];
    for offset in -reach..=reach {
        for (sum, value) in total.iter_mut().zip(at(offset)) {
            *sum += u32::from(value);
        }
    }
    for index in 0..length {
        pixels[start + index * step] = total.map(|sum| ((sum + count / 2) / count) as u8);
        let index = index as isize;
        for ((sum, add), drop) in total
            .iter_mut()
            .zip(at(index + reach + 1))
            .zip(at(index - reach))
        {
            *sum = *sum + u32::from(add) - u32::from(drop);
        }
    }
}
