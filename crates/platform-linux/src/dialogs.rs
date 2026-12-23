use std::path::{Path, PathBuf};

use ashpd::desktop::file_chooser::{FileFilter, SelectedFiles};
use thiserror::Error;

use crate::capture::file_uri_to_path;

#[derive(Debug, Error)]
pub enum DialogError {
    #[error("The file dialog could not open: {0}")]
    Portal(String),
}

fn map_error(error: ashpd::Error) -> Option<DialogError> {
    match error {
        ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => None,
        other => Some(DialogError::Portal(other.to_string())),
    }
}

fn paths(files: &SelectedFiles) -> Vec<PathBuf> {
    files
        .uris()
        .iter()
        .filter_map(|uri| file_uri_to_path(uri.as_str()))
        .collect()
}

async fn open(
    title: &str,
    directory: bool,
    multiple: bool,
    filter: Option<FileFilter>,
    current: Option<&Path>,
) -> Result<Vec<PathBuf>, DialogError> {
    let mut request = SelectedFiles::open_file()
        .title(title)
        .modal(true)
        .directory(directory)
        .multiple(multiple);
    if let Some(filter) = filter {
        request = request.filter(filter);
    }
    if let Some(folder) = current {
        request = request
            .current_folder(folder)
            .map_err(|error| DialogError::Portal(error.to_string()))?;
    }
    match request.send().await.and_then(|pending| pending.response()) {
        Ok(files) => Ok(paths(&files)),
        Err(error) => map_error(error).map_or(Ok(Vec::new()), Err),
    }
}

pub fn pick_folder(current: Option<&Path>) -> Result<Option<PathBuf>, DialogError> {
    pollster::block_on(open("Choose a folder", true, false, None, current))
        .map(|mut chosen| chosen.drain(..).next())
}

pub fn pick_files(title: &str, filter: Option<FileFilter>) -> Result<Vec<PathBuf>, DialogError> {
    pollster::block_on(open(title, false, true, filter, None))
}

pub fn image_filter() -> FileFilter {
    FileFilter::new("Images")
        .mimetype("image/png")
        .mimetype("image/jpeg")
        .mimetype("image/webp")
        .mimetype("image/gif")
}

pub fn preset_filter() -> FileFilter {
    FileFilter::new("ShareX image effect preset").glob("*.sxie")
}

pub fn video_filter() -> FileFilter {
    FileFilter::new("Videos")
        .mimetype("video/mp4")
        .mimetype("video/webm")
        .mimetype("image/gif")
}

pub fn pick_image() -> Result<Option<PathBuf>, DialogError> {
    pick_files("Choose an image", Some(image_filter())).map(|mut chosen| chosen.drain(..).next())
}

pub fn pick_video() -> Result<Option<PathBuf>, DialogError> {
    pick_files("Choose a video", Some(video_filter())).map(|mut chosen| chosen.drain(..).next())
}

pub fn save_file(suggested_name: &str, bytes: &[u8]) -> Result<Option<PathBuf>, DialogError> {
    let response = pollster::block_on(async {
        SelectedFiles::save_file()
            .title("Save as")
            .modal(true)
            .current_name(suggested_name)
            .send()
            .await
            .and_then(|pending| pending.response())
    });
    let files = match response {
        Ok(files) => files,
        Err(error) => return map_error(error).map_or(Ok(None), Err),
    };
    let Some(path) = paths(&files).into_iter().next() else {
        return Ok(None);
    };
    std::fs::write(&path, bytes).map_err(|error| DialogError::Portal(error.to_string()))?;
    Ok(Some(path))
}
