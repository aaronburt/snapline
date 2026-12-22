use crate::geometry::{Point, Px, Rect};

use super::shape::{round, Shape};

const HEADING_REACH: f64 = 12.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Layers<'a> {
    pub under: Vec<&'a Shape>,
    pub dim: Vec<Rect>,
    pub over: Vec<&'a Shape>,
}

pub fn layers<'a>(shapes: impl Iterator<Item = &'a Shape>, area: Rect) -> Layers<'a> {
    let shapes: Vec<&Shape> = shapes.collect();
    let holes: Vec<Rect> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Spotlight { rect } => Some(*rect),
            _ => None,
        })
        .collect();
    if holes.is_empty() {
        return Layers {
            under: Vec::new(),
            dim: Vec::new(),
            over: shapes,
        };
    }
    let (under, over) = shapes
        .into_iter()
        .filter(|shape| !matches!(shape, Shape::Spotlight { .. }))
        .partition(|shape| {
            matches!(
                shape,
                Shape::Blur { .. }
                    | Shape::Smooth { .. }
                    | Shape::Redact { .. }
                    | Shape::Eraser { .. }
            )
        });
    Layers {
        under,
        dim: spotlight_dim(area, &holes),
        over,
    }
}

pub fn spotlight_dim(area: Rect, holes: &[Rect]) -> Vec<Rect> {
    let holes: Vec<Rect> = holes
        .iter()
        .filter_map(|hole| hole.intersection(area))
        .collect();
    let mut edges = vec![area.top().0, area.bottom().0];
    for hole in &holes {
        edges.push(hole.top().0);
        edges.push(hole.bottom().0);
    }
    edges.sort_unstable();
    edges.dedup();
    let mut dim = Vec::new();
    for band in edges.windows(2) {
        let (top, bottom) = (band[0], band[1]);
        let mut spans: Vec<(i32, i32)> = holes
            .iter()
            .filter(|hole| hole.top().0 <= top && hole.bottom().0 >= bottom)
            .map(|hole| (hole.left().0, hole.right().0))
            .collect();
        spans.sort_unstable();
        spans.push((area.right().0, area.right().0));
        let mut left = area.left().0;
        for (start, end) in spans {
            if start > left {
                dim.push(Rect::from_edges(Px(left), Px(top), Px(start), Px(bottom)));
            }
            left = left.max(end);
        }
    }
    dim
}

pub fn arrow_wings(from: Point, tip: Point, head: f64) -> Option<[Point; 2]> {
    let dx = f64::from(tip.x.0 - from.x.0);
    let dy = f64::from(tip.y.0 - from.y.0);
    let length = dx.hypot(dy);
    if length == 0.0 {
        return None;
    }
    let (ux, uy) = (dx / length, dy / length);
    let back_x = f64::from(tip.x.0) - ux * head;
    let back_y = f64::from(tip.y.0) - uy * head;
    let wing = head * 0.5;
    Some([
        Point::new(Px(round(back_x - uy * wing)), Px(round(back_y + ux * wing))),
        Point::new(Px(round(back_x + uy * wing)), Px(round(back_y - ux * wing))),
    ])
}

pub fn heading_origin(points: &[Point]) -> Option<Point> {
    let tip = *points.last()?;
    points
        .iter()
        .rev()
        .find(|point| {
            f64::from(point.x.0 - tip.x.0).hypot(f64::from(point.y.0 - tip.y.0)) >= HEADING_REACH
        })
        .or_else(|| points.first())
        .copied()
}
