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
    effect.apply(input, &NoResources).expect("effect")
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
        "blur",
        "color_depth",
        "edge_detect",
        "emboss",
        "gaussian_blur",
        "glow",
        "matrix_convolution",
        "mean_removal",
        "outline",
        "pixelate",
        "rgb_split",
        "reflection",
        "shadow",
        "sharpen",
        "slice",
        "smooth",
        "torn_edge",
        "wave_edge",
        "background",
        "background_image",
        "border",
        "checkerboard",
        "watermark",
        "particles",
        "text_watermark",
        "text",
        "beautify",
    ];
    for name in names {
        let item: Item = serde_json::from_value(serde_json::json!({ "effect": name })).expect(name);
        let text = serde_json::to_string(&item).expect(name);
        assert_eq!(serde_json::from_str::<Item>(&text).expect(name), item);
        item.effect.apply(square(), &NoResources).expect(name);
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
    assert_eq!(
        all(&preset.apply(square(), &NoResources).expect("preset")),
        [B, A, D, C]
    );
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
    assert_eq!(
        effect.apply(square(), &NoResources),
        Err(EffectError::TooLarge)
    );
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

#[test]
fn blurs_and_kernels_leave_a_flat_image_alone() {
    let flat = || image(8, 8, &[A; 64]);
    let effects = [
        Effect::Blur(Blur::default()),
        Effect::GaussianBlur(GaussianBlur::default()),
        Effect::Smooth,
        Effect::Sharpen,
        Effect::MeanRemoval,
        Effect::MatrixConvolution(MatrixConvolution::default()),
        Effect::Pixelate(Pixelate::default()),
        Effect::RgbSplit(RgbSplit::default()),
    ];
    for effect in effects {
        assert_eq!(run(effect.clone(), flat()), flat(), "{effect:?}");
    }
    assert_eq!(
        all(&run(Effect::EdgeDetect, flat()))[9],
        [127, 127, 127, 255]
    );
}

#[test]
fn shadow_grows_the_image_and_keeps_the_original_on_top() {
    let shadowed = run(
        Effect::Shadow(Shadow {
            size: 3,
            offset: Offset::new(2, -1),
            ..Shadow::default()
        }),
        image(10, 10, &[A; 100]),
    );
    assert_eq!((shadowed.width(), shadowed.height()), (18, 17));
    assert_eq!(shadowed.pixel(3, 4), Ok(A));
    let edge = shadowed.pixel(14, 8).expect("pixel");
    assert!(edge[3] > 0 && edge[3] < 255);
}

#[test]
fn glow_and_outline_colour_the_surroundings() {
    let glow = run(Effect::Glow(Glow::default()), square());
    assert_eq!((glow.width(), glow.height()), (42, 42));
    let mut pixels = [CLEAR; 25];
    pixels[12] = A;
    let outlined = run(Effect::Outline(Outline::default()), image(5, 5, &pixels));
    assert_eq!(outlined.pixel(1, 2), Ok([0, 0, 0, 255]));
    assert_eq!(outlined.pixel(2, 2), Ok(A));
    assert_eq!(outlined.pixel(0, 0), Ok(CLEAR));
}

#[test]
fn edges_are_cut_only_on_the_chosen_sides() {
    let flat = || image(100, 100, &[A; 10_000]);
    let top = Sides {
        top: true,
        ..Sides::none()
    };
    for effect in [
        Effect::WaveEdge(WaveEdge {
            sides: top,
            ..WaveEdge::default()
        }),
        Effect::TornEdge(TornEdge {
            sides: top,
            curved: false,
            ..TornEdge::default()
        }),
    ] {
        let cut = run(effect, flat());
        assert!((0..100).any(|x| cut.pixel(x, 2).expect("pixel")[3] < 255));
        assert!((0..100).all(|x| cut.pixel(x, 99) == Ok(A)));
        assert!((20..100).all(|y| cut.pixel(0, y) == Ok(A)));
    }
    let all_sides = run(Effect::TornEdge(TornEdge::default()), flat());
    assert_eq!(all_sides.pixel(50, 50), Ok(A));
}

#[test]
fn reflection_and_slice_keep_the_picture_sizes_expected() {
    let flat = image(10, 10, &[A; 100]);
    let reflected = run(Effect::Reflection(Reflection::default()), flat.clone());
    assert_eq!((reflected.width(), reflected.height()), (10, 12));
    assert_eq!(reflected.pixel(0, 10), Ok(A));
    assert_eq!(reflected.pixel(0, 11).expect("pixel")[3], 0);
    let still = run(
        Effect::Slice(Slice {
            max_shift: 0,
            ..Slice::default()
        }),
        flat.clone(),
    );
    assert_eq!(still, flat);
}

struct OneFile;

impl Resources for OneFile {
    fn image(&self, _path: &str) -> Result<Image, EffectError> {
        Ok(image(1, 1, &[B]))
    }

    fn images_in(&self, _folder: &str) -> Result<Vec<String>, EffectError> {
        Ok(vec!["one".to_owned()])
    }
}

#[test]
fn borders_go_outside_or_inside() {
    let border = Border {
        color: Color::new(1, 2, 3, 255),
        ..Border::default()
    };
    let outside = run(Effect::Border(border.clone()), square());
    assert_eq!((outside.width(), outside.height()), (4, 4));
    assert_eq!(outside.pixel(0, 0), Ok([3, 2, 1, 255]));
    assert_eq!(outside.pixel(1, 1), Ok(A));
    let inside = run(
        Effect::Border(Border {
            kind: BorderKind::Inside,
            ..border
        }),
        image(3, 3, &[A; 9]),
    );
    assert_eq!(inside.pixel(0, 1), Ok([3, 2, 1, 255]));
    assert_eq!(inside.pixel(1, 1), Ok(A));
}

#[test]
fn backgrounds_show_only_through_transparency() {
    let holed = || image(2, 1, &[CLEAR, A]);
    let filled = run(Effect::Background(Background::default()), holed());
    assert_eq!(all(&filled), [[0, 0, 0, 255], A]);
    let graded = run(
        Effect::Background(Background {
            gradient: Some(Gradient::between(
                GradientDirection::Horizontal,
                Color::BLACK,
                Color::WHITE,
            )),
            ..Background::default()
        }),
        image(2, 1, &[CLEAR, CLEAR]),
    );
    assert!(graded.pixel(0, 0).expect("pixel")[0] < graded.pixel(1, 0).expect("pixel")[0]);
    let checked = run(Effect::Checkerboard(Checkerboard::default()), holed());
    assert_eq!(all(&checked), [[211, 211, 211, 255], A]);
}

#[test]
fn watermarks_are_placed_and_tiled() {
    let corner = Effect::Watermark(Watermark {
        path: "mark".to_owned(),
        placement: Placement::BottomRight,
        ..Watermark::default()
    });
    let marked = corner.apply(square(), &OneFile).expect("watermark");
    assert_eq!(all(&marked), [A, B, C, B]);
    let tiled = Effect::Watermark(Watermark {
        path: "mark".to_owned(),
        tile: true,
        ..Watermark::default()
    });
    assert_eq!(all(&tiled.apply(square(), &OneFile).expect("tile")), [B; 4]);
    let sprinkled = Effect::Particles(Particles {
        folder: "marks".to_owned(),
        count: 3,
        ..Particles::default()
    });
    let sprinkled = sprinkled.apply(square(), &OneFile).expect("particles");
    assert!(all(&sprinkled).contains(&B));
}

#[test]
fn text_effects_draw_on_the_image() {
    let canvas = || image(200, 100, &[A; 20_000]);
    for effect in [
        Effect::TextWatermark(TextWatermark::default()),
        Effect::Text(Text {
            outline: true,
            shadow: true,
            angle: 10,
            ..Text::default()
        }),
    ] {
        let drawn = run(effect, canvas());
        assert_eq!((drawn.width(), drawn.height()), (200, 100));
        assert_ne!(drawn, canvas());
    }
    let hidden = run(
        Effect::TextWatermark(TextWatermark {
            auto_hide: true,
            ..TextWatermark::default()
        }),
        square(),
    );
    assert_eq!(hidden, square());
}

#[test]
fn beautify_pads_rounds_and_backs_the_picture() {
    let beautified = run(
        Effect::Beautify(Beautify {
            smart_padding: false,
            gradient: None,
            ..Beautify::default()
        }),
        image(10, 10, &[A; 100]),
    );
    assert_eq!((beautified.width(), beautified.height()), (250, 250));
    assert_eq!(beautified.pixel(0, 0), Ok([240, 240, 240, 255]));
    assert_eq!(beautified.pixel(125, 125), Ok(A));
}
