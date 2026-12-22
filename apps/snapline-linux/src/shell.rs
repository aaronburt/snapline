use std::sync::{Arc, OnceLock};

use snapline_core::ports::Notice;
use snapline_services::{AppEvent, Services};
use snapline_ui::UiHandle;

use crate::host::LinuxHost;

#[derive(Clone)]
pub struct Shell(Arc<Inner>);

struct Inner {
    services: OnceLock<Services>,
    ui: OnceLock<Option<UiHandle>>,
}

impl Shell {
    pub fn new() -> Self {
        Self(Arc::new(Inner {
            services: OnceLock::new(),
            ui: OnceLock::new(),
        }))
    }

    pub fn set_services(&self, services: Services) {
        let _ = self.0.services.set(services);
    }

    pub fn services(&self) -> Option<Services> {
        self.0.services.get().cloned()
    }

    pub fn ui(&self) -> Option<UiHandle> {
        self.0
            .ui
            .get_or_init(|| {
                let services = self.services()?;
                let host = Arc::new(LinuxHost::new(services.clone()));
                match snapline_ui::runner::start(services, host) {
                    Ok(handle) => Some(handle),
                    Err(error) => {
                        tracing::error!(%error, "the SnapLine window could not start");
                        None
                    }
                }
            })
            .clone()
    }

    pub fn ensure_started(&self) -> bool {
        self.ui().is_some()
    }

    pub fn open_main(&self, route: &str) {
        let Some(ui) = self.ui() else {
            self.report("SnapLine could not open its window.");
            return;
        };
        let shell = self.clone();
        ui.open(
            route,
            Arc::new(move |_route: &str| {
                tracing::error!("the SnapLine window could not be shown");
                shell.report("SnapLine could not open its window.");
            }),
        );
    }

    pub fn emit(&self, event: &AppEvent) {
        if let Some(Some(ui)) = self.0.ui.get() {
            ui.emit_event(event);
        }
    }

    fn report(&self, message: &str) {
        if let Some(notifier) = self.services().and_then(|services| services.notifier()) {
            notifier.toast(Notice::new("SnapLine", message));
        }
    }
}
