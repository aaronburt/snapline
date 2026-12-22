use std::fs::{File, OpenOptions};
use std::io::{BufWriter, ErrorKind};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{bail, Context, Result};
use image::{DynamicImage, ImageFormat, ImageReader};
use slint::ComponentHandle;

use crate::backend::{spawn_bg, Backend};
use crate::{SnaplineWindow, ToolsState};

const MOST_PARTS: u32 = 50;
const LONGEST_SIDE: u32 = 20_000;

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
    fn thumbnails_keep_their_shape_and_are_never_enlarged() {
        let (directory, path) = sample("thumbnail", 400, 200);
        let small = thumbnail(&path, 100, 100).unwrap();
        assert_eq!(image::open(&small).unwrap().dimensions(), (100, 50));
        let same = thumbnail(&path, 900, 900).unwrap();
        assert_eq!(image::open(same).unwrap().dimensions(), (400, 200));
        std::fs::remove_dir_all(directory).unwrap();
    }
}
