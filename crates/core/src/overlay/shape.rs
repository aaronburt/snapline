use crate::geometry::{Point, Px, Rect};
use crate::image::Image;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RegionShape {
    #[default]
    Rectangle,
    Ellipse,
    Freehand,
}

pub fn bounds(points: &[Point]) -> Option<Rect> {
    let first = *points.first()?;
    let (mut low, mut high) = (first, first);
    for point in points {
        low = Point::new(Px(low.x.0.min(point.x.0)), Px(low.y.0.min(point.y.0)));
        high = Point::new(Px(high.x.0.max(point.x.0)), Px(high.y.0.max(point.y.0)));
    }
    Some(Rect::from_points(low, high))
}

pub fn keep_ellipse(image: &mut Image) {
    let half_width = f64::from(image.width()) / 2.0;
    let half_height = f64::from(image.height()) / 2.0;
    keep_rows(image, |centre_y| {
        let across = (centre_y - half_height) / half_height;
        let reach = half_width * (1.0 - across * across).max(0.0).sqrt();
        vec![(half_width - reach, half_width + reach)]
    });
}

pub fn keep_polygon(image: &mut Image, origin: Point, outline: &[Point]) {
    let corners: Vec<(f64, f64)> = outline
        .iter()
        .map(|point| {
            (
                f64::from(point.x.0) - f64::from(origin.x.0),
                f64::from(point.y.0) - f64::from(origin.y.0),
            )
        })
        .collect();
    keep_rows(image, |centre_y| {
        let mut crossings: Vec<f64> = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .filter(|((_, from), (_, to))| (*from <= centre_y) != (*to <= centre_y))
            .map(|((x, y), (next_x, next_y))| x + (centre_y - y) / (next_y - y) * (next_x - x))
            .collect();
        crossings.sort_by(f64::total_cmp);
        crossings
            .chunks_exact(2)
            .map(|pair| (pair[0], pair[1]))
            .collect()
    });
}

fn keep_rows(image: &mut Image, spans: impl Fn(f64) -> Vec<(f64, f64)>) {
    let stride = image.stride();
    let width = image.width() as usize;
    let height = image.height() as usize;
    for (y, row) in image
        .pixels_mut()
        .chunks_mut(stride)
        .take(height)
        .enumerate()
    {
        let inside = spans(y as f64 + 0.5);
        for (x, pixel) in row.chunks_exact_mut(4).take(width).enumerate() {
            let centre = x as f64 + 0.5;
            if !inside
                .iter()
                .any(|(from, to)| centre >= *from && centre <= *to)
            {
                pixel.fill(0);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn white(side: u32) -> Image {
        let mut image = Image::bgra(side, side).unwrap();
        image.pixels_mut().fill(255);
        image
    }

    fn point(x: i32, y: i32) -> Point {
        Point::new(Px(x), Px(y))
    }

    fn alpha(image: &Image, x: u32, y: u32) -> u8 {
        image.pixel(x, y).unwrap()[3]
    }

    #[test]
    fn an_ellipse_clears_the_corners_and_keeps_the_middle() {
        let mut image = white(20);
        keep_ellipse(&mut image);
        assert_eq!(alpha(&image, 0, 0), 0);
        assert_eq!(alpha(&image, 19, 19), 0);
        assert_eq!(alpha(&image, 10, 0), 255);
        assert_eq!(alpha(&image, 10, 10), 255);
    }

    #[test]
    fn a_drawn_outline_is_relative_to_the_crop_and_closes_itself() {
        let mut image = white(10);
        keep_polygon(
            &mut image,
            point(100, 100),
            &[point(100, 100), point(110, 100), point(100, 110)],
        );
        assert_eq!(alpha(&image, 1, 1), 255);
        assert_eq!(alpha(&image, 9, 9), 0);
    }

    #[test]
    fn bounds_cover_every_point() {
        assert_eq!(bounds(&[]), None);
        assert_eq!(
            bounds(&[point(5, 9), point(2, 12), point(8, 3)]),
            Some(Rect::from_points(point(2, 3), point(8, 12)))
        );
    }
}
