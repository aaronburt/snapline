#![cfg(target_os = "linux")]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod mapping;
mod region;

pub use mapping::to_image_rect;
pub use region::{LinuxOverlay, LoopStarter};
