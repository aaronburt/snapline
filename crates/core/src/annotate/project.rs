use std::sync::Arc;

use crate::geometry::{Point, Px, Rect};
use crate::image::{Image, ImageError};

use super::canvas::fingerprint;
use super::document::Document;
use super::raster::crop_image;
use super::shape::{Annotation, Shape};

#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub base: Arc<Image>,
    pub annotations: Vec<Annotation>,
    pub scale: f32,
    pub rendered: u64,
}

impl Eq for Project {}

impl Project {
    pub fn plain(image: Image) -> Self {
        Self {
            rendered: fingerprint(&image),
            base: Arc::new(image),
            annotations: Vec::new(),
            scale: 1.0,
        }
    }

    pub fn commit<E: From<ImageError>>(
        document: &Document,
        region: Rect,
        scale: f32,
        render: impl Fn(&Document) -> Result<Image, E>,
    ) -> Result<(Self, Image), E> {
        let region = region
            .intersection(document.crop())
            .filter(|region| !region.is_empty())
            .ok_or(ImageError::Empty)?;
        let base = if region == document.full_rect() {
            document.shared_image()
        } else {
            Arc::new(crop_image(document.image(), region)?)
        };
        let delta = Point::new(Px(-region.x.0), Px(-region.y.0));
        let bounds = Rect::new(Px::ZERO, Px::ZERO, region.width, region.height);
        let annotations: Vec<Annotation> = document
            .annotations()
            .iter()
            .map(|item| Annotation::new(item.id, item.shape.clone().translated(delta)))
            .filter(|item| overlaps(item.shape.bounds(), bounds))
            .collect();
        let (buried, kept) = split_redacted(annotations);
        let base = if buried.is_empty() {
            base
        } else {
            let burned = Arc::new(burn(&base, &buried)?);
            Arc::new(render(&Document::restored(burned, buried))?)
        };
        let finished = Document::restored(Arc::clone(&base), kept);
        let image = render(&finished)?;
        let project = Self {
            base,
            annotations: finished.annotations().to_vec(),
            scale,
            rendered: fingerprint(&image),
        };
        Ok((project, image))
    }

    pub fn document(&self) -> Document {
        Document::restored(Arc::clone(&self.base), self.annotations.clone())
    }

    pub fn matches(&self, image: &Image) -> bool {
        self.rendered == fingerprint(image)
    }
}

fn overlaps(first: Rect, second: Rect) -> bool {
    first
        .intersection(second)
        .is_some_and(|overlap| !overlap.is_empty())
}

fn split_redacted(annotations: Vec<Annotation>) -> (Vec<Annotation>, Vec<Annotation>) {
    let mut areas: Vec<Rect> = Vec::new();
    let mut buried = Vec::new();
    let mut kept = Vec::new();
    for item in annotations.into_iter().rev() {
        let bury = match &item.shape {
            Shape::Redact { .. } => true,
            Shape::Step { .. } | Shape::Spotlight { .. } => false,
            shape => areas.iter().any(|area| overlaps(shape.bounds(), *area)),
        };
        if bury {
            areas.push(item.shape.bounds());
            buried.push(item);
        } else {
            kept.push(item);
        }
    }
    buried.reverse();
    kept.reverse();
    (buried, kept)
}

fn burn(base: &Image, redactions: &[Annotation]) -> Result<Image, ImageError> {
    let mut output = base.clone();
    let full = Rect::new(
        Px::ZERO,
        Px::ZERO,
        Px(base.width() as i32),
        Px(base.height() as i32),
    );
    for item in redactions {
        let Shape::Redact { rect } = item.shape else {
            continue;
        };
        let Some(area) = rect.intersection(full) else {
            continue;
        };
        for y in area.top().0..area.bottom().0 {
            for x in area.left().0..area.right().0 {
                output.set_pixel(x as u32, y as u32, [0, 0, 0, 255])?;
            }
        }
    }
    Ok(output)
}
