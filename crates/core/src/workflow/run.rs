use std::path::{Path, PathBuf};
use std::sync::Arc;

use thiserror::Error;
use time::OffsetDateTime;

use crate::annotate::Project;
use crate::image::Image;
use crate::link_format::LinkFormat;
use crate::ports::{Notice, SoundId};

use super::{
    choose, Step, TaskChoice, UploadId, Violation, Workflow, WorkflowError, WorkflowId,
    WorkflowPorts,
};

pub struct SaveRequest<'a> {
    pub image: Option<&'a Image>,
    pub project: Option<Arc<Project>>,
    pub recording: Option<&'a Path>,
    pub recording_details: Option<RecordingDetails>,
    pub converted: Option<&'a Path>,
    pub file_name: Option<&'a str>,
    pub source_app: Option<&'a str>,
    pub upload_follows: bool,
}

pub struct UploadRequest<'a> {
    pub dest: Option<&'a super::DestId>,
    pub image: Option<&'a Image>,
    pub saved_file: Option<&'a Path>,
    pub recording: Option<&'a Path>,
    pub converted: Option<&'a Path>,
    pub file_name: Option<&'a str>,
    pub source_app: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub path: PathBuf,
    pub details: Option<RecordingDetails>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordingDetails {
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uploaded {
    pub upload_id: UploadId,
    pub link: String,
    pub page_link: Option<String>,
    pub file_name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunContext {
    pub image: Option<Image>,
    pub project: Option<Arc<Project>>,
    pub recording: Option<PathBuf>,
    pub recording_details: Option<RecordingDetails>,
    pub converted: Option<PathBuf>,
    pub saved_file: Option<PathBuf>,
    pub file_name: Option<String>,
    pub source_app: Option<String>,
    pub link: Option<String>,
    pub page_link: Option<String>,
    pub text: Option<String>,
    pub upload_id: Option<UploadId>,
    pub copied_image: bool,
    pub capture_annotated: bool,
    pub capture_action: Option<crate::ports::OverlayAction>,
    pub explicit_capture_output: bool,
    pub copied_text: Option<String>,
    pub save_as_cancelled: bool,
    pub qr_not_found: bool,
    pub upload_declined: bool,
    pub chosen_steps: Option<Vec<Step>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Done,
    HandedOff { upload_id: UploadId },
    Deferred,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepOutcome {
    pub index: usize,
    pub step: Step,
    pub status: StepStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    pub workflow: WorkflowId,
    pub started_at: OffsetDateTime,
    pub finished_at: OffsetDateTime,
    pub outcomes: Vec<StepOutcome>,
    pub deferred: Vec<usize>,
    pub image: bool,
    pub recording: Option<PathBuf>,
    pub converted: Option<PathBuf>,
    pub saved_file: Option<PathBuf>,
    pub link: Option<String>,
    pub text: Option<String>,
    pub upload_id: Option<UploadId>,
    pub copied_image: bool,
    pub copied_text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RunErrorKind {
    #[error("This workflow is off.")]
    Disabled,
    #[error("This workflow is not valid.")]
    Invalid(Vec<Violation>),
    #[error("{step} is not available yet")]
    NotAvailableYet { step: &'static str },
    #[error("Step {number} ({step}) failed: {message}")]
    Step {
        number: usize,
        step: &'static str,
        message: String,
    },
    #[error("{step} was cancelled")]
    Cancelled { step: &'static str },
    #[error("This upload does not belong to this workflow run.")]
    UploadMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{kind}")]
pub struct RunError {
    pub kind: RunErrorKind,
    pub report: RunReport,
}

pub fn run(
    workflow: &Workflow,
    ports: &WorkflowPorts<'_>,
    context: &mut RunContext,
) -> Result<RunReport, RunError> {
    let started_at = ports.clock.now_local();
    let mut outcomes = Vec::new();
    let mut deferred = Vec::new();
    if !workflow.enabled {
        return Err(RunError {
            kind: RunErrorKind::Disabled,
            report: build_report(
                workflow, started_at, started_at, outcomes, deferred, context,
            ),
        });
    }
    let violations = workflow.validate();
    if !violations.is_empty() {
        return Err(RunError {
            kind: RunErrorKind::Invalid(violations),
            report: build_report(
                workflow, started_at, started_at, outcomes, deferred, context,
            ),
        });
    }
    let mut chosen: Vec<Step> = Vec::new();
    let mut explicit = false;
    let mut failed: Option<RunErrorKind> = None;
    let mut current = workflow.clone();
    let mut next = 0;
    while next < current.steps.len() {
        let index = next;
        next += 1;
        let step = current.steps[index].clone();
        let step = &step;
        if *step == Step::ChooseTasks && !explicit {
            match choose_tasks(index, &current.steps, ports, context) {
                Ok(steps) => {
                    current.steps.truncate(index + 1);
                    current.steps.extend(steps);
                    context.chosen_steps = Some(current.steps.clone());
                }
                Err(kind) => {
                    failed = Some(kind);
                    break;
                }
            }
            continue;
        }
        if explicit && is_capture_output(step) {
            let steps = std::mem::take(&mut chosen);
            if let Err(kind) = run_steps(
                index,
                &steps,
                &current,
                ports,
                context,
                &mut outcomes,
                &mut deferred,
            ) {
                failed = Some(kind);
                break;
            }
            continue;
        }
        if let Err(kind) = run_steps(
            index,
            std::slice::from_ref(step),
            &current,
            ports,
            context,
            &mut outcomes,
            &mut deferred,
        ) {
            failed = Some(kind);
            break;
        }
        if let Some(action) = context.capture_action.take() {
            if let Some(mut steps) = steps_for_action(action) {
                if steps.iter().any(|step| matches!(step, Step::Upload { .. })) {
                    steps.extend(
                        current
                            .steps
                            .iter()
                            .filter(|step| matches!(step, Step::CopyLink { .. }))
                            .cloned(),
                    );
                }
                context.explicit_capture_output = true;
                explicit = true;
                chosen = steps;
            }
        }
    }
    if failed.is_none() && !chosen.is_empty() {
        let steps = std::mem::take(&mut chosen);
        if let Err(kind) = run_steps(
            current.steps.len(),
            &steps,
            &current,
            ports,
            context,
            &mut outcomes,
            &mut deferred,
        ) {
            failed = Some(kind);
        }
    }
    if let Some(kind) = failed {
        let finished_at = ports.clock.now_local();
        return Err(RunError {
            kind,
            report: build_report(
                workflow,
                started_at,
                finished_at,
                outcomes,
                deferred,
                context,
            ),
        });
    }
    let finished_at = ports.clock.now_local();
    Ok(build_report(
        workflow,
        started_at,
        finished_at,
        outcomes,
        deferred,
        context,
    ))
}

fn is_capture_output(step: &Step) -> bool {
    matches!(
        step,
        Step::CopyImage
            | Step::Save
            | Step::Upload { .. }
            | Step::CopyLink { .. }
            | Step::PlaySound
            | Step::CopyFile
            | Step::CopyFilePath
            | Step::CopyFolderPath
    )
}

fn steps_for_action(action: crate::ports::OverlayAction) -> Option<Vec<Step>> {
    use crate::ports::OverlayAction;
    match action {
        OverlayAction::Copy => Some(vec![Step::CopyImage]),
        OverlayAction::Save => Some(vec![Step::Save]),
        OverlayAction::Upload => Some(vec![Step::Save, Step::Upload { dest: None }]),
        OverlayAction::Pin | OverlayAction::Record | OverlayAction::Gif => None,
    }
}

fn run_steps(
    index: usize,
    steps: &[Step],
    workflow: &Workflow,
    ports: &WorkflowPorts<'_>,
    context: &mut RunContext,
    outcomes: &mut Vec<StepOutcome>,
    deferred: &mut Vec<usize>,
) -> Result<(), RunErrorKind> {
    for step in steps {
        let status = execute_step(index, step, workflow, ports, context)?;
        if status == StepStatus::Deferred {
            deferred.push(index);
        }
        outcomes.push(StepOutcome {
            index,
            step: step.clone(),
            status,
        });
    }
    Ok(())
}

pub fn resume_after_upload(
    workflow: &Workflow,
    ports: &WorkflowPorts<'_>,
    context: &mut RunContext,
    uploaded: Uploaded,
) -> Result<RunReport, RunError> {
    let started_at = ports.clock.now_local();
    if context.upload_id != Some(uploaded.upload_id) {
        return Err(RunError {
            kind: RunErrorKind::UploadMismatch,
            report: build_report(
                workflow,
                started_at,
                started_at,
                Vec::new(),
                Vec::new(),
                context,
            ),
        });
    }
    context.link = Some(uploaded.link);
    if uploaded.page_link.is_some() {
        context.page_link = uploaded.page_link;
    }
    if uploaded.file_name.is_some() {
        context.file_name = uploaded.file_name;
    }
    let mut outcomes = Vec::new();
    let mut current = workflow.clone();
    if let Some(steps) = &context.chosen_steps {
        current.steps.clone_from(steps);
    }
    for (index, step) in current.steps.iter().enumerate() {
        if !step.follows_upload() {
            continue;
        }
        match execute_step(index, step, &current, ports, context) {
            Ok(status) => outcomes.push(StepOutcome {
                index,
                step: step.clone(),
                status,
            }),
            Err(kind) => {
                let finished_at = ports.clock.now_local();
                return Err(RunError {
                    kind,
                    report: build_report(
                        workflow,
                        started_at,
                        finished_at,
                        outcomes,
                        Vec::new(),
                        context,
                    ),
                });
            }
        }
    }
    let finished_at = ports.clock.now_local();
    Ok(build_report(
        workflow,
        started_at,
        finished_at,
        outcomes,
        Vec::new(),
        context,
    ))
}

fn execute_step(
    index: usize,
    step: &Step,
    workflow: &Workflow,
    ports: &WorkflowPorts<'_>,
    context: &mut RunContext,
) -> Result<StepStatus, RunErrorKind> {
    match step {
        Step::Capture { kind } => {
            let annotate = workflow.annotates_inline(index);
            let captured = ports
                .capture
                .capture_for_workflow(*kind, annotate)
                .map_err(|error| port_error(index, step, error))?;
            context.image = Some(captured.image);
            context.project = captured.project;
            context.source_app = captured.source_app;
            context.capture_annotated = captured.annotated;
            context.capture_action = captured.action;
            Ok(StepStatus::Done)
        }
        Step::Record { kind } => {
            let recorded = ports
                .record
                .record(*kind)
                .map_err(|error| port_error(index, step, error))?;
            context.recording = Some(recorded.path);
            context.recording_details = recorded.details;
            Ok(StepStatus::Done)
        }
        Step::CopyImage => {
            let image = context
                .image
                .as_ref()
                .ok_or_else(|| missing(index, step, "There is no image to copy."))?;
            ports
                .clipboard
                .set_image(image)
                .map_err(|error| failure(index, step, error.to_string()))?;
            context.copied_image = true;
            Ok(StepStatus::Done)
        }
        Step::Effects { preset } => {
            let image = context
                .image
                .clone()
                .ok_or_else(|| missing(index, step, "There is no image to change."))?;
            let changed = ports
                .effects
                .apply(preset, image)
                .map_err(|error| port_error(index, step, error))?;
            context.image = Some(changed);
            Ok(StepStatus::Done)
        }
        Step::Annotate => {
            if std::mem::take(&mut context.capture_annotated) {
                return Ok(StepStatus::Done);
            }
            let annotated = {
                let image = context
                    .image
                    .as_ref()
                    .ok_or_else(|| missing(index, step, "There is no image to annotate."))?;
                ports
                    .annotate
                    .annotate(image)
                    .map_err(|error| port_error(index, step, error))?
            };
            context.image = Some(annotated.0);
            context.project = annotated.1;
            Ok(StepStatus::Done)
        }
        Step::Save => {
            let request = SaveRequest {
                image: context.image.as_ref(),
                project: context.project.clone(),
                recording: context.recording.as_deref(),
                recording_details: context.recording_details,
                converted: context.converted.as_deref(),
                file_name: context.file_name.as_deref(),
                source_app: context.source_app.as_deref(),
                upload_follows: workflow
                    .steps
                    .iter()
                    .any(|step| matches!(step, Step::Upload { .. })),
            };
            if request.image.is_none() && request.recording.is_none() && request.converted.is_none()
            {
                return Err(missing(index, step, "There is nothing to save."));
            }
            let path = ports
                .save
                .save(request)
                .map_err(|error| port_error(index, step, error))?;
            context.saved_file = Some(path);
            Ok(StepStatus::Done)
        }
        Step::Upload { dest } => {
            if context.upload_declined {
                return Ok(StepStatus::Done);
            }
            let request = UploadRequest {
                dest: dest.as_ref(),
                image: context.image.as_ref(),
                saved_file: context.saved_file.as_deref(),
                recording: context.recording.as_deref(),
                converted: context.converted.as_deref(),
                file_name: context.file_name.as_deref(),
                source_app: context.source_app.as_deref(),
            };
            if request.image.is_none()
                && request.saved_file.is_none()
                && request.recording.is_none()
                && request.converted.is_none()
            {
                return Err(missing(index, step, "There is nothing to upload."));
            }
            let upload_id = ports
                .upload
                .hand_off(request)
                .map_err(|error| port_error(index, step, error))?;
            context.upload_id = Some(upload_id);
            Ok(StepStatus::HandedOff { upload_id })
        }
        Step::CopyLink { format } => match context.link.as_deref() {
            Some(link) => {
                let file_name = context.file_name.as_deref().unwrap_or("");
                let formatted = format.format(link, file_name, context.page_link.as_deref());
                ports
                    .clipboard
                    .set_text(&formatted)
                    .map_err(|error| failure(index, step, error.to_string()))?;
                context.copied_text = Some(formatted);
                Ok(StepStatus::Done)
            }
            None if context.upload_id.is_some() => Ok(StepStatus::Deferred),
            None if context.upload_declined => Ok(StepStatus::Done),
            None => Err(missing(index, step, "There is no link to copy.")),
        },
        Step::ExtractText => {
            let text = {
                let image = context
                    .image
                    .as_ref()
                    .ok_or_else(|| missing(index, step, "There is no image to read."))?;
                ports
                    .text
                    .extract(image)
                    .map_err(|error| port_error(index, step, error))?
            };
            context.text = Some(text);
            Ok(StepStatus::Done)
        }
        Step::CopyText => {
            if context.text.is_none() && context.qr_not_found {
                return Ok(StepStatus::Done);
            }
            let text = context
                .text
                .as_deref()
                .ok_or_else(|| missing(index, step, "There is no text to copy."))?;
            ports
                .clipboard
                .set_text(text)
                .map_err(|error| failure(index, step, error.to_string()))?;
            context.copied_text = Some(text.to_string());
            Ok(StepStatus::Done)
        }
        Step::ConvertToGif => {
            let converted = {
                let recording = context
                    .recording
                    .as_deref()
                    .ok_or_else(|| missing(index, step, "There is no recording to convert."))?;
                ports
                    .gif
                    .convert(recording)
                    .map_err(|error| port_error(index, step, error))?
            };
            context.converted = Some(converted);
            Ok(StepStatus::Done)
        }
        Step::Notify => {
            ports.notify.toast(Notice::new(
                "Snapline",
                format!("{} finished.", workflow.name),
            ));
            Ok(StepStatus::Done)
        }
        Step::PlaySound => {
            ports.sound.play(SoundId::Done);
            Ok(StepStatus::Done)
        }
        Step::SaveAs => {
            let file = context
                .saved_file
                .as_deref()
                .or(context.converted.as_deref())
                .or(context.recording.as_deref());
            let image = context.image.as_ref();
            if file.is_none() && image.is_none() {
                return Err(missing(index, step, "There is nothing to save."));
            }
            let chosen = ports
                .desktop
                .save_as(&suggested_name(ports, file), image, file)
                .map_err(|error| port_error(index, step, error))?;
            match chosen {
                Some(path) => {
                    context.saved_file.get_or_insert(path);
                }
                None => context.save_as_cancelled = true,
            }
            Ok(StepStatus::Done)
        }
        Step::CopyFile => with_saved_file(index, step, context, |path, _| {
            ports
                .desktop
                .copy_file(path)
                .map_err(|error| port_error(index, step, error))
        }),
        Step::CopyFilePath => with_saved_file(index, step, context, |path, context| {
            copy_path(index, step, ports, context, path)
        }),
        Step::CopyFolderPath => with_saved_file(index, step, context, |path, context| {
            let folder = path.parent().unwrap_or(path);
            copy_path(index, step, ports, context, folder)
        }),
        Step::ShowInFolder => with_saved_file(index, step, context, |path, _| {
            ports
                .desktop
                .show_in_folder(path)
                .map_err(|error| port_error(index, step, error))
        }),
        Step::Pin => {
            let image = context
                .image
                .as_ref()
                .ok_or_else(|| missing(index, step, "There is no image to pin."))?;
            ports
                .desktop
                .pin(image)
                .map_err(|error| port_error(index, step, error))?;
            Ok(StepStatus::Done)
        }
        Step::Print => {
            let image = context
                .image
                .as_ref()
                .ok_or_else(|| missing(index, step, "There is no image to print."))?;
            ports
                .desktop
                .print(image, context.saved_file.as_deref())
                .map_err(|error| port_error(index, step, error))?;
            Ok(StepStatus::Done)
        }
        Step::ScanQr => {
            let image = context
                .image
                .as_ref()
                .ok_or_else(|| missing(index, step, "There is no image to scan."))?;
            match crate::qr::scan(image) {
                Ok(found) => {
                    ports
                        .notify
                        .toast(Notice::new("QR code found", found.text.clone()));
                    context.text = Some(found.text);
                }
                Err(crate::qr::QrError::NotFound | crate::qr::QrError::UnsupportedImage) => {
                    ports
                        .notify
                        .toast(Notice::new("No QR code found", workflow.name.clone()));
                    context.qr_not_found = true;
                }
                Err(error) => return Err(failure(index, step, error.to_string())),
            }
            Ok(StepStatus::Done)
        }
        Step::OpenLink => with_link(index, step, context, |link, _| {
            ports
                .desktop
                .open_url(link)
                .map_err(|error| port_error(index, step, error))
        }),
        Step::ShareLink { service } => with_link(index, step, context, |link, _| {
            ports
                .desktop
                .open_url(&service.url(link))
                .map_err(|error| port_error(index, step, error))
        }),
        Step::ShowQrCode => with_link(index, step, context, |link, _| {
            let image = crate::qr::make_image(link)
                .map_err(|error| failure(index, step, error.to_string()))?;
            ports
                .desktop
                .pin(&image)
                .map_err(|error| port_error(index, step, error))
        }),
        Step::RunProgram { program, args } => with_saved_file(index, step, context, |path, _| {
            let args = program_args(args, &path.to_string_lossy());
            ports
                .desktop
                .run_program(program.trim().trim_matches('"'), &args)
                .map_err(|error| port_error(index, step, error))
        }),
        Step::ChooseTasks => Ok(StepStatus::Done),
        Step::ShowLinkWindow => with_link(index, step, context, |link, context| {
            let file_name = context.file_name.as_deref().unwrap_or("");
            let page = context.page_link.as_deref();
            let copies = [
                ("Copy link", LinkFormat::Direct),
                ("Markdown", LinkFormat::Markdown),
                ("HTML", LinkFormat::Html),
                ("BBCode", LinkFormat::Bbcode),
            ]
            .map(|(label, format)| (label, format.format(link, file_name, page)));
            ports
                .desktop
                .show_link(link, &copies)
                .map_err(|error| port_error(index, step, error))
        }),
        Step::ConfirmUpload => {
            if context.explicit_capture_output {
                return Ok(StepStatus::Done);
            }
            context.upload_declined = !ports
                .desktop
                .confirm_upload()
                .map_err(|error| port_error(index, step, error))?;
            Ok(StepStatus::Done)
        }
        Step::SaveThumbnail { width } => {
            let image = context
                .image
                .clone()
                .ok_or_else(|| missing(index, step, "There is no image to shrink."))?;
            with_saved_file(index, step, context, |path, _| {
                let thumbnail = crate::effects::Effect::Resize(crate::effects::Resize {
                    width: *width,
                    height: 0,
                    mode: crate::effects::ResizeMode::IfBigger,
                })
                .apply(image, &crate::effects::NoResources)
                .map_err(|error| failure(index, step, error.to_string()))?;
                ports
                    .desktop
                    .save_png(&thumbnail, &thumbnail_path(path))
                    .map_err(|error| port_error(index, step, error))
            })
        }
        Step::DeleteFile => {
            if context.upload_id.is_none() {
                return Ok(StepStatus::Done);
            }
            if context.link.is_none() {
                return Ok(StepStatus::Deferred);
            }
            with_saved_file(index, step, context, |path, _| {
                ports
                    .desktop
                    .delete_file(path)
                    .map_err(|error| port_error(index, step, error))
            })
        }
    }
}

fn choose_tasks(
    index: usize,
    steps: &[Step],
    ports: &WorkflowPorts<'_>,
    context: &RunContext,
) -> Result<Vec<Step>, RunErrorKind> {
    let step = &Step::ChooseTasks;
    let candidates = choose::candidates(&steps[index + 1..], context.image.is_some());
    let choices: Vec<TaskChoice> = candidates
        .iter()
        .map(|(step, checked)| TaskChoice {
            label: step.label(),
            checked: *checked,
        })
        .collect();
    let picked = ports
        .desktop
        .choose_tasks(&choices)
        .map_err(|error| port_error(index, step, error))?
        .ok_or(RunErrorKind::Cancelled { step: step.label() })?;
    let chosen = candidates
        .into_iter()
        .enumerate()
        .filter(|(position, _)| picked.contains(position))
        .map(|(_, (step, _))| step)
        .collect();
    Ok(choose::complete(&steps[..=index], chosen))
}

fn thumbnail_path(saved: &Path) -> PathBuf {
    let stem = saved.file_stem().unwrap_or_default().to_string_lossy();
    saved.with_file_name(format!("{stem}-thumbnail.png"))
}

fn program_args(template: &str, input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for character in template.chars() {
        match character {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            space if space.is_whitespace() && !quoted => {
                if std::mem::take(&mut started) {
                    args.push(std::mem::take(&mut current));
                }
            }
            other => {
                current.push(other);
                started = true;
            }
        }
    }
    if started {
        args.push(current);
    }
    if !args.iter().any(|arg| arg.contains("%input")) {
        args.push("%input".to_string());
    }
    args.into_iter()
        .map(|arg| arg.replace("%input", input))
        .collect()
}

fn with_link(
    index: usize,
    step: &Step,
    context: &mut RunContext,
    action: impl FnOnce(&str, &mut RunContext) -> Result<(), RunErrorKind>,
) -> Result<StepStatus, RunErrorKind> {
    let Some(link) = context.link.clone() else {
        if context.upload_id.is_some() {
            return Ok(StepStatus::Deferred);
        }
        if context.explicit_capture_output || context.upload_declined {
            return Ok(StepStatus::Done);
        }
        return Err(missing(index, step, "There is no link yet."));
    };
    action(&link, context)?;
    Ok(StepStatus::Done)
}

fn with_saved_file(
    index: usize,
    step: &Step,
    context: &mut RunContext,
    action: impl FnOnce(&Path, &mut RunContext) -> Result<(), RunErrorKind>,
) -> Result<StepStatus, RunErrorKind> {
    let Some(path) = context.saved_file.clone() else {
        if context.explicit_capture_output || context.save_as_cancelled {
            return Ok(StepStatus::Done);
        }
        return Err(missing(index, step, "There is no saved file."));
    };
    action(&path, context)?;
    Ok(StepStatus::Done)
}

fn copy_path(
    index: usize,
    step: &Step,
    ports: &WorkflowPorts<'_>,
    context: &mut RunContext,
    path: &Path,
) -> Result<(), RunErrorKind> {
    let text = path.to_string_lossy().into_owned();
    ports
        .clipboard
        .set_text(&text)
        .map_err(|error| failure(index, step, error.to_string()))?;
    context.copied_text = Some(text);
    Ok(())
}

fn suggested_name(ports: &WorkflowPorts<'_>, file: Option<&Path>) -> String {
    if let Some(name) = file.and_then(Path::file_name) {
        return name.to_string_lossy().into_owned();
    }
    let now = ports.clock.now_local();
    format!(
        "Screenshot {:04}-{:02}-{:02} {:02}{:02}{:02}.png",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    )
}

fn failure(index: usize, step: &Step, message: impl Into<String>) -> RunErrorKind {
    RunErrorKind::Step {
        number: index + 1,
        step: step.label(),
        message: message.into(),
    }
}

fn missing(index: usize, step: &Step, message: &'static str) -> RunErrorKind {
    failure(index, step, message)
}

fn port_error(index: usize, step: &Step, error: WorkflowError) -> RunErrorKind {
    match error {
        WorkflowError::NotAvailableYet => RunErrorKind::NotAvailableYet {
            step: step.unavailable_label(),
        },
        WorkflowError::Failed(message) => failure(index, step, message),
        WorkflowError::Cancelled => RunErrorKind::Cancelled { step: step.label() },
    }
}

fn build_report(
    workflow: &Workflow,
    started_at: OffsetDateTime,
    finished_at: OffsetDateTime,
    outcomes: Vec<StepOutcome>,
    deferred: Vec<usize>,
    context: &RunContext,
) -> RunReport {
    RunReport {
        workflow: workflow.id.clone(),
        started_at,
        finished_at,
        outcomes,
        deferred,
        image: context.image.is_some(),
        recording: context.recording.clone(),
        converted: context.converted.clone(),
        saved_file: context.saved_file.clone(),
        link: context.link.clone(),
        text: context.text.clone(),
        upload_id: context.upload_id,
        copied_image: context.copied_image,
        copied_text: context.copied_text.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use time::macros::datetime;

    use super::*;
    use crate::ids::DestId;
    use crate::link_format::LinkFormat;
    use crate::ports::{Clipboard, ClipboardError, Clock, Notifier, Sound, SoundId};
    use crate::workflow::{
        AnnotatePort, CaptureKind, CapturePort, DesktopPort, EffectsPort, GifPort, RecordKind,
        RecordPort, SavePort, TextPort, UploadPort, DEFAULT_WORKFLOW_ID, DEFAULT_WORKFLOW_NAME,
    };

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mode {
        Ready,
        NotAvailable,
        Fail,
    }

    struct Fake {
        image: Image,
        capture_calls: RefCell<Vec<CaptureKind>>,
        record_calls: RefCell<Vec<RecordKind>>,
        annotate_calls: Cell<u32>,
        capture_has_annotation: Cell<bool>,
        capture_action: Cell<Option<crate::ports::OverlayAction>>,
        capture_source_app: RefCell<Option<String>>,
        capture_annotation_requested: Cell<bool>,
        save_calls: Cell<u32>,
        save_source_app: RefCell<Option<String>>,
        upload_source_app: RefCell<Option<String>>,
        save_had_image: Cell<bool>,
        upload_calls: RefCell<Vec<(Option<DestId>, bool)>>,
        text_calls: Cell<u32>,
        gif_calls: Cell<u32>,
        clipboard_images: RefCell<Vec<Image>>,
        clipboard_texts: RefCell<Vec<String>>,
        notices: RefCell<Vec<Notice>>,
        sounds: RefCell<Vec<SoundId>>,
        capture_mode: Cell<Mode>,
        record_mode: Cell<Mode>,
        annotate_mode: Cell<Mode>,
        save_mode: Cell<Mode>,
        upload_mode: Cell<Mode>,
        text_mode: Cell<Mode>,
        gif_mode: Cell<Mode>,
        clipboard_mode: Cell<Mode>,
        next_upload: Cell<u64>,
        desktop_log: RefCell<Vec<String>>,
        save_as_choice: RefCell<Option<PathBuf>>,
        pick: RefCell<Option<Vec<&'static str>>>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                image: Image::bgra(2, 2).expect("image"),
                capture_calls: RefCell::new(Vec::new()),
                record_calls: RefCell::new(Vec::new()),
                annotate_calls: Cell::new(0),
                capture_has_annotation: Cell::new(false),
                capture_action: Cell::new(None),
                capture_source_app: RefCell::new(None),
                capture_annotation_requested: Cell::new(false),
                save_calls: Cell::new(0),
                save_source_app: RefCell::new(None),
                upload_source_app: RefCell::new(None),
                save_had_image: Cell::new(false),
                upload_calls: RefCell::new(Vec::new()),
                text_calls: Cell::new(0),
                gif_calls: Cell::new(0),
                clipboard_images: RefCell::new(Vec::new()),
                clipboard_texts: RefCell::new(Vec::new()),
                notices: RefCell::new(Vec::new()),
                sounds: RefCell::new(Vec::new()),
                capture_mode: Cell::new(Mode::Ready),
                record_mode: Cell::new(Mode::Ready),
                annotate_mode: Cell::new(Mode::Ready),
                save_mode: Cell::new(Mode::Ready),
                upload_mode: Cell::new(Mode::Ready),
                text_mode: Cell::new(Mode::Ready),
                gif_mode: Cell::new(Mode::Ready),
                clipboard_mode: Cell::new(Mode::Ready),
                next_upload: Cell::new(7),
                desktop_log: RefCell::new(Vec::new()),
                save_as_choice: RefCell::new(Some(PathBuf::from("/chosen/shot.png"))),
                pick: RefCell::new(None),
            }
        }

        fn ports(&self) -> WorkflowPorts<'_> {
            WorkflowPorts {
                capture: self,
                record: self,
                annotate: self,
                effects: self,
                save: self,
                upload: self,
                clipboard: self,
                text: self,
                gif: self,
                notify: self,
                sound: self,
                clock: self,
                desktop: self,
            }
        }
    }

    impl CapturePort for Fake {
        fn capture_for_workflow(
            &self,
            kind: CaptureKind,
            annotate: bool,
        ) -> Result<crate::workflow::Captured, WorkflowError> {
            self.capture_annotation_requested.set(annotate);
            Ok(crate::workflow::Captured {
                project: None,
                image: self.capture(kind)?,
                annotated: self.capture_has_annotation.get(),
                action: self.capture_action.get(),
                source_app: self.capture_source_app.borrow().clone(),
            })
        }

        fn includes_annotation(&self, _kind: CaptureKind) -> bool {
            self.capture_has_annotation.get()
        }

        fn capture(&self, kind: CaptureKind) -> Result<Image, WorkflowError> {
            self.capture_calls.borrow_mut().push(kind);
            match self.capture_mode.get() {
                Mode::Ready => Ok(self.image.clone()),
                Mode::NotAvailable => Err(WorkflowError::NotAvailableYet),
                Mode::Fail => Err(WorkflowError::Failed("capture failed".to_string())),
            }
        }
    }

    impl RecordPort for Fake {
        fn record(&self, kind: RecordKind) -> Result<Recorded, WorkflowError> {
            self.record_calls.borrow_mut().push(kind);
            match self.record_mode.get() {
                Mode::Ready => Ok(Recorded {
                    details: None,
                    path: PathBuf::from("C:/Temp/recording.mp4"),
                }),
                Mode::NotAvailable => Err(WorkflowError::NotAvailableYet),
                Mode::Fail => Err(WorkflowError::Failed("recording failed".to_string())),
            }
        }
    }

    impl EffectsPort for Fake {
        fn apply(&self, preset: &str, image: Image) -> Result<Image, WorkflowError> {
            if preset == "Missing" {
                return Err(WorkflowError::Failed("No such preset.".to_owned()));
            }
            Ok(Image::bgra(image.width() + 1, image.height()).expect("image"))
        }
    }

    impl AnnotatePort for Fake {
        fn annotate(&self, _image: &Image) -> Result<(Image, Option<Arc<Project>>), WorkflowError> {
            self.annotate_calls.set(self.annotate_calls.get() + 1);
            match self.annotate_mode.get() {
                Mode::Ready => Ok((self.image.clone(), None)),
                Mode::NotAvailable => Err(WorkflowError::NotAvailableYet),
                Mode::Fail => Err(WorkflowError::Failed("annotate failed".to_string())),
            }
        }
    }

    impl SavePort for Fake {
        fn save(&self, request: SaveRequest<'_>) -> Result<PathBuf, WorkflowError> {
            self.save_calls.set(self.save_calls.get() + 1);
            self.save_had_image.set(request.image.is_some());
            *self.save_source_app.borrow_mut() = request.source_app.map(str::to_owned);
            match self.save_mode.get() {
                Mode::Ready => Ok(PathBuf::from("C:/Pictures/shot.png")),
                Mode::NotAvailable => Err(WorkflowError::NotAvailableYet),
                Mode::Fail => Err(WorkflowError::Failed("save failed".to_string())),
            }
        }
    }

    impl UploadPort for Fake {
        fn hand_off(&self, request: UploadRequest<'_>) -> Result<UploadId, WorkflowError> {
            self.upload_calls
                .borrow_mut()
                .push((request.dest.cloned(), request.image.is_some()));
            *self.upload_source_app.borrow_mut() = request.source_app.map(str::to_owned);
            match self.upload_mode.get() {
                Mode::Ready => {
                    let id = UploadId::new(self.next_upload.get());
                    self.next_upload.set(id.get() + 1);
                    Ok(id)
                }
                Mode::NotAvailable => Err(WorkflowError::NotAvailableYet),
                Mode::Fail => Err(WorkflowError::Failed("upload failed".to_string())),
            }
        }
    }

    impl TextPort for Fake {
        fn extract(&self, _image: &Image) -> Result<String, WorkflowError> {
            self.text_calls.set(self.text_calls.get() + 1);
            match self.text_mode.get() {
                Mode::Ready => Ok("recognised text".to_string()),
                Mode::NotAvailable => Err(WorkflowError::NotAvailableYet),
                Mode::Fail => Err(WorkflowError::Failed("text failed".to_string())),
            }
        }
    }

    impl GifPort for Fake {
        fn convert(&self, _recording: &Path) -> Result<PathBuf, WorkflowError> {
            self.gif_calls.set(self.gif_calls.get() + 1);
            match self.gif_mode.get() {
                Mode::Ready => Ok(PathBuf::from("C:/Temp/recording.gif")),
                Mode::NotAvailable => Err(WorkflowError::NotAvailableYet),
                Mode::Fail => Err(WorkflowError::Failed("codec failed".to_string())),
            }
        }
    }

    impl Clipboard for Fake {
        fn set_image(&self, image: &Image) -> Result<(), ClipboardError> {
            if self.clipboard_mode.get() == Mode::Fail {
                return Err(ClipboardError::Write);
            }
            self.clipboard_images.borrow_mut().push(image.clone());
            Ok(())
        }

        fn set_text(&self, text: &str) -> Result<(), ClipboardError> {
            if self.clipboard_mode.get() == Mode::Fail {
                return Err(ClipboardError::Write);
            }
            self.clipboard_texts.borrow_mut().push(text.to_string());
            Ok(())
        }

        fn get_image(&self) -> Result<Option<Image>, ClipboardError> {
            Ok(None)
        }
    }

    impl DesktopPort for Fake {
        fn save_as(
            &self,
            suggested_name: &str,
            _image: Option<&Image>,
            _file: Option<&Path>,
        ) -> Result<Option<PathBuf>, WorkflowError> {
            self.desktop_log
                .borrow_mut()
                .push(format!("save-as {suggested_name}"));
            Ok(self.save_as_choice.borrow().clone())
        }

        fn copy_file(&self, path: &Path) -> Result<(), WorkflowError> {
            self.desktop_log
                .borrow_mut()
                .push(format!("copy {}", path.display()));
            Ok(())
        }

        fn show_in_folder(&self, path: &Path) -> Result<(), WorkflowError> {
            self.desktop_log
                .borrow_mut()
                .push(format!("show {}", path.display()));
            Ok(())
        }

        fn delete_file(&self, path: &Path) -> Result<(), WorkflowError> {
            self.desktop_log
                .borrow_mut()
                .push(format!("delete {}", path.display()));
            Ok(())
        }

        fn pin(&self, _image: &Image) -> Result<(), WorkflowError> {
            self.desktop_log.borrow_mut().push("pin".to_string());
            Ok(())
        }

        fn print(&self, _image: &Image, _file: Option<&Path>) -> Result<(), WorkflowError> {
            self.desktop_log.borrow_mut().push("print".to_string());
            Ok(())
        }

        fn open_url(&self, url: &str) -> Result<(), WorkflowError> {
            self.desktop_log.borrow_mut().push(format!("open {url}"));
            Ok(())
        }

        fn run_program(&self, program: &str, args: &[String]) -> Result<(), WorkflowError> {
            self.desktop_log
                .borrow_mut()
                .push(format!("run {program} {args:?}"));
            Ok(())
        }

        fn save_png(&self, image: &Image, path: &Path) -> Result<(), WorkflowError> {
            self.desktop_log.borrow_mut().push(format!(
                "png {} {}x{}",
                path.display(),
                image.width(),
                image.height()
            ));
            Ok(())
        }

        fn confirm_upload(&self) -> Result<bool, WorkflowError> {
            self.desktop_log.borrow_mut().push("confirm".to_string());
            Ok(false)
        }

        fn choose_tasks(&self, tasks: &[TaskChoice]) -> Result<Option<Vec<usize>>, WorkflowError> {
            Ok(self.pick.borrow().as_ref().map(|labels| {
                tasks
                    .iter()
                    .enumerate()
                    .filter(|(_, task)| labels.contains(&task.label))
                    .map(|(position, _)| position)
                    .collect()
            }))
        }

        fn show_link(&self, link: &str, copies: &[(&str, String)]) -> Result<(), WorkflowError> {
            self.desktop_log
                .borrow_mut()
                .push(format!("window {link} {}", copies.len()));
            Ok(())
        }
    }

    impl Notifier for Fake {
        fn toast(&self, notice: Notice) {
            self.notices.borrow_mut().push(notice);
        }
    }

    impl Sound for Fake {
        fn play(&self, sound: SoundId) {
            self.sounds.borrow_mut().push(sound);
        }
    }

    impl Clock for Fake {
        fn now_local(&self) -> OffsetDateTime {
            datetime!(2026-11-09 12:00:00 UTC)
        }
    }

    fn flow(name: &str, steps: Vec<Step>) -> Workflow {
        let mut workflow = Workflow::new("test", name);
        workflow.steps = steps;
        workflow
    }

    fn capture(kind: CaptureKind) -> Step {
        Step::Capture { kind }
    }

    fn record(kind: RecordKind) -> Step {
        Step::Record { kind }
    }

    #[test]
    fn a_workflow_runs_capture_to_clipboard() {
        let fake = Fake::new();
        let workflow = flow(
            "Screenshot to link",
            vec![
                capture(CaptureKind::Region),
                Step::Annotate,
                Step::CopyImage,
            ],
        );
        let mut context = RunContext::default();
        let report = run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(report.outcomes.len(), 3);
        assert!(context.image.is_some());
        assert!(context.copied_image);
        assert_eq!(
            fake.capture_calls.borrow().as_slice(),
            &[CaptureKind::Region]
        );
        assert_eq!(fake.annotate_calls.get(), 1);
        assert_eq!(fake.clipboard_images.borrow().len(), 1);
        assert!(report.image);
        assert!(report.copied_image);
    }

    #[test]
    fn annotation_already_done_during_capture_does_not_open_another_editor() {
        let fake = Fake::new();
        fake.capture_has_annotation.set(true);
        let workflow = flow(
            "Capture",
            vec![
                capture(CaptureKind::Region),
                Step::Annotate,
                Step::CopyImage,
            ],
        );
        let mut context = RunContext::default();
        run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(fake.annotate_calls.get(), 0);
        assert_eq!(fake.clipboard_images.borrow().len(), 1);
    }

    #[test]
    fn capture_save_and_upload_actions_run_the_chosen_output() {
        for action in [
            crate::ports::OverlayAction::Copy,
            crate::ports::OverlayAction::Save,
            crate::ports::OverlayAction::Upload,
        ] {
            let fake = Fake::new();
            fake.capture_action.set(Some(action));
            let workflow = flow(
                "Capture",
                vec![capture(CaptureKind::Region), Step::PlaySound],
            );
            let mut context = RunContext::default();
            run(&workflow, &fake.ports(), &mut context).expect("run");
            assert_eq!(
                fake.clipboard_images.borrow().len(),
                usize::from(action == crate::ports::OverlayAction::Copy)
            );
            assert_eq!(
                fake.save_calls.get(),
                u32::from(action != crate::ports::OverlayAction::Copy)
            );
            assert_eq!(
                fake.upload_calls.borrow().len(),
                usize::from(action == crate::ports::OverlayAction::Upload)
            );
            assert!(fake.sounds.borrow().is_empty());
        }
    }

    #[test]
    fn a_chosen_upload_still_defers_the_configured_copy_link() {
        let fake = Fake::new();
        fake.capture_action
            .set(Some(crate::ports::OverlayAction::Upload));
        let workflow = flow(
            "Capture",
            vec![
                capture(CaptureKind::Region),
                Step::CopyImage,
                Step::Save,
                Step::Upload { dest: None },
                Step::CopyLink {
                    format: LinkFormat::Direct,
                },
            ],
        );
        let mut context = RunContext::default();
        let report = run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(fake.upload_calls.borrow().len(), 1);
        assert!(report.upload_id.is_some());
        assert_eq!(report.deferred.len(), 1);
        assert!(fake.clipboard_images.borrow().is_empty());
    }

    #[test]
    fn a_chosen_save_does_not_defer_a_copy_link() {
        let fake = Fake::new();
        fake.capture_action
            .set(Some(crate::ports::OverlayAction::Save));
        let workflow = flow(
            "Capture",
            vec![
                capture(CaptureKind::Region),
                Step::Upload { dest: None },
                Step::CopyLink {
                    format: LinkFormat::Direct,
                },
            ],
        );
        let mut context = RunContext::default();
        let report = run(&workflow, &fake.ports(), &mut context).expect("run");
        assert!(report.deferred.is_empty());
        assert!(fake.upload_calls.borrow().is_empty());
    }

    #[test]
    fn a_chosen_capture_output_keeps_the_other_configured_steps() {
        let fake = Fake::new();
        fake.capture_action
            .set(Some(crate::ports::OverlayAction::Save));
        let workflow = flow(
            "Capture",
            vec![capture(CaptureKind::Region), Step::CopyImage, Step::Notify],
        );
        let mut context = RunContext::default();
        let report = run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(fake.save_calls.get(), 1);
        assert!(fake.clipboard_images.borrow().is_empty());
        assert_eq!(fake.notices.borrow().len(), 1);
        let indexes: Vec<usize> = report
            .outcomes
            .iter()
            .map(|outcome| outcome.index)
            .collect();
        assert_eq!(indexes, vec![0, 1, 2]);
    }

    #[test]
    fn the_captured_source_app_reaches_the_save_and_upload_steps() {
        let fake = Fake::new();
        *fake.capture_source_app.borrow_mut() = Some("firefox.exe".to_string());
        let workflow = flow(
            "Capture",
            vec![
                capture(CaptureKind::Region),
                Step::Save,
                Step::Upload { dest: None },
            ],
        );
        let mut context = RunContext::default();
        run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(context.source_app.as_deref(), Some("firefox.exe"));
        assert_eq!(
            fake.save_source_app.borrow().as_deref(),
            Some("firefox.exe")
        );
        assert_eq!(
            fake.upload_source_app.borrow().as_deref(),
            Some("firefox.exe")
        );
    }

    #[test]
    fn annotation_stays_at_its_configured_workflow_position() {
        let fake = Fake::new();
        let mut workflow = Workflow::new(DEFAULT_WORKFLOW_ID, DEFAULT_WORKFLOW_NAME);
        workflow.steps = vec![
            capture(CaptureKind::Region),
            Step::CopyImage,
            Step::Annotate,
        ];
        let mut context = RunContext::default();
        run(&workflow, &fake.ports(), &mut context).expect("run");
        assert!(!fake.capture_annotation_requested.get());
        assert_eq!(fake.clipboard_images.borrow().len(), 1);
        assert_eq!(fake.annotate_calls.get(), 1);
    }

    #[test]
    fn every_capture_kind_reaches_the_capture_port() {
        for kind in [
            CaptureKind::Region,
            CaptureKind::Window,
            CaptureKind::Screen,
            CaptureKind::LastRegion,
        ] {
            let fake = Fake::new();
            let workflow = flow("Capture", vec![capture(kind)]);
            let mut context = RunContext::default();
            run(&workflow, &fake.ports(), &mut context).expect("run");
            assert_eq!(fake.capture_calls.borrow().as_slice(), &[kind]);
            assert!(context.image.is_some());
        }
    }

    #[test]
    fn a_not_available_capture_reports_before_running_later_steps() {
        let fake = Fake::new();
        fake.capture_mode.set(Mode::NotAvailable);
        let workflow = flow(
            "Capture",
            vec![capture(CaptureKind::Window), Step::Save, Step::Notify],
        );
        let mut context = RunContext::default();
        let error = run(&workflow, &fake.ports(), &mut context).expect_err("not available");
        assert_eq!(
            error.kind,
            RunErrorKind::NotAvailableYet { step: "Capture" }
        );
        assert_eq!(error.to_string(), "Capture is not available yet");
        assert!(error.report.outcomes.is_empty());
        assert_eq!(fake.save_calls.get(), 0);
        assert!(fake.notices.borrow().is_empty());
    }

    #[test]
    fn record_stops_before_running_when_not_available() {
        let fake = Fake::new();
        fake.record_mode.set(Mode::NotAvailable);
        let workflow = flow(
            "Bug report clip",
            vec![
                capture(CaptureKind::Region),
                record(RecordKind::Video),
                Step::ConvertToGif,
                Step::Notify,
            ],
        );
        let mut context = RunContext::default();
        let error = run(&workflow, &fake.ports(), &mut context).expect_err("not available");
        assert_eq!(error.kind, RunErrorKind::NotAvailableYet { step: "Record" });
        assert_eq!(error.to_string(), "Record is not available yet");
        assert_eq!(error.report.outcomes.len(), 1);
        assert!(context.image.is_some());
        assert!(context.recording.is_none());
        assert_eq!(fake.gif_calls.get(), 0);
        assert!(fake.notices.borrow().is_empty());
    }

    #[test]
    fn a_ready_record_sets_the_recording() {
        let fake = Fake::new();
        let workflow = flow("Record", vec![record(RecordKind::Gif)]);
        let mut context = RunContext::default();
        let report = run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(fake.record_calls.borrow().as_slice(), &[RecordKind::Gif]);
        assert_eq!(
            context.recording.as_deref(),
            Some(Path::new("C:/Temp/recording.mp4"))
        );
        assert_eq!(report.recording, context.recording);
    }

    #[test]
    fn save_receives_the_captured_image() {
        let fake = Fake::new();
        let workflow = flow(
            "Save quietly",
            vec![capture(CaptureKind::Screen), Step::Save],
        );
        let mut context = RunContext::default();
        run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(fake.save_calls.get(), 1);
        assert!(fake.save_had_image.get());
        assert_eq!(
            context.saved_file.as_deref(),
            Some(Path::new("C:/Pictures/shot.png"))
        );
    }

    #[test]
    fn copy_image_requires_an_image() {
        let fake = Fake::new();
        let workflow = flow(
            "Record and copy",
            vec![record(RecordKind::Video), Step::CopyImage],
        );
        let mut context = RunContext::default();
        let error = run(&workflow, &fake.ports(), &mut context).expect_err("no image");
        assert_eq!(
            error.kind,
            RunErrorKind::Step {
                number: 2,
                step: "Copy image",
                message: "There is no image to copy.".to_string(),
            }
        );
        assert_eq!(error.report.outcomes.len(), 1);
        assert!(fake.clipboard_images.borrow().is_empty());
    }

    #[test]
    fn clipboard_failures_stop_the_workflow() {
        let fake = Fake::new();
        fake.clipboard_mode.set(Mode::Fail);
        let workflow = flow(
            "Screenshot to link",
            vec![capture(CaptureKind::Region), Step::CopyImage],
        );
        let mut context = RunContext::default();
        let error = run(&workflow, &fake.ports(), &mut context).expect_err("clipboard");
        assert_eq!(
            error.kind,
            RunErrorKind::Step {
                number: 2,
                step: "Copy image",
                message: "The clipboard could not be written.".to_string(),
            }
        );
        assert!(!context.copied_image);
    }

    #[test]
    fn upload_hands_off_and_copy_link_runs_later() {
        let fake = Fake::new();
        let workflow = flow(
            "Screenshot to link",
            vec![
                capture(CaptureKind::Region),
                Step::Upload {
                    dest: Some(DestId::new("imgur")),
                },
                Step::CopyLink {
                    format: LinkFormat::Markdown,
                },
                Step::Notify,
            ],
        );
        let mut context = RunContext::default();
        let report = run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(report.outcomes.len(), 4);
        assert_eq!(report.deferred, vec![2]);
        assert_eq!(
            report.outcomes[1].status,
            StepStatus::HandedOff {
                upload_id: UploadId::new(7)
            }
        );
        assert_eq!(
            fake.upload_calls.borrow().as_slice(),
            &[(Some(DestId::new("imgur")), true)]
        );
        assert!(context.link.is_none());
        assert!(fake.clipboard_texts.borrow().is_empty());
        assert_eq!(context.upload_id, Some(UploadId::new(7)));
        assert_eq!(fake.notices.borrow().len(), 1);
        let resumed = resume_after_upload(
            &workflow,
            &fake.ports(),
            &mut context,
            Uploaded {
                upload_id: UploadId::new(7),
                link: "https://i.example.com/shot.png".to_string(),
                page_link: None,
                file_name: Some("shot.png".to_string()),
            },
        )
        .expect("resume");
        assert_eq!(resumed.outcomes.len(), 1);
        assert_eq!(
            fake.clipboard_texts.borrow().as_slice(),
            &["![shot.png](https://i.example.com/shot.png)".to_string()]
        );
        assert_eq!(
            context.link.as_deref(),
            Some("https://i.example.com/shot.png")
        );
        assert_eq!(
            context.copied_text.as_deref(),
            Some("![shot.png](https://i.example.com/shot.png)")
        );
    }

    #[test]
    fn resume_rejects_an_upload_from_another_run() {
        let fake = Fake::new();
        let workflow = flow(
            "Screenshot to link",
            vec![capture(CaptureKind::Region), Step::Upload { dest: None }],
        );
        let mut context = RunContext::default();
        run(&workflow, &fake.ports(), &mut context).expect("run");
        let error = resume_after_upload(
            &workflow,
            &fake.ports(),
            &mut context,
            Uploaded {
                upload_id: UploadId::new(99),
                link: "https://i.example.com/shot.png".to_string(),
                page_link: None,
                file_name: None,
            },
        )
        .expect_err("mismatch");
        assert_eq!(error.kind, RunErrorKind::UploadMismatch);
        assert!(fake.clipboard_texts.borrow().is_empty());
    }

    #[test]
    fn upload_failure_reports_the_saved_file_and_stops() {
        let fake = Fake::new();
        fake.upload_mode.set(Mode::Fail);
        let workflow = flow(
            "Screenshot to link",
            vec![
                capture(CaptureKind::Region),
                Step::Save,
                Step::Upload { dest: None },
                Step::Notify,
            ],
        );
        let mut context = RunContext::default();
        let error = run(&workflow, &fake.ports(), &mut context).expect_err("upload");
        assert_eq!(
            error.kind,
            RunErrorKind::Step {
                number: 3,
                step: "Upload",
                message: "upload failed".to_string(),
            }
        );
        assert_eq!(error.report.outcomes.len(), 2);
        assert_eq!(
            error.report.saved_file.as_deref(),
            Some(Path::new("C:/Pictures/shot.png"))
        );
        assert!(error.report.upload_id.is_none());
        assert!(fake.notices.borrow().is_empty());
    }

    #[test]
    fn save_failure_reports_the_capture_and_stops() {
        let fake = Fake::new();
        fake.save_mode.set(Mode::Fail);
        let workflow = flow(
            "Save quietly",
            vec![capture(CaptureKind::Screen), Step::Save, Step::Notify],
        );
        let mut context = RunContext::default();
        let error = run(&workflow, &fake.ports(), &mut context).expect_err("save");
        assert_eq!(
            error.kind,
            RunErrorKind::Step {
                number: 2,
                step: "Save",
                message: "save failed".to_string(),
            }
        );
        assert!(error.report.image);
        assert_eq!(error.report.outcomes.len(), 1);
        assert!(error.report.saved_file.is_none());
        assert!(fake.notices.borrow().is_empty());
    }

    #[test]
    fn extract_text_is_not_available_until_it_is_implemented() {
        let fake = Fake::new();
        fake.text_mode.set(Mode::NotAvailable);
        let workflow = flow(
            "Grab text",
            vec![
                capture(CaptureKind::Region),
                Step::ExtractText,
                Step::CopyText,
            ],
        );
        let mut context = RunContext::default();
        let error = run(&workflow, &fake.ports(), &mut context).expect_err("text");
        assert_eq!(
            error.kind,
            RunErrorKind::NotAvailableYet {
                step: "Extract text"
            }
        );
        assert_eq!(error.to_string(), "Extract text is not available yet");
        assert_eq!(error.report.outcomes.len(), 1);
        assert!(context.text.is_none());
        assert!(fake.clipboard_texts.borrow().is_empty());
    }

    #[test]
    fn extract_text_and_copy_text_work_when_the_port_is_ready() {
        let fake = Fake::new();
        let workflow = flow(
            "Grab text",
            vec![
                capture(CaptureKind::Region),
                Step::ExtractText,
                Step::CopyText,
            ],
        );
        let mut context = RunContext::default();
        run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(fake.text_calls.get(), 1);
        assert_eq!(context.text.as_deref(), Some("recognised text"));
        assert_eq!(
            fake.clipboard_texts.borrow().as_slice(),
            &["recognised text".to_string()]
        );
        assert_eq!(context.copied_text.as_deref(), Some("recognised text"));
    }

    #[test]
    fn convert_to_gif_is_not_available_until_it_is_implemented() {
        let fake = Fake::new();
        fake.gif_mode.set(Mode::NotAvailable);
        let workflow = flow(
            "Bug report clip",
            vec![record(RecordKind::Video), Step::ConvertToGif],
        );
        let mut context = RunContext::default();
        let error = run(&workflow, &fake.ports(), &mut context).expect_err("gif");
        assert_eq!(
            error.kind,
            RunErrorKind::NotAvailableYet {
                step: "Convert to GIF"
            }
        );
        assert_eq!(error.to_string(), "Convert to GIF is not available yet");
        assert!(context.recording.is_some());
        assert!(context.converted.is_none());
    }

    #[test]
    fn a_ready_gif_conversion_sets_the_output() {
        let fake = Fake::new();
        let workflow = flow(
            "Bug report clip",
            vec![record(RecordKind::Video), Step::ConvertToGif],
        );
        let mut context = RunContext::default();
        let report = run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(fake.gif_calls.get(), 1);
        assert_eq!(
            context.converted.as_deref(),
            Some(Path::new("C:/Temp/recording.gif"))
        );
        assert_eq!(report.converted, context.converted);
    }

    #[test]
    fn a_codec_failure_stops_after_the_recording() {
        let fake = Fake::new();
        fake.gif_mode.set(Mode::Fail);
        let workflow = flow(
            "Bug report clip",
            vec![record(RecordKind::Video), Step::ConvertToGif, Step::Notify],
        );
        let mut context = RunContext::default();
        let error = run(&workflow, &fake.ports(), &mut context).expect_err("gif");
        assert_eq!(
            error.kind,
            RunErrorKind::Step {
                number: 2,
                step: "Convert to GIF",
                message: "codec failed".to_string(),
            }
        );
        assert_eq!(error.report.outcomes.len(), 1);
        assert!(context.recording.is_some());
        assert!(fake.notices.borrow().is_empty());
    }

    #[test]
    fn notify_and_play_sound_reach_their_ports() {
        let fake = Fake::new();
        let workflow = flow(
            "Save quietly",
            vec![capture(CaptureKind::Screen), Step::Notify, Step::PlaySound],
        );
        let mut context = RunContext::default();
        run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(fake.notices.borrow().len(), 1);
        assert_eq!(fake.notices.borrow()[0].title, "Snapline");
        assert_eq!(fake.notices.borrow()[0].body, "Save quietly finished.");
        assert_eq!(fake.sounds.borrow().as_slice(), &[SoundId::Done]);
    }

    #[test]
    fn a_disabled_workflow_does_not_run() {
        let fake = Fake::new();
        let mut workflow = flow("Save quietly", vec![capture(CaptureKind::Screen)]);
        workflow.enabled = false;
        let mut context = RunContext::default();
        let error = run(&workflow, &fake.ports(), &mut context).expect_err("disabled");
        assert_eq!(error.kind, RunErrorKind::Disabled);
        assert_eq!(error.to_string(), "This workflow is off.");
        assert!(fake.capture_calls.borrow().is_empty());
        assert!(context.image.is_none());
    }

    #[test]
    fn an_invalid_workflow_does_not_run() {
        let fake = Fake::new();
        let workflow = flow(
            "Screenshot to link",
            vec![Step::CopyImage, Step::Upload { dest: None }],
        );
        let mut context = RunContext::default();
        let error = run(&workflow, &fake.ports(), &mut context).expect_err("invalid");
        match error.kind {
            RunErrorKind::Invalid(violations) => {
                assert_eq!(violations.len(), 1);
                assert_eq!(
                    violations[0].error,
                    crate::workflow::ValidationError::FirstStep
                );
            }
            other => panic!("unexpected error: {other:?}"),
        }
        assert!(fake.clipboard_images.borrow().is_empty());
    }

    #[test]
    fn the_default_workflow_has_no_chord_of_its_own() {
        let workflow = Workflow::new(DEFAULT_WORKFLOW_ID, DEFAULT_WORKFLOW_NAME);
        assert!(workflow.is_default());
        assert_eq!(workflow.hotkey, None);
    }

    fn uploaded(upload_id: u64) -> Uploaded {
        Uploaded {
            upload_id: UploadId::new(upload_id),
            link: "https://example.com/a.png".to_string(),
            page_link: None,
            file_name: None,
        }
    }

    #[test]
    fn file_steps_act_on_the_saved_file() {
        let fake = Fake::new();
        let workflow = flow(
            "Files",
            vec![
                capture(CaptureKind::Region),
                Step::Save,
                Step::CopyFile,
                Step::ShowInFolder,
                Step::CopyFilePath,
            ],
        );
        let mut context = RunContext::default();
        let report = run(&workflow, &fake.ports(), &mut context).expect("run");
        let saved = report.saved_file.expect("saved");
        assert_eq!(
            *fake.desktop_log.borrow(),
            vec![
                format!("copy {}", saved.display()),
                format!("show {}", saved.display()),
            ]
        );
        assert_eq!(
            *fake.clipboard_texts.borrow(),
            vec![saved.to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn delete_waits_for_the_upload_to_finish() {
        let fake = Fake::new();
        let workflow = flow(
            "Upload and delete",
            vec![
                capture(CaptureKind::Region),
                Step::Save,
                Step::Upload { dest: None },
                Step::DeleteFile,
            ],
        );
        let mut context = RunContext::default();
        let report = run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(report.deferred, vec![3]);
        assert!(fake.desktop_log.borrow().is_empty());
        let upload_id = report.upload_id.expect("upload").get();
        resume_after_upload(&workflow, &fake.ports(), &mut context, uploaded(upload_id))
            .expect("resume");
        assert_eq!(fake.desktop_log.borrow().len(), 1);
        assert!(fake.desktop_log.borrow()[0].starts_with("delete "));
    }

    #[test]
    fn delete_keeps_the_file_when_the_overlay_skips_the_upload() {
        let fake = Fake::new();
        fake.capture_action
            .set(Some(crate::ports::OverlayAction::Save));
        let workflow = flow(
            "Upload and delete",
            vec![
                capture(CaptureKind::Region),
                Step::Save,
                Step::Upload { dest: None },
                Step::DeleteFile,
            ],
        );
        run(&workflow, &fake.ports(), &mut RunContext::default()).expect("run");
        assert!(fake.desktop_log.borrow().is_empty());
        assert_eq!(fake.save_calls.get(), 1);
    }

    #[test]
    fn a_cancelled_save_as_skips_the_file_steps() {
        let fake = Fake::new();
        fake.save_as_choice.replace(None);
        let workflow = flow(
            "Save as",
            vec![
                capture(CaptureKind::Region),
                Step::SaveAs,
                Step::CopyFile,
                Step::PlaySound,
            ],
        );
        run(&workflow, &fake.ports(), &mut RunContext::default()).expect("run");
        assert_eq!(
            *fake.desktop_log.borrow(),
            vec!["save-as Screenshot 2026-11-09 120000.png".to_string()]
        );
        assert_eq!(fake.sounds.borrow().len(), 1);
    }

    #[test]
    fn file_steps_are_rejected_without_a_save() {
        let workflow = flow(
            "Files",
            vec![
                capture(CaptureKind::Region),
                Step::CopyFile,
                Step::DeleteFile,
            ],
        );
        let errors: Vec<_> = workflow
            .validate()
            .into_iter()
            .map(|violation| violation.error)
            .collect();
        assert_eq!(
            errors,
            vec![
                crate::workflow::ValidationError::FileStepWithoutSave,
                crate::workflow::ValidationError::DeleteWithoutSaveAndUpload,
            ]
        );
    }

    #[test]
    fn effects_replace_the_image_that_later_steps_use() {
        let fake = Fake::new();
        let mut workflow = Workflow::new("fx", "Effects");
        workflow.steps = vec![
            Step::Capture {
                kind: CaptureKind::Screen,
            },
            Step::Effects {
                preset: "Shadow".to_owned(),
            },
            Step::CopyImage,
        ];
        let mut context = RunContext::default();
        run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(fake.clipboard_images.borrow()[0].width(), 3);
    }

    #[test]
    fn pin_and_print_act_on_the_captured_image() {
        let fake = Fake::new();
        let workflow = flow(
            "Pin",
            vec![capture(CaptureKind::Region), Step::Pin, Step::Print],
        );
        run(&workflow, &fake.ports(), &mut RunContext::default()).expect("run");
        assert_eq!(*fake.desktop_log.borrow(), vec!["pin", "print"]);
    }

    #[test]
    fn a_missed_qr_scan_does_not_stop_the_workflow() {
        let fake = Fake::new();
        let workflow = flow(
            "Scan",
            vec![
                capture(CaptureKind::Region),
                Step::ScanQr,
                Step::CopyText,
                Step::PlaySound,
            ],
        );
        run(&workflow, &fake.ports(), &mut RunContext::default()).expect("run");
        assert!(fake.clipboard_texts.borrow().is_empty());
        assert_eq!(fake.sounds.borrow().len(), 1);
    }

    #[test]
    fn link_steps_run_once_the_upload_has_a_link() {
        let fake = Fake::new();
        let workflow = flow(
            "Upload and share",
            vec![
                capture(CaptureKind::Region),
                Step::Upload { dest: None },
                Step::OpenLink,
                Step::ShowQrCode,
                Step::ShareLink {
                    service: crate::workflow::ShareService::X,
                },
            ],
        );
        let mut context = RunContext::default();
        let report = run(&workflow, &fake.ports(), &mut context).expect("run");
        assert_eq!(report.deferred, vec![2, 3, 4]);
        assert!(fake.desktop_log.borrow().is_empty());
        let upload_id = report.upload_id.expect("upload").get();
        resume_after_upload(&workflow, &fake.ports(), &mut context, uploaded(upload_id))
            .expect("resume");
        assert_eq!(
            *fake.desktop_log.borrow(),
            vec![
                "open https://example.com/a.png",
                "pin",
                "open https://x.com/intent/tweet?url=https%3A%2F%2Fexample.com%2Fa.png",
            ]
        );
    }

    #[test]
    fn program_arguments_keep_the_file_as_one_argument() {
        assert_eq!(
            program_args("", "C:/My Shots/a.png"),
            vec!["C:/My Shots/a.png"]
        );
        assert_eq!(
            program_args("-o \"two words\" --in=%input \"\"", "a b.png"),
            vec!["-o", "two words", "--in=a b.png", ""]
        );
    }

    #[test]
    fn a_declined_upload_skips_the_upload_and_its_follow_ups() {
        let fake = Fake::new();
        let workflow = flow(
            "Ask first",
            vec![
                capture(CaptureKind::Region),
                Step::Save,
                Step::ConfirmUpload,
                Step::Upload { dest: None },
                Step::CopyLink {
                    format: LinkFormat::Direct,
                },
                Step::OpenLink,
                Step::DeleteFile,
            ],
        );
        let report = run(&workflow, &fake.ports(), &mut RunContext::default()).expect("run");
        assert!(report.deferred.is_empty());
        assert!(fake.upload_calls.borrow().is_empty());
        assert_eq!(*fake.desktop_log.borrow(), vec!["confirm"]);
    }

    #[test]
    fn a_thumbnail_is_saved_beside_the_file() {
        assert_eq!(
            thumbnail_path(Path::new("/shots/a.jpg")),
            PathBuf::from("/shots/a-thumbnail.png")
        );
    }

    #[test]
    fn the_picked_tasks_replace_the_later_steps() {
        let fake = Fake::new();
        fake.pick
            .replace(Some(vec!["Pin to screen", "Show link window"]));
        let workflow = flow(
            "Pick",
            vec![
                capture(CaptureKind::Region),
                Step::ChooseTasks,
                Step::PlaySound,
            ],
        );
        let mut context = RunContext::default();
        let report = run(&workflow, &fake.ports(), &mut context).expect("run");
        assert!(fake.sounds.borrow().is_empty());
        assert_eq!(*fake.desktop_log.borrow(), vec!["pin"]);
        let upload_id = report.upload_id.expect("upload").get();
        resume_after_upload(&workflow, &fake.ports(), &mut context, uploaded(upload_id))
            .expect("resume");
        assert_eq!(
            fake.desktop_log.borrow().last().map(String::as_str),
            Some("window https://example.com/a.png 4")
        );
    }

    #[test]
    fn closing_the_picker_cancels_the_run() {
        let fake = Fake::new();
        let workflow = flow(
            "Pick",
            vec![
                capture(CaptureKind::Region),
                Step::ChooseTasks,
                Step::PlaySound,
            ],
        );
        let error = run(&workflow, &fake.ports(), &mut RunContext::default()).expect_err("cancel");
        assert_eq!(
            error.kind,
            RunErrorKind::Cancelled {
                step: "Choose tasks"
            }
        );
        assert!(fake.sounds.borrow().is_empty());
    }
}
