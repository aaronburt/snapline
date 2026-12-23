use std::path::{Path, PathBuf};

use serde_json::Value;
use snapline_core::actions::ActionId;
use snapline_core::image::Image;
use snapline_core::ports::{ImageCodec as _, Notice};
use snapline_linux::clipboard::LinuxClipboard;
use snapline_linux::codec::LinuxCodec;
use snapline_services::dto::settings::{SettingsDto, SettingsResp};
use snapline_services::{ServiceError, Services};
use snapline_ui::{ClipboardView, Host};

pub struct LinuxHost {
    services: Services,
}

impl LinuxHost {
    pub fn new(services: Services) -> Self {
        Self { services }
    }
}

impl Host for LinuxHost {
    fn pick_effect_preset(&self) -> Option<PathBuf> {
        let filter = snapline_linux::dialogs::preset_filter();
        match snapline_linux::dialogs::pick_files("Choose a ShareX .sxie file", Some(filter)) {
            Ok(paths) => paths.into_iter().next(),
            Err(error) => {
                tracing::error!(%error, "preset dialog failed");
                None
            }
        }
    }

    fn browse_folder(&self, current: Option<&str>) -> Option<String> {
        match snapline_linux::dialogs::pick_folder(current.map(Path::new)) {
            Ok(path) => path.map(|path| path.to_string_lossy().into_owned()),
            Err(error) => {
                tracing::error!(%error, "folder dialog failed");
                None
            }
        }
    }

    fn clipboard_contents(&self) -> Result<ClipboardView, String> {
        use snapline_core::ports::Clipboard as _;
        Ok(ClipboardView {
            image: LinuxClipboard::new()
                .get_image()
                .map_err(|error| error.to_string())?,
            ..ClipboardView::default()
        })
    }

    fn pick_file(&self, title: &str) -> Result<Option<String>, String> {
        snapline_linux::dialogs::pick_files(title, None)
            .map(|mut chosen| {
                chosen
                    .drain(..)
                    .next()
                    .map(|path| path.to_string_lossy().into_owned())
            })
            .map_err(|error| error.to_string())
    }

    fn copy_text(&self, text: &str) -> Result<(), String> {
        use snapline_core::ports::Clipboard as _;
        LinuxClipboard::new()
            .set_text(text)
            .map_err(|error| error.to_string())
    }

    fn copy_image_bytes(&self, bytes: &[u8]) -> Result<(), String> {
        use snapline_core::ports::Clipboard as _;
        let image = LinuxCodec::new()
            .decode(bytes)
            .map_err(|error| error.to_string())?;
        LinuxClipboard::new()
            .set_image(&image)
            .map_err(|error| error.to_string())
    }

    fn open_url(&self, url: &str) -> Result<(), String> {
        snapline_linux::shell::open_url(url).map_err(|error| error.to_string())
    }

    fn save_png(&self, suggested_name: &str, bytes: &[u8]) -> Result<Option<String>, String> {
        snapline_linux::dialogs::save_file(suggested_name, bytes)
            .map(|path| path.map(|path| path.to_string_lossy().into_owned()))
            .map_err(|error| error.to_string())
    }

    fn select_region_image(&self) -> Result<Option<Image>, String> {
        Err("Selecting a region is not available on Linux yet.".to_owned())
    }

    fn run_action(&self, action: &str) -> Result<(), String> {
        match snapline_services::actions::dispatch_notifying(&ActionId::new(action), &self.services)
        {
            Ok(()) => Ok(()),
            Err(ServiceError::Invalid(message)) if message.ends_with("was cancelled") => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }

    fn report_error(&self, title: &str, message: &str) {
        if let Some(notifier) = self.services.notifier() {
            notifier.toast(Notice::new(title, message));
        }
    }

    fn is_light(&self) -> bool {
        snapline_linux::theme::is_light()
    }

    fn update_settings(&self, services: &Services, patch: Value) -> Result<SettingsDto, String> {
        match crate::app::apply_settings_update(services, patch) {
            Ok(SettingsResp::Updated { settings }) => Ok(settings),
            Ok(_) => Err("unexpected settings response".to_owned()),
            Err(message) => Err(message),
        }
    }
}
