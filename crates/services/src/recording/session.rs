use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};
use snapline_core::ffmpeg_args::{
    self, AudioSource, GifCaptureRequest, GifConvertRequest, GifSettings, VideoFormat,
    VideoFrameRate, VideoQuality, VideoRequest,
};
use snapline_core::ports::OverlayTheme;
use snapline_core::record_place;
use snapline_core::recording::{RecordingEvent, RecordingMachine, RecordingState, RecordingTarget};

use crate::AppEvent;

use super::journal::Entry;
use super::notices::mark_reported;
use super::{
    remove_file, status_dto, AudioOptions, AudioSession, BorderHandle, BorderRequest,
    ControlsHandle, ControlsRequest, Event, EventSink, FfmpegExit, FfmpegProcess, FfmpegRunner,
    PickedTarget, RecordError, RecordStatus, RecordedFile, RecordedKind, RecordingPorts,
    SessionOutcome, TICK,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SessionMode {
    Save,
    Temporary,
}

#[derive(Debug, Clone)]
pub(super) struct SessionSettings {
    pub(super) ffmpeg: PathBuf,
    pub(super) frame_rate: VideoFrameRate,
    pub(super) quality: VideoQuality,
    pub(super) video_kbps: Option<u32>,
    pub(super) audio_kbps: Option<u32>,
    pub(super) format: VideoFormat,
    pub(super) gif: GifSettings,
    pub(super) border: bool,
    pub(super) cursor: bool,
    pub(super) camera: Option<ffmpeg_args::CameraOverlay>,
    pub(super) delay_seconds: u8,
    pub(super) limit_ms: Option<u64>,
    pub(super) audio: AudioOptions,
    pub(super) theme: OverlayTheme,
}

pub(super) struct SessionPlan {
    pub(super) kind: RecordedKind,
    pub(super) mode: SessionMode,
    pub(super) target: PickedTarget,
    pub(super) output: PathBuf,
    pub(super) converted: Option<PathBuf>,
    pub(super) recovery: PathBuf,
    pub(super) journal: PathBuf,
    pub(super) settings: SessionSettings,
}

pub(super) enum Command {
    Stop,
    TogglePause,
    Cancel,
}

enum Ended {
    Stopped(u64),
    Cancelled,
}

#[derive(Clone)]
pub(super) struct SessionControl {
    stop: Sender<Command>,
    status: Arc<Mutex<RecordStatus>>,
}

impl SessionControl {
    pub(super) fn stop(&self) {
        let _ = self.stop.try_send(Command::Stop);
    }

    pub(super) fn toggle_pause(&self) {
        let _ = self.stop.try_send(Command::TogglePause);
    }

    pub(super) fn cancel(&self) {
        let _ = self.stop.try_send(Command::Cancel);
    }

    pub(super) fn status(&self) -> RecordStatus {
        status_lock(&self.status).clone()
    }

    pub(super) fn is_active(&self) -> bool {
        self.status().state.is_active()
    }
}

pub(super) struct Session {
    control: SessionControl,
    results: Receiver<Result<SessionOutcome, RecordError>>,
    thread: Option<JoinHandle<()>>,
}

impl Session {
    pub(super) fn start(plan: SessionPlan, ports: RecordingPorts) -> Result<Self, RecordError> {
        if plan.target.rect.is_empty() {
            return Err(RecordError::NoTarget);
        }
        let status = Arc::new(Mutex::new(RecordStatus {
            state: RecordingState::Idle,
            kind: Some(plan.kind),
            elapsed_ms: 0,
            width: plan.target.width(),
            height: plan.target.height(),
            duration_ms: 0,
            capture_id: None,
            path: None,
            error: None,
        }));
        let mut machine = RecordingMachine::new();
        machine
            .apply(RecordingEvent::Start {
                target: plan.target.recording_target(),
                output: plan.output.clone(),
            })
            .map_err(|error| RecordError::Invalid(error.to_string()))?;
        publish(&status, &machine, ports.events.as_ref());
        let (commands, inbox) = unbounded();
        let (results, receiver) = bounded(1);
        let thread_status = Arc::clone(&status);
        let thread_ports = ports.clone();
        let stop_commands = commands.clone();
        let stop: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = stop_commands.try_send(Command::Stop);
        });
        let cancel_commands = commands.clone();
        let cancel: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = cancel_commands.try_send(Command::Cancel);
        });
        let pause_commands = commands.clone();
        let pause: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let _ = pause_commands.try_send(Command::TogglePause);
        });
        let thread = thread::Builder::new()
            .name("snapline-recorder".to_owned())
            .spawn(move || {
                let outcome = run_session(
                    &plan,
                    &thread_ports,
                    &mut machine,
                    &thread_status,
                    &inbox,
                    Callbacks {
                        stop,
                        cancel,
                        pause,
                    },
                );
                let outcome = match outcome {
                    Err(error) => Err(finish_failed_session(
                        &plan,
                        &thread_ports,
                        &mut machine,
                        &thread_status,
                        error,
                    )),
                    ok => ok,
                };
                journal_entry(&plan).remove(&plan.journal);
                let _ = results.send(outcome);
            })
            .map_err(|error| RecordError::Invalid(error.to_string()))?;
        Ok(Self {
            control: SessionControl {
                stop: commands,
                status,
            },
            results: receiver,
            thread: Some(thread),
        })
    }

    pub(super) fn control(&self) -> SessionControl {
        self.control.clone()
    }

    pub(super) fn wait(mut self) -> Result<SessionOutcome, RecordError> {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        match self.results.recv() {
            Ok(result) => result,
            Err(_) => Err(RecordError::Invalid(
                "The recorder stopped before it finished.".to_owned(),
            )),
        }
    }
}

fn journal_entry(plan: &SessionPlan) -> Entry {
    Entry::new(
        plan.kind,
        &plan.output,
        plan.converted.as_deref(),
        plan.target.width(),
        plan.target.height(),
        plan.target.title(),
    )
}

struct Callbacks {
    stop: Arc<dyn Fn() + Send + Sync>,
    cancel: Arc<dyn Fn() + Send + Sync>,
    pause: Arc<dyn Fn() + Send + Sync>,
}

struct Segments<'a> {
    plan: &'a SessionPlan,
    ports: &'a RecordingPorts,
    target: RecordingTarget,
    output_index: u32,
    paths: Vec<PathBuf>,
}

impl Segments<'_> {
    fn next_path(&self) -> PathBuf {
        match self.paths.len() {
            0 => self.plan.output.clone(),
            count => sibling(&self.plan.output, &format!("part{count}")),
        }
    }

    fn start(&mut self, resources: &mut SessionResources) -> Result<(), RecordError> {
        let pipes = if self.plan.settings.audio.enabled() && self.plan.kind == RecordedKind::Video {
            let session = self
                .ports
                .audio
                .start(&self.plan.settings.audio)
                .map_err(|error| RecordError::Audio(error.to_string()))?;
            let mut pipes = session.pipes();
            for pipe in &mut pipes {
                pipe.volume = match pipe.source {
                    AudioSource::System => self.plan.settings.audio.system_volume,
                    AudioSource::Microphone => self.plan.settings.audio.microphone_volume,
                };
            }
            resources.audio = Some(session);
            pipes
        } else {
            Vec::new()
        };
        let output = self.next_path();
        let settings = &self.plan.settings;
        let command = match self.plan.kind {
            RecordedKind::Video => ffmpeg_args::video_command(&VideoRequest {
                ffmpeg: settings.ffmpeg.clone(),
                target: self.target,
                output: output.clone(),
                output_index: self.output_index,
                format: settings.format,
                encoder: self
                    .ports
                    .ffmpeg
                    .best_encoder(&settings.ffmpeg, settings.format),
                frame_rate: settings.frame_rate,
                quality: settings.quality,
                video_kbps: settings.video_kbps,
                audio_kbps: settings.audio_kbps,
                audio: pipes,
                cursor: settings.cursor,
                camera: settings.camera.as_ref().and_then(|camera| {
                    let device = self.ports.media.camera_device(&camera.device)?;
                    Some(ffmpeg_args::CameraOverlay {
                        device,
                        ..camera.clone()
                    })
                }),
            })
            .map_err(|error| RecordError::Invalid(error.to_string()))?,
            RecordedKind::Gif => ffmpeg_args::gif_capture_command(&GifCaptureRequest {
                ffmpeg: settings.ffmpeg.clone(),
                target: self.target,
                output: output.clone(),
                output_index: self.output_index,
                frame_rate: settings.gif.frame_rate,
                cursor: settings.cursor,
            })
            .map_err(|error| RecordError::Invalid(error.to_string()))?,
        };
        let command = ffmpeg_args::crash_safe(
            command,
            self.ports.ffmpeg.supports_hybrid_mp4(&settings.ffmpeg),
        );
        let process = self
            .ports
            .ffmpeg
            .start(command)
            .map_err(|error| RecordError::FfmpegStart(error.to_string()))?;
        resources.ffmpeg = Some(process);
        self.paths.push(output);
        Ok(())
    }

    fn join(&self) -> Result<(), RecordError> {
        if self.paths.len() < 2 {
            return Ok(());
        }
        let output = &self.plan.output;
        let written: Vec<&PathBuf> = self
            .paths
            .iter()
            .filter(|path| std::fs::metadata(path).is_ok_and(|meta| meta.len() > 0))
            .collect();
        let failed = |detail: String| {
            RecordError::Join(format!(
                "{detail} The parts were kept next to {}.",
                output.display()
            ))
        };
        match written.as_slice() {
            [] => return Err(failed("Nothing was written.".to_owned())),
            [only] => {
                if *only != output {
                    std::fs::rename(only, output).map_err(|error| failed(error.to_string()))?;
                }
            }
            parts => {
                let list = output.with_extension("txt");
                let entries: String = parts
                    .iter()
                    .filter_map(|path| path.file_name())
                    .map(|name| format!("file '{}'\n", name.to_string_lossy()))
                    .collect();
                std::fs::write(&list, entries).map_err(|error| failed(error.to_string()))?;
                let joined = sibling(output, "joined");
                let container = match self.plan.kind {
                    RecordedKind::Video => self.plan.settings.format.container(),
                    RecordedKind::Gif => "mp4",
                };
                let command = ffmpeg_args::concat_command(
                    &self.plan.settings.ffmpeg,
                    &list,
                    &joined,
                    container,
                )
                .map_err(|error| failed(error.to_string()))?;
                let exit = self
                    .ports
                    .ffmpeg
                    .start(command)
                    .and_then(|mut process| process.wait());
                remove_file(&list);
                let exit = exit.map_err(|error| failed(error.to_string()))?;
                if !exit.success {
                    remove_file(&joined);
                    return Err(failed(ffmpeg_reason(&exit.message)));
                }
                std::fs::rename(&joined, output).map_err(|error| failed(error.to_string()))?;
            }
        }
        self.remove_parts();
        Ok(())
    }

    fn remove_parts(&self) {
        for path in self.paths.iter().skip(1) {
            remove_file(path);
        }
    }
}

pub(super) fn sibling(path: &Path, label: &str) -> PathBuf {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("mp4");
    path.with_extension(format!("{label}.{extension}"))
}

#[derive(Default)]
struct SessionResources {
    border: Option<Box<dyn BorderHandle>>,
    controls: Option<Box<dyn ControlsHandle>>,
    audio: Option<Box<dyn AudioSession>>,
    ffmpeg: Option<Box<dyn FfmpegProcess>>,
}

impl SessionResources {
    fn close_controls_border_and_audio(&mut self) {
        if let Some(mut controls) = self.controls.take() {
            controls.close();
        }
        if let Some(mut border) = self.border.take() {
            border.close();
        }
        if let Some(mut audio) = self.audio.take() {
            audio.stop();
        }
    }

    fn set_paused(&mut self, paused: bool) {
        if let Some(controls) = self.controls.as_mut() {
            controls.set_paused(paused);
        }
    }

    fn pause_capture(&mut self) -> Result<FfmpegExit, RecordError> {
        if let Some(mut audio) = self.audio.take() {
            audio.stop();
        }
        self.stop_ffmpeg()
    }

    fn abort(&mut self) {
        self.close_controls_border_and_audio();
        if let Some(mut ffmpeg) = self.ffmpeg.take() {
            let _ = ffmpeg.kill();
        }
    }

    fn stop_ffmpeg(&mut self) -> Result<FfmpegExit, RecordError> {
        match self.ffmpeg.take() {
            Some(mut ffmpeg) => ffmpeg
                .stop()
                .map_err(|error| RecordError::Stop(error.to_string())),
            None => Ok(FfmpegExit::success()),
        }
    }
}

impl Drop for SessionResources {
    fn drop(&mut self) {
        self.abort();
    }
}

pub(super) fn finish_failed_session(
    plan: &SessionPlan,
    ports: &RecordingPorts,
    machine: &mut RecordingMachine,
    status: &Arc<Mutex<RecordStatus>>,
    error: RecordError,
) -> RecordError {
    let cancelled = matches!(error, RecordError::Cancelled);
    let keep =
        plan.mode == SessionMode::Save && !cancelled && !matches!(error, RecordError::Join(_));
    let recording = [plan.converted.as_deref(), Some(plan.output.as_path())]
        .into_iter()
        .flatten()
        .find(|path| keep && has_content(path));
    let error = match recording {
        Some(path) => {
            let kept = recover(path, &plan.recovery);
            with_note(
                error,
                &format!("The recording was kept at {}.", kept.display()),
            )
        }
        None => {
            if !matches!(error, RecordError::Join(_)) {
                remove_file(&plan.output);
            }
            if let Some(converted) = &plan.converted {
                remove_file(converted);
            }
            error
        }
    };
    if cancelled {
        ports.publisher.cancelled();
    } else {
        let message = error.to_string();
        ports.publisher.failed(&message);
        mark_reported(&message);
        if !machine.state().is_terminal() {
            let _ = machine.apply(RecordingEvent::Failed(message));
            publish(status, machine, ports.events.as_ref());
        }
    }
    error
}

pub(super) fn has_content(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.len() > 0)
}

pub(super) fn recover(path: &Path, folder: &Path) -> PathBuf {
    let Some(name) = path.file_name() else {
        return path.to_path_buf();
    };
    let target = folder.join(name);
    if std::fs::create_dir_all(folder).is_err() || target.exists() {
        return path.to_path_buf();
    }
    if std::fs::rename(path, &target).is_ok() {
        return target;
    }
    if std::fs::copy(path, &target).is_ok() {
        remove_file(path);
        return target;
    }
    remove_file(&target);
    path.to_path_buf()
}

fn with_note(error: RecordError, note: &str) -> RecordError {
    let add = |text: String| format!("{text} {note}");
    match error {
        RecordError::Border(text) => RecordError::Border(add(text)),
        RecordError::Audio(text) => RecordError::Audio(add(text)),
        RecordError::FfmpegStart(text) => RecordError::FfmpegStart(add(text)),
        RecordError::Stop(text) => RecordError::Stop(add(text)),
        RecordError::Ffmpeg(text) => RecordError::Ffmpeg(add(text)),
        RecordError::FfmpegStopped(text) => RecordError::FfmpegStopped(add(text)),
        RecordError::Join(text) => RecordError::Join(add(text)),
        RecordError::Convert(text) => RecordError::Convert(add(text)),
        RecordError::Save(text) => RecordError::Save(add(text)),
        RecordError::Invalid(text) => RecordError::Invalid(add(text)),
        other => other,
    }
}

fn run_session(
    plan: &SessionPlan,
    ports: &RecordingPorts,
    machine: &mut RecordingMachine,
    status: &Arc<Mutex<RecordStatus>>,
    inbox: &Receiver<Command>,
    callbacks: Callbacks,
) -> Result<SessionOutcome, RecordError> {
    let mut resources = SessionResources::default();
    let outputs = ports.ffmpeg.outputs();
    let (output_index, target) = if outputs.is_empty() {
        (0, plan.target.recording_target())
    } else {
        let placed = record_place::place(plan.target.rect, &outputs)
            .map_err(|error| RecordError::Invalid(error.to_string()))?;
        (
            placed.output_index,
            plan.target.recording_target_at(placed.rect),
        )
    };
    if plan.settings.border {
        let border = ports
            .border
            .show(&BorderRequest {
                rect: plan.target.rect,
                monitor: plan.target.monitor,
                theme: plan.settings.theme,
            })
            .map_err(|error| RecordError::Border(error.to_string()))?;
        resources.border = Some(border);
    }
    if plan.settings.delay_seconds > 0 {
        if let Err(error) = ports.countdown.run(plan.settings.delay_seconds) {
            tracing::warn!(%error, "could not show the recording countdown");
        }
        if inbox
            .try_iter()
            .any(|command| !matches!(command, Command::TogglePause))
        {
            return discard(plan, ports, machine, status, &mut resources);
        }
    }
    match ports.controls.show(&ControlsRequest {
        rect: plan.target.rect,
        monitor: plan.target.monitor,
        theme: plan.settings.theme,
        stop: callbacks.stop,
        cancel: callbacks.cancel,
        pause: callbacks.pause,
    }) {
        Ok(controls) => resources.controls = Some(controls),
        Err(error) => tracing::warn!(%error, "could not show the recording controls"),
    }
    let mut segments = Segments {
        plan,
        ports,
        target,
        output_index,
        paths: Vec::new(),
    };
    let mut entry = journal_entry(plan);
    entry.write(&plan.journal);
    segments.start(&mut resources)?;
    transition(
        machine,
        status,
        ports.events.as_ref(),
        RecordingEvent::Started,
    )?;

    let ended = record_until_stop(
        machine,
        status,
        ports.events.as_ref(),
        &mut resources,
        &mut segments,
        inbox,
        &mut entry,
    );
    let duration_ms = match ended {
        Ok(Ended::Stopped(duration_ms)) => duration_ms,
        Ok(Ended::Cancelled) => {
            entry.remove(&plan.journal);
            resources.abort();
            segments.remove_parts();
            return discard(plan, ports, machine, status, &mut resources);
        }
        Err(error) => {
            resources.abort();
            if let Err(join) = segments.join() {
                tracing::warn!(%join, "the recorded parts could not be joined");
            }
            return Err(error);
        }
    };

    transition(machine, status, ports.events.as_ref(), RecordingEvent::Stop)?;
    resources.close_controls_border_and_audio();
    match resources.stop_ffmpeg() {
        Ok(exit) if exit.success => {}
        failed => {
            if let Err(join) = segments.join() {
                tracing::warn!(%join, "the recorded parts could not be joined");
            }
            return Err(match failed {
                Ok(exit) => RecordError::Ffmpeg(exit.message),
                Err(error) => error,
            });
        }
    }
    transition(
        machine,
        status,
        ports.events.as_ref(),
        RecordingEvent::Stopped,
    )?;
    if cancel_requested(inbox) {
        segments.remove_parts();
        return discard(plan, ports, machine, status, &mut resources);
    }
    update_status(status, |current| {
        current.duration_ms = duration_ms;
    });
    segments.join()?;

    let media = if plan.kind == RecordedKind::Gif {
        convert_capture(plan, ports)?
    } else {
        plan.output.clone()
    };
    if cancel_requested(inbox) {
        return discard(plan, ports, machine, status, &mut resources);
    }

    let details = snapline_core::workflow::RecordingDetails {
        width: plan.target.width(),
        height: plan.target.height(),
        duration_ms,
    };
    match plan.mode {
        SessionMode::Temporary => {
            update_status(status, |current| {
                current.path = Some(media.clone());
            });
            transition(
                machine,
                status,
                ports.events.as_ref(),
                RecordingEvent::Encoded,
            )?;
            Ok(SessionOutcome {
                path: media,
                details,
            })
        }
        SessionMode::Save => {
            let first_frame = ports
                .media
                .first_frame(&media, &plan.settings.ffmpeg)
                .map_err(|error| {
                    tracing::warn!(%error, "the first frame of the recording is unavailable");
                    error
                })
                .ok();
            let saved = ports
                .store
                .save(RecordedFile {
                    media,
                    first_frame,
                    kind: plan.kind,
                    width: plan.target.width(),
                    height: plan.target.height(),
                    duration_ms,
                    source_app: None,
                    window_title: plan.target.title(),
                })
                .map_err(|error| RecordError::Save(error.to_string()))?;
            update_status(status, |current| {
                current.capture_id = saved.capture_id;
                current.path = Some(saved.path.clone());
                current.duration_ms = saved.duration_ms;
                current.kind = Some(saved.kind);
            });
            transition(
                machine,
                status,
                ports.events.as_ref(),
                RecordingEvent::Encoded,
            )?;
            if let Some(id) = saved.capture_id {
                ports
                    .events
                    .emit(AppEvent::History(crate::history::Event::Added { id }));
            }
            ports.publisher.published(&saved);
            Ok(SessionOutcome {
                path: saved.path,
                details,
            })
        }
    }
}

pub(super) fn cancel_requested(inbox: &Receiver<Command>) -> bool {
    inbox
        .try_iter()
        .any(|command| matches!(command, Command::Cancel))
}

fn discard(
    plan: &SessionPlan,
    ports: &RecordingPorts,
    machine: &mut RecordingMachine,
    status: &Arc<Mutex<RecordStatus>>,
    resources: &mut SessionResources,
) -> Result<SessionOutcome, RecordError> {
    journal_entry(plan).remove(&plan.journal);
    resources.abort();
    remove_file(&plan.output);
    if let Some(converted) = &plan.converted {
        remove_file(converted);
    }
    machine.reset();
    update_status(status, |current| {
        current.capture_id = None;
        current.path = None;
        current.duration_ms = 0;
    });
    publish(status, machine, ports.events.as_ref());
    Err(RecordError::Cancelled)
}

fn record_until_stop(
    machine: &mut RecordingMachine,
    status: &Arc<Mutex<RecordStatus>>,
    events: &dyn EventSink,
    resources: &mut SessionResources,
    segments: &mut Segments<'_>,
    inbox: &Receiver<Command>,
    entry: &mut Entry,
) -> Result<Ended, RecordError> {
    let limit_ms = segments.plan.settings.limit_ms;
    let mut banked = 0;
    let mut since = Some(Instant::now());
    loop {
        let remaining = limit_ms
            .filter(|_| since.is_some())
            .map(|limit| limit.saturating_sub(banked + since.map_or(0, elapsed_millis)));
        let wait = remaining.map_or(TICK, |left| TICK.min(Duration::from_millis(left)));
        let received = inbox.recv_timeout(wait);
        let elapsed = banked + since.map_or(0, elapsed_millis);
        if machine.state() == RecordingState::Recording {
            let _ = machine.apply(RecordingEvent::Tick(elapsed));
            if matches!(received, Err(RecvTimeoutError::Timeout)) {
                entry.duration_ms = elapsed;
                entry.write(&segments.plan.journal);
            }
            if limit_ms.is_some_and(|limit| elapsed >= limit)
                && matches!(received, Err(RecvTimeoutError::Timeout))
            {
                publish(status, machine, events);
                return Ok(Ended::Stopped(elapsed));
            }
        }
        match received {
            Ok(Command::Cancel) => return Ok(Ended::Cancelled),
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => {
                publish(status, machine, events);
                return Ok(Ended::Stopped(elapsed));
            }
            Ok(Command::TogglePause) => {
                if machine.state() == RecordingState::Recording {
                    let exit = resources.pause_capture()?;
                    if !exit.success {
                        return Err(RecordError::FfmpegStopped(format!(
                            "FFmpeg failed while pausing. {}",
                            ffmpeg_reason(&exit.message)
                        )));
                    }
                    banked = elapsed;
                    since = None;
                    resources.set_paused(true);
                    transition(machine, status, events, RecordingEvent::Pause)?;
                } else if machine.state() == RecordingState::Paused {
                    match segments.start(resources) {
                        Ok(()) => {
                            since = Some(Instant::now());
                            resources.set_paused(false);
                            transition(machine, status, events, RecordingEvent::Resume)?;
                        }
                        Err(error) => {
                            if let Some(mut audio) = resources.audio.take() {
                                audio.stop();
                            }
                            tracing::warn!(%error, "the recording could not be resumed");
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some(process) = resources.ffmpeg.as_mut() {
                    let _ = process.progress();
                    if !process.is_running() {
                        let detail = process
                            .wait()
                            .ok()
                            .map(|exit| ffmpeg_reason(&exit.message))
                            .unwrap_or_default();
                        return Err(RecordError::FfmpegStopped(format!(
                            "FFmpeg stopped before the recording was stopped. {detail}"
                        )));
                    }
                }
                publish(status, machine, events);
            }
        }
    }
}

pub(super) fn ffmpeg_reason(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let start = lines.len().saturating_sub(3);
    lines[start..].join(" ").trim().to_owned()
}

fn transition(
    machine: &mut RecordingMachine,
    status: &Arc<Mutex<RecordStatus>>,
    events: &dyn EventSink,
    event: RecordingEvent,
) -> Result<(), RecordError> {
    machine
        .apply(event)
        .map_err(|error| RecordError::Invalid(error.to_string()))?;
    publish(status, machine, events);
    Ok(())
}

fn publish(status: &Arc<Mutex<RecordStatus>>, machine: &RecordingMachine, events: &dyn EventSink) {
    let dto = {
        let mut guard = status_lock(status);
        guard.state = machine.state();
        guard.elapsed_ms = machine.elapsed_ms();
        guard.error = machine.error().map(str::to_owned);
        status_dto(&guard)
    };
    events.emit(AppEvent::Record(Event::State(dto)));
}

fn update_status(status: &Arc<Mutex<RecordStatus>>, update: impl FnOnce(&mut RecordStatus)) {
    update(&mut status_lock(status));
}

fn status_lock(status: &Mutex<RecordStatus>) -> MutexGuard<'_, RecordStatus> {
    status.lock().unwrap_or_else(PoisonError::into_inner)
}

fn elapsed_millis(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn convert_capture(plan: &SessionPlan, ports: &RecordingPorts) -> Result<PathBuf, RecordError> {
    let output = plan
        .converted
        .as_ref()
        .ok_or_else(|| RecordError::Convert("The GIF output path is missing.".to_owned()))?;
    let media = convert_with(
        ports.ffmpeg.as_ref(),
        &plan.settings.ffmpeg,
        &plan.output,
        output,
        plan.settings.gif,
    )?;
    remove_file(&plan.output);
    Ok(media)
}

pub(super) fn convert_with(
    runner: &dyn FfmpegRunner,
    ffmpeg: &Path,
    input: &Path,
    output: &Path,
    settings: GifSettings,
) -> Result<PathBuf, RecordError> {
    if !input.is_file() {
        return Err(RecordError::Convert(
            "The recording could not be found.".to_owned(),
        ));
    }
    let command = ffmpeg_args::gif_convert_command(&GifConvertRequest {
        ffmpeg: ffmpeg.to_path_buf(),
        input: input.to_path_buf(),
        output: output.to_path_buf(),
        settings,
    })
    .map_err(|error| RecordError::Invalid(error.to_string()))?;
    let mut process = runner
        .start(command)
        .map_err(|error| RecordError::Convert(error.to_string()))?;
    let exit = process
        .wait()
        .map_err(|error| RecordError::Convert(error.to_string()))?;
    if !exit.success {
        remove_file(output);
        return Err(RecordError::Convert(exit.message));
    }
    Ok(output.to_path_buf())
}
