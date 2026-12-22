use super::*;

fn image(width: u32, height: u32, pixels: &[[u8; 4]]) -> Image {
    let mut image = Image::bgra(width, height).expect("image");
    for (index, pixel) in pixels.iter().enumerate() {
        let index = index as u32;
        image
            .set_pixel(index % width, index / width, *pixel)
            .expect("pixel");
    }
    image
}

fn all(image: &Image) -> Vec<[u8; 4]> {
    (0..image.height())
        .flat_map(|y| (0..image.width()).map(move |x| (x, y)))
        .map(|(x, y)| image.pixel(x, y).expect("pixel"))
        .collect()
}

const A: [u8; 4] = [10, 20, 30, 255];
const B: [u8; 4] = [40, 50, 60, 255];
const C: [u8; 4] = [70, 80, 90, 255];
const D: [u8; 4] = [100, 110, 120, 255];
const CLEAR: [u8; 4] = [0; 4];

fn run(effect: Effect, input: Image) -> Image {
    effect.apply(input).expect("effect")
}

fn square() -> Image {
    image(2, 2, &[A, B, C, D])
}

#[test]
fn every_effect_keeps_its_defaults_through_serde() {
    let names = [
        "auto_crop",
        "canvas",
        "crop",
        "flip",
        "force_proportions",
        "resize",
        "rotate",
        "rounded_corners",
        "scale",
        "skew",
        "alpha",
        "black_white",
        "brightness",
        "colorize",
        "contrast",
        "gamma",
        "grayscale",
        "hue",
        "inverse",
        "matrix_color",
        "polaroid",
        "replace_color",
        "saturation",
        "selective_color",
        "sepia",
    ];
    for name in names {
        let item: Item = serde_json::from_value(serde_json::json!({ "effect": name })).expect(name);
        let text = serde_json::to_string(&item).expect(name);
        assert_eq!(serde_json::from_str::<Item>(&text).expect(name), item);
        item.effect.apply(square()).expect(name);
    }
}

#[test]
fn colours_are_hex_text() {
    let color = Color::try_from("#0a0b0c".to_owned()).expect("colour");
    assert_eq!(color, Color::new(10, 11, 12, 255));
    assert_eq!(String::from(color), "#0a0b0cff");
    assert!(Color::try_from("#é0000".to_owned()).is_err());
    assert!(Color::try_from("#+10000".to_owned()).is_err());
}

#[test]
fn disabled_effects_are_skipped() {
    let preset = Preset {
        name: "x".to_owned(),
        effects: vec![
            Item {
                enabled: false,
                effect: Effect::Inverse,
            },
            Effect::Flip(Flip {
                horizontally: true,
                vertically: false,
            })
            .into(),
        ],
    };
    assert_eq!(all(&preset.apply(square()).expect("preset")), [B, A, D, C]);
}

#[test]
fn flips_and_right_angle_rotation_move_whole_pixels() {
    let flipped = run(
        Effect::Flip(Flip {
            horizontally: false,
            vertically: true,
        }),
        square(),
    );
    assert_eq!(all(&flipped), [C, D, A, B]);
    let turned = run(
        Effect::Rotate(Rotate {
            angle: 90.0,
            ..Rotate::default()
        }),
        square(),
    );
    assert_eq!(all(&turned), [C, A, D, B]);
}

#[test]
fn canvas_adds_and_removes_margins() {
    let grown = run(
        Effect::Canvas(Canvas {
            margin: Margins {
                left: 1,
                ..Margins::default()
            },
            color: Color::new(1, 2, 3, 255),
            ..Canvas::default()
        }),
        square(),
    );
    assert_eq!(all(&grown), [[3, 2, 1, 255], A, B, [3, 2, 1, 255], C, D]);
    let cut = run(
        Effect::Crop(Crop {
            margin: Margins {
                left: 1,
                top: 1,
                ..Margins::default()
            },
        }),
        square(),
    );
    assert_eq!(all(&cut), [D]);
}

#[test]
fn auto_crop_trims_the_first_colour_and_pads_with_it() {
    let input = image(3, 3, &[A, A, A, A, B, A, A, A, A]);
    assert_eq!(
        all(&run(Effect::AutoCrop(AutoCrop::default()), input.clone())),
        [B]
    );
    let padded = run(
        Effect::AutoCrop(AutoCrop {
            padding: 1,
            ..AutoCrop::default()
        }),
        input,
    );
    assert_eq!(all(&padded), [A, A, A, A, B, A, A, A, A]);
}

#[test]
fn resize_keeps_the_aspect_ratio_and_averages() {
    let input = image(4, 2, &[CLEAR; 8]);
    let resized = run(
        Effect::Resize(Resize {
            width: 2,
            ..Resize::default()
        }),
        input,
    );
    assert_eq!((resized.width(), resized.height()), (2, 1));
    let solid = run(
        Effect::Scale(Scale {
            width_percentage: 300.0,
            height_percentage: 0.0,
        }),
        image(1, 1, &[A]),
    );
    assert_eq!(all(&solid), [A; 9]);
    let kept = run(
        Effect::Resize(Resize {
            width: 8,
            height: 8,
            mode: ResizeMode::IfBigger,
        }),
        square(),
    );
    assert_eq!(kept, square());
}

#[test]
fn oversized_results_are_refused() {
    let effect = Effect::Resize(Resize {
        width: 100_000,
        ..Resize::default()
    });
    assert_eq!(effect.apply(square()), Err(EffectError::TooLarge));
}

#[test]
fn proportions_grow_or_crop() {
    let wide = image(2, 1, &[A, B]);
    let grown = run(
        Effect::ForceProportions(ForceProportions::default()),
        wide.clone(),
    );
    assert_eq!((grown.width(), grown.height()), (2, 2));
    let cropped = run(
        Effect::ForceProportions(ForceProportions {
            method: ProportionMethod::Crop,
            ..ForceProportions::default()
        }),
        wide,
    );
    assert_eq!((cropped.width(), cropped.height()), (1, 1));
}

#[test]
fn skew_grows_the_image() {
    let skewed = run(
        Effect::Skew(Skew {
            horizontally: 3,
            vertically: -2,
        }),
        square(),
    );
    assert_eq!((skewed.width(), skewed.height()), (5, 4));
}

#[test]
fn rounded_corners_clear_only_the_corners() {
    let input = image(10, 10, &[A; 100]);
    let rounded = run(Effect::RoundedCorners(RoundedCorners { radius: 4 }), input);
    assert!(rounded.pixel(0, 0).expect("pixel")[3] < 64);
    assert_eq!(rounded.pixel(4, 0), Ok(A));
}

#[test]
fn colour_adjustments_match_their_matrices() {
    let white = || image(1, 1, &[[255, 255, 255, 255]]);
    assert_eq!(all(&run(Effect::Inverse, white())), [[0, 0, 0, 255]]);
    let red = image(1, 1, &[[0, 0, 255, 255]]);
    let grey = run(Effect::Grayscale(Grayscale::default()), red.clone());
    assert_eq!(all(&grey), [[54, 54, 54, 255]]);
    let unchanged = [
        Effect::Saturation(Saturation::default()),
        Effect::Hue(Hue::default()),
        Effect::Contrast(Contrast::default()),
        Effect::Gamma(Gamma::default()),
        Effect::MatrixColor(MatrixColor::default()),
    ];
    for effect in unchanged {
        assert_eq!(all(&run(effect, square())), [A, B, C, D]);
    }
    let faded = run(
        Effect::Alpha(Alpha {
            value: 0.0,
            addition: 0.0,
        }),
        red,
    );
    assert_eq!(all(&faded)[0][3], 0);
}

#[test]
fn replace_and_selective_colour() {
    let replaced = run(
        Effect::ReplaceColor(ReplaceColor {
            auto_source: true,
            ..ReplaceColor::default()
        }),
        square(),
    );
    assert_eq!(all(&replaced), [CLEAR, B, C, D]);
    let two = run(
        Effect::SelectiveColor(SelectiveColor {
            palette_size: 2,
            ..SelectiveColor::default()
        }),
        image(2, 1, &[[5, 5, 5, 255], [250, 250, 250, 255]]),
    );
    assert_eq!(all(&two), [[0, 0, 0, 255], [255, 255, 255, 255]]);
}
