use std::cell::RefCell;
use std::rc::Rc;

use i_slint_core::window::WindowInner;
use slint::ComponentHandle;

use crate::{HistoryState, SnaplineWindow};

#[derive(Default)]
struct Pages {
    current: i32,
    back: Vec<i32>,
    forward: Vec<i32>,
}

#[derive(Clone)]
pub(crate) struct Nav(Rc<RefCell<Pages>>);

impl Nav {
    pub(crate) fn install(app: &SnaplineWindow) -> Self {
        let pages = Rc::new(RefCell::new(Pages {
            current: app.get_page(),
            ..Pages::default()
        }));
        let sink = pages.clone();
        app.on_page_visited(move |page| {
            let mut pages = sink.borrow_mut();
            if page != pages.current {
                let left = std::mem::replace(&mut pages.current, page);
                pages.back.push(left);
                pages.forward.clear();
            }
        });
        Self(pages)
    }

    pub(crate) fn back(&self, app: &SnaplineWindow) {
        let window = WindowInner::from_pub(app.window());
        if !window.active_popups().is_empty() {
            window.close_top_popup();
            return;
        }
        if app.invoke_close_top_layer() {
            return;
        }
        let page = {
            let mut pages = self.0.borrow_mut();
            let Some(page) = pages.back.pop() else { return };
            let left = std::mem::replace(&mut pages.current, page);
            pages.forward.push(left);
            page
        };
        app.set_page(page);
    }

    pub(crate) fn forward(&self, app: &SnaplineWindow) {
        let window = WindowInner::from_pub(app.window());
        if !window.active_popups().is_empty() || app.global::<HistoryState>().get_preview_open() {
            return;
        }
        let page = {
            let mut pages = self.0.borrow_mut();
            let Some(page) = pages.forward.pop() else {
                return;
            };
            let left = std::mem::replace(&mut pages.current, page);
            pages.back.push(left);
            page
        };
        app.set_page(page);
    }
}
