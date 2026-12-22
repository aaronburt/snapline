use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use slint::{ComponentHandle, Weak};
use snapline_services::dto::history::HistoryReq;
use snapline_services::dto::tool::{
    ConvertFormatDto, ConvertPhaseDto, ConvertSource, ConvertedDto, ToolReq, ToolResp,
};

use crate::backend::{decode_rgba, rgba_to_slint, spawn_bg, Backend};
use crate::history::HistoryHandle;
use crate::tools::{display_filename, format_convert_status, refresh_history_choices};
use crate::{SnaplineWindow, ToolsState};

const POLL: Duration = Duration::from_millis(80);

type Frame = Option<(u32, u32, Vec<u8>)>;

#[derive(Default)]
struct State {
    loading: u64,
    job_id: Option<u64>,
    frames_busy: bool,
    frames_dirty: bool,
}

#[derive(Clone)]
struct Handle(Arc<Mutex<State>>);

impl Handle {
    fn lock(&self) -> MutexGuard<'_, State> {
        match self.0.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

pub(crate) fn time_text(tenths: i32) -> String {
    let tenths = tenths.max(0);
    let minutes = tenths / 600;
    let rest = tenths % 600;
    format!("{minutes}:{:02}.{}", rest / 10, rest % 10)
}

pub(crate) fn parse_time(text: &str) -> Option<i32> {
    let mut total = 0.0_f64;
    for part in text.trim().split(':') {
        let value: f64 = part.parse().ok()?;
        if !value.is_finite() || value < 0.0 {
            return None;
        }
        total = total * 60.0 + value;
    }
    let tenths = (total * 10.0).round();
    (tenths <= f64::from(i32::MAX)).then_some(tenths as i32)
}

fn millis(tenths: i32) -> u64 {
    u64::try_from(tenths.max(0)).unwrap_or(0) * 100
}

fn source_of(state: &ToolsState) -> Option<ConvertSource> {
    let capture_id = i64::from(state.get_trim_capture_id());
    if capture_id > 0 {
        return Some(ConvertSource::Capture { capture_id });
    }
    let path = state.get_trim_file_path().to_string();
    (!path.is_empty()).then_some(ConvertSource::File { path })
}

fn clear_result(state: &ToolsState) {
    state.set_trim_error("".into());
    state.set_trim_status("".into());
    state.set_trim_progress(-1.0);
    state.set_trim_done_capture_id(-1);
    state.set_trim_done_name("".into());
}

fn load(
    handle: &Handle,
    backend: &Backend,
    app: &Weak<SnaplineWindow>,
    capture_id: i32,
    path: String,
    label: String,
) {
    let Some(upgraded) = app.upgrade() else {
        return;
    };
    let state = upgraded.global::<ToolsState>();
    if state.get_trim_running() {
        return;
    }
    clear_result(&state);
    state.set_trim_capture_id(capture_id);
    state.set_trim_file_path(path.into());
    state.set_trim_source_label(label.into());
    state.set_trim_duration(0);
    state.set_trim_start_frame(slint::Image::default());
    state.set_trim_end_frame(slint::Image::default());
    let Some(source) = source_of(&state) else {
        return;
    };
    let generation = {
        let mut current = handle.lock();
        current.loading += 1;
        current.loading
    };
    let handle = handle.clone();
    let app = app.clone();
    spawn_bg(
        backend,
        move |bg| bg.tool_request(ToolReq::TrimProbe { source }),
        move |bg, result| {
            if handle.lock().loading != generation {
                return;
            }
            let Some(upgraded) = app.upgrade() else {
                return;
            };
            let state = upgraded.global::<ToolsState>();
            match result {
                Ok(ToolResp::TrimProbed { duration_ms }) => {
                    let tenths = i32::try_from(duration_ms / 100).unwrap_or(i32::MAX);
                    state.set_trim_duration(tenths.max(1));
                    state.set_trim_start(0);
                    state.set_trim_end(tenths.max(1));
                    state.set_trim_start_text(time_text(0).into());
                    state.set_trim_end_text(time_text(tenths.max(1)).into());
                    frames(&handle, &bg, &app);
                }
                Ok(_) => {}
                Err(error) => state.set_trim_error(format!("{error:#}").into()),
            }
        },
    );
}

fn frame(backend: &Backend, source: ConvertSource, at_ms: u64) -> Frame {
    let Ok(ToolResp::TrimFrame { path }) =
        backend.tool_request(ToolReq::TrimFrame { source, at_ms })
    else {
        return None;
    };
    let path = PathBuf::from(path);
    let decoded = std::fs::read(&path)
        .ok()
        .and_then(|bytes| decode_rgba(&bytes));
    let _ = std::fs::remove_file(path);
    decoded
}

fn frames(handle: &Handle, backend: &Backend, app: &Weak<SnaplineWindow>) {
    let Some(upgraded) = app.upgrade() else {
        return;
    };
    let state = upgraded.global::<ToolsState>();
    let Some(source) = source_of(&state) else {
        return;
    };
    {
        let mut current = handle.lock();
        if current.frames_busy {
            current.frames_dirty = true;
            return;
        }
        current.frames_busy = true;
        current.frames_dirty = false;
    }
    let start = millis(state.get_trim_start());
    let last = millis(state.get_trim_duration()).saturating_sub(200);
    let end = millis(state.get_trim_end()).min(last);
    let handle = handle.clone();
    let app = app.clone();
    spawn_bg(
        backend,
        move |bg| {
            let first = frame(&bg, source.clone(), start.min(last));
            Ok::<_, anyhow::Error>((first, frame(&bg, source, end)))
        },
        move |bg, result| {
            let rerun = {
                let mut current = handle.lock();
                current.frames_busy = false;
                current.frames_dirty
            };
            if rerun {
                frames(&handle, &bg, &app);
                return;
            }
            let (Some(upgraded), Ok((first, second))) = (app.upgrade(), result) else {
                return;
            };
            let state = upgraded.global::<ToolsState>();
            if let Some((width, height, rgba)) = first {
                state.set_trim_start_frame(rgba_to_slint(width, height, &rgba));
            }
            if let Some((width, height, rgba)) = second {
                state.set_trim_end_frame(rgba_to_slint(width, height, &rgba));
            }
        },
    );
}

fn run(
    backend: &Backend,
    app: &Weak<SnaplineWindow>,
    handle: &Handle,
    source: ConvertSource,
    format: ConvertFormatDto,
) -> anyhow::Result<ConvertedDto> {
    let ToolResp::ConvertStarted { job_id } =
        backend.tool_request(ToolReq::ConvertStart { source, format })?
    else {
        anyhow::bail!("The trim could not be started.");
    };
    handle.lock().job_id = Some(job_id);
    loop {
        let ToolResp::ConvertProgressed { progress, .. } =
            backend.tool_request(ToolReq::ConvertProgress { job_id })?
        else {
            anyhow::bail!("The trim could not be followed.");
        };
        match progress.phase {
            ConvertPhaseDto::Converting | ConvertPhaseDto::Saving => {
                let (bar, _) = format_convert_status(&progress);
                let app = app.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = app.upgrade() {
                        let state = app.global::<ToolsState>();
                        if state.get_trim_running() {
                            state.set_trim_progress(bar);
                        }
                    }
                });
                thread::sleep(POLL);
            }
            ConvertPhaseDto::Done | ConvertPhaseDto::Failed | ConvertPhaseDto::Cancelled => break,
        }
    }
    match backend.tool_request(ToolReq::ConvertResult { job_id })? {
        ToolResp::Converted { converted } => Ok(converted),
        _ => anyhow::bail!("The trimmed video could not be found."),
    }
}

pub(crate) fn wire(app: &SnaplineWindow, backend: Rc<Backend>, history: HistoryHandle) {
    let handle = Handle(Arc::new(Mutex::new(State::default())));
    let state = app.global::<ToolsState>();

    let (h, b, w) = (handle.clone(), backend.clone(), app.as_weak());
    state.on_trim_pick_file(move || {
        let (h, app) = (h.clone(), w.clone());
        spawn_bg(
            &b,
            |bg| bg.tool_request(ToolReq::ConvertPickFile),
            move |bg, result| match result {
                Ok(ToolResp::ConvertFilePicked { path: Some(path) }) => {
                    let label = display_filename(&path);
                    load(&h, &bg, &app, -1, path, label);
                }
                Ok(_) => {}
                Err(error) => {
                    if let Some(app) = app.upgrade() {
                        app.global::<ToolsState>()
                            .set_trim_error(format!("{error:#}").into());
                    }
                }
            },
        );
    });

    let (h, b, w) = (handle.clone(), backend.clone(), app.as_weak());
    state.on_trim_choose_history(move |id, name| {
        load(&h, &b, &w, id, String::new(), name.to_string());
    });

    let (h, b, w) = (handle.clone(), backend.clone(), app.as_weak());
    state.on_trim_open(move |id| {
        let Some(app) = w.upgrade() else {
            return;
        };
        app.set_page(6);
        let state = app.global::<ToolsState>();
        state.set_active_panel("trim".into());
        refresh_history_choices(&w, &b);
        let (h, app) = (h.clone(), w.clone());
        spawn_bg(
            &b,
            move |bg| bg.capture_path(i64::from(id)),
            move |bg, result| {
                let label = result
                    .map(|path| display_filename(&path))
                    .unwrap_or_else(|_| "Recording".to_owned());
                load(&h, &bg, &app, id, String::new(), label);
            },
        );
    });

    let (h, b, w) = (handle.clone(), backend.clone(), app.as_weak());
    state.on_trim_slid(move |moved_start| {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        let (mut start, mut end) = (state.get_trim_start(), state.get_trim_end());
        if start >= end {
            if moved_start {
                end = (start + 1).min(state.get_trim_duration());
                start = end - 1;
            } else {
                start = (end - 1).max(0);
                end = start + 1;
            }
            state.set_trim_start(start);
            state.set_trim_end(end);
        }
        state.set_trim_start_text(time_text(start).into());
        state.set_trim_end_text(time_text(end).into());
        frames(&h, &b, &w);
    });

    let (h, b, w) = (handle.clone(), backend.clone(), app.as_weak());
    state.on_trim_typed(move |is_start, text| {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        let Some(value) = parse_time(&text) else {
            return;
        };
        let value = value.min(state.get_trim_duration());
        if is_start {
            state.set_trim_start(value);
        } else {
            state.set_trim_end(value);
        }
        frames(&h, &b, &w);
    });

    let (h, b, w, hist) = (
        handle.clone(),
        backend.clone(),
        app.as_weak(),
        history.clone(),
    );
    state.on_trim_start_job(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        if state.get_trim_running() {
            return;
        }
        let Some(source) = source_of(&state) else {
            return;
        };
        let format = ConvertFormatDto::Trim {
            start_ms: millis(state.get_trim_start()),
            end_ms: millis(state.get_trim_end()),
            exact: state.get_trim_mode() == "Exact",
        };
        clear_result(&state);
        state.set_trim_running(true);
        state.set_trim_status("Trimming…".into());
        h.lock().job_id = None;
        let (handle, app, progress_app, history) = (h.clone(), w.clone(), w.clone(), hist.clone());
        let job = h.clone();
        spawn_bg(
            &b,
            move |bg| run(&bg, &progress_app, &job, source, format),
            move |bg, result| {
                handle.lock().job_id = None;
                let Some(upgraded) = app.upgrade() else {
                    return;
                };
                let state = upgraded.global::<ToolsState>();
                state.set_trim_running(false);
                state.set_trim_progress(-1.0);
                state.set_trim_status("".into());
                match result {
                    Ok(converted) => {
                        state.set_trim_done_capture_id(converted.capture_id as i32);
                        state.set_trim_done_name(converted.name.into());
                        history.refresh_keep(&bg);
                        refresh_history_choices(&app, &bg);
                        crate::update_history_count(&app, &bg);
                    }
                    Err(error) => state.set_trim_error(format!("{error:#}").into()),
                }
            },
        );
    });

    let (h, b) = (handle.clone(), backend.clone());
    state.on_trim_cancel(move || {
        let Some(job_id) = h.lock().job_id else {
            return;
        };
        spawn_bg(
            &b,
            move |bg| bg.tool_request(ToolReq::ConvertCancel { job_id }),
            |_, _| {},
        );
    });

    let (b, w) = (backend.clone(), app.as_weak());
    state.on_trim_open_result(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let id = i64::from(app.global::<ToolsState>().get_trim_done_capture_id());
        if id <= 0 {
            return;
        }
        let w = w.clone();
        spawn_bg(
            &b,
            move |bg| bg.history_request(HistoryReq::OpenFile { id }),
            move |_, result| {
                if let (Err(error), Some(app)) = (result, w.upgrade()) {
                    app.global::<ToolsState>()
                        .set_trim_error(format!("{error:#}").into());
                }
            },
        );
    });

    let (b, w, hist) = (backend, app.as_weak(), history);
    state.on_trim_show_in_history(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let id = app.global::<ToolsState>().get_trim_done_capture_id();
        if id <= 0 {
            return;
        }
        app.set_page(3);
        hist.select_exclusive(&b, i64::from(id));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_show_minutes_seconds_and_tenths() {
        assert_eq!(time_text(0), "0:00.0");
        assert_eq!(time_text(625), "1:02.5");
    }

    #[test]
    fn typed_times_accept_seconds_or_minutes_and_seconds() {
        assert_eq!(parse_time("62.5"), Some(625));
        assert_eq!(parse_time("1:02.5"), Some(625));
        assert_eq!(parse_time("1:"), None);
        assert_eq!(parse_time("-1"), None);
    }
}
