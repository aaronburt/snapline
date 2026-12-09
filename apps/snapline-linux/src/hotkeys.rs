use std::sync::Arc;

use snapline_core::chord::Chord;
use snapline_core::hotkey_plan::{Blocked, Owner};
use snapline_core::ports::{Notice, Notifier};
use snapline_linux::hotkeys::{PortalShortcuts, Shortcut};
use snapline_services::hotkeys::{label_for, HotkeyInput};
use snapline_services::ServiceError;

pub struct PortalHotkeys {
    shortcuts: PortalShortcuts,
}

impl PortalHotkeys {
    pub fn start(
        on_action: impl Fn(String) + Send + Sync + 'static,
        notifier: Arc<dyn Notifier + Send + Sync>,
    ) -> Result<Self, ServiceError> {
        let shortcuts = PortalShortcuts::start(
            Arc::new(on_action),
            Arc::new(move |reason| {
                tracing::warn!(%reason, "global hotkeys are unavailable");
                notifier.toast(Notice::new(
                    "Global hotkeys are not available",
                    "Your desktop does not offer the global shortcuts portal. Bind a keyboard \
                     shortcut in your system settings to `snapline --action capture_region` instead.",
                ));
            }),
        )
        .map_err(|error| ServiceError::Io(error.to_string()))?;
        Ok(Self { shortcuts })
    }
}

fn shortcuts_for(bindings: Vec<(Owner, Chord)>) -> Vec<Shortcut> {
    bindings
        .into_iter()
        .map(|(owner, chord)| Shortcut {
            id: owner.as_str().to_owned(),
            label: label_for(&owner),
            chord,
        })
        .collect()
}

impl HotkeyInput for PortalHotkeys {
    fn rebind(&self, bindings: Vec<(Owner, Chord)>) -> Result<Vec<Blocked>, ServiceError> {
        self.shortcuts.bind(shortcuts_for(bindings));
        Ok(Vec::new())
    }

    fn pause(&self) -> Result<(), ServiceError> {
        self.shortcuts.set_paused(true);
        Ok(())
    }

    fn resume(&self) -> Result<(), ServiceError> {
        self.shortcuts.set_paused(false);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bindings_become_portal_shortcuts_with_catalogue_labels() {
        let chord = Chord::parse("Ctrl+PrtSc").unwrap();
        let shortcuts = shortcuts_for(vec![(Owner::from("capture_screen"), chord)]);
        assert_eq!(shortcuts.len(), 1);
        assert_eq!(shortcuts[0].id, "capture_screen");
        assert_ne!(shortcuts[0].label, "capture_screen");
        assert_eq!(shortcuts[0].chord, chord);
    }
}
