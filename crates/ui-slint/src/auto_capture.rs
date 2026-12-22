use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};
use snapline_services::capture::CaptureRequestKind;
use snapline_services::tools::auto_capture::{self, Options, Status};

use crate::backend::{spawn_bg, Backend};
use crate::{SnaplineWindow, ToolsState};

const LONGEST_INTERVAL: u64 = 86_400;

pub(crate) fn wire(app: &SnaplineWindow, backend: Rc<Backend>) {
    let state = app.global::<ToolsState>();
    show(&state, &auto_capture::status());

    let timer = Rc::new(Timer::default());
    let w = app.as_weak();
    timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        if state.get_active_panel() == "auto" {
            show(&state, &auto_capture::status());
        }
    });

    let w = app.as_weak();
    let b = backend.clone();
    state.on_auto_choose_region(move || {
        let w2 = w.clone();
        spawn_bg(
            &b,
            |_| auto_capture::choose_region().map_err(anyhow::Error::from),
            move |_, result| {
                let Some(app) = w2.upgrade() else {
                    return;
                };
                let state = app.global::<ToolsState>();
                match result {
                    Ok(true) => {
                        state.set_auto_error("".into());
                        state.set_auto_target("Last region".into());
                    }
                    Ok(false) => {}
                    Err(error) => state.set_auto_error(format!("{error:#}").into()),
                }
            },
        );
    });

    let w = app.as_weak();
    state.on_auto_start(move || {
        let _keep_alive = &timer;
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        let Some(interval) = interval(state.get_auto_interval().as_str()) else {
            state.set_auto_error("Enter a whole number of seconds, 1 or more.".into());
            return;
        };
        let options = Options {
            target: if state.get_auto_target() == "Last region" {
                CaptureRequestKind::LastRegion
            } else {
                CaptureRequestKind::FullScreen
            },
            interval,
            skip_unchanged: state.get_auto_skip_unchanged(),
        };
        match auto_capture::start(backend.services(), options) {
            Ok(()) => show(&state, &auto_capture::status()),
            Err(error) => state.set_auto_error(error.to_string().into()),
        }
    });

    let w = app.as_weak();
    state.on_auto_stop(move || {
        auto_capture::stop();
        if let Some(app) = w.upgrade() {
            show(&app.global::<ToolsState>(), &auto_capture::status());
        }
    });
}

fn interval(text: &str) -> Option<Duration> {
    text.trim()
        .parse::<u64>()
        .ok()
        .filter(|seconds| (1..=LONGEST_INTERVAL).contains(seconds))
        .map(Duration::from_secs)
}

fn show(state: &ToolsState, status: &Status) {
    state.set_auto_running(status.running);
    state.set_auto_error(status.error.clone().unwrap_or_default().into());
    let summary = if status.running || status.saved > 0 {
        format!(
            "{}: {} saved, {} unchanged.",
            if status.running { "Running" } else { "Stopped" },
            status.saved,
            status.skipped
        )
    } else {
        String::new()
    };
    state.set_auto_status(summary.into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_seconds_in_range_are_accepted() {
        assert_eq!(interval(" 5 "), Some(Duration::from_secs(5)));
        assert_eq!(interval("0"), None);
        assert_eq!(interval("1.5"), None);
        assert_eq!(interval("86401"), None);
    }
}
