use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use windows::core::{Interface, HSTRING};
use windows::Foundation::{TypedEventHandler, Uri};
use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{IMediaPlaybackSource, MediaPlayer};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface;

use crate::capture::dxgi::copy_texture_to_image;

const MAX_FRAME_WIDTH: u32 = 1280;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub type FrameSink = Arc<dyn Fn(Frame) + Send + Sync>;
pub type EndedSink = Arc<dyn Fn() + Send + Sync>;

struct Target {
    texture: ID3D11Texture2D,
    surface: IDirect3DSurface,
    width: u32,
    height: u32,
}

struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    target: Option<Target>,
}

// SAFETY: the device, context and surface are only touched while the surrounding mutex is held, and Direct3D 11 devices and WinRT surfaces may be used from any thread.
unsafe impl Send for Gpu {}

pub struct VideoPlayer {
    player: MediaPlayer,
}

pub fn file_uri(path: &Path) -> String {
    let mut text = String::from("file:///");
    for ch in path.to_string_lossy().chars() {
        match ch {
            '\\' => text.push('/'),
            ' ' => text.push_str("%20"),
            '#' => text.push_str("%23"),
            '?' => text.push_str("%3F"),
            '%' => text.push_str("%25"),
            other => text.push(other),
        }
    }
    text
}

pub fn fit_width(natural_width: u32, natural_height: u32) -> (u32, u32) {
    if natural_width == 0 || natural_height == 0 {
        return (0, 0);
    }
    let width = natural_width.min(MAX_FRAME_WIDTH);
    let height = (u64::from(natural_height) * u64::from(width) / u64::from(natural_width)) as u32;
    (width.max(2) & !1, height.max(2) & !1)
}

pub fn bgra_to_rgba(pixels: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len());
    for pixel in pixels.chunks_exact(4) {
        out.extend_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
    }
    out
}

fn lock(gpu: &Mutex<Gpu>) -> MutexGuard<'_, Gpu> {
    match gpu.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn create_gpu() -> Result<Gpu, String> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    let mut level = D3D_FEATURE_LEVEL_11_0;
    // SAFETY: no adapter is requested, the feature list is static, and every out-pointer refers to a live binding.
    unsafe {
        D3D11CreateDevice(
            None::<&windows::Win32::Graphics::Dxgi::IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut level),
            Some(&mut context),
        )
    }
    .map_err(|error| format!("Direct3D could not start: {error}"))?;
    match (device, context) {
        (Some(device), Some(context)) => Ok(Gpu {
            device,
            context,
            target: None,
        }),
        _ => Err("Direct3D could not create a device.".to_owned()),
    }
}

fn ensure_target(gpu: &mut Gpu, width: u32, height: u32) -> windows::core::Result<()> {
    if gpu
        .target
        .as_ref()
        .is_some_and(|target| target.width == width && target.height == height)
    {
        return Ok(());
    }
    let description = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture: Option<ID3D11Texture2D> = None;
    // SAFETY: the description is valid, there is no initial data, and the out-pointer is live.
    unsafe {
        gpu.device
            .CreateTexture2D(&description, None, Some(&mut texture))
    }?;
    let texture = texture.ok_or_else(windows::core::Error::empty)?;
    let dxgi: IDXGISurface = texture.cast()?;
    // SAFETY: the DXGI surface is live and wraps the texture created above.
    let inspectable = unsafe { CreateDirect3D11SurfaceFromDXGISurface(&dxgi) }?;
    let surface: IDirect3DSurface = inspectable.cast()?;
    gpu.target = Some(Target {
        texture,
        surface,
        width,
        height,
    });
    Ok(())
}

fn grab(player: &MediaPlayer, gpu: &Mutex<Gpu>, sink: &FrameSink) -> Result<(), String> {
    let session = player
        .PlaybackSession()
        .map_err(|error| error.to_string())?;
    let natural_width = session
        .NaturalVideoWidth()
        .map_err(|error| error.to_string())?;
    let natural_height = session
        .NaturalVideoHeight()
        .map_err(|error| error.to_string())?;
    let (width, height) = fit_width(natural_width, natural_height);
    if width == 0 {
        return Ok(());
    }
    let mut gpu = lock(gpu);
    ensure_target(&mut gpu, width, height).map_err(|error| error.to_string())?;
    let Some(target) = gpu.target.as_ref() else {
        return Ok(());
    };
    player
        .CopyFrameToVideoSurface(&target.surface)
        .map_err(|error| error.to_string())?;
    let image = copy_texture_to_image(&gpu.device, &gpu.context, &target.texture)
        .map_err(|error| error.to_string())?;
    drop(gpu);
    sink(Frame {
        width,
        height,
        rgba: bgra_to_rgba(image.pixels()),
    });
    Ok(())
}

impl VideoPlayer {
    pub fn open(path: &Path, sink: FrameSink, ended: EndedSink) -> Result<Self, String> {
        let gpu = Arc::new(Mutex::new(create_gpu()?));
        let player = MediaPlayer::new().map_err(|error| error.to_string())?;
        let setup = || -> windows::core::Result<()> {
            player.SetIsVideoFrameServerEnabled(true)?;
            player.SetAutoPlay(false)?;
            player.SetIsLoopingEnabled(false)?;
            let uri = Uri::CreateUri(&HSTRING::from(file_uri(path)))?;
            let source = MediaSource::CreateFromUri(&uri)?;
            let playable: IMediaPlaybackSource = source.cast()?;
            player.SetSource(&playable)?;
            let frame_gpu = gpu.clone();
            player.VideoFrameAvailable(&TypedEventHandler::new(
                move |sender: windows::core::Ref<MediaPlayer>, _| {
                    if let Some(player) = sender.as_ref() {
                        if let Err(error) = grab(player, &frame_gpu, &sink) {
                            tracing::warn!(%error, "a video frame could not be read");
                        }
                    }
                    Ok(())
                },
            ))?;
            let done = ended.clone();
            player.MediaEnded(&TypedEventHandler::new(move |_, _| {
                done();
                Ok(())
            }))?;
            let failed = ended.clone();
            player.MediaFailed(&TypedEventHandler::new(move |_, _| {
                failed();
                Ok(())
            }))?;
            player.Play()?;
            Ok(())
        };
        if let Err(error) = setup() {
            let _ = player.Close();
            return Err(error.to_string());
        }
        Ok(Self { player })
    }

    pub fn set_paused(&self, paused: bool) {
        let result = if paused {
            self.player.Pause()
        } else {
            self.player.Play()
        };
        if let Err(error) = result {
            tracing::warn!(%error, "the video player did not accept the command");
        }
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        let _ = self.player.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_escape_the_characters_the_url_parser_would_misread() {
        assert_eq!(
            file_uri(Path::new("C:\\Users\\A B\\100%#1?.mp4")),
            "file:///C:/Users/A%20B/100%25%231%3F.mp4"
        );
    }

    #[test]
    fn frames_are_capped_to_the_width_limit_and_even() {
        assert_eq!(fit_width(1920, 1080), (1280, 720));
        assert_eq!(fit_width(640, 481), (640, 480));
        assert_eq!(fit_width(0, 10), (0, 0));
    }

    #[test]
    fn bgra_becomes_opaque_rgba() {
        assert_eq!(
            bgra_to_rgba(&[1, 2, 3, 0, 4, 5, 6, 7]),
            [3, 2, 1, 255, 6, 5, 4, 255]
        );
    }
}
