pub const HELD_RADIUS: f32 = 20.0;
pub const RIPPLE_RADIUS: f32 = 60.0;
pub const RIPPLE_MS: u64 = 500;
const RING_WIDTH: f32 = 6.0;
const ALPHA: f32 = 166.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickButton {
    Primary,
    Secondary,
    Middle,
}

impl ClickButton {
    pub const fn rgb(self) -> [u8; 3] {
        match self {
            Self::Primary => [54, 169, 225],
            Self::Secondary => [89, 184, 106],
            Self::Middle => [242, 193, 78],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub radius: f32,
    pub ring: Option<f32>,
    pub alpha: u8,
}

pub fn held_mark() -> Mark {
    Mark {
        radius: HELD_RADIUS,
        ring: None,
        alpha: ALPHA as u8,
    }
}

pub fn ripple_mark(since_release_ms: u64) -> Option<Mark> {
    if since_release_ms >= RIPPLE_MS {
        return None;
    }
    let progress = since_release_ms as f32 / RIPPLE_MS as f32;
    let eased = 1.0 - (1.0 - progress) * (1.0 - progress);
    Some(Mark {
        radius: HELD_RADIUS + (RIPPLE_RADIUS - HELD_RADIUS) * eased,
        ring: Some(RING_WIDTH),
        alpha: (ALPHA * (1.0 - progress)).round() as u8,
    })
}

pub fn surface_side(scale: f32) -> usize {
    (RIPPLE_RADIUS * 2.0 * scale.max(1.0)).ceil() as usize + 2
}

pub fn paint_mark(pixels: &mut [u8], side: usize, scale: f32, mark: Mark, button: ClickButton) {
    let scale = scale.max(1.0);
    let centre = side as f32 / 2.0;
    let outer = mark.radius * scale;
    let inner = mark.ring.map(|width| outer - width * scale);
    let [red, green, blue] = button.rgb();
    for (index, pixel) in pixels.chunks_exact_mut(4).enumerate() {
        let x = (index % side) as f32 + 0.5 - centre;
        let y = (index / side) as f32 + 0.5 - centre;
        let distance = x.hypot(y);
        let mut coverage = (outer - distance + 0.5).clamp(0.0, 1.0);
        if let Some(inner) = inner {
            coverage *= (distance - inner + 0.5).clamp(0.0, 1.0);
        }
        let alpha = (f32::from(mark.alpha) * coverage).round();
        let premultiply = |channel: u8| (f32::from(channel) * alpha / 255.0).round() as u8;
        pixel.copy_from_slice(&[
            premultiply(blue),
            premultiply(green),
            premultiply(red),
            alpha as u8,
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha_at(pixels: &[u8], side: usize, x: usize, y: usize) -> u8 {
        pixels[(y * side + x) * 4 + 3]
    }

    #[test]
    fn a_ripple_grows_fades_and_ends() {
        let early = ripple_mark(0).expect("starts");
        let late = ripple_mark(RIPPLE_MS - 50).expect("still running");
        assert!(late.radius > early.radius);
        assert!(late.alpha < early.alpha);
        assert_eq!(ripple_mark(RIPPLE_MS), None);
    }

    #[test]
    fn a_held_click_is_a_disc_and_a_ripple_is_a_ring() {
        let side = surface_side(1.0);
        let middle = side / 2;
        let mut pixels = vec![0; side * side * 4];
        paint_mark(&mut pixels, side, 1.0, held_mark(), ClickButton::Primary);
        assert_eq!(alpha_at(&pixels, side, middle, middle), 166);
        assert_eq!(alpha_at(&pixels, side, 0, 0), 0);
        let ripple = ripple_mark(250).expect("ripple");
        paint_mark(&mut pixels, side, 1.0, ripple, ClickButton::Primary);
        assert_eq!(alpha_at(&pixels, side, middle, middle), 0);
        let on_ring = middle + ripple.radius as usize - 3;
        assert!(alpha_at(&pixels, side, on_ring, middle) > 0);
    }
}
