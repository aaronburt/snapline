use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::Context;
use slint::{ComponentHandle, Rgba8Pixel, SharedPixelBuffer, Weak};

use crate::backend::{spawn_bg, Backend};
use crate::history::{HistoryHandle, PreviewItem};
use crate::{HistoryState, SnaplineWindow};
use snapline_services::dto::history::CaptureKindDto;

const MAX_EDGE: u32 = 3840;

pub(crate) fn decode(bytes: &[u8]) -> anyhow::Result<SharedPixelBuffer<Rgba8Pixel>> {
    let mut image = image::load_from_memory(bytes).context("This image could not be decoded.")?;
    if image.width().max(image.height()) > MAX_EDGE {
        image = image.resize(MAX_EDGE, MAX_EDGE, image::imageops::FilterType::Triangle);
    }
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        rgba.as_raw(),
        width,
        height,
    ))
}

fn kind_name(kind: CaptureKindDto) -> &'static str {
    match kind {
        CaptureKindDto::Video => "video",
        CaptureKindDto::Gif => "gif",
        _ => "image",
    }
}

#[derive(Default)]
struct State {
    current: Option<i64>,
    generation: u64,
}

#[derive(Clone)]
pub(crate) struct PreviewHandle {
    app: Weak<SnaplineWindow>,
    history: HistoryHandle,
    state: Arc<Mutex<State>>,
}

impl PreviewHandle {
    fn new(app: Weak<SnaplineWindow>, history: HistoryHandle) -> Self {
        Self {
            app,
            history,
            state: Arc::new(Mutex::new(State::default())),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub(crate) fn show(&self, backend: &Backend, id: i64) {
        let items = self.history.preview_items();
        let Some(position) = items.iter().position(|item| item.id == id) else {
            return;
        };
        self.present(backend, &items, position);
    }

    pub(crate) fn step(&self, backend: &Backend, delta: i32) {
        let Some(current) = self.lock().current else {
            return;
        };
        let items = self.history.preview_items();
        let Some(position) = items.iter().position(|item| item.id == current) else {
            self.close();
            return;
        };
        let target = position as i64 + i64::from(delta);
        if target < 0 || target >= items.len() as i64 {
            return;
        }
        self.present(backend, &items, target as usize);
    }

    pub(crate) fn close(&self) {
        {
            let mut state = self.lock();
            state.current = None;
            state.generation += 1;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let s = app.global::<HistoryState>();
        s.set_preview_open(false);
        s.set_preview_image(slint::Image::default());
        s.set_preview_has_image(false);
        s.set_preview_loading(false);
        s.set_preview_error("".into());
    }

    fn present(&self, backend: &Backend, items: &[PreviewItem], position: usize) {
        let item = &items[position];
        let generation = {
            let mut state = self.lock();
            state.current = Some(item.id);
            state.generation += 1;
            state.generation
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let s = app.global::<HistoryState>();
        s.set_preview_open(true);
        s.set_preview_id(item.id as i32);
        s.set_preview_name(item.name.clone().into());
        s.set_preview_info(item.info.clone().into());
        s.set_preview_kind(kind_name(item.kind).into());
        s.set_preview_position(format!("{} of {}", position + 1, items.len()).into());
        s.set_preview_has_prev(position > 0);
        s.set_preview_has_next(position + 1 < items.len());
        s.set_preview_image(slint::Image::default());
        s.set_preview_has_image(false);
        if item.missing {
            s.set_preview_loading(false);
            s.set_preview_error("The file is missing from disk.".into());
            return;
        }
        s.set_preview_loading(true);
        s.set_preview_error("".into());
        let (id, kind) = (item.id, item.kind);
        let this = self.clone();
        spawn_bg(
            backend,
            move |bg| bg.preview_pixels(id, kind),
            move |_, result| this.loaded(id, generation, result),
        );
    }

    fn loaded(
        &self,
        id: i64,
        generation: u64,
        result: anyhow::Result<SharedPixelBuffer<Rgba8Pixel>>,
    ) {
        {
            let state = self.lock();
            if state.current != Some(id) || state.generation != generation {
                return;
            }
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let s = app.global::<HistoryState>();
        s.set_preview_loading(false);
        match result {
            Ok(pixels) => {
                s.set_preview_image(slint::Image::from_rgba8(pixels));
                s.set_preview_has_image(true);
                s.set_preview_error("".into());
            }
            Err(error) => {
                s.set_preview_has_image(false);
                s.set_preview_error(format!("{error:#}").into());
            }
        }
    }
}

pub(crate) fn wire(app: &SnaplineWindow, backend: Rc<Backend>, history: HistoryHandle) {
    let handle = PreviewHandle::new(app.as_weak(), history);
    let s = app.global::<HistoryState>();

    let (h, b) = (handle.clone(), backend.clone());
    s.on_preview(move |id| h.show(&b, i64::from(id)));

    let h = handle.clone();
    s.on_close_preview(move || h.close());

    let (h, b) = (handle, backend);
    s.on_step_preview(move |delta| h.step(&b, delta));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        let written = image.write_to(&mut out, image::ImageFormat::Png);
        assert!(written.is_ok());
        out.into_inner()
    }

    #[test]
    fn small_images_keep_their_size() {
        let pixels = decode(&encoded(40, 30));
        assert!(matches!(&pixels, Ok(p) if (p.width(), p.height()) == (40, 30)));
    }

    #[test]
    fn huge_images_are_scaled_to_the_edge_limit() {
        let pixels = decode(&encoded(4000, 100));
        assert!(matches!(&pixels, Ok(p) if p.width() == MAX_EDGE && p.height() < 100));
    }

    #[test]
    fn broken_bytes_give_a_readable_error() {
        let result = decode(b"not an image");
        assert!(
            matches!(&result, Err(e) if format!("{e:#}").starts_with("This image could not be decoded."))
        );
    }

    #[test]
    fn kinds_map_to_the_names_the_overlay_checks() {
        assert_eq!(kind_name(CaptureKindDto::Image), "image");
        assert_eq!(kind_name(CaptureKindDto::Video), "video");
        assert_eq!(kind_name(CaptureKindDto::Gif), "gif");
    }
}
