#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Cover,
    Inside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScaleRequest {
    pub width: u32,
    pub height: u32,
    pub fit: Fit,
    pub alpha: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScaledImage {
    pub width: u32,
    pub height: u32,
    pub alpha: bool,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScalePlan {
    pub scaled_width: u32,
    pub scaled_height: u32,
    pub crop_x: u32,
    pub crop_y: u32,
    pub out_width: u32,
    pub out_height: u32,
}

impl ScaleRequest {
    pub fn plan(self, source_width: u32, source_height: u32) -> ScalePlan {
        let keep = ScalePlan {
            scaled_width: source_width,
            scaled_height: source_height,
            crop_x: 0,
            crop_y: 0,
            out_width: source_width,
            out_height: source_height,
        };
        if source_width == 0 || source_height == 0 || self.width == 0 || self.height == 0 {
            return keep;
        }
        let across = f64::from(self.width) / f64::from(source_width);
        let down = f64::from(self.height) / f64::from(source_height);
        let factor = match self.fit {
            Fit::Cover => across.max(down),
            Fit::Inside => across.min(down),
        };
        if factor >= 1.0 {
            return keep;
        }
        let scaled = |edge: u32| ((f64::from(edge) * factor).round() as u32).max(1);
        match self.fit {
            Fit::Inside => {
                let (width, height) = (scaled(source_width), scaled(source_height));
                ScalePlan {
                    scaled_width: width,
                    scaled_height: height,
                    crop_x: 0,
                    crop_y: 0,
                    out_width: width,
                    out_height: height,
                }
            }
            Fit::Cover => {
                let width = scaled(source_width).max(self.width);
                let height = scaled(source_height).max(self.height);
                ScalePlan {
                    scaled_width: width,
                    scaled_height: height,
                    crop_x: (width - self.width) / 2,
                    crop_y: (height - self.height) / 2,
                    out_width: self.width,
                    out_height: self.height,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(width: u32, height: u32, fit: Fit) -> ScaleRequest {
        ScaleRequest {
            width,
            height,
            fit,
            alpha: false,
        }
    }

    #[test]
    fn small_sources_are_never_upscaled() {
        let plan = request(188, 117, Fit::Cover).plan(100, 60);
        assert_eq!((plan.out_width, plan.out_height), (100, 60));
        assert_eq!((plan.scaled_width, plan.crop_x), (100, 0));
        let plan = request(3840, 3840, Fit::Inside).plan(1920, 1080);
        assert_eq!((plan.out_width, plan.out_height), (1920, 1080));
    }

    #[test]
    fn inside_keeps_the_aspect_ratio() {
        let plan = request(1000, 1000, Fit::Inside).plan(4000, 2000);
        assert_eq!((plan.out_width, plan.out_height), (1000, 500));
    }

    #[test]
    fn cover_fills_the_box_and_centres_the_crop() {
        let plan = request(188, 117, Fit::Cover).plan(320, 2000);
        assert_eq!((plan.out_width, plan.out_height), (188, 117));
        assert_eq!(plan.scaled_width, 188);
        assert!(plan.scaled_height >= 117);
        assert_eq!(plan.crop_x, 0);
        assert_eq!(plan.crop_y, (plan.scaled_height - 117) / 2);
        let wide = request(188, 117, Fit::Cover).plan(4000, 500);
        assert_eq!((wide.out_width, wide.out_height), (188, 117));
        assert!(wide.scaled_width >= 188);
        assert_eq!(wide.crop_y, 0);
    }

    #[test]
    fn empty_edges_leave_the_size_alone() {
        let plan = request(0, 0, Fit::Cover).plan(10, 10);
        assert_eq!((plan.out_width, plan.out_height), (10, 10));
        let plan = request(10, 10, Fit::Cover).plan(0, 0);
        assert_eq!((plan.out_width, plan.out_height), (0, 0));
    }
}
