use crate::geometry::{Point, Px, Rect};

use super::canvas::{Canvas, Rgba};

const OUTLINE: [(i32, i32); 8] = [
    (0, 0),
    (0, 22),
    (5, 17),
    (9, 26),
    (13, 24),
    (9, 16),
    (16, 16),
    (0, 0),
];

pub fn draw_cursor(canvas: &mut impl Canvas, origin: Point) {
    let corners: Vec<Point> = OUTLINE
        .iter()
        .map(|&(x, y)| Point::new(Px(origin.x.0 + x), Px(origin.y.0 + y)))
        .collect();
    for row in 0..26 {
        let middle = f64::from(origin.y.0 + row) + 0.5;
        let mut crossings: Vec<i32> = corners
            .windows(2)
            .filter_map(|edge| {
                let (y0, y1) = (f64::from(edge[0].y.0), f64::from(edge[1].y.0));
                if (y0 <= middle) == (y1 <= middle) {
                    return None;
                }
                let along = (middle - y0) / (y1 - y0);
                let x = f64::from(edge[0].x.0) + along * f64::from(edge[1].x.0 - edge[0].x.0);
                Some(x.round() as i32)
            })
            .collect();
        crossings.sort_unstable();
        for pair in crossings.chunks_exact(2) {
            if pair[1] > pair[0] {
                canvas.fill_rect(
                    Rect::new(
                        Px(pair[0]),
                        Px(origin.y.0 + row),
                        Px(pair[1] - pair[0]),
                        Px::ONE,
                    ),
                    Px::ZERO,
                    Rgba::WHITE,
                );
            }
        }
    }
    for edge in corners.windows(2) {
        canvas.line(edge[0], edge[1], Px::ONE, Rgba::BLACK);
    }
}
