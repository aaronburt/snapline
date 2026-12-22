use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::saver::expand_profile;
use crate::{ServiceError, Services};

pub fn write(services: &Services, text: &str) -> Result<PathBuf, ServiceError> {
    write_in(&save_folder(services)?, text)
}

pub(crate) fn save_folder(services: &Services) -> Result<PathBuf, ServiceError> {
    let settings = services.settings_snapshot()?;
    let paths = services.paths()?;
    let profile = paths
        .captures_dir
        .parent()
        .and_then(Path::parent)
        .unwrap_or(&paths.captures_dir);
    Ok(PathBuf::from(expand_profile(
        &settings.general.save_folder,
        profile,
    )))
}

fn write_in(folder: &Path, text: &str) -> Result<PathBuf, ServiceError> {
    let failed = |_| {
        ServiceError::Io(format!(
            "The text could not be saved in {}.",
            folder.display()
        ))
    };
    std::fs::create_dir_all(folder).map_err(failed)?;
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| ServiceError::Internal(error.to_string()))?
        .as_millis();
    let path = folder.join(format!("Text_{millis}.txt"));
    std::fs::File::create_new(&path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(failed)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_saved_as_a_txt_file_exactly() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = write_in(&directory.path().join("new"), "héllo\r\nworld").expect("written");
        assert_eq!(
            path.extension().and_then(|value| value.to_str()),
            Some("txt")
        );
        assert_eq!(
            std::fs::read(path).expect("read"),
            "héllo\r\nworld".as_bytes()
        );
    }
}
