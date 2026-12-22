use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{
    ComponentHandle, Image as SlintImage, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    VecModel, Weak,
};
use snapline_core::effects::Preset;
use snapline_core::image::Image;

use crate::backend::Backend;
use crate::effect_fields::{self, EFFECTS};
use crate::{spawn_bg, EffectFieldData, EffectRowData, EffectsState, SnaplineWindow};

#[derive(Default)]
struct Page {
    presets: Vec<Preset>,
    preset: usize,
    effect: Option<usize>,
    sample: Option<Image>,
}

impl Page {
    fn current(&mut self) -> Option<&mut Preset> {
        self.presets.get_mut(self.preset)
    }

    fn unused_name(&self, base: &str) -> String {
        let taken = |name: &str| self.presets.iter().any(|preset| preset.name == name);
        if !taken(base) {
            return base.to_owned();
        }
        (2..)
            .map(|number| format!("{base} {number}"))
            .find(|name| !taken(name))
            .unwrap_or_else(|| base.to_owned())
    }
}

fn strings<'a>(values: impl IntoIterator<Item = &'a str>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        values
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    ))
}

fn sample_image() -> Option<Image> {
    let mut image = Image::bgra(320, 200).ok()?;
    for y in 0..image.height() {
        for x in 0..image.width() {
            let colour = if y < 28 {
                [200, 130, 40, 255]
            } else if (24..150).contains(&x) && (48..64).contains(&y) {
                [70, 60, 60, 255]
            } else if (24..296).contains(&x) && y >= 80 && y < 176 && (y - 80) % 24 < 8 {
                [190, 185, 180, 255]
            } else {
                [250, 248, 246, 255]
            };
            image.set_pixel(x, y, colour).ok()?;
        }
    }
    Some(image)
}

fn to_slint(image: &Image) -> SlintImage {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(image.width(), image.height());
    let pixels = (0..image.height()).filter_map(|y| image.row(y)).flatten();
    for (out, value) in buffer
        .make_mut_bytes()
        .chunks_exact_mut(4)
        .zip(pixels.copied().collect::<Vec<_>>().chunks_exact(4))
    {
        out.copy_from_slice(&[value[2], value[1], value[0], value[3]]);
    }
    SlintImage::from_rgba8(buffer)
}

fn show(weak: &Weak<SnaplineWindow>, backend: &Backend, page: &Page) {
    let Some(app) = weak.upgrade() else {
        return;
    };
    let state = app.global::<EffectsState>();
    let preset = page.presets.get(page.preset);
    let name = preset.map_or("", |preset| preset.name.as_str());
    state.set_presets(strings(page.presets.iter().map(|p| p.name.as_str())));
    state.set_preset(name.into());
    state.set_preset_name(name.into());
    let rows: Vec<EffectRowData> = preset
        .map(|preset| {
            preset
                .effects
                .iter()
                .map(|item| EffectRowData {
                    label: effect_fields::label(&item.effect).into(),
                    enabled: item.enabled,
                })
                .collect()
        })
        .unwrap_or_default();
    state.set_effects(ModelRc::new(VecModel::from(rows)));
    state.set_add_choices(strings(EFFECTS.iter().map(|(_, label)| *label)));
    let selected = page
        .effect
        .and_then(|index| preset?.effects.get(index).map(|item| (index, item)));
    state.set_selected(selected.map_or(-1, |(index, _)| index as i32));
    state.set_selected_label(
        selected
            .map_or("", |(_, item)| effect_fields::label(&item.effect))
            .into(),
    );
    let fields: Vec<EffectFieldData> = selected
        .map(|(_, item)| {
            effect_fields::fields(&item.effect)
                .into_iter()
                .map(|field| EffectFieldData {
                    key: field.key.into(),
                    label: field.label.into(),
                    kind: field.kind.name().into(),
                    checked: field.value == "true",
                    value: field.value.into(),
                    choices: strings(field.choices.iter().copied()),
                })
                .collect()
        })
        .unwrap_or_default();
    state.set_fields(ModelRc::new(VecModel::from(fields)));
    preview(weak, backend, page);
}

fn preview(weak: &Weak<SnaplineWindow>, backend: &Backend, page: &Page) {
    let Some(app) = weak.upgrade() else {
        return;
    };
    let state = app.global::<EffectsState>();
    let Some(sample) = page.sample.clone().or_else(sample_image) else {
        return;
    };
    match page.presets.get(page.preset) {
        Some(preset) => match preset.apply(sample, &backend.effects()) {
            Ok(image) => {
                state.set_preview(to_slint(&image));
                state.set_message("".into());
            }
            Err(error) => state.set_message(error.to_string().into()),
        },
        None => state.set_preview(to_slint(&sample)),
    }
}

fn store(weak: &Weak<SnaplineWindow>, backend: &Backend, page: &Page) {
    if let Err(error) = backend.save_presets(&page.presets) {
        if let Some(app) = weak.upgrade() {
            app.global::<EffectsState>()
                .set_message(error.to_string().into());
        }
    }
}

fn apply_to_file(weak: Weak<SnaplineWindow>, backend: &Backend, preset: Preset) {
    let Some(path) = backend.pick_image() else {
        return;
    };
    spawn_bg(
        backend,
        move |bg| bg.apply_preset_to_file(&preset, &path),
        move |_, result: anyhow::Result<PathBuf>| {
            let message = match result {
                Ok(saved) => format!("Saved {}.", saved.display()),
                Err(error) => error.to_string(),
            };
            if let Some(app) = weak.upgrade() {
                app.global::<EffectsState>().set_message(message.into());
            }
        },
    );
}

fn import_preset(weak: Weak<SnaplineWindow>, backend: &Backend, page: Rc<RefCell<Page>>) {
    let Some(path) = backend.pick_effect_preset() else {
        return;
    };
    let result = backend.import_preset(&path);
    let message = match result {
        Ok((presets, imported)) => {
            let mut page = page.borrow_mut();
            page.preset = presets.len().saturating_sub(1);
            page.presets = presets;
            page.effect = None;
            let name = imported.preset.name;
            if imported.skipped.is_empty() {
                format!("Imported {name}.")
            } else {
                format!(
                    "Imported {name}. Left out: {}.",
                    imported.skipped.join(", ")
                )
            }
        }
        Err(error) => error.to_string(),
    };
    show(&weak, backend, &page.borrow());
    if let Some(app) = weak.upgrade() {
        app.global::<EffectsState>().set_message(message.into());
    }
}

pub fn wire(app: &SnaplineWindow, backend: Rc<Backend>) {
    let page = Rc::new(RefCell::new(Page::default()));
    let weak = app.as_weak();
    let state = app.global::<EffectsState>();
    page.borrow_mut().presets = backend.presets().unwrap_or_default();
    show(&weak, &backend, &page.borrow());

    macro_rules! change {
        ($on:ident, |$page:ident $(, $argument:ident)*| $body:block) => {{
            let (page, backend, weak) = (page.clone(), backend.clone(), weak.clone());
            state.$on(move |$($argument),*| {
                let mut $page = page.borrow_mut();
                if let Ok(presets) = backend.presets() {
                    $page.presets = presets;
                }
                $body
                store(&weak, &backend, &$page);
                show(&weak, &backend, &$page);
            });
        }};
    }

    change!(on_choose_preset, |page, name| {
        page.preset = page
            .presets
            .iter()
            .position(|preset| preset.name == name.as_str())
            .unwrap_or(0);
        page.effect = None;
    });
    change!(on_add_preset, |page| {
        let name = page.unused_name("New preset");
        page.presets.push(Preset {
            name,
            effects: Vec::new(),
        });
        page.preset = page.presets.len() - 1;
        page.effect = None;
    });
    change!(on_duplicate_preset, |page| {
        if let Some(mut copy) = page.current().cloned() {
            copy.name = page.unused_name(&copy.name);
            page.presets.push(copy);
            page.preset = page.presets.len() - 1;
        }
    });
    change!(on_delete_preset, |page| {
        if page.preset < page.presets.len() {
            let index = page.preset;
            page.presets.remove(index);
            page.preset = index.saturating_sub(1);
            page.effect = None;
        }
    });
    change!(on_add_effect, |page, label| {
        if let (Some(effect), Some(preset)) = (effect_fields::create(&label), page.current()) {
            preset.effects.push(effect.into());
            page.effect = Some(preset.effects.len() - 1);
        }
    });
    change!(on_toggle_effect, |page, index, enabled| {
        if let Some(item) = page
            .current()
            .and_then(|preset| preset.effects.get_mut(index as usize))
        {
            item.enabled = enabled;
        }
    });
    change!(on_move_effect, |page, index, by| {
        let from = index as usize;
        let to = from.checked_add_signed(by as isize);
        if let (Some(to), Some(preset)) = (to, page.current()) {
            if from < preset.effects.len() && to < preset.effects.len() {
                preset.effects.swap(from, to);
                page.effect = None;
            }
        }
    });
    change!(on_remove_effect, |page, index| {
        if let Some(preset) = page.current() {
            if (index as usize) < preset.effects.len() {
                preset.effects.remove(index as usize);
                page.effect = None;
            }
        }
    });

    {
        let (page, backend, weak) = (page.clone(), backend.clone(), weak.clone());
        state.on_select_effect(move |index| {
            let mut page = page.borrow_mut();
            page.effect = usize::try_from(index).ok();
            show(&weak, &backend, &page);
        });
    }
    {
        let (page, backend, weak) = (page.clone(), backend.clone(), weak.clone());
        state.on_rename_preset(move |name| {
            let mut page = page.borrow_mut();
            let name = name.trim().to_owned();
            let Some(old) = page.current().map(|preset| preset.name.clone()) else {
                return;
            };
            if name.is_empty() || name == old {
                return;
            }
            let name = page.unused_name(&name);
            match backend.rename_preset(&old, &name) {
                Ok(presets) => page.presets = presets,
                Err(error) => {
                    if let Some(app) = weak.upgrade() {
                        app.global::<EffectsState>()
                            .set_message(error.to_string().into());
                    }
                    return;
                }
            }
            show(&weak, &backend, &page);
        });
    }
    {
        let (page, backend, weak) = (page.clone(), backend.clone(), weak.clone());
        state.on_set_field(move |key, value| {
            let mut page = page.borrow_mut();
            let Some(index) = page.effect else {
                return;
            };
            let Some(item) = page
                .current()
                .and_then(|preset| preset.effects.get_mut(index))
            else {
                return;
            };
            let Some(next) = effect_fields::set(&item.effect, &key, &value) else {
                if let Some(app) = weak.upgrade() {
                    app.global::<EffectsState>()
                        .set_message("That value is not complete or not valid yet.".into());
                }
                return;
            };
            item.effect = next;
            store(&weak, &backend, &page);
            preview(&weak, &backend, &page);
        });
    }
    {
        let (page, backend, weak) = (page.clone(), backend.clone(), weak.clone());
        state.on_browse(move |key| {
            let Some(path) = backend.pick_path(&key) else {
                return;
            };
            let mut page = page.borrow_mut();
            let Some(index) = page.effect else {
                return;
            };
            if let Some(item) = page
                .current()
                .and_then(|preset| preset.effects.get_mut(index))
            {
                if let Some(next) = effect_fields::set(&item.effect, &key, &path.to_string_lossy())
                {
                    item.effect = next;
                    store(&weak, &backend, &page);
                    show(&weak, &backend, &page);
                }
            }
        });
    }
    {
        let (page, backend, weak) = (page.clone(), backend.clone(), weak.clone());
        state.on_choose_sample(move || {
            let Some(path) = backend.pick_image() else {
                return;
            };
            let mut page = page.borrow_mut();
            match backend.sample_from(Path::new(&path)) {
                Ok(image) => page.sample = Some(image),
                Err(error) => {
                    if let Some(app) = weak.upgrade() {
                        app.global::<EffectsState>()
                            .set_message(error.to_string().into());
                    }
                    return;
                }
            }
            preview(&weak, &backend, &page);
        });
    }
    {
        let (page, backend, weak) = (page.clone(), backend.clone(), weak.clone());
        state.on_import_preset(move || {
            import_preset(weak.clone(), &backend, page.clone());
        });
    }
    {
        let (page, backend, weak) = (page.clone(), backend.clone(), weak.clone());
        state.on_apply_file(move || {
            let preset = page.borrow_mut().current().cloned();
            if let Some(preset) = preset {
                apply_to_file(weak.clone(), &backend, preset);
            }
        });
    }
}
