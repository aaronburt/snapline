use std::fs::File;
use std::path::{Path, PathBuf};

use snapline_upload::http::HttpClient;

use crate::destinations::{http_timeout, proxy_setting};
use crate::{ServiceError, Services};

const LIMIT: u64 = 512 * 1024 * 1024;
const LONGEST_NAME: usize = 100;

pub fn download(services: &Services, url: &str) -> Result<PathBuf, ServiceError> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return Err(ServiceError::Invalid(
            "Enter a link that starts with http:// or https://.".to_owned(),
        ));
    }
    let settings = services.settings_snapshot()?;
    let client = HttpClient::new(
        http_timeout(settings.uploads.timeout),
        proxy_setting(&settings),
    )
    .map_err(|error| ServiceError::Invalid(error.to_string()))?;
    let folder = crate::text_file::save_folder(services)?;
    let save_failed = |_| {
        ServiceError::Io(format!(
            "The download could not be saved in {}.",
            folder.display()
        ))
    };
    std::fs::create_dir_all(&folder).map_err(save_failed)?;
    let (path, mut file) = create_unused(&folder, &file_name(url)).map_err(save_failed)?;
    if let Err(error) = client.download(url, LIMIT, &mut file) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(ServiceError::Invalid(format!(
            "The link could not be downloaded. {error}"
        )));
    }
    Ok(path)
}

fn file_name(url: &str) -> String {
    let without_query = url.split(['?', '#']).next().unwrap_or_default();
    let path = without_query
        .split_once("://")
        .and_then(|(_, rest)| rest.split_once('/'))
        .map_or("", |(_, path)| path);
    let last = path.rsplit('/').next().unwrap_or_default();
    let cleaned: String = last
        .chars()
        .map(|character| match character {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            other if other.is_control() => '_',
            other => other,
        })
        .collect();
    let cleaned = cleaned.trim_matches(['.', ' ']);
    let skip = cleaned.chars().count().saturating_sub(LONGEST_NAME);
    let name: String = cleaned.chars().skip(skip).collect();
    if name.is_empty() {
        "download".to_owned()
    } else {
        format!("url_{name}")
    }
}

fn create_unused(folder: &Path, name: &str) -> std::io::Result<(PathBuf, File)> {
    let mut path = folder.join(name);
    for number in 2..1000 {
        match File::create_new(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                path = folder.join(format!("{number}_{name}"));
            }
            result => return result.map(|file| (path, file)),
        }
    }
    File::create_new(&path).map(|file| (path, file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_name_comes_from_the_last_part_of_the_path() {
        assert_eq!(file_name("https://a.test/x/cat.png?size=2"), "url_cat.png");
        assert_eq!(
            file_name("https://a.test/x/a%20b:c*.txt"),
            "url_a%20b_c_.txt"
        );
        assert_eq!(file_name("https://a.test"), "download");
        assert_eq!(file_name("https://a.test/dir/"), "download");
        assert_eq!(file_name("https://a.test/.."), "download");
    }

    #[test]
    fn an_existing_file_is_never_overwritten() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let (first, _) = create_unused(directory.path(), "a.png").expect("first");
        let (second, _) = create_unused(directory.path(), "a.png").expect("second");
        assert_ne!(first, second);
    }

    #[test]
    fn only_web_links_are_downloaded() {
        let result = download(&Services::new(), "file:///etc/passwd");
        assert!(matches!(result, Err(ServiceError::Invalid(_))));
    }
}
