//! The connection to mpv: playing, and drawing under a Slint window. It knows nothing about playlists.
mod control;
pub mod layout;
mod rules;
mod surface;

pub use control::*;
pub use surface::*;
