#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposal {
    Keep,
    Background,
    Previous,
}

impl Disposal {
    pub fn from_code(code: u8) -> Self {
        match code {
            2 => Self::Background,
            3 => Self::Previous,
            _ => Self::Keep,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GifFrame {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub delay_ms: u32,
    pub disposal: Disposal,
}

pub struct GifCanvas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    saved: Option<Vec<u8>>,
    last: Option<(Disposal, u32, u32, u32, u32)>,
}

impl GifCanvas {
    pub fn new(width: u32, height: u32) -> Self {
        let length = width as usize * height as usize * 4;
        Self {
            width,
            height,
            pixels: vec![0; length],
            saved: None,
            last: None,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn reset(&mut self) {
        self.pixels.fill(0);
        self.saved = None;
        self.last = None;
    }

    pub fn apply(&mut self, frame: &GifFrame) -> &[u8] {
        self.dispose_last();
        if frame.disposal == Disposal::Previous {
            self.saved = Some(self.pixels.clone());
        }
        self.blit(frame);
        self.last = Some((
            frame.disposal,
            frame.left,
            frame.top,
            frame.width,
            frame.height,
        ));
        &self.pixels
    }

    fn dispose_last(&mut self) {
        let Some((disposal, left, top, width, height)) = self.last.take() else {
            return;
        };
        match disposal {
            Disposal::Keep => {}
            Disposal::Background => {
                for y in top..(top + height).min(self.height) {
                    let start = (y as usize * self.width as usize + left as usize) * 4;
                    let end = (y as usize * self.width as usize
                        + (left + width).min(self.width) as usize)
                        * 4;
                    if start < end {
                        self.pixels[start..end].fill(0);
                    }
                }
            }
            Disposal::Previous => {
                if let Some(saved) = self.saved.take() {
                    self.pixels = saved;
                }
            }
        }
    }

    fn blit(&mut self, frame: &GifFrame) {
        for row in 0..frame.height {
            let y = frame.top + row;
            if y >= self.height {
                break;
            }
            for column in 0..frame.width {
                let x = frame.left + column;
                if x >= self.width {
                    break;
                }
                let from = (row as usize * frame.width as usize + column as usize) * 4;
                let Some(source) = frame.rgba.get(from..from + 4) else {
                    return;
                };
                if source[3] == 0 {
                    continue;
                }
                let to = (y as usize * self.width as usize + x as usize) * 4;
                self.pixels[to..to + 4].copy_from_slice(source);
            }
        }
    }
}

pub fn decimate(rgba: &[u8], width: u32, height: u32, step: u32) -> (Vec<u8>, u32, u32) {
    let step = step.max(1);
    if step == 1 {
        return (rgba.to_vec(), width, height);
    }
    let out_width = width.div_ceil(step);
    let out_height = height.div_ceil(step);
    let mut out = Vec::with_capacity(out_width as usize * out_height as usize * 4);
    for y in 0..out_height {
        for x in 0..out_width {
            let from = ((y * step) as usize * width as usize + (x * step) as usize) * 4;
            out.extend_from_slice(&rgba[from..from + 4]);
        }
    }
    (out, out_width, out_height)
}

pub fn frame_delay_ms(hundredths: u32) -> u32 {
    if hundredths < 2 {
        100
    } else {
        hundredths * 10
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(left: u32, top: u32, size: u32, colour: [u8; 4], disposal: Disposal) -> GifFrame {
        GifFrame {
            left,
            top,
            width: size,
            height: size,
            rgba: colour.repeat((size * size) as usize),
            delay_ms: 100,
            disposal,
        }
    }

    fn pixel(canvas: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * width + x) * 4) as usize;
        [canvas[at], canvas[at + 1], canvas[at + 2], canvas[at + 3]]
    }

    #[test]
    fn a_partial_frame_draws_over_the_kept_canvas() {
        let mut canvas = GifCanvas::new(4, 4);
        canvas.apply(&frame(0, 0, 4, [10, 0, 0, 255], Disposal::Keep));
        let out = canvas.apply(&frame(1, 1, 2, [0, 20, 0, 255], Disposal::Keep));
        assert_eq!(pixel(out, 4, 0, 0), [10, 0, 0, 255]);
        assert_eq!(pixel(out, 4, 1, 1), [0, 20, 0, 255]);
        assert_eq!(pixel(out, 4, 3, 3), [10, 0, 0, 255]);
    }

    #[test]
    fn transparent_pixels_keep_what_is_underneath() {
        let mut canvas = GifCanvas::new(2, 2);
        canvas.apply(&frame(0, 0, 2, [5, 5, 5, 255], Disposal::Keep));
        let out = canvas.apply(&frame(0, 0, 2, [9, 9, 9, 0], Disposal::Keep));
        assert_eq!(pixel(out, 2, 1, 1), [5, 5, 5, 255]);
    }

    #[test]
    fn background_disposal_clears_only_the_frame_rectangle() {
        let mut canvas = GifCanvas::new(4, 4);
        canvas.apply(&frame(0, 0, 4, [1, 1, 1, 255], Disposal::Keep));
        canvas.apply(&frame(1, 1, 2, [2, 2, 2, 255], Disposal::Background));
        let out = canvas.apply(&frame(0, 0, 1, [3, 3, 3, 255], Disposal::Keep));
        assert_eq!(pixel(out, 4, 1, 1), [0, 0, 0, 0]);
        assert_eq!(pixel(out, 4, 3, 3), [1, 1, 1, 255]);
        assert_eq!(pixel(out, 4, 0, 0), [3, 3, 3, 255]);
    }

    #[test]
    fn previous_disposal_restores_the_canvas_from_before_the_frame() {
        let mut canvas = GifCanvas::new(2, 2);
        canvas.apply(&frame(0, 0, 2, [1, 1, 1, 255], Disposal::Keep));
        canvas.apply(&frame(0, 0, 1, [7, 7, 7, 255], Disposal::Previous));
        let out = canvas.apply(&frame(1, 1, 1, [8, 8, 8, 255], Disposal::Keep));
        assert_eq!(pixel(out, 2, 0, 0), [1, 1, 1, 255]);
        assert_eq!(pixel(out, 2, 1, 1), [8, 8, 8, 255]);
    }

    #[test]
    fn frames_that_overhang_the_canvas_are_clipped() {
        let mut canvas = GifCanvas::new(2, 2);
        let out = canvas.apply(&frame(1, 1, 3, [4, 4, 4, 255], Disposal::Keep));
        assert_eq!(pixel(out, 2, 1, 1), [4, 4, 4, 255]);
        assert_eq!(pixel(out, 2, 0, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn decimation_keeps_every_nth_pixel_and_rounds_sizes_up() {
        let rgba: Vec<u8> = (0..3 * 3).flat_map(|n| [n as u8, 0, 0, 255]).collect();
        let (out, width, height) = decimate(&rgba, 3, 3, 2);
        assert_eq!((width, height), (2, 2));
        let firsts: Vec<u8> = out.chunks(4).map(|p| p[0]).collect();
        assert_eq!(firsts, [0, 2, 6, 8]);
    }

    #[test]
    fn delays_follow_browser_rules_for_tiny_values() {
        assert_eq!(frame_delay_ms(0), 100);
        assert_eq!(frame_delay_ms(1), 100);
        assert_eq!(frame_delay_ms(5), 50);
    }

    #[test]
    fn disposal_codes_map_to_modes() {
        assert_eq!(Disposal::from_code(2), Disposal::Background);
        assert_eq!(Disposal::from_code(3), Disposal::Previous);
        assert_eq!(Disposal::from_code(0), Disposal::Keep);
        assert_eq!(Disposal::from_code(1), Disposal::Keep);
    }
}
