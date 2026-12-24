#![doc = "Native overlay windows for Snapline, drawn with Win32, Direct2D, DirectComposition and DirectWrite. This crate owns the capture overlay, annotation toolbar, pin, ruler, colour picker and recording border. It may use unsafe code and must never host a webview. The public surface is `OverlayHostImpl`, which runs one dedicated overlay thread per request and returns an `OverlayResult`; the matching core port that a later task must add is `OverlayHost::select_region(&self, OverlayRequest) -> Result<OverlayResult, OverlayError>` plus an edit entry point."]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::default_trait_access,
    clippy::missing_errors_doc,
    clippy::module_name_repetitions,
    clippy::must_use_candidate,
    clippy::needless_pass_by_ref_mut,
    clippy::too_many_lines,
    clippy::unused_self
)]

mod announce;
pub mod canvas_d2d;
pub mod d2d;
pub mod hints;
pub mod icons;
pub mod magnifier;
pub mod mouse_highlighter;
pub mod picker;
pub mod pin;
pub mod port_impl;
pub mod readout;
pub mod record_border;
pub mod record_controls;
pub mod remembered;
pub mod ruler;
pub mod text_input;
pub mod thread;
pub mod tokens;
pub mod toolbar;
pub mod tools;
pub mod window;

use std::sync::Arc;

use snapline_core::annotate::Project;
use snapline_core::geometry::{Point, Rect};
use snapline_core::image::{Image, ImageError};
use snapline_core::overlay::RegionShape;
use snapline_core::overlay::{Rgb, SnapSet, Tool};
use snapline_core::ports::FrozenDesktop;
use thiserror::Error;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, SetWindowLongPtrW, GWLP_USERDATA};

pub(crate) fn set_window_data(hwnd: HWND, value: isize) {
    // SAFETY: the handle belongs to a window owned by the calling thread and the value is only a pointer-sized integer.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, value);
    }
}

pub(crate) fn destroy_window(hwnd: HWND) {
    set_window_data(hwnd, 0);
    // SAFETY: the handle is live and owned by the calling thread; the window procedure no longer sees the context.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Theme {
    Dark,
    Light,
}

impl Theme {
    pub fn palette(self) -> &'static tokens::Palette {
        match self {
            Self::Dark => &tokens::DARK,
            Self::Light => &tokens::LIGHT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayAction {
    Copy,
    Save,
    Pin,
    Upload,
    Record,
    Gif,
    SaveCopy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MagnifierZoom {
    X2,
    X4,
    X8,
}

impl MagnifierZoom {
    pub const fn factor(self) -> i32 {
        match self {
            Self::X2 => 2,
            Self::X4 => 4,
            Self::X8 => 8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MagnifierSettings {
    pub enabled: bool,
    pub zoom: MagnifierZoom,
}

impl Default for MagnifierSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            zoom: MagnifierZoom::X4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotationColour {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    White,
}

impl AnnotationColour {
    pub const ALL: [Self; 6] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::White,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::White => "White",
        }
    }

    pub fn rgba(self, palette: &tokens::Palette) -> [f32; 4] {
        match self {
            Self::Red => palette.red,
            Self::Orange => palette.orange,
            Self::Yellow => palette.yellow,
            Self::Green => palette.green,
            Self::Blue => palette.blue,
            Self::White => palette.white,
        }
    }

    pub const fn rgb(self) -> Rgb {
        match self {
            Self::Red => Rgb::new(0xe5, 0x48, 0x4d),
            Self::Orange => Rgb::new(0xf7, 0x6b, 0x15),
            Self::Yellow => Rgb::new(0xff, 0xd6, 0x0a),
            Self::Green => Rgb::new(0x30, 0xa4, 0x6c),
            Self::Blue => Rgb::new(0x00, 0x90, 0xff),
            Self::White => Rgb::new(0xff, 0xff, 0xff),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrokeSize {
    Thin,
    Medium,
    Thick,
}

impl StrokeSize {
    pub const ALL: [Self; 3] = [Self::Thin, Self::Medium, Self::Thick];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Thin => "Thin",
            Self::Medium => "Medium",
            Self::Thick => "Thick",
        }
    }

    pub const fn dot(self) -> i32 {
        match self {
            Self::Thin => 4,
            Self::Medium => 7,
            Self::Thick => 11,
        }
    }

    pub const fn width(self) -> i32 {
        match self {
            Self::Thin => 2,
            Self::Medium => 4,
            Self::Thick => 8,
        }
    }
}

impl Default for StrokeSize {
    fn default() -> Self {
        Self::Medium
    }
}

#[derive(Debug, Clone)]
pub struct SelectRequest {
    pub shape: RegionShape,
    pub desktop: FrozenDesktop,
    pub annotate: bool,
    pub upload_on_finish: bool,
    pub snap: SnapSet,
    pub magnifier: MagnifierSettings,
    pub full_screen_crosshair: bool,
    pub theme: Theme,
}

impl SelectRequest {
    pub fn new(desktop: FrozenDesktop) -> Self {
        Self {
            shape: RegionShape::Rectangle,
            desktop,
            annotate: false,
            upload_on_finish: false,
            snap: SnapSet::default(),
            magnifier: MagnifierSettings::default(),
            full_screen_crosshair: false,
            theme: Theme::Dark,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EditRequest {
    pub project: Project,
    pub revisable: bool,
    pub magnifier: MagnifierSettings,
    pub theme: Theme,
}

impl EditRequest {
    pub fn new(project: Project, revisable: bool) -> Self {
        Self {
            project,
            revisable,
            magnifier: MagnifierSettings::default(),
            theme: Theme::Dark,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverlayResult {
    pub action: Option<OverlayAction>,
    pub selection: Rect,
    pub monitor: Option<u32>,
    pub tool: Tool,
    pub colour: Rgb,
    pub image: Option<Image>,
    pub outline: Vec<Point>,
    pub project: Option<Arc<Project>>,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum OverlayError {
    #[error("There is no monitor to draw the overlay on.")]
    NoMonitors,
    #[error("The overlay thread could not be started.")]
    Thread,
    #[error("The overlay was cancelled.")]
    Cancelled,
    #[error("The overlay could not use the graphics device: {0}")]
    Device(String),
}

impl From<ImageError> for OverlayError {
    fn from(error: ImageError) -> Self {
        Self::Device(error.to_string())
    }
}

pub struct OverlayHostImpl;

impl Default for OverlayHostImpl {
    fn default() -> Self {
        Self::new()
    }
}

impl OverlayHostImpl {
    pub const fn new() -> Self {
        Self
    }

    pub fn select_region(&self, req: SelectRequest) -> Result<OverlayResult, OverlayError> {
        if req.desktop.monitors.is_empty() {
            return Err(OverlayError::NoMonitors);
        }
        thread::run_select(req)
    }

    pub fn edit_image(&self, req: EditRequest) -> Result<OverlayResult, OverlayError> {
        thread::run_edit(req)
    }
}
