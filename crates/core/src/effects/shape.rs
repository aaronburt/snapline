use crate::image::Image;

const SAMPLES: u32 = 4;

pub(super) fn closed_spline(points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let count = points.len();
    if count < 3 {
        return points.to_vec();
    }
    let at = |index: usize| points[index % count];
    let mut output = Vec::with_capacity(count * 8);
    for index in 0..count {
        let (before, from, to, after) = (
            at(index + count - 1),
            at(index),
            at(index + 1),
            at(index + 2),
        );
        let first = (
            from.0 + (to.0 - before.0) / 6.0,
            from.1 + (to.1 - before.1) / 6.0,
        );
        let second = (
            to.0 - (after.0 - from.0) / 6.0,
            to.1 - (after.1 - from.1) / 6.0,
        );
        for step in 0..8 {
            let t = f64::from(step) / 8.0;
            let u = 1.0 - t;
            let mix = |a: f64, b: f64, c: f64, d: f64| {
                u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
            };
            output.push((
                mix(from.0, first.0, second.0, to.0),
                mix(from.1, first.1, second.1, to.1),
            ));
        }
    }
    output
}

pub(super) fn mask(image: &mut Image, points: &[(f64, f64)]) {
    let width = image.width() as usize;
    let mut coverage = vec![0.0_f64; width];
    let mut crossings = Vec::new();
    for y in 0..image.height() {
        coverage.fill(0.0);
        for sample in 0..SAMPLES {
            let line = f64::from(y) + (f64::from(sample) + 0.5) / f64::from(SAMPLES);
            crossings.clear();
            for (index, from) in points.iter().enumerate() {
                let to = points[(index + 1) % points.len()];
                if (from.1 <= line) != (to.1 <= line) {
                    crossings.push(from.0 + (line - from.1) / (to.1 - from.1) * (to.0 - from.0));
                }
            }
            crossings.sort_by(f64::total_cmp);
            for span in crossings.chunks_exact(2) {
                let start = span[0].clamp(0.0, width as f64);
                let end = span[1].clamp(0.0, width as f64);
                let first = start.floor() as usize;
                let past = (end.ceil() as usize).min(width);
                for (x, total) in coverage.iter_mut().enumerate().take(past).skip(first) {
                    let covered = end.min(x as f64 + 1.0) - start.max(x as f64);
                    *total += covered.max(0.0) / f64::from(SAMPLES);
                }
            }
        }
        if let Some(row) = image.row_mut(y) {
            for (pixel, covered) in row.chunks_exact_mut(4).zip(&coverage) {
                pixel[3] = (f64::from(pixel[3]) * covered.min(1.0)).round() as u8;
            }
        }
    }
}
