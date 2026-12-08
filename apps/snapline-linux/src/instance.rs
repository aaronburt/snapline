use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

pub enum Outcome {
    First(Guard),
    HandedOff,
}

pub struct Guard {
    path: PathBuf,
    listener: Option<UnixListener>,
}

impl Guard {
    pub fn serve(&mut self, handler: impl Fn(Vec<String>) + Send + 'static) {
        let Some(listener) = self.listener.take() else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("snapline-instance".to_owned())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    handler(read_arguments(stream));
                }
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "second instances cannot be received");
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn socket_path() -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(std::env::temp_dir);
    runtime.join("snapline.sock")
}

pub fn acquire(arguments: &[String]) -> Outcome {
    acquire_at(&socket_path(), arguments)
}

fn acquire_at(path: &Path, arguments: &[String]) -> Outcome {
    if send(path, arguments) {
        return Outcome::HandedOff;
    }
    let _ = std::fs::remove_file(path);
    match UnixListener::bind(path) {
        Ok(listener) => Outcome::First(Guard {
            path: path.to_owned(),
            listener: Some(listener),
        }),
        Err(error) => {
            tracing::warn!(%error, "the single-instance socket could not be created");
            Outcome::First(Guard {
                path: path.to_owned(),
                listener: None,
            })
        }
    }
}

fn send(path: &Path, arguments: &[String]) -> bool {
    let Ok(mut stream) = UnixStream::connect(path) else {
        return false;
    };
    let mut message = String::new();
    for argument in arguments {
        message.push_str(&argument.replace('\n', " "));
        message.push('\n');
    }
    stream.write_all(message.as_bytes()).is_ok()
}

fn read_arguments(stream: UnixStream) -> Vec<String> {
    BufReader::new(stream)
        .lines()
        .map_while(Result::ok)
        .take(64)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_second_instance_hands_its_arguments_to_the_first() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("snapline.sock");
        let Outcome::First(mut first) = acquire_at(&path, &[]) else {
            panic!("the first instance should win");
        };
        let (sender, receiver) = mpsc::channel();
        first.serve(move |arguments| {
            let _ = sender.send(arguments);
        });
        let arguments = vec!["--action".to_owned(), "capture_screen".to_owned()];
        assert!(matches!(acquire_at(&path, &arguments), Outcome::HandedOff));
        let received = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(received, arguments);
    }

    #[test]
    fn a_stale_socket_file_does_not_block_startup() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("snapline.sock");
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        assert!(matches!(acquire_at(&path, &[]), Outcome::First(_)));
    }
}
