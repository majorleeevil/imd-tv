use crate::{Result, model::*};

pub mod catchup;
pub mod dispatcharr;
pub mod drm;
pub mod jellyfin;
pub mod m3u;
pub mod m3u_catchup;
pub mod plex;
pub mod server_zone;
pub mod share;
pub mod stalker;
pub mod stream_headers;
pub mod stremio;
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

    // --- Media servers; the others have none of this ---

    /// One library's (category's) films, all or only those added or changed since `since` (epoch ms). None: ask for `movies` instead.
    fn movies_in(&self, _category: &str, _since: Option<i64>, _fetched: Fetched) -> Result<Option<Page<Movie>>> { Ok(None) }
    fn series_in(&self, _category: &str, _since: Option<i64>, _fetched: Fetched) -> Result<Option<Page<Series>>> { Ok(None) }
    /// What the account is part-way through on the server itself.
    fn resume_points(&self) -> Result<Vec<ResumePoint>> { Ok(vec![]) }
    /// Tells the server where a title was left.
    fn report(&self, _r: &Report) -> Result<()> { Ok(()) }
    /// Where an episode's intro is, in ms.
    fn intro(&self, _episode: &str) -> Result<Option<(i64, i64)>> { Ok(None) }
    /// Subtitle files kept beside a film or episode, not inside the video.
    fn subtitles(&self, _id: &str) -> Result<Vec<SideSubtitle>> { Ok(vec![]) }
    /// (label, address) of what plays a link that is looked up each time. `first`: one is enough.
    fn links(&self, _saved_url: &str, _first: bool) -> Result<Vec<(String, String)>> { Ok(vec![]) }
}

/// Hears how many titles there are so far, and of how many. Libraries are read side by side.
pub type Fetched<'a> = &'a (dyn Fn(usize, Option<usize>) + Sync);
/// A library's titles; `changes_only`: just those changed since the time asked for, of the `total` it holds now.
#[derive(Clone, Debug, PartialEq)]
pub struct Page<T> { pub items: Vec<T>, pub total: usize, pub changes_only: bool }

/// A part-watched film (`episode` "") or episode of series `remote_id`, as the server last saw it (`at` epoch ms).
#[derive(Clone, Debug, PartialEq)]
pub struct ResumePoint { pub kind: Kind, pub remote_id: String, pub episode: String, pub position_ms: i64, pub duration_ms: i64, pub at: i64 }
/// Where a title was left: watched, or `position_ms` (0 and not watched = forget it).
#[derive(Clone, Debug, PartialEq)]
pub struct Report { pub kind: Kind, pub remote_id: String, pub episode: String, pub position_ms: i64, pub duration_ms: i64, pub watched: bool, pub title: String, pub poster: Option<String> }
/// `url` may hold the login's stand-in; `language` as the server gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct SideSubtitle { pub url: String, pub language: Option<String>, pub label: Option<String> }

/// Libraries left out when a server is added, until the user switches them on.
pub fn skip_by_default(title: &str) -> bool { let t = title.to_lowercase(); ["adult", "xxx", "porn"].iter().any(|w| t.contains(w)) }

type Json = serde_json::Value;
fn text(v: &Json, k: &str) -> Option<String> { match &v[k] { Json::String(s) => Some(s.clone()), Json::Number(n) => Some(n.to_string()), _ => None } }
fn number(v: &Json, k: &str) -> Option<i64> { v[k].as_i64().or_else(|| v[k].as_f64().map(|f| f as i64)).or_else(|| v[k].as_str()?.trim().parse().ok()) }
fn list<'a>(v: &'a Json, k: &str) -> &'a [Json] { v[k].as_array().map_or(&[], |l| l) }
fn joined(l: impl Iterator<Item = String>) -> Option<String> { Some(l.collect::<Vec<_>>().join(", ")).filter(|s| !s.is_empty()) }
fn when(iso: &str) -> Option<i64> { Some(chrono::DateTime::parse_from_rfc3339(iso).ok()?.timestamp_millis()) }
fn iso(ms: i64) -> String { chrono::DateTime::from_timestamp_millis(ms).unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true) }
/// `base` and `path` with a query, escaped as 1.5 does.
fn address(base: &str, path: &str, q: &[(&str, &str)]) -> String {
    use crate::secrets::enc_query as e;
    let mut s = format!("{base}{path}");
    for (k, v) in q { s.push(if s.contains('?') { '&' } else { '?' }); s += &format!("{}={}", e(k), e(v)); }
    s
}
fn json(r: crate::http::Response) -> Result<Json> { Ok(serde_json::from_reader(std::io::BufReader::new(std::io::Read::take(r.reader(), 256 << 20)))?) }

/// `f` of each, `n` at once, in order.
pub(crate) fn side_by_side<T: Sync, R: Send>(n: usize, items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut l: Vec<(usize, R)> = std::thread::scope(|s| {
        let work = || { let mut l = vec![]; loop { let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed); let Some(x) = items.get(i) else { return l }; l.push((i, f(x))); } };
        (0..n.min(items.len())).map(|_| s.spawn(work)).collect::<Vec<_>>().into_iter().flat_map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    l.sort_by_key(|x| x.0);
    l.into_iter().map(|x| x.1).collect()
}
/// Every library's titles.
fn whole<T: Send>(cats: Vec<Category>, page: impl Fn(&str) -> Result<Option<Page<T>>> + Sync) -> Result<Vec<T>> {
    let mut l = vec![];
    for p in side_by_side(3, &cats, |c| page(&c.remote_id)) { l.extend(p?.map(|p| p.items).unwrap_or_default()); }
    Ok(l)
}
