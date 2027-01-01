//! The connection to mpv: playing, and drawing under a Slint window. It knows nothing about playlists.
mod control;
mod feed;
pub mod layout;
mod rules;
mod surface;

pub use control::*;
pub use feed::{Feed, Reader};
pub use surface::*;
