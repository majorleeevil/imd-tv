//! M3U playlists: a web address or a local file, plain or gzipped. An entry's address is its remote id, a group-title its category's.
use super::{PlaylistSource, m3u_catchup::catch_up_attrs, stream_headers::*};
use crate::{Error, Result, http::{Http, Req}, model::*, secrets::{m3u_login, without_login}};
use regex::Regex;
use std::{collections::{HashMap, HashSet}, io::{BufRead, BufReader, Read}, path::Path, sync::{Arc, LazyLock, Mutex}};

/// One entry of a playlist, as written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry { pub name: String, pub attrs: HashMap<String, String>, pub url: String, pub drm: Option<Drm> }

impl Entry {
    pub fn attr(&self, k: &str) -> Option<&str> { self.attrs.get(k).map(String::as_str) }
    fn filled(&self, k: &str) -> Option<&str> { self.attr(k).filter(|v| !blank(v)) }
    fn group(&self) -> Option<String> { self.attr("group-title").map(String::from) }
    /// The link without its "|Header=…" suffix: the sync key, so a header change doesn't re-key the user's data.
    fn key(&self) -> &str { split_stream_headers(&self.url).0 }
    fn movie(&self) -> Movie {
        Movie { remote_id: self.key().into(), category_remote_id: self.group(), name: self.name.clone(), poster: self.attr("tvg-logo").map(String::from), stream_url: Some(self.url.clone()), ..Default::default() }
    }
}

pub struct ParseResult { pub entries: Vec<Entry>, pub skipped: usize }

static ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"([\w-]+)="([^"]*)""#).unwrap());
static SXXEYY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bS(?:eason\s*)?([0-9]{1,2})\s*E([0-9]{1,3})\b").unwrap());
const CATCHUP_KEYS: [&str; 3] = ["catchup", "catchup-source", "catchup-days"];
const VOD_EXT: [&str; 10] = ["mp4", "mkv", "avi", "mov", "m4v", "wmv", "flv", "webm", "mpg", "mpeg"];

/// `line` after `prefix`, whatever its case.
fn after<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    line.get(..prefix.len()).filter(|p| p.eq_ignore_ascii_case(prefix)).map(|_| &line[prefix.len()..])
}
/// `key=value` of an option line, the key lowercased.
fn option(s: &str) -> (String, &str) {
    let (k, v) = s.split_once('=').unwrap_or((s, ""));
    (ktrim(k).to_lowercase(), ktrim(v))
}

/// Lines end at \n, \r or both; bytes that aren't UTF-8 are replaced.
fn lines(mut r: impl BufRead, mut f: impl FnMut(&str)) -> std::io::Result<()> {
    let mut line = Vec::new();
    loop {
        let buf = r.fill_buf()?;
        if buf.is_empty() { break; }
        match buf.iter().position(|&b| b == b'\n' || b == b'\r') {
            Some(i) => {
                line.extend_from_slice(&buf[..i]);
                r.consume(i + 1);
                f(&String::from_utf8_lossy(&line));
                line.clear();
            }
            None => { let n = buf.len(); line.extend_from_slice(buf); r.consume(n); }
        }
    }
    f(&String::from_utf8_lossy(&line));
    Ok(())
}

/// Reads line by line; holds nothing but the entries.
pub fn parse(input: impl Read) -> Result<ParseResult> {
    let mut entries = Vec::new();
    let mut skipped = 0;
    let mut header = HashMap::new(); // #EXTM3U catch-up defaults
    let mut pending: Option<(String, HashMap<String, String>)> = None;
    let mut headers = Headers::new(); // of the pending entry
    // #KODIPROP lines may come before or after #EXTINF, so they last until the next address.
    let (mut drm_type, mut drm_key) = (None::<String>, None::<String>);
    let mut prop_headers = Headers::new();
    lines(BufReader::new(input), |raw| {
        let line = ktrim(raw.strip_prefix('\u{feff}').unwrap_or(raw));
        if line.is_empty() {
        } else if after(line, "#EXTINF").is_some() {
            if pending.is_some() { skipped += 1; }
            let (name, attrs) = extinf(line);
            headers.clear();
            // Some playlists (iptv-org) put the headers in the #EXTINF line itself.
            if let Some(v) = attrs.get("http-user-agent").or_else(|| attrs.get("user-agent")) { put(&mut headers, "User-Agent", v); }
            if let Some(v) = attrs.get("http-referrer").or_else(|| attrs.get("http-referer")) { put(&mut headers, "Referer", v); }
            pending = Some((name, attrs));
        } else if after(line, "#EXTM3U").is_some() {
            for m in ATTR.captures_iter(line) {
                let k = m[1].to_lowercase();
                if CATCHUP_KEYS.contains(&k.as_str()) { header.insert(k, m[2].to_string()); }
            }
        } else if let Some(o) = after(line, "#EXTVLCOPT:") {
            let (k, v) = option(o);
            match k.as_str() { "http-user-agent" => put(&mut headers, "User-Agent", v), "http-referrer" | "http-referer" => put(&mut headers, "Referer", v), _ => {} }
        } else if let Some(o) = after(line, "#KODIPROP:") {
            let (k, v) = option(o);
            match k.as_str() {
                "inputstream.adaptive.license_type" => drm_type = Some(v.into()),
                "inputstream.adaptive.license_key" => drm_key = Some(v.into()),
                // Kodi 21: keysystem|key-or-url|headers
                "inputstream.adaptive.drm_legacy" => {
                    let mut p = v.splitn(2, '|');
                    drm_type = p.next().map(String::from);
                    drm_key = p.next().map(String::from);
                }
                "inputstream.adaptive.stream_headers" => for (k, v) in split_stream_headers(&format!("|{v}")).1 { put(&mut prop_headers, &k, &v); },
                "inputstream.adaptive.manifest_type" => { let v = v.to_lowercase(); if v == "mpd" || v == "hls" { put(&mut prop_headers, MANIFEST_TYPE, &v); } }
                _ => {}
            }
        } else if !line.starts_with('#') {
            if let Some((name, mut attrs)) = pending.take() {
                let drm = drm_type.take().filter(|t| !blank(t)).map(|r#type| Drm { r#type, key: drm_key.take().filter(|k| !blank(k)) });
                for (k, v) in &header { attrs.entry(k.clone()).or_insert_with(|| v.clone()); }
                let mut all = prop_headers.clone();
                for (k, v) in &headers { put(&mut all, k, v); }
                entries.push(Entry { name, attrs, url: add_stream_headers(line, &all), drm });
                headers.clear();
            }
            (drm_type, drm_key) = (None, None);
            prop_headers.clear();
        }
    })?;
    if pending.is_some() { skipped += 1; }
    Ok(ParseResult { entries, skipped })
}

/// `#EXTINF:-1 key="v, w" …,Display Name`: the name starts after the first comma outside quotes.
fn extinf(line: &str) -> (String, HashMap<String, String>) {
    let mut quoted = false;
    let comma = line.bytes().position(|b| { if b == b'"' { quoted = !quoted; } b == b',' && !quoted });
    let (head, name) = comma.map_or((line, ""), |i| (&line[..i], ktrim(&line[i + 1..])));
    let attrs: HashMap<_, _> = ATTR.captures_iter(head).map(|m| (m[1].to_lowercase(), m[2].to_string())).collect();
    let name = if name.is_empty() { attrs.get("tvg-name").cloned().unwrap_or_default() } else { name.into() };
    (name, attrs)
}

/// (days of catch-up, packed "type|template") of an entry.
pub fn catch_up(e: &Entry) -> (Option<i64>, Option<String>) { catch_up_attrs(&e.attrs) }

pub fn classify(e: &Entry) -> Kind {
    let link = e.url.split('|').next().unwrap_or_default();
    let lower = link.split(['?', '#']).next().unwrap_or_default().to_lowercase();
    // #225: Stalker playlists turned into M3U link films as ".../movie.php?...&type=movie".
    let query = link.split_once('?').map_or(String::new(), |q| q.1.to_lowercase());
    let has = |p: &str| query.split('&').any(|q| q == p);
    if has("type=series") { Kind::Series } // before the path: those playlists link episodes as movie.php?...&type=series too
    else if lower.contains("/movie/") || lower.ends_with("/movie.php") || has("type=movie") || has("type=vod") { Kind::Movie }
    else if lower.contains("/series/") || lower.ends_with("/series.php") { Kind::Series }
    else if lower.rsplit('/').next().and_then(|f| f.rsplit_once('.')).is_some_and(|f| VOD_EXT.contains(&f.1)) { Kind::Movie }
    else { Kind::Live }
}

pub fn season_episode(title: &str) -> Option<(i64, i64)> {
    let m = SXXEYY.captures(title)?;
    Some((m[1].parse().ok()?, m[2].parse().ok()?))
}
/// The title before the SxxEyy marker, e.g. "Harbour Lights" for "Harbour Lights S02E04".
pub fn series_title(title: &str) -> Option<String> {
    let before = &title[..SXXEYY.find(title)?.start()];
    Some(ktrim(ktrim(before).trim_end_matches(['-', '|', ':', '.'])).to_string()).filter(|t| !t.is_empty())
}

/// The show's name; an episode called only "Season 1 E01 - …" (#225) has it in its group.
fn show_title(e: &Entry, kind: Kind) -> Option<String> {
    series_title(&e.name).or_else(|| e.filled("group-title").filter(|_| kind == Kind::Series && season_episode(&e.name).is_some()).map(String::from))
}

struct Catalogue { live: Vec<Entry>, movies: Vec<Entry>, series: Vec<SeriesDetail>, skipped: usize }

fn build(parsed: ParseResult) -> Catalogue {
    let (mut live, mut movies) = (Vec::new(), Vec::new());
    let mut shows: Vec<(String, Vec<Entry>)> = Vec::new(); // in the order first seen
    let mut at: HashMap<String, usize> = HashMap::new();
    for e in parsed.entries {
        let kind = classify(&e);
        if kind == Kind::Live { live.push(e); continue; }
        let Some(title) = show_title(&e, kind).or_else(|| (kind == Kind::Series).then(|| e.name.clone())) else { movies.push(e); continue };
        let id = format!("series:{}", ktrim(&title).to_lowercase());
        let i = *at.entry(id.clone()).or_insert_with(|| { shows.push((id, Vec::new())); shows.len() - 1 });
        shows[i].1.push(e);
    }
    let series = shows.into_iter().map(|(id, eps)| {
        let first = &eps[0];
        let series = Series {
            remote_id: id, category_remote_id: first.group(), name: show_title(first, classify(first)).unwrap_or_else(|| first.name.clone()),
            poster: first.attr("tvg-logo").map(String::from), ..Default::default()
        };
        let mut seen = HashSet::new();
        let mut episodes: Vec<_> = eps.iter().filter(|e| seen.insert(e.key())).enumerate().map(|(i, e)| {
            let (season, number) = season_episode(&e.name).unwrap_or((1, i as i64 + 1));
            Episode { remote_id: e.key().into(), season, number, title: e.name.clone(), thumb: e.attr("tvg-logo").map(String::from), stream_url: e.url.clone(), ..Default::default() }
        }).collect();
        episodes.sort_by_key(|e| (e.season, e.number));
        SeriesDetail { series, episodes, ..Default::default() }
    }).collect();
    Catalogue { live, movies, series, skipped: parsed.skipped }
}

fn categories<'a>(groups: impl Iterator<Item = Option<&'a str>>, kind: Kind) -> Vec<Category> {
    let mut seen = HashSet::new();
    groups.flatten().filter(|g| !blank(g) && seen.insert(*g)).map(|g| Category { remote_id: g.into(), name: g.into(), kind }).collect()
}

/// The playlist is read once per instance (one instance per update).
pub struct M3uSource { url: String, epg_urls: Vec<String>, http: Arc<Http>, user_agent: Option<String>, cached: Mutex<Option<Arc<Catalogue>>> }

impl M3uSource {
    /// `url` is a web address, a `file:` address or a full path.
    pub fn new(url: impl Into<String>, epg_urls: Vec<String>, http: Arc<Http>, user_agent: Option<String>) -> Self {
        Self { url: url.into(), epg_urls, http, user_agent, cached: Default::default() }
    }

    fn open(&self) -> Result<Box<dyn Read>> {
        let url = self.url.trim();
        let file = url::Url::parse(url).ok().filter(|u| u.scheme() == "file").and_then(|u| u.to_file_path().ok())
            .or_else(|| Path::new(url).is_absolute().then(|| url.into()));
        Ok(match file {
            Some(f) => Box::new(std::fs::File::open(f).map_err(|_| Error::data("The playlist file couldn't be opened"))?),
            None => Box::new(self.http.get(url, &Req { user_agent: self.user_agent.as_deref(), ..Default::default() })?.reader()),
        })
    }

    fn fetch(&self) -> Result<ParseResult> {
        let mut r = self.open()?;
        let mut head = Vec::new();
        (&mut r).take(2).read_to_end(&mut head)?;
        let gzip = head == [0x1f, 0x8b];
        let mut r: Box<dyn Read> = Box::new(std::io::Cursor::new(head).chain(r));
        if gzip { r = Box::new(flate2::read::MultiGzDecoder::new(r)); }
        let mut head = Vec::new();
        (&mut r).take(512).read_to_end(&mut head)?;
        // A web page parses as an empty playlist; refuse it instead (wrong address, or a block page on this network).
        if String::from_utf8_lossy(&head).trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n']).starts_with('<') { return Err(web_page()); }
        parse(std::io::Cursor::new(head).chain(r))
    }

    fn catalogue(&self) -> Result<Arc<Catalogue>> {
        let mut cached = self.cached.lock().unwrap();
        if let Some(c) = &*cached { return Ok(c.clone()); }
        let mut got = self.fetch()?;
        // Ids are addresses too, so the login comes out before anything is made from them.
        if let Some(l) = m3u_login(&self.url) { for e in &mut got.entries {
            e.url = without_login(&e.url, &l);
            if let Some(s) = e.attrs.get_mut("catchup-source") { *s = without_login(s, &l); }
            // shortcut: a logo behind the login isn't shown, as it would be saved with it; stand-ins need every picture to know its playlist.
            if e.attrs.get("tvg-logo").is_some_and(|s| without_login(s, &l) != *s) { e.attrs.remove("tvg-logo"); }
        } }
        let c = Arc::new(build(got));
        *cached = Some(c.clone());
        Ok(c)
    }
}

impl PlaylistSource for M3uSource {
    fn live_categories(&self) -> Result<Vec<Category>> { Ok(categories(self.catalogue()?.live.iter().map(|e| e.attr("group-title")), Kind::Live)) }

    fn live_channels(&self) -> Result<Vec<Channel>> {
        let c = self.catalogue()?;
        let mut first_in: HashMap<&str, &str> = HashMap::new();
        Ok(c.live.iter().map(|e| {
            let group = e.filled("group-title");
            let (key, here) = (e.key(), group.unwrap_or_default());
            let (archive_days, catchup_source) = catch_up(e);
            Channel {
                // A link listed again in another category is a channel there too; the first keeps the plain key, and so the user's data.
                remote_id: if *first_in.entry(key).or_insert(here) == here { key.into() } else { format!("{key}#in={here}") },
                category_remote_id: group.map(String::from),
                name: e.name.clone(),
                logo: e.filled("tvg-logo").map(String::from),
                number: e.attr("tvg-chno").and_then(|n| n.parse::<i32>().ok()).map(i64::from),
                tvg_id: e.filled("tvg-id").map(String::from),
                stream_url: e.url.clone(),
                drm: e.drm.clone(),
                archive_days,
                catchup_source,
            }
        }).collect())
    }

    fn vod_categories(&self) -> Result<Vec<Category>> { Ok(categories(self.catalogue()?.movies.iter().map(|e| e.attr("group-title")), Kind::Movie)) }
    fn movies(&self, _: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { Ok(self.catalogue()?.movies.iter().map(Entry::movie).collect()) }

    fn movie_detail(&self, id: &str) -> Result<MovieDetail> {
        // The id is an address, which can hold the login: it stays out of the message.
        let c = self.catalogue()?;
        let e = c.movies.iter().find(|e| e.key() == id).ok_or_else(|| Error::data("That film isn't in the playlist"))?;
        Ok(MovieDetail { movie: e.movie(), ..Default::default() })
    }

    fn series_categories(&self) -> Result<Vec<Category>> {
        Ok(categories(self.catalogue()?.series.iter().map(|s| s.series.category_remote_id.as_deref()), Kind::Series))
    }
    fn series(&self, _: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { Ok(self.catalogue()?.series.iter().map(|s| s.series.clone()).collect()) }
    fn series_detail(&self, id: &str) -> Result<SeriesDetail> {
        self.catalogue()?.series.iter().find(|s| s.series.remote_id == id).cloned().ok_or_else(|| Error::data("That series isn't in the playlist"))
    }

    fn epg_urls(&self) -> Vec<String> { self.epg_urls.clone() }
    fn skipped(&self) -> usize { self.cached.lock().unwrap().as_ref().map_or(0, |c| c.skipped) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::testing::{Answer, Server};
    use crate::secrets::{Login, with_login};
    use crate::source::stream_headers::{split_stream_headers, stream_request};

    fn parse_str(t: &str) -> ParseResult { parse(t.as_bytes()).unwrap() }
    fn one(t: &str) -> Entry { let mut e = parse_str(t).entries; assert_eq!(e.len(), 1); e.remove(0) }
    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> { v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() }
    fn split(u: &str) -> (&str, Vec<(String, String)>) { split_stream_headers(u) }

    #[test] fn parses_attributes() {
        let e = one("#EXTM3U\n#EXTINF:-1 tvg-id=\"bbc1.uk\" tvg-logo=\"http://x/l.png\" group-title=\"UK, News\",BBC One HD\nhttp://h/u/p/1\n");
        assert_eq!(e.attr("group-title"), Some("UK, News"));
        assert_eq!(e.attr("tvg-id"), Some("bbc1.uk"));
        assert_eq!(e.attr("tvg-logo"), Some("http://x/l.png"));
        assert_eq!((e.name.as_str(), e.url.as_str()), ("BBC One HD", "http://h/u/p/1"));
    }
    #[test] fn handles_bom_and_crlf() {
        let r = parse(&include_bytes!("../../tests/data/m3u/bom_crlf.m3u")[..]).unwrap();
        assert_eq!(r.entries.len(), 2);
        assert_eq!(r.entries[0].name, "Alpha");
        assert_eq!(r.entries[1].url, "http://h/u/p/2");
        assert_eq!(r.skipped, 0);
    }
    #[test] fn lone_cr_line_ends_and_bad_bytes() {
        let r = parse(&b"#EXTM3U\r#EXTINF:-1,A\xff B\rhttp://h/1\r"[..]).unwrap();
        assert_eq!((r.entries[0].name.as_str(), r.entries[0].url.as_str()), ("A\u{fffd} B", "http://h/1"));
    }
    #[test] fn display_name_may_contain_commas() {
        let e = one("#EXTM3U\n#EXTINF:-1 group-title=\"Films, UK\",Lock, Stock and Two Smoking Barrels\nhttp://h/movie/u/p/7.mkv\n");
        assert_eq!(e.attr("group-title"), Some("Films, UK"));
        assert_eq!(e.name, "Lock, Stock and Two Smoking Barrels");
    }
    #[test] fn missing_attributes_ok() {
        let e = one("#EXTM3U\n#EXTINF:-1,Plain Name\nhttp://h/u/p/9\n");
        assert!(e.attrs.is_empty());
        assert_eq!(e.name, "Plain Name");
    }
    #[test] fn skips_malformed() {
        let r = parse_str("#EXTM3U\n#EXTINF:-1,No Url\n#EXTINF:-1,Good\nhttp://h/u/p/2\n");
        assert_eq!(r.skipped, 1);
        assert_eq!(r.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Good"]);
    }
    #[test] fn skips_trailing_entry_without_url() {
        let r = parse_str("#EXTM3U\n#EXTINF:-1,Good\nhttp://h/u/p/2\n#EXTINF:-1,Dangling\n");
        assert_eq!((r.skipped, r.entries.len()), (1, 1));
    }
    #[test] fn classifies() {
        let k = |url: &str| classify(&Entry { name: "x".into(), url: url.into(), ..Default::default() });
        assert_eq!(k("http://h/movie/u/p/1.mkv"), Kind::Movie);
        assert_eq!(k("http://h/series/u/p/2.mp4"), Kind::Series);
        assert_eq!(k("http://h/u/p/3"), Kind::Live);
        assert_eq!(k("http://h/x/film.mp4"), Kind::Movie);
        assert_eq!(k("http://h/live/u/p/4.ts"), Kind::Live);
        assert_eq!(k("http://h/u/p/5.m3u8?token=a.mp4x"), Kind::Live);
        assert_eq!(k("http://h/play/movie.php?mac=00:1A&stream=1041057.mkv&play_token=d2&type=movie&sn2="), Kind::Movie);
        assert_eq!(k("http://h/play/series.php?mac=00:1A&stream=9.mkv&type=series"), Kind::Series);
        assert_eq!(k("http://h/play/movie.php?mac=00:1B&stream=2135204.mkv&play_token=8Q&type=series"), Kind::Series);
        assert_eq!(k("http://h/play/live.php?mac=00:1A&stream=106803&extension=ts&play_token=aO"), Kind::Live);
    }
    #[test] fn season_and_episode() {
        assert_eq!(season_episode("Harbour Lights S02E04"), Some((2, 4)));
        assert_eq!(season_episode("s1 e12"), Some((1, 12)));
        assert_eq!(season_episode("Season 1 E01 - Camp Crystal"), Some((1, 1)));
        assert_eq!(season_episode("News"), None);
        assert_eq!(series_title("Harbour Lights - S02E04").as_deref(), Some("Harbour Lights"));
    }
    #[test] fn extvlcopt_headers_ride_on_the_url() {
        let e = parse_str("#EXTM3U\n#EXTINF:-1 group-title=\"News\",A\n#EXTVLCOPT:http-user-agent=Mozilla/5.0\n#EXTVLCOPT:http-referrer=https://site/\nhttp://h/a.m3u8\n#EXTINF:-1,B\nhttp://h/b.m3u8").entries;
        assert_eq!(split(&e[0].url), ("http://h/a.m3u8", pairs(&[("User-Agent", "Mozilla/5.0"), ("Referer", "https://site/")])));
        assert_eq!(e[1].url, "http://h/b.m3u8");
    }
    #[test] fn extinf_header_attributes_ride_on_the_url() {
        let e = one("#EXTM3U\n#EXTINF:-1 http-user-agent=\"Mozilla/5.0 (X11, Linux)\" http-referrer=\"https://s/\" group-title=\"Sports\",C\nhttp://h/c.m3u8");
        assert_eq!(split(&e.url), ("http://h/c.m3u8", pairs(&[("User-Agent", "Mozilla/5.0 (X11, Linux)"), ("Referer", "https://s/")])));
        assert_eq!(e.name, "C");
    }
    fn cu(t: &str) -> (Option<i64>, Option<String>) { catch_up(&one(t)) }
    fn got(d: Option<i64>, p: Option<&str>) -> (Option<i64>, Option<String>) { (d, p.map(String::from)) }
    #[test] fn catch_up_attributes_per_channel() {
        assert_eq!(cu("#EXTM3U\n#EXTINF:-1 CATCHUP=\"append\" catchup-source=\"?utc={utc}\" catchup-days=\"3\",A\nhttp://h/1\n"), got(Some(3), Some("append|?utc={utc}")));
    }
    #[test] fn catch_up_days_fallbacks_and_defaults() {
        assert_eq!(cu("#EXTM3U\n#EXTINF:-1 tvg-rec=\"5\",A\nhttp://h/1\n"), got(Some(5), None));
        assert_eq!(cu("#EXTM3U\n#EXTINF:-1 timeshift=\"2\",A\nhttp://h/1\n"), got(Some(2), None));
        assert_eq!(cu("#EXTM3U\n#EXTINF:-1 catchup=\"shift\",A\nhttp://h/1\n"), got(Some(7), Some("shift|")));
    }
    #[test] fn catch_up_header_defaults_yield_to_the_channel() {
        let es = parse_str("#EXTM3U catchup=\"shift\" catchup-days=\"4\"\n#EXTINF:-1,A\nhttp://h/1\n#EXTINF:-1 catchup=\"flussonic\" catchup-days=\"1\",B\nhttp://h/2\n").entries;
        assert_eq!(catch_up(&es[0]), got(Some(4), Some("shift|")));
        assert_eq!(catch_up(&es[1]), got(Some(1), Some("flussonic|")));
    }
    #[test] fn no_catch_up_means_none() { assert_eq!(cu("#EXTM3U\n#EXTINF:-1 tvg-id=\"x\",A\nhttp://h/1\n"), got(None, None)) }

    // DrmTest, the reading half.
    #[test] fn kodiprop_before_and_after_extinf() {
        let e = parse_str("#EXTM3U\n#KODIPROP:inputstream.adaptive.license_type=clearkey\n#KODIPROP:inputstream.adaptive.license_key=0123:fedc\n#EXTINF:-1,One\nhttps://a/one.mpd\n#EXTINF:-1,Two\n#KODIPROP:inputstream.adaptive.license_type=com.widevine.alpha\n#KODIPROP:inputstream.adaptive.license_key=https://lic/wv?x=1|X-Token=abc&User-Agent=Foo\nhttps://a/two.mpd\n#EXTINF:-1,Plain\nhttps://a/three.m3u8").entries;
        assert_eq!(e[0].drm, Some(Drm { r#type: "clearkey".into(), key: Some("0123:fedc".into()) }));
        assert_eq!(e[0].url, "https://a/one.mpd");
        assert_eq!(e[1].drm, Some(Drm { r#type: "com.widevine.alpha".into(), key: Some("https://lic/wv?x=1|X-Token=abc&User-Agent=Foo".into()) }));
        assert_eq!(e[2].drm, None);
    }
    #[test] fn drm_legacy_and_stream_headers() {
        let e = one("#EXTINF:-1,One\n#KODIPROP:inputstream.adaptive.drm_legacy=org.w3.clearkey|0123:fedc\n#KODIPROP:inputstream.adaptive.stream_headers=User-Agent=Box%201&Referer=https://r/\nhttps://a/one.mpd");
        assert_eq!(e.drm.unwrap().r#type, "org.w3.clearkey");
        assert_eq!(split(&e.url), ("https://a/one.mpd", pairs(&[("User-Agent", "Box 1"), ("Referer", "https://r/")])));
    }
    #[test] fn kodi_props_reach_a_link_with_headers_of_its_own() {
        let url = |props: &str, link: &str| one(&format!("#EXTM3U\n#EXTINF:-1,A\n{props}\n{link}")).url;
        let both = "#KODIPROP:inputstream.adaptive.manifest_type=MPD\n#KODIPROP:inputstream.adaptive.stream_headers=User-Agent=Box%201&Referer=https://r/";
        let r = stream_request(&url(both, "https://a/play|User-Agent=Own"), None, None);
        assert_eq!((r.url.as_str(), r.manifest_type.as_deref()), ("https://a/play", Some("mpd")));
        assert_eq!(r.headers, pairs(&[("User-Agent", "Own"), ("Referer", "https://r/")]));
        assert_eq!(url("#KODIPROP:inputstream.adaptive.manifest_type=ism", "https://a/play|User-Agent=Own%20x"), "https://a/play|User-Agent=Own%20x");
    }

    // M3uSourceTest
    fn serve(body: impl Into<Vec<u8>>) -> Server { let b = body.into(); Server::new(move |_, all| if all.contains("UA/bad") { Answer::status(500) } else { b.clone().into() }) }
    fn source(url: String, ua: Option<&str>) -> M3uSource { M3uSource::new(url, vec!["http://e/epg.xml".into()], Default::default(), ua.map(String::from)) }
    fn from(s: &Server) -> M3uSource { source(format!("{}/list.m3u", s.base), None) }
    fn none<T>(_: &[T]) {}

    const PLAYLIST: &str = "#EXTM3U\n#EXTINF:-1 tvg-id=\"bbc1.uk\" tvg-chno=\"101\" group-title=\"UK\",BBC One\nhttp://h/u/p/1\n#EXTINF:-1 group-title=\"Films\",Big Film\nhttp://h/movie/u/p/10.mkv\n#EXTINF:-1 group-title=\"Drama\",Harbour Lights S01E02\nhttp://h/series/u/p/21.mp4\n#EXTINF:-1 group-title=\"Drama\",Harbour Lights S01E01\nhttp://h/series/u/p/20.mp4\n#EXTINF:-1 group-title=\"Drama\",Standalone Special\nhttp://h/series/u/p/30.mp4\n";

    #[test] fn splits_kinds_and_groups_series() {
        let s = Server::new(|_, all| if all.contains("UA/1") { PLAYLIST.into() } else { Answer::status(400) });
        let src = source(format!("{}/list.m3u", s.base), Some("UA/1"));
        let ch = src.live_channels().unwrap();
        assert_eq!(ch.len(), 1);
        assert_eq!((ch[0].number, ch[0].tvg_id.as_deref()), (Some(101), Some("bbc1.uk")));
        assert_eq!(src.movies(&mut none).unwrap()[0].name, "Big Film");
        let series = src.series(&mut none).unwrap();
        assert_eq!(series.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Harbour Lights", "Standalone Special"]);
        let d = src.series_detail(&series[0].remote_id).unwrap();
        assert_eq!(d.episodes.iter().map(|e| (e.season, e.number)).collect::<Vec<_>>(), [(1, 1), (1, 2)]);
        assert_eq!(src.series_categories().unwrap().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Drama"]);
        assert_eq!(src.live_categories().unwrap()[0].name, "UK");
        assert_eq!(src.movie_detail("http://h/movie/u/p/10.mkv").unwrap().movie.name, "Big Film");
        assert_eq!(src.epg_urls(), ["http://e/epg.xml"]);
        assert_eq!(s.seen.lock().unwrap().len(), 1);
    }
    #[test] fn a_channel_listed_in_two_categories_shows_in_both() {
        let ch = |g: &str| format!("#EXTINF:-1 group-title=\"{g}\",BBC One\nhttp://h/live/1.ts\n");
        let s = serve(format!("#EXTM3U\n{}{}{}{}", ch("UK"), ch("UK"), ch("Favourites"), ch("Favourites")));
        let l = from(&s).live_channels().unwrap();
        let mut ids: Vec<_> = l.iter().map(|c| (c.remote_id.as_str(), c.category_remote_id.as_deref().unwrap())).collect();
        ids.dedup();
        assert_eq!(ids, [("http://h/live/1.ts", "UK"), ("http://h/live/1.ts#in=Favourites", "Favourites")]);
        assert!(l.iter().all(|c| c.stream_url == "http://h/live/1.ts"));
    }
    #[test] fn duplicate_episode_urls_appear_once() {
        let s = serve(format!("{PLAYLIST}\n#EXTINF:-1 group-title=\"Drama\",Harbour Lights S01E01\nhttp://h/series/u/p/20.mp4\n"));
        let src = from(&s);
        let id = src.series(&mut none).unwrap()[0].remote_id.clone();
        let eps = src.series_detail(&id).unwrap().episodes;
        assert_eq!(eps.iter().map(|e| e.remote_id.as_str()).collect::<Vec<_>>(), ["http://h/series/u/p/20.mp4", "http://h/series/u/p/21.mp4"]);
    }
    #[test] fn converted_stalker_episodes_are_one_show() {
        let ep = |n| format!("#EXTINF:3350 group-title=\"SERIE - Crystal Lake (2026)\",Season 1 E0{n} - Part {n}\nhttp://h/play/movie.php?stream={n}.mkv&type=series\n");
        let s = serve(format!("#EXTM3U\n{}{}", ep(1), ep(2)));
        let src = from(&s);
        assert!(src.movies(&mut none).unwrap().is_empty());
        let series = src.series(&mut none).unwrap();
        assert_eq!(series.len(), 1);
        assert_eq!(series[0].name, "SERIE - Crystal Lake (2026)");
        assert_eq!(src.series_detail(&series[0].remote_id).unwrap().episodes.iter().map(|e| (e.season, e.number)).collect::<Vec<_>>(), [(1, 1), (1, 2)]);
    }
    #[test] fn header_suffix_is_not_part_of_the_sync_key() {
        let s = serve("#EXTM3U\n#EXTINF:-1 http-user-agent=\"UA/2\" group-title=\"News\",A\nhttp://h/live/a.m3u8\n#EXTINF:-1,F\nhttp://h/f.mp4|Referer=https://s/\n");
        let src = from(&s);
        let ch = src.live_channels().unwrap();
        assert_eq!((ch[0].remote_id.as_str(), ch[0].stream_url.as_str()), ("http://h/live/a.m3u8", "http://h/live/a.m3u8|User-Agent=UA%2F2"));
        assert_eq!(src.movies(&mut none).unwrap()[0].remote_id, "http://h/f.mp4");
    }
    #[test] fn live_channels_carry_catch_up() {
        let s = serve("#EXTM3U catchup=\"append\" catchup-source=\"?utc={utc}\"\n#EXTINF:-1 catchup-days=\"2\",A\nhttp://h/1\n#EXTINF:-1,B\nhttp://h/2\n");
        let ch = from(&s).live_channels().unwrap();
        assert_eq!((ch[0].archive_days, ch[0].catchup_source.as_deref(), ch[1].archive_days), (Some(2), Some("append|?utc={utc}"), Some(7)));
    }

    #[test] fn a_gzipped_file_is_read() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("list.m3u.gz");
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), Default::default());
        gz.write_all(PLAYLIST.as_bytes()).unwrap();
        std::fs::write(&path, gz.finish().unwrap()).unwrap();
        for u in [path.to_str().unwrap().to_string(), url::Url::from_file_path(&path).unwrap().to_string()] {
            assert_eq!(source(u, None).live_channels().unwrap().len(), 1);
        }
    }
    #[test] fn a_web_page_an_error_and_a_missing_file_are_refused_without_the_login() {
        let page = serve("\u{feff}\r\n <html>blocked</html>");
        let e = from(&page).live_channels().unwrap_err();
        assert!(e.to_string().contains("web page"));
        let err = source(format!("{}/get.php?password=S3cretPw", page.base), Some("UA/bad")).live_channels().unwrap_err();
        assert_eq!(err, Error::Http(500));
        let gone = source("/nowhere/S3cretPw.m3u".into(), None).live_channels().unwrap_err();
        assert!(!gone.to_string().contains("S3cretPw"));
    }
    #[test] fn a_download_cut_short_fails() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/l.m3u", l.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut s = l.accept().unwrap().0;
            let _ = s.read(&mut [0; 4096]);
            let _ = write!(s, "HTTP/1.1 200 X\r\nContent-Length: 5000\r\nConnection: close\r\n\r\n{PLAYLIST}");
        });
        assert!(source(url, None).live_channels().is_err());
    }
    #[test] fn a_login_is_in_nothing_that_is_saved() {
        let s = Server::new(|_, _| "#EXTM3U\n#EXTINF:-1 catchup=\"default\" catchup-days=\"3\" catchup-source=\"http://h/timeshift/al/s3/{duration}/{Y}-{m}-{d}:{H}-{M}/1.ts\" tvg-logo=\"http://h/logo/al/s3/1.png\",One\nhttp://h/live/al/s3/1.ts\n#EXTINF:-1 tvg-logo=\"http://cdn/2.png\",Two\nhttp://h/live/al/s3/2.ts\n".into());
        let c = M3uSource::new(format!("{}/get.php?username=al&password=s3", s.base), vec![], Default::default(), None).live_channels().unwrap();
        assert!(!format!("{c:?}").contains("s3"), "{c:?}");
        assert_eq!((c[0].logo.as_deref(), c[1].logo.as_deref()), (None, Some("http://cdn/2.png")));
        let l = Login::new("al", "s3");
        assert_eq!(with_login(c[0].catchup_source.as_deref().unwrap().split_once('|').unwrap().1, Some(&l)), "http://h/timeshift/al/s3/{duration}/{Y}-{m}-{d}:{H}-{M}/1.ts");
        let u = crate::source::m3u_catchup::url(&c[0].stream_url, c[0].catchup_source.as_deref(), 1_700_000_000_000, 1_700_003_600_000, 1_700_100_000_000).unwrap();
        assert!(with_login(&u, Some(&l)).starts_with("http://h/timeshift/al/s3/"), "{u}");
    }
}
