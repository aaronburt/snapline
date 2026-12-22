use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use snapline_core::image::{Image, ImageFormat};
use snapline_core::ports::{Clipboard, ClipboardError, ImageCodec};

use crate::codec::LinuxCodec;

#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxClipboard;

impl LinuxClipboard {
    pub const fn new() -> Self {
        Self
    }

    pub fn set_file(&self, path: &Path) -> Result<(), ClipboardError> {
        write("text/uri-list", file_uri(path).as_bytes())
    }
}

fn file_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    for byte in path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(byte) {
            uri.push(char::from(*byte));
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri.push_str("\r\n");
    uri
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backend {
    Wayland,
    X11,
}

fn backend() -> Backend {
    backend_for(std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()))
}

const fn backend_for(wayland: bool) -> Backend {
    if wayland {
        Backend::Wayland
    } else {
        Backend::X11
    }
}

fn copy_command(backend: Backend, mime: &str) -> Command {
    match backend {
        Backend::Wayland => {
            let mut command = Command::new("wl-copy");
            command.args(["--type", mime]);
            command
        }
        Backend::X11 => {
            let mut command = Command::new("xclip");
            command.args(["-selection", "clipboard", "-t", mime, "-i"]);
            command
        }
    }
}

fn paste_command(backend: Backend, mime: &str) -> Command {
    match backend {
        Backend::Wayland => {
            let mut command = Command::new("wl-paste");
            command.args(["--no-newline", "--type", mime]);
            command
        }
        Backend::X11 => {
            let mut command = Command::new("xclip");
            command.args(["-selection", "clipboard", "-t", mime, "-o"]);
            command
        }
    }
}

fn write(mime: &str, bytes: &[u8]) -> Result<(), ClipboardError> {
    let mut child = copy_command(backend(), mime)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| {
            tracing::warn!(%error, "the clipboard helper could not start (install wl-clipboard)");
            ClipboardError::Write
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(bytes).map_err(|_| ClipboardError::Write)?;
    }
    let status = child.wait().map_err(|_| ClipboardError::Write)?;
    if status.success() {
        Ok(())
    } else {
        Err(ClipboardError::Write)
    }
}

impl Clipboard for LinuxClipboard {
    fn set_image(&self, image: &Image) -> Result<(), ClipboardError> {
        let png = LinuxCodec::new()
            .encode(image, ImageFormat::Png, 100)
            .map_err(|_| ClipboardError::Write)?;
        write("image/png", &png)
    }

    fn set_text(&self, text: &str) -> Result<(), ClipboardError> {
        write("text/plain;charset=utf-8", text.as_bytes())
    }

    fn get_image(&self) -> Result<Option<Image>, ClipboardError> {
        let output = paste_command(backend(), "image/png")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|_| ClipboardError::Read)?;
        if !output.status.success() || output.stdout.is_empty() {
            return Ok(None);
        }
        LinuxCodec::new()
            .decode(&output.stdout)
            .map(Some)
            .map_err(|_| ClipboardError::Read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(command: &Command) -> Vec<String> {
        command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn wayland_sessions_use_the_wl_clipboard_tools() {
        assert_eq!(backend_for(true), Backend::Wayland);
        let copy = copy_command(Backend::Wayland, "image/png");
        assert_eq!(copy.get_program(), "wl-copy");
        assert_eq!(args(&copy), ["--type", "image/png"]);
        let paste = paste_command(Backend::Wayland, "image/png");
        assert_eq!(paste.get_program(), "wl-paste");
        assert_eq!(args(&paste), ["--no-newline", "--type", "image/png"]);
    }

    #[test]
    fn a_copied_file_is_a_percent_encoded_uri() {
        assert_eq!(
            file_uri(Path::new("/home/a/My Shot#.png")),
            "file:///home/a/My%20Shot%23.png\r\n"
        );
    }

    #[test]
    fn x11_sessions_fall_back_to_xclip() {
        assert_eq!(backend_for(false), Backend::X11);
        let copy = copy_command(Backend::X11, "text/plain");
        assert_eq!(copy.get_program(), "xclip");
        assert_eq!(
            args(&copy),
            ["-selection", "clipboard", "-t", "text/plain", "-i"]
        );
    }
}
