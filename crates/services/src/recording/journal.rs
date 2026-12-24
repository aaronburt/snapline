use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use snapline_store::io::write_atomic;

use super::RecordedKind;

pub(super) const JOURNAL_FOLDER: &str = "recording-journal";
const VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Entry {
    version: u32,
    pub(super) gif: bool,
    pub(super) output: PathBuf,
    pub(super) converted: Option<PathBuf>,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) title: String,
    pub(super) duration_ms: u64,
}

impl Entry {
    pub(super) fn new(
        kind: RecordedKind,
        output: &Path,
        converted: Option<&Path>,
        width: u32,
        height: u32,
        title: String,
    ) -> Self {
        Self {
            version: VERSION,
            gif: kind == RecordedKind::Gif,
            output: output.to_path_buf(),
            converted: converted.map(Path::to_path_buf),
            width,
            height,
            title,
            duration_ms: 0,
        }
    }

    pub(super) const fn kind(&self) -> RecordedKind {
        if self.gif {
            RecordedKind::Gif
        } else {
            RecordedKind::Video
        }
    }

    pub(super) fn path_in(&self, folder: &Path) -> Option<PathBuf> {
        let stem = self.output.file_stem()?.to_str()?;
        Some(folder.join(format!("{stem}.json")))
    }

    pub(super) fn write(&self, folder: &Path) {
        let Some(path) = self.path_in(folder) else {
            return;
        };
        let written = std::fs::create_dir_all(folder)
            .map_err(|error| error.to_string())
            .and_then(|()| serde_json::to_vec(self).map_err(|error| error.to_string()))
            .and_then(|bytes| write_atomic(&path, &bytes).map_err(|error| error.to_string()));
        if let Err(error) = written {
            tracing::warn!(%error, "the recording could not be noted for crash recovery");
        }
    }

    pub(super) fn remove(&self, folder: &Path) {
        if let Some(path) = self.path_in(folder) {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub(super) fn pending(folder: &Path) -> Vec<Entry> {
    let Ok(listing) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = listing
        .filter_map(Result::ok)
        .map(|item| item.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            let entry = std::fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Entry>(&bytes).ok())
                .filter(|entry| entry.version == VERSION);
            if entry.is_none() {
                tracing::warn!(file = %path.display(), "an unreadable recording note was removed");
                let _ = std::fs::remove_file(&path);
            }
            entry
        })
        .collect()
}
