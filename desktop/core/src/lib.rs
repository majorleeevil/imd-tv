//! IMD TV's playlists, guide, matching and storage. Nothing here knows about screens or the player,
//! and everything blocks: call it from a background thread.
pub mod backup;
pub mod db;
pub mod edit;
pub mod epg;
pub mod error;
pub mod follow;
pub mod home;
pub mod http;
pub mod lists;
pub mod live;
pub mod smb;
pub mod logos;
pub mod merge;
pub mod model;
pub mod names;
pub mod online_subs;
pub mod parental;
pub mod providers;
pub mod record;
pub mod search;
pub mod secrets;
pub mod settings;
pub mod source;
pub mod sports;
pub mod sync;
pub mod tmdb;
pub mod trakt;

pub use error::{Error, Result};

/// Now, in epoch milliseconds.
pub fn now_ms() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) }
