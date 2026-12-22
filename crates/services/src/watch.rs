use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::json;

use crate::dto::upload::UploadReq;
use crate::{ServiceError, Services};

const INTERVAL: Duration = Duration::from_secs(2);
const UNFINISHED: [&str; 4] = ["tmp", "part", "partial", "crdownload"];

pub fn add(services: &Services, folder: &Path) -> Result<(), ServiceError> {
    if !folder.is_dir() {
        return Err(ServiceError::Invalid(
            "Choose a folder to watch.".to_owned(),
        ));
    }
    let save_folder = crate::text_file::save_folder(services)?;
    if overlaps(folder, &save_folder) {
        return Err(ServiceError::Invalid(
            "Snapline saves captures there, so it cannot be watched.".to_owned(),
        ));
    }
    let mut folders = services.settings_snapshot()?.general.watch_folders;
    let folder = folder.to_string_lossy().into_owned();
    if !folders.contains(&folder) {
        folders.push(folder);
    }
    store(services, &folders)
}

pub fn remove(services: &Services, folder: &str) -> Result<(), ServiceError> {
    let mut folders = services.settings_snapshot()?.general.watch_folders;
    folders.retain(|existing| existing != folder);
    store(services, &folders)
}

fn store(services: &Services, folders: &[String]) -> Result<(), ServiceError> {
    services
        .apply_settings_patch(&json!({ "general": { "watch_folders": folders } }))
        .map(|_| ())
}

fn overlaps(folder: &Path, save_folder: &Path) -> bool {
    let resolve = |path: &Path| {
        let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        PathBuf::from(full.to_string_lossy().to_lowercase())
    };
    let (folder, save_folder) = (resolve(folder), resolve(save_folder));
    folder.starts_with(&save_folder) || save_folder.starts_with(&folder)
}

pub fn start(services: Services) -> Result<(), ServiceError> {
    std::thread::Builder::new()
        .name("snapline-watch".to_owned())
        .spawn(move || {
            let mut watcher = Watcher::default();
            loop {
                tick(&services, &mut watcher);
                std::thread::sleep(INTERVAL);
            }
        })
        .map(|_| ())
        .map_err(|error| ServiceError::Internal(error.to_string()))
}

fn tick(services: &Services, watcher: &mut Watcher) {
    let Ok(settings) = services.settings_snapshot() else {
        return;
    };
    let folders: Vec<PathBuf> = settings
        .general
        .watch_folders
        .iter()
        .map(PathBuf::from)
        .collect();
    let ready = watcher.scan(&folders);
    if ready.is_empty() {
        return;
    }
    let paths = ready
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    if let Err(error) = services.upload().handle(UploadReq::UploadWatched { paths }) {
        tracing::warn!(%error, "the watched files could not be uploaded");
        crate::actions::notify_failure(&error, services);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Done,
    Settling(u64, Option<SystemTime>),
}

#[derive(Default)]
struct Watcher {
    folders: HashMap<PathBuf, HashMap<PathBuf, Seen>>,
}

impl Watcher {
    fn scan(&mut self, folders: &[PathBuf]) -> Vec<PathBuf> {
        self.folders.retain(|folder, _| folders.contains(folder));
        let mut ready = Vec::new();
        for folder in folders {
            let Some(files) = list(folder) else {
                continue;
            };
            let Some(seen) = self.folders.get_mut(folder) else {
                let existing = files.into_iter().map(|(path, _)| (path, Seen::Done));
                self.folders.insert(folder.clone(), existing.collect());
                continue;
            };
            seen.retain(|path, _| files.iter().any(|(present, _)| present == path));
            for (path, now) in files {
                match seen.get(&path) {
                    Some(Seen::Done) => {}
                    Some(before) if *before == now && File::open(&path).is_ok() => {
                        seen.insert(path.clone(), Seen::Done);
                        ready.push(path);
                    }
                    _ => {
                        seen.insert(path, now);
                    }
                }
            }
        }
        ready
    }
}

fn list(folder: &Path) -> Option<Vec<(PathBuf, Seen)>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder).ok()? {
        let path = entry.ok()?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let unfinished = name.starts_with('.')
            || name.starts_with('~')
            || path.extension().is_some_and(|extension| {
                UNFINISHED
                    .iter()
                    .any(|known| extension.eq_ignore_ascii_case(known))
            });
        if unfinished {
            continue;
        }
        if let Ok(metadata) = std::fs::metadata(&path) {
            if metadata.is_file() {
                let now = Seen::Settling(metadata.len(), metadata.modified().ok());
                files.push((path, now));
            }
        }
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));
    Some(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_files_are_reported_once_they_stop_changing() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let folder = directory.path().to_path_buf();
        std::fs::write(folder.join("old.png"), b"old").expect("file");
        let folders = [folder.clone()];
        let mut watcher = Watcher::default();
        assert!(watcher.scan(&folders).is_empty());

        std::fs::write(folder.join("new.png"), b"a").expect("file");
        std::fs::write(folder.join("new.crdownload"), b"a").expect("file");
        assert!(watcher.scan(&folders).is_empty());
        std::fs::write(folder.join("new.png"), b"ab").expect("file");
        assert!(watcher.scan(&folders).is_empty());
        assert_eq!(watcher.scan(&folders), vec![folder.join("new.png")]);
        assert!(watcher.scan(&folders).is_empty());
    }

    #[test]
    fn a_folder_overlapping_the_save_folder_is_refused() {
        let save = Path::new("/home/a/Pictures/Snapline");
        assert!(overlaps(Path::new("/home/a/Pictures"), save));
        assert!(overlaps(
            Path::new("/home/a/pictures/snapline/2026-12"),
            save
        ));
        assert!(!overlaps(Path::new("/home/a/Downloads"), save));
    }
}
