use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use snapline_core::annotate::{Colour, Style, Weight};

static FILE: OnceLock<PathBuf> = OnceLock::new();
static HELD: Mutex<Option<Style>> = Mutex::new(None);

pub fn set_file(path: PathBuf) {
    let _ = FILE.set(path);
}

pub(crate) fn load() -> Style {
    HELD.lock()
        .ok()
        .and_then(|held| *held)
        .or_else(|| FILE.get().and_then(|path| read(path)))
        .unwrap_or_else(|| Style::new(Colour::Red, Weight::Medium))
}

pub(crate) fn store(style: Style) {
    if let Ok(mut held) = HELD.lock() {
        *held = Some(style);
    }
    let Some(path) = FILE.get() else {
        return;
    };
    if let Err(error) = write(path, style) {
        tracing::warn!(%error, "could not remember the editor options");
    }
}

fn read(path: &Path) -> Option<Style> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write(path: &Path, style: Style) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, serde_json::to_vec(&style)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_style_reads_back_and_a_damaged_file_is_ignored() {
        let path = std::env::temp_dir().join(format!("snapline-style-{}.json", std::process::id()));
        let style = Style {
            fill: Some(Colour::Blue),
            square: true,
            ..Style::new(Colour::Green, Weight::Thick)
        };
        write(&path, style).unwrap();
        assert_eq!(read(&path), Some(style));
        std::fs::write(&path, b"{").unwrap();
        assert_eq!(read(&path), None);
        std::fs::remove_file(&path).unwrap();
    }
}
