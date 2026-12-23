mod preset;
mod zip;

use std::path::{Component, Path, PathBuf};

use preset::{import_preset, ASSETS_VARIABLE};
pub use preset::{ImportError, Imported};

const CONFIG: &str = "Config.json";
const MAX_PACKAGE: u64 = 200_000_000;

fn is_image(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            [
                "png", "jpg", "jpeg", "webp", "bmp", "gif", "ico", "tif", "tiff",
            ]
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

fn inside(root: &Path, name: &str) -> Option<PathBuf> {
    let relative = name.replace('\\', "/");
    let relative = Path::new(relative.trim_start_matches('/'));
    let plain = relative.components().all(|component| {
        matches!(component, Component::Normal(part) if !part.to_string_lossy().contains(':'))
    });
    (plain && relative.components().next().is_some()).then(|| {
        let mut target = root.to_path_buf();
        target.extend(relative.components());
        target
    })
}

fn fresh_folder(assets: &Path, stem: &str) -> PathBuf {
    let safe: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "-_ ".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect();
    let safe = match safe.trim() {
        "" => "preset",
        trimmed => trimmed,
    };
    let mut folder = assets.join(safe);
    let mut number = 2;
    while folder.exists() {
        folder = assets.join(format!("{safe} {number}"));
        number += 1;
    }
    folder
}

pub fn import_file(path: &Path, assets: &Path) -> Result<Imported, ImportError> {
    let size = std::fs::metadata(path)
        .map_err(|_| ImportError::Read)?
        .len();
    if size > MAX_PACKAGE {
        return Err(ImportError::Invalid);
    }
    let data = std::fs::read(path).map_err(|_| ImportError::Read)?;
    let entries = zip::read(&data, |name| {
        name.eq_ignore_ascii_case(CONFIG) || is_image(name)
    })
    .ok_or(ImportError::Invalid)?;
    let config = entries
        .iter()
        .find(|entry| entry.name.eq_ignore_ascii_case(CONFIG))
        .ok_or(ImportError::Invalid)?;
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    let folder = fresh_folder(assets, stem);
    let local = |reference: &str| {
        let head = reference.get(..ASSETS_VARIABLE.len())?;
        if !head.eq_ignore_ascii_case(ASSETS_VARIABLE) {
            return None;
        }
        let rest = reference.get(ASSETS_VARIABLE.len()..)?;
        let target = inside(&folder, rest.trim_start_matches(['\\', '/']))?;
        target.to_str().map(str::to_owned)
    };
    let mut imported = import_preset(&String::from_utf8_lossy(&config.bytes), &local)?;
    if imported.preset.name.is_empty() {
        stem.clone_into(&mut imported.preset.name);
    }
    for entry in entries.iter().filter(|entry| is_image(&entry.name)) {
        let Some(target) = inside(&folder, &entry.name) else {
            continue;
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|_| ImportError::Write)?;
        }
        std::fs::write(&target, &entry.bytes).map_err(|_| ImportError::Write)?;
    }
    Ok(imported)
}

#[cfg(test)]
mod tests;
