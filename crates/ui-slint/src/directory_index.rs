use std::cell::RefCell;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use slint::ComponentHandle;

use crate::backend::{spawn_bg, Backend};
use crate::{SnaplineWindow, ToolsState};

const MOST_ENTRIES: usize = 50_000;
const DEEPEST: usize = 64;
const PREVIEW_LINES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    name: String,
    size: u64,
    children: Option<Vec<Entry>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Text,
    Html,
    Json,
}

struct Index {
    folder: PathBuf,
    root: Entry,
}

pub(crate) fn wire(app: &SnaplineWindow, backend: Rc<Backend>) {
    let state = app.global::<ToolsState>();
    let current: Rc<RefCell<Option<Rc<Index>>>> = Rc::default();
    let pending: std::sync::Arc<std::sync::Mutex<Option<Index>>> = std::sync::Arc::default();

    let (b, w) = (backend.clone(), app.as_weak());
    let slot = pending.clone();
    state.on_index_choose(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        if state.get_index_busy() {
            return;
        }
        state.set_index_busy(true);
        let w2 = w.clone();
        let slot = slot.clone();
        spawn_bg(
            &b,
            move |bg| -> Result<bool> {
                let Some(folder) = bg.host().browse_folder(None) else {
                    return Ok(false);
                };
                let index = read(Path::new(&folder))?;
                if let Ok(mut slot) = slot.lock() {
                    *slot = Some(index);
                }
                Ok(true)
            },
            move |_, result| {
                let Some(app) = w2.upgrade() else {
                    return;
                };
                let state = app.global::<ToolsState>();
                state.set_index_busy(false);
                match result {
                    Ok(true) => state.invoke_index_ready(),
                    Ok(false) => {}
                    Err(error) => state.set_index_error(format!("{error:#}").into()),
                }
            },
        );
    });

    let (held, w) = (current.clone(), app.as_weak());
    state.on_index_ready(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let Some(index) = pending.lock().ok().and_then(|mut slot| slot.take()) else {
            return;
        };
        *held.borrow_mut() = Some(Rc::new(index));
        let state = app.global::<ToolsState>();
        state.set_index_error("".into());
        state.set_index_notice("".into());
        show(&state, &held);
    });

    let (held, w) = (current.clone(), app.as_weak());
    state.on_index_format_picked(move |_| {
        if let Some(app) = w.upgrade() {
            show(&app.global::<ToolsState>(), &held);
        }
    });

    let (held, b, w) = (current.clone(), backend.clone(), app.as_weak());
    state.on_index_copy(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        let Some(index) = held.borrow().clone() else {
            return;
        };
        let text = render(&index.root, format(&state));
        match b.host().copy_text(&text) {
            Ok(()) => state.set_index_notice("Copied to clipboard.".into()),
            Err(error) => state.set_index_error(error.into()),
        }
    });

    let w = app.as_weak();
    state.on_index_save(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        let Some(index) = current.borrow().clone() else {
            return;
        };
        match save(&index, format(&state)) {
            Ok(path) => state.set_index_notice(format!("Saved {}.", path.display()).into()),
            Err(error) => state.set_index_error(format!("{error:#}").into()),
        }
    });
}

fn format(state: &ToolsState) -> Format {
    match state.get_index_format().as_str() {
        "HTML" => Format::Html,
        "JSON" => Format::Json,
        _ => Format::Text,
    }
}

fn show(state: &ToolsState, held: &RefCell<Option<Rc<Index>>>) {
    let Some(index) = held.borrow().clone() else {
        return;
    };
    let text = render(&index.root, format(state));
    let total = text.lines().count();
    let mut preview: Vec<&str> = text.lines().take(PREVIEW_LINES).collect();
    if total > PREVIEW_LINES {
        preview.push("…");
    }
    state.set_index_folder(index.folder.display().to_string().into());
    state.set_index_preview(preview.join("\n").into());
}

fn read(folder: &Path) -> Result<Index> {
    let name = folder.file_name().map_or_else(
        || folder.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let mut seen = 0;
    let children = list(folder, 0, &mut seen)?;
    Ok(Index {
        folder: folder.to_path_buf(),
        root: branch(name, children),
    })
}

fn branch(name: String, children: Vec<Entry>) -> Entry {
    Entry {
        name,
        size: children.iter().map(|child| child.size).sum(),
        children: Some(children),
    }
}

fn list(folder: &Path, depth: usize, seen: &mut usize) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    let found = match std::fs::read_dir(folder) {
        Ok(found) => found,
        Err(error) if depth > 0 => {
            tracing::warn!(%error, "a folder could not be listed");
            return Ok(entries);
        }
        Err(error) => return Err(error).context("The folder could not be read."),
    };
    for item in found.flatten() {
        *seen += 1;
        if *seen > MOST_ENTRIES {
            bail!("The folder holds more than {MOST_ENTRIES} items. Choose a smaller one.");
        }
        let Ok(kind) = item.file_type() else {
            continue;
        };
        let name = item.file_name().to_string_lossy().into_owned();
        if kind.is_dir() && depth < DEEPEST {
            entries.push(branch(name, list(&item.path(), depth + 1, seen)?));
        } else {
            let size = item.metadata().map_or(0, |metadata| metadata.len());
            entries.push(Entry {
                name,
                size,
                children: None,
            });
        }
    }
    entries.sort_by_key(|entry| (entry.children.is_none(), entry.name.to_lowercase()));
    Ok(entries)
}

fn render(root: &Entry, format: Format) -> String {
    match format {
        Format::Text => {
            let mut out = String::new();
            text(root, 0, &mut out);
            out
        }
        Format::Html => {
            let mut out = format!(
                "<!DOCTYPE html>\n<meta charset=\"utf-8\">\n<title>{}</title>\n<ul>\n",
                escape(&root.name)
            );
            html(root, &mut out);
            out.push_str("</ul>\n");
            out
        }
        Format::Json => format!("{:#}", value(root)),
    }
}

fn size_label(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut size = bytes as f64 / 1024.0;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

fn text(entry: &Entry, depth: usize, out: &mut String) {
    let slash = if entry.children.is_some() { "/" } else { "" };
    let _ = writeln!(
        out,
        "{}{}{slash} ({})",
        "  ".repeat(depth),
        entry.name,
        size_label(entry.size)
    );
    for child in entry.children.iter().flatten() {
        text(child, depth + 1, out);
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn html(entry: &Entry, out: &mut String) {
    let _ = write!(
        out,
        "<li>{} ({})",
        escape(&entry.name),
        size_label(entry.size)
    );
    if let Some(children) = &entry.children {
        out.push_str("\n<ul>\n");
        for child in children {
            html(child, out);
        }
        out.push_str("</ul>\n");
    }
    out.push_str("</li>\n");
}

fn value(entry: &Entry) -> Value {
    match &entry.children {
        Some(children) => json!({
            "name": entry.name,
            "size": entry.size,
            "children": children.iter().map(value).collect::<Vec<_>>(),
        }),
        None => json!({ "name": entry.name, "size": entry.size }),
    }
}

fn save(index: &Index, format: Format) -> Result<PathBuf> {
    let extension = match format {
        Format::Text => "txt",
        Format::Html => "html",
        Format::Json => "json",
    };
    for attempt in 1..1000 {
        let number = if attempt == 1 {
            String::new()
        } else {
            format!("_{attempt}")
        };
        let target = index.folder.join(format!("index{number}.{extension}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(mut file) => {
                file.write_all(render(&index.root, format).as_bytes())
                    .context("The index could not be written.")?;
                return Ok(target);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error).context("The index could not be created."),
        }
    }
    bail!("There are too many index files in that folder already.")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn folders_come_first_and_sizes_add_up() {
        let folder = std::env::temp_dir().join(format!("snapline-index-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("a & b.txt"), "12345").unwrap();
        std::fs::write(folder.join("sub").join("c.txt"), "123").unwrap();

        let index = read(&folder).unwrap();
        let listing = render(&index.root, Format::Text);
        let lines: Vec<&str> = listing.lines().collect();
        assert!(lines[0].ends_with("/ (8 B)"));
        assert_eq!(lines[1], "  sub/ (3 B)");
        assert_eq!(lines[3], "  a & b.txt (5 B)");
        assert!(render(&index.root, Format::Html).contains("a &amp; b.txt"));
        assert!(render(&index.root, Format::Json).contains("\"size\": 8"));

        let first = save(&index, Format::Text).unwrap();
        let second = save(&index, Format::Text).unwrap();
        assert_ne!(first, second);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn sizes_are_shortened() {
        assert_eq!(size_label(1023), "1023 B");
        assert_eq!(size_label(1536), "1.5 KB");
    }
}
