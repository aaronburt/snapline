use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, PoisonError};

use slint::{CloseRequestResponse, ComponentHandle, ModelRc, SharedString, VecModel};
use snapline_upload::custom::syntax::Prompter;

use crate::generated::{PromptWindow, Tokens};

thread_local! {
    static ON_UI_THREAD: Cell<bool> = const { Cell::new(false) };
    static OPEN: RefCell<HashMap<u64, PromptWindow>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

pub(crate) fn mark_ui_thread() {
    ON_UI_THREAD.with(|flag| flag.set(true));
}

#[derive(Debug)]
pub struct UiPrompter {
    is_light: fn() -> bool,
    one_at_a_time: Mutex<()>,
}

enum Ask {
    Select(Vec<String>),
    Input { title: String, default: String },
}

impl UiPrompter {
    pub fn new(is_light: fn() -> bool) -> Self {
        Self {
            is_light,
            one_at_a_time: Mutex::new(()),
        }
    }

    fn ask(&self, ask: Ask) -> Option<String> {
        if ON_UI_THREAD.with(Cell::get) {
            return None;
        }
        let _turn = self
            .one_at_a_time
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let light = (self.is_light)();
        let (answer, wait) = mpsc::channel();
        slint::invoke_from_event_loop(move || open_question(ask, light, answer)).ok()?;
        wait.recv().ok().flatten()
    }
}

impl Prompter for UiPrompter {
    fn select(&self, values: &[String]) -> Option<String> {
        self.ask(Ask::Select(values.to_vec()))
    }

    fn input(&self, title: &str, default: &str) -> Option<String> {
        self.ask(Ask::Input {
            title: title.to_owned(),
            default: default.to_owned(),
        })
    }

    fn output(&self, title: &str, text: &str) {
        let title = title.to_owned();
        let text = text.to_owned();
        let light = (self.is_light)();
        let shown = slint::invoke_from_event_loop(move || {
            let Some((id, window)) = create(light) else {
                return;
            };
            window.set_kind("output".into());
            window.set_heading(title.into());
            window.set_value(text.into());
            window.on_dismissed(move || close(id));
            window.window().on_close_requested(move || {
                close(id);
                CloseRequestResponse::HideWindow
            });
            show(id, window);
        });
        if let Err(error) = shown {
            tracing::warn!(%error, "the uploader's output could not be shown");
        }
    }
}

fn open_question(ask: Ask, light: bool, answer: Sender<Option<String>>) {
    let Some((id, window)) = create(light) else {
        let _ = answer.send(None);
        return;
    };
    match ask {
        Ask::Select(values) => {
            window.set_kind("select".into());
            window.set_heading("Choose a value for this upload".into());
            window.set_choices(ModelRc::new(VecModel::from(
                values
                    .into_iter()
                    .map(SharedString::from)
                    .collect::<Vec<_>>(),
            )));
        }
        Ask::Input { title, default } => {
            window.set_kind("input".into());
            window.set_heading(title.into());
            window.set_value(default.into());
        }
    }
    let reply = move |value: Option<String>| {
        let _ = answer.send(value);
        close(id);
    };
    let picked = reply.clone();
    window.on_picked(move |value| picked(Some(value.to_string())));
    let accepted = reply.clone();
    let weak = window.as_weak();
    window.on_accepted(move || accepted(weak.upgrade().map(|w| w.get_value().to_string())));
    let dismissed = reply.clone();
    window.on_dismissed(move || dismissed(None));
    window.window().on_close_requested(move || {
        reply(None);
        CloseRequestResponse::HideWindow
    });
    show(id, window);
}

fn create(light: bool) -> Option<(u64, PromptWindow)> {
    let window = match PromptWindow::new() {
        Ok(window) => window,
        Err(error) => {
            tracing::error!(%error, "the uploader prompt could not be created");
            return None;
        }
    };
    window.global::<Tokens>().set_light(light);
    let id = NEXT.with(|next| {
        next.set(next.get() + 1);
        next.get()
    });
    Some((id, window))
}

fn show(id: u64, window: PromptWindow) {
    if let Err(error) = window.show() {
        tracing::error!(%error, "the uploader prompt could not be shown");
        return;
    }
    OPEN.with(|open| open.borrow_mut().insert(id, window));
}

fn close(id: u64) {
    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
        let window = OPEN.with(|open| open.borrow_mut().remove(&id));
        if let Some(window) = window {
            let _ = window.hide();
        }
    });
}
