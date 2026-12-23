use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::Context;
use slint::{ComponentHandle, Model, Rgba8Pixel, SharedPixelBuffer, Weak};

use crate::backend::{spawn_bg, Backend};
use crate::history::{HistoryHandle, PreviewItem};
use crate::host::{EndedSink, FrameSink, Host, PlayFrame, Playback};
use crate::{HistoryState, PreviewAction, SnaplineWindow};
use slint::{ModelRc, VecModel};
use snapline_core::scale::{Fit, ScaleRequest};
use snapline_services::dto::history::{CaptureKindDto, HistoryReq};

const MAX_EDGE: u32 = 3840;
const NOTICE_SECONDS: u64 = 3;

pub(crate) fn actions_for(
    item: &PreviewItem,
    can_play: bool,
    playing: bool,
) -> Vec<(&'static str, &'static str, &'static str)> {
    if item.missing {
        return Vec::new();
    }
    let mut actions = Vec::new();
    if can_play && matches!(item.kind, CaptureKindDto::Video | CaptureKindDto::Gif) {
        if playing {
            actions.push(("toggle-play", "Pause", "pause"));
        } else {
            actions.push(("toggle-play", "Play", "play"));
        }
    }
    if item.kind == CaptureKindDto::Image {
        actions.push(("copy-image", "Copy image", "copy"));
    }
    if item.owned {
        actions.push(("copy-file", "Copy file", "copy"));
    }
    if !item.link.is_empty() {
        actions.push(("copy-link", "Copy link", "link"));
        if is_web_link(&item.link) {
            actions.push(("open-link", "Open link in browser", "open"));
        }
    }
    if matches!(item.kind, CaptureKindDto::Video | CaptureKindDto::Gif) {
        actions.push(("trim", "Trim", "film"));
    }
    actions.push(("copy-path", "Copy path", "tree"));
    actions.push(("show-folder", "Show in folder", "folder"));
    let open = if item.kind == CaptureKindDto::Image {
        "Open"
    } else {
        "Open in player"
    };
    actions.push(("open", open, "open"));
    actions
}

fn is_web_link(link: &str) -> bool {
    link.starts_with("https://") || link.starts_with("http://")
}

fn action_done(action: &str) -> &'static str {
    match action {
        "copy-image" => "Image copied",
        "copy-file" => "File copied",
        "copy-link" => "Link copied",
        "copy-path" => "Path copied",
        _ => "",
    }
}

fn frame_pixels(frame: &PlayFrame) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let expected = (frame.width as usize)
        .checked_mul(frame.height as usize)?
        .checked_mul(4)?;
    if frame.width == 0 || frame.rgba.len() != expected {
        return None;
    }
    Some(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &frame.rgba,
        frame.width,
        frame.height,
    ))
}

pub(crate) fn decode(
    host: &dyn Host,
    bytes: &[u8],
) -> anyhow::Result<SharedPixelBuffer<Rgba8Pixel>> {
    let request = ScaleRequest {
        width: MAX_EDGE,
        height: MAX_EDGE,
        fit: Fit::Inside,
        alpha: true,
    };
    if let Some(scaled) = host.decode_scaled(bytes, request) {
        if scaled.alpha && scaled.pixels.len() == scaled.width as usize * scaled.height as usize * 4
        {
            return Ok(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                &scaled.pixels,
                scaled.width,
                scaled.height,
            ));
        }
    }
    let mut image = image::load_from_memory(bytes).context("This image could not be decoded.")?;
    if image.width().max(image.height()) > MAX_EDGE {
        image = image.resize(MAX_EDGE, MAX_EDGE, image::imageops::FilterType::Triangle);
    }
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        rgba.as_raw(),
        width,
        height,
    ))
}

fn run_action(bg: &Backend, id: i64, action: &str) -> anyhow::Result<String> {
    let request = match action {
        "copy-image" => HistoryReq::CopyImage { id },
        "copy-file" => HistoryReq::CopyFile { id },
        "show-folder" => HistoryReq::ShowInFolder { id },
        "open" => HistoryReq::OpenFile { id },
        "copy-path" => {
            let path = bg.capture_path(id)?;
            bg.host()
                .copy_text(&path)
                .map_err(|_| anyhow::anyhow!("The path could not be copied."))?;
            return Ok(action_done(action).to_owned());
        }
        _ => anyhow::bail!("Unknown action."),
    };
    bg.history_request(request)?;
    Ok(action_done(action).to_owned())
}

fn is_timed(kind: CaptureKindDto) -> bool {
    matches!(kind, CaptureKindDto::Video | CaptureKindDto::Gif)
}

fn set_actions(s: &HistoryState, item: &PreviewItem, can_play: bool, playing: bool) {
    let actions: Vec<PreviewAction> = actions_for(item, can_play, playing)
        .into_iter()
        .map(|(id, label, icon)| PreviewAction {
            id: id.into(),
            label: label.into(),
            icon: icon.into(),
        })
        .collect();
    s.set_preview_actions(ModelRc::new(VecModel::from(actions)));
}

fn kind_name(kind: CaptureKindDto) -> &'static str {
    match kind {
        CaptureKindDto::Video => "video",
        CaptureKindDto::Gif => "gif",
        _ => "image",
    }
}

thread_local! {
    static PLAYER: RefCell<Option<Box<dyn Playback>>> = const { RefCell::new(None) };
}

#[derive(Default)]
struct State {
    current: Option<i64>,
    generation: u64,
    notice: u64,
    session: u64,
}

fn stop_player() {
    let released = PLAYER.with(|slot| slot.borrow_mut().take());
    drop(released);
}

struct Latest {
    slot: Mutex<Option<PlayFrame>>,
    queued: AtomicBool,
}

#[derive(Clone)]
pub(crate) struct PreviewHandle {
    app: Weak<SnaplineWindow>,
    history: HistoryHandle,
    state: Arc<Mutex<State>>,
}

impl PreviewHandle {
    fn new(app: Weak<SnaplineWindow>, history: HistoryHandle) -> Self {
        Self {
            app,
            history,
            state: Arc::new(Mutex::new(State::default())),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub(crate) fn show(&self, backend: &Backend, id: i64) {
        let items = self.history.preview_items();
        let Some(position) = items.iter().position(|item| item.id == id) else {
            return;
        };
        self.present(backend, &items, position);
    }

    pub(crate) fn step(&self, backend: &Backend, delta: i32) {
        let Some(current) = self.lock().current else {
            return;
        };
        let items = self.history.preview_items();
        let Some(position) = items.iter().position(|item| item.id == current) else {
            self.close();
            return;
        };
        let target = position as i64 + i64::from(delta);
        if target < 0 || target >= items.len() as i64 {
            return;
        }
        self.present(backend, &items, target as usize);
    }

    pub(crate) fn close(&self) {
        {
            let mut state = self.lock();
            state.current = None;
            state.generation += 1;
            state.session += 1;
        }
        stop_player();
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let s = app.global::<HistoryState>();
        s.set_preview_open(false);
        s.set_preview_playing(false);
        s.set_preview_can_play(false);
        s.set_preview_image(slint::Image::default());
        s.set_preview_has_image(false);
        s.set_preview_loading(false);
        s.set_preview_error("".into());
        s.set_preview_notice("".into());
        s.set_preview_actions(ModelRc::new(VecModel::from(Vec::<PreviewAction>::new())));
    }

    pub(crate) fn act(&self, backend: &Backend, action: &str) {
        let Some(current) = self.lock().current else {
            return;
        };
        let items = self.history.preview_items();
        let Some(item) = items.iter().find(|item| item.id == current) else {
            return;
        };
        let can_play = backend.host().can_play();
        if !actions_for(item, can_play, false)
            .iter()
            .chain(actions_for(item, can_play, true).iter())
            .any(|(id, _, _)| *id == action)
        {
            return;
        }
        if action == "toggle-play" {
            self.toggle_play(backend);
            return;
        }
        if action == "trim" {
            self.close();
            if let Some(app) = self.app.upgrade() {
                app.global::<crate::ToolsState>()
                    .invoke_trim_open(current as i32);
            }
            return;
        }
        if action == "copy-link" {
            let outcome = backend
                .host()
                .copy_text(&item.link)
                .map(|()| action_done(action).to_owned())
                .map_err(|_| "The link could not be copied.".to_owned());
            self.notify(current, outcome);
            return;
        }
        if action == "open-link" {
            let outcome = backend
                .host()
                .open_url(&item.link)
                .map(|()| String::new())
                .map_err(|_| "The link could not be opened.".to_owned());
            self.notify(current, outcome);
            return;
        }
        let action = action.to_owned();
        let this = self.clone();
        spawn_bg(
            backend,
            move |bg| run_action(&bg, current, &action),
            move |_, outcome| this.notify(current, outcome.map_err(|error| format!("{error:#}"))),
        );
    }

    pub(crate) fn toggle_play(&self, backend: &Backend) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let s = app.global::<HistoryState>();
        if !s.get_preview_can_play() {
            return;
        }
        let Some(current) = self.lock().current else {
            return;
        };
        let items = self.history.preview_items();
        let Some(item) = items.iter().find(|item| item.id == current) else {
            return;
        };
        let playing = s.get_preview_playing();
        let existing = PLAYER.with(|slot| {
            slot.borrow().as_ref().map(|player| {
                player.set_paused(playing);
            })
        });
        if existing.is_some() {
            s.set_preview_playing(!playing);
            set_actions(&s, item, true, !playing);
            return;
        }
        let path = match backend.capture_path(current) {
            Ok(path) => path,
            Err(error) => {
                self.notify(current, Err(format!("{error:#}")));
                return;
            }
        };
        let session = {
            let mut state = self.lock();
            state.session += 1;
            state.session
        };
        let (frames, ended) = self.sinks(session);
        let animated = item.kind == CaptureKindDto::Gif;
        match backend
            .host()
            .open_playback(std::path::Path::new(&path), animated, frames, ended)
        {
            Ok(player) => {
                PLAYER.with(|slot| *slot.borrow_mut() = Some(player));
                s.set_preview_playing(true);
                set_actions(&s, item, true, true);
            }
            Err(error) => self.notify(current, Err(error)),
        }
    }

    fn sinks(&self, session: u64) -> (FrameSink, EndedSink) {
        let latest = Arc::new(Latest {
            slot: Mutex::new(None),
            queued: AtomicBool::new(false),
        });
        let state = self.state.clone();
        let weak = self.app.clone();
        let frames: FrameSink = Arc::new({
            let latest = latest.clone();
            let state = state.clone();
            let weak = weak.clone();
            move |frame| {
                match latest.slot.lock() {
                    Ok(mut slot) => *slot = Some(frame),
                    Err(poisoned) => *poisoned.into_inner() = Some(frame),
                }
                if latest.queued.swap(true, Ordering::AcqRel) {
                    return;
                }
                let (latest, state, weak) = (latest.clone(), state.clone(), weak.clone());
                let _ = slint::invoke_from_event_loop(move || {
                    latest.queued.store(false, Ordering::Release);
                    let frame = match latest.slot.lock() {
                        Ok(mut slot) => slot.take(),
                        Err(poisoned) => poisoned.into_inner().take(),
                    };
                    let current = match state.lock() {
                        Ok(state) => state.session,
                        Err(poisoned) => poisoned.into_inner().session,
                    };
                    let (Some(frame), Some(app)) = (frame, weak.upgrade()) else {
                        return;
                    };
                    if current != session {
                        return;
                    }
                    let Some(pixels) = frame_pixels(&frame) else {
                        return;
                    };
                    let s = app.global::<HistoryState>();
                    s.set_preview_image(slint::Image::from_rgba8(pixels));
                    s.set_preview_has_image(true);
                });
            }
        });
        let ended: EndedSink = Arc::new(move || {
            let state = state.clone();
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let current = match state.lock() {
                    Ok(state) => state.session,
                    Err(poisoned) => poisoned.into_inner().session,
                };
                if current != session {
                    return;
                }
                stop_player();
                if let Some(app) = weak.upgrade() {
                    let s = app.global::<HistoryState>();
                    s.set_preview_playing(false);
                    let actions = s.get_preview_actions();
                    let mut rebuilt = Vec::new();
                    for index in 0..actions.row_count() {
                        if let Some(mut action) = actions.row_data(index) {
                            if action.id == "toggle-play" {
                                action.label = "Play".into();
                                action.icon = "play".into();
                            }
                            rebuilt.push(action);
                        }
                    }
                    s.set_preview_actions(ModelRc::new(VecModel::from(rebuilt)));
                }
            });
        });
        (frames, ended)
    }

    fn notify(&self, id: i64, outcome: Result<String, String>) {
        let generation = {
            let mut state = self.lock();
            if state.current != Some(id) {
                return;
            }
            state.notice += 1;
            state.notice
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let text = outcome.unwrap_or_else(|text| text);
        app.global::<HistoryState>().set_preview_notice(text.into());
        let this = self.clone();
        slint::Timer::single_shot(std::time::Duration::from_secs(NOTICE_SECONDS), move || {
            if this.lock().notice == generation {
                if let Some(app) = this.app.upgrade() {
                    app.global::<HistoryState>().set_preview_notice("".into());
                }
            }
        });
    }

    fn present(&self, backend: &Backend, items: &[PreviewItem], position: usize) {
        let item = &items[position];
        let generation = {
            let mut state = self.lock();
            state.current = Some(item.id);
            state.generation += 1;
            state.session += 1;
            state.generation
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let s = app.global::<HistoryState>();
        s.set_preview_open(true);
        s.set_preview_id(item.id as i32);
        s.set_preview_name(item.name.clone().into());
        s.set_preview_info(item.info.clone().into());
        s.set_preview_kind(kind_name(item.kind).into());
        s.set_preview_position(format!("{} of {}", position + 1, items.len()).into());
        s.set_preview_has_prev(position > 0);
        s.set_preview_has_next(position + 1 < items.len());
        s.set_preview_image(slint::Image::default());
        s.set_preview_has_image(false);
        s.set_preview_notice("".into());
        stop_player();
        let can_play = backend.host().can_play();
        s.set_preview_playing(false);
        s.set_preview_can_play(can_play && !item.missing && is_timed(item.kind));
        set_actions(&s, item, can_play, false);
        if item.missing {
            s.set_preview_loading(false);
            s.set_preview_error("The file is missing from disk.".into());
            return;
        }
        s.set_preview_loading(true);
        s.set_preview_error("".into());
        let (id, kind) = (item.id, item.kind);
        let this = self.clone();
        spawn_bg(
            backend,
            move |bg| bg.preview_pixels(id, kind),
            move |_, result| this.loaded(id, generation, result),
        );
    }

    fn loaded(
        &self,
        id: i64,
        generation: u64,
        result: anyhow::Result<SharedPixelBuffer<Rgba8Pixel>>,
    ) {
        {
            let state = self.lock();
            if state.current != Some(id) || state.generation != generation {
                return;
            }
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let s = app.global::<HistoryState>();
        s.set_preview_loading(false);
        match result {
            Ok(pixels) => {
                s.set_preview_image(slint::Image::from_rgba8(pixels));
                s.set_preview_has_image(true);
                s.set_preview_error("".into());
            }
            Err(error) => {
                s.set_preview_has_image(false);
                s.set_preview_error(format!("{error:#}").into());
            }
        }
    }
}

pub(crate) fn wire(app: &SnaplineWindow, backend: Rc<Backend>, history: HistoryHandle) {
    let handle = PreviewHandle::new(app.as_weak(), history);
    let s = app.global::<HistoryState>();

    let (h, b) = (handle.clone(), backend.clone());
    s.on_preview(move |id| h.show(&b, i64::from(id)));

    let h = handle.clone();
    s.on_close_preview(move || h.close());

    let (h, b) = (handle.clone(), backend.clone());
    s.on_step_preview(move |delta| h.step(&b, delta));

    let (h, b) = (handle.clone(), backend.clone());
    s.on_preview_action(move |action| h.act(&b, action.as_str()));

    let (h, b) = (handle, backend);
    s.on_preview_toggle_play(move || h.toggle_play(&b));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::PlainHost;

    fn encoded(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        let written = image.write_to(&mut out, image::ImageFormat::Png);
        assert!(written.is_ok());
        out.into_inner()
    }

    #[test]
    fn small_images_keep_their_size() {
        let pixels = decode(&PlainHost, &encoded(40, 30));
        assert!(matches!(&pixels, Ok(p) if (p.width(), p.height()) == (40, 30)));
    }

    #[test]
    fn huge_images_are_scaled_to_the_edge_limit() {
        let pixels = decode(&PlainHost, &encoded(4000, 100));
        assert!(matches!(&pixels, Ok(p) if p.width() == MAX_EDGE && p.height() < 100));
    }

    #[test]
    fn broken_bytes_give_a_readable_error() {
        let result = decode(&PlainHost, b"not an image");
        assert!(
            matches!(&result, Err(e) if format!("{e:#}").starts_with("This image could not be decoded."))
        );
    }

    fn item(kind: CaptureKindDto) -> PreviewItem {
        PreviewItem {
            id: 1,
            kind,
            name: "a".into(),
            info: String::new(),
            missing: false,
            owned: true,
            link: String::new(),
        }
    }

    fn ids(item: &PreviewItem) -> Vec<&'static str> {
        actions_for(item, false, false)
            .iter()
            .map(|(id, _, _)| *id)
            .collect()
    }

    #[test]
    fn images_can_be_copied_as_image_and_as_file() {
        assert_eq!(
            ids(&item(CaptureKindDto::Image)),
            [
                "copy-image",
                "copy-file",
                "copy-path",
                "show-folder",
                "open"
            ]
        );
    }

    #[test]
    fn videos_get_no_image_copy_and_open_in_the_player() {
        let video = item(CaptureKindDto::Video);
        assert_eq!(
            ids(&video),
            ["copy-file", "trim", "copy-path", "show-folder", "open"]
        );
        let labels: Vec<_> = actions_for(&video, false, false)
            .iter()
            .map(|(_, label, _)| *label)
            .collect();
        assert_eq!(labels.last(), Some(&"Open in player"));
    }

    #[test]
    fn only_web_links_offer_open_in_browser() {
        let mut shared = item(CaptureKindDto::Image);
        shared.link = "ftp://example.test/a.png".into();
        assert!(ids(&shared).contains(&"copy-link"));
        assert!(!ids(&shared).contains(&"open-link"));
    }

    #[test]
    fn uploaded_captures_offer_the_link_and_borrowed_ones_no_file_copy() {
        let mut shared = item(CaptureKindDto::Gif);
        shared.link = "https://example.test/a.gif".into();
        shared.owned = false;
        assert_eq!(
            ids(&shared),
            [
                "copy-link",
                "open-link",
                "trim",
                "copy-path",
                "show-folder",
                "open"
            ]
        );
    }

    #[test]
    fn playable_captures_lead_with_a_play_or_pause_action() {
        let video = item(CaptureKindDto::Video);
        assert_eq!(ids(&video).first(), Some(&"copy-file"));
        let idle = actions_for(&video, true, false);
        assert_eq!(idle.first(), Some(&("toggle-play", "Play", "play")));
        let running = actions_for(&video, true, true);
        assert_eq!(running.first(), Some(&("toggle-play", "Pause", "pause")));
        let image = actions_for(&item(CaptureKindDto::Image), true, false);
        assert!(image.iter().all(|(id, _, _)| *id != "toggle-play"));
    }

    #[test]
    fn frames_with_the_wrong_buffer_size_are_dropped() {
        let good = PlayFrame {
            width: 2,
            height: 1,
            rgba: vec![0; 8],
        };
        assert!(matches!(frame_pixels(&good), Some(p) if p.width() == 2 && p.height() == 1));
        let short = PlayFrame {
            width: 2,
            height: 2,
            rgba: vec![0; 8],
        };
        assert!(frame_pixels(&short).is_none());
        let empty = PlayFrame {
            width: 0,
            height: 0,
            rgba: Vec::new(),
        };
        assert!(frame_pixels(&empty).is_none());
    }

    #[test]
    fn missing_files_offer_nothing() {
        let mut gone = item(CaptureKindDto::Image);
        gone.missing = true;
        assert!(actions_for(&gone, true, false).is_empty());
    }

    #[test]
    fn kinds_map_to_the_names_the_overlay_checks() {
        assert_eq!(kind_name(CaptureKindDto::Image), "image");
        assert_eq!(kind_name(CaptureKindDto::Video), "video");
        assert_eq!(kind_name(CaptureKindDto::Gif), "gif");
    }
}
