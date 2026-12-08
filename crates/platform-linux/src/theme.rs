use ashpd::desktop::settings::{ColorScheme, Settings};

pub fn is_light() -> bool {
    pollster::block_on(async {
        let Ok(settings) = Settings::new().await else {
            return false;
        };
        matches!(settings.color_scheme().await, Ok(ColorScheme::PreferLight))
    })
}
