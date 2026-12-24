use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut};
use ashpd::desktop::Session;
use futures_util::StreamExt;
use snapline_core::actions::PAUSE_HOTKEYS;
use snapline_core::chord::{Chord, Modifiers};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    pub id: String,
    pub label: String,
    pub chord: Chord,
}

pub type ActivatedHandler = Arc<dyn Fn(String) + Send + Sync>;
pub type UnavailableHandler = Arc<dyn Fn(String) + Send + Sync>;

pub fn xdg_trigger(chord: &Chord) -> String {
    let mut parts: Vec<String> = Vec::new();
    if chord.modifiers.contains(Modifiers::CTRL) {
        parts.push("CTRL".to_owned());
    }
    if chord.modifiers.contains(Modifiers::ALT) {
        parts.push("ALT".to_owned());
    }
    if chord.modifiers.contains(Modifiers::SHIFT) {
        parts.push("SHIFT".to_owned());
    }
    if chord.modifiers.contains(Modifiers::WIN) {
        parts.push("LOGO".to_owned());
    }
    parts.push(keysym_name(&chord.key.to_string()));
    parts.join("+")
}

fn keysym_name(key: &str) -> String {
    match key {
        "PrtSc" => "Print".to_owned(),
        "PageUp" => "Prior".to_owned(),
        "PageDown" => "Next".to_owned(),
        single if single.len() == 1 => single.to_ascii_lowercase(),
        other => other.to_owned(),
    }
}

enum Command {
    Bind(Vec<Shortcut>),
}

struct Shared {
    paused: AtomicBool,
}

pub struct PortalShortcuts {
    commands: Sender<Command>,
    shared: Arc<Shared>,
}

impl PortalShortcuts {
    pub fn start(
        on_activated: ActivatedHandler,
        on_unavailable: UnavailableHandler,
    ) -> std::io::Result<Self> {
        let (commands, receiver) = mpsc::channel();
        let shared = Arc::new(Shared {
            paused: AtomicBool::new(false),
        });
        let worker_shared = shared.clone();
        std::thread::Builder::new()
            .name("snapline-hotkeys".to_owned())
            .spawn(move || {
                pollster::block_on(run(receiver, worker_shared, on_activated, on_unavailable));
            })?;
        Ok(Self { commands, shared })
    }

    pub fn bind(&self, shortcuts: Vec<Shortcut>) {
        if self.commands.send(Command::Bind(shortcuts)).is_err() {
            tracing::debug!("the hotkey worker is not running");
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::SeqCst);
    }
}

async fn run(
    receiver: Receiver<Command>,
    shared: Arc<Shared>,
    on_activated: ActivatedHandler,
    on_unavailable: UnavailableHandler,
) {
    if let Ok(app_id) = "snapline".parse() {
        if let Err(error) = ashpd::register_host_app(app_id).await {
            tracing::debug!(%error, "the app could not be registered with the portal");
        }
    }
    let proxy = match GlobalShortcuts::new().await {
        Ok(proxy) => proxy,
        Err(error) => {
            tracing::warn!(%error, "the global shortcuts portal is not available");
            on_unavailable(error.to_string());
            return;
        }
    };
    let listener_shared = shared.clone();
    let listener_handler = on_activated.clone();
    let listener = std::thread::Builder::new()
        .name("snapline-hotkey-events".to_owned())
        .spawn(move || {
            pollster::block_on(listen(listener_shared, listener_handler));
        });
    if let Err(error) = listener {
        tracing::warn!(%error, "the hotkey listener could not be started");
        on_unavailable(error.to_string());
        return;
    }
    let mut session: Option<Session<GlobalShortcuts>> = None;
    let reported = Mutex::new(false);
    while let Ok(command) = receiver.recv() {
        let Command::Bind(mut latest) = command;
        while let Ok(Command::Bind(newer)) = receiver.try_recv() {
            latest = newer;
        }
        if let Some(previous) = session.take() {
            if let Err(error) = previous.close().await {
                tracing::debug!(%error, "the previous shortcuts session could not be closed");
            }
        }
        if latest.is_empty() {
            continue;
        }
        match bind_all(&proxy, &latest).await {
            Ok(created) => session = Some(created),
            Err(error) => {
                tracing::warn!(%error, "the global shortcuts could not be bound");
                let mut flag = reported.lock().unwrap_or_else(PoisonError::into_inner);
                if !*flag {
                    *flag = true;
                    on_unavailable(error.to_string());
                }
            }
        }
    }
    if let Some(open) = session {
        let _ = open.close().await;
    }
}

async fn bind_all(
    proxy: &GlobalShortcuts,
    shortcuts: &[Shortcut],
) -> Result<Session<GlobalShortcuts>, ashpd::Error> {
    let session = proxy.create_session(Default::default()).await?;
    let triggers: Vec<String> = shortcuts
        .iter()
        .map(|shortcut| xdg_trigger(&shortcut.chord))
        .collect();
    let wanted: Vec<NewShortcut> = shortcuts
        .iter()
        .zip(&triggers)
        .map(|(shortcut, trigger)| {
            NewShortcut::new(shortcut.id.clone(), shortcut.label.clone())
                .preferred_trigger(Some(trigger.as_str()))
        })
        .collect();
    let request = proxy
        .bind_shortcuts(&session, &wanted, None, BindShortcutsOptions::default())
        .await?;
    match request.response() {
        Ok(bound) => {
            for shortcut in bound.shortcuts() {
                tracing::info!(
                    id = shortcut.id(),
                    trigger = shortcut.trigger_description(),
                    "global shortcut bound"
                );
            }
        }
        Err(error) => {
            let _ = session.close().await;
            return Err(error);
        }
    }
    Ok(session)
}

async fn listen(shared: Arc<Shared>, on_activated: ActivatedHandler) {
    let proxy = match GlobalShortcuts::new().await {
        Ok(proxy) => proxy,
        Err(error) => {
            tracing::warn!(%error, "the global shortcuts portal is not available");
            return;
        }
    };
    let mut stream = match proxy.receive_activated().await {
        Ok(stream) => stream,
        Err(error) => {
            tracing::warn!(%error, "the shortcut activations could not be watched");
            return;
        }
    };
    while let Some(activated) = stream.next().await {
        if shared.paused.load(Ordering::SeqCst) && activated.shortcut_id() != PAUSE_HOTKEYS {
            continue;
        }
        on_activated(activated.shortcut_id().to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trigger(text: &str) -> String {
        xdg_trigger(&Chord::parse(text).unwrap())
    }

    #[test]
    fn modifiers_use_the_portal_names_in_a_fixed_order() {
        assert_eq!(trigger("Ctrl+Shift+4"), "CTRL+SHIFT+4");
        assert_eq!(trigger("Shift+Ctrl+Alt+F5"), "CTRL+ALT+SHIFT+F5");
        assert_eq!(trigger("Win+F5"), "LOGO+F5");
    }

    #[test]
    fn named_keys_become_keysym_names() {
        assert_eq!(trigger("PrtSc"), "Print");
        assert_eq!(trigger("Alt+PrtSc"), "ALT+Print");
        assert_eq!(trigger("Ctrl+PageUp"), "CTRL+Prior");
        assert_eq!(trigger("Ctrl+PageDown"), "CTRL+Next");
        assert_eq!(trigger("Ctrl+Insert"), "CTRL+Insert");
        assert_eq!(trigger("Ctrl+Left"), "CTRL+Left");
        assert_eq!(trigger("Pause"), "Pause");
    }

    #[test]
    fn letters_are_lowercase_and_digits_unchanged() {
        assert_eq!(trigger("Ctrl+Z"), "CTRL+z");
        assert_eq!(trigger("Ctrl+0"), "CTRL+0");
    }
}
