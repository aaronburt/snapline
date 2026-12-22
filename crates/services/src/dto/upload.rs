use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UploadStatus {
    Queued,
    Uploading,
    BackingOff,
    Paused,
    Done,
    Failed,
    OutcomeUnknown,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadState {
    pub id: u64,
    pub capture_id: Option<i64>,
    pub file_name: String,
    pub dest: String,
    pub run_id: Option<String>,
    pub status: UploadStatus,
    pub cancellable: bool,
    pub progress_available: bool,
    pub sent: u64,
    pub total: u64,
    pub link_batch: Option<UploadLinkBatch>,
    pub attempts: u32,
    pub link: Option<String>,
    pub page_link: Option<String>,
    pub deletion_link: Option<String>,
    pub error: Option<String>,
    pub retry_in_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadLinkBatch {
    pub id: String,
    pub index: u32,
    pub size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "camelCase")]
pub enum UploadReq {
    Ping,
    State {
        id: u64,
    },
    Cancel {
        id: u64,
    },
    Retry {
        id: u64,
    },
    Pause {
        id: u64,
    },
    Resume {
        id: u64,
    },
    SetQueuePaused {
        paused: bool,
    },
    QueueState,
    List,
    LastLink,
    PickAndUpload,
    UploadWatched {
        paths: Vec<String>,
    },
    UploadPaths {
        paths: Vec<String>,
    },
    UploadText {
        text: String,
    },
    UploadUrl {
        url: String,
    },
    CopyLink {
        link: String,
    },
    UploadElsewhere {
        capture_id: i64,
        dest: String,
    },
    HoldForHistory {
        operation_id: String,
        path: String,
        dest: String,
    },
    Destination(DestinationReq),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "camelCase")]
pub enum UploadResp {
    Pong,
    State(UploadState),
    States(Vec<UploadState>),
    LastLink { link: Option<String> },
    LinkCopied,
    Accepted { id: u64 },
    AcceptedMany { ids: Vec<u64> },
    Cancelled { id: u64 },
    Retried { id: u64 },
    Paused { id: u64 },
    Resumed { id: u64 },
    QueuePaused { paused: bool },
    Destination(DestinationResp),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DestinationKindDto {
    S3,
    Gist,
    Sftp,
    Ftp,
    Dropbox,
    GoogleDrive,
    #[serde(rename = "onedrive")]
    OneDrive,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DestinationStatusDto {
    Configured,
    NotSetUp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DestinationActionDto {
    Configure,
    SetUp,
    Edit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DestinationHeaderDto {
    pub name: String,
    pub saved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DestinationViewDto {
    pub id: String,
    pub kind: DestinationKindDto,
    pub name: String,
    pub detail: String,
    pub status: DestinationStatusDto,
    pub action: DestinationActionDto,
    pub configured: bool,
    pub client_id_saved: bool,
    pub endpoint: Option<String>,
    pub region: Option<String>,
    pub bucket: Option<String>,
    pub path_prefix: Option<String>,
    pub public_url_pattern: Option<String>,
    pub acl_public_read: bool,
    pub access_key_id_saved: bool,
    pub secret_access_key_saved: bool,
    pub method: Option<String>,
    pub request_url: Option<String>,
    pub body: Option<String>,
    pub file_form_field: Option<String>,
    pub link: Option<String>,
    pub thumbnail: Option<String>,
    pub deletion: Option<String>,
    pub error_message: Option<String>,
    pub headers: Vec<DestinationHeaderDto>,
    pub parameters: Vec<DestinationHeaderDto>,
    pub arguments: Vec<DestinationHeaderDto>,
    pub data: Option<String>,
    pub imported_from_sxcu: bool,
    pub uploads_files: bool,
    pub shortens_links: bool,
    pub text_only: bool,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub auth_method: Option<String>,
    pub private_key_path: Option<String>,
    pub remote_folder: Option<String>,
    pub password_saved: bool,
    pub passphrase_saved: bool,
    pub security: Option<String>,
    pub app_id: Option<String>,
    pub connected: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DestinationHeaderInput {
    pub name: String,
    pub value: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DestinationInput {
    pub id: Option<String>,
    pub kind: DestinationKindDto,
    pub name: Option<String>,
    pub client_id: Option<String>,
    pub endpoint: Option<String>,
    pub region: Option<String>,
    pub bucket: Option<String>,
    pub access_key_id: Option<String>,
    pub secret_access_key: Option<String>,
    pub path_prefix: Option<String>,
    pub public_url_pattern: Option<String>,
    pub acl_public_read: Option<bool>,
    pub method: Option<String>,
    pub request_url: Option<String>,
    pub body: Option<String>,
    pub file_form_field: Option<String>,
    pub link: Option<String>,
    pub thumbnail: Option<String>,
    pub deletion: Option<String>,
    pub error_message: Option<String>,
    pub headers: Vec<DestinationHeaderInput>,
    pub parameters: Option<Vec<DestinationHeaderInput>>,
    pub arguments: Option<Vec<DestinationHeaderInput>>,
    pub data: Option<String>,
    pub imported_from_sxcu: Option<bool>,
    pub text_only: Option<bool>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub auth_method: Option<String>,
    pub private_key_path: Option<String>,
    pub remote_folder: Option<String>,
    pub password: Option<String>,
    pub passphrase: Option<String>,
    pub security: Option<String>,
    pub app_id: Option<String>,
}

fn redacted(entries: &[DestinationHeaderInput]) -> Vec<DestinationHeaderInput> {
    entries
        .iter()
        .map(|entry| DestinationHeaderInput {
            name: entry.name.clone(),
            value: entry.value.as_ref().map(|_| "***".to_owned()),
        })
        .collect()
}

impl std::fmt::Debug for DestinationInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DestinationInput")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("name", &self.name)
            .field("client_id", &self.client_id.as_ref().map(|_| "***"))
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("access_key_id", &self.access_key_id.as_ref().map(|_| "***"))
            .field(
                "secret_access_key",
                &self.secret_access_key.as_ref().map(|_| "***"),
            )
            .field("path_prefix", &self.path_prefix)
            .field("public_url_pattern", &self.public_url_pattern)
            .field("acl_public_read", &self.acl_public_read)
            .field("method", &self.method)
            .field("request_url", &self.request_url)
            .field("body", &self.body)
            .field("file_form_field", &self.file_form_field)
            .field("link", &self.link)
            .field("thumbnail", &self.thumbnail)
            .field("deletion", &self.deletion)
            .field("error_message", &self.error_message)
            .field("headers", &redacted(&self.headers))
            .field("parameters", &self.parameters.as_deref().map(redacted))
            .field("arguments", &self.arguments.as_deref().map(redacted))
            .field("data", &self.data.as_ref().map(|_| "***"))
            .field("imported_from_sxcu", &self.imported_from_sxcu)
            .field("text_only", &self.text_only)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("auth_method", &self.auth_method)
            .field("private_key_path", &self.private_key_path)
            .field("remote_folder", &self.remote_folder)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .field("passphrase", &self.passphrase.as_ref().map(|_| "***"))
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DestinationTestStatusDto {
    NotTested,
    Succeeded,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DestinationTestOutcomeDto {
    pub status: DestinationTestStatusDto,
    pub link: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "camelCase")]
pub enum DestinationReq {
    List,
    Add {
        kind: DestinationKindDto,
    },
    Save {
        input: DestinationInput,
    },
    Remove {
        id: String,
    },
    Test {
        id: String,
    },
    Connect {
        id: String,
    },
    ImportSxcu,
    ExportSxcu {
        id: String,
        include_header_values: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "camelCase")]
pub enum DestinationResp {
    Destinations(Vec<DestinationViewDto>),
    Destination(DestinationViewDto),
    Removed {
        id: String,
    },
    Test {
        outcome: DestinationTestOutcomeDto,
    },
    Imported {
        destination: Option<DestinationViewDto>,
        warnings: Vec<String>,
    },
    Exported {
        path: Option<String>,
    },
}
