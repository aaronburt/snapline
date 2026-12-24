use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use snapline_core::annotate::{Annotation, Project, Shape};
use snapline_core::image::{Image, ImageFormat};
use snapline_core::ports::ImageCodec;
use snapline_store::io::write_atomic;

const VERSION: u32 = 1;
const DOCUMENT: &str = "project.json";
const BASE: &str = "base.png";
const MAX_SCALE: f32 = 8.0;

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    file_hash: u64,
    width: u32,
    height: u32,
    scale: f32,
    rendered: u64,
    annotations: Vec<Annotation>,
}

pub fn file_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

pub fn directory(root: &Path, operation_id: &str) -> Option<PathBuf> {
    let safe = !operation_id.is_empty()
        && operation_id
            .chars()
            .all(|value| value.is_ascii_alphanumeric() || value == '-');
    safe.then(|| root.join(operation_id))
}

pub fn exists(root: &Path, operation_id: &str) -> bool {
    directory(root, operation_id).is_some_and(|folder| folder.join(DOCUMENT).is_file())
}

pub fn remove(root: &Path, operation_id: &str) -> io::Result<()> {
    let Some(folder) = directory(root, operation_id) else {
        return Ok(());
    };
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

pub fn save(
    root: &Path,
    operation_id: &str,
    project: &Project,
    file_hash: u64,
    codec: &dyn ImageCodec,
) -> io::Result<()> {
    remove(root, operation_id)?;
    let folder = directory(root, operation_id)
        .ok_or_else(|| io::Error::other("the capture identifier is not usable"))?;
    let written = write(&folder, project, file_hash, codec);
    if written.is_err() {
        let _ = fs::remove_dir_all(&folder);
    }
    written
}

fn write(
    folder: &Path,
    project: &Project,
    file_hash: u64,
    codec: &dyn ImageCodec,
) -> io::Result<()> {
    let encode = |image: &Image| {
        codec
            .encode(image, ImageFormat::Png, 100)
            .map_err(|error| io::Error::other(error.to_string()))
    };
    write_atomic(&folder.join(BASE), &encode(&project.base)?)?;
    let mut annotations = Vec::with_capacity(project.annotations.len());
    for item in &project.annotations {
        let mut item = item.clone();
        if let Shape::Picture { image, .. } = &mut item.shape {
            write_atomic(&folder.join(picture_name(item.id.0)), &encode(image)?)?;
            *image = Arc::new(placeholder()?);
        }
        annotations.push(item);
    }
    let stored = Stored {
        version: VERSION,
        file_hash,
        width: project.base.width(),
        height: project.base.height(),
        scale: project.scale,
        rendered: project.rendered,
        annotations,
    };
    let bytes = serde_json::to_vec(&stored).map_err(io::Error::other)?;
    write_atomic(&folder.join(DOCUMENT), &bytes)
}

pub fn load(
    root: &Path,
    operation_id: &str,
    file: &Path,
    codec: &dyn ImageCodec,
) -> Option<Project> {
    let folder = directory(root, operation_id)?;
    let bytes = fs::read(folder.join(DOCUMENT)).ok()?;
    let stored: Stored = serde_json::from_slice(&bytes).ok()?;
    let usable = stored.version == VERSION
        && stored.scale.is_finite()
        && stored.scale > 0.0
        && stored.scale <= MAX_SCALE
        && file_hash(&fs::read(file).ok()?) == stored.file_hash;
    if !usable {
        return None;
    }
    let decode = |name: String| codec.decode(&fs::read(folder.join(name)).ok()?).ok();
    let base = decode(BASE.to_owned())?;
    if base.width() != stored.width || base.height() != stored.height {
        return None;
    }
    let mut annotations = stored.annotations;
    for item in &mut annotations {
        if let Shape::Picture { image, .. } = &mut item.shape {
            *image = Arc::new(decode(picture_name(item.id.0))?);
        }
    }
    Some(Project {
        base: Arc::new(base),
        annotations,
        scale: stored.scale,
        rendered: stored.rendered,
    })
}

fn picture_name(id: u64) -> String {
    format!("picture-{id}.png")
}

fn placeholder() -> io::Result<Image> {
    Image::bgra(1, 1).map_err(|error| io::Error::other(error.to_string()))
}

#[cfg(test)]
mod tests {
    use snapline_core::annotate::{Shape, ShapeId};
    use snapline_core::geometry::{Px, Rect};
    use snapline_core::ports::CodecError;
    use tempfile::TempDir;

    use super::*;

    struct RawCodec;

    impl ImageCodec for RawCodec {
        fn encode(
            &self,
            image: &Image,
            _format: ImageFormat,
            _quality: u8,
        ) -> Result<Vec<u8>, CodecError> {
            serde_json::to_vec(image).map_err(|error| CodecError::Encode(error.to_string()))
        }

        fn decode(&self, bytes: &[u8]) -> Result<Image, CodecError> {
            serde_json::from_slice(bytes).map_err(|error| CodecError::Decode(error.to_string()))
        }
    }

    #[test]
    fn a_project_survives_a_round_trip_until_its_file_changes() {
        let directory = TempDir::new().expect("temp dir");
        let file = directory.path().join("shot.png");
        fs::write(&file, b"saved").expect("file");
        let mut project = Project::plain(Image::bgra(6, 4).expect("image"));
        project.annotations.push(Annotation::new(
            ShapeId(3),
            Shape::picture(
                Rect::new(Px(1), Px(1), Px(2), Px(2)),
                Arc::new(Image::bgra(2, 2).expect("picture")),
            ),
        ));
        let root = directory.path().join("projects");
        save(&root, "a-1", &project, file_hash(b"saved"), &RawCodec).expect("save");

        assert_eq!(load(&root, "a-1", &file, &RawCodec), Some(project));
        fs::write(&file, b"changed elsewhere").expect("file");
        assert_eq!(load(&root, "a-1", &file, &RawCodec), None);
        remove(&root, "a-1").expect("remove");
        assert!(!exists(&root, "a-1"));
        assert!(directory_is_refused(&root));
    }

    fn directory_is_refused(root: &Path) -> bool {
        directory(root, "..").is_none() && directory(root, "").is_none()
    }
}
