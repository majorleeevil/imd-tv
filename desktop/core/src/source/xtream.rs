//! Xtream Codes `player_api.php`. The login is checked once, on first use.
use super::{PlaylistSource, server_zone::{Zone, server_zone}, stream_headers::{is_space, ktrim, web_page}};
use crate::{Error, Result, http::{Http, Req}, model::*, secrets::{PASS_TOKEN, USER_TOKEN, enc_query}};
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use serde::de::{Deserializer as _, SeqAccess, Visitor};
use serde_json::Value;
use std::{collections::HashSet, io::{BufRead, BufReader, Read}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}};

// OkHttp's path segments, so saved links are the same as 1.5's. Unlike a path in general, [ and ] stay.
const SEGMENT: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'<').add(b'>').add(b'^').add(b'`').add(b'{').add(b'}').add(b'|').add(b'/').add(b'\\').add(b'?').add(b'#').add(b'%');

pub(super) fn add_segments(url: &mut String, segments: &[&str]) {
    for s in segments { url.push('/'); url.extend(utf8_percent_encode(s, SEGMENT)); }
}
pub(super) fn add_query(url: &mut String, params: &[(&str, &str)]) {
    for (i, (k, v)) in params.iter().enumerate() {
        url.push(if i == 0 { '?' } else { '&' });
        url.push_str(&format!("{}={}", enc_query(k), enc_query(v)));
    }
}

/// A value as text, as lenient as panels need: none for null, "", "null", an object or a list.
fn text(v: &Value) -> Option<String> {
    let s = match v { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), Value::Bool(b) => b.to_string(), _ => return None };
    Some(ktrim(&s).to_string()).filter(|s| !s.is_empty() && s != "null")
}
fn field(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(text) }
fn to_int(s: String) -> Option<i64> { s.parse::<i32>().ok().or_else(|| s.parse::<f64>().ok().map(|d| d as i32)).map(i64::from) }
fn int(v: &Value, k: &str) -> Option<i64> { field(v, k).and_then(to_int) }
fn double(v: &Value, k: &str) -> Option<f64> { field(v, k)?.parse().ok() }

/// The leading four-digit year of "2019-04-01" or "2019".
fn year_of(s: Option<&str>) -> Option<i64> {
    let y: String = s?.trim_start_matches(is_space).chars().take(4).collect();
    (y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit())).then(|| y.parse().ok())?
}
/// A rating; "N/A" and the like are none.
fn quick_double(s: &str) -> Option<f64> { if s.starts_with(|c: char| c.is_ascii_digit() || "-+.".contains(c)) { s.parse().ok() } else { None } }
/// Unix seconds as text; 0 or junk = none.
fn unix_ms(s: Option<&str>) -> Option<i64> { ktrim(s?).parse::<i64>().ok().filter(|t| *t > 0).map(|t| t.saturating_mul(1000)) }

/// The first address of a `backdrop_path`, which may be text, a list or nothing.
fn first_url(v: &Value) -> Option<String> { match v { Value::Array(a) => a.iter().find_map(text), v => text(v) } }

/// Some panels send bytes that aren't UTF-8 and bare control characters inside text. 1.5 reads them; serde_json wouldn't.
struct Cleaned<R> { inner: R, out: Vec<u8>, at: usize, quoted: bool, escaped: bool }

impl<R: BufRead> Cleaned<R> {
    fn new(inner: R) -> Self { Self { inner, out: Vec::new(), at: 0, quoted: false, escaped: false } }
    /// The next stretch up to a line end or some 8 kB, cut between characters.
    fn refill(&mut self) -> std::io::Result<()> {
        let mut raw = Vec::new();
        (&mut self.inner).take(8192).read_until(b'\n', &mut raw)?;
        while raw.last().is_some_and(|b| *b >= 0x80) {
            let mut next = [0];
            if self.inner.fill_buf()?.first().is_none_or(|b| *b < 0x80 || *b >= 0xc0) { break; }
            self.inner.read_exact(&mut next)?;
            raw.push(next[0]);
        }
        self.out.clear();
        self.at = 0;
        for b in String::from_utf8_lossy(&raw).bytes() {
            if self.quoted && b < 0x20 {
                self.out.extend_from_slice(format!("{}u{b:04x}", if self.escaped { "" } else { "\\" }).as_bytes());
                self.escaped = false;
                continue;
            }
            if self.escaped { self.escaped = false; } else if b == b'\\' { self.escaped = self.quoted; } else if b == b'"' { self.quoted = !self.quoted; }
            self.out.push(b);
        }
        Ok(())
    }
}
impl<R: BufRead> Read for Cleaned<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.at == self.out.len() { self.refill()?; }
        let n = (&self.out[self.at..]).read(buf)?;
        self.at += n;
        Ok(n)
    }
}

/// Every element of a list, one at a time, so a big one is never a tree in memory.
struct Each<F>(F);
impl<'de, F: FnMut(Value) -> Result<()>> Visitor<'de> for Each<F> {
    type Value = Result<()>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("a list") }
    fn visit_seq<A: SeqAccess<'de>>(mut self, mut seq: A) -> std::result::Result<Result<()>, A::Error> {
        let mut done = Ok(());
        while let Some(v) = seq.next_element::<Value>()? { if done.is_ok() { done = (self.0)(v); } }
        Ok(done)
    }
}

/// The next byte that isn't white space, left unread.
fn first_byte(r: &mut impl BufRead) -> std::io::Result<Option<u8>> {
    loop {
        let buf = r.fill_buf()?;
        if buf.is_empty() { return Ok(None); }
        match buf.iter().position(|b| !is_space(*b as char)) {
            Some(i) => { let b = buf[i]; r.consume(i); return Ok(Some(b)); }
            None => { let n = buf.len(); r.consume(n); }
        }
    }
}

/// What the server says about the account.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Account {
    pub auth: Option<i64>,
    pub status: Option<String>,
    pub message: Option<String>,
    pub max_connections: Option<i64>,
    pub active_connections: Option<i64>,
    /// Unix seconds; none = never.
    pub exp_date: Option<String>,
}
fn user_info(v: &Value) -> Option<Account> {
    let u = v.get("user_info").filter(|u| u.is_object())?;
    Some(Account { auth: int(u, "auth"), status: field(u, "status"), message: field(u, "message"), max_connections: int(u, "max_connections"),
        active_connections: int(u, "active_cons"), exp_date: field(u, "exp_date") })
}

struct Live { stream_id: Option<String>, category_id: Option<String>, name: Option<String>, icon: Option<String>, epg_id: Option<String>, num: Option<i64>, archive: Option<i64>, archive_days: Option<i64> }

pub struct XtreamSource {
    /// The server's address as links are built on it; none when it isn't a web address.
    root: Option<String>,
    username: String,
    password: String,
    format: StreamFormat,
    http: Arc<Http>,
    user_agent: Option<String>,
    authenticated: Mutex<bool>,
    /// A category's channels couldn't be asked for.
    missed: AtomicBool,
}

impl XtreamSource {
    pub fn new(base_url: &str, username: impl Into<String>, password: impl Into<String>, format: StreamFormat, http: Arc<Http>, user_agent: Option<String>) -> Self {
        let root = url::Url::parse(ktrim(base_url).trim_end_matches('/')).ok().filter(|u| matches!(u.scheme(), "http" | "https"))
            .map(|u| u[..url::Position::AfterPath].trim_end_matches('/').to_string());
        Self { root, username: username.into(), password: password.into(), format, http, user_agent, authenticated: Default::default(), missed: Default::default() }
    }

    fn root(&self) -> Result<&str> { self.root.as_deref().ok_or_else(|| Error::data("That isn't a web address")) }

    /// Saved with stand-ins for the login; the player fills it in, so the database never holds it.
    fn stream_url(&self, kind: &str, file: &str) -> Result<String> {
        let mut u = self.root()?.to_string();
        add_segments(&mut u, &[kind, USER_TOKEN, PASS_TOKEN, file]);
        Ok(u)
    }

    /// The answer to `action`, as a stream.
    fn ask(&self, action: Option<&str>, params: &[(&str, &str)]) -> Result<impl BufRead + use<>> {
        let mut url = format!("{}/player_api.php", self.root()?);
        let mut query = vec![("username", self.username.as_str()), ("password", self.password.as_str())];
        query.extend(action.map(|a| ("action", a)));
        query.extend_from_slice(params);
        add_query(&mut url, &query);
        let answer = self.http.get(&url, &Req { user_agent: self.user_agent.as_deref(), ..Default::default() })?;
        let mut r = BufReader::new(answer.reader());
        if r.fill_buf()?.starts_with(b"\xef\xbb\xbf") { r.consume(3); }
        // A web page (wrong address, or a block page) instead of JSON.
        if first_byte(&mut r)? == Some(b'<') { return Err(web_page()); }
        Ok(r)
    }
    fn value(&self, action: Option<&str>, params: &[(&str, &str)]) -> Result<Value> {
        let r = BufReader::new(Cleaned::new(self.ask(action, params)?));
        Ok(serde_json::from_reader(r)?)
    }

    fn ensure_auth(&self) -> Result<()> {
        let mut done = self.authenticated.lock().unwrap();
        if *done { return Ok(()); }
        let info = user_info(&self.value(None, &[])?).unwrap_or_default();
        if info.auth != Some(1) {
            // The server's own words may quote the login.
            let clean = |mut s: String| { for l in [&self.username, &self.password] { if !l.is_empty() { s = s.replace(l.as_str(), "…"); } } s };
            return Err(Error::data(match (info.message, info.status) {
                (Some(m), _) => clean(m),
                (None, Some(s)) => clean(format!("Account {s}")),
                _ => "Invalid username or password".into(),
            }));
        }
        *done = true;
        Ok(())
    }

    /// Status, expiry and connections; none when the request fails.
    pub fn account(&self) -> Option<Account> { user_info(&self.value(None, &[]).ok()?) }
    /// The login's stream limit; none when unknown, 0 or the request fails.
    pub fn max_connections(&self) -> Option<i64> { self.account()?.max_connections.filter(|n| *n > 0) }
    /// The zone catch-up start times are in; none when unknown or the request fails.
    pub fn server_time_zone(&self) -> Option<Zone> {
        let v = self.value(None, &[]).ok()?;
        let i = v.get("server_info")?;
        server_zone(field(i, "timezone").as_deref(), field(i, "time_now").as_deref(), field(i, "timestamp_now").and_then(|t| t.parse().ok()))
    }

    /// Each entry of a list; panels sometimes send `{}` or `null` for an empty one.
    fn each(&self, action: &str, params: &[(&str, &str)], f: impl FnMut(Value) -> Result<()>) -> Result<()> {
        self.ensure_auth()?;
        let mut r = self.ask(Some(action), params)?;
        if first_byte(&mut r)? != Some(b'[') { return Ok(()); }
        let r = BufReader::new(Cleaned::new(r));
        serde_json::Deserializer::from_reader(r).deserialize_seq(Each(f))?
    }

    fn object(&self, action: &str, param: (&str, &str)) -> Result<Value> {
        self.ensure_auth()?;
        Some(self.value(Some(action), &[param])?).filter(Value::is_object).ok_or_else(|| Error::data("The answer couldn't be read"))
    }

    fn categories(&self, action: &str, kind: Kind) -> Result<Vec<Category>> {
        let mut out = Vec::new();
        self.each(action, &[], |c| {
            if !c.is_object() { return Err(Error::data("The answer couldn't be read")); }
            if let Some(id) = field(&c, "category_id") { out.push(Category { name: field(&c, "category_name").unwrap_or_else(|| id.clone()), remote_id: id, kind }); }
            Ok(())
        })?;
        Ok(out)
    }

    fn live(&self, params: &[(&str, &str)]) -> Result<Vec<Live>> {
        let mut out = Vec::new();
        self.each("get_live_streams", params, |v| {
            if v.is_object() {
                out.push(Live { stream_id: field(&v, "stream_id"), category_id: field(&v, "category_id"), name: field(&v, "name"), icon: field(&v, "stream_icon"),
                    epg_id: field(&v, "epg_channel_id"), num: int(&v, "num"), archive: int(&v, "tv_archive"), archive_days: int(&v, "tv_archive_duration") });
            }
            Ok(())
        })?;
        Ok(out)
    }

    /// Some panels leave a category's channels (often adult ones) out of the full list and only give them when asked for
    /// that category. Each empty category is asked once.
    fn left_out(&self, all: &[Live]) -> Vec<Live> {
        let have: HashSet<&str> = all.iter().filter_map(|s| s.category_id.as_deref()).collect();
        let mut seen: HashSet<String> = all.iter().filter_map(|s| s.stream_id.clone()).collect();
        // shortcut: at most 40 empty categories asked, so a panel full of empty ones isn't hit hundreds of times; raise if one needs more.
        let missed = |e: Error| { log::info!("a category wasn't given: {e}"); if e.passing() { self.missed.store(true, Relaxed); } };
        let empty = self.live_categories().map_err(missed).unwrap_or_default().into_iter().map(|c| c.remote_id).filter(|id| !have.contains(id.as_str())).take(40);
        let mut out = Vec::new();
        for id in empty {
            for mut s in self.live(&[("category_id", &id)]).map_err(missed).unwrap_or_default() {
                s.category_id.get_or_insert_with(|| id.clone());
                if s.stream_id.as_ref().is_some_and(|i| seen.insert(i.clone())) { out.push(s); }
            }
        }
        out
    }

    fn movie(&self, v: &Value, id: String) -> Result<Movie> {
        Ok(Movie {
            category_remote_id: field(v, "category_id"),
            name: field(v, "name").unwrap_or_else(|| id.clone()),
            poster: field(v, "stream_icon"),
            year: int(v, "year"),
            rating: double(v, "rating"),
            stream_url: Some(self.stream_url("movie", &format!("{id}.{}", field(v, "container_extension").as_deref().unwrap_or("mp4")))?),
            added: unix_ms(field(v, "added").as_deref()),
            remote_id: id,
        })
    }
}

impl PlaylistSource for XtreamSource {
    fn live_categories(&self) -> Result<Vec<Category>> { self.categories("get_live_categories", Kind::Live) }
    fn vod_categories(&self) -> Result<Vec<Category>> { self.categories("get_vod_categories", Kind::Movie) }
    fn series_categories(&self) -> Result<Vec<Category>> { self.categories("get_series_categories", Kind::Series) }

    fn incomplete(&self, kind: Kind) -> bool { kind == Kind::Live && self.missed.load(Relaxed) }

    fn live_channels(&self) -> Result<Vec<Channel>> {
        let mut all = self.live(&[])?;
        all.extend(self.left_out(&all));
        let ext = if self.format == StreamFormat::Hls { "m3u8" } else { "ts" };
        all.into_iter().filter_map(|s| s.stream_id.clone().map(|id| (id, s))).map(|(id, s)| Ok(Channel {
            category_remote_id: s.category_id,
            name: s.name.unwrap_or_else(|| id.clone()),
            logo: s.icon,
            number: s.num,
            tvg_id: s.epg_id,
            stream_url: self.stream_url("live", &format!("{id}.{ext}"))?,
            // Archive on with no length (#75): offered for a week, as for an M3U channel that doesn't say.
            archive_days: (s.archive == Some(1)).then(|| s.archive_days.filter(|d| *d > 0).unwrap_or(7)),
            remote_id: id,
            ..Default::default()
        })).collect()
    }

    fn movies(&self, _: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> {
        let mut out = Vec::new();
        self.each("get_vod_streams", &[], |v| {
            let Some(id) = field(&v, "stream_id") else { return Ok(()) };
            // The big list reads numbers its own way: a year like "2001.0", a rating like "N/A".
            out.push(Movie { year: int(&v, "year"), rating: field(&v, "rating").as_deref().and_then(quick_double), ..self.movie(&v, id)? });
            Ok(())
        })?;
        Ok(out)
    }

    fn movie_detail(&self, id: &str) -> Result<MovieDetail> {
        let r = self.object("get_vod_info", ("vod_id", id))?;
        let info = &r["info"];
        let data = &r["movie_data"];
        let mut movie = self.movie(data, field(data, "stream_id").unwrap_or_else(|| id.into()))?;
        if movie.name == id && let Some(n) = field(info, "name") { movie.name = n; }
        movie.poster = movie.poster.or_else(|| field(info, "movie_image"));
        movie.year = movie.year.or_else(|| year_of(field(info, "releasedate").as_deref()));
        movie.rating = movie.rating.or_else(|| double(info, "rating"));
        Ok(MovieDetail {
            movie,
            backdrop: first_url(&info["backdrop_path"]),
            plot: field(info, "plot"),
            genre: field(info, "genre"),
            director: field(info, "director"),
            cast: field(info, "cast").or_else(|| field(info, "actors")),
            duration_secs: int(info, "duration_secs"),
            height: field(&info["video"], "height").and_then(|h| h.parse::<i32>().ok()).filter(|h| *h > 0).map(i64::from),
        })
    }

    fn series(&self, _: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> {
        let mut out = Vec::new();
        self.each("get_series", &[], |v| {
            if let Some(id) = field(&v, "series_id") {
                out.push(Series {
                    category_remote_id: field(&v, "category_id"),
                    name: field(&v, "name").unwrap_or_else(|| id.clone()),
                    poster: field(&v, "cover"),
                    year: year_of(field(&v, "releaseDate").as_deref()),
                    rating: field(&v, "rating").as_deref().and_then(quick_double),
                    added: unix_ms(field(&v, "last_modified").as_deref()),
                    remote_id: id,
                });
            }
            Ok(())
        })?;
        Ok(out)
    }

    fn series_detail(&self, id: &str) -> Result<SeriesDetail> {
        let r = self.object("get_series_info", ("series_id", id))?;
        let info = &r["info"];
        // `episodes` is normally {"1":[…],"2":[…]} but may be one list, or [] when empty.
        let groups: Vec<(Option<i64>, &Value)> = match &r["episodes"] {
            Value::Object(o) => o.iter().map(|(season, eps)| (season.parse::<i32>().ok().map(i64::from), eps)).collect(),
            list @ Value::Array(_) => vec![(None, list)],
            _ => vec![],
        };
        let mut episodes = Vec::new();
        for (season, list) in groups {
            for e in list.as_array().into_iter().flatten().filter(|e| e.is_object()) {
                let Some(remote_id) = field(e, "id") else { continue };
                let number = int(e, "episode_num");
                episodes.push(Episode {
                    season: int(e, "season").or(season).unwrap_or(1),
                    number: number.unwrap_or(0),
                    title: field(e, "title").unwrap_or_else(|| ktrim(&format!("Episode {}", number.map_or(String::new(), |n| n.to_string()))).into()),
                    plot: field(&e["info"], "plot"),
                    thumb: field(&e["info"], "movie_image"),
                    duration_secs: int(&e["info"], "duration_secs"),
                    stream_url: self.stream_url("series", &format!("{remote_id}.{}", field(e, "container_extension").as_deref().unwrap_or("mp4")))?,
                    remote_id,
                });
            }
        }
        episodes.sort_by_key(|e| (e.season, e.number));
        // Providers sometimes repeat an episode id.
        let mut seen = HashSet::new();
        episodes.retain(|e| seen.insert(e.remote_id.clone()));
        let series = Series {
            remote_id: id.into(),
            category_remote_id: field(info, "category_id"),
            name: field(info, "name").unwrap_or_else(|| id.into()),
            poster: field(info, "cover"),
            year: year_of(field(info, "releaseDate").as_deref()),
            rating: double(info, "rating"),
            added: None,
        };
        Ok(SeriesDetail { series, backdrop: first_url(&info["backdrop_path"]), plot: field(info, "plot"), genre: field(info, "genre"), episodes })
    }

    fn epg_urls(&self) -> Vec<String> {
        self.root.iter().map(|r| {
            let mut u = format!("{r}/xmltv.php");
            add_query(&mut u, &[("username", USER_TOKEN), ("password", PASS_TOKEN)]);
            u
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::testing::{Answer, Server};
    use crate::secrets::{Login, with_login};

    macro_rules! fx { ($n:literal) => { include_str!(concat!("../../tests/data/xtream/", $n)) } }

    fn param(path: &str, name: &str) -> Option<String> {
        url::Url::parse(&format!("http://h{path}")).unwrap().query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
    }
    /// The panel of the Kotlin test; `auth` answers the request without an action.
    fn panel(auth: &'static str, code: u16) -> Server {
        Server::new(move |p, _| {
            if !p.starts_with("/player_api.php?") { return Answer::status(404); }
            match param(p, "action").as_deref() {
                None => Answer { status: code, ..auth.into() },
                Some("get_live_categories") => fx!("live_categories.json").into(),
                Some("get_live_streams") => match param(p, "category_id").as_deref() {
                    None => fx!("live_streams.json").into(),
                    Some("6") => r#"[{"name":"Only per category","stream_id":601},{"name":"BBC One HD","stream_id":101,"category_id":"6"}]"#.into(),
                    _ => "[]".into(),
                },
                Some("get_vod_streams") => fx!("vod_streams.json").into(),
                Some("get_series_info") => fx!("series_info.json").into(),
                _ => "[]".into(),
            }
        })
    }
    fn ok() -> Server { panel(fx!("auth_ok.json"), 200) }
    fn login_source(s: &Server, user: &str, pass: &str, format: StreamFormat) -> XtreamSource {
        XtreamSource::new(&s.base, user, pass, format, Default::default(), None)
    }
    fn source(s: &Server) -> XtreamSource { login_source(s, "u", "p", StreamFormat::Ts) }
    fn channel(s: &Server, id: &str) -> Channel { source(s).live_channels().unwrap().into_iter().find(|c| c.remote_id == id).unwrap() }
    fn movies(src: &XtreamSource) -> Vec<Movie> { src.movies(&mut |_| {}).unwrap() }

    #[test] fn empty_category_asked_on_its_own() {
        let all = source(&ok()).live_channels().unwrap();
        let cat = |id: &str| all.iter().find(|c| c.remote_id == id).unwrap().category_remote_id.as_deref();
        assert_eq!((cat("601"), cat("101"), all.len()), (Some("6"), Some("5"), 5));
    }
    #[test] fn catch_up_days() {
        let s = ok();
        assert_eq!([channel(&s, "101").archive_days, channel(&s, "103").archive_days, channel(&s, "104").archive_days], [None, Some(3), Some(7)]);
    }
    #[test] fn maps_live_streams() {
        let c = channel(&ok(), "101");
        assert_eq!((c.category_remote_id.as_deref(), c.number, c.tvg_id.as_deref()), (Some("5"), Some(1), Some("bbc1.uk")));
        assert_eq!((c.name.as_str(), c.logo.as_deref()), ("BBC One HD", Some("http://l/101.png")));
        assert!(c.stream_url.ends_with("/live/~iptvu~/~iptvp~/101.ts"), "{}", c.stream_url);
    }
    #[test] fn lenient_fields() {
        let s = ok();
        let c = channel(&s, "102");
        assert_eq!((c.logo, c.number, c.tvg_id), (None, None, None));
        let m = movies(&source(&s)).into_iter().find(|m| m.remote_id == "502").unwrap();
        assert_eq!((m.rating, m.poster, m.category_remote_id), (None, None, None));
    }
    #[test] fn category_ids_as_numbers_or_strings() {
        assert_eq!(source(&ok()).live_categories().unwrap().iter().map(|c| c.remote_id.as_str()).collect::<Vec<_>>(), ["5", "6"]);
    }
    #[test] fn maps_movies() {
        let m = movies(&source(&ok())).into_iter().find(|m| m.remote_id == "501").unwrap();
        assert_eq!((m.rating, m.year, m.added), (Some(7.4), Some(2021), Some(1_700_000_100_000)));
        assert!(m.stream_url.unwrap().ends_with("/movie/~iptvu~/~iptvp~/501.mkv"));
    }
    #[test] fn hls_format() {
        let c = login_source(&ok(), "u", "p", StreamFormat::Hls).live_channels().unwrap();
        assert!(c[0].stream_url.ends_with("/live/~iptvu~/~iptvp~/101.m3u8"));
    }
    #[test] fn series_info() {
        let d = source(&ok()).series_detail("77").unwrap();
        assert_eq!(d.episodes.len(), 5); // the file repeats 8001
        let e = d.episodes.iter().find(|e| e.season == 2 && e.number == 1).unwrap();
        assert!(e.stream_url.ends_with("/series/~iptvu~/~iptvp~/9001.mkv"));
        assert_eq!(e.duration_secs, Some(2800));
        assert_eq!(d.backdrop.as_deref(), Some("http://b/1.jpg"));
        assert_eq!((d.series.name.as_str(), d.series.year), ("Harbour Lights", Some(2019)));
        assert_eq!(d.episodes.iter().find(|e| e.remote_id == "8002").unwrap().number, 2);
    }
    #[test] fn movie_detail() {
        let s = Server::new(|p, _| match param(p, "action").as_deref() {
            None => fx!("auth_ok.json").into(),
            _ => r#"{"info":{"name":"Film","movie_image":"http://p/1","backdrop_path":[null,"http://b/1"],"releasedate":"2019-01-02","rating":6,"actors":"A","video":{"height":1080},"duration_secs":"60"},"movie_data":{"stream_id":9,"container_extension":"mkv"}}"#.into(),
        });
        let d = source(&s).movie_detail("9").unwrap();
        assert_eq!((d.movie.name.as_str(), d.movie.poster.as_deref(), d.movie.year, d.movie.rating), ("Film", Some("http://p/1"), Some(2019), Some(6.0)));
        assert_eq!((d.backdrop.as_deref(), d.cast.as_deref(), d.height, d.duration_secs), (Some("http://b/1"), Some("A"), Some(1080), Some(60)));
    }
    #[test] fn epg_url() {
        let s = ok();
        assert_eq!(source(&s).epg_urls(), [format!("{}/xmltv.php?username=%7Eiptvu%7E&password=%7Eiptvp%7E", s.base)]);
    }
    #[test] fn credentials_are_url_encoded() {
        let s = ok();
        let src = login_source(&s, "u ser", "p&s/1#", StreamFormat::Ts);
        let c = src.live_channels().unwrap().remove(0);
        let login = Login::new("u ser", "p&s/1#");
        assert!(with_login(&c.stream_url, Some(&login)).ends_with("/live/u%20ser/p&s%2F1%23/101.ts"));
        let epg = url::Url::parse(&with_login(&src.epg_urls()[0], Some(&login))).unwrap();
        assert_eq!(epg.query_pairs().map(|(_, v)| v.into_owned()).collect::<Vec<_>>(), ["u ser", "p&s/1#"]);
        assert!(with_login(&src.series_detail("77").unwrap().episodes[0].stream_url, Some(&login)).contains("/series/u%20ser/p&s%2F1%23/"));
        let asked = s.seen.lock().unwrap()[0].clone();
        assert!(asked.starts_with("/player_api.php?username=u%20ser&password=p%26s%2F1%23"), "{asked}");
    }
    #[test] fn auth_failure() { assert!(source(&panel(fx!("auth_fail.json"), 200)).live_categories().is_err()) }
    #[test] fn http_401_is_auth_failure() { assert_eq!(source(&panel(fx!("auth_ok.json"), 401)).live_channels().unwrap_err(), Error::Http(401)) }
    #[test] fn a_server_message_holds_no_login() {
        let s = panel(r#"{"user_info":{"auth":0,"message":"No account alice:S3cretPw"}}"#, 200);
        let e = login_source(&s, "alice", "S3cretPw", StreamFormat::Ts).live_categories().unwrap_err().to_string();
        assert!(e.starts_with("No account") && !e.contains("S3cretPw") && !e.contains("alice"), "{e}");
    }
    #[test] fn max_connections_reads_user_info() { assert_eq!(source(&panel(fx!("auth_limit2.json"), 200)).max_connections(), Some(2)) }
    #[test] fn max_connections_none_on_error_or_zero() {
        assert_eq!(source(&panel(fx!("auth_limit0.json"), 200)).max_connections(), None);
        assert_eq!(source(&panel(fx!("auth_limit2.json"), 500)).max_connections(), None);
        assert_eq!(source(&ok()).max_connections(), None);
    }
    fn lists(vod: &'static [u8], series: &'static str) -> Server {
        Server::new(move |p, _| match param(p, "action").as_deref() {
            None => fx!("auth_ok.json").into(),
            Some("get_vod_streams") => vod.into(),
            Some("get_series") => series.into(),
            _ => "[]".into(),
        })
    }
    #[test] fn big_lists_are_lenient() {
        let s = lists(br#" [{"num":1,"name":" A ","stream_id":7,"rating":"","year":"2001.0","category_id":["x"],"extra":{"a":[1,{}]},"container_extension":"mkv","added":1700000000},
            null, "junk", {"name":"no id"}, {"stream_id":"a b/c","name":null,"rating":"7.5","container_extension":null}]"#, r#"{"error":"none"}"#);
        let src = source(&s);
        let m = movies(&src);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0], Movie { remote_id: "7".into(), name: "A".into(), year: Some(2001), stream_url: m[0].stream_url.clone(), added: Some(1_700_000_000_000), ..Default::default() });
        assert!(m[0].stream_url.as_ref().unwrap().ends_with("/movie/~iptvu~/~iptvp~/7.mkv"));
        assert!(m[1].stream_url.as_ref().unwrap().ends_with("/a%20b%2Fc.mp4"));
        assert_eq!((m[1].name.as_str(), m[1].rating), ("a b/c", Some(7.5)));
        assert!(src.series(&mut |_| {}).unwrap().is_empty());
    }
    // Bytes that aren't UTF-8 and bare control characters are in real panels' names.
    #[test] fn bad_bytes_in_a_name_do_not_lose_the_list() {
        let s = lists(b"\xef\xbb\xbf[{\"stream_id\":1,\"name\":\"A\xff\tB \\\" \xc3\xa9\"}]", "[]");
        assert_eq!(movies(&source(&s))[0].name, "A\u{fffd}\tB \" \u{e9}");
    }
    #[test] fn cut_off_list_fails() {
        let s = lists(br#"[{"stream_id":1,"name":"A"},{"stream_id":2"#, "[{}");
        assert!(source(&s).movies(&mut |_| {}).is_err());
        assert!(source(&s).series(&mut |_| {}).is_err());
    }
    #[test] fn a_web_page_is_named() {
        let s = panel("\n <html>", 200);
        assert!(source(&s).live_categories().unwrap_err().to_string().contains("web page"));
    }
    #[test] fn years_and_ratings() {
        assert_eq!(["2019-05-06", " 1999", "199", "May 2019", ""].map(|s| year_of(Some(s))), [Some(2019), Some(1999), None, None, None]);
        assert_eq!(year_of(None), None);
        assert_eq!(["7.5", "7", "-1", "N/A", "7.5/10", ""].map(quick_double), [Some(7.5), Some(7.0), Some(-1.0), None, None, None]);
    }
    #[test] fn a_category_that_could_not_be_asked_for_is_told_of() {
        let s = Server::new(|p, _| match (param(p, "action").as_deref(), param(p, "category_id").as_deref()) {
            (None, _) => fx!("auth_ok.json").into(),
            (Some("get_live_categories"), _) => fx!("live_categories.json").into(),
            (Some("get_live_streams"), None) => fx!("live_streams.json").into(),
            _ => Answer::status(500),
        });
        let src = source(&s);
        assert!(!src.live_channels().unwrap().is_empty());
        assert!(src.incomplete(Kind::Live) && !src.incomplete(Kind::Movie));
        let (s, _) = (ok(), ());
        let src = source(&s);
        src.live_channels().unwrap();
        assert!(!src.incomplete(Kind::Live));
    }
}
