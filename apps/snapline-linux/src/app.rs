use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::Arc;

use serde_json::Value;
use snapline_core::actions::ActionId;
use snapline_core::image::Image;
use snapline_core::ports::{Clipboard, Sound, SoundId};
use snapline_core::workflow::{DesktopPort, TaskChoice, WorkflowError};
use snapline_linux::capture::PortalCapture;
use snapline_linux::clipboard::LinuxClipboard;
use snapline_linux::codec::LinuxCodec;
use snapline_linux::notify::{Activation, DesktopNotifier};
use snapline_linux::secrets::LinuxSecretStore;
use snapline_overlay_linux::LinuxOverlay;
use snapline_services::capture::{CaptureService, Countdown};
use snapline_services::dto::settings::{SettingsReq, SettingsResp};
use snapline_services::dto::upload::UploadStatus;
use snapline_services::history::HistoryHost;
use snapline_services::saver::{ServicePorts, SystemClock};
use snapline_services::{worker, AppEvent, ServiceError, Services};
use snapline_store::io::Paths;

use crate::cli::Args;
use crate::instance::{self, Outcome};
use crate::shell::Shell;

pub fn run() -> anyhow::Result<()> {
    let args = Args::from_env();
    let paths = Paths::discover()?;
    crate::logging::init(&paths.logs_dir);
    let mut instance = match instance::acquire(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Outcome::First(guard) => guard,
        Outcome::HandedOff => return Ok(()),
    };
    tracing::info!(?args, "SnapLine is starting");

    let shell = Shell::new();
    let notifier = Arc::new(DesktopNotifier::new(activation_handler(shell.clone())));
    let services = build_services(&paths, notifier.clone(), &shell)?;
    shell.set_services(services.clone());
    if let Err(error) = services.hotkeys().on_settings_changed() {
        tracing::warn!(%error, "the hotkeys could not be registered");
    }

    let (exit, wait) = mpsc::channel::<()>();
    let _keep_alive = exit.clone();
    let _tray = match crate::tray::start(shell.clone(), move || {
        let _ = exit.send(());
    }) {
        Ok(handle) => Some(handle),
        Err(error) => {
            tracing::warn!(%error, "no tray icon (is a StatusNotifier host running?)");
            None
        }
    };

    instance.serve({
        let shell = shell.clone();
        move |arguments| {
            tracing::info!(?arguments, "second instance started");
            match Args::parse(&arguments).action {
                Some(action) => run_action(&shell, &action),
                None => shell.open_main("/history"),
            }
        }
    });

    if let Some(action) = &args.action {
        run_action(&shell, action);
    } else if !args.autostart || start_visible(&services) {
        shell.open_main("/history");
    }

    let _ = wait.recv();
    tracing::info!("SnapLine is exiting");
    Ok(())
}

fn start_visible(services: &Services) -> bool {
    services
        .settings_snapshot()
        .map(|settings| !settings.general.start_minimised)
        .unwrap_or(false)
}

fn build_services(
    paths: &Paths,
    notifier: Arc<DesktopNotifier>,
    shell: &Shell,
) -> anyhow::Result<Services> {
    let hotkey_shell = shell.clone();
    let hotkeys = crate::hotkeys::PortalHotkeys::start(
        move |action| run_action(&hotkey_shell, &action),
        notifier.clone(),
    )?;
    let services = Services::with_paths(paths.clone())?
        .with_file_picker(Arc::new(FilePicker))
        .with_hotkey_input(Arc::new(hotkeys));
    let settings = services.settings_snapshot()?;
    let secrets: Arc<dyn snapline_core::ports::SecretStore + Send + Sync> =
        Arc::new(LinuxSecretStore::new());
    let registry: Arc<dyn snapline_services::uploads::DestinationSource> = Arc::new(
        snapline_services::destinations::Registry::new(&services, secrets.clone())
            .with_browser(Arc::new(|url: &str| {
                snapline_linux::shell::open_url(url).map_err(|error| error.to_string())
            }))
            .with_prompter(Arc::new(snapline_ui::prompt::UiPrompter::new(
                snapline_linux::theme::is_light,
            ))),
    );
    let files = Arc::new(crate::upload_files::HistoryFileSource::new(
        paths.history_file.clone(),
    ));
    let uploader = snapline_services::uploads::UploaderThread::start(
        &services,
        secrets,
        snapline_services::uploads::retry_policy(settings.uploads.retry),
        files,
        registry.clone(),
    )?;
    let upload_events = uploader.events();
    match uploader.recover() {
        Ok(summary) => tracing::info!(?summary, "the upload queue was recovered"),
        Err(error) => tracing::warn!(%error, "the upload queue could not be recovered"),
    }
    let services = services
        .with_codec_factory(Arc::new(|| Ok(Arc::new(LinuxCodec::new()))))
        .with_history_host(Arc::new(LinuxHistoryHost))
        .with_upload_runtime(uploader.runtime())
        .with_notifier(notifier.clone());
    snapline_services::watch::start(services.clone())?;

    snapline_services::capture::install(CaptureService::new(
        Arc::new(PortalCapture::new()),
        Arc::new(LinuxOverlay::new({
            let shell = shell.clone();
            Arc::new(move || shell.ensure_started())
        })),
        Arc::new(LinuxClipboard::new()),
        Arc::new(NoCountdown),
        Arc::new(services.clone()),
    ))?;
    let notifier_for_worker = notifier.clone();
    let worker = worker::Worker::start(services.clone(), move || {
        Ok(ServicePorts::new(
            Arc::new(LinuxCodec::new()),
            Arc::new(LinuxClipboard::new()),
            notifier_for_worker.clone(),
            Arc::new(Silent),
            Arc::new(SystemClock),
        ))
    })?;
    let worker_handle = worker.handle.clone();
    let worker_events = worker.events;
    snapline_services::tools::auto_capture::install(Arc::new(worker_handle.clone()));
    snapline_services::shell_actions::install_host(Arc::new(ShellHost))?;
    let runner_clipboard: Arc<dyn Clipboard + Send + Sync> = Arc::new(LinuxClipboard::new());
    let runner_ports = snapline_services::workflows::RunnerPorts::service(
        &services,
        snapline_services::workflows::ServiceWorkflowOptions {
            worker: worker_handle,
            queue: uploader.handle(),
            destinations: registry,
            clipboard: runner_clipboard,
            notifier,
            sound: Arc::new(Silent),
            ocr: None,
            annotate: None,
            desktop: Arc::new(LinuxDesktop {
                shell: shell.clone(),
            }),
            text_renderer: None,
        },
    );
    snapline_services::workflows::install_runner(
        snapline_services::workflows::WorkflowRunner::new(&services, runner_ports),
    )?;
    forward_worker_events(worker_events, shell.clone());
    if let Some(upload_events) = upload_events {
        forward_upload_events(upload_events, shell.clone(), services.clone());
    }
    Ok(services)
}

fn forward_worker_events(events: crossbeam_channel::Receiver<AppEvent>, shell: Shell) {
    std::thread::spawn(move || {
        while let Ok(event) = events.recv() {
            shell.emit(&event);
        }
    });
}

fn forward_upload_events(
    events: crossbeam_channel::Receiver<AppEvent>,
    shell: Shell,
    services: Services,
) {
    std::thread::spawn(move || {
        let mut gate = snapline_services::uploads::PersistGate::default();
        while let Ok(event) = events.recv() {
            if let AppEvent::Upload(snapline_services::uploads::Event::StateChanged(state)) = &event
            {
                if gate.should_persist(state) {
                    snapline_services::uploads::persist(&services, state);
                }
                if state.status == UploadStatus::Done {
                    if let (Some(link), Ok(runner)) = (
                        state.link.clone(),
                        snapline_services::workflows::installed_runner(),
                    ) {
                        let (id, page_link) = (state.id, state.page_link.clone());
                        std::thread::spawn(move || {
                            let _ = runner.resume_upload(id, link, page_link, None);
                        });
                    }
                }
            }
            shell.emit(&event);
        }
    });
}

fn activation_handler(shell: Shell) -> snapline_linux::notify::ActivationHandler {
    Arc::new(move |activation| match activation {
        Activation::Open(target) => {
            if let Err(error) = snapline_linux::shell::open_url(&target) {
                tracing::warn!(%error, "a notification link could not be opened");
            }
        }
        Activation::OpenCapture(id) => {
            if let Some(services) = shell.services() {
                if let Err(error) = services.history().open_from_notification(id) {
                    tracing::warn!(%error, "the notified capture could not be opened");
                }
            }
        }
        Activation::CopyImage(id) => {
            let Some(services) = shell.services() else {
                return;
            };
            std::thread::spawn(move || {
                if let Err(error) = services
                    .history()
                    .handle(snapline_services::dto::history::HistoryReq::CopyImage { id })
                {
                    snapline_services::actions::notify_failure(&error, &services);
                }
            });
        }
    })
}

pub fn run_action(shell: &Shell, action: &str) {
    match action {
        "app_open" => return shell.open_main("/history"),
        "tool_qr" => return shell.open_main("/tools?qr="),
        "app_settings" => return shell.open_main("/settings/general"),
        _ => {}
    }
    let Some(services) = shell.services() else {
        return;
    };
    let action = action.to_owned();
    std::thread::spawn(move || {
        match snapline_services::actions::dispatch_notifying(&ActionId::new(&action), &services) {
            Ok(()) => {}
            Err(ServiceError::NotYet) => tracing::info!(%action, "action is not available yet"),
            Err(error) => tracing::warn!(%action, %error, "action failed"),
        }
    });
}

pub fn apply_settings_update(services: &Services, patch: Value) -> Result<SettingsResp, String> {
    let before = services
        .settings_snapshot()
        .map_err(|error| error.to_string())?;
    let was_launch = before.general.launch_at_signin;
    let affects_hotkeys = touches_hotkeys(&patch);
    let response = services
        .settings()
        .handle(SettingsReq::Update { patch })
        .map_err(|error| error.to_string())?;
    if let SettingsResp::Updated { settings } = &response {
        if settings.general.launch_at_signin != was_launch {
            let result = if settings.general.launch_at_signin {
                snapline_linux::autostart::enable_current()
            } else {
                snapline_linux::autostart::disable()
            };
            if let Err(error) = result {
                tracing::error!(%error, "could not update start at sign-in");
                let revert = serde_json::json!({ "general": { "launch_at_signin": was_launch } });
                if let Err(error) = services.update_settings(&revert) {
                    tracing::error!(%error, "could not revert start at sign-in");
                }
                if affects_hotkeys {
                    let _ = services.hotkeys().on_settings_changed();
                }
                return Err("SnapLine could not update the start-at-sign-in setting.".to_owned());
            }
        }
    }
    if affects_hotkeys {
        services
            .hotkeys()
            .on_settings_changed()
            .map_err(|error| error.to_string())?;
    }
    Ok(response)
}

fn touches_hotkeys(patch: &Value) -> bool {
    patch
        .as_object()
        .is_some_and(|object| object.contains_key("hotkeys") || object.contains_key("workflows"))
}

struct NoCountdown;

impl Countdown for NoCountdown {
    fn run(&self, seconds: u8) -> Result<(), ServiceError> {
        std::thread::sleep(std::time::Duration::from_secs(u64::from(seconds)));
        Ok(())
    }
}

struct Silent;

impl Sound for Silent {
    fn play(&self, _sound: SoundId) {}
}

struct FilePicker;

impl snapline_services::FilePicker for FilePicker {
    fn pick_files(&self) -> Result<Vec<std::path::PathBuf>, ServiceError> {
        snapline_linux::dialogs::pick_files("Choose files to upload", None)
            .map_err(|error| ServiceError::Io(error.to_string()))
    }

    fn pick_ffmpeg(&self) -> Result<Option<std::path::PathBuf>, ServiceError> {
        snapline_linux::dialogs::pick_files("Choose the ffmpeg program", None)
            .map(|mut files| files.drain(..).next())
            .map_err(|error| ServiceError::Io(error.to_string()))
    }
}

struct LinuxDesktop {
    shell: Shell,
}

impl LinuxDesktop {
    fn ui(&self) -> Result<snapline_ui::UiHandle, WorkflowError> {
        self.shell
            .ui()
            .ok_or_else(|| failed("SnapLine could not open its window."))
    }
}

fn failed(error: impl std::fmt::Display) -> WorkflowError {
    WorkflowError::Failed(error.to_string())
}

impl DesktopPort for LinuxDesktop {
    fn save_as(
        &self,
        suggested_name: &str,
        image: Option<&Image>,
        file: Option<&Path>,
    ) -> Result<Option<PathBuf>, WorkflowError> {
        let bytes = match (file, image) {
            (Some(file), _) => std::fs::read(file).map_err(failed)?,
            (None, Some(image)) => {
                use snapline_core::ports::ImageCodec as _;
                LinuxCodec::new()
                    .encode(image, snapline_core::image::ImageFormat::Png, 100)
                    .map_err(failed)?
            }
            (None, None) => return Err(failed("There is nothing to save.")),
        };
        snapline_linux::dialogs::save_file(suggested_name, &bytes).map_err(failed)
    }

    fn copy_file(&self, path: &Path) -> Result<(), WorkflowError> {
        LinuxClipboard::new().set_file(path).map_err(failed)
    }

    fn show_in_folder(&self, path: &Path) -> Result<(), WorkflowError> {
        let folder = path.parent().unwrap_or(path);
        snapline_linux::shell::open_folder(folder).map_err(failed)
    }

    fn delete_file(&self, path: &Path) -> Result<(), WorkflowError> {
        snapline_linux::trash::recycle(path).map_err(failed)
    }

    fn pin(&self, _image: &Image) -> Result<(), WorkflowError> {
        Err(WorkflowError::NotAvailableYet)
    }

    fn print(&self, image: &Image, file: Option<&Path>) -> Result<(), WorkflowError> {
        let path = match file {
            Some(file) => file.to_path_buf(),
            None => {
                use snapline_core::ports::ImageCodec as _;
                let bytes = LinuxCodec::new()
                    .encode(image, snapline_core::image::ImageFormat::Png, 100)
                    .map_err(failed)?;
                let path = std::env::temp_dir().join("snapline-print.png");
                std::fs::write(&path, bytes).map_err(failed)?;
                path
            }
        };
        snapline_linux::shell::print_file(&path).map_err(failed)
    }

    fn run_program(&self, program: &str, args: &[String]) -> Result<(), WorkflowError> {
        let mut command = std::process::Command::new(program);
        command.args(args);
        let status = command.status().map_err(failed)?;
        if status.success() {
            Ok(())
        } else {
            Err(failed(format!("The program ended with {status}.")))
        }
    }

    fn save_png(&self, image: &Image, path: &Path) -> Result<(), WorkflowError> {
        use snapline_core::ports::ImageCodec as _;
        let bytes = LinuxCodec::new()
            .encode(image, snapline_core::image::ImageFormat::Png, 100)
            .map_err(failed)?;
        std::fs::write(path, bytes).map_err(failed)
    }

    fn confirm_upload(&self) -> Result<bool, WorkflowError> {
        snapline_linux::trash::confirm("Upload this capture?")
            .ok_or_else(|| failed("Install zenity or kdialog to confirm uploads."))
    }

    fn choose_tasks(&self, tasks: &[TaskChoice]) -> Result<Option<Vec<usize>>, WorkflowError> {
        let items = tasks
            .iter()
            .map(|task| (task.label.to_owned(), task.checked))
            .collect();
        self.ui()?.pick_tasks(items).map_err(failed)
    }

    fn show_link(&self, link: &str, copies: &[(&str, String)]) -> Result<(), WorkflowError> {
        let copies = copies
            .iter()
            .map(|(label, text)| ((*label).to_owned(), text.clone()))
            .collect();
        self.ui()?
            .show_link(link.to_owned(), copies)
            .map_err(failed)
    }

    fn open_url(&self, url: &str) -> Result<(), WorkflowError> {
        snapline_linux::shell::open_url(url).map_err(failed)
    }
}

struct ShellHost;

impl snapline_services::shell_actions::ShellHost for ShellHost {
    fn copy_text(&self, text: &str) -> Result<(), ServiceError> {
        LinuxClipboard::new()
            .set_text(text)
            .map_err(|error| ServiceError::Io(error.to_string()))
    }

    fn open_folder(&self, path: &Path) -> Result<(), ServiceError> {
        snapline_linux::shell::open_folder(path)
            .map_err(|error| ServiceError::Io(error.to_string()))
    }
}

struct LinuxHistoryHost;

impl HistoryHost for LinuxHistoryHost {
    fn confirm_delete(&self, message: &str) -> Result<bool, ServiceError> {
        Ok(snapline_linux::trash::confirm(message).unwrap_or(true))
    }

    fn set_clipboard_image(&self, bytes: &[u8]) -> Result<(), ServiceError> {
        use snapline_core::ports::ImageCodec as _;
        let image = LinuxCodec::new()
            .decode(bytes)
            .map_err(|error| ServiceError::Io(error.to_string()))?;
        LinuxClipboard::new()
            .set_image(&image)
            .map_err(|error| ServiceError::Io(error.to_string()))
    }

    fn show_in_folder(&self, path: &Path) -> Result<(), ServiceError> {
        let folder = path.parent().unwrap_or(path);
        snapline_linux::shell::open_folder(folder)
            .map_err(|error| ServiceError::Io(error.to_string()))
    }

    fn open_file(&self, path: &Path) -> Result<(), ServiceError> {
        snapline_linux::shell::open_folder(path)
            .map_err(|error| ServiceError::Io(error.to_string()))
    }

    fn open_url(&self, url: &str) -> Result<(), ServiceError> {
        snapline_linux::shell::open_url(url).map_err(|error| ServiceError::Io(error.to_string()))
    }

    fn recycle_file(&self, path: &Path) -> Result<(), ServiceError> {
        snapline_linux::trash::recycle(path).map_err(|error| ServiceError::Io(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hotkey_and_workflow_changes_reregister_hotkeys() {
        assert!(touches_hotkeys(
            &serde_json::json!({ "hotkeys": { "bindings": {} } })
        ));
        assert!(touches_hotkeys(
            &serde_json::json!({ "workflows": { "list": [] } })
        ));
        assert!(!touches_hotkeys(
            &serde_json::json!({ "general": { "save_folder": "/x" } })
        ));
        assert!(!touches_hotkeys(&serde_json::json!(5)));
    }
}
