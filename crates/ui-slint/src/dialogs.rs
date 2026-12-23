use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::host::Host;
use crate::{LinkWindow, TaskItem, TaskPickerWindow, Tokens};

thread_local! {
    static PICKER: RefCell<Option<TaskPickerWindow>> = const { RefCell::new(None) };
    static LINK: RefCell<Option<LinkWindow>> = const { RefCell::new(None) };
}

pub(crate) type Picked = Result<Option<Vec<usize>>, String>;

fn close_picker() {
    slint::Timer::single_shot(Duration::ZERO, || {
        PICKER.with(|slot| {
            if let Some(window) = slot.borrow_mut().take() {
                let _ = window.hide();
            }
        });
    });
}

fn close_link() {
    slint::Timer::single_shot(Duration::ZERO, || {
        LINK.with(|slot| {
            if let Some(window) = slot.borrow_mut().take() {
                let _ = window.hide();
            }
        });
    });
}

pub(crate) fn pick_tasks(tasks: Vec<(String, bool)>, light: bool, reply: Sender<Picked>) {
    let window = match TaskPickerWindow::new() {
        Ok(window) => window,
        Err(error) => {
            let _ = reply.send(Err(error.to_string()));
            return;
        }
    };
    window.global::<Tokens>().set_light(light);
    let items: Vec<TaskItem> = tasks
        .into_iter()
        .map(|(label, checked)| TaskItem {
            label: label.into(),
            checked,
        })
        .collect();
    let model = Rc::new(VecModel::from(items));
    window.set_tasks(ModelRc::from(model.clone()));
    let rows = model.clone();
    window.on_toggle(move |index| {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        if let Some(mut item) = rows.row_data(index) {
            item.checked = !item.checked;
            rows.set_row_data(index, item);
        }
    });
    let accepted = reply.clone();
    window.on_confirm(move || {
        let picked = model
            .iter()
            .enumerate()
            .filter(|(_, item)| item.checked)
            .map(|(index, _)| index)
            .collect();
        let _ = accepted.send(Ok(Some(picked)));
        close_picker();
    });
    let dismissed = reply.clone();
    window.on_dismiss(move || {
        let _ = dismissed.send(Ok(None));
        close_picker();
    });
    let closed = reply.clone();
    window.window().on_close_requested(move || {
        let _ = closed.send(Ok(None));
        close_picker();
        slint::CloseRequestResponse::HideWindow
    });
    if let Err(error) = window.show() {
        let _ = reply.send(Err(error.to_string()));
        return;
    }
    PICKER.with(|slot| *slot.borrow_mut() = Some(window));
}

pub(crate) fn show_link(
    link: String,
    copies: Vec<(String, String)>,
    host: Arc<dyn Host>,
) -> Result<(), slint::PlatformError> {
    let window = LinkWindow::new()?;
    window.global::<Tokens>().set_light(host.is_light());
    window.set_link(link.as_str().into());
    let labels: Vec<SharedString> = copies
        .iter()
        .map(|(label, _)| label.as_str().into())
        .collect();
    window.set_copies(ModelRc::new(VecModel::from(labels)));
    let copier = host.clone();
    window.on_copy(move |index| {
        let text = usize::try_from(index)
            .ok()
            .and_then(|index| copies.get(index));
        if let Some((_, text)) = text {
            if let Err(error) = copier.copy_text(text) {
                copier.report_error("Copy failed", &error);
            }
        }
    });
    window.on_open(move || {
        if let Err(error) = host.open_url(&link) {
            host.report_error("The link could not be opened", &error);
        }
    });
    window.on_dismiss(close_link);
    window.window().on_close_requested(|| {
        close_link();
        slint::CloseRequestResponse::HideWindow
    });
    window.show()?;
    LINK.with(|slot| *slot.borrow_mut() = Some(window));
    Ok(())
}
