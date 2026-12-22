use std::sync::Arc;

use crate::custom::CustomUploader;
use crate::error::UploadError;
use crate::http::{encode_form_component, HttpTransport, Request};
use crate::queue::{DeletionLink, SecretStore, UploadControl, UploadFile, Uploaded, Uploader};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortener {
    IsGd,
    VGd,
    TinyUrl,
}

impl Shortener {
    pub const ALL: [Self; 3] = [Self::IsGd, Self::VGd, Self::TinyUrl];

    pub const fn id(self) -> &'static str {
        match self {
            Self::IsGd => "is_gd",
            Self::VGd => "v_gd",
            Self::TinyUrl => "tinyurl",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::IsGd => "is.gd",
            Self::VGd => "v.gd",
            Self::TinyUrl => "TinyURL",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|shortener| shortener.id() == id)
    }

    fn request(self, link: &str) -> Request {
        match self {
            Self::IsGd => Request::post("https://is.gd/create.php")
                .form(&[("format", "simple"), ("url", link)]),
            Self::VGd => Request::post("https://v.gd/create.php")
                .form(&[("format", "simple"), ("url", link)]),
            Self::TinyUrl => Request::get(format!(
                "https://tinyurl.com/api-create.php?url={}",
                encode_form_component(link)
            )),
        }
    }

    pub fn shorten(self, transport: &dyn HttpTransport, link: &str) -> Result<String, UploadError> {
        let reply = transport.send(self.request(link))?.text()?;
        short_link(&reply)
    }
}

pub trait Shorten: Send + Sync {
    fn shorten_link(&self, link: &str, secrets: &dyn SecretStore) -> Result<String, UploadError>;
}

pub struct Service {
    shortener: Shortener,
    transport: Arc<dyn HttpTransport>,
}

impl Service {
    pub fn new(shortener: Shortener, transport: Arc<dyn HttpTransport>) -> Self {
        Self {
            shortener,
            transport,
        }
    }
}

impl Shorten for Service {
    fn shorten_link(&self, link: &str, _secrets: &dyn SecretStore) -> Result<String, UploadError> {
        self.shortener.shorten(self.transport.as_ref(), link)
    }
}

impl Shorten for CustomUploader {
    fn shorten_link(&self, link: &str, secrets: &dyn SecretStore) -> Result<String, UploadError> {
        short_link(&self.run_input(link, secrets)?.link)
    }
}

pub const TEST_LINK: &str = "https://github.com/aaronburt/snapline";

pub struct ShortenerTest(pub CustomUploader);

impl Uploader for ShortenerTest {
    fn upload(
        &self,
        _file: &UploadFile,
        secrets: &dyn SecretStore,
    ) -> Result<Uploaded, UploadError> {
        self.0.shorten_link(TEST_LINK, secrets).map(Uploaded::new)
    }

    fn delete(&self, link: &DeletionLink, secrets: &dyn SecretStore) -> Result<(), UploadError> {
        self.0.delete(link, secrets)
    }
}

fn short_link(reply: &str) -> Result<String, UploadError> {
    let short = reply.trim();
    if is_web_link(short) && !short.contains(char::is_whitespace) {
        Ok(short.to_owned())
    } else {
        Err(UploadError::permanent(
            "The link shortener did not return a link.",
        ))
    }
}

fn is_web_link(link: &str) -> bool {
    link.starts_with("https://") || link.starts_with("http://")
}

pub struct ShorteningUploader {
    inner: Arc<dyn Uploader>,
    shortener: Box<dyn Shorten>,
    on_failure: Box<dyn Fn(UploadError) + Send + Sync>,
}

impl ShorteningUploader {
    pub fn new(
        inner: Arc<dyn Uploader>,
        shortener: Box<dyn Shorten>,
        on_failure: impl Fn(UploadError) + Send + Sync + 'static,
    ) -> Self {
        Self {
            inner,
            shortener,
            on_failure: Box::new(on_failure),
        }
    }

    fn shortened(&self, mut uploaded: Uploaded, secrets: &dyn SecretStore) -> Uploaded {
        if is_web_link(&uploaded.link) {
            match self.shortener.shorten_link(&uploaded.link, secrets) {
                Ok(short) => uploaded.link = short,
                Err(error) => (self.on_failure)(error),
            }
        }
        uploaded
    }
}

impl Uploader for ShorteningUploader {
    fn upload(
        &self,
        file: &UploadFile,
        secrets: &dyn SecretStore,
    ) -> Result<Uploaded, UploadError> {
        self.inner
            .upload(file, secrets)
            .map(|uploaded| self.shortened(uploaded, secrets))
    }

    fn supports_in_flight_cancel(&self) -> bool {
        self.inner.supports_in_flight_cancel()
    }

    fn idempotent(&self) -> bool {
        self.inner.idempotent()
    }

    fn reports_progress(&self) -> bool {
        self.inner.reports_progress()
    }

    fn upload_controlled(
        &self,
        file: &UploadFile,
        secrets: &dyn SecretStore,
        control: &dyn UploadControl,
    ) -> Result<Uploaded, UploadError> {
        self.inner
            .upload_controlled(file, secrets, control)
            .map(|uploaded| self.shortened(uploaded, secrets))
    }

    fn delete(&self, link: &DeletionLink, secrets: &dyn SecretStore) -> Result<(), UploadError> {
        self.inner.delete(link, secrets)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use super::*;
    use crate::http::Response;

    struct Reply {
        status: u16,
        body: &'static str,
        sent: Mutex<Vec<Request>>,
    }

    impl Reply {
        fn new(status: u16, body: &'static str) -> Arc<Self> {
            Arc::new(Self {
                status,
                body,
                sent: Mutex::new(Vec::new()),
            })
        }
    }

    impl HttpTransport for Reply {
        fn execute(&self, request: Request) -> Result<Response, UploadError> {
            self.sent.lock().unwrap().push(request);
            Ok(Response::new(self.status, self.body.as_bytes().to_vec()))
        }
    }

    struct Fixed(&'static str);

    impl Uploader for Fixed {
        fn upload(
            &self,
            _file: &UploadFile,
            _secrets: &dyn SecretStore,
        ) -> Result<Uploaded, UploadError> {
            Ok(Uploaded::new(self.0))
        }

        fn delete(
            &self,
            _link: &DeletionLink,
            _secrets: &dyn SecretStore,
        ) -> Result<(), UploadError> {
            Ok(())
        }
    }

    struct NoSecrets;

    impl SecretStore for NoSecrets {
        fn get(
            &self,
            _dest_id: &str,
            _field: &str,
        ) -> Result<Option<Vec<u8>>, crate::queue::SecretError> {
            Ok(None)
        }
    }

    fn run(link: &'static str, transport: Arc<Reply>) -> (String, usize) {
        let failures = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&failures);
        let uploader = ShorteningUploader::new(
            Arc::new(Fixed(link)),
            Box::new(Service::new(Shortener::IsGd, transport)),
            move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
            },
        );
        let file = UploadFile::new("a.png", "a.png", "image/png", vec![1]);
        let uploaded = uploader.upload(&file, &NoSecrets).unwrap();
        (uploaded.link, failures.load(Ordering::SeqCst))
    }

    #[test]
    fn replaces_the_link_and_encodes_it_in_the_request() {
        let transport = Reply::new(200, "https://is.gd/abc\n");
        let result = run("https://example.test/a?b=1&c=2", Arc::clone(&transport));
        assert_eq!(result, ("https://is.gd/abc".to_owned(), 0));
        let sent = transport.sent.lock().unwrap();
        let body = String::from_utf8(sent[0].body_bytes().to_vec()).unwrap();
        assert!(body.contains("format=simple"));
        assert!(body.contains("%3Fb%3D1%26c%3D2"));
    }

    #[test]
    fn tinyurl_takes_the_link_in_the_query() {
        let request = Shortener::TinyUrl.request("https://example.test/a?b=1&c=2");
        assert_eq!(
            request.url(),
            "https://tinyurl.com/api-create.php?url=https%3A%2F%2Fexample.test%2Fa%3Fb%3D1%26c%3D2"
        );
    }

    #[test]
    fn keeps_the_long_link_when_the_service_fails() {
        for transport in [
            Reply::new(502, "Error: rate limit exceeded"),
            Reply::new(200, "Error: please try again"),
        ] {
            let result = run("https://example.test/a", transport);
            assert_eq!(result, ("https://example.test/a".to_owned(), 1));
        }
    }

    #[test]
    fn leaves_links_that_are_not_web_links_alone() {
        let transport = Reply::new(200, "https://is.gd/abc");
        let result = run("sftp://host/a", Arc::clone(&transport));
        assert_eq!(result, ("sftp://host/a".to_owned(), 0));
        assert!(transport.sent.lock().unwrap().is_empty());
    }

    #[test]
    fn ids_round_trip() {
        for shortener in Shortener::ALL {
            assert_eq!(Shortener::from_id(shortener.id()), Some(shortener));
        }
        assert_eq!(Shortener::from_id("none"), None);
    }
}
