use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use snapline_core::effects::TextRenderer;
use snapline_core::image::Image;
use snapline_core::scale::{ScaleRequest, ScaledImage};
use snapline_services::dto::settings::{SettingsDto, SettingsReq, SettingsResp};
use snapline_services::recording::{DEFAULT_CAMERA, DEFAULT_MICROPHONE, DEFAULT_SPEAKERS};
use snapline_services::Services;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrScanResult {
    pub text: String,
    pub link: Option<String>,
    pub is_url: bool,
}

#[derive(Debug, Default, Clone)]
pub struct ClipboardView {
    pub image: Option<Image>,
    pub files: Vec<String>,
    pub text: Option<String>,
}

pub struct PlayFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub type FrameSink = Arc<dyn Fn(PlayFrame) + Send + Sync>;
pub type EndedSink = Arc<dyn Fn() + Send + Sync>;

pub trait Playback {
    fn set_paused(&self, paused: bool);
}

pub trait Host: Send + Sync {
    fn can_play(&self) -> bool {
        false
    }

    fn open_playback(
        &self,
        _path: &Path,
        _animated: bool,
        _frames: FrameSink,
        _ended: EndedSink,
    ) -> Result<Box<dyn Playback>, String> {
        Err("Playback is not available here.".to_owned())
    }

    fn browse_folder(&self, _current: Option<&str>) -> Option<String> {
        None
    }

    fn pick_image(&self) -> Option<PathBuf> {
        None
    }
    fn pick_effect_preset(&self) -> Option<PathBuf> {
        None
    }
    fn text_renderer(&self) -> Option<Arc<dyn TextRenderer>> {
        None
    }
    fn copy_text(&self, _text: &str) -> Result<(), String> {
        Err("Copying is not available here.".to_owned())
    }

    fn copy_image_bytes(&self, _bytes: &[u8]) -> Result<(), String> {
        Err("Copying images is not available here.".to_owned())
    }

    fn open_url(&self, _url: &str) -> Result<(), String> {
        Err("Opening links is not available here.".to_owned())
    }

    fn can_install_updates(&self) -> bool {
        false
    }

    fn install_update(&self, _installer: &Path) -> Result<(), String> {
        Err("Installing updates is not available here.".to_owned())
    }

    fn save_png(&self, _suggested_name: &str, _bytes: &[u8]) -> Result<Option<String>, String> {
        Err("Saving images is not available here.".to_owned())
    }

    fn pick_file(&self, _title: &str) -> Result<Option<String>, String> {
        Err("Choosing files is not available here.".to_owned())
    }

    fn clipboard_contents(&self) -> Result<ClipboardView, String> {
        Err("Reading the clipboard is not available here.".to_owned())
    }

    fn file_properties(&self, _path: &str) -> Result<Vec<(String, String)>, String> {
        Ok(Vec::new())
    }

    fn select_region_image(&self) -> Result<Option<Image>, String> {
        Err("Screen capture is not available here.".to_owned())
    }

    fn run_action(&self, _action: &str) -> Result<(), String> {
        Err("This tool is not available here.".to_owned())
    }

    fn report_error(&self, _title: &str, _message: &str) {}

    fn is_light(&self) -> bool {
        false
    }

    fn configure_window(&self, _hwnd: isize, _light: bool) {}

    fn trim_memory(&self) {}

    fn decode_scaled(&self, _bytes: &[u8], _request: ScaleRequest) -> Option<ScaledImage> {
        None
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        Vec::new()
    }

    fn cameras(&self) -> Vec<String> {
        vec![DEFAULT_CAMERA.to_owned()]
    }

    fn speakers(&self) -> Vec<String> {
        vec![DEFAULT_SPEAKERS.to_owned()]
    }

    fn microphones(&self) -> Vec<String> {
        vec![DEFAULT_MICROPHONE.to_owned()]
    }

    fn update_settings(&self, services: &Services, patch: Value) -> Result<SettingsDto, String> {
        match services.settings().handle(SettingsReq::Update { patch }) {
            Ok(SettingsResp::Updated { settings }) => Ok(settings),
            Ok(other) => Err(format!("unexpected settings response: {other:?}")),
            Err(error) => Err(error.to_string()),
        }
    }
}

pub struct PlainHost;

impl Host for PlainHost {}
