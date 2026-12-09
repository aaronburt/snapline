#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

#[cfg(target_os = "linux")]
mod app;
#[cfg(target_os = "linux")]
mod cli;
#[cfg(target_os = "linux")]
mod host;
#[cfg(target_os = "linux")]
mod hotkeys;
#[cfg(target_os = "linux")]
mod instance;
#[cfg(target_os = "linux")]
mod logging;
#[cfg(target_os = "linux")]
mod shell;
#[cfg(target_os = "linux")]
mod tray;
#[cfg(target_os = "linux")]
#[path = "../../snapline/src/upload_files.rs"]
mod upload_files;

#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    app::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("snapline-linux only runs on Linux.");
}
