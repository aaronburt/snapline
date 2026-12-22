use serde::{Deserialize, Serialize};

pub use snapline_core::effects::Preset;
use snapline_core::effects::{Beautify, Color, Effect, Offset, RoundedCorners, Shadow, TornEdge};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    pub presets: Vec<Preset>,
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            presets: default_presets(),
            extra: toml::Table::new(),
        }
    }
}

impl Effects {
    pub fn preset(&self, name: &str) -> Option<&Preset> {
        if name.is_empty() {
            return self.presets.first();
        }
        self.presets.iter().find(|preset| preset.name == name)
    }
}

fn preset(name: &str, effects: Vec<Effect>) -> Preset {
    Preset {
        name: name.to_owned(),
        effects: effects.into_iter().map(Into::into).collect(),
    }
}

fn default_presets() -> Vec<Preset> {
    let shadow = Shadow {
        size: 20,
        color: Color::BLACK,
        offset: Offset::new(0, 6),
        ..Shadow::default()
    };
    vec![
        preset("Drop shadow", vec![Effect::Shadow(shadow.clone())]),
        preset(
            "Rounded with shadow",
            vec![
                Effect::RoundedCorners(RoundedCorners { radius: 12 }),
                Effect::Shadow(shadow),
            ],
        ),
        preset("Torn edge", vec![Effect::TornEdge(TornEdge::default())]),
        preset("Beautify", vec![Effect::Beautify(Beautify::default())]),
    ]
}

#[cfg(test)]
mod tests {
    use snapline_core::effects::{Canvas, Flip, Margins, RgbSplit};

    use super::*;

    #[test]
    fn presets_round_trip_through_toml() {
        let mut effects = Effects::default();
        let mut mixed = preset(
            "Mixed",
            vec![
                Effect::Canvas(Canvas {
                    margin: Margins::all(4),
                    ..Canvas::default()
                }),
                Effect::Inverse,
                Effect::RgbSplit(RgbSplit::default()),
                Effect::Flip(Flip::default()),
            ],
        );
        mixed.effects[1].enabled = false;
        effects.presets.push(mixed);
        let text = toml::to_string(&effects).expect("serialise");
        assert_eq!(toml::from_str::<Effects>(&text).expect("parse"), effects);
    }

    #[test]
    fn an_unnamed_step_uses_the_first_preset() {
        let effects = Effects::default();
        assert_eq!(
            effects.preset("").map(|found| found.name.as_str()),
            Some("Drop shadow")
        );
        assert_eq!(effects.preset("Nothing"), None);
    }
}
