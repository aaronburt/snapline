use std::sync::{Arc, OnceLock};

use crate::{ServiceError, Services};
use snapline_core::ports::Notice;

pub const ACTION: &str = "tool_highlighter";

pub trait HighlighterPort: Send + Sync {
    fn toggle(&self) -> Result<bool, String>;
}

static PORT: OnceLock<Arc<dyn HighlighterPort>> = OnceLock::new();

pub fn install(port: Arc<dyn HighlighterPort>) -> Result<(), ServiceError> {
    PORT.set(port)
        .map_err(|_| ServiceError::Internal("The highlighter is already available.".to_owned()))
}

pub(super) fn run(services: &Services) -> Result<(), ServiceError> {
    toggle(PORT.get().map(AsRef::as_ref), services)
}

fn toggle(port: Option<&dyn HighlighterPort>, services: &Services) -> Result<(), ServiceError> {
    let on = port
        .ok_or(ServiceError::NotYet)?
        .toggle()
        .map_err(ServiceError::Internal)?;
    if let Some(notifier) = services.notifier() {
        let state = if on { "on" } else { "off" };
        notifier.toast(Notice::new("Mouse highlighter", format!("Turned {state}.")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[derive(Default)]
    struct Fake(AtomicBool);

    impl HighlighterPort for Fake {
        fn toggle(&self) -> Result<bool, String> {
            Ok(!self.0.fetch_xor(true, Ordering::SeqCst))
        }
    }

    #[test]
    fn the_action_toggles_the_port() {
        let fake = Fake::default();
        let services = Services::new();
        toggle(Some(&fake), &services).expect("on");
        assert!(fake.0.load(Ordering::SeqCst));
        toggle(Some(&fake), &services).expect("off");
        assert!(!fake.0.load(Ordering::SeqCst));
        assert!(matches!(toggle(None, &services), Err(ServiceError::NotYet)));
    }
}
