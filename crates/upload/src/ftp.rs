use std::fmt;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use rustls::ClientConfig;
use rustls_platform_verifier::BuilderVerifierExt;
use suppaftp::types::FileType;
use suppaftp::{FtpError, Mode, RustlsConnector, RustlsFtpStream, Status};

use crate::error::UploadError;
use crate::http::HttpTimeout;
use crate::queue::{
    DeletionLink, NoopUploadControl, SecretStore, UploadControl, UploadFile, Uploaded, Uploader,
};
use crate::sftp::{inside_folder, join_remote, safe_file_name, split_extension};

pub const PASSWORD_FIELD: &str = "password";
pub const DEFAULT_PORT: u16 = 21;
pub const IMPLICIT_PORT: u16 = 990;
pub const MAX_COLLISION_ATTEMPTS: u32 = 1000;

const SECURE_FAILED: &str =
    "The secure connection failed. Check the encryption setting and the server's certificate.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FtpSecurity {
    Plain,
    Explicit,
    Implicit,
}

impl FtpSecurity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "none",
            Self::Explicit => "explicit",
            Self::Implicit => "implicit",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "none" => Some(Self::Plain),
            "explicit" | "" => Some(Self::Explicit),
            "implicit" => Some(Self::Implicit),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtpConfig {
    pub dest_id: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub security: FtpSecurity,
    pub remote_folder: String,
    pub public_url_pattern: String,
}

impl FtpConfig {
    pub fn public_url(&self, file_name: &str) -> Result<String, UploadError> {
        if self.host.trim().is_empty() {
            return Err(UploadError::permanent("Enter the FTP host."));
        }
        if self.port == 0 {
            return Err(UploadError::permanent(
                "The FTP port must be between 1 and 65535.",
            ));
        }
        if self.username.trim().is_empty() {
            return Err(UploadError::permanent("Enter the FTP username."));
        }
        if !self.public_url_pattern.contains("<key>") {
            return Err(UploadError::permanent(
                "The public URL pattern must contain <key>.",
            ));
        }
        Ok(self
            .public_url_pattern
            .replace("<key>", &crate::s3::sigv4::encode_component(file_name)))
    }
}

pub struct FtpUploader {
    config: FtpConfig,
    timeout: Duration,
    tls: Option<Arc<ClientConfig>>,
}

impl FtpUploader {
    pub fn new(config: FtpConfig, timeout: Duration) -> Self {
        Self {
            config,
            timeout,
            tls: None,
        }
    }

    pub fn from_settings(config: FtpConfig, timeout: HttpTimeout) -> Self {
        Self::new(config, Duration::from_secs(timeout.seconds()))
    }

    pub fn with_tls(mut self, tls: Arc<ClientConfig>) -> Self {
        self.tls = Some(tls);
        self
    }

    fn password(&self, secrets: &dyn SecretStore) -> Result<String, UploadError> {
        secrets
            .secret(&self.config.dest_id, PASSWORD_FIELD)?
            .filter(|value| !value.is_empty())
            .ok_or_else(|| UploadError::permanent("No FTP password is saved."))
    }

    fn connector(&self) -> Result<RustlsConnector, UploadError> {
        let config = match &self.tls {
            Some(config) => config.clone(),
            None => platform_tls()?,
        };
        Ok(RustlsConnector::from(config))
    }

    #[allow(deprecated)]
    fn connect(&self, secrets: &dyn SecretStore) -> Result<RustlsFtpStream, UploadError> {
        let password = self.password(secrets)?;
        for value in [&self.config.username, &password, &self.config.remote_folder] {
            single_line(value)?;
        }
        let host = self.config.host.trim();
        let address = (host, self.config.port)
            .to_socket_addrs()
            .ok()
            .and_then(|mut found| found.next())
            .ok_or_else(|| UploadError::retryable("The server was not found."))?;
        let timeout = self.timeout;
        let control = open_socket(address, timeout)
            .map_err(|_| UploadError::retryable("The server could not be reached."))?;
        let stream = match self.config.security {
            FtpSecurity::Implicit => RustlsFtpStream::connect_secure_implicit_with_stream(
                control,
                self.connector()?,
                host,
            ),
            FtpSecurity::Plain | FtpSecurity::Explicit => {
                RustlsFtpStream::connect_with_stream(control)
            }
        }
        .map_err(|error| map_ftp_error(&error))?;
        let mut stream = stream.passive_stream_builder(move |data| {
            open_socket(data, timeout).map_err(FtpError::ConnectionError)
        });
        if self.config.security == FtpSecurity::Explicit {
            stream = stream
                .into_secure(self.connector()?, host)
                .map_err(|error| map_ftp_error(&error))?;
        }
        if address.is_ipv6() {
            stream.set_mode(Mode::ExtendedPassive);
        } else {
            stream.set_passive_nat_workaround(true);
        }
        stream
            .login(self.config.username.trim(), password.as_str())
            .map_err(|error| map_ftp_error(&error))?;
        if self.config.security == FtpSecurity::Implicit {
            for command in ["PBSZ 0", "PROT P"] {
                stream
                    .custom_command(command, &[Status::CommandOk])
                    .map_err(|error| map_ftp_error(&error))?;
            }
        }
        stream
            .transfer_type(FileType::Binary)
            .map_err(|error| map_ftp_error(&error))?;
        Ok(stream)
    }

    fn store(
        &self,
        stream: &mut RustlsFtpStream,
        partial: &str,
        source: &mut dyn Read,
        len: u64,
        control: &dyn UploadControl,
    ) -> Result<(), UploadError> {
        let mut output = stream
            .put_with_stream(partial)
            .map_err(|error| map_ftp_error(&error))?;
        let mut buffer = [0_u8; 32 * 1024];
        let mut sent = 0_u64;
        while sent < len {
            if control.cancelled() {
                return Err(UploadError::Cancelled);
            }
            let limit =
                usize::try_from((len - sent).min(buffer.len() as u64)).unwrap_or(buffer.len());
            let read = source
                .read(&mut buffer[..limit])
                .map_err(|_| UploadError::permanent("The file could not be read."))?;
            if read == 0 {
                return Err(UploadError::permanent(
                    "The file became shorter while it was being uploaded.",
                ));
            }
            output
                .write_all(&buffer[..read])
                .map_err(|_| UploadError::retryable("The connection to the server was lost."))?;
            sent = sent.saturating_add(read as u64);
            control.sent(sent);
        }
        output.finish().map_err(|error| map_ftp_error(&error))?;
        if control.cancelled() {
            return Err(UploadError::Cancelled);
        }
        Ok(())
    }

    fn write_file(
        &self,
        stream: &mut RustlsFtpStream,
        file_name: &str,
        source: &mut dyn Read,
        len: u64,
        control: &dyn UploadControl,
    ) -> Result<String, UploadError> {
        ensure_dirs(stream, &self.config.remote_folder)?;
        let path = available_path(stream, &self.config.remote_folder, file_name)?;
        let partial = format!("{path}.part");
        let result = self
            .store(stream, &partial, source, len, control)
            .and_then(|()| {
                stream
                    .rename(partial.as_str(), path.as_str())
                    .map_err(|error| map_ftp_error(&error))
            });
        if let Err(error) = result {
            let _ = stream.rm(partial.as_str());
            return Err(error);
        }
        Ok(path)
    }

    fn deletion_path(&self, link: &DeletionLink) -> Result<String, UploadError> {
        let path = link.token.as_deref().unwrap_or_default().trim().to_owned();
        single_line(&path)?;
        if path.is_empty() || !inside_folder(&self.config.remote_folder, &path) {
            return Err(UploadError::permanent(
                "The remote file is not inside the destination's folder.",
            ));
        }
        Ok(path)
    }
}

impl fmt::Debug for FtpUploader {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FtpUploader")
            .field("dest_id", &self.config.dest_id)
            .field("host", &self.config.host)
            .field("port", &self.config.port)
            .field("security", &self.config.security)
            .finish_non_exhaustive()
    }
}

impl Uploader for FtpUploader {
    fn supports_in_flight_cancel(&self) -> bool {
        true
    }

    fn reports_progress(&self) -> bool {
        true
    }

    fn upload(
        &self,
        file: &UploadFile,
        secrets: &dyn SecretStore,
    ) -> Result<Uploaded, UploadError> {
        self.upload_controlled(file, secrets, &NoopUploadControl)
    }

    fn upload_controlled(
        &self,
        file: &UploadFile,
        secrets: &dyn SecretStore,
        control: &dyn UploadControl,
    ) -> Result<Uploaded, UploadError> {
        let file_name = safe_file_name(&file.file_name);
        self.config.public_url(&file_name)?;
        if control.cancelled() {
            return Err(UploadError::Cancelled);
        }
        let mut source = file.open()?;
        let mut stream = self.connect(secrets)?;
        let remote_path = self
            .write_file(&mut stream, &file_name, source.as_mut(), file.len, control)
            .map_err(UploadError::into_uncertain)?;
        let _ = stream.quit();
        let uploaded_name = remote_path.rsplit('/').next().unwrap_or(&file_name);
        let url = self.config.public_url(uploaded_name)?;
        let deletion_url = format!(
            "ftp://{}:{}/{}",
            self.config.host,
            self.config.port,
            remote_path.trim_start_matches('/')
        );
        Ok(Uploaded::new(url).with_deletion_link(
            DeletionLink::new(self.config.dest_id.clone(), deletion_url).with_token(remote_path),
        ))
    }

    fn delete(&self, link: &DeletionLink, secrets: &dyn SecretStore) -> Result<(), UploadError> {
        let path = self.deletion_path(link)?;
        let mut stream = self.connect(secrets)?;
        stream
            .rm(path.as_str())
            .map_err(|error| map_ftp_error(&error))?;
        let _ = stream.quit();
        Ok(())
    }
}

fn platform_tls() -> Result<Arc<ClientConfig>, UploadError> {
    let failed = |_| UploadError::permanent("The secure connection could not start.");
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(failed)?
        .with_platform_verifier()
        .map_err(failed)?
        .with_no_client_auth();
    Ok(Arc::new(config))
}

fn open_socket(address: SocketAddr, timeout: Duration) -> std::io::Result<TcpStream> {
    let stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    Ok(stream)
}

fn single_line(value: &str) -> Result<(), UploadError> {
    if value.contains(['\r', '\n', '\0']) {
        return Err(UploadError::permanent(
            "The FTP settings must not contain line breaks.",
        ));
    }
    Ok(())
}

fn ensure_dirs(stream: &mut RustlsFtpStream, folder: &str) -> Result<(), UploadError> {
    let folder = folder.trim().trim_end_matches('/');
    let mut current = if folder.starts_with('/') {
        "/".to_owned()
    } else {
        String::new()
    };
    for segment in folder.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(UploadError::permanent("The remote folder is not valid."));
        }
        current = join_remote(&current, segment);
        match stream.mkdir(current.as_str()) {
            Ok(()) | Err(FtpError::UnexpectedResponse(_)) => {}
            Err(error) => return Err(map_ftp_error(&error)),
        }
    }
    Ok(())
}

fn exists(stream: &mut RustlsFtpStream, path: &str) -> Result<bool, UploadError> {
    match stream.size(path) {
        Ok(_) => Ok(true),
        Err(FtpError::UnexpectedResponse(response))
            if response.status == Status::FileUnavailable =>
        {
            Ok(false)
        }
        Err(error) => Err(map_ftp_error(&error)),
    }
}

fn available_path(
    stream: &mut RustlsFtpStream,
    folder: &str,
    file_name: &str,
) -> Result<String, UploadError> {
    let (stem, extension) = split_extension(file_name);
    for index in 0..MAX_COLLISION_ATTEMPTS {
        let candidate = if index == 0 {
            file_name.to_owned()
        } else {
            format!("{stem}-{index}{extension}")
        };
        let path = join_remote(folder, &candidate);
        if !exists(stream, &path)? && !exists(stream, &format!("{path}.part"))? {
            return Ok(path);
        }
    }
    Err(UploadError::permanent(
        "A free file name could not be found on the server.",
    ))
}

fn map_ftp_error(error: &FtpError) -> UploadError {
    match error {
        FtpError::ConnectionError(error) if error.kind() == std::io::ErrorKind::InvalidData => {
            UploadError::permanent(SECURE_FAILED)
        }
        FtpError::ConnectionError(_) => {
            UploadError::retryable("The connection to the server failed.")
        }
        FtpError::SecureError(_) => UploadError::permanent(SECURE_FAILED),
        FtpError::UnexpectedResponse(response) => match response.status {
            Status::NotLoggedIn | Status::InvalidCredentials => UploadError::Auth,
            Status::NotAvailable
            | Status::CannotOpenDataConnection
            | Status::TransferAborted
            | Status::RequestFileActionIgnored
            | Status::ActionAborted => {
                UploadError::retryable("The server could not take the file right now.")
            }
            Status::RequestedActionNotTaken | Status::ExceededStorage => {
                UploadError::permanent("The server has no room for the file.")
            }
            Status::FileUnavailable | Status::BadFilename => {
                UploadError::permanent("The server refused the remote file or folder.")
            }
            _ => UploadError::permanent("The server refused the FTP request."),
        },
        _ => UploadError::permanent("The FTP session failed."),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::*;
    use crate::queue::SecretError;

    struct Secrets;

    impl SecretStore for Secrets {
        fn get(&self, _dest_id: &str, _field: &str) -> Result<Option<Vec<u8>>, SecretError> {
            Ok(Some(b"correct horse".to_vec()))
        }
    }

    type Files = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

    fn serve(files: Files) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("control listener");
        let port = listener.local_addr().expect("address").port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                session(stream, &files);
            }
        });
        port
    }

    fn session(stream: TcpStream, files: &Files) {
        let mut output = stream.try_clone().expect("clone");
        let mut reply = move |line: &str| {
            let _ = output.write_all(format!("{line}\r\n").as_bytes());
        };
        reply("220 ready");
        let mut data = None;
        let mut renaming = String::new();
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            let (command, argument) = line.split_once(' ').unwrap_or((&line, ""));
            match command {
                "USER" => reply("331 password"),
                "PASS" if argument == "correct horse" => reply("230 in"),
                "PASS" => reply("530 no"),
                "TYPE" => reply("200 ok"),
                "MKD" => reply("257 made"),
                "SIZE" => match files.lock().expect("files").get(argument) {
                    Some(bytes) => reply(&format!("213 {}", bytes.len())),
                    None => reply("550 missing"),
                },
                "PASV" => {
                    let listener = TcpListener::bind("127.0.0.1:0").expect("data listener");
                    let port = listener.local_addr().expect("address").port();
                    data = Some(listener);
                    reply(&format!(
                        "227 Entering Passive Mode (10,0,0,1,{},{})",
                        port / 256,
                        port % 256
                    ));
                }
                "STOR" => {
                    let listener: TcpListener = data.take().expect("passive first");
                    reply("150 send");
                    let (mut socket, _) = listener.accept().expect("data connection");
                    let mut bytes = Vec::new();
                    let _ = socket.read_to_end(&mut bytes);
                    files
                        .lock()
                        .expect("files")
                        .insert(argument.to_owned(), bytes);
                    reply("226 stored");
                }
                "RNFR" => {
                    renaming = argument.to_owned();
                    reply("350 to what");
                }
                "RNTO" => {
                    let mut files = files.lock().expect("files");
                    if let Some(bytes) = files.remove(&renaming) {
                        files.insert(argument.to_owned(), bytes);
                    }
                    reply("250 renamed");
                }
                "DELE" => {
                    files.lock().expect("files").remove(argument);
                    reply("250 deleted");
                }
                "QUIT" => {
                    reply("221 bye");
                    return;
                }
                _ => reply("502 unknown"),
            }
        }
    }

    fn uploader(port: u16) -> FtpUploader {
        FtpUploader::new(
            FtpConfig {
                dest_id: "ftp".to_owned(),
                host: "127.0.0.1".to_owned(),
                port,
                username: "aaron".to_owned(),
                security: FtpSecurity::Plain,
                remote_folder: "shots".to_owned(),
                public_url_pattern: "https://example.com/<key>".to_owned(),
            },
            Duration::from_secs(5),
        )
    }

    fn file(name: &str) -> UploadFile {
        UploadFile::new(PathBuf::from(name), name, "image/png", b"pixels".to_vec())
    }

    #[test]
    fn upload_stores_the_file_without_overwriting_and_delete_removes_it() {
        let files: Files = Arc::default();
        let uploader = uploader(serve(files.clone()));

        let first = uploader
            .upload(&file("a shot.png"), &Secrets)
            .expect("first");
        let second = uploader
            .upload(&file("a shot.png"), &Secrets)
            .expect("second");

        assert_eq!(first.link, "https://example.com/a%20shot.png");
        assert_eq!(second.link, "https://example.com/a%20shot-1.png");
        let names: Vec<String> = files.lock().expect("files").keys().cloned().collect();
        assert_eq!(names, ["shots/a shot-1.png", "shots/a shot.png"]);
        assert_eq!(files.lock().expect("files")["shots/a shot.png"], b"pixels");

        let link = first.deletion_link.expect("deletion link");
        uploader.delete(&link, &Secrets).expect("delete");
        assert_eq!(files.lock().expect("files").len(), 1);
    }

    #[test]
    fn delete_stays_inside_the_folder() {
        let link = DeletionLink::new("ftp", "ftp://x/etc/passwd").with_token("/etc/passwd");

        assert!(uploader(1).delete(&link, &Secrets).is_err());
    }

    #[test]
    fn line_breaks_in_settings_are_refused() {
        let mut uploader = uploader(1);
        uploader.config.username = "a\r\nDELE b".to_owned();

        let error = uploader
            .upload(&file("a.png"), &Secrets)
            .expect_err("refused");

        assert!(matches!(error, UploadError::Permanent(_)));
    }
}
