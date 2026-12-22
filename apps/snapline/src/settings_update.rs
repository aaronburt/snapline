use snapline_services::dto::settings::{SettingsReq, SettingsResp};
use snapline_services::Services;

#[derive(Debug)]
pub struct UpdateError {
    pub message: String,
}

impl UpdateError {
    fn from_service(error: snapline_services::ServiceError) -> Self {
        Self {
            message: error.to_string(),
        }
    }
}

pub fn apply_update(
    services: &Services,
    patch: serde_json::Value,
) -> Result<SettingsResp, UpdateError> {
    let before = services
        .settings_snapshot()
        .map_err(UpdateError::from_service)?;
    let was_launch = before.general.launch_at_signin;
    let was_explorer_menu = before.general.explorer_menu;
    let affects_hotkeys = touches_hotkeys(&patch);
    let response = services
        .settings()
        .handle(SettingsReq::Update { patch })
        .map_err(UpdateError::from_service)?;
    if let SettingsResp::Updated { settings } = &response {
        if settings.general.launch_at_signin != was_launch {
            let result = if settings.general.launch_at_signin {
                snapline_win::autostart::enable_current()
            } else {
                snapline_win::autostart::disable()
            };
            if let Err(error) = result {
                tracing::error!(%error, "could not update start at sign-in");
                let revert = serde_json::json!({
                    "general": { "launch_at_signin": was_launch }
                });
                if let Err(error) = services.update_settings(&revert) {
                    tracing::error!(%error, "could not revert start at sign-in");
                }
                if affects_hotkeys {
                    let _ = services.hotkeys().on_settings_changed();
                }
                return Err(UpdateError {
                    message: "Snapline could not update the start-at-sign-in setting.".to_string(),
                });
            }
        }
    }
    if let SettingsResp::Updated { settings } = &response {
        if settings.general.explorer_menu != was_explorer_menu {
            if let Err(error) = set_explorer_menu(settings.general.explorer_menu) {
                tracing::error!(%error, "could not update the Explorer menu");
                let revert = serde_json::json!({
                    "general": { "explorer_menu": was_explorer_menu }
                });
                if let Err(error) = services.update_settings(&revert) {
                    tracing::error!(%error, "could not revert the Explorer menu setting");
                }
                return Err(UpdateError {
                    message: "Snapline could not update the Explorer menu.".to_string(),
                });
            }
        }
    }
    if affects_hotkeys {
        services
            .hotkeys()
            .on_settings_changed()
            .map_err(UpdateError::from_service)?;
    }
    Ok(response)
}

pub fn set_explorer_menu(enabled: bool) -> Result<(), String> {
    if !enabled {
        return snapline_win::explorer_menu::disable().map_err(|error| error.to_string());
    }
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    snapline_win::explorer_menu::enable(&exe).map_err(|error| error.to_string())
}

fn touches_hotkeys(patch: &serde_json::Value) -> bool {
    patch
        .as_object()
        .is_some_and(|object| object.contains_key("hotkeys") || object.contains_key("workflows"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hotkey_and_workflow_changes_reregister_hotkeys() {
        assert!(touches_hotkeys(
            &serde_json::json!({ "hotkeys": { "bindings": {} } })
        ));
        assert!(touches_hotkeys(
            &serde_json::json!({ "workflows": { "list": [] } })
        ));
        assert!(!touches_hotkeys(
            &serde_json::json!({ "general": { "save_folder": "C:\\x" } })
        ));
        assert!(!touches_hotkeys(&serde_json::json!(5)));
    }
}
