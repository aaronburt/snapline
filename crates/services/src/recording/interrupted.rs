use std::path::{Path, PathBuf};

use snapline_core::ffmpeg_args::{self, GifSettings};

use super::journal::{self, Entry, JOURNAL_FOLDER};
use super::session::{convert_with, has_content, recover, sibling};
use super::{
    gif_settings, installed_ports, remove_file, RecordedFile, RecordedKind, RecordingPorts,
    SavedRecording, RECOVERY_FOLDER,
};
use crate::{ServiceError, Services};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recovery {
    Saved(SavedRecording),
    Kept { path: PathBuf, reason: String },
}

pub(super) struct Recoverer {
    ports: RecordingPorts,
    ffmpeg: PathBuf,
    gif: GifSettings,
    journal: PathBuf,
    kept: PathBuf,
}

pub fn recover_interrupted(
    services: &Services,
    report: impl Fn(&Recovery) + Send + 'static,
) -> Result<(), ServiceError> {
    let recoverer = Recoverer::new(services, installed_ports()?)?;
    let entries = journal::pending(&recoverer.journal);
    if entries.is_empty() {
        return Ok(());
    }
    std::thread::Builder::new()
        .name("snapline-recording-recovery".to_owned())
        .spawn(move || {
            for entry in entries {
                if let Some(recovery) = recoverer.recover(&entry) {
                    report(&recovery);
                }
            }
        })
        .map_err(|error| ServiceError::Internal(error.to_string()))?;
    Ok(())
}

impl Recoverer {
    pub(super) fn new(services: &Services, ports: RecordingPorts) -> Result<Self, ServiceError> {
        let settings = services.settings_snapshot()?;
        let paths = services.paths()?;
        Ok(Self {
            ports,
            ffmpeg: settings.capture.resolved_ffmpeg_path(&paths.exe_dir),
            gif: gif_settings(&settings),
            journal: paths.data_dir.join(JOURNAL_FOLDER),
            kept: paths.data_dir.join(RECOVERY_FOLDER),
        })
    }

    #[cfg(test)]
    pub(super) fn recover_all(&self) -> Vec<Recovery> {
        journal::pending(&self.journal)
            .iter()
            .filter_map(|entry| self.recover(entry))
            .collect()
    }

    fn recover(&self, entry: &Entry) -> Option<Recovery> {
        let parts = written_parts(&entry.output);
        let converted = entry.converted.as_deref().filter(|path| has_content(path));
        let repaired = sibling(&entry.output, "recovered");
        let outcome = match (parts.is_empty(), converted) {
            (true, None) => None,
            (true, Some(converted)) => Some(
                self.save(entry, converted.to_path_buf())
                    .map(|saved| (saved, 0)),
            ),
            (false, _) => Some(self.repair(&parts, &repaired).and_then(|used| {
                let media = match entry.kind() {
                    RecordedKind::Video => repaired.clone(),
                    RecordedKind::Gif => self.to_gif(entry, &repaired)?,
                };
                Ok((self.save(entry, media)?, used))
            })),
        };
        let recovery = outcome.and_then(|outcome| match outcome {
            Ok((saved, used)) => {
                for path in parts.iter().take(used) {
                    remove_file(path);
                }
                for path in parts.iter().skip(used) {
                    recover(path, &self.kept);
                }
                if let Some(converted) = &entry.converted {
                    remove_file(converted);
                }
                Some(Recovery::Saved(saved))
            }
            Err(reason) => {
                let kept: Vec<PathBuf> = if parts.is_empty() {
                    converted.into_iter().map(Path::to_path_buf).collect()
                } else {
                    parts.clone()
                };
                let kept: Vec<PathBuf> = kept
                    .iter()
                    .filter(|path| path.exists())
                    .map(|path| recover(path, &self.kept))
                    .collect();
                tracing::warn!(%reason, "an interrupted recording could not be saved");
                kept.into_iter()
                    .next()
                    .map(|path| Recovery::Kept { path, reason })
            }
        });
        remove_file(&repaired);
        entry.remove(&self.journal);
        recovery
    }

    fn repair(&self, parts: &[PathBuf], repaired: &Path) -> Result<usize, String> {
        let mut usable = parts.len();
        loop {
            match self.join(&parts[..usable], repaired) {
                Ok(()) => return Ok(usable),
                Err(reason) if usable == 1 => return Err(reason),
                Err(_) => usable -= 1,
            }
        }
    }

    fn join(&self, parts: &[PathBuf], output: &Path) -> Result<(), String> {
        let list = output.with_extension("txt");
        let entries: String = parts
            .iter()
            .filter_map(|path| path.file_name())
            .map(|name| format!("file '{}'\n", name.to_string_lossy()))
            .collect();
        std::fs::write(&list, entries).map_err(|error| error.to_string())?;
        let container = match output.extension().and_then(|extension| extension.to_str()) {
            Some("webm") => "webm",
            Some("mkv") => "matroska",
            _ => "mp4",
        };
        let exit = ffmpeg_args::concat_command(&self.ffmpeg, &list, output, container)
            .map_err(|error| error.to_string())
            .and_then(|command| {
                self.ports
                    .ffmpeg
                    .start(command)
                    .and_then(|mut process| process.wait())
                    .map_err(|error| error.to_string())
            });
        remove_file(&list);
        let exit = exit?;
        if exit.success && has_content(output) {
            Ok(())
        } else {
            Err("The unfinished file could not be read.".to_owned())
        }
    }

    fn to_gif(&self, entry: &Entry, input: &Path) -> Result<PathBuf, String> {
        let output = entry
            .converted
            .as_deref()
            .ok_or_else(|| "The GIF output path is missing.".to_owned())?;
        convert_with(
            self.ports.ffmpeg.as_ref(),
            &self.ffmpeg,
            input,
            output,
            self.gif,
        )
        .map_err(|error| error.to_string())
    }

    fn save(&self, entry: &Entry, media: PathBuf) -> Result<SavedRecording, String> {
        let first_frame = self.ports.media.first_frame(&media, &self.ffmpeg).ok();
        self.ports
            .store
            .save(RecordedFile {
                media,
                first_frame,
                kind: entry.kind(),
                width: entry.width,
                height: entry.height,
                duration_ms: entry.duration_ms,
                source_app: None,
                window_title: entry.title.clone(),
            })
            .map_err(|error| error.to_string())
    }
}

fn written_parts(output: &Path) -> Vec<PathBuf> {
    let mut parts = vec![output.to_path_buf()];
    parts.extend(
        (1..)
            .map(|index| sibling(output, &format!("part{index}")))
            .take_while(|path| path.exists()),
    );
    parts.retain(|path| has_content(path));
    parts
}
