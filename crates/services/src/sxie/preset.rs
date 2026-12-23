use serde_json::{json, Map, Value};
use thiserror::Error;

use snapline_core::effects::{Color, Effect, Item, Preset};

pub(super) const ASSETS_VARIABLE: &str = "%ShareXImageEffects%";

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ImportError {
    #[error("The preset file could not be read.")]
    Read,
    #[error("The preset's images could not be saved.")]
    Write,
    #[error("The file is not a ShareX image effect preset.")]
    Invalid,
    #[error("The preset has no effects that SnapLine can use.")]
    Empty,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub preset: Preset,
    pub skipped: Vec<String>,
}

pub fn import_preset(
    json: &str,
    asset: &dyn Fn(&str) -> Option<String>,
) -> Result<Imported, ImportError> {
    let root: Value = serde_json::from_str(json.trim_start_matches('\u{feff}'))
        .map_err(|_| ImportError::Invalid)?;
    let effects = root
        .get("Effects")
        .map(|value| value.get("$values").unwrap_or(value))
        .and_then(Value::as_array)
        .ok_or(ImportError::Invalid)?;
    let mut items = Vec::new();
    let mut skipped = Vec::new();
    for source in effects.iter().filter_map(Value::as_object) {
        let class = class_name(source);
        match convert(&class, source, asset, &mut skipped) {
            Some(effect) => items.push(Item {
                enabled: source.get("Enabled").and_then(Value::as_bool) != Some(false),
                effect,
            }),
            None => skipped.push(class),
        }
    }
    if items.is_empty() {
        return Err(ImportError::Empty);
    }
    let name = root
        .get("Name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    Ok(Imported {
        preset: Preset {
            name,
            effects: items,
        },
        skipped,
    })
}

fn class_name(source: &Map<String, Value>) -> String {
    let full = source
        .get("$type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let name = full.split(',').next().unwrap_or_default();
    name.rsplit('.').next().unwrap_or_default().to_owned()
}

fn effect_name(class: &str) -> String {
    match class {
        "DrawBackground" => "background".to_owned(),
        "DrawBackgroundImage" => "background_image".to_owned(),
        "DrawBorder" => "border".to_owned(),
        "DrawCheckerboard" => "checkerboard".to_owned(),
        "DrawImage" => "watermark".to_owned(),
        "DrawParticles" => "particles".to_owned(),
        "DrawText" => "text_watermark".to_owned(),
        "DrawTextEx" => "text".to_owned(),
        "RGBSplit" => "rgb_split".to_owned(),
        _ => snake(class),
    }
}

fn snake(name: &str) -> String {
    let mut output = String::new();
    for (index, letter) in name.chars().enumerate() {
        if letter.is_ascii_uppercase() && index > 0 {
            output.push('_');
        }
        output.push(letter.to_ascii_lowercase());
    }
    output
}

fn field_name(effect: &str, property: &str) -> String {
    let renamed = match (effect, property) {
        ("canvas" | "crop", "Margin") => "margin",
        ("canvas", "MarginMode") => "mode",
        ("force_proportions", "ProportionalWidth") => "width",
        ("force_proportions", "ProportionalHeight") => "height",
        ("force_proportions", "GrowFillColor") => "fill",
        ("rounded_corners", "CornerRadius") => "radius",
        ("replace_color", "SourceColor") => "source",
        ("replace_color", "AutoSourceColor") => "auto_source",
        ("replace_color", "TargetColor") => "target",
        ("selective_color", "LightColor") => "light",
        ("selective_color", "DarkColor") => "dark",
        ("rgb_split", "OffsetRed") => "red",
        ("rgb_split", "OffsetGreen") => "green",
        ("rgb_split", "OffsetBlue") => "blue",
        ("slice", "MinSliceHeight") => "min_height",
        ("slice", "MaxSliceHeight") => "max_height",
        ("slice", "MinSliceShift") => "min_shift",
        ("slice", "MaxSliceShift") => "max_shift",
        ("torn_edge", "CurvedEdges") => "curved",
        ("background_image", "ImageFilePath") | ("watermark", "ImageLocation") => "path",
        ("particles", "ImageFolder") => "folder",
        ("particles", "ImageCount") => "count",
        ("particles", "RandomSizeMin") => "size_min",
        ("particles", "RandomSizeMax") => "size_max",
        ("particles", "RandomAngleMin") => "angle_min",
        ("particles", "RandomAngleMax") => "angle_max",
        ("particles", "RandomOpacityMin") => "opacity_min",
        ("particles", "RandomOpacityMax") => "opacity_max",
        ("border", "Type") => "kind",
        ("border", "DashStyle") => "dash",
        ("watermark", "RotateFlip") => "turn",
        ("watermark", "CompositingMode") => "replace_pixels",
        ("text_watermark", "TextFont") => "font",
        ("text_watermark", "TextColor") => "color",
        ("text_watermark", "DrawTextShadow") => "shadow",
        ("text_watermark", "TextShadowColor") => "shadow_color",
        ("text_watermark", "TextShadowOffset") => "shadow_offset",
        ("text_watermark", "DrawBorder") => "border",
        ("text_watermark", "DrawBackground") => "background",
        _ => return snake(property),
    };
    renamed.to_owned()
}

fn convert(
    class: &str,
    source: &Map<String, Value>,
    asset: &dyn Fn(&str) -> Option<String>,
    skipped: &mut Vec<String>,
) -> Option<Effect> {
    let effect = effect_name(class);
    let mut target = json!({ "effect": effect });
    let defaults: Effect = serde_json::from_value(target.clone()).ok()?;
    target = serde_json::to_value(defaults).ok()?;
    for (property, value) in source {
        match property.as_str() {
            "$type" | "Enabled" | "UseGradient" | "OutlineUseGradient" | "ShadowUseGradient" => {}
            "Gradient" | "OutlineGradient" | "ShadowGradient" => {
                let switch = property.replace("Gradient", "UseGradient");
                if source.get(&switch).and_then(Value::as_bool) == Some(true) {
                    if let Some(gradient) = gradient(value) {
                        set(&mut target, &snake(property), gradient);
                    }
                }
            }
            "Size" if effect == "watermark" => {
                if let Some([width, height]) = numbers(value).as_deref() {
                    set(&mut target, "width", json!((*width).max(0)));
                    set(&mut target, "height", json!((*height).max(0)));
                }
            }
            "ImageLocation" | "ImageFilePath" | "ImageFolder" => {
                let path = value.as_str().unwrap_or_default();
                if !path.is_empty() {
                    match asset(path) {
                        Some(local) => {
                            set(&mut target, &field_name(&effect, property), json!(local));
                        }
                        None => skipped.push(format!("{class} image {path}")),
                    }
                }
            }
            _ if effect == "matrix_convolution" && matrix_cell(property).is_some() => {
                if let (Some(index), Some(cell)) = (matrix_cell(property), target.get_mut("matrix"))
                {
                    if let (Some(slot), Some(number)) = (cell.get_mut(index), value.as_i64()) {
                        *slot = json!(number);
                    }
                }
            }
            _ => {
                let field = field_name(&effect, property);
                if let Some(converted) = value_for(&effect, &field, value) {
                    set(&mut target, &field, converted);
                }
            }
        }
    }
    serde_json::from_value(target).ok()
}

fn set(target: &mut Value, field: &str, value: Value) {
    let Some(object) = target.as_object_mut() else {
        return;
    };
    let optional = field.ends_with("gradient");
    if !optional && !object.contains_key(field) {
        return;
    }
    let previous = object.insert(field.to_owned(), value);
    if serde_json::from_value::<Effect>(target.clone()).is_ok() {
        return;
    }
    if let Some(object) = target.as_object_mut() {
        match previous {
            Some(previous) => object.insert(field.to_owned(), previous),
            None => object.remove(field),
        };
    }
}

fn matrix_cell(property: &str) -> Option<usize> {
    match property.as_bytes() {
        [b'X', x @ b'0'..=b'2', b'Y', y @ b'0'..=b'2'] => {
            Some(usize::from(y - b'0') * 3 + usize::from(x - b'0'))
        }
        _ => None,
    }
}

fn value_for(effect: &str, field: &str, value: &Value) -> Option<Value> {
    if field == "replace_pixels" {
        return Some(json!(value.as_str() == Some("SourceCopy")));
    }
    if field == "turn" {
        return turn(value.as_str()?).map(|turn| json!(turn));
    }
    if field.ends_with("color") || field.ends_with("color2") {
        return colour(value.as_str()?).map(|colour| json!(colour));
    }
    if matches!(field, "source" | "target" | "light" | "dark" | "fill") {
        return colour(value.as_str()?).map(|colour| json!(colour));
    }
    if field == "sides" {
        let text = value.as_str()?;
        let has = |side: &str| text.split(',').any(|part| part.trim() == side);
        return Some(json!({
            "top": has("Top"),
            "bottom": has("Bottom"),
            "left": has("Left"),
            "right": has("Right"),
        }));
    }
    if matches!(field, "margin") || (field == "padding" && effect == "text_watermark") {
        return match numbers(value)?.as_slice() {
            [all] => Some(json!({ "left": all, "top": all, "right": all, "bottom": all })),
            [left, top, right, bottom] => {
                Some(json!({ "left": left, "top": top, "right": right, "bottom": bottom }))
            }
            _ => None,
        };
    }
    if field.ends_with("offset") && value.is_string() {
        return match numbers(value)?.as_slice() {
            [x, y] => Some(json!({ "x": x, "y": y })),
            _ => None,
        };
    }
    if matches!(field, "red" | "green" | "blue") && effect == "rgb_split" {
        return match numbers(value)?.as_slice() {
            [x, y] => Some(json!({ "x": x, "y": y })),
            _ => None,
        };
    }
    if field == "font" {
        return font(value.as_str()?);
    }
    if let Some(text) = value.as_str() {
        if field == "text" || field == "path" {
            return Some(json!(text));
        }
        let name = match text {
            "AbsoluteSize" if field == "mode" || field == "size_mode" => "absolute",
            "PercentageOfCanvas" if field == "mode" => "percentage",
            "DontResize" => "original",
            "ResizeAll" => "always",
            "ResizeIfBigger" => "if_bigger",
            "ResizeIfSmaller" => "if_smaller",
            "DashDotDot" => "dash_dot",
            other => return Some(json!(snake(other))),
        };
        return Some(json!(name));
    }
    Some(value.clone())
}

fn numbers(value: &Value) -> Option<Vec<i64>> {
    value
        .as_str()?
        .split([',', ';'])
        .map(|part| part.trim().parse().ok())
        .collect()
}

fn turn(name: &str) -> Option<&'static str> {
    Some(match name {
        "None" | "RotateNoneFlipNone" | "Rotate180FlipXY" => "none",
        "Rotate90" | "Rotate90FlipNone" | "Rotate270FlipXY" => "right",
        "Rotate180" | "Rotate180FlipNone" | "RotateNoneFlipXY" => "half",
        "Rotate270" | "Rotate270FlipNone" | "Rotate90FlipXY" => "left",
        "FlipX" | "RotateNoneFlipX" | "Rotate180FlipY" => "flip_horizontal",
        "Rotate90FlipX" | "Rotate270FlipY" => "transpose",
        "FlipY" | "RotateNoneFlipY" | "Rotate180FlipX" => "flip_vertical",
        "Rotate90FlipY" | "Rotate270FlipX" => "transverse",
        _ => return None,
    })
}

fn gradient(value: &Value) -> Option<Value> {
    let direction = value
        .get("Type")
        .and_then(Value::as_str)
        .map_or_else(|| "vertical".to_owned(), snake);
    let colours = value.get("Colors")?;
    let stops: Vec<Value> = colours
        .get("$values")
        .unwrap_or(colours)
        .as_array()?
        .iter()
        .filter_map(|stop| {
            let colour = colour(stop.get("Color").and_then(Value::as_str).unwrap_or("Black"))?;
            let location = stop.get("Location").and_then(Value::as_f64).unwrap_or(0.0);
            Some(json!({ "at": location / 100.0, "color": colour }))
        })
        .collect();
    (!stops.is_empty()).then(|| json!({ "direction": direction, "stops": stops }))
}

fn font(text: &str) -> Option<Value> {
    let mut parts = text.splitn(3, ',').map(str::trim);
    let family = parts.next().filter(|family| !family.is_empty())?;
    let size = parts.next().unwrap_or("8.25pt");
    let units = [
        ("display", 1.0),
        ("world", 1.0),
        ("doc", 96.0 / 300.0),
        ("px", 1.0),
        ("pt", 96.0 / 72.0),
        ("in", 96.0),
        ("mm", 96.0 / 25.4),
    ];
    let (number, pixels_per_unit) = units
        .iter()
        .find_map(|&(suffix, scale)| Some((size.strip_suffix(suffix)?, scale)))
        .unwrap_or((size, 96.0 / 72.0));
    let points = number.trim().parse::<f64>().ok()? * pixels_per_unit * 72.0 / 96.0;
    let style = parts.next().unwrap_or_default();
    Some(json!({
        "family": family,
        "size": points,
        "bold": style.contains("Bold"),
        "italic": style.contains("Italic"),
    }))
}

fn colour(text: &str) -> Option<Color> {
    let text = text.trim();
    if text.starts_with('#') {
        return Color::try_from(text.to_owned()).ok();
    }
    if text.eq_ignore_ascii_case("transparent") {
        return Some(Color::new(255, 255, 255, 0));
    }
    let parts: Option<Vec<u8>> = text
        .split([',', ';'])
        .map(|part| part.trim().parse().ok())
        .collect();
    match parts.as_deref() {
        Some(&[r, g, b]) => Some(Color::new(r, g, b, 255)),
        Some(&[a, r, g, b]) => Some(Color::new(r, g, b, a)),
        _ => NAMED
            .split_whitespace()
            .filter_map(|entry| entry.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case(text))
            .and_then(|(_, hex)| Color::try_from(format!("#{hex}")).ok()),
    }
}

const NAMED: &str = "
AliceBlue:f0f8ff AntiqueWhite:faebd7 Aqua:00ffff Aquamarine:7fffd4 Azure:f0ffff Beige:f5f5dc
Bisque:ffe4c4 Black:000000 BlanchedAlmond:ffebcd Blue:0000ff BlueViolet:8a2be2 Brown:a52a2a
BurlyWood:deb887 CadetBlue:5f9ea0 Chartreuse:7fff00 Chocolate:d2691e Coral:ff7f50
CornflowerBlue:6495ed Cornsilk:fff8dc Crimson:dc143c Cyan:00ffff DarkBlue:00008b DarkCyan:008b8b
DarkGoldenrod:b8860b DarkGray:a9a9a9 DarkGreen:006400 DarkKhaki:bdb76b DarkMagenta:8b008b
DarkOliveGreen:556b2f DarkOrange:ff8c00 DarkOrchid:9932cc DarkRed:8b0000 DarkSalmon:e9967a
DarkSeaGreen:8fbc8b DarkSlateBlue:483d8b DarkSlateGray:2f4f4f DarkTurquoise:00ced1
DarkViolet:9400d3 DeepPink:ff1493 DeepSkyBlue:00bfff DimGray:696969 DodgerBlue:1e90ff
Firebrick:b22222 FloralWhite:fffaf0 ForestGreen:228b22 Fuchsia:ff00ff Gainsboro:dcdcdc
GhostWhite:f8f8ff Gold:ffd700 Goldenrod:daa520 Gray:808080 Green:008000 GreenYellow:adff2f
Honeydew:f0fff0 HotPink:ff69b4 IndianRed:cd5c5c Indigo:4b0082 Ivory:fffff0 Khaki:f0e68c
Lavender:e6e6fa LavenderBlush:fff0f5 LawnGreen:7cfc00 LemonChiffon:fffacd LightBlue:add8e6
LightCoral:f08080 LightCyan:e0ffff LightGoldenrodYellow:fafad2 LightGray:d3d3d3
LightGreen:90ee90 LightPink:ffb6c1 LightSalmon:ffa07a LightSeaGreen:20b2aa LightSkyBlue:87cefa
LightSlateGray:778899 LightSteelBlue:b0c4de LightYellow:ffffe0 Lime:00ff00 LimeGreen:32cd32
Linen:faf0e6 Magenta:ff00ff Maroon:800000 MediumAquamarine:66cdaa MediumBlue:0000cd
MediumOrchid:ba55d3 MediumPurple:9370db MediumSeaGreen:3cb371 MediumSlateBlue:7b68ee
MediumSpringGreen:00fa9a MediumTurquoise:48d1cc MediumVioletRed:c71585 MidnightBlue:191970
MintCream:f5fffa MistyRose:ffe4e1 Moccasin:ffe4b5 NavajoWhite:ffdead Navy:000080 OldLace:fdf5e6
Olive:808000 OliveDrab:6b8e23 Orange:ffa500 OrangeRed:ff4500 Orchid:da70d6 PaleGoldenrod:eee8aa
PaleGreen:98fb98 PaleTurquoise:afeeee PaleVioletRed:db7093 PapayaWhip:ffefd5 PeachPuff:ffdab9
Peru:cd853f Pink:ffc0cb Plum:dda0dd PowderBlue:b0e0e6 Purple:800080 Red:ff0000 RosyBrown:bc8f8f
RoyalBlue:4169e1 SaddleBrown:8b4513 Salmon:fa8072 SandyBrown:f4a460 SeaGreen:2e8b57
SeaShell:fff5ee Sienna:a0522d Silver:c0c0c0 SkyBlue:87ceeb SlateBlue:6a5acd SlateGray:708090
Snow:fffafa SpringGreen:00ff7f SteelBlue:4682b4 Tan:d2b48c Teal:008080 Thistle:d8bfd8
Tomato:ff6347 Turquoise:40e0d0 Violet:ee82ee Wheat:f5deb3 White:ffffff WhiteSmoke:f5f5f5
Yellow:ffff00 YellowGreen:9acd32
";

#[cfg(test)]
#[path = "preset_tests.rs"]
mod tests;
