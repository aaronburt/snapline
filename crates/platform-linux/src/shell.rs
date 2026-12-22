use std::path::Path;
use std::process::{Command, Stdio};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ShellError {
    #[error("Only http, https, mailto and file links can be opened.")]
    UnsupportedScheme,
    #[error("The desktop could not open it: {0}")]
    Launch(String),
}

fn allowed(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    ["http://", "https://", "mailto:", "file://"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

fn xdg_open(target: &str) -> Result<(), ShellError> {
    Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| ShellError::Launch(error.to_string()))
}

pub fn open_url(url: &str) -> Result<(), ShellError> {
    if !allowed(url) {
        return Err(ShellError::UnsupportedScheme);
    }
    xdg_open(url)
}

pub fn open_folder(path: &Path) -> Result<(), ShellError> {
    xdg_open(&path.to_string_lossy())
}

pub fn print_file(path: &Path) -> Result<(), ShellError> {
    let status = Command::new("lp")
        .arg("--")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| ShellError::Launch(error.to_string()))?;
    if status.success() {
        Ok(())
    } else {
        Err(ShellError::Launch(format!("lp exited with {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_safe_schemes_are_opened() {
        assert!(allowed("https://example.com/a"));
        assert!(allowed("HTTP://example.com"));
        assert!(allowed("file:///home/a/b.png"));
        assert!(!allowed("javascript:alert(1)"));
        assert!(!allowed("ssh://host"));
        assert!(matches!(
            open_url("data:text/html,hi"),
            Err(ShellError::UnsupportedScheme)
        ));
    }
}
