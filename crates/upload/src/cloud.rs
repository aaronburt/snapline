use std::fmt;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::error::UploadError;
use crate::http::{HttpTransport, Request, Response, USER_AGENT};
use crate::oauth::{self, App};
use crate::queue::{
    DeletionLink, SecretStore, UploadFile, Uploaded, Uploader, MAX_BUFFERED_UPLOAD_BYTES,
};
use crate::s3::sigv4::encode_component;
use crate::sftp::safe_file_name;

pub const CLIENT_SECRET_FIELD: &str = "client_secret";
pub const REFRESH_TOKEN_FIELD: &str = "refresh_token";

const DROPBOX_API: &str = "https://api.dropboxapi.com/2";
const DROPBOX_CONTENT: &str = "https://content.dropboxapi.com/2";
const DRIVE_API: &str = "https://www.googleapis.com/drive/v3";
const DRIVE_UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3";
const GRAPH_DRIVE: &str = "https://graph.microsoft.com/v1.0/me/drive";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudProvider {
    Dropbox,
    GoogleDrive,
    OneDrive,
}

impl CloudProvider {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dropbox => "dropbox",
            Self::GoogleDrive => "google_drive",
            Self::OneDrive => "onedrive",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Dropbox, Self::GoogleDrive, Self::OneDrive]
            .into_iter()
            .find(|provider| provider.as_str() == value)
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Dropbox => "Dropbox",
            Self::GoogleDrive => "Google Drive",
            Self::OneDrive => "OneDrive",
        }
    }

    pub const fn needs_client_secret(self) -> bool {
        matches!(self, Self::GoogleDrive)
    }

    pub const fn authorize_url(self) -> &'static str {
        match self {
            Self::Dropbox => "https://www.dropbox.com/oauth2/authorize",
            Self::GoogleDrive => "https://accounts.google.com/o/oauth2/v2/auth",
            Self::OneDrive => "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
        }
    }

    pub const fn token_url(self) -> &'static str {
        match self {
            Self::Dropbox => "https://api.dropboxapi.com/oauth2/token",
            Self::GoogleDrive => "https://oauth2.googleapis.com/token",
            Self::OneDrive => "https://login.microsoftonline.com/common/oauth2/v2.0/token",
        }
    }

    pub const fn authorize_parameters(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Dropbox => &[("token_access_type", "offline")],
            Self::GoogleDrive => &[
                ("scope", "https://www.googleapis.com/auth/drive.file"),
                ("access_type", "offline"),
                ("prompt", "consent"),
            ],
            Self::OneDrive => &[("scope", "offline_access Files.ReadWrite")],
        }
    }
}

pub type TokenSaver = dyn Fn(&str) + Send + Sync;

pub struct CloudUploader {
    dest_id: String,
    provider: CloudProvider,
    client_id: String,
    folder: String,
    http: Arc<dyn HttpTransport>,
    save_token: Arc<TokenSaver>,
}

impl CloudUploader {
    pub fn new(
        dest_id: impl Into<String>,
        provider: CloudProvider,
        client_id: impl Into<String>,
        folder: impl Into<String>,
        http: Arc<dyn HttpTransport>,
        save_token: Arc<TokenSaver>,
    ) -> Self {
        Self {
            dest_id: dest_id.into(),
            provider,
            client_id: client_id.into(),
            folder: folder.into(),
            http,
            save_token,
        }
    }

    fn access_token(&self, secrets: &dyn SecretStore) -> Result<String, UploadError> {
        let refresh_token = secrets
            .secret(&self.dest_id, REFRESH_TOKEN_FIELD)?
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                UploadError::permanent(format!(
                    "Connect {} in Settings first.",
                    self.provider.name()
                ))
            })?;
        let client_secret = if self.provider.needs_client_secret() {
            secrets.secret(&self.dest_id, CLIENT_SECRET_FIELD)?
        } else {
            None
        };
        let app = App {
            client_id: self.client_id.clone(),
            client_secret,
        };
        let tokens = oauth::refresh(self.provider, &app, self.http.as_ref(), &refresh_token)?;
        if let Some(rotated) = tokens.refresh_token.filter(|value| *value != refresh_token) {
            (self.save_token)(&rotated);
        }
        Ok(tokens.access_token)
    }

    fn send(&self, request: Request, token: &str) -> Result<Response, UploadError> {
        self.http.send(
            request
                .header("Authorization", format!("Bearer {token}"))
                .header("User-Agent", USER_AGENT),
        )
    }

    fn folder_segments(&self) -> Result<Vec<&str>, UploadError> {
        let segments: Vec<&str> = self
            .folder
            .split('/')
            .map(str::trim)
            .filter(|segment| !segment.is_empty())
            .collect();
        if segments
            .iter()
            .any(|segment| matches!(*segment, "." | ".."))
        {
            return Err(UploadError::permanent("The folder is not valid."));
        }
        Ok(segments)
    }

    fn upload_dropbox(
        &self,
        name: &str,
        file: &UploadFile,
        bytes: Vec<u8>,
        token: &str,
    ) -> Result<Uploaded, UploadError> {
        let mut path = String::new();
        for segment in self.folder_segments()? {
            path.push('/');
            path.push_str(segment);
        }
        path.push('/');
        path.push_str(name);
        let argument =
            json!({ "path": path, "mode": "add", "autorename": true, "strict_conflict": true });
        let stored = object(
            &self.send(
                Request::post(format!("{DROPBOX_CONTENT}/files/upload"))
                    .header("Dropbox-API-Arg", header_json(&argument))
                    .body("application/octet-stream", bytes),
                token,
            )?,
        )?;
        let stored_path = text(&stored, "path_lower")?;
        let shared = object(
            &self.send(
                Request::post(format!(
                    "{DROPBOX_API}/sharing/create_shared_link_with_settings"
                ))
                .json(&json!({ "path": stored_path }))?,
                token,
            )?,
        )
        .map_err(UploadError::into_uncertain)?;
        let page = text(&shared, "url")?;
        let direct = if file.content_type.starts_with("image/") {
            page.replace("dl=0", "raw=1")
        } else {
            page.clone()
        };
        Ok(self.uploaded(direct, page, stored_path))
    }

    fn upload_drive(
        &self,
        name: &str,
        file: &UploadFile,
        bytes: Vec<u8>,
        token: &str,
    ) -> Result<Uploaded, UploadError> {
        let mut metadata = json!({ "name": name });
        let folder = self.folder.trim();
        if !folder.is_empty() {
            metadata["parents"] = json!([folder]);
        }
        let session = self.send(
            Request::post(format!(
                "{DRIVE_UPLOAD}/files?uploadType=resumable&fields=id,webViewLink"
            ))
            .header("X-Upload-Content-Type", file.content_type.clone())
            .json(&metadata)?,
            token,
        )?;
        let location = session
            .header("location")
            .filter(|value| value.starts_with("https://www.googleapis.com/"))
            .ok_or_else(|| UploadError::permanent("Google Drive did not start the upload."))?;
        let stored = object(&self.send(
            Request::put(location).body(&file.content_type, bytes),
            token,
        )?)?;
        let id = text(&stored, "id")?;
        let page = text(&stored, "webViewLink")?;
        self.send(
            Request::post(format!(
                "{DRIVE_API}/files/{}/permissions",
                encode_component(&id)
            ))
            .json(&json!({ "role": "reader", "type": "anyone" }))?,
            token,
        )
        .map_err(UploadError::into_uncertain)?;
        Ok(self.uploaded(page.clone(), page, id))
    }

    fn upload_onedrive(
        &self,
        name: &str,
        file: &UploadFile,
        bytes: Vec<u8>,
        token: &str,
    ) -> Result<Uploaded, UploadError> {
        let path: Vec<String> = self
            .folder_segments()?
            .into_iter()
            .chain([name])
            .map(encode_component)
            .collect();
        let stored = object(
            &self.send(
                Request::put(format!(
                    "{GRAPH_DRIVE}/root:/{}:/content?@microsoft.graph.conflictBehavior=rename",
                    path.join("/")
                ))
                .body(&file.content_type, bytes),
                token,
            )?,
        )?;
        let id = text(&stored, "id")?;
        let shared = object(
            &self.send(
                Request::post(format!(
                    "{GRAPH_DRIVE}/items/{}/createLink",
                    encode_component(&id)
                ))
                .json(&json!({ "type": "view", "scope": "anonymous" }))?,
                token,
            )?,
        )
        .map_err(UploadError::into_uncertain)?;
        let link = shared
            .get("link")
            .ok_or_else(|| UploadError::permanent("OneDrive did not return a link."))?;
        let page = text(link, "webUrl")?;
        Ok(self.uploaded(page.clone(), page, id))
    }

    fn uploaded(&self, link: String, page: String, token: String) -> Uploaded {
        Uploaded::new(link)
            .with_page_link(page.clone())
            .with_deletion_link(DeletionLink::new(self.dest_id.clone(), page).with_token(token))
    }
}

impl Uploader for CloudUploader {
    fn upload(
        &self,
        file: &UploadFile,
        secrets: &dyn SecretStore,
    ) -> Result<Uploaded, UploadError> {
        let name = safe_file_name(&file.file_name);
        let bytes = file.read_all(MAX_BUFFERED_UPLOAD_BYTES)?;
        let token = self.access_token(secrets)?;
        match self.provider {
            CloudProvider::Dropbox => self.upload_dropbox(&name, file, bytes, &token),
            CloudProvider::GoogleDrive => self.upload_drive(&name, file, bytes, &token),
            CloudProvider::OneDrive => self.upload_onedrive(&name, file, bytes, &token),
        }
    }

    fn delete(&self, link: &DeletionLink, secrets: &dyn SecretStore) -> Result<(), UploadError> {
        let item = link
            .token
            .as_deref()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| UploadError::permanent("The uploaded file is not known."))?;
        let token = self.access_token(secrets)?;
        let request = match self.provider {
            CloudProvider::Dropbox => Request::post(format!("{DROPBOX_API}/files/delete_v2"))
                .json(&json!({ "path": item }))?,
            CloudProvider::GoogleDrive => {
                Request::delete(format!("{DRIVE_API}/files/{}", encode_component(item)))
            }
            CloudProvider::OneDrive => {
                Request::delete(format!("{GRAPH_DRIVE}/items/{}", encode_component(item)))
            }
        };
        self.send(request, &token).map(|_| ())
    }
}

impl fmt::Debug for CloudUploader {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CloudUploader")
            .field("dest_id", &self.dest_id)
            .field("provider", &self.provider)
            .finish_non_exhaustive()
    }
}

fn object(response: &Response) -> Result<Value, UploadError> {
    response.json()
}

fn text(value: &Value, name: &str) -> Result<String, UploadError> {
    value
        .get(name)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| UploadError::permanent("The server reply was not understood."))
}

fn header_json(value: &Value) -> String {
    let mut escaped = String::new();
    for unit in value.to_string().encode_utf16() {
        match u8::try_from(unit) {
            Ok(byte) if byte.is_ascii() && byte != 0x7f => escaped.push(char::from(byte)),
            _ => escaped.push_str(&format!("\\u{unit:04x}")),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::*;
    use crate::queue::SecretError;

    struct Secrets;

    impl SecretStore for Secrets {
        fn get(&self, _dest_id: &str, field: &str) -> Result<Option<Vec<u8>>, SecretError> {
            Ok(Some(format!("saved-{field}").into_bytes()))
        }
    }

    struct Script {
        replies: Mutex<VecDeque<Response>>,
        requests: Mutex<Vec<Request>>,
    }

    impl HttpTransport for Script {
        fn execute(&self, request: Request) -> Result<Response, UploadError> {
            self.requests.lock().expect("requests").push(request);
            self.replies
                .lock()
                .expect("replies")
                .pop_front()
                .ok_or_else(|| UploadError::permanent("no more replies"))
        }
    }

    fn reply(body: Value) -> Response {
        Response::new(200, body.to_string().into_bytes())
    }

    fn run(
        provider: CloudProvider,
        replies: Vec<Response>,
    ) -> (Uploaded, Vec<String>, Vec<String>) {
        let http = Arc::new(Script {
            replies: Mutex::new(replies.into()),
            requests: Mutex::default(),
        });
        let saved: Arc<Mutex<Vec<String>>> = Arc::default();
        let sink = saved.clone();
        let uploader = CloudUploader::new(
            "cloud",
            provider,
            "app-id",
            "shots",
            http.clone(),
            Arc::new(move |token: &str| sink.lock().expect("saved").push(token.to_owned())),
        );
        let file = UploadFile::new(
            PathBuf::from("a.png"),
            "a.png",
            "image/png",
            b"pixels".to_vec(),
        );
        let uploaded = uploader.upload(&file, &Secrets).expect("upload");
        let urls = http
            .requests
            .lock()
            .expect("requests")
            .iter()
            .map(|request| format!("{} {}", request.method().as_str(), request.url()))
            .collect();
        let saved = saved.lock().expect("saved").clone();
        (uploaded, urls, saved)
    }

    #[test]
    fn dropbox_uploads_shares_and_returns_a_direct_image_link() {
        let (uploaded, urls, _) = run(
            CloudProvider::Dropbox,
            vec![
                reply(json!({ "access_token": "at" })),
                reply(json!({ "path_lower": "/shots/a.png" })),
                reply(json!({ "url": "https://www.dropbox.com/s/x/a.png?dl=0" })),
            ],
        );

        assert_eq!(uploaded.link, "https://www.dropbox.com/s/x/a.png?raw=1");
        assert_eq!(urls.len(), 3);
        assert!(urls[1].ends_with("/files/upload"));
    }

    #[test]
    fn drive_uploads_then_shares_with_anyone() {
        let (uploaded, urls, _) = run(
            CloudProvider::GoogleDrive,
            vec![
                reply(json!({ "access_token": "at" })),
                reply(json!({})).with_header("location", "https://www.googleapis.com/session"),
                reply(json!({ "id": "f1", "webViewLink": "https://drive/f1" })),
                reply(json!({})),
            ],
        );

        assert_eq!(uploaded.link, "https://drive/f1");
        assert_eq!(urls[2], "PUT https://www.googleapis.com/session");
        assert!(urls[3].ends_with("/files/f1/permissions"));
    }

    #[test]
    fn onedrive_uploads_shares_and_keeps_a_rotated_refresh_token() {
        let (uploaded, urls, saved) = run(
            CloudProvider::OneDrive,
            vec![
                reply(json!({ "access_token": "at", "refresh_token": "next" })),
                reply(json!({ "id": "i1" })),
                reply(json!({ "link": { "webUrl": "https://1drv.ms/x" } })),
            ],
        );

        assert_eq!(uploaded.link, "https://1drv.ms/x");
        assert!(urls[1].contains("/root:/shots/a.png:/content"));
        assert_eq!(saved, ["next"]);
    }

    #[test]
    fn header_json_is_ascii() {
        assert_eq!(header_json(&json!("é")), "\"\\u00e9\"");
    }
}
