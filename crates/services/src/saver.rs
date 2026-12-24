use std::path::{Path, PathBuf};
use std::sync::Arc;

use snapline_core::annotate::Project;
use snapline_core::effects;
use snapline_core::image::{Image, ImageFormat};
use snapline_core::naming::{self, NameContext, NameFormat, TokenSource};
use snapline_core::ports::{
    Clipboard, Clock, CodecError, ImageCodec, Notice, NoticeButton, Notifier, RichNotice, Sound,
};
use snapline_store::history::{CaptureId, HistoryError, HistoryRepo, NewRevision};
use snapline_store::io;
use snapline_store::settings::general::{
    General, ImageFormat as SettingsImageFormat, Subfolders, WorkflowStep, WorkflowStepKind,
};
use snapline_store::settings::Settings;
use thiserror::Error;
use time::OffsetDateTime;

use crate::durable::{DurableError, Journal, Manifest, Registration, MANIFEST_VERSION};
use crate::{projects, ServiceError};

pub const THUMBNAIL_WIDTH: u32 = 320;
pub const COUNTER_KEY: &str = "counter";
pub const SAVED_TITLE: &str = "Screenshot saved";
pub const HISTORY_PENDING_TITLE: &str = "Saved locally; History pending";
pub const NOT_REPLACED_TITLE: &str = "Saved as a new copy";

#[derive(Clone)]
pub struct ServicePorts {
    pub codec: Arc<dyn ImageCodec>,
    pub clipboard: Arc<dyn Clipboard>,
    pub notifier: Arc<dyn Notifier>,
    pub sound: Arc<dyn Sound>,
    pub clock: Arc<dyn Clock>,
}

impl ServicePorts {
    pub fn new(
        codec: Arc<dyn ImageCodec>,
        clipboard: Arc<dyn Clipboard>,
        notifier: Arc<dyn Notifier>,
        sound: Arc<dyn Sound>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            codec,
            clipboard,
            notifier,
            sound,
            clock,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_local(&self) -> OffsetDateTime {
        OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc())
    }
}

pub trait SettingsAccess: Send + Sync {
    fn settings(&self) -> Result<Settings, ServiceError>;
    fn set_counter(&self, value: u32) -> Result<(), ServiceError>;
}

impl SettingsAccess for crate::Services {
    fn settings(&self) -> Result<Settings, ServiceError> {
        self.settings_snapshot()
    }

    fn set_counter(&self, value: u32) -> Result<(), ServiceError> {
        self.update_settings(&serde_json::json!({
            "general": { "counter": i64::from(value) }
        }))
        .map(|_| ())
    }
}

pub trait RandomSource: Send + Sync {
    fn chars(&self) -> String;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ThreadRandomSource;

impl RandomSource for ThreadRandomSource {
    fn chars(&self) -> String {
        naming::ThreadRandom.random_chars()
    }
}

struct NamingRandom<'a>(&'a dyn RandomSource);

impl TokenSource for NamingRandom<'_> {
    fn random_chars(&self) -> String {
        self.0.chars()
    }
}

#[derive(Debug, Clone)]
pub struct CaptureRequest {
    pub image: Image,
    pub source_app: Option<String>,
    pub window_title: String,
    pub(crate) workflow_save: bool,
    pub(crate) quiet: bool,
    pub project: Option<Arc<Project>>,
}

impl CaptureRequest {
    pub fn new(image: Image, source_app: Option<String>, window_title: impl Into<String>) -> Self {
        Self {
            image,
            source_app,
            window_title: window_title.into(),
            workflow_save: false,
            quiet: false,
            project: None,
        }
    }

    pub fn with_project(mut self, project: Option<Arc<Project>>) -> Self {
        self.project = project;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveOutcome {
    pub capture_id: Option<CaptureId>,
    pub path: Option<PathBuf>,
    pub file_name: Option<String>,
    pub bytes: i64,
    pub width: u32,
    pub height: u32,
    pub copied: bool,
    pub saved: bool,
    pub history_pending: bool,
    pub operation_id: Option<String>,
    pub next_counter: Option<u32>,
}

impl SaveOutcome {
    fn unsaved(copied: bool, width: u32, height: u32) -> Self {
        Self {
            capture_id: None,
            path: None,
            file_name: None,
            bytes: 0,
            width,
            height,
            copied,
            saved: false,
            history_pending: false,
            operation_id: None,
            next_counter: None,
        }
    }
}

#[derive(Debug, Error)]
pub enum SaveError {
    #[error("{0}")]
    Settings(String),
    #[error("{0}")]
    Codec(String),
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    History(String),
}

impl From<SaveError> for ServiceError {
    fn from(error: SaveError) -> Self {
        match error {
            SaveError::Settings(message) => Self::Internal(message),
            SaveError::Codec(message) | SaveError::Io(message) | SaveError::History(message) => {
                Self::Io(message)
            }
        }
    }
}

pub struct Saver {
    settings: Arc<dyn SettingsAccess>,
    ports: ServicePorts,
    thumbs_dir: PathBuf,
    journal: Journal,
    projects_dir: Option<PathBuf>,
    user_profile: PathBuf,
    random: Arc<dyn RandomSource>,
}

impl Saver {
    pub fn new(
        settings: Arc<dyn SettingsAccess>,
        ports: ServicePorts,
        thumbs_dir: impl Into<PathBuf>,
        pending_dir: impl Into<PathBuf>,
        user_profile: impl Into<PathBuf>,
    ) -> Self {
        Self {
            settings,
            ports,
            thumbs_dir: thumbs_dir.into(),
            journal: Journal::new(pending_dir),
            projects_dir: None,
            user_profile: user_profile.into(),
            random: Arc::new(ThreadRandomSource),
        }
    }

    pub fn with_journal(mut self, journal: Journal) -> Self {
        self.journal = journal;
        self
    }

    pub fn with_projects(mut self, directory: impl Into<PathBuf>) -> Self {
        self.projects_dir = Some(directory.into());
        self
    }

    fn keep_project(
        &self,
        operation_id: &str,
        project: Option<&Project>,
        image: &Image,
        encoded: &[u8],
    ) {
        let Some(root) = self.projects_dir.as_deref() else {
            return;
        };
        let project =
            project.filter(|project| !project.annotations.is_empty() && project.matches(image));
        let kept = match project {
            Some(project) => projects::save(
                root,
                operation_id,
                project,
                projects::file_hash(encoded),
                self.ports.codec.as_ref(),
            ),
            None => projects::remove(root, operation_id),
        };
        if let Err(error) = kept {
            tracing::warn!(%error, "the editable annotations could not be kept");
        }
    }

    pub fn revise(
        &self,
        repo: &mut HistoryRepo,
        capture_id: CaptureId,
        request: CaptureRequest,
    ) -> Result<SaveOutcome, SaveError> {
        let history = |error: HistoryError| SaveError::History(error.to_string());
        let capture = repo.get(capture_id).map_err(history)?;
        let target = capture.filter(|capture| capture.owned).and_then(|capture| {
            let path = PathBuf::from(&capture.path);
            let format = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
                "png" => ImageFormat::Png,
                "jpg" | "jpeg" => ImageFormat::Jpeg,
                "webp" => ImageFormat::WebP,
                _ => return None,
            };
            Some((path, format))
        });
        let Some((path, format)) = target else {
            return self.run(repo, request);
        };
        let settings = self
            .settings
            .settings()
            .map_err(|error| SaveError::Settings(error.to_string()))?;
        let general = &settings.general;
        let now = self.ports.clock.now_local();
        let created_at = now.unix_timestamp().saturating_mul(1000) + i64::from(now.millisecond());
        let quality = quality_for(format, general.lossy_quality);
        let image = &request.image;
        let flattened = match format {
            ImageFormat::Jpeg => Some(
                effects::flatten(image, effects::Color::WHITE)
                    .map_err(|error| SaveError::Codec(error.to_string()))?,
            ),
            _ => None,
        };
        let encoded = self
            .ports
            .codec
            .encode(flattened.as_ref().unwrap_or(image), format, quality)
            .map_err(|error| SaveError::Codec(error.to_string()))?;
        let bytes = i64::try_from(encoded.len())
            .map_err(|_| SaveError::Io("The encoded image is too large.".to_owned()))?;
        let operation_id = repo
            .operation_id(capture_id)
            .map_err(history)?
            .unwrap_or_else(|| Journal::operation_id(created_at, 0, &self.random.chars()));
        self.keep_project(&operation_id, request.project.as_deref(), image, &encoded);
        if let Err(error) = io::write_atomic(&path, &encoded) {
            tracing::warn!(%error, "the edited capture could not replace the original");
            self.ports.notifier.toast(Notice::new(
                NOT_REPLACED_TITLE,
                "The edit was saved as a new copy. The original is unchanged.".to_owned(),
            ));
            return self.run(repo, request);
        }
        repo.revise(NewRevision {
            capture_id,
            operation_id: &operation_id,
            bytes,
            width: i64::from(image.width()),
            height: i64::from(image.height()),
            created_at,
        })
        .map_err(history)?;
        let thumbnail = self
            .write_thumbnail(capture_id, image, quality)
            .map_err(|error| tracing::warn!(%error, "the thumbnail could not be written"))
            .ok();
        if general.notifications {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut notice = saved_notice(
                &path,
                &name,
                image.width(),
                image.height(),
                request.source_app.as_deref(),
                thumbnail,
            );
            notice.tag = Some(capture_tag(capture_id));
            self.ports.notifier.toast_rich(notice);
        }
        let copied = step_enabled(&general.default_workflow, WorkflowStepKind::CopyImage)
            && self.ports.clipboard.set_image(image).is_ok();
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        Ok(SaveOutcome {
            capture_id: Some(capture_id),
            file_name,
            bytes,
            width: image.width(),
            height: image.height(),
            path: Some(path),
            copied,
            saved: true,
            history_pending: false,
            operation_id: None,
            next_counter: None,
        })
    }

    pub fn pending_saves(&self) -> usize {
        self.journal.pending_count()
    }

    pub fn reconcile(&self, repo: &mut HistoryRepo) -> Vec<CaptureId> {
        let report = self.journal.reconcile(repo);
        if report.abandoned > 0 || report.rejected > 0 {
            tracing::warn!(
                abandoned = report.abandoned,
                rejected = report.rejected,
                "some interrupted saves could not be recovered"
            );
        }
        let mut ids = Vec::new();
        for (id, path) in report.registered {
            if let Err(error) = crate::thumbs::write_thumbnail(
                &path,
                &self.thumbs_dir,
                id,
                crate::thumbs::THUMBNAIL_QUALITY,
                self.ports.codec.as_ref(),
            ) {
                tracing::warn!(%error, "the thumbnail of a recovered capture could not be written");
            }
            ids.push(id);
        }
        ids
    }

    pub fn with_random_source(mut self, random: Arc<dyn RandomSource>) -> Self {
        self.random = random;
        self
    }

    pub fn run(
        &self,
        repo: &mut HistoryRepo,
        request: CaptureRequest,
    ) -> Result<SaveOutcome, SaveError> {
        let settings = self
            .settings
            .settings()
            .map_err(|error| SaveError::Settings(error.to_string()))?;
        let general = &settings.general;
        let now = self.ports.clock.now_local();
        let image = request.image;
        let copied = if !request.workflow_save
            && step_enabled(&general.default_workflow, WorkflowStepKind::CopyImage)
        {
            match self.ports.clipboard.set_image(&image) {
                Ok(()) => true,
                Err(error) => {
                    tracing::warn!(%error, "the capture could not be copied to the clipboard");
                    false
                }
            }
        } else {
            false
        };

        if !request.workflow_save
            && !step_enabled(&general.default_workflow, WorkflowStepKind::Save)
        {
            return Ok(SaveOutcome::unsaved(copied, image.width(), image.height()));
        }

        let counter = naming::next_counter(counter_from(general));
        let format = image_format(general.image_format);
        let quality = quality_for(format, general.lossy_quality);
        let folder = self.folder(general, request.source_app.as_deref(), now);
        let context = NameContext {
            app: request.source_app.clone(),
            window: request.window_title,
            timestamp: now,
            counter,
            width: image.width(),
            height: image.height(),
        };
        let source = NamingRandom(self.random.as_ref());
        let file_name = naming::file_name(
            &general.name_pattern,
            &context,
            &source,
            naming_format(format),
        );
        let file_name =
            naming::resolve_collision(&file_name, |candidate| folder.join(candidate).exists());
        let path = folder.join(&file_name);

        let flattened = match format {
            ImageFormat::Jpeg => Some(
                effects::flatten(&image, effects::Color::WHITE)
                    .map_err(|error| SaveError::Codec(error.to_string()))?,
            ),
            _ => None,
        };
        let encoded = self
            .ports
            .codec
            .encode(flattened.as_ref().unwrap_or(&image), format, quality)
            .map_err(|error| SaveError::Codec(error.to_string()))?;
        let bytes = i64::try_from(encoded.len())
            .map_err(|_| SaveError::Io("The encoded image is too large.".to_owned()))?;
        let created_at = now.unix_timestamp().saturating_mul(1000) + i64::from(now.millisecond());
        let operation_id = Journal::operation_id(created_at, counter, &self.random.chars());
        let manifest = Manifest {
            version: MANIFEST_VERSION,
            operation_id: operation_id.clone(),
            final_path: path.to_string_lossy().into_owned(),
            staged_path: Journal::staged_path(&path, &operation_id)
                .to_string_lossy()
                .into_owned(),
            bytes,
            width: i64::from(image.width()),
            height: i64::from(image.height()),
            source_app: request.source_app.clone(),
            created_at,
        };
        let committed =
            self.journal
                .commit(repo, &manifest, &encoded)
                .map_err(|error| match error {
                    DurableError::Write(error) => {
                        SaveError::Io(save_folder_message(&folder, &error))
                    }
                    DurableError::Crashed(point) => {
                        SaveError::Io(format!("The save was interrupted at {point:?}."))
                    }
                })?;

        self.keep_project(&operation_id, request.project.as_deref(), &image, &encoded);

        let next_counter = counter;
        if let Err(error) = self.settings.set_counter(next_counter) {
            tracing::warn!(%error, "the capture counter could not be saved");
        }

        let id = match committed.registration {
            Registration::Registered(id) => id,
            Registration::Pending => {
                if general.notifications && !request.quiet {
                    self.ports.notifier.toast(Notice::new(
                        HISTORY_PENDING_TITLE,
                        format!("{} is in {}", file_name, folder.display()),
                    ));
                }
                return Ok(SaveOutcome {
                    capture_id: None,
                    path: Some(path),
                    file_name: Some(file_name),
                    bytes,
                    width: image.width(),
                    height: image.height(),
                    copied,
                    saved: true,
                    history_pending: true,
                    operation_id: Some(operation_id.clone()),
                    next_counter: Some(next_counter),
                });
            }
        };

        let thumbnail = match self.write_thumbnail(id, &image, quality) {
            Ok(path) => Some(path),
            Err(error) => {
                tracing::warn!(%error, "the thumbnail could not be written");
                None
            }
        };

        if general.notifications && !request.quiet {
            let mut notice = saved_notice(
                &path,
                &file_name,
                image.width(),
                image.height(),
                request.source_app.as_deref(),
                thumbnail,
            );
            notice.tag = Some(capture_tag(id));
            self.ports.notifier.toast_rich(notice);
        }

        Ok(SaveOutcome {
            capture_id: Some(id),
            path: Some(path),
            file_name: Some(file_name),
            bytes,
            width: image.width(),
            height: image.height(),
            copied,
            saved: true,
            history_pending: false,
            operation_id: None,
            next_counter: Some(next_counter),
        })
    }

    fn folder(&self, general: &General, source_app: Option<&str>, now: OffsetDateTime) -> PathBuf {
        let mut folder = PathBuf::from(expand_profile(&general.save_folder, &self.user_profile));
        match general.subfolders {
            Subfolders::ByMonth => {
                folder.push(format!("{:04}-{:02}", now.year(), now.month() as u8))
            }
            Subfolders::ByDay => folder.push(format!(
                "{:04}-{:02}-{:02}",
                now.year(),
                now.month() as u8,
                now.day()
            )),
            Subfolders::ByApp => {
                folder.push(naming::sanitise_file_name(&naming::app_label(source_app)))
            }
            Subfolders::None => {}
        }
        folder
    }

    fn write_thumbnail(
        &self,
        id: CaptureId,
        image: &Image,
        quality: u8,
    ) -> Result<PathBuf, SaveError> {
        let thumbnail = scale_to_width(image, THUMBNAIL_WIDTH)?;
        let (bytes, extension) =
            match self
                .ports
                .codec
                .encode(&thumbnail, ImageFormat::WebP, quality)
            {
                Ok(bytes) => (bytes, "webp"),
                Err(CodecError::Unsupported) => {
                    let bytes = self
                        .ports
                        .codec
                        .encode(&thumbnail, ImageFormat::Jpeg, quality)
                        .map_err(|error| SaveError::Codec(error.to_string()))?;
                    (bytes, "jpg")
                }
                Err(error) => return Err(SaveError::Codec(error.to_string())),
            };
        let path = self.thumbs_dir.join(format!("{id}.{extension}"));
        io::write_atomic(&path, &bytes).map_err(|error| SaveError::Io(error.to_string()))?;
        Ok(path)
    }
}

pub fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut url = String::from(if text.starts_with('/') {
        "file://"
    } else {
        "file:///"
    });
    for character in text.chars() {
        match character {
            '\\' if cfg!(windows) => url.push('/'),
            ' ' => url.push_str("%20"),
            '#' => url.push_str("%23"),
            '%' => url.push_str("%25"),
            '?' => url.push_str("%3F"),
            other => url.push(other),
        }
    }
    url
}

pub fn capture_tag(id: i64) -> String {
    format!("capture-{id}")
}

fn saved_notice(
    path: &Path,
    file_name: &str,
    width: u32,
    height: u32,
    source_app: Option<&str>,
    thumbnail: Option<PathBuf>,
) -> RichNotice {
    let folder = path.parent();
    let folder_name = folder
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned());
    let mut detail = format!("{width}x{height}");
    if let Some(app) = source_app.filter(|app| !app.is_empty()) {
        detail.push_str(&format!(" from {app}"));
    }
    if let Some(name) = folder_name.filter(|name| !name.is_empty()) {
        detail.push_str(&format!(" in {name}"));
    }
    let image_url = file_url(path);
    let mut buttons = vec![NoticeButton::open("Open image", image_url.clone())];
    if let Some(folder) = folder {
        buttons.push(NoticeButton::open("Open folder", file_url(folder)));
    }
    RichNotice {
        title: SAVED_TITLE.to_owned(),
        lines: vec![file_name.to_owned(), detail],
        image: thumbnail,
        open: Some(image_url),
        buttons,
        tag: None,
    }
}

fn save_folder_message(folder: &Path, error: &std::io::Error) -> String {
    format!(
        "Snapline could not save the capture to {}. Check the save folder in Settings. Details: {error}",
        folder.display()
    )
}

pub fn expand_profile(value: &str, profile: &Path) -> String {
    let expanded = value.replace("%USERPROFILE%", &profile.to_string_lossy());
    if cfg!(windows) {
        expanded
    } else {
        expanded.replace('\\', "/")
    }
}

pub fn step_enabled(steps: &[WorkflowStep], kind: WorkflowStepKind) -> bool {
    steps.iter().any(|step| step.kind == kind && step.enabled)
}

pub fn counter_from(general: &General) -> u32 {
    general
        .extra
        .get(COUNTER_KEY)
        .and_then(toml::Value::as_integer)
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0)
}

fn image_format(format: SettingsImageFormat) -> ImageFormat {
    match format {
        SettingsImageFormat::Png => ImageFormat::Png,
        SettingsImageFormat::Jpeg => ImageFormat::Jpeg,
        SettingsImageFormat::Webp => ImageFormat::WebP,
    }
}

fn quality_for(format: ImageFormat, lossy_quality: u8) -> u8 {
    match format {
        ImageFormat::Png => 100,
        ImageFormat::Jpeg | ImageFormat::WebP => lossy_quality,
    }
}

fn naming_format(format: ImageFormat) -> NameFormat {
    match format {
        ImageFormat::Png => NameFormat::Png,
        ImageFormat::Jpeg => NameFormat::Jpeg,
        ImageFormat::WebP => NameFormat::WebP,
    }
}
pub fn scale_to_width(image: &Image, target: u32) -> Result<Image, SaveError> {
    let width = image.width();
    let height = image.height();
    let target = target.max(1);
    if width <= target {
        return Ok(image.clone());
    }
    let target_height = u32::try_from(
        (u64::from(height) * u64::from(target) + u64::from(width) / 2) / u64::from(width),
    )
    .map_err(|_| SaveError::Io("The thumbnail dimensions are not supported.".to_owned()))?
    .max(1);
    let mut output =
        Image::bgra(target, target_height).map_err(|error| SaveError::Io(error.to_string()))?;
    let source = image.pixels();
    let stride = image.stride();
    for y in 0..target_height {
        let start_y = u64::from(y) * u64::from(height) / u64::from(target_height);
        let end_y = (((u64::from(y) + 1) * u64::from(height) / u64::from(target_height))
            .max(start_y + 1))
        .min(u64::from(height));
        for x in 0..target {
            let start_x = u64::from(x) * u64::from(width) / u64::from(target);
            let end_x = (((u64::from(x) + 1) * u64::from(width) / u64::from(target))
                .max(start_x + 1))
            .min(u64::from(width));
            let mut sums = [0_u64; 4];
            let mut count = 0_u64;
            for source_y in start_y..end_y {
                let row = usize::try_from(source_y)
                    .map_err(|_| SaveError::Io("The thumbnail row is not supported.".to_owned()))?
                    .saturating_mul(stride);
                for source_x in start_x..end_x {
                    let offset = row
                        + usize::try_from(source_x)
                            .map_err(|_| {
                                SaveError::Io("The thumbnail column is not supported.".to_owned())
                            })?
                            .saturating_mul(4);
                    let pixel = source.get(offset..offset + 4).ok_or_else(|| {
                        SaveError::Io("The image buffer is too short for a thumbnail.".to_owned())
                    })?;
                    for channel in 0..4 {
                        sums[channel] += u64::from(pixel[channel]);
                    }
                    count += 1;
                }
            }
            let count = count.max(1);
            let pixel = [
                u8::try_from(sums[0] / count).unwrap_or(0),
                u8::try_from(sums[1] / count).unwrap_or(0),
                u8::try_from(sums[2] / count).unwrap_or(0),
                u8::try_from(sums[3] / count).unwrap_or(0),
            ];
            output
                .set_pixel(x, y, pixel)
                .map_err(|error| SaveError::Io(error.to_string()))?;
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    use snapline_core::ports::{ClipboardError, Notice};
    use snapline_store::history::{CaptureKind, HistoryFilter, HistoryRepo};
    use tempfile::TempDir;
    use time::macros::datetime;

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Call {
        format: ImageFormat,
        quality: u8,
        width: u32,
        height: u32,
    }

    struct FakeCodec {
        calls: Mutex<Vec<Call>>,
        fail: AtomicBool,
        webp: AtomicBool,
    }

    impl FakeCodec {
        fn new() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                fail: AtomicBool::new(false),
                webp: AtomicBool::new(true),
            }
        }

        fn calls(&self) -> Vec<Call> {
            self.calls.lock().expect("calls").clone()
        }
    }

    impl ImageCodec for FakeCodec {
        fn encode(
            &self,
            image: &Image,
            format: ImageFormat,
            quality: u8,
        ) -> Result<Vec<u8>, CodecError> {
            self.calls.lock().expect("calls").push(Call {
                format,
                quality,
                width: image.width(),
                height: image.height(),
            });
            if self.fail.load(Ordering::SeqCst) {
                return Err(CodecError::Encode("boom".to_owned()));
            }
            if format == ImageFormat::WebP && !self.webp.load(Ordering::SeqCst) {
                return Err(CodecError::Unsupported);
            }
            Ok(vec![7_u8; 32])
        }

        fn decode(&self, _bytes: &[u8]) -> Result<Image, CodecError> {
            Err(CodecError::Decode("not used".to_owned()))
        }
    }

    #[derive(Default)]
    struct FakeClipboard {
        images: AtomicUsize,
    }

    impl Clipboard for FakeClipboard {
        fn set_image(&self, _image: &Image) -> Result<(), ClipboardError> {
            self.images.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn set_text(&self, _text: &str) -> Result<(), ClipboardError> {
            Ok(())
        }

        fn get_image(&self) -> Result<Option<Image>, ClipboardError> {
            Ok(None)
        }
    }

    #[derive(Default)]
    struct FakeNotifier {
        notices: Mutex<Vec<RichNotice>>,
    }

    impl Notifier for FakeNotifier {
        fn toast(&self, notice: Notice) {
            self.notices.lock().expect("notices").push(RichNotice {
                title: notice.title,
                lines: vec![notice.body],
                ..RichNotice::default()
            });
        }

        fn toast_rich(&self, notice: RichNotice) {
            self.notices.lock().expect("notices").push(notice);
        }
    }

    #[derive(Default)]
    struct FakeSound {
        played: AtomicUsize,
    }

    impl Sound for FakeSound {
        fn play(&self, _sound: snapline_core::ports::SoundId) {
            self.played.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct FixedClock(OffsetDateTime);

    impl Clock for FixedClock {
        fn now_local(&self) -> OffsetDateTime {
            self.0
        }
    }

    struct FakeSettings {
        settings: Mutex<Settings>,
        counters: Mutex<Vec<u32>>,
    }

    impl FakeSettings {
        fn new(settings: Settings) -> Self {
            Self {
                settings: Mutex::new(settings),
                counters: Mutex::new(Vec::new()),
            }
        }

        fn snapshot(&self) -> Settings {
            self.settings.lock().expect("settings").clone()
        }

        fn counters(&self) -> Vec<u32> {
            self.counters.lock().expect("counters").clone()
        }
    }

    impl SettingsAccess for FakeSettings {
        fn settings(&self) -> Result<Settings, ServiceError> {
            Ok(self.snapshot())
        }

        fn set_counter(&self, value: u32) -> Result<(), ServiceError> {
            let mut settings = self.settings.lock().expect("settings");
            settings.general.extra.insert(
                COUNTER_KEY.to_owned(),
                toml::Value::Integer(i64::from(value)),
            );
            self.counters.lock().expect("counters").push(value);
            Ok(())
        }
    }

    struct Fixture {
        _directory: TempDir,
        settings: Arc<FakeSettings>,
        codec: Arc<FakeCodec>,
        clipboard: Arc<FakeClipboard>,
        notifier: Arc<FakeNotifier>,
        sound: Arc<FakeSound>,
        repo: HistoryRepo,
        thumbs: PathBuf,
        pending: PathBuf,
        profile: PathBuf,
    }

    fn fixed_time() -> OffsetDateTime {
        datetime!(2026-11-08 14:31:07 UTC)
    }

    fn image(width: u32, height: u32) -> Image {
        let mut image = Image::bgra(width, height).expect("image");
        for y in 0..height {
            for x in 0..width {
                let value = u8::try_from((x + y) % 256).unwrap_or(0);
                image.set_pixel(x, y, [value, 0, 0, 255]).expect("pixel");
            }
        }
        image
    }

    impl Fixture {
        fn new(settings: Settings) -> Self {
            let directory = tempfile::tempdir().expect("temp dir");
            let repo =
                HistoryRepo::open_write(&directory.path().join("history.db")).expect("history");
            let profile = directory.path().join("Profile");
            let thumbs = directory.path().join("thumbs");
            let pending = directory.path().join("pending");
            let settings = Arc::new(FakeSettings::new(settings));
            let codec = Arc::new(FakeCodec::new());
            let clipboard = Arc::new(FakeClipboard::default());
            let notifier = Arc::new(FakeNotifier::default());
            let sound = Arc::new(FakeSound::default());
            Self {
                _directory: directory,
                settings,
                codec,
                clipboard,
                notifier,
                sound,
                repo,
                thumbs,
                pending,
                profile,
            }
        }

        fn ports(&self) -> ServicePorts {
            ServicePorts::new(
                self.codec.clone(),
                self.clipboard.clone(),
                self.notifier.clone(),
                self.sound.clone(),
                Arc::new(FixedClock(fixed_time())),
            )
        }

        fn saver(&self) -> Saver {
            Saver::new(
                self.settings.clone(),
                self.ports(),
                self.thumbs.clone(),
                self.pending.clone(),
                self.profile.clone(),
            )
        }

        fn run(&mut self, request: CaptureRequest) -> Result<SaveOutcome, SaveError> {
            let saver = self.saver();
            saver.run(&mut self.repo, request)
        }

        fn default_request() -> CaptureRequest {
            CaptureRequest::new(
                image(1280, 720),
                Some("chrome.exe".to_owned()),
                "Pull-request-42",
            )
        }

        fn base_folder(&self) -> PathBuf {
            self.profile.join("Pictures").join("Snapline")
        }

        fn count(&self) -> usize {
            self.repo
                .page(HistoryFilter::All, None)
                .expect("page")
                .items
                .len()
        }
    }

    fn settings_with_folder() -> Settings {
        let mut settings = Settings::default();
        settings.general.save_folder = "%USERPROFILE%\\Pictures\\Snapline".to_owned();
        settings
    }

    fn annotated(image: &Image) -> Option<Arc<Project>> {
        let mut project = Project::plain(image.clone());
        project
            .annotations
            .push(snapline_core::annotate::Annotation::new(
                snapline_core::annotate::ShapeId(1),
                snapline_core::annotate::Shape::redact(snapline_core::geometry::Rect::ZERO),
            ));
        Some(Arc::new(project))
    }

    #[test]
    fn revising_a_capture_replaces_its_file_and_adds_a_revision() {
        let mut fixture = Fixture::new(Settings::default());
        let projects = fixture.profile.join("projects");
        let saver = fixture.saver().with_projects(projects.clone());
        let request = |width| CaptureRequest::new(image(width, 8), None, "shot").with_project(None);
        let first = saver.run(&mut fixture.repo, request(10)).expect("save");
        let id = first.capture_id.expect("id");
        let picture = image(12, 8);
        let edit =
            CaptureRequest::new(picture.clone(), None, "shot").with_project(annotated(&picture));

        let revised = saver.revise(&mut fixture.repo, id, edit).expect("revise");

        assert_eq!(revised.capture_id, Some(id));
        assert_eq!(revised.path, first.path);
        let capture = fixture.repo.get(id).expect("read").expect("capture");
        assert_eq!(capture.width, Some(12));
        assert_eq!(fixture.repo.revisions(id).expect("revisions").len(), 2);
        let queued = fixture.repo.next_text_job().expect("read").expect("queued");
        assert_eq!((queued.capture_id, queued.revision), (id, 2));
        let operation = fixture
            .repo
            .operation_id(id)
            .expect("read")
            .expect("operation");
        assert!(projects::exists(&projects, &operation));

        saver
            .revise(&mut fixture.repo, id, request(9))
            .expect("revise again");

        assert!(!projects::exists(&projects, &operation));
    }

    #[test]
    fn a_project_that_does_not_match_the_saved_picture_is_not_kept() {
        let mut fixture = Fixture::new(Settings::default());
        let projects = fixture.profile.join("projects");
        let saver = fixture.saver().with_projects(projects.clone());
        let request =
            CaptureRequest::new(image(10, 8), None, "shot").with_project(annotated(&image(20, 8)));

        let saved = saver.run(&mut fixture.repo, request).expect("save");

        let operation = fixture
            .repo
            .operation_id(saved.capture_id.expect("id"))
            .expect("read")
            .expect("operation");
        assert!(!projects::exists(&projects, &operation));
    }

    #[test]
    fn an_unwritable_save_folder_gives_a_message_with_the_folder_and_settings_hint() {
        let mut fixture = Fixture::new(settings_with_folder());
        std::fs::create_dir_all(&fixture.profile).expect("profile");
        std::fs::write(fixture.profile.join("Pictures"), b"not a folder").expect("blocker");
        let error = fixture
            .run(Fixture::default_request())
            .expect_err("save must fail");
        let SaveError::Io(message) = error else {
            panic!("expected an io error");
        };
        assert!(message.contains(&fixture.base_folder().display().to_string()));
        assert!(message.contains("Check the save folder in Settings"));
        assert!(message.contains("Details:"));
        assert_eq!(fixture.count(), 0);
    }

    #[test]
    fn the_default_pattern_and_month_subfolder_are_used() {
        let mut fixture = Fixture::new(settings_with_folder());
        let outcome = fixture.run(Fixture::default_request()).expect("save");
        assert!(outcome.saved);
        assert_eq!(
            outcome.file_name.as_deref(),
            Some("chrome_2026-11-08_14-31-07.png")
        );
        let path = outcome.path.as_ref().expect("path");
        let expected_folder = fixture.base_folder().join("2026-11");
        assert_eq!(path.parent(), Some(expected_folder.as_path()));
        assert!(path.is_file());
        assert_eq!(outcome.bytes, 32);
        assert_eq!(outcome.width, 1280);
        assert_eq!(outcome.height, 720);
        assert_eq!(fixture.count(), 1);
        assert_eq!(outcome.next_counter, Some(1));
        assert_eq!(fixture.settings.counters(), vec![1]);
        assert_eq!(
            fixture.settings.snapshot().general.extra.get(COUNTER_KEY),
            Some(&toml::Value::Integer(1))
        );
    }

    #[test]
    fn the_filename_uses_the_configured_pattern_and_counter() {
        let mut settings = settings_with_folder();
        settings.general.name_pattern = "{app}_{window}_{n}_{w}x{h}_{rand}".to_owned();
        settings
            .general
            .extra
            .insert(COUNTER_KEY.to_owned(), toml::Value::Integer(41));
        let mut fixture = Fixture::new(settings);
        let saver = Saver::new(
            fixture.settings.clone(),
            fixture.ports(),
            fixture.thumbs.clone(),
            fixture.pending.clone(),
            fixture.profile.clone(),
        )
        .with_random_source(Arc::new(FixedRandom::new("k3f9")));
        let outcome = saver
            .run(&mut fixture.repo, Fixture::default_request())
            .expect("save");
        assert_eq!(
            outcome.file_name.as_deref(),
            Some("chrome_Pull-request-42_0042_1280x720_k3f9.png")
        );
        assert_eq!(outcome.next_counter, Some(42));
    }

    struct FixedRandom(String);

    impl FixedRandom {
        fn new(value: &str) -> Self {
            Self(value.to_owned())
        }
    }

    impl RandomSource for FixedRandom {
        fn chars(&self) -> String {
            self.0.clone()
        }
    }

    #[test]
    fn every_subfolder_mode_is_honoured() {
        for (mode, suffix) in [
            (Subfolders::ByMonth, Some("2026-11")),
            (Subfolders::ByDay, Some("2026-11-08")),
            (Subfolders::ByApp, Some("chrome")),
            (Subfolders::None, None),
        ] {
            let mut settings = settings_with_folder();
            settings.general.subfolders = mode;
            let mut fixture = Fixture::new(settings);
            let outcome = fixture.run(Fixture::default_request()).expect("save");
            let expected = match suffix {
                Some(suffix) => fixture.base_folder().join(suffix),
                None => fixture.base_folder(),
            };
            assert_eq!(
                outcome.path.as_ref().and_then(|path| path.parent()),
                Some(expected.as_path()),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn the_image_format_and_lossy_quality_reach_the_codec() {
        for (format, extension) in [
            (SettingsImageFormat::Png, "png"),
            (SettingsImageFormat::Jpeg, "jpg"),
            (SettingsImageFormat::Webp, "webp"),
        ] {
            let mut settings = settings_with_folder();
            settings.general.image_format = format;
            settings.general.lossy_quality = 75;
            settings.general.name_pattern = "shot".to_owned();
            let mut fixture = Fixture::new(settings);
            let outcome = fixture.run(Fixture::default_request()).expect("save");
            let expected_name = format!("shot.{extension}");
            assert_eq!(outcome.file_name.as_deref(), Some(expected_name.as_str()));
            let calls = fixture.codec.calls();
            let expected_quality = match format {
                SettingsImageFormat::Png => 100,
                SettingsImageFormat::Jpeg | SettingsImageFormat::Webp => 75,
            };
            assert_eq!(calls[0].quality, expected_quality);
            assert_eq!(
                calls[0].format,
                match format {
                    SettingsImageFormat::Png => ImageFormat::Png,
                    SettingsImageFormat::Jpeg => ImageFormat::Jpeg,
                    SettingsImageFormat::Webp => ImageFormat::WebP,
                }
            );
        }
    }

    #[test]
    fn collisions_append_the_next_number() {
        let mut settings = settings_with_folder();
        settings.general.name_pattern = "shot".to_owned();
        let mut fixture = Fixture::new(settings);
        let folder = fixture.base_folder().join("2026-11");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("shot.png"), b"old").expect("old");
        std::fs::write(folder.join("shot (2).png"), b"old").expect("old");
        let outcome = fixture.run(Fixture::default_request()).expect("save");
        assert_eq!(outcome.file_name.as_deref(), Some("shot (3).png"));
        assert!(folder.join("shot (3).png").is_file());
    }

    #[test]
    fn copying_runs_only_when_the_step_is_on() {
        let mut fixture = Fixture::new(settings_with_folder());
        fixture.run(Fixture::default_request()).expect("save");
        assert_eq!(fixture.clipboard.images.load(Ordering::SeqCst), 1);
        assert!(
            fixture
                .run(Fixture::default_request())
                .expect("second")
                .copied
        );

        let mut settings = settings_with_folder();
        for step in &mut settings.general.default_workflow {
            if step.kind == WorkflowStepKind::CopyImage {
                step.enabled = false;
            }
        }
        let mut fixture = Fixture::new(settings);
        let outcome = fixture.run(Fixture::default_request()).expect("save");
        assert!(!outcome.copied);
        assert_eq!(fixture.clipboard.images.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn saving_is_skipped_when_the_save_step_is_off() {
        let mut settings = settings_with_folder();
        for step in &mut settings.general.default_workflow {
            if step.kind == WorkflowStepKind::Save {
                step.enabled = false;
            }
        }
        let mut fixture = Fixture::new(settings);
        let outcome = fixture.run(Fixture::default_request()).expect("run");
        assert!(!outcome.saved);
        assert_eq!(outcome.capture_id, None);
        assert_eq!(outcome.path, None);
        assert_eq!(outcome.next_counter, None);
        assert_eq!(fixture.count(), 0);
        assert!(fixture.notifier.notices.lock().expect("notices").is_empty());
        assert_eq!(fixture.clipboard.images.load(Ordering::SeqCst), 1);
        assert!(!fixture.base_folder().exists());
    }

    struct RefuseHistory;

    impl crate::durable::Faults for RefuseHistory {
        fn at(&self, point: crate::durable::FaultPoint) -> Option<crate::durable::Fault> {
            (point == crate::durable::FaultPoint::BeforeRegister)
                .then_some(crate::durable::Fault::Fail)
        }
    }

    fn portable_settings(fixture: &Fixture) -> Settings {
        let mut settings = Settings::default();
        settings.general.save_folder = fixture.base_folder().to_string_lossy().into_owned();
        settings.general.subfolders = Subfolders::None;
        settings
    }

    #[test]
    fn an_unavailable_history_reports_saved_locally_and_registers_later() {
        let mut fixture = Fixture::new(Settings::default());
        *fixture.settings.settings.lock().expect("settings") = portable_settings(&fixture);
        let saver = fixture.saver().with_journal(
            crate::durable::Journal::new(fixture.pending.clone())
                .with_faults(Arc::new(RefuseHistory)),
        );
        let outcome = saver
            .run(&mut fixture.repo, Fixture::default_request())
            .expect("save");
        assert!(outcome.saved);
        assert!(outcome.history_pending);
        assert_eq!(outcome.capture_id, None);
        let path = outcome.path.clone().expect("path");
        assert!(path.is_file());
        assert_eq!(fixture.count(), 0);
        assert_eq!(saver.pending_saves(), 1);
        {
            let notices = fixture.notifier.notices.lock().expect("notices");
            assert_eq!(notices.len(), 1);
            assert_eq!(notices[0].title, HISTORY_PENDING_TITLE);
        }

        let recovered = fixture.saver().reconcile(&mut fixture.repo);
        assert_eq!(recovered.len(), 1);
        assert_eq!(fixture.count(), 1);
        assert_eq!(fixture.saver().pending_saves(), 0);
        let recorded = fixture
            .repo
            .get(recovered[0])
            .expect("get")
            .expect("capture");
        assert_eq!(recorded.path, path.to_string_lossy());
        assert!(fixture.saver().reconcile(&mut fixture.repo).is_empty());
        assert_eq!(fixture.count(), 1);
    }

    #[test]
    fn a_successful_save_records_its_operation_and_first_revision() {
        let mut fixture = Fixture::new(Settings::default());
        *fixture.settings.settings.lock().expect("settings") = portable_settings(&fixture);
        let outcome = fixture.run(Fixture::default_request()).expect("save");
        assert!(!outcome.history_pending);
        let id = outcome.capture_id.expect("id");
        let revision = fixture
            .repo
            .current_revision(id)
            .expect("revision")
            .expect("present");
        assert_eq!(revision.revision, 1);
        assert_eq!(
            Some(revision.path.as_str()),
            outcome.path.as_ref().and_then(|path| path.to_str())
        );
        assert_eq!(fixture.saver().pending_saves(), 0);
        let leftovers: Vec<_> = std::fs::read_dir(fixture.base_folder())
            .expect("folder")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn a_failed_write_reports_failure_and_leaves_no_recovery_files() {
        let mut fixture = Fixture::new(Settings::default());
        *fixture.settings.settings.lock().expect("settings") = portable_settings(&fixture);
        std::fs::create_dir_all(fixture.base_folder().parent().expect("parent")).expect("parent");
        std::fs::write(fixture.base_folder(), b"not a folder").expect("blocker");
        let error = fixture
            .run(Fixture::default_request())
            .expect_err("must fail");
        assert!(matches!(error, SaveError::Io(_)));
        assert_eq!(fixture.count(), 0);
        assert_eq!(fixture.saver().pending_saves(), 0);
        assert!(fixture.settings.counters().is_empty());
    }

    #[test]
    fn a_saved_capture_is_recorded_thumbnailed_and_toasted() {
        let mut fixture = Fixture::new(settings_with_folder());
        let outcome = fixture.run(Fixture::default_request()).expect("save");
        let id = outcome.capture_id.expect("id");
        let recorded = fixture.repo.get(id).expect("get").expect("row");
        assert_eq!(
            recorded.path,
            outcome
                .path
                .as_ref()
                .expect("path")
                .to_string_lossy()
                .into_owned()
        );
        assert_eq!(recorded.bytes, 32);
        assert_eq!(recorded.kind, CaptureKind::Image);
        assert_eq!(recorded.source_app.as_deref(), Some("chrome.exe"));
        assert_eq!(
            recorded.created_at,
            fixed_time().unix_timestamp().saturating_mul(1000)
        );
        let thumbnail = fixture.thumbs.join(format!("{id}.webp"));
        assert!(thumbnail.is_file());
        let thumb_call = fixture
            .codec
            .calls()
            .into_iter()
            .find(|call| call.width == 320)
            .expect("thumbnail call");
        assert_eq!(thumb_call.height, 180);
        let notices = fixture.notifier.notices.lock().expect("notices");
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].title, "Screenshot saved");
        assert_eq!(
            notices[0].lines[0],
            outcome.file_name.as_deref().expect("file name")
        );
        assert!(notices[0].lines[1].contains(" from chrome.exe"));
        assert_eq!(notices[0].image.as_deref(), Some(thumbnail.as_path()));
        let image_url = file_url(outcome.path.as_deref().expect("path"));
        assert_eq!(notices[0].open.as_deref(), Some(image_url.as_str()));
        let labels: Vec<&str> = notices[0]
            .buttons
            .iter()
            .map(|button| button.label.as_str())
            .collect();
        assert_eq!(labels, ["Open image", "Open folder"]);
        assert_eq!(
            notices[0].tag.as_deref(),
            Some(format!("capture-{id}").as_str())
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn unix_paths_become_file_urls_with_three_slashes() {
        assert_eq!(
            file_url(Path::new("/home/aaron/My Shots/a#b.png")),
            "file:///home/aaron/My%20Shots/a%23b.png"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_saved_notice_describes_the_capture_and_escapes_nothing_itself() {
        let notice = saved_notice(
            Path::new("C:\\Shots\\My Folder\\a b.png"),
            "a b.png",
            1920,
            1080,
            Some("code.exe"),
            None,
        );
        assert_eq!(notice.lines[1], "1920x1080 from code.exe in My Folder");
        assert_eq!(notice.image, None);
        assert_eq!(
            notice.open.as_deref(),
            Some("file:///C:/Shots/My%20Folder/a%20b.png")
        );
        assert_eq!(
            notice.buttons[1],
            NoticeButton::open("Open folder", "file:///C:/Shots/My%20Folder".to_owned())
        );
    }

    #[test]
    fn a_capture_followed_by_an_upload_shows_no_capture_toast() {
        let mut fixture = Fixture::new(settings_with_folder());
        let mut request = Fixture::default_request();
        request.quiet = true;
        let outcome = fixture.run(request).expect("save");
        assert!(outcome.saved);
        assert!(fixture.notifier.notices.lock().expect("notices").is_empty());
    }

    #[test]
    fn notifications_are_silent_when_turned_off() {
        let mut settings = settings_with_folder();
        settings.general.notifications = false;
        let mut fixture = Fixture::new(settings);
        fixture.run(Fixture::default_request()).expect("save");
        assert!(fixture.notifier.notices.lock().expect("notices").is_empty());
    }

    #[test]
    fn a_codec_failure_leaves_no_file_row_or_counter_change() {
        let mut fixture = Fixture::new(settings_with_folder());
        fixture.codec.fail.store(true, Ordering::SeqCst);
        let error = fixture
            .run(Fixture::default_request())
            .expect_err("codec failure");
        assert!(matches!(error, SaveError::Codec(_)));
        assert_eq!(fixture.count(), 0);
        assert_eq!(fixture.settings.counters(), Vec::<u32>::new());
        assert!(!fixture.thumbs.exists());
        assert_eq!(fixture.clipboard.images.load(Ordering::SeqCst), 1);
        assert!(fixture.notifier.notices.lock().expect("notices").is_empty());
    }

    #[test]
    fn a_missing_webp_thumbnail_falls_back_to_jpeg() {
        let mut fixture = Fixture::new(settings_with_folder());
        fixture.codec.webp.store(false, Ordering::SeqCst);
        let outcome = fixture.run(Fixture::default_request()).expect("save");
        let id = outcome.capture_id.expect("id");
        assert!(fixture.thumbs.join(format!("{id}.jpg")).is_file());
        assert!(!fixture.thumbs.join(format!("{id}.webp")).exists());
    }

    #[test]
    fn scaling_keeps_the_aspect_ratio_and_never_enlarges() {
        let wide = scale_to_width(&image(1000, 500), 320).expect("scale");
        assert_eq!((wide.width(), wide.height()), (320, 160));
        let tiny = scale_to_width(&image(100, 50), 320).expect("scale");
        assert_eq!((tiny.width(), tiny.height()), (100, 50));
    }

    #[cfg(not(windows))]
    #[test]
    fn profile_tokens_are_expanded_with_forward_slashes_off_windows() {
        assert_eq!(
            expand_profile(
                "%USERPROFILE%\\Pictures\\Snapline",
                Path::new("/home/aaron")
            ),
            "/home/aaron/Pictures/Snapline"
        );
    }

    #[cfg(windows)]
    #[test]
    fn profile_tokens_are_expanded_in_the_save_folder() {
        assert_eq!(
            expand_profile(
                "%USERPROFILE%\\Pictures\\Snapline",
                Path::new("C:\\Users\\Aaron")
            ),
            "C:\\Users\\Aaron\\Pictures\\Snapline"
        );
        assert_eq!(
            expand_profile("D:\\Shots", Path::new("C:\\Users\\Aaron")),
            "D:\\Shots"
        );
    }

    #[test]
    fn the_counter_is_read_from_the_general_extra_table() {
        let mut general = General::default();
        assert_eq!(counter_from(&general), 0);
        general
            .extra
            .insert(COUNTER_KEY.to_owned(), toml::Value::Integer(9999));
        assert_eq!(counter_from(&general), 9999);
        general
            .extra
            .insert(COUNTER_KEY.to_owned(), toml::Value::Integer(-1));
        assert_eq!(counter_from(&general), 0);
    }
}
