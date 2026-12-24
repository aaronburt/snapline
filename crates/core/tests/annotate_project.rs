#![allow(clippy::unwrap_used, clippy::expect_used)]

use snapline_core::annotate::{Colour, Document, Project, Shape, Style};
use snapline_core::geometry::{Point, Px, Rect};
use snapline_core::image::{Image, ImageError};

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect::new(Px(x), Px(y), Px(width), Px(height))
}

fn white(width: u32, height: u32) -> Image {
    let mut image = Image::bgra(width, height).unwrap();
    for y in 0..height {
        for x in 0..width {
            image.set_pixel(x, y, [255, 255, 255, 255]).unwrap();
        }
    }
    image
}

fn commit(document: &Document, region: Rect) -> (Project, Image) {
    Project::commit::<ImageError>(document, region, 1.0, Document::render).unwrap()
}

#[test]
fn annotations_stay_editable_and_render_the_same_after_reopening() {
    let mut document = Document::new(white(200, 120));
    let id = document
        .add(Shape::rect(rect(60, 40, 50, 30), Style::default()))
        .unwrap();

    let (project, image) = commit(&document, rect(40, 20, 100, 80));

    assert_eq!((image.width(), image.height()), (100, 80));
    assert_eq!(project.annotations.len(), 1);
    assert_eq!(project.annotations[0].shape.bounds(), rect(20, 20, 50, 30));
    assert!(project.matches(&project.document().render().unwrap()));
    let mut reopened = project.document();
    reopened.move_by(id, Point::new(Px(5), Px(0))).unwrap();
    assert!(!project.matches(&reopened.render().unwrap()));
}

#[test]
fn redacted_pixels_are_gone_from_the_retained_image() {
    let mut document = Document::new(white(100, 100));
    document.add(Shape::redact(rect(10, 10, 20, 20))).unwrap();
    document
        .add(Shape::rect(rect(60, 60, 20, 20), Style::default()))
        .unwrap();

    let (project, image) = commit(&document, document.full_rect());

    assert_eq!(project.base.pixel(15, 15).unwrap(), [0, 0, 0, 255]);
    assert_eq!(image.pixel(15, 15).unwrap(), [0, 0, 0, 255]);
    assert_eq!(project.annotations.len(), 1);
    assert!(matches!(project.annotations[0].shape, Shape::Rect { .. }));
}

#[test]
fn text_under_a_redaction_is_discarded_and_text_elsewhere_is_kept() {
    let mut document = Document::new(white(300, 200));
    document
        .add(Shape::text(
            Point::new(Px(12), Px(12)),
            "secret",
            Colour::Red,
        ))
        .unwrap();
    document
        .add(Shape::text(
            Point::new(Px(12), Px(150)),
            "public",
            Colour::Red,
        ))
        .unwrap();
    document.add(Shape::redact(rect(0, 0, 150, 60))).unwrap();

    let (project, _) = commit(&document, document.full_rect());

    assert_eq!(project.annotations.len(), 1);
    assert!(matches!(&project.annotations[0].shape, Shape::Text { text, .. } if text == "public"));
}

#[test]
fn a_magnifier_placed_before_a_redaction_cannot_show_what_was_covered() {
    let mut base = white(200, 200);
    for y in 10..30 {
        for x in 10..30 {
            base.set_pixel(x, y, [0, 0, 255, 255]).unwrap();
        }
    }
    let mut document = Document::new(base);
    document
        .add(Shape::magnify(rect(0, 0, 60, 60), Style::default()))
        .unwrap();
    document.add(Shape::redact(rect(10, 10, 20, 20))).unwrap();

    let (project, image) = commit(&document, document.full_rect());

    for picture in [project.base.as_ref(), &image] {
        for y in 0..200 {
            for x in 0..200 {
                assert_ne!(picture.pixel(x, y).unwrap(), [0, 0, 255, 255]);
            }
        }
    }
}
