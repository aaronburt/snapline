use std::fs::{File, OpenOptions};
use std::io::{BufWriter, ErrorKind};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{bail, Context, Result};
use image::{DynamicImage, ImageFormat, ImageReader, Rgba, RgbaImage};
use slint::ComponentHandle;
use snapline_services::dto::tool::{ConvertSource, ToolReq, ToolResp};

use crate::backend::{spawn_bg, Backend};
use crate::{SnaplineWindow, ToolsState};

const MOST_PARTS: u32 = 50;
const LONGEST_SIDE: u32 = 20_000;
const MOST_SHEET_SIDE: u32 = 10;
const SHEET_GAP: u32 = 8;

pub(crate) fn wire(app: &SnaplineWindow, backend: Rc<Backend>) {
    let state = app.global::<ToolsState>();

    let (b, w) = (backend.clone(), app.as_weak());
    state.on_split_run(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        let parsed = (
            count(state.get_split_rows().as_str(), MOST_PARTS),
            count(state.get_split_columns().as_str(), MOST_PARTS),
        );
        let (Some(rows), Some(columns)) = parsed else {
            state.set_split_error("Rows and columns must be from 1 to 50.".into());
            return;
        };
        run(
            &b,
            &app,
            "Choose an image to split",
            move |path| {
                let made = split(path, rows, columns)?;
                Ok(format!("Saved {made} pieces next to the image."))
            },
            |state, result| match result {
                Ok(message) => {
                    state.set_split_error("".into());
                    state.set_split_status(message.into());
                }
                Err(error) => {
                    state.set_split_status("".into());
                    state.set_split_error(error.into());
                }
            },
        );
    });

    let (b, w) = (backend.clone(), app.as_weak());
    state.on_sheet_run(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        let parsed = (
            count(state.get_sheet_rows().as_str(), MOST_SHEET_SIDE),
            count(state.get_sheet_columns().as_str(), MOST_SHEET_SIDE),
        );
        let (Some(rows), Some(columns)) = parsed else {
            state.set_sheet_error("Rows and columns must be from 1 to 10.".into());
            return;
        };
        video_sheet(&b, &app, rows, columns);
    });

    let w = app.as_weak();
    state.on_thumbnail_run(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        let parsed = (
            count(state.get_thumbnail_width().as_str(), LONGEST_SIDE),
            count(state.get_thumbnail_height().as_str(), LONGEST_SIDE),
        );
        let (Some(width), Some(height)) = parsed else {
            state.set_thumbnail_error("Width and height must be from 1 to 20000.".into());
            return;
        };
        run(
            &backend,
            &app,
            "Choose an image to make a thumbnail of",
            move |path| {
                let saved = thumbnail(path, width, height)?;
                Ok(format!("Saved {}.", file_name(&saved)))
            },
            |state, result| match result {
                Ok(message) => {
                    state.set_thumbnail_error("".into());
                    state.set_thumbnail_status(message.into());
                }
                Err(error) => {
                    state.set_thumbnail_status("".into());
                    state.set_thumbnail_error(error.into());
                }
            },
        );
    });
}

fn video_sheet(backend: &Backend, app: &SnaplineWindow, rows: u32, columns: u32) {
    let state = app.global::<ToolsState>();
    if state.get_image_tool_busy() {
        return;
    }
    state.set_image_tool_busy(true);
    state.set_sheet_error("".into());
    state.set_sheet_status("".into());
    let weak = app.as_weak();
    spawn_bg(
        backend,
        move |bg| -> Result<Option<String>> {
            let ToolResp::ConvertFilePicked { path: Some(path) } =
                bg.tool_request(ToolReq::ConvertPickFile)?
            else {
                return Ok(None);
            };
            let source = ConvertSource::File { path: path.clone() };
            let ToolResp::TrimProbed { duration_ms } = bg.tool_request(ToolReq::TrimProbe {
                source: source.clone(),
            })?
            else {
                bail!("The length of that video could not be read.");
            };
            let frames = frame_times(duration_ms, rows * columns)
                .into_iter()
                .map(|at_ms| frame(&bg, source.clone(), at_ms))
                .collect::<Result<Vec<_>>>()?;
            let sheet = contact_sheet(&frames, columns)?;
            let saved = save_new(Path::new(&path), "thumbnails", &sheet, ImageFormat::Png)?;
            Ok(Some(format!("Saved {}.", file_name(&saved))))
        },
        move |_, result| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let state = app.global::<ToolsState>();
            state.set_image_tool_busy(false);
            match result {
                Ok(Some(message)) => state.set_sheet_status(message.into()),
                Ok(None) => {}
                Err(error) => state.set_sheet_error(format!("{error:#}").into()),
            }
        },
    );
}

fn frame(backend: &Backend, source: ConvertSource, at_ms: u64) -> Result<RgbaImage> {
    let ToolResp::TrimFrame { path } =
        backend.tool_request(ToolReq::TrimFrame { source, at_ms })?
    else {
        bail!("A frame could not be read from the video.");
    };
    let decoded = image::open(&path).context("A frame could not be read from the video.");
    let _ = std::fs::remove_file(path);
    Ok(decoded?.to_rgba8())
}

fn frame_times(duration_ms: u64, frames: u32) -> Vec<u64> {
    let parts = u64::from(frames) + 1;
    (1..parts)
        .map(|index| duration_ms.saturating_mul(index) / parts)
        .collect()
}

fn contact_sheet(frames: &[RgbaImage], columns: u32) -> Result<DynamicImage> {
    let Some(first) = frames.first() else {
        bail!("No frames could be read from the video.");
    };
    let (width, height) = first.dimensions();
    let count = u32::try_from(frames.len()).context("There are too many frames.")?;
    let rows = count.div_ceil(columns);
    let mut sheet = RgbaImage::from_pixel(
        columns * (width + SHEET_GAP) + SHEET_GAP,
        rows * (height + SHEET_GAP) + SHEET_GAP,
        Rgba([24, 24, 27, 255]),
    );
    for (index, frame) in (0..count).zip(frames) {
        let left = SHEET_GAP + (index % columns) * (width + SHEET_GAP);
        let top = SHEET_GAP + (index / columns) * (height + SHEET_GAP);
        image::imageops::replace(&mut sheet, frame, i64::from(left), i64::from(top));
    }
    Ok(DynamicImage::ImageRgba8(sheet))
}

fn run(
    backend: &Backend,
    app: &SnaplineWindow,
    title: &'static str,
    work: impl FnOnce(&Path) -> Result<String> + Send + 'static,
    show: impl FnOnce(&ToolsState, Result<String, String>) + Send + 'static,
) {
    let state = app.global::<ToolsState>();
    if state.get_image_tool_busy() {
        return;
    }
    state.set_image_tool_busy(true);
    let weak = app.as_weak();
    spawn_bg(
        backend,
        move |bg| -> Result<Option<String>> {
            let Some(path) = bg.host().pick_file(title).map_err(anyhow::Error::msg)? else {
                return Ok(None);
            };
            work(Path::new(&path)).map(Some)
        },
        move |_, result| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let state = app.global::<ToolsState>();
            state.set_image_tool_busy(false);
            match result {
                Ok(Some(message)) => show(&state, Ok(message)),
                Ok(None) => {}
                Err(error) => show(&state, Err(format!("{error:#}"))),
            }
        },
    );
}

fn count(text: &str, most: u32) -> Option<u32> {
    text.trim()
        .parse()
        .ok()
        .filter(|value| (1..=most).contains(value))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn load(path: &Path) -> Result<(DynamicImage, ImageFormat)> {
    let reader = ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .context("The image could not be opened.")?;
    let format = reader
        .format()
        .context("Choose a PNG, JPEG or WebP image.")?;
    let image = reader.decode().context("The image could not be read.")?;
    Ok((image, format))
}

fn extension(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Jpeg => "jpg",
        ImageFormat::WebP => "webp",
        _ => "png",
    }
}

fn save_new(
    source: &Path,
    suffix: &str,
    image: &DynamicImage,
    format: ImageFormat,
) -> Result<PathBuf> {
    let stem = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".to_owned());
    let extension = extension(format);
    for attempt in 1..1000 {
        let number = if attempt == 1 {
            String::new()
        } else {
            format!("_{attempt}")
        };
        let target = source.with_file_name(format!("{stem}_{suffix}{number}.{extension}"));
        let file: File = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error).context("The new file could not be created."),
        };
        image
            .write_to(&mut BufWriter::new(file), format)
            .context("The new image could not be written.")?;
        return Ok(target);
    }
    bail!("There are too many files with that name already.")
}

fn split(path: &Path, rows: u32, columns: u32) -> Result<u32> {
    let (image, format) = load(path)?;
    if columns > image.width() || rows > image.height() {
        bail!("The image is too small to split that many ways.");
    }
    let edge = |index: u32, parts: u32, length: u32| {
        u32::try_from(u64::from(index) * u64::from(length) / u64::from(parts)).unwrap_or(length)
    };
    for row in 0..rows {
        for column in 0..columns {
            let left = edge(column, columns, image.width());
            let top = edge(row, rows, image.height());
            let piece = image.crop_imm(
                left,
                top,
                edge(column + 1, columns, image.width()) - left,
                edge(row + 1, rows, image.height()) - top,
            );
            save_new(path, &format!("{}_{}", row + 1, column + 1), &piece, format)?;
        }
    }
    Ok(rows * columns)
}

fn thumbnail(path: &Path, width: u32, height: u32) -> Result<PathBuf> {
    let (image, format) = load(path)?;
    let small = if image.width() <= width && image.height() <= height {
        image
    } else {
        image.thumbnail(width, height)
    };
    save_new(path, "thumbnail", &small, format)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use image::GenericImageView as _;

    use super::*;

    fn sample(name: &str, width: u32, height: u32) -> (PathBuf, PathBuf) {
        let directory =
            std::env::temp_dir().join(format!("snapline-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("shot.png");
        DynamicImage::new_rgba8(width, height).save(&path).unwrap();
        (directory, path)
    }

    #[test]
    fn splitting_covers_every_pixel_and_never_overwrites() {
        let (directory, path) = sample("split", 5, 4);
        assert_eq!(split(&path, 2, 2).unwrap(), 4);
        let width = |name: &str| image::open(directory.join(name)).unwrap().dimensions();
        assert_eq!(width("shot_1_1.png"), (2, 2));
        assert_eq!(width("shot_2_2.png"), (3, 2));
        split(&path, 2, 2).unwrap();
        assert!(directory.join("shot_1_1_2.png").is_file());
        assert!(split(&path, 9, 1).is_err());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_contact_sheet_lays_frames_out_in_reading_order() {
        assert_eq!(frame_times(10_000, 4), [2_000, 4_000, 6_000, 8_000]);
        let colour = |red| RgbaImage::from_pixel(10, 6, Rgba([red, 0, 0, 255]));
        let sheet = contact_sheet(&[colour(10), colour(20), colour(30)], 2).unwrap();
        assert_eq!(sheet.dimensions(), (44, 36));
        assert_eq!(sheet.get_pixel(26, 8).0[0], 20);
        assert_eq!(sheet.get_pixel(8, 22).0[0], 30);
        assert!(contact_sheet(&[], 2).is_err());
    }

    #[test]
    fn thumbnails_keep_their_shape_and_are_never_enlarged() {
        let (directory, path) = sample("thumbnail", 400, 200);
        let small = thumbnail(&path, 100, 100).unwrap();
        assert_eq!(image::open(&small).unwrap().dimensions(), (100, 50));
        let same = thumbnail(&path, 900, 900).unwrap();
        assert_eq!(image::open(same).unwrap().dimensions(), (400, 200));
        std::fs::remove_dir_all(directory).unwrap();
    }
}
