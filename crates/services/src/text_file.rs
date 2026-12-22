use std::path::{Path, PathBuf};

use crate::saver::expand_profile;
use crate::{ServiceError, Services};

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
