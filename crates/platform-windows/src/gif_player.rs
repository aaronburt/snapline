use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use snapline_core::gif_canvas::{decimate, frame_delay_ms, Disposal, GifCanvas, GifFrame};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::CLSID_WICImagingFactory;
use windows::Win32::Graphics::Imaging::{
    GUID_WICPixelFormat32bppRGBA, IWICBitmapDecoder, IWICImagingFactory, IWICMetadataQueryReader,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::{VT_UI1, VT_UI2};

use crate::player::{EndedSink, Frame, FrameSink};

const MAX_FRAME_WIDTH: u32 = 1280;

struct Control {
    paused: bool,
    stop: bool,
}

struct Shared {
    control: Mutex<Control>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Control> {
        match self.control.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

pub struct GifPlayer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

struct Source {
    decoder: IWICBitmapDecoder,
    factory: IWICImagingFactory,
    count: u32,
    width: u32,
    height: u32,
}

fn property(reader: &IWICMetadataQueryReader, name: &str) -> Option<u32> {
    let wide = HSTRING::from(name);
    let mut value = PROPVARIANT::default();
    // SAFETY: the reader is live, the name is a null-terminated wide string and the variant is a live out-parameter.
    unsafe { reader.GetMetadataByName(PCWSTR(wide.as_ptr()), &mut value) }.ok()?;
    // SAFETY: the variant was filled by the call above, the tag is read before the matching union member, and the variant is cleared once.
    unsafe {
        let inner = &value.Anonymous.Anonymous;
        let number = if inner.vt == VT_UI2 {
            Some(u32::from(inner.Anonymous.uiVal))
        } else if inner.vt == VT_UI1 {
            Some(u32::from(inner.Anonymous.bVal))
        } else {
            None
        };
        let _ = PropVariantClear(&mut value);
        number
    }
}

fn open(path: &Path) -> Result<Source, String> {
    // SAFETY: the class is registered in-process and the returned interface owns a reference.
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(|error| error.to_string())?;
    let name = HSTRING::from(path.as_os_str());
    // SAFETY: the factory is live, the path is a null-terminated wide string and a null vendor GUID asks for any decoder.
    let decoder = unsafe {
        factory.CreateDecoderFromFilename(&name, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
    }
    .map_err(|error| error.to_string())?;
    // SAFETY: the decoder is live.
    let count = unsafe { decoder.GetFrameCount() }.map_err(|error| error.to_string())?;
    // SAFETY: the decoder is live.
    let logical = unsafe { decoder.GetMetadataQueryReader() }.ok();
    let mut width = logical
        .as_ref()
        .and_then(|reader| property(reader, "/logscrdesc/Width"))
        .unwrap_or(0);
    let mut height = logical
        .as_ref()
        .and_then(|reader| property(reader, "/logscrdesc/Height"))
        .unwrap_or(0);
    if width == 0 || height == 0 {
        // SAFETY: the decoder is live and frame zero always exists for a decoded container.
        let first = unsafe { decoder.GetFrame(0) }.map_err(|error| error.to_string())?;
        // SAFETY: both out pointers refer to live u32 values.
        unsafe { first.GetSize(&mut width, &mut height) }.map_err(|error| error.to_string())?;
    }
    if width == 0 || height == 0 || count == 0 {
        return Err("The GIF has no frames.".to_owned());
    }
    Ok(Source {
        decoder,
        factory,
        count,
        width,
        height,
    })
}

fn frame_at(source: &Source, index: u32) -> Result<GifFrame, String> {
    // SAFETY: the decoder is live and the index is below the frame count.
    let frame = unsafe { source.decoder.GetFrame(index) }.map_err(|error| error.to_string())?;
    let mut width = 0_u32;
    let mut height = 0_u32;
    // SAFETY: both out pointers refer to live u32 values.
    unsafe { frame.GetSize(&mut width, &mut height) }.map_err(|error| error.to_string())?;
    // SAFETY: the factory is live and returns an owned converter.
    let converter =
        unsafe { source.factory.CreateFormatConverter() }.map_err(|error| error.to_string())?;
    // SAFETY: the frame and converter are live and the destination format is a valid WIC GUID.
    unsafe {
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }
    .map_err(|error| error.to_string())?;
    let length = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "The GIF frame is too large.".to_owned())?;
    let mut rgba = vec![0_u8; length];
    // SAFETY: the buffer holds exactly width times height times four bytes.
    unsafe { converter.CopyPixels(std::ptr::null(), width * 4, &mut rgba) }
        .map_err(|error| error.to_string())?;
    // SAFETY: the frame is live.
    let reader = unsafe { frame.GetMetadataQueryReader() }.ok();
    let read = |name: &str| reader.as_ref().and_then(|reader| property(reader, name));
    Ok(GifFrame {
        left: read("/imgdesc/Left").unwrap_or(0),
        top: read("/imgdesc/Top").unwrap_or(0),
        width,
        height,
        rgba,
        delay_ms: frame_delay_ms(read("/grctlext/Delay").unwrap_or(0)),
        disposal: Disposal::from_code(read("/grctlext/Disposal").unwrap_or(0) as u8),
    })
}

fn wait(shared: &Shared, delay: Duration) -> bool {
    let mut control = shared.lock();
    let mut remaining = delay;
    loop {
        if control.stop {
            return false;
        }
        if control.paused {
            control = match shared.wake.wait(control) {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            continue;
        }
        if remaining.is_zero() {
            return true;
        }
        let started = std::time::Instant::now();
        let (guard, _) = match shared.wake.wait_timeout(control, remaining) {
            Ok(result) => result,
            Err(poisoned) => poisoned.into_inner(),
        };
        control = guard;
        remaining = remaining.saturating_sub(started.elapsed());
    }
}

fn run(path: &Path, shared: &Shared, sink: &FrameSink, failed: &EndedSink) {
    let source = match open(path) {
        Ok(source) => source,
        Err(error) => {
            tracing::warn!(%error, "the GIF could not be opened for playback");
            failed();
            return;
        }
    };
    let step = source.width.div_ceil(MAX_FRAME_WIDTH).max(1);
    let mut canvas = GifCanvas::new(source.width, source.height);
    let mut index = 0_u32;
    loop {
        let frame = match frame_at(&source, index) {
            Ok(frame) => frame,
            Err(error) => {
                tracing::warn!(%error, "a GIF frame could not be decoded");
                failed();
                return;
            }
        };
        let delay = frame.delay_ms;
        let (canvas_width, canvas_height) = (canvas.width(), canvas.height());
        let (rgba, width, height) =
            decimate(canvas.apply(&frame), canvas_width, canvas_height, step);
        sink(Frame {
            width,
            height,
            rgba,
        });
        if !wait(shared, Duration::from_millis(u64::from(delay))) {
            return;
        }
        index += 1;
        if index >= source.count {
            index = 0;
            canvas.reset();
        }
    }
}

impl GifPlayer {
    pub fn open(path: &Path, sink: FrameSink, failed: EndedSink) -> Result<Self, String> {
        let shared = Arc::new(Shared {
            control: Mutex::new(Control {
                paused: false,
                stop: false,
            }),
            wake: Condvar::new(),
        });
        let worker = shared.clone();
        let path = path.to_path_buf();
        let thread = std::thread::Builder::new()
            .name("snapline-gif".to_owned())
            .spawn(move || {
                // SAFETY: COM is started and stopped on this thread only.
                let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
                run(&path, &worker, &sink, &failed);
                if com {
                    // SAFETY: this balances the successful CoInitializeEx above on the same thread.
                    unsafe { CoUninitialize() };
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.lock().paused = paused;
        self.shared.wake.notify_all();
    }
}

impl Drop for GifPlayer {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
