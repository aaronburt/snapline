use ksni::blocking::TrayMethods as _;
use ksni::menu::{MenuItem, StandardItem};
use ksni::{Icon, ToolTip, Tray};

use crate::shell::Shell;

const ICON_32: &[u8] = include_bytes!("../../snapline/icons/32x32.png");
const ICON_128: &[u8] = include_bytes!("../../snapline/icons/128x128.png");

struct SnapLineTray {
    shell: Shell,
    exit: Box<dyn Fn() + Send + Sync>,
}

impl Tray for SnapLineTray {
    const MENU_ON_ACTIVATE: bool = false;

    fn id(&self) -> String {
        "snapline".to_owned()
    }

    fn title(&self) -> String {
        "SnapLine".to_owned()
    }

    fn icon_name(&self) -> String {
        "snapline".to_owned()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        [ICON_32, ICON_128]
            .into_iter()
            .filter_map(argb_icon)
            .collect()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: "SnapLine".to_owned(),
            ..ToolTip::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.shell.open_main("/history");
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: "Open SnapLine".to_owned(),
                activate: Box::new(|tray: &mut Self| tray.shell.open_main("/history")),
                ..StandardItem::default()
            }
            .into(),
            StandardItem {
                label: "Capture screen".to_owned(),
                activate: Box::new(|tray: &mut Self| {
                    crate::app::run_action(&tray.shell, "capture_screen");
                }),
                ..StandardItem::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Exit".to_owned(),
                activate: Box::new(|tray: &mut Self| (tray.exit)()),
                ..StandardItem::default()
            }
            .into(),
        ]
    }
}

fn argb_icon(png: &[u8]) -> Option<Icon> {
    let decoded = image::load_from_memory(png).ok()?.into_rgba8();
    let data = decoded
        .pixels()
        .flat_map(|pixel| [pixel[3], pixel[0], pixel[1], pixel[2]])
        .collect();
    Some(Icon {
        width: i32::try_from(decoded.width()).ok()?,
        height: i32::try_from(decoded.height()).ok()?,
        data,
    })
}

pub fn start(
    shell: Shell,
    exit: impl Fn() + Send + Sync + 'static,
) -> Result<ksni::blocking::Handle<impl Tray>, String> {
    SnapLineTray {
        shell,
        exit: Box::new(exit),
    }
    .spawn()
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_become_argb_pixmaps() {
        let icon = argb_icon(ICON_32).expect("icon");
        assert_eq!((icon.width, icon.height), (32, 32));
        assert_eq!(icon.data.len(), 32 * 32 * 4);
    }
}
