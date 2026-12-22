use std::mem::discriminant;

use crate::link_format::LinkFormat;

use super::{Step, DEFAULT_THUMBNAIL_WIDTH};

fn catalogue() -> [Step; 23] {
    [
        Step::Annotate,
        Step::CopyImage,
        Step::Pin,
        Step::Print,
        Step::ScanQr,
        Step::ExtractText,
        Step::CopyText,
        Step::Save,
        Step::SaveAs,
        Step::SaveThumbnail {
            width: DEFAULT_THUMBNAIL_WIDTH,
        },
        Step::CopyFile,
        Step::CopyFilePath,
        Step::CopyFolderPath,
        Step::ShowInFolder,
        Step::ConfirmUpload,
        Step::Upload { dest: None },
        Step::CopyLink {
            format: LinkFormat::Direct,
        },
        Step::OpenLink,
        Step::ShowQrCode,
        Step::ShowLinkWindow,
        Step::DeleteFile,
        Step::PlaySound,
        Step::Notify,
    ]
}

fn needs_image(step: &Step) -> bool {
    matches!(
        step,
        Step::Annotate
            | Step::CopyImage
            | Step::Pin
            | Step::Print
            | Step::ScanQr
            | Step::ExtractText
            | Step::CopyText
            | Step::SaveThumbnail { .. }
            | Step::Effects { .. }
    )
}

pub(super) fn candidates(configured: &[Step], has_image: bool) -> Vec<(Step, bool)> {
    let catalogue = catalogue();
    let rank = |step: &Step| {
        if matches!(step, Step::Effects { .. }) {
            return 0;
        }
        catalogue
            .iter()
            .position(|other| discriminant(other) == discriminant(step))
            .unwrap_or(catalogue.len())
    };
    let mut list: Vec<(Step, bool)> = configured
        .iter()
        .filter(|step| **step != Step::ChooseTasks)
        .map(|step| (step.clone(), true))
        .collect();
    for (position, step) in catalogue.iter().enumerate() {
        if list
            .iter()
            .any(|(other, _)| discriminant(other) == discriminant(step))
        {
            continue;
        }
        let at = list
            .iter()
            .position(|(other, _)| rank(other) > position)
            .unwrap_or(list.len());
        list.insert(at, (step.clone(), false));
    }
    list.retain(|(step, _)| has_image || !needs_image(step));
    list
}

fn prerequisites(step: &Step, done: &[Step]) -> Vec<Step> {
    let has = |wanted: fn(&Step) -> bool| done.iter().any(wanted);
    let mut missing = Vec::new();
    let saved = has(|step| matches!(step, Step::Save));
    let saved_any = saved || has(|step| matches!(step, Step::SaveAs));
    let file_step = matches!(
        step,
        Step::CopyFile
            | Step::CopyFilePath
            | Step::CopyFolderPath
            | Step::ShowInFolder
            | Step::SaveThumbnail { .. }
            | Step::RunProgram { .. }
    );
    if (file_step && !saved_any) || (*step == Step::DeleteFile && !saved) {
        missing.push(Step::Save);
    }
    if step.follows_upload() && !has(|step| matches!(step, Step::Upload { .. })) {
        missing.push(Step::Upload { dest: None });
    }
    if *step == Step::CopyText && !has(|step| matches!(step, Step::ExtractText | Step::ScanQr)) {
        missing.push(Step::ExtractText);
    }
    missing
}

pub(super) fn complete(before: &[Step], chosen: Vec<Step>) -> Vec<Step> {
    let mut done = before.to_vec();
    for step in chosen {
        for needed in prerequisites(&step, &done) {
            done.push(needed);
        }
        let already_added = matches!(step, Step::Save | Step::ExtractText | Step::Upload { .. })
            && done[before.len()..].contains(&step);
        if !already_added {
            done.push(step);
        }
    }
    done.split_off(before.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_steps_are_ticked_and_the_rest_offered() {
        let list = candidates(&[Step::Save, Step::PlaySound], true);
        let ticked: Vec<&Step> = list
            .iter()
            .filter(|(_, checked)| *checked)
            .map(|(step, _)| step)
            .collect();
        assert_eq!(ticked, vec![&Step::Save, &Step::PlaySound]);
        assert_eq!(list.len(), catalogue().len());
        assert!(candidates(&[], false)
            .iter()
            .all(|(step, _)| !needs_image(step)));
    }

    #[test]
    fn missing_prerequisites_are_added_once() {
        let steps = complete(&[], vec![Step::CopyFile, Step::Save, Step::OpenLink]);
        assert_eq!(
            steps,
            vec![
                Step::Save,
                Step::CopyFile,
                Step::Upload { dest: None },
                Step::OpenLink,
            ]
        );
    }

    #[test]
    fn unticked_outputs_are_offered_after_configured_effects() {
        let effects = Step::Effects {
            preset: "Border".to_string(),
        };
        let list = candidates(&[effects.clone(), Step::Save], true);
        let position = |wanted: &Step| list.iter().position(|(step, _)| step == wanted);
        assert!(position(&Step::CopyImage) > position(&effects));
    }
}
