use std::path::{Path, PathBuf};

use ashpd::desktop::screenshot::Screenshot;
use snapline_core::geometry::{DpiScale, Px, Rect};
use snapline_core::ids::WindowId;
use snapline_core::image::Image;
use snapline_core::ports::{CaptureError, FrozenDesktop, FrozenMonitor, Monitor, ScreenCapture};
use std::sync::Arc;

use crate::codec::LinuxCodec;
use snapline_core::ports::ImageCodec as _;

#[derive(Debug, Default, Clone, Copy)]
pub struct PortalCapture;

impl PortalCapture {
    pub const fn new() -> Self {
        Self
    }

    pub fn screenshot(&self) -> Result<Image, CaptureError> {
        let path = pollster::block_on(request_screenshot())?;
        let bytes = std::fs::read(&path)
            .map_err(|error| CaptureError::Failed(format!("{}: {error}", path.display())))?;
        remove_if_temporary(&path);
        LinuxCodec::new()
            .decode(&bytes)
            .map_err(|error| CaptureError::Failed(error.to_string()))
    }
}

async fn request_screenshot() -> Result<PathBuf, CaptureError> {
    let response = Screenshot::request()
        .interactive(false)
        .modal(false)
        .send()
        .await
        .map_err(portal_error)?
        .response()
        .map_err(portal_error)?;
    let uri = response.uri().as_str();
    file_uri_to_path(uri).ok_or_else(|| {
        CaptureError::Failed(format!("the portal returned an unsupported address: {uri}"))
    })
}

pub(crate) fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = &rest[rest.find('/')?..];
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let pair = path.get(index + 1..index + 3)?;
            out.push(u8::from_str_radix(pair, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok().map(PathBuf::from)
}

fn portal_error(error: ashpd::Error) -> CaptureError {
    match error {
        ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => {
            CaptureError::Failed("The screenshot was cancelled or not allowed.".to_owned())
        }
        other => CaptureError::Unavailable(other.to_string()),
    }
}

fn remove_if_temporary(path: &Path) {
    if is_temporary(path) {
        let _ = std::fs::remove_file(path);
    }
}

fn is_temporary(path: &Path) -> bool {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    path.starts_with(std::env::temp_dir())
        || runtime
            .is_some_and(|runtime| !runtime.as_os_str().is_empty() && path.starts_with(runtime))
}

pub fn desktop_from(image: Image) -> FrozenDesktop {
    let bounds = Rect::new(
        Px::ZERO,
        Px::ZERO,
        Px(i32::try_from(image.width()).unwrap_or(i32::MAX)),
        Px(i32::try_from(image.height()).unwrap_or(i32::MAX)),
    );
    FrozenDesktop {
        monitors: vec![FrozenMonitor {
            monitor: Monitor {
                id: 0,
                name: "Desktop".to_owned(),
                bounds,
                work_area: bounds,
                dpi: DpiScale::ONE,
                primary: true,
            },
            image: Arc::new(image),
        }],
    }
}

impl ScreenCapture for PortalCapture {
    fn monitors(&self) -> Vec<Monitor> {
        Vec::new()
    }

    fn freeze_all(&self) -> Result<FrozenDesktop, CaptureError> {
        self.screenshot().map(desktop_from)
    }

    fn window(&self, _id: WindowId, _keep_shadow: bool) -> Result<Image, CaptureError> {
        Err(CaptureError::Unavailable(
            "Capturing a single window is not available on Wayland.".to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_image_becomes_one_primary_monitor() {
        let image = Image::bgra(1920, 1080).expect("image");
        let desktop = desktop_from(image);
        assert_eq!(desktop.monitors.len(), 1);
        let monitor = &desktop.monitors[0].monitor;
        assert!(monitor.primary);
        assert_eq!(monitor.bounds.width, Px(1920));
        assert_eq!(monitor.bounds.height, Px(1080));
    }

    #[test]
    fn files_in_the_temp_folder_are_removed_but_others_are_kept() {
        assert!(is_temporary(&std::env::temp_dir().join("shot.png")));
        assert!(!is_temporary(Path::new("/home/someone/Pictures/shot.png")));
    }

    #[test]
    fn file_uris_become_paths() {
        assert_eq!(
            file_uri_to_path("file:///home/a/My%20Shot%23.png"),
            Some(PathBuf::from("/home/a/My Shot#.png"))
        );
        assert_eq!(
            file_uri_to_path("file://localhost/tmp/a.png"),
            Some(PathBuf::from("/tmp/a.png"))
        );
        assert_eq!(file_uri_to_path("https://example.com/a.png"), None);
        assert_eq!(file_uri_to_path("file:///bad%zz"), None);
    }

    #[test]
    fn single_windows_are_not_available() {
        let result = PortalCapture::new().window(WindowId::new(1), false);
        assert!(matches!(result, Err(CaptureError::Unavailable(_))));
    }
}
