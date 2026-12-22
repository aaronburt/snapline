use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{bail, Context, Result};
use slint::{ComponentHandle, ModelRc, VecModel};
use snapline_core::image::Image;

use crate::backend::{rgba_to_slint, spawn_bg, Backend};
use crate::{FieldRow, SnaplineWindow, ToolsState};

const TEXT_PREVIEW: usize = 4000;

struct Field {
    name: String,
    value: String,
}

struct Report {
    path: PathBuf,
    fields: Vec<Field>,
}

pub(crate) fn wire(app: &SnaplineWindow, backend: Rc<Backend>) {
    let state = app.global::<ToolsState>();

    let (b, w) = (backend.clone(), app.as_weak());
    state.on_metadata_pick(move || {
        let w2 = w.clone();
        spawn_bg(
            &b,
            |bg| -> Result<Option<Report>> {
                let Some(path) = bg
                    .host()
                    .pick_file("Choose an image")
                    .map_err(anyhow::Error::msg)?
                else {
                    return Ok(None);
                };
                let properties = bg.host().file_properties(&path);
                let mut report = inspect(PathBuf::from(path))?;
                match properties {
                    Ok(properties) => report.fields.extend(
                        properties
                            .into_iter()
                            .map(|(name, value)| Field { name, value }),
                    ),
                    Err(error) => tracing::warn!(%error, "the file properties could not be read"),
                }
                Ok(Some(report))
            },
            move |_, result| {
                let Some(app) = w2.upgrade() else {
                    return;
                };
                let state = app.global::<ToolsState>();
                match result {
                    Ok(Some(report)) => show_report(&state, &report),
                    Ok(None) => {}
                    Err(error) => state.set_metadata_error(format!("{error:#}").into()),
                }
            },
        );
    });

    let w = app.as_weak();
    state.on_metadata_strip(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        match strip_copy(Path::new(state.get_metadata_path().as_str())) {
            Ok(saved) => {
                state.set_metadata_error("".into());
                state.set_metadata_notice(format!("Saved {}.", saved.display()).into());
            }
            Err(error) => state.set_metadata_error(format!("{error:#}").into()),
        }
    });

    let w = app.as_weak();
    state.on_clipboard_refresh(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        match backend.host().clipboard_contents() {
            Ok(contents) => {
                state.set_clipboard_error("".into());
                let summary = describe(&contents.image, &contents.files, &contents.text);
                state.set_clipboard_summary(summary.into());
                let mut body = contents.files.join("\n");
                if body.is_empty() {
                    body = contents
                        .text
                        .unwrap_or_default()
                        .chars()
                        .take(TEXT_PREVIEW)
                        .collect();
                }
                state.set_clipboard_body(body.into());
                state.set_clipboard_has_image(contents.image.is_some());
                state.set_clipboard_image(contents.image.as_ref().map(preview).unwrap_or_default());
            }
            Err(error) => state.set_clipboard_error(error.into()),
        }
    });
}

fn inspect(path: PathBuf) -> Result<Report> {
    let size = std::fs::metadata(&path)
        .context("The file could not be read.")?
        .len();
    let reader = image::ImageReader::open(&path)
        .and_then(image::ImageReader::with_guessed_format)
        .context("The file could not be read.")?;
    let format = reader
        .format()
        .context("Choose a PNG, JPEG or WebP image.")?;
    let (width, height) = reader
        .into_dimensions()
        .context("The image could not be read.")?;
    let field = |name: &str, value: String| Field {
        name: name.to_owned(),
        value,
    };
    let fields = vec![
        field("Format", format!("{format:?}")),
        field("Dimensions", format!("{width} × {height}")),
        field("File size", format!("{size} bytes")),
    ];
    Ok(Report { path, fields })
}

fn show_report(state: &ToolsState, report: &Report) {
    let rows: Vec<FieldRow> = report
        .fields
        .iter()
        .map(|field| FieldRow {
            name: field.name.as_str().into(),
            value: field.value.as_str().into(),
        })
        .collect();
    state.set_metadata_rows(ModelRc::new(VecModel::from(rows)));
    state.set_metadata_path(report.path.display().to_string().into());
    state.set_metadata_error("".into());
    state.set_metadata_notice("".into());
}

fn strip_copy(path: &Path) -> Result<PathBuf> {
    let bytes = std::fs::read(path).context("The file could not be read.")?;
    let clean = snapline_upload::exif::strip(&bytes)
        .context("Metadata can only be removed from PNG and JPEG images.")?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    for attempt in 1..1000 {
        let number = if attempt == 1 {
            String::new()
        } else {
            format!("_{attempt}")
        };
        let target = path.with_file_name(format!("{stem}_clean{number}.{extension}"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(mut file) => {
                file.write_all(&clean)
                    .context("The new file could not be written.")?;
                return Ok(target);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error).context("The new file could not be created."),
        }
    }
    bail!("There are too many files with that name already.")
}

fn describe(image: &Option<Image>, files: &[String], text: &Option<String>) -> String {
    let mut parts = Vec::new();
    if !files.is_empty() {
        parts.push(format!("Files: {}", files.len()));
    }
    if let Some(image) = image {
        parts.push(format!("Image: {} × {}", image.width(), image.height()));
    }
    if let Some(text) = text {
        parts.push(format!("Text: {} characters", text.chars().count()));
    }
    if parts.is_empty() {
        "The clipboard holds nothing that can be shown.".to_owned()
    } else {
        parts.join(", ")
    }
}

fn preview(image: &Image) -> slint::Image {
    let mut rgba = Vec::new();
    for y in 0..image.height() {
        let Some(row) = image.row(y) else {
            continue;
        };
        for pixel in row.chunks_exact(4) {
            rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    rgba_to_slint(image.width(), image.height(), &rgba)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_clipboard_is_summarised() {
        let text = Some("héllo".to_owned());
        assert_eq!(describe(&None, &[], &text), "Text: 5 characters");
        assert_eq!(describe(&None, &["a".to_owned()], &None), "Files: 1");
        assert!(describe(&None, &[], &None).contains("nothing"));
    }

    #[test]
    fn a_clean_copy_is_written_beside_the_original() {
        let folder = std::env::temp_dir().join(format!("snapline-clean-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("shot.png");
        image::DynamicImage::new_rgb8(2, 2).save(&path).unwrap();
        let saved = strip_copy(&path).unwrap();
        assert_eq!(saved.file_name().unwrap(), "shot_clean.png");
        assert_eq!(inspect(saved).unwrap().fields[1].value, "2 × 2");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
