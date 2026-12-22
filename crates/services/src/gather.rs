use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::OnceLock;
use std::time::Duration;

use crate::clipboard_upload::{ConfirmHost, Confirmation};
use crate::dto::upload::UploadReq;
use crate::{ServiceError, Services};

pub const QUIET: Duration = Duration::from_millis(600);
const CONFIRM_ABOVE: usize = 10;

pub struct Gatherer {
    sender: Sender<Vec<PathBuf>>,
}

impl Gatherer {
    pub fn start(
        quiet: Duration,
        submit: impl Fn(Vec<PathBuf>) + Send + 'static,
    ) -> Result<Self, ServiceError> {
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("snapline-gather".to_owned())
            .spawn(move || run(&receiver, quiet, &submit))
            .map_err(|error| ServiceError::Internal(error.to_string()))?;
        Ok(Self { sender })
    }

    pub fn offer(&self, paths: Vec<PathBuf>) {
        if !paths.is_empty() && self.sender.send(paths).is_err() {
            tracing::warn!("files could not be queued for upload");
        }
    }
}

static INSTALLED: OnceLock<Gatherer> = OnceLock::new();

pub fn install(gatherer: Gatherer) -> Result<(), ServiceError> {
    INSTALLED
        .set(gatherer)
        .map_err(|_| ServiceError::Internal("File gathering is already installed.".to_owned()))
}

pub fn offer(paths: Vec<PathBuf>) {
    match INSTALLED.get() {
        Some(gatherer) => gatherer.offer(paths),
        None => tracing::warn!("files cannot be uploaded here yet"),
    }
}

fn run(receiver: &Receiver<Vec<PathBuf>>, quiet: Duration, submit: &dyn Fn(Vec<PathBuf>)) {
    while let Ok(mut paths) = receiver.recv() {
        while let Ok(more) = receiver.recv_timeout(quiet) {
            paths.extend(more);
        }
        let mut seen = HashSet::new();
        paths.retain(|path| seen.insert(path.clone()));
        submit(paths);
    }
}

pub fn upload_paths(
    services: &Services,
    confirm: &dyn ConfirmHost,
    paths: Vec<PathBuf>,
) -> Result<(), ServiceError> {
    let files = crate::intake::expand_folders(paths)?;
    if !confirmed(confirm, files.len())? {
        return Ok(());
    }
    upload_now(services, files)
}

pub fn upload_now(services: &Services, files: Vec<PathBuf>) -> Result<(), ServiceError> {
    services
        .upload()
        .handle(UploadReq::UploadPaths {
            paths: files
                .into_iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
        })
        .map(|_| ())
}

fn confirmed(confirm: &dyn ConfirmHost, count: usize) -> Result<bool, ServiceError> {
    if count <= CONFIRM_ABOVE {
        return Ok(true);
    }
    confirm
        .confirm(&format!("Upload {count} files?"))
        .map(|answer| answer == Confirmation::Upload)
        .map_err(|error| ServiceError::Internal(error.to_string()))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::clipboard_upload::ConfirmError;

    struct Answer(Confirmation, AtomicUsize);

    impl ConfirmHost for Answer {
        fn confirm(&self, _message: &str) -> Result<Confirmation, ConfirmError> {
            self.1.fetch_add(1, Ordering::SeqCst);
            Ok(self.0)
        }
    }

    #[test]
    fn paths_offered_close_together_become_one_batch_without_repeats() {
        let (sender, receiver) = mpsc::channel();
        let gatherer = Gatherer::start(Duration::from_millis(200), move |paths| {
            let _ = sender.send(paths);
        })
        .expect("gatherer");

        gatherer.offer(vec![PathBuf::from("a")]);
        gatherer.offer(vec![PathBuf::from("b"), PathBuf::from("a")]);

        assert_eq!(
            receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("batch"),
            vec![PathBuf::from("a"), PathBuf::from("b")]
        );
    }

    #[test]
    fn only_more_than_ten_files_ask_first() {
        let no = Answer(Confirmation::Cancel, AtomicUsize::new(0));

        assert!(confirmed(&no, 10).expect("ten"));
        assert_eq!(no.1.load(Ordering::SeqCst), 0);
        assert!(!confirmed(&no, 11).expect("eleven"));
        assert_eq!(no.1.load(Ordering::SeqCst), 1);
    }
}
