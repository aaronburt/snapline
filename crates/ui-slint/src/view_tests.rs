use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::nav::Nav;
use crate::{
    HistoryCellData, HistoryRowData, HistoryState, PreviewAction, SnaplineWindow, ToolsState,
    WorkflowsState,
};

type Seen = Rc<RefCell<BTreeMap<i32, bool>>>;

fn cell(id: i32, index: i32) -> HistoryCellData {
    HistoryCellData {
        id,
        name: format!("capture {id}").into(),
        meta: "".into(),
        excerpt: Default::default(),
        tag: "PNG".into(),
        thumb: Default::default(),
        has_thumb: false,
        selected: false,
        index,
        day: "Today".into(),
        duration: "".into(),
        badge: "".into(),
        badge_tone: "local".into(),
        type_label: "Image".into(),
        captured: "".into(),
        size: "".into(),
        timed: "".into(),
        progress: -1.0,
        show_progress: false,
        cancellable: false,
    }
}

fn settle() {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(100));
}

fn window(seen: &Seen) -> Option<SnaplineWindow> {
    let app = SnaplineWindow::new().ok()?;
    app.set_page(3);
    app.window().set_size(slint::PhysicalSize::new(1100, 700));
    let sink = seen.clone();
    app.global::<HistoryState>().on_thumb_view(move |id, on| {
        sink.borrow_mut().insert(id, on);
    });
    Some(app)
}

fn in_view(seen: &Seen) -> Vec<i32> {
    seen.borrow()
        .iter()
        .filter(|(_, on)| **on)
        .map(|(id, _)| *id)
        .collect()
}

#[test]
fn cells_report_only_what_is_near_the_viewport() {
    i_slint_backend_testing::init_integration_test_with_mock_time();
    grid_cells_report_only_what_is_near_the_viewport();
    list_rows_report_only_what_is_near_the_viewport();
    preview_overlay_answers_the_keyboard();
    back_closes_what_is_on_top_before_changing_page();
}

fn grid_cells_report_only_what_is_near_the_viewport() {
    let seen = Seen::default();
    let app = window(&seen);
    assert!(app.is_some());
    let Some(app) = app else { return };
    let s = app.global::<HistoryState>();
    let mut days = Vec::new();
    let mut all = Vec::new();
    let mut id = 0;
    for _ in 0..3 {
        let mut cells = Vec::new();
        for index in 0..40 {
            id += 1;
            cells.push(cell(id, index));
            all.push(cell(id, index));
        }
        days.push(HistoryRowData {
            label: "Today".into(),
            count: "40".into(),
            size: 40,
            cells: ModelRc::new(VecModel::from(cells)),
        });
    }
    s.set_loaded(true);
    s.set_grid_view(true);
    s.set_rows(ModelRc::new(VecModel::from(days)));
    s.set_cells(ModelRc::new(VecModel::from(all)));
    assert!(app.show().is_ok());
    settle();
    let first = in_view(&seen);
    assert!(first.contains(&1));
    assert!(!first.contains(&60));
    assert!(first.len() < 40);

    app.set_scroll_y(1500.0);
    settle();
    let scrolled = in_view(&seen);
    assert!(!scrolled.contains(&1));
    assert!(scrolled.iter().any(|id| *id > 12));

    app.set_scroll_y(0.0);
    settle();
    assert_eq!(in_view(&seen), first);
}

fn list_rows_report_only_what_is_near_the_viewport() {
    let seen = Seen::default();
    let app = window(&seen);
    assert!(app.is_some());
    let Some(app) = app else { return };
    let s = app.global::<HistoryState>();
    let all: Vec<_> = (1..=100).map(|id| cell(id, id - 1)).collect();
    s.set_loaded(true);
    s.set_grid_view(false);
    s.set_cells(ModelRc::new(VecModel::from(all)));
    assert!(app.show().is_ok());
    settle();
    let first = in_view(&seen);
    assert!(first.contains(&1));
    assert!(!first.contains(&50));

    app.set_scroll_y(2000.0);
    settle();
    let scrolled = in_view(&seen);
    assert!(!scrolled.contains(&1));
    assert!(scrolled.contains(&30));
    assert!(!scrolled.contains(&80));
}

fn press(app: &SnaplineWindow, key: slint::platform::Key) {
    let text: slint::SharedString = key.into();
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
    app.window()
        .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
    settle();
}

fn preview_overlay_answers_the_keyboard() {
    let seen = Seen::default();
    let app = window(&seen);
    assert!(app.is_some());
    let Some(app) = app else { return };
    let s = app.global::<HistoryState>();
    let steps = Rc::new(RefCell::new(Vec::<i32>::new()));
    let closed = Rc::new(RefCell::new(0));
    let sink = steps.clone();
    s.on_step_preview(move |delta| sink.borrow_mut().push(delta));
    let counter = closed.clone();
    s.on_close_preview(move || *counter.borrow_mut() += 1);
    s.set_preview_name("shot.png".into());
    s.set_preview_kind("image".into());
    s.set_preview_has_prev(false);
    s.set_preview_has_next(true);
    s.set_preview_open(true);
    assert!(app.show().is_ok());
    settle();
    press(&app, slint::platform::Key::LeftArrow);
    press(&app, slint::platform::Key::RightArrow);
    assert_eq!(*steps.borrow(), vec![1]);
    press(&app, slint::platform::Key::Escape);
    assert_eq!(*closed.borrow(), 1);
}

fn back_closes_what_is_on_top_before_changing_page() {
    let seen = Seen::default();
    let app = window(&seen);
    assert!(app.is_some());
    let Some(app) = app else { return };
    assert!(app.show().is_ok());
    settle();
    let nav = Nav::install(&app);
    let back = || {
        nav.back(&app);
        settle();
    };
    let go = |page| {
        app.set_page(page);
        settle();
    };
    let weak = app.as_weak();
    app.global::<ToolsState>().on_close_panel(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<ToolsState>().set_active_panel("".into());
        }
    });
    let weak = app.as_weak();
    app.global::<HistoryState>().on_close_preview(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<HistoryState>().set_preview_open(false);
        }
    });

    go(6);
    app.global::<ToolsState>().set_active_panel("qr".into());
    go(3);
    let s = app.global::<HistoryState>();
    s.set_preview_actions(ModelRc::new(VecModel::from(vec![PreviewAction {
        id: "open".into(),
        label: "Open".into(),
        icon: "open".into(),
    }])));
    s.set_preview_open(true);
    settle();
    right_click(&app, 400.0, 300.0);
    assert_eq!(open_popups(&app), 1);

    back();
    assert_eq!(open_popups(&app), 0);
    assert!(s.get_preview_open());
    back();
    assert!(!s.get_preview_open());
    assert_eq!(app.get_page(), 3);
    back();
    assert_eq!(app.get_page(), 6);
    back();
    assert_eq!(app.get_page(), 6);
    assert_eq!(app.global::<ToolsState>().get_active_panel(), "");
    back();
    assert_eq!(app.get_page(), 3);
    back();
    assert_eq!(app.get_page(), 3);
    nav.forward(&app);
    settle();
    assert_eq!(app.get_page(), 6);

    let workflows = app.global::<WorkflowsState>();
    let dirty = Rc::new(Cell::new(true));
    let sink = dirty.clone();
    workflows.on_has_unsaved_edits(move || sink.get());
    let weak = app.as_weak();
    workflows.on_back(move || {
        if let Some(app) = weak.upgrade() {
            app.global::<WorkflowsState>().set_editing(false);
        }
    });
    go(4);
    workflows.set_editing(true);
    back();
    assert!(workflows.get_editing());
    assert_eq!(app.get_page(), 4);
    dirty.set(false);
    back();
    assert!(!workflows.get_editing());
    assert_eq!(app.get_page(), 4);
}

fn open_popups(app: &SnaplineWindow) -> usize {
    i_slint_core::window::WindowInner::from_pub(app.window())
        .active_popups()
        .len()
}

fn right_click(app: &SnaplineWindow, x: f32, y: f32) {
    let position = slint::LogicalPosition::new(x, y);
    let button = slint::platform::PointerEventButton::Right;
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerPressed { position, button });
    app.window()
        .dispatch_event(slint::platform::WindowEvent::PointerReleased { position, button });
    settle();
}
