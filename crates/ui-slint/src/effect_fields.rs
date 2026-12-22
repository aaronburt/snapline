use serde_json::{json, Map, Value};
use snapline_core::effects::Effect;

pub const EFFECTS: &[(&str, &str)] = &[
    ("auto_crop", "Auto crop"),
    ("canvas", "Canvas"),
    ("crop", "Crop"),
    ("flip", "Flip"),
    ("force_proportions", "Force proportions"),
    ("resize", "Resize"),
    ("rotate", "Rotate"),
    ("rounded_corners", "Rounded corners"),
    ("scale", "Scale"),
    ("skew", "Skew"),
    ("alpha", "Alpha"),
    ("black_white", "Black and white"),
    ("brightness", "Brightness"),
    ("colorize", "Colorise"),
    ("contrast", "Contrast"),
    ("gamma", "Gamma"),
    ("grayscale", "Greyscale"),
    ("hue", "Hue"),
    ("inverse", "Invert"),
    ("matrix_color", "Colour matrix"),
    ("polaroid", "Polaroid"),
    ("replace_color", "Replace colour"),
    ("saturation", "Saturation"),
    ("selective_color", "Selective colour"),
    ("sepia", "Sepia"),
    ("blur", "Blur"),
    ("color_depth", "Colour depth"),
    ("edge_detect", "Edge detect"),
    ("emboss", "Emboss"),
    ("gaussian_blur", "Gaussian blur"),
    ("glow", "Glow"),
    ("matrix_convolution", "Convolution matrix"),
    ("mean_removal", "Mean removal"),
    ("outline", "Outline"),
    ("pixelate", "Pixelate"),
    ("rgb_split", "RGB split"),
    ("reflection", "Reflection"),
    ("shadow", "Shadow"),
    ("sharpen", "Sharpen"),
    ("slice", "Slice"),
    ("smooth", "Smooth"),
    ("torn_edge", "Torn edge"),
    ("wave_edge", "Wave edge"),
    ("background", "Background"),
    ("background_image", "Background image"),
    ("border", "Border"),
    ("checkerboard", "Checkerboard"),
    ("watermark", "Image watermark"),
    ("particles", "Particles"),
    ("text_watermark", "Text watermark"),
    ("text", "Text"),
    ("beautify", "Beautify"),
];

const GRADIENTS: &[(&str, &[&str])] = &[
    ("background", &["gradient"]),
    ("beautify", &["gradient"]),
    ("border", &["gradient"]),
    ("glow", &["gradient"]),
    ("text_watermark", &["gradient"]),
    ("text", &["gradient", "outline_gradient", "shadow_gradient"]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Toggle,
    Text,
    Choice,
    Path,
}

impl Kind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Toggle => "toggle",
            Self::Text => "text",
            Self::Choice => "choice",
            Self::Path => "path",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub key: String,
    pub label: String,
    pub kind: Kind,
    pub value: String,
    pub choices: &'static [&'static str],
}

fn choices(tag: &str, key: &str) -> &'static [&'static str] {
    match (tag, key) {
        ("resize", "mode") => &["always", "if_bigger", "if_smaller"],
        ("canvas", "mode") => &["absolute", "percentage"],
        (_, "method") => &["grow", "crop"],
        ("border", "kind") => &["outside", "inside"],
        (_, "dash") => &["solid", "dash", "dot", "dash_dot"],
        (_, "placement") => &[
            "top_left",
            "top_center",
            "top_right",
            "middle_left",
            "middle_center",
            "middle_right",
            "bottom_left",
            "bottom_center",
            "bottom_right",
        ],
        (_, "size_mode") => &[
            "original",
            "absolute",
            "percentage_of_watermark",
            "percentage_of_canvas",
        ],
        (_, "turn") => &[
            "none",
            "right",
            "half",
            "left",
            "flip_horizontal",
            "flip_vertical",
            "transpose",
            "transverse",
        ],
        _ => &[],
    }
}

pub fn tag(effect: &Effect) -> String {
    serde_json::to_value(effect)
        .ok()
        .and_then(|value| value["effect"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub fn label(effect: &Effect) -> &'static str {
    let tag = tag(effect);
    EFFECTS
        .iter()
        .find(|(name, _)| *name == tag)
        .map_or("Effect", |(_, label)| label)
}

pub fn create(label: &str) -> Option<Effect> {
    let (name, _) = EFFECTS.iter().find(|(_, known)| *known == label)?;
    serde_json::from_value(json!({ "effect": name })).ok()
}

fn humanise(key: &str) -> String {
    let words = key.replace(['.', '_'], " ").replace("color", "colour");
    let mut characters = words.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

fn gradient_text(value: &Value) -> String {
    let Some(stops) = value["stops"].as_array() else {
        return String::new();
    };
    let stops: Vec<String> = stops
        .iter()
        .map(|stop| {
            format!(
                "{} {}",
                stop["color"].as_str().unwrap_or_default(),
                stop["at"].as_f64().unwrap_or_default()
            )
        })
        .collect();
    format!(
        "{}: {}",
        value["direction"].as_str().unwrap_or("vertical"),
        stops.join(", ")
    )
}

fn gradient_value(text: &str) -> Option<Value> {
    let (direction, list) = text.split_once(':')?;
    let parts: Vec<&str> = list.split(',').map(str::trim).collect();
    let last = parts.len().saturating_sub(1).max(1) as f64;
    let stops = parts
        .iter()
        .enumerate()
        .map(|(index, part)| {
            let mut words = part.split_whitespace();
            let color = words.next()?;
            let at = match words.next() {
                Some(at) => at.parse::<f64>().ok()?,
                None => index as f64 / last,
            };
            Some(json!({ "at": at, "color": color }))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(json!({ "direction": direction.trim(), "stops": stops }))
}

fn flatten(tag: &str, prefix: &str, object: &Map<String, Value>, out: &mut Vec<Field>) {
    for (name, value) in object {
        if name == "effect" || name.ends_with("gradient") {
            continue;
        }
        let key = format!("{prefix}{name}");
        let options = choices(tag, name);
        let (kind, text) = match value {
            Value::Object(inner) => {
                flatten(tag, &format!("{key}."), inner, out);
                continue;
            }
            Value::Bool(on) => (Kind::Toggle, on.to_string()),
            Value::String(text) if !options.is_empty() => (Kind::Choice, text.clone()),
            Value::String(text) if name == "path" || name == "folder" => (Kind::Path, text.clone()),
            Value::String(text) => (Kind::Text, text.clone()),
            Value::Array(items) => (
                Kind::Text,
                items
                    .iter()
                    .map(Value::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            Value::Number(number) => (
                Kind::Text,
                number.as_f64().map_or_else(String::new, |value| {
                    format!("{}", (value * 1000.0).round() / 1000.0)
                }),
            ),
            Value::Null => continue,
        };
        out.push(Field {
            label: humanise(&key),
            key,
            kind,
            value: text,
            choices: options,
        });
    }
}

pub fn fields(effect: &Effect) -> Vec<Field> {
    let tag = tag(effect);
    let Ok(Value::Object(object)) = serde_json::to_value(effect) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    flatten(&tag, "", &object, &mut out);
    for (_, keys) in GRADIENTS.iter().filter(|(name, _)| *name == tag) {
        for key in *keys {
            out.push(Field {
                key: (*key).to_owned(),
                label: format!("{} (direction: colour, colour)", humanise(key)),
                kind: Kind::Text,
                value: object.get(*key).map(gradient_text).unwrap_or_default(),
                choices: &[],
            });
        }
    }
    out
}

fn parsed(current: &Value, text: &str) -> Option<Value> {
    Some(match current {
        Value::Bool(_) => Value::Bool(text.parse().ok()?),
        Value::Number(number) => {
            if number.is_f64() {
                json!(text.trim().parse::<f64>().ok()?)
            } else {
                json!(text.trim().parse::<i64>().ok()?)
            }
        }
        Value::String(_) => Value::String(text.to_owned()),
        Value::Array(items) => {
            let next = text
                .split(',')
                .map(|part| part.trim().parse::<i64>().ok())
                .collect::<Option<Vec<_>>>()?;
            if next.len() != items.len() {
                return None;
            }
            json!(next)
        }
        Value::Null | Value::Object(_) => return None,
    })
}

pub fn set(effect: &Effect, key: &str, text: &str) -> Option<Effect> {
    let mut value = serde_json::to_value(effect).ok()?;
    if key.ends_with("gradient") {
        let object = value.as_object_mut()?;
        if text.trim().is_empty() {
            if tag(effect) == "beautify" {
                object.insert(key.to_owned(), Value::Null);
            } else {
                object.remove(key);
            }
        } else {
            object.insert(key.to_owned(), gradient_value(text)?);
        }
    } else {
        let mut target = &mut value;
        for part in key.split('.') {
            target = target.get_mut(part)?;
        }
        *target = parsed(target, text)?;
    }
    serde_json::from_value(value).ok()
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use snapline_core::effects::Color;

    use super::*;

    #[test]
    fn every_listed_effect_can_be_created_and_edited() {
        for (name, label_text) in EFFECTS {
            let effect = create(label_text).expect(name);
            assert_eq!(tag(&effect), *name);
            assert_eq!(label(&effect), *label_text);
            for field in fields(&effect) {
                if field.kind != Kind::Path && !field.key.ends_with("gradient") {
                    assert!(
                        set(&effect, &field.key, &field.value).is_some(),
                        "{name} {}",
                        field.key
                    );
                }
            }
        }
    }

    #[test]
    fn fields_edit_nested_values_gradients_and_matrices() {
        let shadow = create("Shadow").expect("shadow");
        let moved = set(&shadow, "offset.x", "7").expect("offset");
        assert!(fields(&moved)
            .iter()
            .any(|field| field.key == "offset.x" && field.value == "7"));
        assert_eq!(set(&shadow, "size", "many"), None);
        let border = create("Border").expect("border");
        let graded = set(&border, "gradient", "horizontal: #000000, #ffffff").expect("gradient");
        let Effect::Border(inner) = &graded else {
            panic!("not a border");
        };
        let gradient = inner.gradient.as_ref().expect("gradient");
        assert_eq!(gradient.stops[1].color, Color::WHITE);
        assert_eq!(set(&graded, "gradient", ""), Some(border));
        let matrix = create("Convolution matrix").expect("matrix");
        assert!(set(&matrix, "matrix", "1, 1, 1, 1, 1, 1, 1, 1, 1").is_some());
        assert_eq!(set(&matrix, "matrix", "1, 1"), None);
    }
}
