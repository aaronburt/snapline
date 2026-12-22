use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::cloud::CloudProvider;
use crate::error::UploadError;
use crate::http::{HttpTransport, Request};
use crate::s3::sigv4::encode_component;

pub const DROPBOX_REDIRECT_PORT: u16 = 53682;
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub client_id: String,
    pub client_secret: Option<String>,
}

#[derive(Deserialize)]
pub struct Tokens {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
}

pub fn authorize(
    provider: CloudProvider,
    app: &App,
    http: &dyn HttpTransport,
    open_browser: &dyn Fn(&str) -> Result<(), UploadError>,
) -> Result<Tokens, UploadError> {
    let port = match provider {
        CloudProvider::Dropbox => DROPBOX_REDIRECT_PORT,
        CloudProvider::GoogleDrive | CloudProvider::OneDrive => 0,
    };
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|_| UploadError::permanent("The sign-in port is in use. Try again."))?;
    let port = listener
        .local_addr()
        .map_err(|_| UploadError::permanent("Sign-in could not start."))?
        .port();
    let redirect = format!("http://localhost:{port}");
    let verifier = random_token();
    let state = random_token();
    open_browser(&authorize_url(provider, app, &redirect, &state, &verifier))?;
    let code = wait_for_code(&listener, &state, SIGN_IN_TIMEOUT)?;
    exchange(
        provider,
        app,
        http,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &redirect),
            ("code_verifier", &verifier),
        ],
    )
}

pub fn refresh(
    provider: CloudProvider,
    app: &App,
    http: &dyn HttpTransport,
    refresh_token: &str,
) -> Result<Tokens, UploadError> {
    exchange(
        provider,
        app,
        http,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
        ],
    )
}

fn exchange(
    provider: CloudProvider,
    app: &App,
    http: &dyn HttpTransport,
    grant: &[(&str, &str)],
) -> Result<Tokens, UploadError> {
    let mut fields = grant.to_vec();
    fields.push(("client_id", &app.client_id));
    if let Some(secret) = &app.client_secret {
        fields.push(("client_secret", secret));
    }
    let response = http.execute(Request::post(provider.token_url()).form(&fields))?;
    if matches!(response.status(), 400 | 401) {
        return Err(UploadError::Auth);
    }
    response.error_for_status()?;
    response.json()
}

fn authorize_url(
    provider: CloudProvider,
    app: &App,
    redirect: &str,
    state: &str,
    verifier: &str,
) -> String {
    let challenge = base64_url(&Sha256::digest(verifier.as_bytes()));
    let mut url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&state={state}&code_challenge={challenge}&code_challenge_method=S256",
        provider.authorize_url(),
        encode_component(&app.client_id),
        encode_component(redirect),
    );
    for (name, value) in provider.authorize_parameters() {
        url.push_str(&format!("&{name}={}", encode_component(value)));
    }
    url
}

fn wait_for_code(
    listener: &TcpListener,
    state: &str,
    timeout: Duration,
) -> Result<String, UploadError> {
    let failed = || UploadError::permanent("Sign-in could not start.");
    listener.set_nonblocking(true).map_err(|_| failed())?;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(result) = answer(stream, state) {
                    return result;
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => return Err(failed()),
        }
    }
    Err(UploadError::permanent(
        "Sign-in was not finished in the browser.",
    ))
}

fn answer(mut stream: TcpStream, state: &str) -> Option<Result<String, UploadError>> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut buffer = [0_u8; 8192];
    let mut length = 0;
    while length < buffer.len() {
        let read = stream.read(&mut buffer[length..]).ok()?;
        length += read;
        if read == 0 || buffer[..length].windows(2).any(|pair| pair == b"\r\n") {
            break;
        }
    }
    let request = String::from_utf8_lossy(&buffer[..length]);
    let target = request.split_whitespace().nth(1)?;
    let query = target.split_once('?').map(|(_, query)| query);
    let value = |name: &str| {
        query?
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| percent_decode(value))
    };
    if value("state").as_deref() != Some(state) {
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        return None;
    }
    let result = value("code").filter(|code| !code.is_empty());
    let message = if result.is_some() {
        "Signed in. You can close this tab and return to Snapline."
    } else {
        "Sign-in was not allowed. You can close this tab."
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{message}",
        message.len()
    );
    Some(result.ok_or_else(|| UploadError::permanent("Sign-in was not allowed.")))
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = bytes
            .get(index + 1..index + 3)
            .filter(|_| bytes[index] == b'%')
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match escaped {
            Some(byte) => {
                decoded.push(byte);
                index += 3;
            }
            None => {
                decoded.push(bytes[index]);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn random_token() -> String {
    base64_url(&rand::random::<[u8; 32]>())
}

fn base64_url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = chunk
            .iter()
            .chain([0, 0].iter())
            .take(3)
            .fold(0_u32, |group, byte| (group << 8) | u32::from(*byte));
        for position in 0..=chunk.len() {
            let index = (group >> (18 - 6 * position)) & 0x3f;
            encoded.push(char::from(ALPHABET[index as usize]));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_url_matches_the_pkce_example() {
        let digest = Sha256::digest(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");

        assert_eq!(
            base64_url(&digest),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn the_redirect_is_accepted_only_with_the_right_state() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
        let address = listener.local_addr().expect("address");
        let browser = std::thread::spawn(move || {
            for request in ["/?code=stolen&state=wrong", "/?code=a%2Fb&state=right"] {
                let mut stream = TcpStream::connect(address).expect("connect");
                write!(stream, "GET {request} HTTP/1.1\r\n\r\n").expect("request");
                let mut reply = String::new();
                let _ = stream.read_to_string(&mut reply);
            }
        });

        let code = wait_for_code(&listener, "right", Duration::from_secs(5)).expect("code");

        assert_eq!(code, "a/b");
        browser.join().expect("browser");
    }
}
