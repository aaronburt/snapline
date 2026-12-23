use std::cell::Cell;
use std::ffi::c_void;
use std::ptr;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Instant;

use snapline_core::highlight::{
    held_mark, paint_mark, ripple_mark, surface_side, ClickButton, Mark,
};
use thiserror::Error;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, MonitorFromPoint, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer,
    PeekMessageW, PostThreadMessageW, SetTimer, SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx,
    UpdateLayeredWindow, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WH_MOUSE_LL, WM_APP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE,
    WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_MOUSE_SEEN: u32 = WM_APP + 1;
const FRAME_MS: u32 = 16;

thread_local! {
    static HOOK_THREAD: Cell<u32> = const { Cell::new(0) };
    static HELD: Cell<u32> = const { Cell::new(0) };
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum HighlighterError {
    #[error("The mouse highlighter could not be started.")]
    Start,
}

pub struct MouseHighlighter {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl MouseHighlighter {
    pub fn start() -> Result<Self, HighlighterError> {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name(String::from("snapline-mouse-highlighter"))
            .spawn(move || run(&sender))
            .map_err(|_| HighlighterError::Start)?;
        match receiver.recv() {
            Ok(Some(thread_id)) => Ok(Self {
                thread_id,
                thread: Some(thread),
            }),
            _ => {
                let _ = thread.join();
                Err(HighlighterError::Start)
            }
        }
    }
}

impl Drop for MouseHighlighter {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        // SAFETY: posts a quit request to the message queue of the thread this value owns.
        let posted = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if posted.is_ok() {
            let _ = thread.join();
        }
    }
}

struct Surface {
    hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    side: usize,
}

impl Surface {
    fn new(side: usize) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side as i32,
                biHeight: -(side as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: the class is a system class and every created object is released in Drop.
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                w!("STATIC"),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                side as i32,
                side as i32,
                None,
                None,
                None,
                None,
            )
            .ok()?;
            let dc = CreateCompatibleDC(None);
            let mut bits: *mut c_void = ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(dc);
                let _ = DestroyWindow(hwnd);
                return None;
            };
            let previous = SelectObject(dc, HGDIOBJ::from(bitmap));
            Some(Self {
                hwnd,
                dc,
                bitmap,
                previous,
                bits: bits.cast(),
                side,
            })
        }
    }

    fn draw(&mut self, centre: POINT, scale: f32, mark: Mark, button: ClickButton) {
        // SAFETY: the DIB section holds side * side 32-bit pixels and lives as long as this value.
        let pixels =
            unsafe { std::slice::from_raw_parts_mut(self.bits, self.side * self.side * 4) };
        paint_mark(pixels, self.side, scale, mark, button);
        let side = self.side as i32;
        let position = POINT {
            x: centre.x - side / 2,
            y: centre.y - side / 2,
        };
        let size = SIZE { cx: side, cy: side };
        let origin = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: the window and memory DC are live and owned by this thread.
        unsafe {
            let _ = UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&position),
                Some(&size),
                Some(self.dc),
                Some(&origin),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    fn hide(&self) {
        // SAFETY: the window is live and owned by this thread.
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: these objects were created by new and are released exactly once.
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(HGDIOBJ::from(self.bitmap));
            let _ = DeleteDC(self.dc);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

struct Click {
    button: ClickButton,
    point: POINT,
    scale: f32,
    released: Option<Instant>,
}

fn scale_at(point: POINT) -> f32 {
    let (mut x, mut y) = (96_u32, 96_u32);
    // SAFETY: the out-pointers are writable and the monitor handle comes from the same call chain.
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    x as f32 / 96.0
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let message = wparam.0 as u32;
    let wanted = match message {
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            HELD.set(HELD.get() + 1);
            true
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            HELD.set(HELD.get().saturating_sub(1));
            true
        }
        WM_MOUSEMOVE => HELD.get() > 0,
        _ => false,
    };
    if code >= 0 && wanted {
        // SAFETY: for a low-level mouse hook lparam points at a MSLLHOOKSTRUCT for this call.
        let point = unsafe { (*(lparam.0 as *const MSLLHOOKSTRUCT)).pt };
        let packed = (i64::from(point.y) << 32) | i64::from(point.x as u32);
        // SAFETY: posts plain values to this thread's own message queue.
        let _ = unsafe {
            PostThreadMessageW(
                HOOK_THREAD.get(),
                WM_MOUSE_SEEN,
                wparam,
                LPARAM(packed as isize),
            )
        };
    }
    // SAFETY: forwards the unchanged event to the next hook.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn button_of(message: u32) -> Option<ClickButton> {
    match message {
        WM_LBUTTONDOWN | WM_LBUTTONUP => Some(ClickButton::Primary),
        WM_RBUTTONDOWN | WM_RBUTTONUP => Some(ClickButton::Secondary),
        WM_MBUTTONDOWN | WM_MBUTTONUP => Some(ClickButton::Middle),
        _ => None,
    }
}

fn run(ready: &mpsc::Sender<Option<u32>>) {
    let mut message = MSG::default();
    // SAFETY: affects only this thread; PeekMessageW creates its message queue before anyone posts.
    let thread_id = unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    };
    HOOK_THREAD.set(thread_id);
    HELD.set(0);
    // SAFETY: the hook procedure is a static function and is removed before the thread ends.
    let Ok(hook) = (unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), None, 0) }) else {
        let _ = ready.send(None);
        return;
    };
    let _ = ready.send(Some(thread_id));

    let mut surface: Option<Surface> = None;
    let mut click: Option<Click> = None;
    let mut timer = 0;
    // SAFETY: the message loop runs on the thread that owns the hook, the timer and the window.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        match message.message {
            WM_MOUSE_SEEN => {
                let point = POINT {
                    x: message.lParam.0 as u32 as i32,
                    y: ((message.lParam.0 as i64) >> 32) as i32,
                };
                match message.wParam.0 as u32 {
                    down @ (WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) => {
                        let scale = scale_at(point);
                        let side = surface_side(scale);
                        if surface.as_ref().map_or(true, |held| held.side != side) {
                            surface = Surface::new(side);
                        }
                        click = button_of(down).map(|button| Click {
                            button,
                            point,
                            scale,
                            released: None,
                        });
                    }
                    WM_MOUSEMOVE => {
                        if let Some(click) = click.as_mut().filter(|c| c.released.is_none()) {
                            click.point = point;
                        }
                    }
                    up => {
                        if let Some(click) = click
                            .as_mut()
                            .filter(|c| Some(c.button) == button_of(up) && c.released.is_none())
                        {
                            click.point = point;
                            click.released = Some(Instant::now());
                            // SAFETY: a thread timer that is killed when the ripple ends.
                            timer = unsafe { SetTimer(None, timer, FRAME_MS, None) };
                        }
                    }
                }
                if let (Some(surface), Some(click)) = (surface.as_mut(), click.as_ref()) {
                    if click.released.is_none() {
                        surface.draw(click.point, click.scale, held_mark(), click.button);
                    }
                }
            }
            WM_TIMER => {
                let mark = click
                    .as_ref()
                    .and_then(|click| click.released)
                    .and_then(|at| ripple_mark(at.elapsed().as_millis() as u64));
                match (surface.as_mut(), click.as_ref(), mark) {
                    (Some(surface), Some(click), Some(mark)) => {
                        surface.draw(click.point, click.scale, mark, click.button);
                    }
                    _ => {
                        if click.as_ref().is_some_and(|click| click.released.is_some()) {
                            if let Some(surface) = surface.as_ref() {
                                surface.hide();
                            }
                        }
                        // SAFETY: kills the timer created on this thread.
                        let _ = unsafe { KillTimer(None, timer) };
                        timer = 0;
                    }
                }
            }
            _ => {
                // SAFETY: dispatches messages for the windows owned by this thread.
                unsafe { DispatchMessageW(&message) };
            }
        }
    }
    drop(surface);
    // SAFETY: the hook was installed above and is removed once.
    let _ = unsafe { UnhookWindowsHookEx(hook) };
}
