#![doc = "Domain types, pure logic and port traits for Snapline. This crate owns ids and newtypes, geometry, images, ports, the action catalogue, chords, the hotkey plan, naming, link formats, the overlay and recording state machines, annotation, the software rasteriser, workflow running, presets, FFmpeg arguments, stitching, ruler maths, colour conversions, file hashing, QR wrappers and combiner layout. It performs no OS calls and contains no unsafe code."]
#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod actions;
pub mod annotate;
pub mod chord;
pub mod colour;
pub mod combine;
pub mod effects;
pub mod ffmpeg_args;
pub mod geometry;
pub mod hash;
pub mod highlight;
pub mod hotkey_plan;
pub mod ids;
pub mod image;
pub mod link_format;
pub mod media;
pub mod naming;
pub mod overlay;
pub mod ports;
pub mod presets;
pub mod qr;
pub mod record_place;
pub mod recording;
pub mod ruler;
pub mod scale;
pub mod secret;
pub mod workflow;
