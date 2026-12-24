#![doc = "Win32 and WinRT adapters for Snapline's core ports. This crate owns monitor and capture backends, the clipboard, Credential Manager, hotkey input, PrtSc takeover, autostart, toasts, sounds, WIC, shell operations, dialogs, proxy lookup, OCR, FFmpeg process control, audio capture and known_hosts. It may use unsafe code, each FFI call wrapped with a SAFETY line."]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod apartment;
pub mod audio;
pub mod autostart;
pub mod camera;
pub mod capture;
pub mod clipboard;
pub mod countdown;
pub mod credentials;
pub mod dialogs;
pub mod explorer_menu;
pub mod ffmpeg;
pub mod gif_player;
pub mod image_dialog;
pub mod input;
mod job;
pub mod known_hosts;
pub mod menu;
pub mod monitors;
pub mod notify;
pub mod ocr;
pub mod player;
pub mod ports_impls;
pub mod properties;
pub mod proxy;
pub mod prtsc;
pub mod shell;
pub mod sound;
pub mod source_app;
pub mod task_dialog;
pub mod text;
pub mod theme;
pub mod uia;
pub mod video_dialog;
pub mod wic;
pub mod windows_enum;
