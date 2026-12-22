use std::fs::File;
use std::path::Path;
use std::rc::Rc;

use anyhow::Context;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use snapline_core::hash::{hash_reader, matching, normalise, FileHash};

use crate::backend::{spawn_bg, Backend};
use crate::{HashRow, SnaplineWindow, ToolsState};

struct Picked {
    path: String,
    hashes: Vec<FileHash>,
}

pub(crate) fn wire(app: &SnaplineWindow, backend: Rc<Backend>) {
    let state = app.global::<ToolsState>();

    let (b, w) = (backend.clone(), app.as_weak());
    state.on_hash_pick_file(move || {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        if state.get_hash_busy() {
            return;
        }
        state.set_hash_busy(true);
        state.set_hash_error("".into());
        state.set_hash_notice("".into());
        let w2 = w.clone();
        spawn_bg(
            &b,
            |bg| pick_and_hash(&bg),
            move |_, result| {
                let Some(app) = w2.upgrade() else {
                    return;
                };
                let state = app.global::<ToolsState>();
                state.set_hash_busy(false);
                match result {
                    Ok(Some(picked)) => show(&state, &picked),
                    Ok(None) => {}
                    Err(error) => state.set_hash_error(format!("{error:#}").into()),
                }
            },
        );
    });

    let w = app.as_weak();
    state.on_hash_expected_edited(move |_| {
        if let Some(app) = w.upgrade() {
            compare(&app.global::<ToolsState>());
        }
    });

    let w = app.as_weak();
    state.on_hash_copy(move |value| {
        let Some(app) = w.upgrade() else {
            return;
        };
        let state = app.global::<ToolsState>();
        match backend.host().copy_text(value.as_str()) {
            Ok(()) => {
                state.set_hash_error("".into());
                state.set_hash_notice("Copied to clipboard.".into());
            }
            Err(error) => state.set_hash_error(error.into()),
        }
    });
}

fn pick_and_hash(backend: &Backend) -> anyhow::Result<Option<Picked>> {
    let Some(path) = backend
        .host()
        .pick_file("Choose a file to hash")
        .map_err(anyhow::Error::msg)?
    else {
        return Ok(None);
    };
    let hashes = File::open(&path)
        .and_then(hash_reader)
        .context("The file could not be read.")?;
    Ok(Some(Picked { path, hashes }))
}

fn show(state: &ToolsState, picked: &Picked) {
    let label = Path::new(&picked.path).file_name().map_or_else(
        || picked.path.clone(),
        |name| name.to_string_lossy().into_owned(),
    );
    let rows: Vec<HashRow> = picked
        .hashes
        .iter()
        .map(|hash| HashRow {
            name: hash.name.into(),
            value: hash.value.as_str().into(),
            matched: false,
        })
        .collect();
    state.set_hash_file_label(label.into());
    state.set_hash_rows(ModelRc::new(VecModel::from(rows)));
    compare(state);
}

fn compare(state: &ToolsState) {
    let expected = state.get_hash_expected();
    let rows = state.get_hash_rows();
    let hashes: Vec<FileHash> = rows
        .iter()
        .filter_map(|row| {
            name_of(row.name.as_str()).map(|name| FileHash {
                name,
                value: row.value.to_string(),
            })
        })
        .collect();
    let found = matching(&hashes, expected.as_str()).map(|hash| hash.name);
    for index in 0..rows.row_count() {
        if let Some(mut row) = rows.row_data(index) {
            row.matched = found == Some(row.name.as_str());
            rows.set_row_data(index, row);
        }
    }
    let verdict = if normalise(expected.as_str()).is_empty() || hashes.is_empty() {
        String::new()
    } else {
        found.map_or_else(
            || "No match. The file differs from the expected value.".to_owned(),
            |name| format!("Match: the {name} value is the same."),
        )
    };
    state.set_hash_verdict_ok(found.is_some());
    state.set_hash_verdict(verdict.into());
}

fn name_of(name: &str) -> Option<&'static str> {
    ["CRC32", "MD5", "SHA-1", "SHA-256", "SHA-384", "SHA-512"]
        .into_iter()
        .find(|known| *known == name)
}
