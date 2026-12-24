use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F;
use windows::Win32::Graphics::Direct2D::ID2D1SvgDocument;
use windows::Win32::System::Com::IStream;
use windows::Win32::UI::Shell::SHCreateMemStream;

use crate::d2d::{palette_hex, Gpu};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Icon {
    Move,
    Rect,
    Ellipse,
    Arrow,
    Pen,
    Highlighter,
    Text,
    Step,
    Blur,
    Crop,
    Colour,
    Line,
    FreehandArrow,
    Redact,
    Spotlight,
    Balloon,
    Magnify,
    Image,
    Sticker,
    Cursor,
    SmoothBlur,
    Eraser,
    CutOut,
    Undo,
    Redo,
    Copy,
    Save,
    SaveCopy,
    Pin,
    Upload,
    Record,
    Gif,
    Cancel,
}

impl Icon {
    pub(crate) const fn path(self) -> &'static str {
        match self {
            Self::Move => "M5 3l14 7-6 2-2 6z",
            Self::Rect => "M4 6h16v12H4z",
            Self::Ellipse => "M12 19c4.4 0 8-3.1 8-7s-3.6-7-8-7-8 3.1-8 7 3.6 7 8 7z",
            Self::Arrow => "M5 19L19 5M10 5h9v9",
            Self::Pen => "M3 17c3-4 5 2 8-2s4-9 7-6 1 6 3 6",
            Self::Highlighter => "M9 14l-4 4v2h6l2-2M9 14l8-8 4 4-8 8zM9 14l4 4",
            Self::Text => "M5 6V4h14v2M12 4v16M9 20h6",
            Self::Step => "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM11 9l2-1v8",
            Self::Blur => "M4 4h4v4H4zM12 4h4v4h-4zM8 8h4v4H8zM16 8h4v4h-4zM4 12h4v4H4zM12 12h4v4h-4zM8 16h4v4H8zM16 16h4v4h-4z",
            Self::Crop => "M6 2v16h16M2 6h16v16",
            Self::Colour => "M16 3l5 5-2.5 2.5-5-5zM13.5 5.5L5 14v5h5l8.5-8.5",
            Self::Line => "M5 19L19 5",
            Self::FreehandArrow => "M4 19c6 0 3-9 9-9 2 0 4-2 6-5M13 5h6v6",
            Self::Redact => "M4 7h16v10H4zM4 10h16M4 13h16M4 15h16M4 9h16M4 11.5h16",
            Self::Spotlight => "M3 3h18v18H3zM12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8z",
            Self::Balloon => "M4 4h16v11H12l-5 5v-5H4z",
            Self::Magnify => "M10 17a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM15 15l6 6M7 10h6M10 7v6",
            Self::Image => "M4 5h16v14H4zM4 16l5-5 5 5 3-3 3 3M9 9h.01",
            Self::Sticker => "M12 21a9 9 0 1 1 9-9l-9 9v-4a5 5 0 0 1 5-5h4M9 9h.01M14 9h.01",
            Self::Cursor => "M7 3v15l4-3 2 6 3-1-2-6h5z",
            Self::SmoothBlur => "M12 3s6 7 6 11a6 6 0 0 1-12 0c0-4 6-11 6-11z",
            Self::Eraser => "M7 19L3 15l10-10 8 8-6 6zM8 10l8 8M7 19h13",
            Self::CutOut => "M4 4h5v16H4zM15 4h5v16h-5zM12 3v3M12 10v4M12 18v3",
            Self::Undo => "M9 14L4 9l5-5M4 9h11a5 5 0 0 1 0 10h-3",
            Self::Redo => "M15 14l5-5-5-5M20 9H9a5 5 0 0 0 0 10h3",
            Self::Copy => "M9 9h11v11H9zM5 15H4V4h11v1",
            Self::Save => "M12 4v11M7 10l5 5 5-5M4 20h16",
            Self::SaveCopy => "M9 4v9M5 9l4 4 4-4M4 20h10M18 14v6M15 17h6",
            Self::Pin => "M9 4h6l-1 6 3 3H7l3-3zM12 13v8",
            Self::Upload => "M12 15V4M7 9l5-5 5 5M4 15v4a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-4",
            Self::Record => "M12 20a8 8 0 1 0 0-16 8 8 0 0 0 0 16zM12 12h.01",
            Self::Gif => "M4 5h16v14H4zM10 9l5 3-5 3z",
            Self::Cancel => "M6 6l12 12M18 6L6 18",
        }
    }

    pub(crate) const fn stroke_width(self) -> f32 {
        match self {
            Self::Upload => 1.9,
            Self::Cancel => 1.8,
            Self::Copy => 1.6,
            _ => 1.7,
        }
    }
}

pub(crate) struct IconCache {
    entries: HashMap<(Icon, u32), (IStream, ID2D1SvgDocument)>,
}

impl IconCache {
    pub(crate) fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    fn get(&mut self, gpu: &Gpu, icon: Icon, rgba: [f32; 4]) -> Option<ID2D1SvgDocument> {
        let packed = pack(rgba);
        if let Some((_, document)) = self.entries.get(&(icon, packed)) {
            return Some(document.clone());
        }
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\"><path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>",
            icon.path(),
            palette_hex(rgba),
            icon.stroke_width()
        );
        // SAFETY: the byte slice outlives the call and the stream owns a copy.
        let stream = unsafe { SHCreateMemStream(Some(svg.as_bytes())) }?;
        let viewport = D2D_SIZE_F {
            width: 24.0,
            height: 24.0,
        };
        // SAFETY: the stream is a live seekable stream of valid SVG bytes.
        let document = match unsafe { gpu.context.CreateSvgDocument(&stream, viewport) } {
            Ok(document) => document,
            Err(_) => return None,
        };
        self.entries
            .insert((icon, packed), (stream, document.clone()));
        Some(document)
    }
}

fn pack(rgba: [f32; 4]) -> u32 {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
    (channel(rgba[0]) << 16) | (channel(rgba[1]) << 8) | channel(rgba[2])
}

pub(crate) fn draw(
    cache: &mut IconCache,
    gpu: &Gpu,
    icon: Icon,
    rgba: [f32; 4],
    centre_x: f32,
    centre_y: f32,
    size: f32,
) {
    let Some(document) = cache.get(gpu, icon, rgba) else {
        return;
    };
    let scale = size / 24.0;
    let mut previous = Default::default();
    // SAFETY: the device context is live and the transform out pointer is valid.
    unsafe { gpu.context.GetTransform(&mut previous) };
    let mut transform = previous;
    transform.M11 = scale;
    transform.M12 = 0.0;
    transform.M21 = 0.0;
    transform.M22 = scale;
    transform.M31 = centre_x - size / 2.0;
    transform.M32 = centre_y - size / 2.0;
    // SAFETY: the transform is a plain matrix value and the document is live.
    unsafe {
        gpu.context.SetTransform(&transform);
        gpu.context.DrawSvgDocument(&document);
        gpu.context.SetTransform(&previous);
    }
}
