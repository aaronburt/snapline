use serde::{Deserialize, Serialize};

use crate::ids::DestId;
use crate::link_format::LinkFormat;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureKind {
    #[serde(alias = "scrolling")]
    Region,
    Window,
    Screen,
    LastRegion,
    MultiRegion,
    Ellipse,
    Freehand,
}

impl CaptureKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Region => "Region",
            Self::Window => "Window",
            Self::Screen => "Screen",
            Self::LastRegion => "Last region",
            Self::MultiRegion => "Multiple regions",
            Self::Ellipse => "Ellipse",
            Self::Freehand => "Freehand",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    Video,
    Gif,
    Window,
}

impl RecordKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Video => "Video",
            Self::Gif => "GIF",
            Self::Window => "Window",
        }
    }
}

pub const DEFAULT_THUMBNAIL_WIDTH: u32 = 200;

fn default_thumbnail_width() -> u32 {
    DEFAULT_THUMBNAIL_WIDTH
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareService {
    #[default]
    Email,
    X,
    Facebook,
    Reddit,
    LinkedIn,
}

impl ShareService {
    pub const ALL: [Self; 5] = [
        Self::Email,
        Self::X,
        Self::Facebook,
        Self::Reddit,
        Self::LinkedIn,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Email => "Email",
            Self::X => "X",
            Self::Facebook => "Facebook",
            Self::Reddit => "Reddit",
            Self::LinkedIn => "LinkedIn",
        }
    }

    pub fn url(self, link: &str) -> String {
        let link = encode_component(link);
        match self {
            Self::Email => format!("mailto:?body={link}"),
            Self::X => format!("https://x.com/intent/tweet?url={link}"),
            Self::Facebook => format!("https://www.facebook.com/sharer/sharer.php?u={link}"),
            Self::Reddit => format!("https://www.reddit.com/submit?url={link}"),
            Self::LinkedIn => {
                format!("https://www.linkedin.com/sharing/share-offsite/?url={link}")
            }
        }
    }
}

fn encode_component(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Step {
    Capture {
        kind: CaptureKind,
    },
    Record {
        kind: RecordKind,
    },
    CopyImage,
    Annotate,
    Effects {
        preset: String,
    },
    Save,
    Upload {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dest: Option<DestId>,
    },
    CopyLink {
        #[serde(with = "crate::workflow::serde_link_format")]
        format: LinkFormat,
    },
    ExtractText,
    CopyText,
    ConvertToGif,
    Notify,
    PlaySound,
    SaveAs,
    CopyFile,
    CopyFilePath,
    CopyFolderPath,
    ShowInFolder,
    DeleteFile,
    Pin,
    Print,
    ScanQr,
    OpenLink,
    ShowQrCode,
    ShareLink {
        #[serde(default)]
        service: ShareService,
    },
    RunProgram {
        #[serde(default)]
        program: String,
        #[serde(default)]
        args: String,
    },
    SaveThumbnail {
        #[serde(default = "default_thumbnail_width")]
        width: u32,
    },
    ConfirmUpload,
    ChooseTasks,
    ShowLinkWindow,
}

impl Step {
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Capture { .. } => "Capture",
            Self::Record { .. } => "Record",
            Self::CopyImage => "Copy image",
            Self::Annotate => "Annotate",
            Self::Effects { .. } => "Add effects",
            Self::Save => "Save",
            Self::Upload { .. } => "Upload",
            Self::CopyLink { .. } => "Copy link",
            Self::ExtractText => "Extract text",
            Self::CopyText => "Copy text",
            Self::ConvertToGif => "Convert to GIF",
            Self::Notify => "Notify",
            Self::PlaySound => "Play sound",
            Self::SaveAs => "Save as",
            Self::CopyFile => "Copy file",
            Self::CopyFilePath => "Copy file path",
            Self::CopyFolderPath => "Copy folder path",
            Self::ShowInFolder => "Show in folder",
            Self::DeleteFile => "Delete file",
            Self::Pin => "Pin to screen",
            Self::Print => "Print",
            Self::ScanQr => "Scan QR code",
            Self::OpenLink => "Open link",
            Self::ShowQrCode => "Show QR code",
            Self::ShareLink { .. } => "Share link",
            Self::RunProgram { .. } => "Run program",
            Self::SaveThumbnail { .. } => "Save thumbnail",
            Self::ConfirmUpload => "Confirm upload",
            Self::ChooseTasks => "Choose tasks",
            Self::ShowLinkWindow => "Show link window",
        }
    }

    pub const fn unavailable_label(&self) -> &'static str {
        self.label()
    }

    pub const fn is_capture_or_record(&self) -> bool {
        matches!(self, Self::Capture { .. } | Self::Record { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_links_are_percent_encoded() {
        assert_eq!(
            ShareService::Reddit.url("https://e.com/a b?x=1&y=2"),
            "https://www.reddit.com/submit?url=https%3A%2F%2Fe.com%2Fa%20b%3Fx%3D1%26y%3D2"
        );
    }

    #[test]
    fn capture_kinds_use_the_editor_names() {
        assert_eq!(CaptureKind::Region.label(), "Region");
        assert_eq!(CaptureKind::Window.label(), "Window");
        assert_eq!(CaptureKind::Screen.label(), "Screen");
        assert_eq!(CaptureKind::LastRegion.label(), "Last region");
    }

    #[test]
    fn record_kinds_use_the_editor_names() {
        assert_eq!(RecordKind::Video.label(), "Video");
        assert_eq!(RecordKind::Gif.label(), "GIF");
        assert_eq!(RecordKind::Window.label(), "Window");
    }

    #[test]
    fn every_step_has_the_editor_label() {
        let steps = [
            (
                Step::Capture {
                    kind: CaptureKind::Region,
                },
                "Capture",
            ),
            (
                Step::Record {
                    kind: RecordKind::Video,
                },
                "Record",
            ),
            (Step::CopyImage, "Copy image"),
            (Step::Annotate, "Annotate"),
            (
                Step::Effects {
                    preset: String::new(),
                },
                "Add effects",
            ),
            (Step::Save, "Save"),
            (Step::Upload { dest: None }, "Upload"),
            (
                Step::CopyLink {
                    format: LinkFormat::Direct,
                },
                "Copy link",
            ),
            (Step::ExtractText, "Extract text"),
            (Step::CopyText, "Copy text"),
            (Step::ConvertToGif, "Convert to GIF"),
            (Step::Notify, "Notify"),
            (Step::PlaySound, "Play sound"),
            (Step::SaveAs, "Save as"),
            (Step::CopyFile, "Copy file"),
            (Step::CopyFilePath, "Copy file path"),
            (Step::CopyFolderPath, "Copy folder path"),
            (Step::ShowInFolder, "Show in folder"),
            (Step::DeleteFile, "Delete file"),
            (Step::Pin, "Pin to screen"),
            (Step::Print, "Print"),
            (Step::ScanQr, "Scan QR code"),
            (Step::OpenLink, "Open link"),
            (Step::ShowQrCode, "Show QR code"),
            (
                Step::ShareLink {
                    service: ShareService::Email,
                },
                "Share link",
            ),
            (
                Step::RunProgram {
                    program: String::new(),
                    args: String::new(),
                },
                "Run program",
            ),
            (Step::SaveThumbnail { width: 200 }, "Save thumbnail"),
            (Step::ConfirmUpload, "Confirm upload"),
            (Step::ChooseTasks, "Choose tasks"),
            (Step::ShowLinkWindow, "Show link window"),
        ];
        for (step, label) in steps {
            assert_eq!(step.label(), label);
        }
    }

    #[test]
    fn unavailable_steps_use_their_normal_names() {
        assert_eq!(
            Step::Record {
                kind: RecordKind::Video
            }
            .unavailable_label(),
            "Record"
        );
        assert_eq!(Step::ConvertToGif.unavailable_label(), "Convert to GIF");
        assert_eq!(Step::ExtractText.unavailable_label(), "Extract text");
        assert_eq!(
            Step::Capture {
                kind: CaptureKind::Region
            }
            .unavailable_label(),
            "Capture"
        );
    }

    #[test]
    fn capture_and_record_count_as_the_first_step() {
        assert!(Step::Capture {
            kind: CaptureKind::Screen
        }
        .is_capture_or_record());
        assert!(Step::Record {
            kind: RecordKind::Gif
        }
        .is_capture_or_record());
        assert!(!Step::CopyImage.is_capture_or_record());
    }
}
