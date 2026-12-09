use snapline_core::geometry::{Px, Rect};

pub fn to_image_rect(selection: [f32; 4], window: [f32; 2], image: [u32; 2]) -> Option<Rect> {
    let [left, top, width, height] = selection;
    let [window_width, window_height] = window;
    if window_width <= 0.0 || window_height <= 0.0 || image[0] == 0 || image[1] == 0 {
        return None;
    }
    let scale_x = f64::from(image[0]) / f64::from(window_width);
    let scale_y = f64::from(image[1]) / f64::from(window_height);
    let x0 = (f64::from(left) * scale_x)
        .round()
        .clamp(0.0, f64::from(image[0]));
    let y0 = (f64::from(top) * scale_y)
        .round()
        .clamp(0.0, f64::from(image[1]));
    let x1 = (f64::from(left + width) * scale_x)
        .round()
        .clamp(0.0, f64::from(image[0]));
    let y1 = (f64::from(top + height) * scale_y)
        .round()
        .clamp(0.0, f64::from(image[1]));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Rect::new(
        Px(x0 as i32),
        Px(y0 as i32),
        Px((x1 - x0) as i32),
        Px((y1 - y0) as i32),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_on_a_one_to_one_screen_keeps_its_pixels() {
        let rect = to_image_rect([10.0, 20.0, 100.0, 50.0], [1920.0, 1080.0], [1920, 1080]);
        assert_eq!(rect, Some(Rect::new(Px(10), Px(20), Px(100), Px(50))));
    }

    #[test]
    fn a_scaled_screen_maps_logical_points_to_physical_pixels() {
        let rect = to_image_rect([10.0, 20.0, 100.0, 50.0], [960.0, 540.0], [1920, 1080]);
        assert_eq!(rect, Some(Rect::new(Px(20), Px(40), Px(200), Px(100))));
    }

    #[test]
    fn a_selection_past_the_edge_is_clipped() {
        let rect = to_image_rect([900.0, 500.0, 200.0, 200.0], [1000.0, 600.0], [1000, 600]);
        assert_eq!(rect, Some(Rect::new(Px(900), Px(500), Px(100), Px(100))));
    }

    #[test]
    fn an_empty_selection_or_window_has_no_rect() {
        assert_eq!(
            to_image_rect([0.0, 0.0, 0.0, 10.0], [100.0, 100.0], [100, 100]),
            None
        );
        assert_eq!(
            to_image_rect([0.0, 0.0, 10.0, 10.0], [0.0, 100.0], [100, 100]),
            None
        );
        assert_eq!(
            to_image_rect([0.0, 0.0, 10.0, 10.0], [100.0, 100.0], [0, 100]),
            None
        );
    }
}
