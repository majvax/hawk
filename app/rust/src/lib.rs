//! What the Flutter app calls. Dart gets the machines, the state of the view
//! and some numbers; the video never passes through it. Frames go from the
//! socket to the platform's decoder and into a texture, all on this side.

pub mod api;
mod files;
mod frb_generated;
#[cfg(any(target_os = "android", test))]
mod listen;
mod pictures;
mod sound;
mod source;
mod update;
mod vault;
mod video;
mod view;
