use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::UploadError;
use crate::http::{HttpClient, HttpTimeout, HttpTransport, ProxySetting, Request};

pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/aaronburt/snapline/releases/latest";
const DOWNLOAD_PREFIX: &str = "https://github.com/aaronburt/snapline/releases/download/";
const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installer {
    name: String,
    url: String,
    size: u64,
    sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
    UpToDate,
    NoReleases,
    Available {
        tag: String,
        url: String,
        installer: Option<Installer>,
    },
}

pub fn check(current: &str) -> Result<UpdateStatus, UploadError> {
    let client = HttpClient::new(HttpTimeout::ThirtySeconds, ProxySetting::System)?;
    let request = Request::get(LATEST_RELEASE_URL).header("Accept", "application/vnd.github+json");
    let response = client.execute(request)?;
    interpret(response.status(), response.body(), current)
}

fn interpret(status: u16, body: &[u8], current: &str) -> Result<UpdateStatus, UploadError> {
    match status {
        200 => {}
        404 => return Ok(UpdateStatus::NoReleases),
        403 | 429 => {
            return Err(UploadError::Permanent(
                "GitHub is limiting requests right now. Try again later.".to_owned(),
            ))
        }
        other => return Err(UploadError::from_status(other)),
    }
    let json: serde_json::Value = serde_json::from_slice(body)
        .map_err(|_| UploadError::Permanent("GitHub sent an unexpected reply.".to_owned()))?;
    let tag = json["tag_name"].as_str().unwrap_or_default();
    let url = json["html_url"].as_str().unwrap_or_default();
    if !url.starts_with("https://") {
        return Err(UploadError::Permanent(
            "GitHub sent an unexpected reply.".to_owned(),
        ));
    }
    Ok(if is_newer(tag, current) {
        UpdateStatus::Available {
            tag: tag.to_owned(),
            url: url.to_owned(),
            installer: installer(tag, &json["assets"]),
        }
    } else {
        UpdateStatus::UpToDate
    })
}

fn installer(tag: &str, assets: &serde_json::Value) -> Option<Installer> {
    let version = tag.strip_prefix('v')?;
    parse(version)?;
    let name = format!("Snapline_{version}_x64-setup.exe");
    let asset = assets
        .as_array()?
        .iter()
        .find(|asset| asset["name"].as_str() == Some(name.as_str()))?;
    let url = asset["browser_download_url"].as_str()?;
    if url != format!("{DOWNLOAD_PREFIX}{tag}/{name}") {
        return None;
    }
    let size = asset["size"].as_u64()?;
    if size == 0 || size > MAX_INSTALLER_BYTES {
        return None;
    }
    let sha256 = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(Installer {
        url: url.to_owned(),
        size,
        sha256: sha256.to_ascii_lowercase(),
        name,
    })
}

pub fn download(installer: &Installer, folder: &Path) -> Result<PathBuf, UploadError> {
    let client = HttpClient::for_large_download(ProxySetting::System)?;
    download_with(&client, installer, folder)
}

fn download_with(
    client: &HttpClient,
    installer: &Installer,
    folder: &Path,
) -> Result<PathBuf, UploadError> {
    let _ = fs::remove_dir_all(folder);
    fs::create_dir_all(folder).map_err(|error| UploadError::from_io(&error))?;
    let path = folder.join(&installer.name);
    let result = fetch(client, installer, &path);
    if result.is_err() {
        let _ = fs::remove_file(&path);
    }
    result.map(|()| path)
}

fn fetch(client: &HttpClient, installer: &Installer, path: &Path) -> Result<(), UploadError> {
    let mut file = File::create_new(path).map_err(|error| UploadError::from_io(&error))?;
    client.download(&installer.url, installer.size, &mut file)?;
    file.flush().map_err(|error| UploadError::from_io(&error))?;
    drop(file);
    let mut file = File::open(path).map_err(|error| UploadError::from_io(&error))?;
    let mut hash = Sha256::new();
    let mut chunk = vec![0; 64 * 1024];
    let mut length = 0;
    loop {
        let read =
            io::Read::read(&mut file, &mut chunk).map_err(|error| UploadError::from_io(&error))?;
        if read == 0 {
            break;
        }
        hash.update(&chunk[..read]);
        length += read as u64;
    }
    let found: String = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if length != installer.size || found != installer.sha256 {
        return Err(UploadError::Permanent(
            "The download did not match the release.".to_owned(),
        ));
    }
    Ok(())
}

fn parse(version: &str) -> Option<Vec<u64>> {
    let core = version.trim().trim_start_matches(['v', 'V']);
    let core = core.split(['-', '+']).next()?;
    let parts: Option<Vec<u64>> = core.split('.').map(|part| part.parse().ok()).collect();
    parts.filter(|parts| !parts.is_empty())
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    let (Some(mut latest), Some(mut current)) = (parse(latest), parse(current)) else {
        return false;
    };
    let len = latest.len().max(current.len());
    latest.resize(len, 0);
    current.resize(len, 0);
    latest > current
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_tags_are_detected_with_or_without_a_patch_part() {
        assert!(is_newer("v0.12", "0.11.0"));
        assert!(is_newer("v0.11", "0.1.0"));
        assert!(is_newer("v1.0.0", "0.99.0"));
        assert!(!is_newer("v0.11", "0.11.0"));
        assert!(!is_newer("v0.10", "0.11.0"));
        assert!(!is_newer("nightly", "0.11.0"));
    }

    #[test]
    fn a_reply_with_a_newer_tag_offers_the_release_page() {
        let body = br#"{"tag_name":"v0.12","html_url":"https://github.com/aaronburt/snapline/releases/tag/v0.12"}"#;
        assert_eq!(
            interpret(200, body, "0.11.0").unwrap(),
            UpdateStatus::Available {
                tag: "v0.12".to_owned(),
                url: "https://github.com/aaronburt/snapline/releases/tag/v0.12".to_owned(),
                installer: None,
            }
        );
        assert_eq!(
            interpret(200, body, "0.12.0").unwrap(),
            UpdateStatus::UpToDate
        );
    }

    const HELLO_SHA256: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    fn assets(url: &str, digest: &str) -> serde_json::Value {
        serde_json::json!([{
            "name": "Snapline_0.12_x64-setup.exe",
            "browser_download_url": url,
            "size": 5,
            "digest": digest,
        }])
    }

    #[test]
    fn the_installer_is_taken_only_from_this_repository_with_a_digest() {
        let good = format!("{DOWNLOAD_PREFIX}v0.12/Snapline_0.12_x64-setup.exe");
        let digest = format!("sha256:{HELLO_SHA256}");
        assert_eq!(
            installer("v0.12", &assets(&good, &digest)).unwrap().url,
            good
        );
        assert!(installer("v0.12", &assets("https://example.com/x.exe", &digest)).is_none());
        assert!(installer("v0.12", &assets(&good, "")).is_none());
        assert!(installer("v0.12", &assets(&good, "sha256:abc")).is_none());
        assert!(installer("v0.13", &assets(&good, &digest)).is_none());
    }

    #[test]
    fn a_download_is_kept_only_when_it_matches_the_release() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}/setup.exe", server.server_addr());
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let _ = request.respond(tiny_http::Response::from_string("hello"));
            }
        });
        let client = HttpClient::new(HttpTimeout::ThirtySeconds, ProxySetting::None).unwrap();
        let folder = tempfile::tempdir().unwrap();
        let mut wanted = Installer {
            name: "setup.exe".to_owned(),
            url,
            size: 5,
            sha256: HELLO_SHA256.to_owned(),
        };
        let path = download_with(&client, &wanted, folder.path()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"hello");
        wanted.sha256 = "0".repeat(64);
        assert!(download_with(&client, &wanted, folder.path()).is_err());
        assert!(!path.exists());
        wanted.sha256 = HELLO_SHA256.to_owned();
        wanted.size = 4;
        assert!(download_with(&client, &wanted, folder.path()).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn missing_releases_rate_limits_and_bad_replies_are_reported() {
        assert_eq!(
            interpret(404, b"", "0.11.0").unwrap(),
            UpdateStatus::NoReleases
        );
        assert!(interpret(403, b"", "0.11.0").is_err());
        assert!(interpret(200, b"not json", "0.11.0").is_err());
        assert!(interpret(
            200,
            br#"{"tag_name":"v9","html_url":"javascript:x"}"#,
            "0.1.0"
        )
        .is_err());
        assert!(interpret(500, b"", "0.11.0").is_err());
    }
}
