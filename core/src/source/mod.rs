use crate::{Result, model::*};

pub mod catchup;
pub mod dispatcharr;
pub mod m3u;
pub mod m3u_catchup;
pub mod server_zone;
pub mod stalker;
pub mod stream_headers;
pub mod xtream;

/// A provider's catalogue. Stream addresses are on the items, with stand-ins for the login.
pub trait PlaylistSource: Send + Sync {
    fn live_categories(&self) -> Result<Vec<Category>>;
    fn live_channels(&self) -> Result<Vec<Channel>>;
    fn vod_categories(&self) -> Result<Vec<Category>>;
    /// `arrived` gets the titles as they come, from a server that gives them out a page at a time; the whole list is returned either way.
    fn movies(&self, arrived: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>>;
    fn movie_detail(&self, id: &str) -> Result<MovieDetail>;
    fn series_categories(&self) -> Result<Vec<Category>>;
    fn series(&self, arrived: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>>;
    fn series_detail(&self, id: &str) -> Result<SeriesDetail>;
    fn epg_urls(&self) -> Vec<String>;
    /// Malformed entries left out while reading (ask after the lists).
    fn skipped(&self) -> usize { 0 }
    /// Part of `kind` couldn't be asked for just now, so what is missing from its list isn't gone (ask after the lists).
    fn incomplete(&self, _kind: Kind) -> bool { false }
}
