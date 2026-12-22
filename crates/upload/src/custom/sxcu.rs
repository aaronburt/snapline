use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;
use thiserror::Error;

use crate::http::Method;

use super::syntax;

pub const MAX_FILE_BYTES: usize = 64 * 1024;
pub const SHAREX_VERSION: &str = "17.0.0";
const LAST_LEGACY_VERSION: [u32; 3] = [13, 7, 1];
pub const DEFAULT_FILE_FORM_FIELD: &str = "file";

const DESTINATION_TYPE: &str = "ImageUploader";
const REQUEST_URL_FIELD: &str = "Request URL";
const LINK_FIELD: &str = "Link from response";
const THUMBNAIL_FIELD: &str = "Thumbnail from response";
const DELETION_FIELD: &str = "Deletion link from response";
const ERROR_MESSAGE_FIELD: &str = "Error message from response";
const DATA_FIELD: &str = "Request data";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyType {
    None,
    Xml,
    MultipartFormData,
    Binary,
    FormUrlEncoded,
    Json,
}

impl BodyType {
    pub const fn as_sharex(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Xml => "XML",
            Self::MultipartFormData => "MultipartFormData",
            Self::Binary => "Binary",
            Self::FormUrlEncoded => "FormURLEncoded",
            Self::Json => "JSON",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "No body",
            Self::Xml => "XML",
            Self::MultipartFormData => "Multipart form data",
            Self::Binary => "Binary",
            Self::FormUrlEncoded => "Form URL-encoded",
            Self::Json => "JSON",
        }
    }

    fn from_sharex(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.eq_ignore_ascii_case("MultipartFormData")
            || value.eq_ignore_ascii_case("Multipart")
        {
            Some(Self::MultipartFormData)
        } else if value.eq_ignore_ascii_case("Binary") {
            Some(Self::Binary)
        } else if value.eq_ignore_ascii_case("FormURLEncoded")
            || value.eq_ignore_ascii_case("FormUrlEncoded")
            || value.eq_ignore_ascii_case("FormURL-Encoded")
        {
            Some(Self::FormUrlEncoded)
        } else if value.eq_ignore_ascii_case("JSON") {
            Some(Self::Json)
        } else if value.eq_ignore_ascii_case("XML") {
            Some(Self::Xml)
        } else if value.eq_ignore_ascii_case("None") {
            Some(Self::None)
        } else {
            Option::None
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Header {
    pub name: String,
    pub secret: bool,
}

impl Header {
    pub fn new(name: impl Into<String>, secret: bool) -> Self {
        Self {
            name: name.into(),
            secret,
        }
    }
}

impl fmt::Debug for Header {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Header")
            .field("name", &self.name)
            .field("secret", &self.secret)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomUploaderConfig {
    pub name: String,
    pub method: Method,
    pub request_url: String,
    pub body: BodyType,
    pub file_form_field: String,
    pub link: String,
    pub thumbnail: Option<String>,
    pub deletion: Option<String>,
    pub error_message: Option<String>,
    pub headers: Vec<Header>,
    pub destination_type: String,
    pub parameters: Vec<Header>,
    pub arguments: Vec<Header>,
    pub data: Option<String>,
}

impl CustomUploaderConfig {
    pub fn uploads_files(&self) -> bool {
        let types = self.destination_types();
        types.is_empty()
            || types.iter().any(|kind| {
                ["None", "ImageUploader", "TextUploader", "FileUploader"]
                    .iter()
                    .any(|known| kind.eq_ignore_ascii_case(known))
            })
    }

    pub fn uploads_text_only(&self) -> bool {
        let types = self.destination_types();
        let has = |name: &str| types.iter().any(|kind| kind.eq_ignore_ascii_case(name));
        has("TextUploader") && !has("ImageUploader") && !has("FileUploader")
    }

    pub fn shortens_links(&self) -> bool {
        self.destination_types()
            .iter()
            .any(|kind| kind.eq_ignore_ascii_case("URLShortener"))
    }

    fn destination_types(&self) -> Vec<&str> {
        self.destination_type
            .split(',')
            .map(str::trim)
            .filter(|kind| !kind.is_empty())
            .collect()
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct HeaderValues {
    values: BTreeMap<String, String>,
}

impl HeaderValues {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.values.insert(name.into(), value.into());
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str).or_else(|| {
            self.values
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.as_str())
        })
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }
}

impl FromIterator<(String, String)> for HeaderValues {
    fn from_iter<T: IntoIterator<Item = (String, String)>>(iter: T) -> Self {
        Self {
            values: iter.into_iter().collect(),
        }
    }
}

impl fmt::Debug for HeaderValues {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HeaderValues")
            .field("values", &"***")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SxcuWarning {
    InsecureHttp(&'static str),
    NeedsPrompt(&'static str),
}

impl SxcuWarning {
    pub fn field(&self) -> &'static str {
        match self {
            Self::InsecureHttp(field) | Self::NeedsPrompt(field) => field,
        }
    }
}

impl fmt::Display for SxcuWarning {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InsecureHttp(field) => write!(
                formatter,
                "The {field} uses http://, so the connection is not encrypted."
            ),
            Self::NeedsPrompt(field) => write!(
                formatter,
                "The {field} asks for a choice or some text, which Snapline cannot do yet."
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SxcuError {
    #[error("The .sxcu file is larger than 64 KiB.")]
    TooLarge,
    #[error("The .sxcu file is not valid JSON.")]
    InvalidJson,
    #[error("The request method \"{0}\" is not supported. Use GET, POST, PUT, PATCH or DELETE.")]
    UnsupportedMethod(String),
    #[error("The body type \"{0}\" is not supported. Use No body, Multipart form data, Binary, Form URL-encoded, JSON or XML.")]
    UnsupportedBody(String),
    #[error("The request URL is missing.")]
    MissingRequestUrl,
    #[error("The file form field is required for multipart uploads.")]
    MissingFileFormField,
    #[error("The {field} must be a full https:// address.")]
    InvalidUrl { field: &'static str },
    #[error("The {field} uses a scheme other than http or https.")]
    UnsupportedScheme { field: &'static str },
    #[error("The {field} contains a placeholder that could not be read. {reason}")]
    InvalidTemplate { field: &'static str, reason: String },
    #[error("The header name \"{0}\" is not valid.")]
    InvalidHeaderName(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedSxcu {
    pub config: CustomUploaderConfig,
    pub warnings: Vec<SxcuWarning>,
    pub values: SecretValues,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SecretValues {
    pub headers: HeaderValues,
    pub parameters: HeaderValues,
    pub arguments: HeaderValues,
}

#[derive(Default)]
struct RawSxcu {
    version: String,
    name: String,
    destination_type: String,
    request_method: String,
    request_url: String,
    parameters: BTreeMap<String, String>,
    headers: BTreeMap<String, String>,
    body: String,
    arguments: BTreeMap<String, String>,
    file_form_name: String,
    data: String,
    url: String,
    thumbnail_url: String,
    deletion_url: String,
    error_message: String,
}

impl RawSxcu {
    fn read(value: serde_json::Value) -> Result<Self, SxcuError> {
        let serde_json::Value::Object(fields) = value else {
            return Err(SxcuError::InvalidJson);
        };
        let mut raw = Self::default();
        for (key, value) in fields {
            match key.to_ascii_lowercase().as_str() {
                "version" => raw.version = text(value)?,
                "name" => raw.name = text(value)?,
                "destinationtype" => raw.destination_type = text(value)?,
                "requestmethod" => raw.request_method = text(value)?,
                "requesturl" => raw.request_url = text(value)?,
                "parameters" => raw.parameters = map(value)?,
                "headers" => raw.headers = map(value)?,
                "body" => raw.body = text(value)?,
                "arguments" => raw.arguments = map(value)?,
                "fileformname" => raw.file_form_name = text(value)?,
                "data" => raw.data = text(value)?,
                "url" => raw.url = text(value)?,
                "thumbnailurl" => raw.thumbnail_url = text(value)?,
                "deletionurl" => raw.deletion_url = text(value)?,
                "errormessage" => raw.error_message = text(value)?,
                _ => {}
            }
        }
        Ok(raw)
    }

    fn migrate(&mut self) {
        if !self.is_legacy() {
            return;
        }
        for value in [
            &mut self.request_url,
            &mut self.url,
            &mut self.thumbnail_url,
            &mut self.deletion_url,
            &mut self.error_message,
        ] {
            *value = syntax::migrate_legacy(value);
        }
        for values in [&mut self.parameters, &mut self.headers, &mut self.arguments] {
            for value in values.values_mut() {
                *value = syntax::migrate_legacy(value);
            }
        }
        self.data = self
            .data
            .replace("$input$", "{input}")
            .replace("$filename$", "{filename}");
    }

    fn is_legacy(&self) -> bool {
        let mut parts = [0; 3];
        for (part, text) in parts.iter_mut().zip(self.version.split('.')) {
            *part = text.trim().parse().unwrap_or(0);
        }
        parts <= LAST_LEGACY_VERSION
            && [
                &self.request_url,
                &self.url,
                &self.thumbnail_url,
                &self.deletion_url,
                &self.error_message,
            ]
            .into_iter()
            .chain(self.parameters.values())
            .chain(self.headers.values())
            .chain(self.arguments.values())
            .any(|value| syntax::has_legacy_token(value))
    }
}

fn text(value: serde_json::Value) -> Result<String, SxcuError> {
    match value {
        serde_json::Value::Null => Ok(String::new()),
        serde_json::Value::String(value) => Ok(value),
        serde_json::Value::Bool(value) => Ok(value.to_string()),
        serde_json::Value::Number(value) => Ok(value.to_string()),
        _ => Err(SxcuError::InvalidJson),
    }
}

fn map(value: serde_json::Value) -> Result<BTreeMap<String, String>, SxcuError> {
    match value {
        serde_json::Value::Null => Ok(BTreeMap::new()),
        serde_json::Value::Object(fields) => fields
            .into_iter()
            .map(|(key, value)| Ok((key, text(value)?)))
            .collect(),
        _ => Err(SxcuError::InvalidJson),
    }
}

#[derive(Serialize)]
struct ExportSxcu<'a> {
    #[serde(rename = "Version")]
    version: &'a str,
    #[serde(rename = "Name")]
    name: &'a str,
    #[serde(rename = "DestinationType")]
    destination_type: &'a str,
    #[serde(rename = "RequestMethod")]
    request_method: &'a str,
    #[serde(rename = "RequestURL")]
    request_url: &'a str,
    #[serde(rename = "Parameters", skip_serializing_if = "BTreeMap::is_empty")]
    parameters: BTreeMap<&'a str, &'a str>,
    #[serde(rename = "Headers", skip_serializing_if = "BTreeMap::is_empty")]
    headers: BTreeMap<&'a str, &'a str>,
    #[serde(rename = "Body")]
    body: &'a str,
    #[serde(rename = "Arguments", skip_serializing_if = "BTreeMap::is_empty")]
    arguments: BTreeMap<&'a str, &'a str>,
    #[serde(rename = "FileFormName", skip_serializing_if = "str::is_empty")]
    file_form_name: &'a str,
    #[serde(rename = "Data", skip_serializing_if = "str::is_empty")]
    data: &'a str,
    #[serde(rename = "URL")]
    url: &'a str,
    #[serde(rename = "ThumbnailURL", skip_serializing_if = "str::is_empty")]
    thumbnail_url: &'a str,
    #[serde(rename = "DeletionURL", skip_serializing_if = "str::is_empty")]
    deletion_url: &'a str,
    #[serde(rename = "ErrorMessage", skip_serializing_if = "str::is_empty")]
    error_message: &'a str,
}

pub fn import(bytes: &[u8]) -> Result<ImportedSxcu, SxcuError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(SxcuError::TooLarge);
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    let value = serde_json::from_slice(bytes).map_err(|_| SxcuError::InvalidJson)?;
    from_raw(RawSxcu::read(value)?)
}

pub fn import_str(text: &str) -> Result<ImportedSxcu, SxcuError> {
    import(text.as_bytes())
}

pub fn export(
    config: &CustomUploaderConfig,
    include_values: bool,
    values: &SecretValues,
) -> Result<String, SxcuError> {
    validate_config(config)?;
    let file = ExportSxcu {
        version: SHAREX_VERSION,
        name: &config.name,
        destination_type: if config.destination_type.is_empty() {
            DESTINATION_TYPE
        } else {
            &config.destination_type
        },
        request_method: config.method.as_str(),
        request_url: &config.request_url,
        parameters: pairs(&config.parameters, include_values, &values.parameters),
        headers: pairs(&config.headers, include_values, &values.headers),
        body: config.body.as_sharex(),
        arguments: pairs(&config.arguments, include_values, &values.arguments),
        file_form_name: if config.body == BodyType::MultipartFormData {
            &config.file_form_field
        } else {
            ""
        },
        data: config.data.as_deref().unwrap_or(""),
        url: &config.link,
        thumbnail_url: config.thumbnail.as_deref().unwrap_or(""),
        deletion_url: config.deletion.as_deref().unwrap_or(""),
        error_message: config.error_message.as_deref().unwrap_or(""),
    };
    serde_json::to_string_pretty(&file).map_err(|_| SxcuError::InvalidJson)
}

fn pairs<'a>(
    names: &'a [Header],
    include_values: bool,
    values: &'a HeaderValues,
) -> BTreeMap<&'a str, &'a str> {
    names
        .iter()
        .map(|entry| {
            let value = if include_values {
                values.get(&entry.name).unwrap_or("")
            } else {
                ""
            };
            (entry.name.as_str(), value)
        })
        .collect()
}

pub fn validate_config(config: &CustomUploaderConfig) -> Result<Vec<SxcuWarning>, SxcuError> {
    if config.request_url.trim().is_empty() {
        return Err(SxcuError::MissingRequestUrl);
    }
    if config.body == BodyType::MultipartFormData
        && config.file_form_field.trim().is_empty()
        && config.uploads_files()
        && !config.uploads_text_only()
    {
        return Err(SxcuError::MissingFileFormField);
    }
    let mut warnings = Vec::new();
    warnings.extend(validate_url(REQUEST_URL_FIELD, &config.request_url, true)?);
    warnings.extend(validate_url(LINK_FIELD, &config.link, true)?);
    if let Some(thumbnail) = config.thumbnail.as_deref() {
        warnings.extend(validate_url(THUMBNAIL_FIELD, thumbnail, false)?);
    }
    if let Some(deletion) = config.deletion.as_deref() {
        warnings.extend(validate_url(DELETION_FIELD, deletion, false)?);
    }
    for (field, value) in [
        (REQUEST_URL_FIELD, Some(config.request_url.as_str())),
        (LINK_FIELD, Some(config.link.as_str())),
        (THUMBNAIL_FIELD, config.thumbnail.as_deref()),
        (DELETION_FIELD, config.deletion.as_deref()),
        (ERROR_MESSAGE_FIELD, config.error_message.as_deref()),
    ] {
        let Some(value) = value else { continue };
        validate_template(field, value)?;
        if syntax::needs_prompt(value) {
            warnings.push(SxcuWarning::NeedsPrompt(field));
        }
    }
    if config.data.as_deref().is_some_and(syntax::needs_prompt) {
        warnings.push(SxcuWarning::NeedsPrompt(DATA_FIELD));
    }
    for header in &config.headers {
        if !valid_header_name(&header.name) {
            return Err(SxcuError::InvalidHeaderName(header.name.clone()));
        }
    }
    Ok(warnings)
}

pub(crate) fn url_scheme(value: &str) -> Option<&str> {
    let end = value.find(':')?;
    let scheme = &value[..end];
    let mut bytes = scheme.bytes();
    let first = bytes.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    if bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.')) {
        Some(scheme)
    } else {
        None
    }
}

fn from_raw(mut raw: RawSxcu) -> Result<ImportedSxcu, SxcuError> {
    raw.migrate();
    let method = method_from_sharex(&raw.request_method)?;
    let file_form_field = raw.file_form_name.trim().to_owned();
    let body = body_from_sharex(&raw.body, &file_form_field)?;
    let request_url = with_prefix(raw.request_url.trim());
    if request_url.is_empty() {
        return Err(SxcuError::MissingRequestUrl);
    }
    let link = if raw.url.trim().is_empty() {
        "{response}".to_owned()
    } else {
        raw.url.trim().to_owned()
    };
    let mut values = SecretValues::default();
    let mut headers = Vec::with_capacity(raw.headers.len());
    for (name, value) in raw.headers {
        let name = name.trim().to_owned();
        if !valid_header_name(&name) {
            return Err(SxcuError::InvalidHeaderName(name));
        }
        values.headers.insert(name.clone(), value);
        headers.push(Header::new(name, true));
    }
    let parameters = entries(raw.parameters, &mut values.parameters);
    let arguments = entries(raw.arguments, &mut values.arguments);
    let name = if raw.name.trim().is_empty() {
        default_name(&request_url)
    } else {
        raw.name.trim().to_owned()
    };
    let config = CustomUploaderConfig {
        name,
        method,
        request_url,
        body,
        file_form_field,
        link,
        thumbnail: optional_template(&raw.thumbnail_url),
        deletion: optional_template(&raw.deletion_url),
        error_message: optional_template(&raw.error_message),
        headers,
        destination_type: raw.destination_type.trim().to_owned(),
        parameters,
        arguments,
        data: optional_template(&raw.data),
    };
    let mut warnings = validate_config(&config)?;
    for (field, group) in [
        ("URL parameters", &values.parameters),
        ("headers", &values.headers),
        ("body arguments", &values.arguments),
    ] {
        for value in group.values.values() {
            validate_template(field, value)?;
        }
        if group
            .values
            .values()
            .any(|value| syntax::needs_prompt(value))
        {
            warnings.push(SxcuWarning::NeedsPrompt(field));
        }
    }
    Ok(ImportedSxcu {
        config,
        warnings,
        values,
    })
}

fn entries(source: BTreeMap<String, String>, values: &mut HeaderValues) -> Vec<Header> {
    source
        .into_iter()
        .map(|(name, value)| {
            values.insert(name.clone(), value);
            Header::new(name, true)
        })
        .collect()
}

pub(crate) fn with_prefix(url: &str) -> String {
    if url.is_empty() || url.contains("://") || url.starts_with('{') || url_scheme(url).is_some() {
        url.to_owned()
    } else {
        format!("https://{url}")
    }
}

fn method_from_sharex(value: &str) -> Result<Method, SxcuError> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(Method::Post);
    }
    [
        Method::Get,
        Method::Post,
        Method::Put,
        Method::Patch,
        Method::Delete,
    ]
    .into_iter()
    .find(|method| value.eq_ignore_ascii_case(method.as_str()))
    .ok_or_else(|| SxcuError::UnsupportedMethod(value.to_owned()))
}

fn body_from_sharex(value: &str, file_form_field: &str) -> Result<BodyType, SxcuError> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(if file_form_field.is_empty() {
            BodyType::None
        } else {
            BodyType::MultipartFormData
        });
    }
    BodyType::from_sharex(value).ok_or_else(|| SxcuError::UnsupportedBody(value.to_owned()))
}

fn optional_template(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn validate_url(
    field: &'static str,
    value: &str,
    required: bool,
) -> Result<Option<SxcuWarning>, SxcuError> {
    let value = value.trim();
    if value.is_empty() {
        return if required {
            Err(SxcuError::InvalidUrl { field })
        } else {
            Ok(None)
        };
    }
    if value.starts_with('{') || value.starts_with('$') {
        return Ok(None);
    }
    match url_scheme(value) {
        Some(scheme) if scheme.eq_ignore_ascii_case("https") => Ok(None),
        Some(scheme) if scheme.eq_ignore_ascii_case("http") => {
            Ok(Some(SxcuWarning::InsecureHttp(field)))
        }
        Some(_) => Err(SxcuError::UnsupportedScheme { field }),
        None if field != REQUEST_URL_FIELD && value.contains('{') => Ok(None),
        None => Err(SxcuError::InvalidUrl { field }),
    }
}

fn validate_template(field: &'static str, value: &str) -> Result<(), SxcuError> {
    syntax::validate(value).map_err(|error| SxcuError::InvalidTemplate {
        field,
        reason: error.to_string(),
    })
}

fn valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn default_name(request_url: &str) -> String {
    let host = request_url
        .split_once("://")
        .map_or(request_url, |(_, rest)| rest)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("");
    if host.is_empty() {
        "Custom uploader".to_owned()
    } else {
        host.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"{
        "Version": "13.7.0",
        "Name": "Example host",
        "DestinationType": "ImageUploader",
        "RequestMethod": "POST",
        "RequestURL": "https://example.test/upload",
        "Headers": {
            "Authorization": "Bearer top-secret",
            "X-Client": "snapline"
        },
        "Body": "MultipartFormData",
        "FileFormName": "file",
        "URL": "{json:$.data.url}",
        "ThumbnailURL": "{json:$.data.thumb}",
        "DeletionURL": "{json:$.data.delete}",
        "ErrorMessage": "{json:$.error}"
    }"#;

    fn imported() -> ImportedSxcu {
        match import_str(EXAMPLE) {
            Ok(imported) => imported,
            Err(error) => panic!("the example did not import: {error}"),
        }
    }

    #[test]
    fn imports_utf8_byte_order_mark() {
        let mut bytes = vec![0xef, 0xbb, 0xbf];
        bytes.extend_from_slice(EXAMPLE.as_bytes());
        assert_eq!(
            import(&bytes).expect("BOM import").config,
            imported().config
        );
    }

    #[test]
    fn sharex_example_round_trips() {
        let first = imported();
        let exported = match export(&first.config, false, &first.values) {
            Ok(exported) => exported,
            Err(error) => panic!("the example did not export: {error}"),
        };
        let second = match import_str(&exported) {
            Ok(second) => second,
            Err(error) => panic!("the exported example did not import: {error}"),
        };
        assert_eq!(first.config, second.config);
        assert_eq!(first.warnings, second.warnings);
        assert_eq!(second.config.name, "Example host");
        assert_eq!(second.config.method, Method::Post);
        assert_eq!(second.config.body, BodyType::MultipartFormData);
        assert_eq!(second.config.file_form_field, "file");
        assert_eq!(second.config.link, "{json:$.data.url}");
        assert_eq!(second.config.headers.len(), 2);
    }

    #[test]
    fn export_blanks_header_values_unless_requested() {
        let imported = imported();
        let blank = export(&imported.config, false, &imported.values);
        assert!(blank.is_ok());
        let blank = match blank {
            Ok(blank) => blank,
            Err(error) => panic!("export failed: {error}"),
        };
        assert!(!blank.contains("top-secret"));
        assert!(!blank.contains("snapline\""));
        let parsed: serde_json::Value = match serde_json::from_str(&blank) {
            Ok(parsed) => parsed,
            Err(error) => panic!("exported JSON is invalid: {error}"),
        };
        assert_eq!(parsed["Headers"]["Authorization"], "");
        assert_eq!(parsed["Headers"]["X-Client"], "");

        let included = export(&imported.config, true, &imported.values);
        let included = match included {
            Ok(included) => included,
            Err(error) => panic!("export failed: {error}"),
        };
        assert!(included.contains("top-secret"));
    }

    #[test]
    fn header_values_are_redacted_in_debug() {
        let imported = imported();
        let debug = format!("{:?}", imported);
        assert!(!debug.contains("top-secret"));
        assert!(debug.contains("Authorization"));
    }

    #[test]
    fn files_larger_than_64_kib_are_rejected() {
        let mut bytes = vec![b' '; MAX_FILE_BYTES + 1];
        bytes[0] = b'{';
        bytes[1] = b'}';
        assert_eq!(import(&bytes), Err(SxcuError::TooLarge));
    }

    #[test]
    fn a_file_at_the_limit_is_read() {
        let mut bytes = b"{}".to_vec();
        bytes.resize(MAX_FILE_BYTES, b' ');
        assert!(matches!(import(&bytes), Err(SxcuError::MissingRequestUrl)));
    }

    #[test]
    fn http_is_a_warning_and_https_is_not() {
        let secure = import_str(
            r#"{"Name":"A","RequestURL":"https://example.test/upload","Body":"MultipartFormData","FileFormName":"file","URL":"https://example.test/{json:$.url}"}"#,
        );
        let secure = match secure {
            Ok(secure) => secure,
            Err(error) => panic!("secure example failed: {error}"),
        };
        assert!(secure.warnings.is_empty());
        let insecure = import_str(
            r#"{"Name":"A","RequestURL":"http://example.test/upload","Body":"Binary","URL":"{response}"}"#,
        );
        let insecure = match insecure {
            Ok(insecure) => insecure,
            Err(error) => panic!("insecure example failed: {error}"),
        };
        assert_eq!(insecure.warnings.len(), 1);
        assert_eq!(insecure.warnings[0].field(), REQUEST_URL_FIELD);
    }

    #[test]
    fn file_and_other_schemes_are_rejected() {
        let file = import_str(
            r#"{"Name":"A","RequestURL":"file:///C:/secret.txt","Body":"Binary","URL":"{response}"}"#,
        );
        assert!(matches!(file, Err(SxcuError::UnsupportedScheme { .. })));
        let link = import_str(
            r#"{"Name":"A","RequestURL":"https://example.test/upload","Body":"Binary","URL":"ftp://example.test/file"}"#,
        );
        assert!(matches!(link, Err(SxcuError::UnsupportedScheme { .. })));
        let relative = import_str(
            r#"{"Name":"A","RequestURL":"https://example.test/upload","Body":"Binary","URL":"/file"}"#,
        );
        assert!(matches!(relative, Err(SxcuError::InvalidUrl { .. })));
        let bare = import_str(
            r#"{"Name":"A","RequestURL":"example.test/upload","Body":"Binary","URL":"{response}"}"#,
        );
        assert_eq!(
            bare.expect("bare host").config.request_url,
            "https://example.test/upload"
        );
    }

    #[test]
    fn unsupported_methods_and_bodies_are_rejected() {
        let method = import_str(
            r#"{"Name":"A","RequestMethod":"TRACE","RequestURL":"https://example.test/upload","Body":"Binary","URL":"{response}"}"#,
        );
        assert!(matches!(method, Err(SxcuError::UnsupportedMethod(_))));
        let body = import_str(
            r#"{"Name":"A","RequestMethod":"POST","RequestURL":"https://example.test/upload","Body":"YAML","URL":"{response}"}"#,
        );
        assert!(matches!(body, Err(SxcuError::UnsupportedBody(_))));
    }

    #[test]
    fn every_body_type_is_accepted() {
        for (sharex, expected) in [
            ("MultipartFormData", BodyType::MultipartFormData),
            ("Binary", BodyType::Binary),
            ("FormURLEncoded", BodyType::FormUrlEncoded),
            ("JSON", BodyType::Json),
        ] {
            let json = format!(
                r#"{{"Name":"A","RequestURL":"https://example.test/upload","Body":"{sharex}","FileFormName":"file","URL":"{{response}}"}}"#
            );
            let imported = match import_str(&json) {
                Ok(imported) => imported,
                Err(error) => panic!("{sharex} was rejected: {error}"),
            };
            assert_eq!(imported.config.body, expected);
            assert_eq!(imported.config.body.as_sharex(), sharex);
        }
    }

    #[test]
    fn a_missing_request_url_is_rejected() {
        assert!(matches!(
            import_str(r#"{"Name":"A","Body":"Binary"}"#),
            Err(SxcuError::MissingRequestUrl)
        ));
    }

    #[test]
    fn a_missing_multipart_file_field_is_rejected() {
        assert!(matches!(
            import_str(
                r#"{"Name":"A","RequestURL":"https://example.test/upload","Body":"MultipartFormData","URL":"{response}"}"#
            ),
            Err(SxcuError::MissingFileFormField)
        ));
    }

    #[test]
    fn invalid_header_names_are_rejected() {
        assert!(matches!(
            import_str(
                r#"{"Name":"A","RequestURL":"https://example.test/upload","Body":"Binary","Headers":{"Bad Header":"x"},"URL":"{response}"}"#
            ),
            Err(SxcuError::InvalidHeaderName(_))
        ));
    }

    #[test]
    fn legacy_url_fields_are_migrated() {
        let imported = import_str(
            r#"{"Name":"A","RequestURL":"https://example.test/$random$","Body":"Binary","URL":"$json:data.url$"}"#,
        );
        let imported = match imported {
            Ok(imported) => imported,
            Err(error) => panic!("legacy example failed: {error}"),
        };
        assert_eq!(imported.config.request_url, "https://example.test/{random}");
        assert_eq!(imported.config.link, "{json:data.url}");
    }

    #[test]
    fn invalid_json_paths_are_rejected() {
        assert!(matches!(
            import_str(
                r#"{"Name":"A","RequestURL":"https://example.test/upload","Body":"Binary","URL":"{json}"}"#
            ),
            Err(SxcuError::InvalidTemplate { .. })
        ));
    }

    #[test]
    fn the_name_falls_back_to_the_host() {
        let imported = import_str(
            r#"{"RequestURL":"https://upload.example.test:8443/put","Body":"Binary","URL":"{response}"}"#,
        );
        let imported = match imported {
            Ok(imported) => imported,
            Err(error) => panic!("nameless example failed: {error}"),
        };
        assert_eq!(imported.config.name, "upload.example.test:8443");
    }

    #[test]
    fn the_link_falls_back_to_the_response() {
        let imported = import_str(
            r#"{"Name":"A","RequestURL":"https://example.test/upload","Body":"Binary"}"#,
        );
        let imported = match imported {
            Ok(imported) => imported,
            Err(error) => panic!("linkless example failed: {error}"),
        };
        assert_eq!(imported.config.link, "{response}");
    }

    #[test]
    fn labels_match_the_settings_form() {
        assert_eq!(BodyType::MultipartFormData.label(), "Multipart form data");
        assert_eq!(BodyType::Binary.label(), "Binary");
        assert_eq!(BodyType::FormUrlEncoded.label(), "Form URL-encoded");
        assert_eq!(BodyType::Json.label(), "JSON");
    }

    #[test]
    fn sharex_fields_survive_a_round_trip() {
        let first = import_str(
            r#"{"Version":"17.0.0","Name":"S","DestinationType":"URLShortener, URLSharingService","RequestMethod":"GET","RequestURL":"https://s.test/new","Parameters":{"url":"{input}","key":"k1"},"Body":"None","URL":"{xml:/r/url}"}"#,
        )
        .expect("import");
        assert!(first.config.shortens_links() && !first.config.uploads_files());
        assert_eq!(first.values.parameters.get("key"), Some("k1"));
        let exported = export(&first.config, true, &first.values).expect("export");
        let second = import_str(&exported).expect("reimport");
        assert_eq!(first.config, second.config);
        assert_eq!(first.values, second.values);
        let blank = export(&first.config, false, &first.values).expect("export");
        assert!(!blank.contains("k1"));
    }

    #[test]
    fn a_text_uploader_needs_no_file_field_and_keeps_its_data() {
        let imported = import_str(
            r#"{"Name":"T","DestinationType":"TextUploader","RequestURL":"https://t.test/","Body":"JSON","Data":"{\"c\":\"{input}\"}","URL":"{json:url}"}"#,
        )
        .expect("import");
        assert!(imported.config.uploads_text_only());
        assert_eq!(imported.config.data.as_deref(), Some(r#"{"c":"{input}"}"#));
    }

    #[test]
    fn keys_are_read_whatever_their_case() {
        let imported = import_str(
            r#"{"name":"A","requesturl":"https://example.test/u","body":"binary","headers":null}"#,
        )
        .expect("import");
        assert_eq!(imported.config.body, BodyType::Binary);
    }

    #[test]
    fn unknown_functions_are_rejected_and_pop_ups_are_warned_about() {
        assert!(matches!(
            import_str(
                r#"{"Name":"A","RequestURL":"https://example.test/u","Body":"Binary","URL":"{nope}"}"#
            ),
            Err(SxcuError::InvalidTemplate { .. })
        ));
        let prompted = import_str(
            r#"{"Name":"A","RequestURL":"https://{select:a.test|b.test}/u","Body":"Binary"}"#,
        );
        assert_eq!(
            prompted.expect("import").warnings,
            vec![SxcuWarning::NeedsPrompt(REQUEST_URL_FIELD)]
        );
    }
}
