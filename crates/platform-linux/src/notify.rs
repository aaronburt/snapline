use std::sync::Arc;

use notify_rust::{Hint, Notification, Timeout};
use snapline_core::ports::{Notice, NoticeButton, NoticeButtonTarget, Notifier, RichNotice};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Activation {
    Open(String),
    CopyImage(i64),
    OpenCapture(i64),
}

pub type ActivationHandler = Arc<dyn Fn(Activation) + Send + Sync>;

#[derive(Clone)]
pub struct DesktopNotifier {
    handler: ActivationHandler,
}

impl DesktopNotifier {
    pub fn new(handler: ActivationHandler) -> Self {
        Self { handler }
    }

    fn show(&self, title: &str, body: &str, image: Option<&std::path::Path>, actions: Actions) {
        let mut notification = Notification::new();
        notification
            .appname("SnapLine")
            .summary(title)
            .body(body)
            .icon("snapline")
            .hint(Hint::DesktopEntry("snapline".to_owned()))
            .timeout(Timeout::Milliseconds(8000));
        if let Some(image) = image {
            notification.image_path(&image.to_string_lossy());
        }
        for (id, label) in &actions.buttons {
            notification.action(id, label);
        }
        if actions.default.is_some() {
            notification.action("default", "Open");
        }
        let handle = match notification.show() {
            Ok(handle) => handle,
            Err(error) => {
                tracing::warn!(%error, "the notification could not be shown");
                return;
            }
        };
        if actions.is_empty() {
            return;
        }
        let handler = self.handler.clone();
        let spawned = std::thread::Builder::new()
            .name("snapline-notification".to_owned())
            .spawn(move || {
                handle.wait_for_action(|chosen| {
                    if let Some(activation) = actions.resolve(chosen) {
                        handler(activation);
                    }
                });
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "the notification actions could not be watched");
        }
    }
}

#[derive(Debug, Default, Clone)]
struct Actions {
    default: Option<Activation>,
    buttons: Vec<(String, String)>,
    by_id: Vec<(String, Activation)>,
}

impl Actions {
    fn is_empty(&self) -> bool {
        self.default.is_none() && self.buttons.is_empty()
    }

    fn resolve(&self, chosen: &str) -> Option<Activation> {
        if chosen == "default" {
            return self.default.clone();
        }
        self.by_id
            .iter()
            .find(|(id, _)| id == chosen)
            .map(|(_, activation)| activation.clone())
    }

    fn with_button(mut self, button: &NoticeButton, index: usize) -> Self {
        let activation = match &button.target {
            NoticeButtonTarget::Open(target) => Activation::Open(target.clone()),
            NoticeButtonTarget::CopyImage(id) => Activation::CopyImage(*id),
        };
        let id = format!("button-{index}");
        self.buttons.push((id.clone(), button.label.clone()));
        self.by_id.push((id, activation));
        self
    }
}

impl Notifier for DesktopNotifier {
    fn toast(&self, notice: Notice) {
        let actions = Actions {
            default: notice.capture_id.map(Activation::OpenCapture),
            ..Actions::default()
        };
        self.show(&notice.title, &notice.body, None, actions);
    }

    fn toast_open(&self, notice: Notice, target: String) {
        let actions = Actions {
            default: Some(Activation::Open(target)),
            ..Actions::default()
        };
        self.show(&notice.title, &notice.body, None, actions);
    }

    fn toast_rich(&self, notice: RichNotice) {
        let mut actions = Actions {
            default: notice.open.clone().map(Activation::Open),
            ..Actions::default()
        };
        for (index, button) in notice.buttons.iter().enumerate() {
            actions = actions.with_button(button, index);
        }
        self.show(
            &notice.title,
            &notice.lines.join("\n"),
            notice.image.as_deref(),
            actions,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_resolve_to_their_activation() {
        let actions = Actions::default()
            .with_button(
                &NoticeButton::open("Open folder", "file:///tmp".to_owned()),
                0,
            )
            .with_button(
                &NoticeButton {
                    label: "Copy image".to_owned(),
                    target: NoticeButtonTarget::CopyImage(7),
                },
                1,
            );
        assert_eq!(
            actions.resolve("button-0"),
            Some(Activation::Open("file:///tmp".to_owned()))
        );
        assert_eq!(actions.resolve("button-1"), Some(Activation::CopyImage(7)));
        assert_eq!(actions.resolve("default"), None);
        assert_eq!(actions.resolve("unknown"), None);
    }

    #[test]
    fn a_plain_notice_has_no_actions() {
        assert!(Actions::default().is_empty());
        let clickable = Actions {
            default: Some(Activation::OpenCapture(3)),
            ..Actions::default()
        };
        assert!(!clickable.is_empty());
        assert_eq!(
            clickable.resolve("default"),
            Some(Activation::OpenCapture(3))
        );
    }
}
