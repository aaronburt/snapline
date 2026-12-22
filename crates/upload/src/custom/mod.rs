use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use time::OffsetDateTime;

use crate::error::UploadError;
use crate::http::{HttpTransport, Method, Multipart, Request};
use crate::queue::{
    DeletionLink, SecretStore, UploadFile, Uploaded, Uploader, MAX_BUFFERED_UPLOAD_BYTES,
};

mod nameparser;
pub mod sxcu;
pub mod syntax;

const MAX_REDIRECTS: usize = 5;
const TEST_INPUT: &str = "https://example.com/";
const DEFAULT_CONTENT_TYPE: &str = "application/octet-stream";
const MAX_ERROR_CHARS: usize = 400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomUploaded {
    pub uploaded: Uploaded,
    pub thumbnail_link: Option<String>,
}

pub fn parameter_secret_field(name: &str) -> String {
    format!("param_{name}")
}

pub fn argument_secret_field(name: &str) -> String {
    format!("arg_{name}")
}

pub fn header_secret_field(name: &str) -> String {
    let mut field = String::with_capacity(7 + name.len());
    field.push_str("header_");
    field.push_str(&name.to_ascii_lowercase());
    field
}

pub struct CustomUploader {
    dest_id: String,
    config: sxcu::CustomUploaderConfig,
    transport: Arc<dyn Transport>,
    prompts: Option<Arc<dyn syntax::Prompter>>,
}

impl CustomUploader {
    pub fn new(
        dest_id: impl Into<String>,
        config: sxcu::CustomUploaderConfig,
        transport: Arc<dyn HttpTransport>,
    ) -> Self {
        Self {
            dest_id: dest_id.into(),
            config,
            transport: Arc::new(HttpAdapter(transport)),
            prompts: None,
        }
    }

    pub fn with_prompter(mut self, prompts: Option<Arc<dyn syntax::Prompter>>) -> Self {
        self.prompts = prompts;
        self
    }

    #[cfg(test)]
    fn with_transport(
        dest_id: impl Into<String>,
        config: sxcu::CustomUploaderConfig,
        transport: Arc<dyn Transport>,
    ) -> Self {
        Self {
            dest_id: dest_id.into(),
            config,
            transport,
            prompts: None,
        }
    }

    pub fn config(&self) -> &sxcu::CustomUploaderConfig {
        &self.config
    }

    pub fn dest_id(&self) -> &str {
        &self.dest_id
    }

    pub fn test_upload(
        &self,
        file: &UploadFile,
        secrets: &dyn SecretStore,
    ) -> Result<Uploaded, UploadError> {
        if self.config.uploads_files() {
            self.upload_custom(file, secrets)
                .map(|result| result.uploaded)
        } else {
            self.run_input(TEST_INPUT, secrets)
        }
    }

    pub fn export(
        &self,
        include_values: bool,
        secrets: &dyn SecretStore,
    ) -> Result<String, UploadError> {
        let mut values = sxcu::SecretValues::default();
        if include_values {
            for (entries, field, target) in [
                (
                    &self.config.headers,
                    header_secret_field as fn(&str) -> String,
                    &mut values.headers,
                ),
                (
                    &self.config.parameters,
                    parameter_secret_field,
                    &mut values.parameters,
                ),
                (
                    &self.config.arguments,
                    argument_secret_field,
                    &mut values.arguments,
                ),
            ] {
                for entry in entries {
                    if let Some(value) = secret_text(secrets, &self.dest_id, &field(&entry.name))? {
                        target.insert(entry.name.clone(), value);
                    }
                }
            }
        }
        sxcu::export(&self.config, include_values, &values)
            .map_err(|error| UploadError::Permanent(error.to_string()))
    }

    pub fn upload_custom(
        &self,
        file: &UploadFile,
        secrets: &dyn SecretStore,
    ) -> Result<CustomUploaded, UploadError> {
        if !self.config.uploads_files() {
            return Err(UploadError::Permanent(
                "This uploader only shortens or shares links, so it cannot upload files."
                    .to_owned(),
            ));
        }
        let bytes = file.read_all(MAX_BUFFERED_UPLOAD_BYTES)?;
        let input = if self.config.uploads_text_only() {
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            String::new()
        };
        self.send(&input, &file.file_name, Some((file, bytes)), secrets)
    }

    pub fn run_input(
        &self,
        input: &str,
        secrets: &dyn SecretStore,
    ) -> Result<Uploaded, UploadError> {
        self.send(input, "", None, secrets)
            .map(|result| result.uploaded)
    }

    fn send(
        &self,
        input: &str,
        file_name: &str,
        file: Option<(&UploadFile, Vec<u8>)>,
        secrets: &dyn SecretStore,
    ) -> Result<CustomUploaded, UploadError> {
        let request = self.build_request(input, file_name, file, secrets)?;
        let (reply, final_url) = self.follow(request)?;
        let text = reply.text();
        let data = syntax::ResponseData {
            text: text.as_deref().unwrap_or(""),
            url: &final_url,
            headers: &reply.headers,
        };
        let context = syntax::Context {
            file_name,
            input: "",
            response: Some(data),
            url_encode: true,
            names: None,
            prompts: self.prompts.as_deref(),
        };
        if !reply.is_success() {
            return Err(response_error(&self.config, &reply, &context));
        }
        if text.is_err() {
            reply.text()?;
        }
        let link = expand_link(&self.config.link, &context)?;
        let thumbnail = expand_optional(self.config.thumbnail.as_deref(), &context);
        let deletion = expand_optional(self.config.deletion.as_deref(), &context);
        let uploaded = match deletion {
            Some(url) => {
                Uploaded::new(link).with_deletion_link(DeletionLink::new(self.dest_id.clone(), url))
            }
            None => Uploaded::new(link),
        };
        Ok(CustomUploaded {
            uploaded,
            thumbnail_link: thumbnail,
        })
    }

    fn follow(&self, request: Request) -> Result<(HttpReply, String), UploadError> {
        let mut request = request;
        for _ in 0..MAX_REDIRECTS {
            let previous = request.clone();
            let reply = self.transport.execute(request)?;
            match redirect(&previous, &reply) {
                Some(next) => request = next,
                None => return Ok((reply, previous.url().to_owned())),
            }
        }
        Err(UploadError::Permanent(
            "The server redirected too many times.".to_owned(),
        ))
    }

    fn build_request(
        &self,
        input: &str,
        file_name: &str,
        file: Option<(&UploadFile, Vec<u8>)>,
        secrets: &dyn SecretStore,
    ) -> Result<Request, UploadError> {
        let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
        let plain = syntax::Context {
            file_name,
            input,
            response: None,
            url_encode: false,
            names: Some(now),
            prompts: self.prompts.as_deref(),
        };
        let url_context = syntax::Context {
            url_encode: true,
            names: None,
            ..plain
        };
        let url = syntax::expand(&self.config.request_url, &url_context).map_err(template_error)?;
        let url = outgoing_url(&sxcu::with_prefix(url.trim()))?;
        let parameters = self.values(
            &self.config.parameters,
            parameter_secret_field,
            &plain,
            secrets,
        )?;
        let url = with_query(url, &parameters);
        let request = Request::new(self.config.method, url);
        let arguments = self.values(
            &self.config.arguments,
            argument_secret_field,
            &plain,
            secrets,
        )?;
        let (request, multipart) = apply_body(request, &self.config, &plain, arguments, file)?;
        let mut request = request;
        for (name, value) in
            self.values(&self.config.headers, header_secret_field, &plain, secrets)?
        {
            if value.is_empty() || (multipart && name.eq_ignore_ascii_case("content-type")) {
                continue;
            }
            request = request.header(name, value);
        }
        Ok(request)
    }

    fn values(
        &self,
        entries: &[sxcu::Header],
        field: fn(&str) -> String,
        context: &syntax::Context<'_>,
        secrets: &dyn SecretStore,
    ) -> Result<Vec<(String, String)>, UploadError> {
        entries
            .iter()
            .map(|entry| {
                let saved = secret_text(secrets, &self.dest_id, &field(&entry.name))?;
                let value = syntax::expand(saved.as_deref().unwrap_or(""), context)
                    .map_err(template_error)?;
                Ok((entry.name.clone(), value))
            })
            .collect()
    }
}

impl Uploader for CustomUploader {
    fn upload(
        &self,
        file: &UploadFile,
        secrets: &dyn SecretStore,
    ) -> Result<Uploaded, UploadError> {
        self.upload_custom(file, secrets)
            .map(|result| result.uploaded)
    }

    fn delete(&self, link: &DeletionLink, secrets: &dyn SecretStore) -> Result<(), UploadError> {
        let url = outgoing_url(&link.url)?;
        let mut request = Request::get(url);
        let context = syntax::Context::default();
        for (name, value) in
            self.values(&self.config.headers, header_secret_field, &context, secrets)?
        {
            if !value.is_empty() {
                request = request.header(name, value);
            }
        }
        let reply = self.transport.execute(request)?;
        if reply.is_success() {
            Ok(())
        } else {
            Err(UploadError::from_status_with_retry_after(
                reply.status,
                reply.retry_after(),
            ))
        }
    }
}

fn with_query(url: String, parameters: &[(String, String)]) -> String {
    if parameters.is_empty() {
        return url;
    }
    let query = parameters
        .iter()
        .map(|(name, value)| {
            let name = syntax::encode_component(name);
            if value.is_empty() {
                name
            } else {
                format!("{name}={}", syntax::encode_component(value))
            }
        })
        .collect::<Vec<_>>()
        .join("&");
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}{query}")
}

fn origin(url: &str) -> Option<&str> {
    let start = url.find("://")? + 3;
    let end = url[start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |end| start + end);
    Some(&url[..end])
}

fn resolve_location(base: &str, location: &str) -> Option<String> {
    if location.contains("://") {
        return Some(location.to_owned());
    }
    if location.starts_with("//") {
        let scheme = sxcu::url_scheme(base)?;
        return Some(format!("{scheme}:{location}"));
    }
    let origin = origin(base)?;
    if location.starts_with('/') {
        return Some(format!("{origin}{location}"));
    }
    let path = &base[origin.len()..];
    let path = path.split(['?', '#']).next().unwrap_or("");
    let folder = path.rfind('/').map_or("/", |index| &path[..=index]);
    Some(format!("{origin}{folder}{location}"))
}

fn redirect(previous: &Request, reply: &HttpReply) -> Option<Request> {
    if !matches!(reply.status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let url = resolve_location(previous.url(), reply.header("location")?.trim())?;
    let url = outgoing_url(&url).ok()?;
    let downgrade = sxcu::url_scheme(previous.url()) == Some("https")
        && sxcu::url_scheme(&url) != Some("https");
    if downgrade {
        return None;
    }
    let rewrite = reply.status == 303
        || (matches!(reply.status, 301 | 302) && previous.method() == Method::Post);
    let method = if rewrite {
        Method::Get
    } else {
        previous.method()
    };
    let same_origin = origin(previous.url()) == origin(&url);
    let mut next = Request::new(method, url);
    if !rewrite {
        let content_type = previous
            .headers()
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"));
        if let Some((_, value)) = content_type {
            next = next.body(value, previous.body_bytes().to_vec());
        }
    }
    if same_origin {
        for (name, value) in previous.headers() {
            if !name.eq_ignore_ascii_case("content-type") {
                next = next.header(name.clone(), value.clone());
            }
        }
    }
    Some(next)
}

trait Transport: Send + Sync {
    fn execute(&self, request: Request) -> Result<HttpReply, UploadError>;
}

struct HttpAdapter(Arc<dyn HttpTransport>);

impl Transport for HttpAdapter {
    fn execute(&self, request: Request) -> Result<HttpReply, UploadError> {
        self.0.execute(request).map(HttpReply::from)
    }
}

struct HttpReply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpReply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn retry_after(&self) -> Option<Duration> {
        self.header("retry-after")?
            .trim()
            .parse::<u64>()
            .ok()
            .map(Duration::from_secs)
    }

    fn text(&self) -> Result<String, UploadError> {
        String::from_utf8(self.body.clone()).map_err(|_| {
            UploadError::Permanent("The server response is not valid UTF-8.".to_owned())
        })
    }

    fn is_success(&self) -> bool {
        (200..=299).contains(&self.status)
    }
}

impl From<crate::http::Response> for HttpReply {
    fn from(response: crate::http::Response) -> Self {
        Self {
            status: response.status(),
            headers: response.headers().to_vec(),
            body: response.body().to_vec(),
        }
    }
}

fn apply_body(
    request: Request,
    config: &sxcu::CustomUploaderConfig,
    context: &syntax::Context<'_>,
    arguments: Vec<(String, String)>,
    file: Option<(&UploadFile, Vec<u8>)>,
) -> Result<(Request, bool), UploadError> {
    let field = config.file_form_field.trim();
    let text_only = file.is_none() || config.uploads_text_only();
    let unsupported = || {
        UploadError::Permanent(format!(
            "An uploader with the body type \"{}\" cannot send this.",
            config.body.label()
        ))
    };
    let plain = arguments.is_empty() && config.data.is_none();
    match config.body {
        sxcu::BodyType::MultipartFormData => {
            let mut form = Multipart::new();
            for (name, value) in arguments {
                form = form.text(name, value);
            }
            if let Some((file, bytes)) = file {
                if !field.is_empty() || !text_only {
                    let field = if field.is_empty() {
                        sxcu::DEFAULT_FILE_FORM_FIELD
                    } else {
                        field
                    };
                    form = form.file(field, &file.file_name, content_type(file), bytes);
                }
            }
            Ok((request.multipart(form), true))
        }
        sxcu::BodyType::Binary => {
            let (file, bytes) = file.ok_or_else(unsupported)?;
            Ok((request.body(content_type(file), bytes), false))
        }
        sxcu::BodyType::None if text_only => Ok((request, false)),
        sxcu::BodyType::FormUrlEncoded if text_only => {
            let fields: Vec<(&str, &str)> = arguments
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect();
            Ok((request.form(&fields), false))
        }
        sxcu::BodyType::Json if text_only => Ok((
            request.body("application/json", data_body(config, context)),
            false,
        )),
        sxcu::BodyType::Xml if text_only => Ok((
            request.body("application/xml", data_body(config, context)),
            false,
        )),
        sxcu::BodyType::FormUrlEncoded if plain => {
            let (_, bytes) = file.ok_or_else(unsupported)?;
            let field = non_empty_field(field);
            let encoded = syntax::base64_encode(&bytes);
            Ok((request.form(&[(field, &encoded)]), false))
        }
        sxcu::BodyType::Json if plain => {
            let (_, bytes) = file.ok_or_else(unsupported)?;
            let mut object = serde_json::Map::new();
            object.insert(
                non_empty_field(field).to_owned(),
                Value::String(syntax::base64_encode(&bytes)),
            );
            Ok((request.json(&Value::Object(object))?, false))
        }
        _ => Err(unsupported()),
    }
}

fn non_empty_field(field: &str) -> &str {
    if field.is_empty() {
        sxcu::DEFAULT_FILE_FORM_FIELD
    } else {
        field
    }
}

fn data_body(config: &sxcu::CustomUploaderConfig, context: &syntax::Context<'_>) -> Vec<u8> {
    let data = config.data.as_deref().unwrap_or("");
    let data = match context.names {
        Some(now) => nameparser::parse(data, now),
        None => data.to_owned(),
    };
    let encode = |value: &str| match config.body {
        sxcu::BodyType::Json => {
            let quoted = Value::String(value.to_owned()).to_string();
            quoted[1..quoted.len() - 1].to_owned()
        }
        sxcu::BodyType::Xml => value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;"),
        _ => value.to_owned(),
    };
    replace_tokens(
        &data,
        &[
            ("{input}", &encode(context.input)),
            ("{filename}", &encode(context.file_name)),
        ],
    )
    .into_bytes()
}

fn replace_tokens(text: &str, tokens: &[(&str, &str)]) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    'outer: while let Some(character) = rest.chars().next() {
        for (token, value) in tokens {
            let matches = rest
                .get(..token.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(token));
            if matches {
                output.push_str(value);
                rest = &rest[token.len()..];
                continue 'outer;
            }
        }
        output.push(character);
        rest = &rest[character.len_utf8()..];
    }
    output
}

fn content_type(file: &UploadFile) -> &str {
    if file.content_type.trim().is_empty() {
        DEFAULT_CONTENT_TYPE
    } else {
        &file.content_type
    }
}

fn secret_text(
    secrets: &dyn SecretStore,
    dest_id: &str,
    field: &str,
) -> Result<Option<String>, UploadError> {
    match secrets.get(dest_id, field) {
        Ok(Some(bytes)) => String::from_utf8(bytes).map(Some).map_err(|_| {
            UploadError::Permanent("A saved uploader value is not valid text.".to_owned())
        }),
        Ok(None) => Ok(None),
        Err(_) => Err(UploadError::Permanent(
            "A saved uploader value could not be read.".to_owned(),
        )),
    }
}

fn expand_link(template: &str, context: &syntax::Context<'_>) -> Result<String, UploadError> {
    let value = syntax::expand(template, context).map_err(template_error)?;
    let value = value.trim();
    if value.is_empty() {
        return Err(UploadError::Permanent(
            "The server did not return a link.".to_owned(),
        ));
    }
    returned_url(value)
}

fn expand_optional(template: Option<&str>, context: &syntax::Context<'_>) -> Option<String> {
    let value = syntax::expand(template?, context).ok()?;
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        returned_url(value).ok()
    }
}

fn returned_url(value: &str) -> Result<String, UploadError> {
    let looks_like_host = !value.contains("://")
        && !value.contains(char::is_whitespace)
        && value
            .split_once('/')
            .is_some_and(|(host, _)| host.contains('.') && !host.starts_with('.'));
    if looks_like_host && sxcu::url_scheme(value).is_none() {
        return outgoing_url(&format!("https://{value}"));
    }
    outgoing_url(value)
}

fn outgoing_url(value: &str) -> Result<String, UploadError> {
    let value = value.trim();
    match sxcu::url_scheme(value) {
        Some(scheme) if scheme.eq_ignore_ascii_case("https") => Ok(value.to_owned()),
        Some(scheme) if scheme.eq_ignore_ascii_case("http") => Ok(value.to_owned()),
        _ => Err(UploadError::Permanent(
            "The server returned an address that is not https:// or http://.".to_owned(),
        )),
    }
}

fn response_error(
    config: &sxcu::CustomUploaderConfig,
    reply: &HttpReply,
    context: &syntax::Context<'_>,
) -> UploadError {
    let message = config
        .error_message
        .as_deref()
        .and_then(|template| {
            reply.text().ok()?;
            syntax::expand(
                template,
                &syntax::Context {
                    url_encode: false,
                    ..*context
                },
            )
            .ok()
        })
        .map(|message| sanitise_message(message.trim().trim_matches('"')))
        .filter(|message| !message.is_empty());
    match message {
        Some(message) => match reply.status {
            408 | 429 | 500..=599 => {
                UploadError::transient_status(reply.status, reply.retry_after(), Some(message))
            }
            413 => UploadError::TooLarge,
            401 | 403 => UploadError::Auth,
            _ => UploadError::Permanent(message),
        },
        None => UploadError::from_status_with_retry_after(reply.status, reply.retry_after()),
    }
}

fn sanitise_message(message: &str) -> String {
    let cleaned: String = message
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    cleaned.trim().chars().take(MAX_ERROR_CHARS).collect()
}

fn template_error(error: syntax::TemplateError) -> UploadError {
    UploadError::Permanent(error.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use super::sxcu::{BodyType, CustomUploaderConfig, Header};
    use super::*;
    use crate::queue::SecretError;

    struct FakeTransport {
        requests: Mutex<Vec<Request>>,
        replies: Mutex<VecDeque<HttpReply>>,
    }

    impl FakeTransport {
        fn new(replies: Vec<HttpReply>) -> Self {
            Self {
                requests: Mutex::new(Vec::new()),
                replies: Mutex::new(replies.into()),
            }
        }

        fn requests(&self) -> Vec<Request> {
            match self.requests.lock() {
                Ok(requests) => requests.clone(),
                Err(_) => Vec::new(),
            }
        }
    }

    impl Transport for FakeTransport {
        fn execute(&self, request: Request) -> Result<HttpReply, UploadError> {
            if let Ok(mut requests) = self.requests.lock() {
                requests.push(request);
            }
            match self.replies.lock() {
                Ok(mut replies) => replies.pop_front().ok_or_else(|| {
                    UploadError::Permanent("The fake transport has no reply.".to_owned())
                }),
                Err(_) => Err(UploadError::Permanent(
                    "The fake transport is unavailable.".to_owned(),
                )),
            }
        }
    }

    struct FakeSecrets {
        dest_id: String,
        values: Vec<(String, String)>,
    }

    impl FakeSecrets {
        fn with_authorization() -> Self {
            Self {
                dest_id: "custom".to_owned(),
                values: vec![(
                    header_secret_field("Authorization"),
                    "Bearer top-secret".to_owned(),
                )],
            }
        }
    }

    impl SecretStore for FakeSecrets {
        fn get(&self, dest_id: &str, field: &str) -> Result<Option<Vec<u8>>, SecretError> {
            if dest_id != self.dest_id {
                return Ok(None);
            }
            Ok(self
                .values
                .iter()
                .find(|(name, _)| name == field)
                .map(|(_, value)| value.as_bytes().to_vec()))
        }
    }

    fn file() -> UploadFile {
        UploadFile::new(
            "C:\\tmp\\shot.png",
            "shot.png",
            "image/png",
            b"hello".to_vec(),
        )
    }

    fn config(body: BodyType) -> CustomUploaderConfig {
        CustomUploaderConfig {
            name: "Example".to_owned(),
            method: Method::Post,
            request_url: "https://example.test/upload".to_owned(),
            body,
            file_form_field: "file".to_owned(),
            link: "{json:$.data.url}".to_owned(),
            thumbnail: Some("{json:$.data.thumb}".to_owned()),
            deletion: Some("{json:$.data.delete}".to_owned()),
            error_message: Some("{json:$.error}".to_owned()),
            destination_type: "ImageUploader".to_owned(),
            parameters: Vec::new(),
            arguments: Vec::new(),
            data: None,
            headers: vec![Header::new("Authorization", true)],
        }
    }

    fn success() -> HttpReply {
        HttpReply {
            status: 200,
            headers: Vec::new(),
            body: br#"{"data":{"url":"https://i.example/a.png","thumb":"https://i.example/a_t.png","delete":"https://i.example/d/a"}}"#.to_vec(),
        }
    }

    fn uploader(
        config: CustomUploaderConfig,
        replies: Vec<HttpReply>,
    ) -> (CustomUploader, Arc<FakeTransport>) {
        let transport = Arc::new(FakeTransport::new(replies));
        let uploader = CustomUploader::with_transport("custom", config, transport.clone());
        (uploader, transport)
    }

    #[test]
    fn multipart_upload_sends_the_file_and_a_secret_header() {
        let (uploader, transport) = uploader(config(BodyType::MultipartFormData), vec![success()]);
        let uploaded = match uploader.upload_custom(&file(), &FakeSecrets::with_authorization()) {
            Ok(uploaded) => uploaded,
            Err(error) => panic!("upload failed: {error}"),
        };
        assert_eq!(uploaded.uploaded.link, "https://i.example/a.png");
        assert_eq!(
            uploaded.thumbnail_link.as_deref(),
            Some("https://i.example/a_t.png")
        );
        assert_eq!(
            uploaded
                .uploaded
                .deletion_link
                .as_ref()
                .map(|link| link.url.as_str()),
            Some("https://i.example/d/a")
        );
        let requests = transport.requests();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert_eq!(request.method(), Method::Post);
        assert_eq!(request.url(), "https://example.test/upload");
        assert!(request
            .headers()
            .iter()
            .any(|(name, value)| { name == "Authorization" && value == "Bearer top-secret" }));
        let content_type = request
            .headers()
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.as_str());
        assert!(content_type.is_some_and(|value| value.starts_with("multipart/form-data")));
        let body = String::from_utf8_lossy(request.body_bytes());
        assert!(body.contains("name=\"file\""));
        assert!(body.contains("filename=\"shot.png\""));
        assert!(body.contains("hello"));
    }

    #[test]
    fn binary_upload_sends_the_raw_bytes() {
        let mut config = config(BodyType::Binary);
        config.method = Method::Put;
        let (uploader, transport) = uploader(config, vec![success()]);
        assert!(uploader
            .upload(&file(), &FakeSecrets::with_authorization())
            .is_ok());
        let requests = transport.requests();
        assert_eq!(requests[0].method(), Method::Put);
        assert_eq!(requests[0].body_bytes(), b"hello");
        assert!(requests[0].headers().iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("content-type") && value == "image/png"
        }));
    }

    #[test]
    fn form_url_encoded_upload_sends_the_base64_field() {
        let mut config = config(BodyType::FormUrlEncoded);
        config.method = Method::Patch;
        let (uploader, transport) = uploader(config, vec![success()]);
        assert!(uploader
            .upload(&file(), &FakeSecrets::with_authorization())
            .is_ok());
        let requests = transport.requests();
        assert_eq!(requests[0].method(), Method::Patch);
        let body = String::from_utf8_lossy(requests[0].body_bytes());
        assert_eq!(body, "file=aGVsbG8%3D");
    }

    #[test]
    fn json_upload_sends_a_json_object() {
        let (uploader, transport) = uploader(config(BodyType::Json), vec![success()]);
        assert!(uploader
            .upload(&file(), &FakeSecrets::with_authorization())
            .is_ok());
        let requests = transport.requests();
        let value: Value = match serde_json::from_slice(requests[0].body_bytes()) {
            Ok(value) => value,
            Err(error) => panic!("the JSON body is invalid: {error}"),
        };
        assert_eq!(value["file"], "aGVsbG8=");
        assert!(requests[0].headers().iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("content-type") && value == "application/json"
        }));
    }

    #[test]
    fn placeholders_expand_in_the_request_url() {
        let mut config = config(BodyType::Binary);
        config.request_url = "https://example.test/{filename}?r={random}".to_owned();
        let transport = Arc::new(FakeTransport::new(vec![success()]));
        let uploader = CustomUploader::with_transport("custom", config, transport.clone());
        assert!(uploader
            .upload(&file(), &FakeSecrets::with_authorization())
            .is_ok());
        let requests = transport.requests();
        let url = requests[0].url();
        let (path, random) = match url.split_once("?r=") {
            Some(parts) => parts,
            None => panic!("the placeholders were not expanded: {url}"),
        };
        assert_eq!(path, "https://example.test/shot.png");
        assert_eq!(random.len(), 4);
        assert!(random
            .chars()
            .all(|character| character.is_ascii_lowercase() || character.is_ascii_digit()));
    }

    #[test]
    fn a_filename_with_a_space_is_encoded_in_the_url() {
        let mut config = config(BodyType::Binary);
        config.request_url = "https://example.test/{filename}".to_owned();
        let transport = Arc::new(FakeTransport::new(vec![success()]));
        let uploader = CustomUploader::with_transport("custom", config, transport.clone());
        let file = UploadFile::new(
            "C:\\tmp\\shot one.png",
            "shot one.png",
            "image/png",
            b"hello".to_vec(),
        );
        assert!(uploader
            .upload(&file, &FakeSecrets::with_authorization())
            .is_ok());
        assert_eq!(
            transport.requests()[0].url(),
            "https://example.test/shot%20one.png"
        );
    }

    #[test]
    fn the_error_message_is_read_from_the_response_without_headers() {
        let reply = HttpReply {
            status: 400,
            headers: Vec::new(),
            body: br#"{"error":"The file type is not allowed."}"#.to_vec(),
        };
        let (uploader, _) = uploader(config(BodyType::Binary), vec![reply]);
        let error = match uploader.upload(&file(), &FakeSecrets::with_authorization()) {
            Ok(_) => panic!("the upload should have failed"),
            Err(error) => error,
        };
        assert_eq!(
            error,
            UploadError::Permanent("The file type is not allowed.".to_owned())
        );
        assert!(!error.to_string().contains("top-secret"));
    }

    #[test]
    fn a_server_error_message_without_a_retry_after_is_uncertain() {
        let reply = HttpReply {
            status: 503,
            headers: Vec::new(),
            body: br#"{"error":"Try again later."}"#.to_vec(),
        };
        let (uploader, _) = uploader(config(BodyType::Binary), vec![reply]);
        let error = match uploader.upload(&file(), &FakeSecrets::with_authorization()) {
            Ok(_) => panic!("the upload should have failed"),
            Err(error) => error,
        };
        assert_eq!(error, UploadError::Uncertain("Try again later.".to_owned()));
    }

    #[test]
    fn a_server_error_message_with_a_retry_after_is_safe_to_retry() {
        let reply = HttpReply {
            status: 503,
            headers: vec![("Retry-After".to_owned(), "3".to_owned())],
            body: br#"{"error":"Try again later."}"#.to_vec(),
        };
        let (uploader, _) = uploader(config(BodyType::Binary), vec![reply]);
        let error = match uploader.upload(&file(), &FakeSecrets::with_authorization()) {
            Ok(_) => panic!("the upload should have failed"),
            Err(error) => error,
        };
        assert_eq!(error, UploadError::Retryable("Try again later.".to_owned()));
    }

    #[test]
    fn statuses_map_like_other_uploaders_when_there_is_no_message() {
        let reply = HttpReply {
            status: 401,
            headers: Vec::new(),
            body: br#"{}"#.to_vec(),
        };
        let (uploader, _) = uploader(config(BodyType::Binary), vec![reply]);
        assert_eq!(
            uploader.upload(&file(), &FakeSecrets::with_authorization()),
            Err(UploadError::Auth)
        );
    }

    #[test]
    fn a_missing_link_is_permanent() {
        let reply = HttpReply {
            status: 200,
            headers: Vec::new(),
            body: br#"{}"#.to_vec(),
        };
        let (uploader, _) = uploader(config(BodyType::Binary), vec![reply]);
        assert_eq!(
            uploader.upload(&file(), &FakeSecrets::with_authorization()),
            Err(UploadError::Permanent(
                "The server did not return a link.".to_owned()
            ))
        );
    }

    #[test]
    fn a_link_with_an_unsafe_scheme_is_rejected() {
        let reply = HttpReply {
            status: 200,
            headers: Vec::new(),
            body: br#"{"data":{"url":"file:///C:/secret.txt"}}"#.to_vec(),
        };
        let (uploader, _) = uploader(config(BodyType::Binary), vec![reply]);
        let error = match uploader.upload(&file(), &FakeSecrets::with_authorization()) {
            Ok(_) => panic!("the upload should have failed"),
            Err(error) => error,
        };
        assert!(matches!(error, UploadError::Permanent(_)));
        assert!(!error.to_string().contains("top-secret"));
    }

    #[test]
    fn the_custom_deletion_link_is_fetched() {
        let reply = HttpReply {
            status: 200,
            headers: Vec::new(),
            body: Vec::new(),
        };
        let (uploader, transport) = uploader(config(BodyType::Binary), vec![reply]);
        let link = DeletionLink::new("custom", "https://i.example/delete/a");
        assert!(uploader
            .delete(&link, &FakeSecrets::with_authorization())
            .is_ok());
        let requests = transport.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method(), Method::Get);
        assert_eq!(requests[0].url(), "https://i.example/delete/a");
        assert!(requests[0]
            .headers()
            .iter()
            .any(|(name, value)| { name == "Authorization" && value == "Bearer top-secret" }));
    }

    #[test]
    fn export_reads_header_values_only_when_asked() {
        let (uploader, _) = uploader(config(BodyType::Binary), Vec::new());
        let secrets = FakeSecrets::with_authorization();
        let blank = match uploader.export(false, &secrets) {
            Ok(blank) => blank,
            Err(error) => panic!("export failed: {error}"),
        };
        assert!(!blank.contains("top-secret"));
        let included = match uploader.export(true, &secrets) {
            Ok(included) => included,
            Err(error) => panic!("export failed: {error}"),
        };
        assert!(included.contains("top-secret"));
    }

    #[test]
    fn test_upload_uses_the_same_path() {
        let (uploader, transport) = uploader(config(BodyType::Binary), vec![success()]);
        assert!(uploader
            .test_upload(&file(), &FakeSecrets::with_authorization())
            .is_ok());
        assert_eq!(transport.requests().len(), 1);
    }

    #[test]
    fn base64_matches_known_values() {
        assert_eq!(syntax::base64_encode(b""), "");
        assert_eq!(syntax::base64_encode(b"f"), "Zg==");
        assert_eq!(syntax::base64_encode(b"fo"), "Zm8=");
        assert_eq!(syntax::base64_encode(b"foo"), "Zm9v");
        assert_eq!(syntax::base64_encode(b"hello"), "aGVsbG8=");
    }

    struct NamedSecrets(Vec<(&'static str, &'static str)>);

    impl SecretStore for NamedSecrets {
        fn get(&self, _dest_id: &str, field: &str) -> Result<Option<Vec<u8>>, SecretError> {
            Ok(self
                .0
                .iter()
                .find(|(name, _)| *name == field)
                .map(|(_, value)| value.as_bytes().to_vec()))
        }
    }

    fn reply(status: u16, headers: &[(&str, &str)], body: &str) -> HttpReply {
        HttpReply {
            status,
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn entry(name: &str) -> Header {
        Header::new(name, true)
    }

    fn sent_body(request: &Request) -> String {
        String::from_utf8_lossy(request.body_bytes()).into_owned()
    }

    #[test]
    fn multipart_sends_arguments_parameters_and_templated_headers() {
        let mut config = config(BodyType::MultipartFormData);
        config.link = "{response}".to_owned();
        config.headers = vec![entry("Authorization")];
        config.parameters = vec![entry("name"), entry("raw")];
        config.arguments = vec![entry("title")];
        let (uploader, transport) = uploader(config, vec![reply(200, &[], "https://i.test/a.png")]);
        let secrets = NamedSecrets(vec![
            ("header_authorization", "Basic {base64:user:pass}"),
            ("param_name", "{filename}"),
            ("arg_title", "shot {filename}"),
        ]);
        uploader.upload_custom(&file(), &secrets).expect("upload");
        let request = &transport.requests()[0];
        assert!(request
            .url()
            .ends_with(&format!("name={}&raw", file().file_name)));
        assert!(request
            .headers()
            .iter()
            .any(|(name, value)| name == "Authorization" && value == "Basic dXNlcjpwYXNz"));
        let body = sent_body(request);
        assert!(body.contains("name=\"title\""));
        assert!(body.contains(&format!("shot {}", file().file_name)));
        assert!(body.contains("filename=\""));
    }

    #[test]
    fn a_shortener_sends_the_link_in_json_data() {
        let mut config = config(BodyType::Json);
        config.destination_type = "URLShortener".to_owned();
        config.data = Some(r#"{"url":"{input}","keep":{"n":1}}"#.to_owned());
        config.link = "https://s.test/{json:id}".to_owned();
        let (uploader, transport) = uploader(config, vec![reply(200, &[], r#"{"id":"x1"}"#)]);
        let link = uploader
            .run_input("https://a.test/?q=\"v\"", &NamedSecrets(Vec::new()))
            .expect("shorten");
        assert_eq!(link, Uploaded::new("https://s.test/x1".to_owned()));
        assert_eq!(
            sent_body(&transport.requests()[0]),
            r#"{"url":"https://a.test/?q=\"v\"","keep":{"n":1}}"#
        );
        assert!(uploader
            .upload_custom(&file(), &NamedSecrets(Vec::new()))
            .is_err());
    }

    #[test]
    fn a_get_shortener_encodes_the_input_in_the_url() {
        let mut config = config(BodyType::None);
        config.method = Method::Get;
        config.destination_type = "URLShortener".to_owned();
        config.request_url = "https://s.test/new?u={input}".to_owned();
        config.link = "{response}".to_owned();
        let (uploader, transport) = uploader(config, vec![reply(200, &[], "https://s.test/y")]);
        uploader
            .run_input("https://a.test/b c", &NamedSecrets(Vec::new()))
            .expect("shorten");
        let request = &transport.requests()[0];
        assert_eq!(request.method(), Method::Get);
        assert_eq!(
            request.url(),
            "https://s.test/new?u=https%3A%2F%2Fa.test%2Fb%20c"
        );
        assert!(request.body_bytes().is_empty());
    }

    #[test]
    fn redirects_are_followed_without_leaking_headers_to_other_hosts() {
        let mut config = config(BodyType::Binary);
        config.link = "{responseurl}".to_owned();
        config.headers = vec![entry("Authorization")];
        let (uploader, transport) = uploader(
            config,
            vec![
                reply(302, &[("Location", "https://other.test/done")], ""),
                reply(200, &[], ""),
            ],
        );
        let result = uploader
            .upload_custom(
                &file(),
                &NamedSecrets(vec![("header_authorization", "key")]),
            )
            .expect("upload");
        assert_eq!(
            result.uploaded,
            Uploaded::new("https://other.test/done".to_owned())
        );
        let requests = transport.requests();
        assert_eq!(requests[1].method(), Method::Get);
        assert!(requests[1].headers().is_empty());
    }
}
