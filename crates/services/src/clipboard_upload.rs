use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use snapline_core::image::Image;
use snapline_core::ports::Clipboard;
use snapline_store::settings::uploads::DestinationRef;
use snapline_store::settings::Settings;
use thiserror::Error;

use crate::dto::upload::{UploadReq, UploadResp};
use crate::saver::{CaptureRequest, SaveOutcome};
use crate::uploads::UploadService;
use crate::{ServiceError, Services};

pub const SOURCE_APP: &str = "Clipboard";
pub const WINDOW_TITLE: &str = "Clipboard";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirmation {
    Upload,
    Cancel,
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmError {
    #[error("The confirmation dialog could not be shown.")]
    Unavailable,
}

pub trait ConfirmHost: Send + Sync {
    fn confirm(&self, message: &str) -> Result<Confirmation, ConfirmError>;
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ClipboardUploadError {
    #[error("There is nothing on the clipboard to upload.")]
    Empty,
    #[error("{0}")]
    Files(String),
    #[error("The clipboard could not be read.")]
    Clipboard,
    #[error("Choose an upload destination for images in Settings.")]
    NoDestination,
    #[error("The image could not be saved.")]
    Save,
    #[error("The upload could not be started.")]
    Upload,
    #[error("The confirmation dialog could not be shown.")]
    Confirm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardUploadRequest {
    pub ask: bool,
    pub destination: String,
    pub label: String,
}

impl ClipboardUploadRequest {
    pub fn new(ask: bool, destination: impl Into<String>) -> Self {
        let destination = destination.into();
        Self {
            ask,
            label: destination.clone(),
            destination,
        }
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    pub fn from_settings(settings: &Settings) -> Self {
        Self::new(
            settings.uploads.ask_before_clipboard_upload,
            settings.uploads.images.as_str(),
        )
    }

    fn has_destination(&self) -> bool {
        DestinationRef::is_upload_id(&self.destination)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardUploadOutcome {
    Queued {
        capture_id: i64,
        upload_id: u64,
        destination: String,
    },
    WaitingForHistory {
        upload_id: u64,
        destination: String,
    },
    Files {
        count: usize,
    },
    Text,
    Cancelled,
}

pub trait ClipboardSource: Send + Sync {
    fn image(&self) -> Result<Option<Image>, ClipboardUploadError>;

    fn paths(&self) -> Result<Vec<PathBuf>, ClipboardUploadError> {
        Ok(Vec::new())
    }

    fn text(&self) -> Result<Option<String>, ClipboardUploadError> {
        Ok(None)
    }
}

pub trait ClipboardFilePaths: Send + Sync {
    fn paths(&self) -> Result<Vec<PathBuf>, ClipboardUploadError>;

    fn text(&self) -> Result<Option<String>, ClipboardUploadError> {
        Ok(None)
    }
}

pub trait FileUploads: Send + Sync {
    fn files(&self, paths: Vec<PathBuf>, confirmed: bool) -> Result<(), ServiceError>;

    fn text(&self, text: &str) -> Result<(), ServiceError>;
}

pub struct ServiceUploads {
    services: Services,
    confirm: Arc<dyn ConfirmHost>,
}

impl ServiceUploads {
    pub fn new(services: Services, confirm: Arc<dyn ConfirmHost>) -> Self {
        Self { services, confirm }
    }
}

impl FileUploads for ServiceUploads {
    fn files(&self, paths: Vec<PathBuf>, confirmed: bool) -> Result<(), ServiceError> {
        if confirmed {
            crate::gather::upload_now(&self.services, paths)
        } else {
            crate::gather::upload_paths(&self.services, self.confirm.as_ref(), paths)
        }
    }

    fn text(&self, text: &str) -> Result<(), ServiceError> {
        let path = crate::text_file::write(&self.services, text)?;
        crate::gather::upload_now(&self.services, vec![path])
    }
}

pub struct CoreClipboardSource<C> {
    clipboard: Arc<C>,
    paths: Option<Arc<dyn ClipboardFilePaths>>,
}

impl<C: Clipboard + Send + Sync> CoreClipboardSource<C> {
    pub fn new(clipboard: Arc<C>) -> Self {
        Self {
            clipboard,
            paths: None,
        }
    }

    pub fn with_paths(mut self, paths: Arc<dyn ClipboardFilePaths>) -> Self {
        self.paths = Some(paths);
        self
    }
}

impl<C: Clipboard + Send + Sync> ClipboardSource for CoreClipboardSource<C> {
    fn image(&self) -> Result<Option<Image>, ClipboardUploadError> {
        match self.clipboard.get_image() {
            Ok(image) => Ok(image),
            Err(error) => {
                tracing::warn!(%error, "the clipboard image could not be read");
                Err(ClipboardUploadError::Clipboard)
            }
        }
    }

    fn paths(&self) -> Result<Vec<PathBuf>, ClipboardUploadError> {
        match &self.paths {
            Some(paths) => paths.paths(),
            None => Ok(Vec::new()),
        }
    }

    fn text(&self) -> Result<Option<String>, ClipboardUploadError> {
        match &self.paths {
            Some(paths) => paths.text(),
            None => Ok(None),
        }
    }
}

pub trait CaptureSaver: Send + Sync {
    fn save(&self, request: CaptureRequest) -> Result<SaveOutcome, ServiceError>;
}

impl CaptureSaver for crate::worker::Handle {
    fn save(&self, request: CaptureRequest) -> Result<SaveOutcome, ServiceError> {
        self.save_capture(request)
    }
}

pub trait UploadQueue: Send + Sync {
    fn enqueue(&self, capture_id: i64, destination: &str) -> Result<u64, ServiceError>;

    fn hold(
        &self,
        _operation_id: &str,
        _path: &Path,
        _destination: &str,
    ) -> Result<u64, ServiceError> {
        Err(ServiceError::NotYet)
    }
}

impl UploadQueue for UploadService {
    fn hold(
        &self,
        operation_id: &str,
        path: &Path,
        destination: &str,
    ) -> Result<u64, ServiceError> {
        let response = self.handle(UploadReq::HoldForHistory {
            operation_id: operation_id.to_owned(),
            path: path.to_string_lossy().into_owned(),
            dest: destination.to_owned(),
        })?;
        match response {
            UploadResp::Accepted { id } => Ok(id),
            _ => Err(ServiceError::Internal(
                "The upload could not be held.".to_owned(),
            )),
        }
    }

    fn enqueue(&self, capture_id: i64, destination: &str) -> Result<u64, ServiceError> {
        let response = self.handle(UploadReq::UploadElsewhere {
            capture_id,
            dest: destination.to_owned(),
        })?;
        match response {
            UploadResp::Accepted { id } => Ok(id),
            _ => Err(ServiceError::Internal(
                "The upload could not be queued.".to_owned(),
            )),
        }
    }
}

#[derive(Clone)]
pub struct ClipboardUpload {
    source: Arc<dyn ClipboardSource>,
    files: Arc<dyn FileUploads>,
    saver: Arc<dyn CaptureSaver>,
    queue: Arc<dyn UploadQueue>,
    confirm: Arc<dyn ConfirmHost>,
}

impl ClipboardUpload {
    pub fn new(
        source: Arc<dyn ClipboardSource>,
        files: Arc<dyn FileUploads>,
        saver: Arc<dyn CaptureSaver>,
        queue: Arc<dyn UploadQueue>,
        confirm: Arc<dyn ConfirmHost>,
    ) -> Self {
        Self {
            source,
            files,
            saver,
            queue,
            confirm,
        }
    }

    pub fn run(
        &self,
        request: &ClipboardUploadRequest,
    ) -> Result<ClipboardUploadOutcome, ClipboardUploadError> {
        let Some(image) = self.source.image()? else {
            return self.run_without_image(request);
        };
        if !request.has_destination() {
            return Err(ClipboardUploadError::NoDestination);
        }
        if request.ask {
            let message = format!("Upload the image on the clipboard to {}?", request.label);
            if !self.confirmed(&message)? {
                return Ok(ClipboardUploadOutcome::Cancelled);
            }
        }
        let capture =
            CaptureRequest::new(image, Some(SOURCE_APP.to_owned()), WINDOW_TITLE.to_owned());
        let saved = self.saver.save(capture).map_err(|error| {
            tracing::warn!(%error, "the clipboard capture could not be saved");
            ClipboardUploadError::Save
        })?;
        if saved.history_pending {
            let (Some(operation_id), Some(path)) =
                (saved.operation_id.as_deref(), saved.path.as_deref())
            else {
                return Err(ClipboardUploadError::Save);
            };
            let upload_id = self
                .queue
                .hold(operation_id, path, &request.destination)
                .map_err(|error| {
                    tracing::warn!(%error, "the clipboard capture could not be held for upload");
                    ClipboardUploadError::Upload
                })?;
            return Ok(ClipboardUploadOutcome::WaitingForHistory {
                upload_id,
                destination: request.destination.clone(),
            });
        }
        let capture_id = saved.capture_id.ok_or(ClipboardUploadError::Save)?;
        let upload_id = self
            .queue
            .enqueue(capture_id, &request.destination)
            .map_err(|error| {
                tracing::warn!(%error, "the clipboard capture could not be queued for upload");
                ClipboardUploadError::Upload
            })?;
        Ok(ClipboardUploadOutcome::Queued {
            capture_id,
            upload_id,
            destination: request.destination.clone(),
        })
    }

    fn run_without_image(
        &self,
        request: &ClipboardUploadRequest,
    ) -> Result<ClipboardUploadOutcome, ClipboardUploadError> {
        let failed = |error: ServiceError| ClipboardUploadError::Files(error.to_string());
        let paths = self.source.paths()?;
        if !paths.is_empty() {
            let count = paths.len();
            if request.ask {
                let message = match paths.as_slice() {
                    [path] => format!(
                        "Upload {} from the clipboard?",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    _ => format!("Upload the {count} items on the clipboard?"),
                };
                if !self.confirmed(&message)? {
                    return Ok(ClipboardUploadOutcome::Cancelled);
                }
            }
            self.files.files(paths, request.ask).map_err(failed)?;
            return Ok(ClipboardUploadOutcome::Files { count });
        }
        let Some(text) = self.source.text()?.filter(|text| !text.trim().is_empty()) else {
            return Err(ClipboardUploadError::Empty);
        };
        if request.ask && !self.confirmed("Upload the text on the clipboard?")? {
            return Ok(ClipboardUploadOutcome::Cancelled);
        }
        self.files.text(&text).map_err(failed)?;
        Ok(ClipboardUploadOutcome::Text)
    }

    fn confirmed(&self, message: &str) -> Result<bool, ClipboardUploadError> {
        self.confirm
            .confirm(message)
            .map(|answer| answer == Confirmation::Upload)
            .map_err(|_| ClipboardUploadError::Confirm)
    }
}

static SERVICE: OnceLock<Mutex<Option<ClipboardUpload>>> = OnceLock::new();

pub fn install(service: ClipboardUpload) -> Result<(), ServiceError> {
    let slot = SERVICE.get_or_init(|| Mutex::new(None));
    let mut guard = slot.lock().map_err(|_| {
        ServiceError::Internal("The clipboard upload service is unavailable.".to_owned())
    })?;
    if guard.is_some() {
        return Err(ServiceError::Internal(
            "The clipboard upload service is already installed.".to_owned(),
        ));
    }
    *guard = Some(service);
    Ok(())
}

pub fn installed() -> Result<ClipboardUpload, ServiceError> {
    let slot = SERVICE.get().ok_or(ServiceError::NotYet)?;
    slot.lock()
        .map_err(|_| {
            ServiceError::Internal("The clipboard upload service is unavailable.".to_owned())
        })?
        .clone()
        .ok_or(ServiceError::NotYet)
}

pub fn run(services: &Services) -> Result<(), ServiceError> {
    let settings = services.settings_snapshot()?;
    let request = ClipboardUploadRequest::from_settings(&settings);
    installed()?
        .run(&request)
        .map(|_| ())
        .map_err(|error| ServiceError::Invalid(error.to_string()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    struct FakeClipboard {
        image: Mutex<Option<Image>>,
        paths: Mutex<Vec<PathBuf>>,
        text: Mutex<Option<String>>,
        failed: AtomicBool,
    }

    impl FakeClipboard {
        fn new(image: Option<Image>, paths: Vec<PathBuf>) -> Self {
            Self {
                image: Mutex::new(image),
                paths: Mutex::new(paths),
                text: Mutex::new(None),
                failed: AtomicBool::new(false),
            }
        }
    }

    impl ClipboardSource for FakeClipboard {
        fn image(&self) -> Result<Option<Image>, ClipboardUploadError> {
            if self.failed.load(Ordering::SeqCst) {
                return Err(ClipboardUploadError::Clipboard);
            }
            Ok(self.image.lock().expect("image").clone())
        }

        fn paths(&self) -> Result<Vec<PathBuf>, ClipboardUploadError> {
            Ok(self.paths.lock().expect("paths").clone())
        }

        fn text(&self) -> Result<Option<String>, ClipboardUploadError> {
            Ok(self.text.lock().expect("text").clone())
        }
    }

    #[derive(Default)]
    struct FakeUploads {
        files: Mutex<Vec<(Vec<PathBuf>, bool)>>,
        texts: Mutex<Vec<String>>,
        failed: AtomicBool,
    }

    impl FileUploads for FakeUploads {
        fn files(&self, paths: Vec<PathBuf>, confirmed: bool) -> Result<(), ServiceError> {
            if self.failed.load(Ordering::SeqCst) {
                return Err(ServiceError::Invalid("No destination.".to_owned()));
            }
            self.files.lock().expect("files").push((paths, confirmed));
            Ok(())
        }

        fn text(&self, text: &str) -> Result<(), ServiceError> {
            self.texts.lock().expect("texts").push(text.to_owned());
            Ok(())
        }
    }

    struct FakeConfirm {
        choice: Confirmation,
        messages: Mutex<Vec<String>>,
        failed: AtomicBool,
    }

    impl FakeConfirm {
        fn new(choice: Confirmation) -> Self {
            Self {
                choice,
                messages: Mutex::new(Vec::new()),
                failed: AtomicBool::new(false),
            }
        }
    }

    impl ConfirmHost for FakeConfirm {
        fn confirm(&self, message: &str) -> Result<Confirmation, ConfirmError> {
            self.messages
                .lock()
                .expect("messages")
                .push(message.to_owned());
            if self.failed.load(Ordering::SeqCst) {
                return Err(ConfirmError::Unavailable);
            }
            Ok(self.choice)
        }
    }

    struct FakeSaver {
        capture_id: Option<i64>,
        requests: Mutex<Vec<CaptureRequest>>,
        failed: AtomicBool,
        pending: AtomicBool,
    }

    impl FakeSaver {
        fn new(capture_id: Option<i64>) -> Self {
            Self {
                capture_id,
                requests: Mutex::new(Vec::new()),
                failed: AtomicBool::new(false),
                pending: AtomicBool::new(false),
            }
        }
    }

    impl CaptureSaver for FakeSaver {
        fn save(&self, request: CaptureRequest) -> Result<SaveOutcome, ServiceError> {
            self.requests.lock().expect("requests").push(request);
            if self.failed.load(Ordering::SeqCst) {
                return Err(ServiceError::Internal("not shown".to_owned()));
            }
            let pending = self.pending.load(Ordering::SeqCst);
            Ok(SaveOutcome {
                capture_id: if pending { None } else { self.capture_id },
                path: pending.then(|| PathBuf::from("saved.png")),
                file_name: None,
                bytes: 4,
                width: 2,
                height: 2,
                copied: false,
                saved: true,
                history_pending: pending,
                operation_id: pending.then(|| "op-9".to_owned()),
                next_counter: None,
            })
        }
    }

    struct FakeQueue {
        upload_id: u64,
        calls: Mutex<Vec<(i64, String)>>,
        held: Mutex<Vec<(String, PathBuf, String)>>,
        failed: AtomicBool,
    }

    impl FakeQueue {
        fn new(upload_id: u64) -> Self {
            Self {
                upload_id,
                calls: Mutex::new(Vec::new()),
                held: Mutex::new(Vec::new()),
                failed: AtomicBool::new(false),
            }
        }
    }

    impl UploadQueue for FakeQueue {
        fn hold(
            &self,
            operation_id: &str,
            path: &Path,
            destination: &str,
        ) -> Result<u64, ServiceError> {
            self.held.lock().expect("held").push((
                operation_id.to_owned(),
                path.to_path_buf(),
                destination.to_owned(),
            ));
            Ok(self.upload_id)
        }

        fn enqueue(&self, capture_id: i64, destination: &str) -> Result<u64, ServiceError> {
            self.calls
                .lock()
                .expect("calls")
                .push((capture_id, destination.to_owned()));
            if self.failed.load(Ordering::SeqCst) {
                return Err(ServiceError::Internal("not shown".to_owned()));
            }
            Ok(self.upload_id)
        }
    }

    fn image() -> Image {
        let mut image = Image::bgra(2, 2).expect("image");
        image.set_pixel(0, 0, [1, 2, 3, 255]).expect("pixel");
        image
    }

    struct Fixture {
        source: Arc<FakeClipboard>,
        uploads: Arc<FakeUploads>,
        confirm: Arc<FakeConfirm>,
        saver: Arc<FakeSaver>,
        queue: Arc<FakeQueue>,
    }

    impl Fixture {
        fn new(image: Option<Image>, paths: Vec<PathBuf>, choice: Confirmation) -> Self {
            Self {
                source: Arc::new(FakeClipboard::new(image, paths)),
                uploads: Arc::default(),
                confirm: Arc::new(FakeConfirm::new(choice)),
                saver: Arc::new(FakeSaver::new(Some(7))),
                queue: Arc::new(FakeQueue::new(11)),
            }
        }

        fn service(&self) -> ClipboardUpload {
            ClipboardUpload::new(
                Arc::clone(&self.source) as Arc<dyn ClipboardSource>,
                Arc::clone(&self.uploads) as Arc<dyn FileUploads>,
                Arc::clone(&self.saver) as Arc<dyn CaptureSaver>,
                Arc::clone(&self.queue) as Arc<dyn UploadQueue>,
                Arc::clone(&self.confirm) as Arc<dyn ConfirmHost>,
            )
        }

        fn saver_requests(&self) -> Vec<CaptureRequest> {
            self.saver.requests.lock().expect("requests").clone()
        }

        fn queue_calls(&self) -> Vec<(i64, String)> {
            self.queue.calls.lock().expect("calls").clone()
        }

        fn confirm_messages(&self) -> Vec<String> {
            self.confirm.messages.lock().expect("messages").clone()
        }
    }

    fn request(ask: bool) -> ClipboardUploadRequest {
        ClipboardUploadRequest::new(ask, "imgur")
    }

    #[test]
    fn an_image_is_confirmed_saved_and_queued() {
        let fixture = Fixture::new(Some(image()), Vec::new(), Confirmation::Upload);
        let outcome = fixture.service().run(&request(true)).expect("upload");
        assert_eq!(
            outcome,
            ClipboardUploadOutcome::Queued {
                capture_id: 7,
                upload_id: 11,
                destination: "imgur".to_owned(),
            }
        );
        assert_eq!(
            fixture.confirm_messages(),
            vec!["Upload the image on the clipboard to imgur?".to_owned()]
        );
        let requests = fixture.saver_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].source_app.as_deref(), Some(SOURCE_APP));
        assert_eq!(requests[0].window_title, WINDOW_TITLE);
        assert_eq!(fixture.queue_calls(), vec![(7, "imgur".to_owned())]);
    }

    #[test]
    fn a_copied_file_is_uploaded_as_it_is() {
        let path = PathBuf::from("clip.png");
        let fixture = Fixture::new(None, vec![path.clone()], Confirmation::Upload);
        let outcome = fixture.service().run(&request(true)).expect("upload");
        assert_eq!(outcome, ClipboardUploadOutcome::Files { count: 1 });
        assert_eq!(
            fixture.confirm_messages(),
            vec!["Upload clip.png from the clipboard?".to_owned()]
        );
        assert_eq!(
            *fixture.uploads.files.lock().expect("files"),
            vec![(vec![path], true)]
        );
        assert!(fixture.saver_requests().is_empty());
    }

    #[test]
    fn copied_text_is_uploaded_without_an_image_destination() {
        let fixture = Fixture::new(None, Vec::new(), Confirmation::Upload);
        *fixture.source.text.lock().expect("text") = Some("notes".to_owned());
        let outcome = fixture
            .service()
            .run(&ClipboardUploadRequest::new(false, ""))
            .expect("upload");
        assert_eq!(outcome, ClipboardUploadOutcome::Text);
        assert_eq!(*fixture.uploads.texts.lock().expect("texts"), vec!["notes"]);
        assert!(fixture.confirm_messages().is_empty());
    }

    #[test]
    fn cancelling_saves_nothing_and_queues_nothing() {
        let fixture = Fixture::new(Some(image()), Vec::new(), Confirmation::Cancel);
        let outcome = fixture.service().run(&request(true)).expect("cancel");
        assert_eq!(outcome, ClipboardUploadOutcome::Cancelled);
        assert_eq!(fixture.confirm_messages().len(), 1);
        assert!(fixture.saver_requests().is_empty());
        assert!(fixture.queue_calls().is_empty());
    }

    #[test]
    fn an_empty_clipboard_is_a_typed_error() {
        let fixture = Fixture::new(None, Vec::new(), Confirmation::Upload);
        *fixture.source.text.lock().expect("text") = Some("  \n".to_owned());
        let error = fixture.service().run(&request(true)).expect_err("empty");
        assert_eq!(error, ClipboardUploadError::Empty);
        assert!(fixture.confirm_messages().is_empty());
    }

    #[test]
    fn several_copied_files_are_uploaded_together() {
        let paths = vec![PathBuf::from("one.png"), PathBuf::from("two.zip")];
        let fixture = Fixture::new(None, paths.clone(), Confirmation::Upload);
        let outcome = fixture.service().run(&request(false)).expect("upload");
        assert_eq!(outcome, ClipboardUploadOutcome::Files { count: 2 });
        assert_eq!(
            *fixture.uploads.files.lock().expect("files"),
            vec![(paths, false)]
        );
    }

    #[test]
    fn asking_can_be_turned_off() {
        let fixture = Fixture::new(Some(image()), Vec::new(), Confirmation::Cancel);
        let outcome = fixture.service().run(&request(false)).expect("upload");
        assert!(matches!(
            outcome,
            ClipboardUploadOutcome::Queued { capture_id: 7, .. }
        ));
        assert!(fixture.confirm_messages().is_empty());
        assert_eq!(fixture.saver_requests().len(), 1);
        assert_eq!(fixture.queue_calls(), vec![(7, "imgur".to_owned())]);
    }

    #[test]
    fn the_capture_source_app_is_clipboard() {
        let fixture = Fixture::new(Some(image()), Vec::new(), Confirmation::Upload);
        fixture.service().run(&request(false)).expect("upload");
        let requests = fixture.saver_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].source_app.as_deref(), Some("Clipboard"));
    }

    #[test]
    fn the_selected_destination_is_used_in_the_message_and_the_queue() {
        let fixture = Fixture::new(Some(image()), Vec::new(), Confirmation::Upload);
        let request = ClipboardUploadRequest::new(true, "s3-production");
        let outcome = fixture.service().run(&request).expect("upload");
        assert_eq!(
            outcome,
            ClipboardUploadOutcome::Queued {
                capture_id: 7,
                upload_id: 11,
                destination: "s3-production".to_owned(),
            }
        );
        assert_eq!(
            fixture.confirm_messages(),
            vec!["Upload the image on the clipboard to s3-production?".to_owned()]
        );
        assert_eq!(fixture.queue_calls(), vec![(7, "s3-production".to_owned())]);
    }

    #[test]
    fn a_destination_label_is_used_in_the_message() {
        let fixture = Fixture::new(Some(image()), Vec::new(), Confirmation::Upload);
        let request = ClipboardUploadRequest::new(true, "imgur").with_label("Imgur");
        fixture.service().run(&request).expect("upload");
        assert_eq!(
            fixture.confirm_messages(),
            vec!["Upload the image on the clipboard to Imgur?".to_owned()]
        );
        assert_eq!(fixture.queue_calls(), vec![(7, "imgur".to_owned())]);
    }

    #[test]
    fn save_locally_only_is_not_an_upload_destination() {
        for destination in ["", "none", "save_locally_only", "  "] {
            let fixture = Fixture::new(Some(image()), Vec::new(), Confirmation::Upload);
            let error = fixture
                .service()
                .run(&ClipboardUploadRequest::new(true, destination))
                .expect_err("destination");
            assert_eq!(
                error,
                ClipboardUploadError::NoDestination,
                "{destination:?}"
            );
            assert!(fixture.confirm_messages().is_empty());
        }
    }

    #[test]
    fn the_settings_decide_the_dialog_and_the_destination() {
        let mut settings = Settings::default();
        assert!(settings.uploads.ask_before_clipboard_upload);
        settings.uploads.images = DestinationRef::new("imgur");
        let request = ClipboardUploadRequest::from_settings(&settings);
        assert!(request.ask);
        assert_eq!(request.destination, "imgur");

        settings.uploads.ask_before_clipboard_upload = false;
        let request = ClipboardUploadRequest::from_settings(&settings);
        assert!(!request.ask);
    }

    #[test]
    fn a_refused_file_upload_reports_its_reason() {
        let fixture = Fixture::new(None, vec![PathBuf::from("a.zip")], Confirmation::Upload);
        fixture.uploads.failed.store(true, Ordering::SeqCst);
        let error = fixture.service().run(&request(false)).expect_err("refused");
        assert_eq!(error.to_string(), "No destination.");
    }

    #[test]
    fn a_missing_capture_id_is_a_save_error() {
        let fixture = Fixture::new(Some(image()), Vec::new(), Confirmation::Upload);
        let saver = Arc::new(FakeSaver::new(None));
        let service = ClipboardUpload::new(
            Arc::clone(&fixture.source) as Arc<dyn ClipboardSource>,
            Arc::clone(&fixture.uploads) as Arc<dyn FileUploads>,
            saver as Arc<dyn CaptureSaver>,
            Arc::clone(&fixture.queue) as Arc<dyn UploadQueue>,
            Arc::clone(&fixture.confirm) as Arc<dyn ConfirmHost>,
        );
        let error = service.run(&request(false)).expect_err("save");
        assert_eq!(error, ClipboardUploadError::Save);
        assert!(fixture.queue_calls().is_empty());
    }

    #[test]
    fn a_save_waiting_for_history_holds_the_upload_instead_of_dropping_it() {
        let fixture = Fixture::new(Some(image()), Vec::new(), Confirmation::Upload);
        fixture.saver.pending.store(true, Ordering::SeqCst);
        let outcome = fixture.service().run(&request(false)).expect("held");
        assert_eq!(
            outcome,
            ClipboardUploadOutcome::WaitingForHistory {
                upload_id: 11,
                destination: "imgur".to_owned(),
            }
        );
        assert!(fixture.queue_calls().is_empty());
        assert_eq!(
            *fixture.queue.held.lock().expect("held"),
            vec![(
                "op-9".to_owned(),
                PathBuf::from("saved.png"),
                "imgur".to_owned()
            )]
        );
    }

    #[test]
    fn a_failed_confirmation_stops_the_upload() {
        let fixture = Fixture::new(Some(image()), Vec::new(), Confirmation::Upload);
        fixture.confirm.failed.store(true, Ordering::SeqCst);
        let error = fixture.service().run(&request(true)).expect_err("dialog");
        assert_eq!(error, ClipboardUploadError::Confirm);
        assert!(fixture.saver_requests().is_empty());
        assert!(fixture.queue_calls().is_empty());
    }

    #[test]
    fn a_failed_queue_stops_after_saving() {
        let fixture = Fixture::new(Some(image()), Vec::new(), Confirmation::Upload);
        fixture.queue.failed.store(true, Ordering::SeqCst);
        let error = fixture.service().run(&request(false)).expect_err("queue");
        assert_eq!(error, ClipboardUploadError::Upload);
        assert_eq!(fixture.saver_requests().len(), 1);
    }

    #[test]
    fn a_failed_clipboard_read_is_a_typed_error() {
        let fixture = Fixture::new(None, Vec::new(), Confirmation::Upload);
        fixture.source.failed.store(true, Ordering::SeqCst);
        let error = fixture
            .service()
            .run(&request(true))
            .expect_err("clipboard");
        assert_eq!(error, ClipboardUploadError::Clipboard);
        assert_eq!(error.to_string(), "The clipboard could not be read.");
    }
}
