use crate::geometry::{Point, Px, Rect};

use super::canvas::{Canvas, Glyphs};
use super::shape::{balloon_box, balloon_text_origin, round, Style, BALLOON_RADIUS};

pub fn draw_balloon(canvas: &mut impl Canvas, rect: Rect, tail: Point, text: &str, style: Style) {
    let area = balloon_box(rect, text, style.font.size.px());
    let width = style.width();
    let fill = style
        .fill
        .map_or(style.colour.label_background(), |fill| fill.rgba());
    canvas.fill_rect(area, BALLOON_RADIUS, style.rgba());
    let inner = Rect::new(
        Px(area.x.0 + width.0),
        Px(area.y.0 + width.0),
        Px(area.width.0 - width.0 * 2),
        Px(area.height.0 - width.0 * 2),
    );
    if !inner.is_empty() {
        canvas.fill_rect(inner, Px((BALLOON_RADIUS.0 - width.0).max(0)), fill);
    }
    if let Some([first, second]) = balloon_tail(area, tail, width) {
        for span in triangle_spans(first, second, tail) {
            canvas.fill_rect(span, Px::ZERO, fill);
        }
        canvas.line(first, tail, width, style.rgba());
        canvas.line(second, tail, width, style.rgba());
    }
    if !text.is_empty() {
        let font = Glyphs {
            size: style.font.size.px(),
            bold: style.font.bold,
            italic: style.font.italic,
        };
        canvas.text(balloon_text_origin(area), text, font, style.text_on_fill());
    }
}

pub fn balloon_tail(area: Rect, tail: Point, width: Px) -> Option<[Point; 2]> {
    if area.contains(tail) || area.is_empty() {
        return None;
    }
    let inset = width.0 / 2;
    let centre = area.center();
    let dx = f64::from(tail.x.0 - centre.x.0) / f64::from(area.width.0);
    let dy = f64::from(tail.y.0 - centre.y.0) / f64::from(area.height.0);
    if dy.abs() >= dx.abs() {
        let half = (area.width.0 / 6).clamp(4, 16);
        let edge = if dy >= 0.0 {
            area.bottom().0 - inset
        } else {
            area.top().0 + inset
        };
        Some([
            Point::new(Px(centre.x.0 - half), Px(edge)),
            Point::new(Px(centre.x.0 + half), Px(edge)),
        ])
    } else {
        let half = (area.height.0 / 4).clamp(4, 16);
        let edge = if dx >= 0.0 {
            area.right().0 - inset
        } else {
            area.left().0 + inset
        };
        Some([
            Point::new(Px(edge), Px(centre.y.0 - half)),
            Point::new(Px(edge), Px(centre.y.0 + half)),
        ])
    }
}

fn triangle_spans(a: Point, b: Point, c: Point) -> Vec<Rect> {
    let corners = [a, b, c];
    let top = corners.iter().map(|point| point.y.0).min().unwrap_or(0);
    let bottom = corners.iter().map(|point| point.y.0).max().unwrap_or(0);
    let mut spans = Vec::new();
    for y in top..bottom {
        let middle = f64::from(y) + 0.5;
        let crossings: Vec<f64> = [(a, b), (b, c), (c, a)]
            .iter()
            .filter_map(|(from, to)| {
                let (y0, y1) = (f64::from(from.y.0), f64::from(to.y.0));
                if (y0 <= middle) == (y1 <= middle) {
                    return None;
                }
                let along = (middle - y0) / (y1 - y0);
                Some(f64::from(from.x.0) + along * f64::from(to.x.0 - from.x.0))
            })
            .collect();
        let [first, second] = crossings[..] else {
            continue;
        };
        let left = round(first.min(second));
        let right = round(first.max(second));
        if right > left {
            spans.push(Rect::new(Px(left), Px(y), Px(right - left), Px::ONE));
        }
    }
    spans
}
