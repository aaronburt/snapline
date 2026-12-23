use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::io;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capture {
    pub include_cursor: bool,
    pub capture_delay: CaptureDelay,
    pub shutter_sound: bool,
    pub keep_window_shadow: bool,
    pub freeze_screen: bool,
    pub magnifier: bool,
    pub magnifier_zoom: MagnifierZoom,
    pub snap_to_windows: bool,
    pub show_size_and_position: bool,
    pub fullscreen_crosshair: bool,
    pub fullscreen_capture_uses: FullscreenCapture,
    pub video_format: VideoFormat,
    pub frame_rate: FrameRate,
    pub video_quality: VideoQuality,
    pub video_bitrate: VideoBitrate,
    pub audio_bitrate: AudioBitrate,
    pub record_system_audio: bool,
    pub system_audio_device: String,
    pub system_audio_volume: AudioVolume,
    pub record_microphone: bool,
    pub microphone_device: String,
    pub microphone_volume: AudioVolume,
    pub recording_border: bool,
    pub record_cursor: bool,
    pub record_camera: bool,
    pub camera_device: String,
    pub camera_position: CameraPosition,
    pub camera_shape: CameraShape,
    pub camera_size: CameraSize,
    pub record_delay: CaptureDelay,
    pub record_limit: RecordLimit,
    pub ffmpeg_path: Option<PathBuf>,
    pub gif_frame_rate: GifFrameRate,
    pub gif_max_width: GifMaxWidth,
    pub gif_optimise_palette: bool,
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for Capture {
    fn default() -> Self {
        Self {
            include_cursor: false,
            capture_delay: CaptureDelay::Off,
            shutter_sound: true,
            keep_window_shadow: true,
            freeze_screen: true,
            magnifier: true,
            magnifier_zoom: MagnifierZoom::X4,
            snap_to_windows: true,
            show_size_and_position: true,
            fullscreen_crosshair: false,
            fullscreen_capture_uses: FullscreenCapture::MonitorUnderCursor,
            video_format: VideoFormat::Mp4H264,
            frame_rate: FrameRate::Fps30,
            video_quality: VideoQuality::High,
            video_bitrate: VideoBitrate::Auto,
            audio_bitrate: AudioBitrate::Auto,
            record_system_audio: true,
            system_audio_device: "Default speakers".to_owned(),
            system_audio_volume: AudioVolume::Full,
            record_microphone: false,
            microphone_device: "Default microphone".to_owned(),
            microphone_volume: AudioVolume::Full,
            recording_border: true,
            record_cursor: true,
            record_camera: false,
            camera_device: "Default camera".to_owned(),
            camera_position: CameraPosition::BottomRight,
            camera_shape: CameraShape::Rectangle,
            camera_size: CameraSize::Medium,
            record_delay: CaptureDelay::Off,
            record_limit: RecordLimit::Off,
            ffmpeg_path: None,
            gif_frame_rate: GifFrameRate::Fps15,
            gif_max_width: GifMaxWidth::Px800,
            gif_optimise_palette: true,
            extra: toml::Table::new(),
        }
    }
}

impl Capture {
    pub fn resolved_ffmpeg_path(&self, exe_dir: &Path) -> PathBuf {
        self.ffmpeg_path
            .clone()
            .unwrap_or_else(|| io::bundled_ffmpeg(exe_dir))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureDelay {
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "1s")]
    OneSecond,
    #[serde(rename = "3s")]
    ThreeSeconds,
    #[serde(rename = "5s")]
    FiveSeconds,
}

impl Default for CaptureDelay {
    fn default() -> Self {
        Self::Off
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraPosition {
    #[serde(rename = "top_left")]
    TopLeft,
    #[serde(rename = "top_right")]
    TopRight,
    #[serde(rename = "bottom_left")]
    BottomLeft,
    #[default]
    #[serde(rename = "bottom_right")]
    BottomRight,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraShape {
    #[default]
    #[serde(rename = "rectangle")]
    Rectangle,
    #[serde(rename = "circle")]
    Circle,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CameraSize {
    #[serde(rename = "10")]
    Small,
    #[default]
    #[serde(rename = "20")]
    Medium,
    #[serde(rename = "30")]
    Large,
}

impl CameraSize {
    pub const fn percent(self) -> u32 {
        match self {
            Self::Small => 10,
            Self::Medium => 20,
            Self::Large => 30,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoBitrate {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "4m")]
    Four,
    #[serde(rename = "8m")]
    Eight,
    #[serde(rename = "16m")]
    Sixteen,
    #[serde(rename = "32m")]
    ThirtyTwo,
}

impl VideoBitrate {
    pub const fn kbps(self) -> Option<u32> {
        match self {
            Self::Auto => None,
            Self::Four => Some(4_000),
            Self::Eight => Some(8_000),
            Self::Sixteen => Some(16_000),
            Self::ThirtyTwo => Some(32_000),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioBitrate {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "96k")]
    K96,
    #[serde(rename = "128k")]
    K128,
    #[serde(rename = "160k")]
    K160,
    #[serde(rename = "192k")]
    K192,
}

impl AudioBitrate {
    pub const fn kbps(self) -> Option<u32> {
        match self {
            Self::Auto => None,
            Self::K96 => Some(96),
            Self::K128 => Some(128),
            Self::K160 => Some(160),
            Self::K192 => Some(192),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioVolume {
    #[serde(rename = "50")]
    Half,
    #[default]
    #[serde(rename = "100")]
    Full,
    #[serde(rename = "150")]
    OneAndHalf,
    #[serde(rename = "200")]
    Double,
    #[serde(rename = "300")]
    Triple,
    #[serde(rename = "400")]
    Quadruple,
}

impl AudioVolume {
    pub const fn percent(self) -> u16 {
        match self {
            Self::Half => 50,
            Self::Full => 100,
            Self::OneAndHalf => 150,
            Self::Double => 200,
            Self::Triple => 300,
            Self::Quadruple => 400,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordLimit {
    #[default]
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "10s")]
    TenSeconds,
    #[serde(rename = "30s")]
    ThirtySeconds,
    #[serde(rename = "1m")]
    OneMinute,
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "10m")]
    TenMinutes,
}

impl RecordLimit {
    pub const fn millis(self) -> Option<u64> {
        match self {
            Self::Off => None,
            Self::TenSeconds => Some(10_000),
            Self::ThirtySeconds => Some(30_000),
            Self::OneMinute => Some(60_000),
            Self::FiveMinutes => Some(300_000),
            Self::TenMinutes => Some(600_000),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MagnifierZoom {
    #[serde(rename = "2x")]
    X2,
    #[serde(rename = "4x")]
    X4,
    #[serde(rename = "8x")]
    X8,
}

impl Default for MagnifierZoom {
    fn default() -> Self {
        Self::X4
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FullscreenCapture {
    AllMonitors,
    MonitorUnderCursor,
    PrimaryMonitor,
}

impl Default for FullscreenCapture {
    fn default() -> Self {
        Self::MonitorUnderCursor
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoFormat {
    Mp4H264,
    Mp4H265Hevc,
    WebmVp9,
    MkvH264,
}

impl Default for VideoFormat {
    fn default() -> Self {
        Self::Mp4H264
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameRate {
    Fps24,
    Fps30,
    Fps60,
}

impl Default for FrameRate {
    fn default() -> Self {
        Self::Fps30
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoQuality {
    High,
    Balanced,
    SmallFile,
    Lossless,
}

impl Default for VideoQuality {
    fn default() -> Self {
        Self::High
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GifFrameRate {
    Fps10,
    Fps15,
    Fps20,
    Fps30,
}

impl Default for GifFrameRate {
    fn default() -> Self {
        Self::Fps15
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GifMaxWidth {
    Original,
    Px1280,
    Px800,
    Px480,
}

impl Default for GifMaxWidth {
    fn default() -> Self {
        Self::Px800
    }
}
