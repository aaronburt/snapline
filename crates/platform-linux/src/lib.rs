#![cfg(target_os = "linux")]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod autostart;
pub mod capture;
pub mod clipboard;
pub mod codec;
pub mod dialogs;
pub mod hotkeys;
pub mod notify;
pub mod secrets;
pub mod shell;
pub mod theme;
pub mod trash;
