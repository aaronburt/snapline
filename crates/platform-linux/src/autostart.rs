use std::io;
use std::path::{Path, PathBuf};

const FILE_NAME: &str = "snapline.desktop";

fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("autostart"))
}

fn entry(executable: &Path) -> String {
    let exec = executable.to_string_lossy().replace('"', "\\\"");
    format!(
        "[Desktop Entry]\nType=Application\nName=SnapLine\nExec=\"{exec}\" --autostart\n\
         Icon=snapline\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    )
}

fn entry_path() -> io::Result<PathBuf> {
    config_dir()
        .map(|dir| dir.join(FILE_NAME))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no config folder"))
}

pub fn enable_current() -> io::Result<()> {
    let executable = std::env::current_exe()?;
    let path = entry_path()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, entry(&executable))
}

pub fn disable() -> io::Result<()> {
    match std::fs::remove_file(entry_path()?) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_launches_the_executable_with_autostart() {
        let text = entry(Path::new("/opt/Snap Line/snapline"));
        assert!(text.contains("Exec=\"/opt/Snap Line/snapline\" --autostart"));
        assert!(text.starts_with("[Desktop Entry]"));
    }
}
