use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{bounded, RecvTimeoutError, Sender};
use snapline_core::image::Image;
use snapline_core::ports::Notice;

use crate::capture::{self, CaptureRequestKind};
use crate::saver::CaptureRequest;
use crate::{worker, ServiceError, Services};

const FAILURE_LIMIT: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub target: CaptureRequestKind,
    pub interval: Duration,
    pub skip_unchanged: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub running: bool,
    pub saved: u32,
    pub skipped: u32,
    pub error: Option<String>,
}

pub trait AutoSaver: Send + Sync {
    fn save(&self, image: Image) -> Result<(), ServiceError>;
}

impl AutoSaver for worker::Handle {
    fn save(&self, image: Image) -> Result<(), ServiceError> {
        self.save_capture(CaptureRequest::new(
            image,
            Some("Snapline".to_owned()),
            "Auto capture",
        ))
        .map(|_| ())
    }
}

struct Run {
    stop: Sender<()>,
    status: Arc<Mutex<Status>>,
}

impl Run {
    fn start(
        mut shoot: impl FnMut() -> Result<Image, ServiceError> + Send + 'static,
        saver: Arc<dyn AutoSaver>,
        interval: Duration,
        skip_unchanged: bool,
    ) -> Self {
        let (stop, stopped) = bounded::<()>(1);
        let status = Arc::new(Mutex::new(Status {
            running: true,
            ..Status::default()
        }));
        let shared = Arc::clone(&status);
        thread::spawn(move || {
            let mut previous: Option<Image> = None;
            let mut failures = 0;
            loop {
                let outcome = shoot().and_then(|image| {
                    if skip_unchanged && previous.as_ref() == Some(&image) {
                        return Ok(false);
                    }
                    let kept = skip_unchanged.then(|| image.clone());
                    saver.save(image)?;
                    previous = kept;
                    Ok(true)
                });
                {
                    let mut status = lock(&shared);
                    match outcome {
                        Ok(true) => {
                            status.saved += 1;
                            status.error = None;
                            failures = 0;
                        }
                        Ok(false) => {
                            status.skipped += 1;
                            status.error = None;
                            failures = 0;
                        }
                        Err(error) => {
                            tracing::warn!(%error, "an automatic capture failed");
                            status.error = Some(error.to_string());
                            failures += 1;
                        }
                    }
                }
                if failures >= FAILURE_LIMIT {
                    break;
                }
                if stopped.recv_timeout(interval) != Err(RecvTimeoutError::Timeout) {
                    break;
                }
            }
            lock(&shared).running = false;
        });
        Self { stop, status }
    }

    fn stop(&self) {
        let _ = self.stop.try_send(());
        lock(&self.status).running = false;
    }

    fn status(&self) -> Status {
        lock(&self.status).clone()
    }
}

static SAVER: OnceLock<Arc<dyn AutoSaver>> = OnceLock::new();
static RUN: Mutex<Option<Run>> = Mutex::new(None);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn install(saver: Arc<dyn AutoSaver>) {
    let _ = SAVER.set(saver);
}

pub fn choose_region() -> Result<bool, ServiceError> {
    capture::installed()?.choose_auto_region()
}

pub fn start(services: &Services, options: Options) -> Result<(), ServiceError> {
    let saver = SAVER.get().cloned().ok_or(ServiceError::NotYet)?;
    let service = capture::installed()?;
    let mut run = lock(&RUN);
    if run.as_ref().is_some_and(|run| run.status().running) {
        return Ok(());
    }
    let target = options.target;
    *run = Some(Run::start(
        move || service.quiet_shot(target),
        saver,
        options.interval,
        options.skip_unchanged,
    ));
    if let Some(notifier) = services.notifier() {
        notifier.toast(Notice::new(
            "Auto capture started",
            "Stop it from the Tools page.",
        ));
    }
    Ok(())
}

pub fn stop() {
    if let Some(run) = lock(&RUN).as_ref() {
        run.stop();
    }
}

pub fn status() -> Status {
    lock(&RUN).as_ref().map(Run::status).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[derive(Default)]
    struct Saved(Mutex<u32>);

    impl AutoSaver for Saved {
        fn save(&self, _image: Image) -> Result<(), ServiceError> {
            *lock(&self.0) += 1;
            Ok(())
        }
    }

    fn wait_for(run: &Run, done: impl Fn(&Status) -> bool) -> Status {
        let started = Instant::now();
        loop {
            let status = run.status();
            if done(&status) || started.elapsed() > Duration::from_secs(5) {
                return status;
            }
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn image() -> Result<Image, ServiceError> {
        Image::bgra(2, 2).map_err(|error| ServiceError::Invalid(error.to_string()))
    }

    #[test]
    fn unchanged_frames_are_saved_once() {
        let saved = Arc::new(Saved::default());
        let run = Run::start(image, saved.clone(), Duration::from_millis(1), true);
        let status = wait_for(&run, |status| status.skipped >= 3);
        run.stop();
        assert_eq!(status.saved, 1);
        assert_eq!(*lock(&saved.0), 1);
    }

    #[test]
    fn every_frame_is_saved_when_not_skipping() {
        let saved = Arc::new(Saved::default());
        let run = Run::start(image, saved, Duration::from_millis(1), false);
        let status = wait_for(&run, |status| status.saved >= 3);
        run.stop();
        assert!(status.saved >= 3);
        assert!(!run.status().running);
    }

    #[test]
    fn repeated_failures_stop_the_run() {
        let saved = Arc::new(Saved::default());
        let run = Run::start(
            || Err(ServiceError::NotYet),
            saved,
            Duration::from_millis(1),
            false,
        );
        let status = wait_for(&run, |status| !status.running);
        assert!(!status.running);
        assert!(status.error.is_some());
    }
}
