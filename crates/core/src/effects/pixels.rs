use crate::image::Image;

use super::{EffectError, MAX_PIXELS, MAX_SIDE};

pub(crate) fn blank(width: i64, height: i64) -> Result<Image, EffectError> {
    let width = u32::try_from(width.max(1)).map_err(|_| EffectError::TooLarge)?;
    let height = u32::try_from(height.max(1)).map_err(|_| EffectError::TooLarge)?;
    if width > MAX_SIDE || height > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(EffectError::TooLarge);
    }
    Ok(Image::bgra(width, height)?)
}

pub(crate) fn for_each(image: &mut Image, mut change: impl FnMut(&mut [u8])) {
    for y in 0..image.height() {
        if let Some(row) = image.row_mut(y) {
            row.chunks_exact_mut(4).for_each(&mut change);
        }
    }
}

pub(crate) fn fill(image: &mut Image, colour: [u8; 4]) {
    for_each(image, |pixel| pixel.copy_from_slice(&colour));
}

pub(crate) fn blit(target: &mut Image, source: &Image, left: i64, top: i64) {
    let from_x = (-left).max(0);
    let to_x = i64::from(source.width()).min(i64::from(target.width()) - left);
    if to_x <= from_x {
        return;
    }
    for y in 0..source.height() {
        let target_y = i64::from(y) + top;
        if target_y < 0 || target_y >= i64::from(target.height()) {
            continue;
        }
        let Some(from) = source.row(y) else { continue };
        let Some(to) = target.row_mut(target_y as u32) else {
            continue;
        };
        let length = (to_x - from_x) as usize * 4;
        let source_start = from_x as usize * 4;
        let target_start = (left + from_x) as usize * 4;
        to[target_start..target_start + length]
            .copy_from_slice(&from[source_start..source_start + length]);
    }
}

pub(crate) fn premultiplied(pixel: &[u8]) -> [f32; 4] {
    let alpha = f32::from(pixel[3]) / 255.0;
    [
        f32::from(pixel[0]) * alpha,
        f32::from(pixel[1]) * alpha,
        f32::from(pixel[2]) * alpha,
        f32::from(pixel[3]),
    ]
}

pub(crate) fn straight(value: [f32; 4]) -> [u8; 4] {
    let alpha = value[3].clamp(0.0, 255.0);
    if alpha < 0.5 {
        return [0; 4];
    }
    let scale = 255.0 / alpha;
    [
        channel(value[0] * scale),
        channel(value[1] * scale),
        channel(value[2] * scale),
        channel(alpha),
    ]
}

pub(crate) fn channel(value: f32) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

pub(crate) fn over(target: &mut Image, source: &Image, left: i64, top: i64) {
    for y in 0..source.height() {
        let target_y = i64::from(y) + top;
        if target_y < 0 || target_y >= i64::from(target.height()) {
            continue;
        }
        let Some(from) = source.row(y) else { continue };
        let Some(to) = target.row_mut(target_y as u32) else {
            continue;
        };
        for (x, pixel) in from.chunks_exact(4).enumerate() {
            let Ok(at) = usize::try_from(left + x as i64) else {
                continue;
            };
            let Some(under) = to.get_mut(at * 4..at * 4 + 4) else {
                continue;
            };
            match pixel[3] {
                0 => {}
                255 => under.copy_from_slice(pixel),
                alpha => {
                    let rest = 1.0 - f32::from(alpha) / 255.0;
                    let above = premultiplied(pixel);
                    let below = premultiplied(under);
                    let mixed = std::array::from_fn(|index| above[index] + below[index] * rest);
                    under.copy_from_slice(&straight(mixed));
                }
            }
        }
    }
}
