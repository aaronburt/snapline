use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{bounded, Sender};
use snapline_core::image::Image;
use snapline_core::ports::{ImageCodec, Ocr, OcrError};
use snapline_store::history::{HistoryRepo, TextJob};

use crate::{ServiceError, Services};

const BACKFILL_PAUSE: Duration = Duration::from_millis(250);
const TILE_OVERLAP: u32 = 120;

static NUDGE: OnceLock<Sender<()>> = OnceLock::new();

pub fn start(services: Services, ocr: Arc<dyn Ocr + Send + Sync>) -> std::io::Result<()> {
    let (sender, receiver) = bounded(1);
    if NUDGE.set(sender).is_err() {
        return Ok(());
    }
    thread::Builder::new()
        .name("snapline-text-index".to_owned())
        .spawn(move || loop {
            if let Err(error) = drain(&services, ocr.as_ref()) {
                tracing::warn!(%error, "screenshot text could not be indexed");
            }
            if receiver.recv().is_err() {
                break;
            }
        })?;
    Ok(())
}

pub fn nudge() {
    if let Some(sender) = NUDGE.get() {
        let _ = sender.try_send(());
    }
}

fn drain(services: &Services, ocr: &dyn Ocr) -> Result<(), ServiceError> {
    let paths = services.paths()?;
    let history =
        |error: snapline_store::history::HistoryError| ServiceError::Io(error.to_string());
    let mut repo = HistoryRepo::open_write(&paths.history_file).map_err(history)?;
    loop {
        if !services.settings_snapshot()?.general.index_screenshot_text {
            repo.skip_new_text_jobs().map_err(history)?;
        }
        let Some(job) = repo.next_text_job().map_err(history)? else {
            return Ok(());
        };
        let codec = services.codec()?;
        let text = match read_text(&job, codec.as_ref(), ocr) {
            Ok(text) => Some(text),
            Err(ReadError::Stop(message)) => return Err(ServiceError::Internal(message)),
            Err(ReadError::Image(message)) => {
                tracing::warn!(id = job.capture_id, %message, "a screenshot could not be read");
                None
            }
        };
        repo.finish_text_job(&job, text.as_deref().ok_or(()))
            .map_err(history)?;
        if job.requested {
            thread::sleep(BACKFILL_PAUSE);
        }
    }
}

enum ReadError {
    Image(String),
    Stop(String),
}

fn read_text(job: &TextJob, codec: &dyn ImageCodec, ocr: &dyn Ocr) -> Result<String, ReadError> {
    let image_error = |error: &dyn std::fmt::Display| ReadError::Image(error.to_string());
    let bytes = std::fs::read(&job.path).map_err(|error| image_error(&error))?;
    let image = codec.decode(&bytes).map_err(|error| image_error(&error))?;
    drop(bytes);
    recognise_tiled(&image, ocr).map_err(|error| match error {
        OcrError::NoLanguage => ReadError::Stop(error.to_string()),
        OcrError::Failed(message) => ReadError::Image(message),
    })
}

fn recognise_tiled(image: &Image, ocr: &dyn Ocr) -> Result<String, OcrError> {
    let limit = ocr.max_dimension().max(TILE_OVERLAP * 2);
    if image.width() <= limit && image.height() <= limit {
        return Ok(ocr.recognise(image, None)?.text());
    }
    let mut found = Vec::new();
    for y in tile_starts(image.height(), limit) {
        for x in tile_starts(image.width(), limit) {
            let tile = tile(image, x, y, limit)?;
            let text = ocr.recognise(&tile, None)?;
            if !text.is_empty() {
                found.push(text.text());
            }
        }
    }
    Ok(found.join("\n"))
}

fn tile_starts(length: u32, limit: u32) -> Vec<u32> {
    let mut starts = vec![0];
    let mut start = 0;
    while start + limit < length {
        start += limit - TILE_OVERLAP;
        starts.push(start);
    }
    starts
}

fn tile(image: &Image, x: u32, y: u32, limit: u32) -> Result<Image, OcrError> {
    let width = limit.min(image.width() - x);
    let height = limit.min(image.height() - y);
    let from = x as usize * 4;
    let to = from + width as usize * 4;
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for row in y..y + height {
        let source = image
            .row(row)
            .and_then(|row| row.get(from..to))
            .ok_or_else(|| OcrError::Failed("The image could not be split.".to_owned()))?;
        pixels.extend_from_slice(source);
    }
    Image::new(width, height, width as usize * 4, pixels)
        .map_err(|error| OcrError::Failed(error.to_string()))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use snapline_core::ports::OcrText;

    use super::*;

    #[derive(Default)]
    struct SizedOcr {
        sizes: Mutex<Vec<(u32, u32)>>,
    }

    impl Ocr for SizedOcr {
        fn recognise(&self, image: &Image, _language: Option<&str>) -> Result<OcrText, OcrError> {
            self.sizes
                .lock()
                .expect("sizes")
                .push((image.width(), image.height()));
            Ok(OcrText {
                lines: vec!["word".to_owned()],
            })
        }

        fn max_dimension(&self) -> u32 {
            1000
        }
    }

    #[test]
    fn oversized_images_are_read_in_overlapping_tiles() {
        let ocr = SizedOcr::default();
        let image = Image::bgra(500, 2000).expect("image");
        let text = recognise_tiled(&image, &ocr).expect("text");
        assert_eq!(text, "word\nword\nword");
        assert_eq!(
            ocr.sizes.lock().expect("sizes").as_slice(),
            &[(500, 1000), (500, 1000), (500, 240)]
        );
    }
}
