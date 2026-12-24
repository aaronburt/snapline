use std::cell::RefCell;
use std::sync::mpsc;
use std::sync::Arc;

use slint::winit_030::WinitWindowAccessor as _;
use slint::{ComponentHandle, Image as SlintImage, Rgba8Pixel, SharedPixelBuffer};
use snapline_core::geometry::Rect;
use snapline_core::overlay::{Rgb, Tool};
use snapline_core::ports::{OverlayError, OverlayHost, OverlayRequest, OverlayResult};

use crate::mapping::to_image_rect;

#[allow(
    clippy::all,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::pedantic,
    unused_qualifications
)]
mod generated {
    slint::include_modules!();
}
use generated::RegionOverlay;

pub type LoopStarter = Arc<dyn Fn() -> bool + Send + Sync>;

thread_local! {
    static ACTIVE: RefCell<Option<RegionOverlay>> = const { RefCell::new(None) };
}

pub struct LinuxOverlay {
    start_loop: LoopStarter,
}

impl LinuxOverlay {
    pub fn new(start_loop: LoopStarter) -> Self {
        Self { start_loop }
    }
}

#[derive(Debug)]
enum Choice {
    Selected(Rect),
    Cancelled,
}

fn pixel_buffer(
    image: &snapline_core::image::Image,
) -> Result<SharedPixelBuffer<Rgba8Pixel>, OverlayError> {
    let width = image.width();
    let height = image.height();
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    let target = buffer.make_mut_bytes();
    let row_bytes = width as usize * 4;
    for y in 0..height {
        let row = image
            .row(y)
            .ok_or_else(|| OverlayError::Failed("The screenshot is incomplete.".to_owned()))?;
        let out = &mut target[y as usize * row_bytes..(y as usize + 1) * row_bytes];
        for (source, destination) in row[..row_bytes]
            .chunks_exact(4)
            .zip(out.chunks_exact_mut(4))
        {
            destination.copy_from_slice(&[source[2], source[1], source[0], 255]);
        }
    }
    Ok(buffer)
}

fn close_active() {
    ACTIVE.with(|slot| {
        if let Some(window) = slot.borrow_mut().take() {
            let _ = window.hide();
        }
    });
}

impl OverlayHost for LinuxOverlay {
    fn select_region(&self, request: OverlayRequest) -> Result<OverlayResult, OverlayError> {
        let frozen = request
            .desktop
            .monitors
            .iter()
            .find(|item| item.monitor.primary)
            .or_else(|| request.desktop.monitors.first())
            .ok_or(OverlayError::NoMonitors)?;
        let image_size = [frozen.image.width(), frozen.image.height()];
        let monitor = frozen.monitor.id;
        let buffer = pixel_buffer(&frozen.image)?;
        if !(self.start_loop)() {
            return Err(OverlayError::Failed(
                "The window system could not start.".to_owned(),
            ));
        }
        let (sender, receiver) = mpsc::channel::<Choice>();
        let queued = slint::invoke_from_event_loop(move || {
            let window = match RegionOverlay::new() {
                Ok(window) => window,
                Err(error) => {
                    tracing::error!(%error, "the capture overlay could not be created");
                    let _ = sender.send(Choice::Cancelled);
                    return;
                }
            };
            window.set_frame(SlintImage::from_rgba8(buffer));
            window.set_frame_width(i32::try_from(image_size[0]).unwrap_or(i32::MAX));
            window.set_frame_height(i32::try_from(image_size[1]).unwrap_or(i32::MAX));
            let confirm_sender = sender.clone();
            window.on_confirmed(
                move |left, top, width, height, window_width, window_height| {
                    let choice = to_image_rect(
                        [left, top, width, height],
                        [window_width, window_height],
                        image_size,
                    )
                    .map_or(Choice::Cancelled, Choice::Selected);
                    let _ = confirm_sender.send(choice);
                },
            );
            window.on_cancelled(move || {
                let _ = sender.send(Choice::Cancelled);
            });
            if let Err(error) = window.show() {
                tracing::error!(%error, "the capture overlay could not be shown");
                window.invoke_cancelled();
                return;
            }
            let fullscreen_done = std::cell::Cell::new(false);
            window
                .window()
                .on_winit_window_event(move |slint_window, event| {
                    if !fullscreen_done.get()
                        && matches!(
                            event,
                            slint::winit_030::winit::event::WindowEvent::RedrawRequested
                        )
                    {
                        fullscreen_done.set(true);
                        slint_window.with_winit_window(|winit| {
                            winit.set_fullscreen(Some(
                                slint::winit_030::winit::window::Fullscreen::Borderless(None),
                            ));
                            winit.focus_window();
                        });
                    }
                    slint::winit_030::EventResult::Propagate
                });
            ACTIVE.with(|slot| *slot.borrow_mut() = Some(window));
        });
        if queued.is_err() {
            return Err(OverlayError::Failed(
                "The window system is not running.".to_owned(),
            ));
        }
        let choice = receiver.recv().unwrap_or(Choice::Cancelled);
        let _ = slint::invoke_from_event_loop(close_active);
        match choice {
            Choice::Cancelled => Err(OverlayError::Cancelled),
            Choice::Selected(selection) => Ok(OverlayResult {
                project: None,
                action: None,
                selection,
                monitor: Some(monitor),
                tool: Tool::default(),
                colour: Rgb {
                    r: 255,
                    g: 59,
                    b: 48,
                },
                image: None,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize};

    use super::*;

    fn open() -> RegionOverlay {
        let window = RegionOverlay::new().expect("window");
        window.set_frame_width(1600);
        window.set_frame_height(1200);
        window.show().expect("show");
        window.window().set_size(LogicalSize::new(800.0, 600.0));
        window
    }

    fn press(window: &RegionOverlay, x: f32, y: f32, button: PointerEventButton) {
        window.window().dispatch_event(WindowEvent::PointerPressed {
            position: LogicalPosition::new(x, y),
            button,
        });
    }

    fn release(window: &RegionOverlay, x: f32, y: f32) {
        window
            .window()
            .dispatch_event(WindowEvent::PointerReleased {
                position: LogicalPosition::new(x, y),
                button: PointerEventButton::Left,
            });
    }

    fn moved(window: &RegionOverlay, x: f32, y: f32) {
        window.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
    }

    fn dragging_confirms_the_selection_in_window_points() {
        let window = open();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = seen.clone();
        window.on_confirmed(
            move |left, top, width, height, window_width, window_height| {
                sink.borrow_mut()
                    .push([left, top, width, height, window_width, window_height]);
            },
        );
        press(&window, 100.0, 50.0, PointerEventButton::Left);
        moved(&window, 200.0, 100.0);
        moved(&window, 300.0, 150.0);
        release(&window, 300.0, 150.0);
        assert_eq!(
            seen.borrow().as_slice(),
            [[100.0, 50.0, 200.0, 100.0, 800.0, 600.0]]
        );
    }

    fn dragging_backwards_still_gives_the_top_left_corner() {
        let window = open();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = seen.clone();
        window.on_confirmed(move |left, top, width, height, _, _| {
            sink.borrow_mut().push([left, top, width, height]);
        });
        press(&window, 300.0, 150.0, PointerEventButton::Left);
        moved(&window, 100.0, 50.0);
        release(&window, 100.0, 50.0);
        assert_eq!(seen.borrow().as_slice(), [[100.0, 50.0, 200.0, 100.0]]);
    }

    fn a_plain_click_selects_nothing() {
        let window = open();
        let count = Rc::new(RefCell::new(0));
        let sink = count.clone();
        window.on_confirmed(move |_, _, _, _, _, _| *sink.borrow_mut() += 1);
        press(&window, 100.0, 50.0, PointerEventButton::Left);
        release(&window, 101.0, 51.0);
        assert_eq!(*count.borrow(), 0);
    }

    fn a_right_click_cancels() {
        let window = open();
        let cancelled = Rc::new(RefCell::new(false));
        let sink = cancelled.clone();
        window.on_cancelled(move || *sink.borrow_mut() = true);
        press(&window, 100.0, 50.0, PointerEventButton::Right);
        assert!(*cancelled.borrow());
    }

    fn escape_cancels() {
        let window = open();
        let cancelled = Rc::new(RefCell::new(false));
        let sink = cancelled.clone();
        window.on_cancelled(move || *sink.borrow_mut() = true);
        window.window().dispatch_event(WindowEvent::KeyPressed {
            text: slint::platform::Key::Escape.into(),
        });
        assert!(*cancelled.borrow());
    }

    #[test]
    fn the_overlay_reacts_to_the_pointer_and_keyboard() {
        i_slint_backend_testing::init_integration_test_with_mock_time();
        dragging_confirms_the_selection_in_window_points();
        dragging_backwards_still_gives_the_top_left_corner();
        a_plain_click_selects_nothing();
        a_right_click_cancels();
        escape_cancels();
    }
}
