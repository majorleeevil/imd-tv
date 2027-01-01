//! Movies & Series › Trakt: what's finished here goes to the user's Trakt history, what they watched elsewhere is marked watched here,
//! and their watchlist is a row. Nothing is asked of Trakt until they connect. Marking something unwatched here leaves Trakt's history alone.
use crate::{Error, Result, db::{Db, all, one, rows::ProgressRow}, http::{Http, Req}, model::*, names::title::{plain_title, year_in}, now_ms, tmdb};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap}, sync::{Arc, Mutex, MutexGuard}, time::Duration};

/// Not a secret: the id of Trakt's Production app. New apps get no client secret: this signs in with a code.
const CLIENT: &str = "IMSJZAADvvJ3It7ASLd-w7KeZ7lUNWeUpwWH7eLO1k0";
const DAY: i64 = 86_400_000;
const GAP: i64 = 30 * 60_000;
const AGAIN: i64 = 6 * 3_600_000;

/// What is shown to sign in: `code`, entered at `url`.
#[derive(Clone, Debug)]
pub struct DeviceCode { device: String, pub code: String, pub url: String, expires_in: i64, interval: u64 }
/// A film, or an episode (season, number) of the series `name`, watched `at`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Play { pub name: String, pub year: Option<i64>, pub part: Option<(i64, i64)>, pub at: i64 }
impl Play {
    fn kind(&self) -> Kind { if self.part.is_some() { Kind::Series } else { Kind::Movie } }
    fn key(&self) -> Option<String> { tmdb::key(self.kind(), &self.name, self.year) }
    fn unwatched_key(&self) -> Option<String> { self.key().map(|k| self.part.map_or(k.clone(), |p| format!("{k} {}", number(p)))) }
}
fn number((s, n): (i64, i64)) -> String { format!("{s}x{n}") }

#[derive(Clone, Serialize, Deserialize)]
struct Token { access: String, refresh: String, until: i64 }
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    user: Option<String>,
    /// When a film (its `tmdb::key`) or an episode (key, then "1x2") was last watched.
    movies: HashMap<String, i64>, episodes: HashMap<String, HashMap<String, i64>>,
    watchlist: Vec<String>,
    /// Watched here, not on Trakt yet.
    pending: Vec<Play>,
    /// Marked unwatched here, and when the whole history was cleared here: Trakt's older plays don't bring them back.
    unwatched: BTreeMap<String, i64>, cleared_at: i64,
    synced_at: i64,
}

pub struct Trakt { http: Arc<Http>, db: Arc<Db>, api: String, auth: String, state: Mutex<State>, token: Mutex<()>, syncing: Mutex<()>, sending: Mutex<()>, now: Box<dyn Fn() -> i64 + Send + Sync>, second: Duration }

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
/// Worth another try later.
fn later(e: &Error) -> bool { matches!(e, Error::Http(429 | 500..)) }
fn iso(ms: i64) -> String { chrono::DateTime::from_timestamp_millis(ms).unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true) }

impl Trakt {
    pub fn new(http: Arc<Http>, db: Arc<Db>) -> Self { Self::at(http, db, "https://api.trakt.tv", "https://auth.trakt.tv", Box::new(now_ms), Duration::from_secs(1)) }
    fn at(http: Arc<Http>, db: Arc<Db>, api: &str, auth: &str, now: Box<dyn Fn() -> i64 + Send + Sync>, second: Duration) -> Self {
        let state = db.state("trakt").ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        Self { http, db, api: api.into(), auth: auth.into(), state: Mutex::new(state), token: Default::default(), syncing: Default::default(), sending: Default::default(), now, second }
    }
    /// The Trakt user name; none = not connected.
    pub fn account(&self) -> Option<String> { lock(&self.state).user.clone() }
    /// The watchlist, newest first, as `tmdb::key`s.
    pub fn watchlist(&self) -> Vec<String> { lock(&self.state).watchlist.clone() }
    /// When Trakt was last read; 0 = never.
    pub fn synced_at(&self) -> i64 { lock(&self.state).synced_at }

    fn change(&self, f: impl FnOnce(&mut State)) -> Result<()> {
        let mut s = lock(&self.state);
        f(&mut s);
        self.db.set_state("trakt", Some(&serde_json::to_string(&*s)?))
    }

    // --- Asking ---

    /// The answer, and how many pages there are.
    fn call(&self, url: &str, access: Option<&str>, body: Option<Value>) -> Result<(Value, i64)> {
        let bearer = access.map(|a| format!("Bearer {a}"));
        let mut h = vec![("trakt-api-version", "2"), ("trakt-api-key", CLIENT)];
        if let Some(b) = &bearer { h.push(("Authorization", b)); }
        if body.is_none() { h.push(("Content-Type", "application/json")); }
        let body = body.map(|b| b.to_string());
        let agent = concat!("IMDTV/", env!("CARGO_PKG_VERSION"));
        let r = self.http.get(url, &Req { user_agent: Some(agent), headers: &h, timeout: Some(Duration::from_secs(30)), strict: true, post: body.as_ref().map(|b| ("application/json", b.as_bytes())), ..Default::default() })?;
        let pages = r.header("X-Pagination-Page-Count").and_then(|p| p.parse().ok()).unwrap_or(1);
        let t = r.text(64 << 20)?;
        Ok((if t.trim().is_empty() { Value::Null } else { serde_json::from_str(&t)? }, pages))
    }
    fn pages(&self, path: &str, access: &str, since: i64) -> Result<Vec<Value>> {
        let (mut l, mut page) = (vec![], 1);
        loop {
            let from = if since > 0 { format!("&start_at={}", crate::secrets::enc_query(&iso(since))) } else { String::new() };
            let (v, pages) = self.call(&format!("{}/{path}?page={page}&limit=250{from}", self.api), Some(access), None)?;
            if let Value::Array(v) = v { l.extend(v); }
            if page >= pages { return Ok(l); }
            page += 1;
        }
    }
    /// Films or episodes watched since then (0 = ever).
    fn history(&self, access: &str, k: Kind, since: i64) -> Result<Vec<Play>> {
        let (path, of) = if k == Kind::Series { ("episodes", "show") } else { ("movies", "movie") };
        Ok(self.pages(&format!("sync/history/{path}"), access, since)?.iter().filter_map(|o| {
            let part = if k == Kind::Series { Some((o["episode"]["season"].as_i64()?, o["episode"]["number"].as_i64()?)) } else { None };
            Some(Play { name: o[of]["title"].as_str()?.into(), year: o[of]["year"].as_i64(), part, at: chrono::DateTime::parse_from_rfc3339(o["watched_at"].as_str()?).ok()?.timestamp_millis() })
        }).collect())
    }
    /// Either list can hold both kinds.
    fn wanted(&self, access: &str) -> Result<Vec<String>> {
        let mut l: Vec<String> = vec![];
        for path in ["movies", "shows"] {
            for o in self.pages(&format!("sync/watchlist/{path}/added/desc"), access, 0)? {
                let (k, t) = if o["show"].is_object() { (Kind::Series, &o["show"]) } else { (Kind::Movie, &o["movie"]) };
                if let Some(key) = t["title"].as_str().and_then(|n| tmdb::key(k, n, t["year"].as_i64())) && !l.contains(&key) { l.push(key); }
            }
        }
        Ok(l)
    }
    /// Trakt's id for a title, by its name in any language; none of that name and year (give or take one) = none, nothing is guessed.
    fn find(&self, p: &Play) -> Result<Option<i64>> {
        let kind = if p.part.is_some() { "show" } else { "movie" };
        let year = year_in(&p.name).or(p.year);
        let (v, _) = self.call(&format!("{}/search/{kind}/exact?query={}&limit=20", self.api, crate::secrets::enc_query(&plain_title(&p.name))), None, None)?;
        Ok(v.as_array().into_iter().flatten().map(|o| &o[kind]).find(|t| t.is_object() && year.is_none_or(|y| t["year"].as_i64().is_some_and(|x| (x - y).abs() <= 1))).and_then(|t| t["ids"]["trakt"].as_i64()))
    }
    fn add(&self, access: &str, p: &Play, id: i64) -> Result<()> {
        let at = iso(p.at);
        let body = match p.part {
            None => json!({ "movies": [{ "ids": { "trakt": id }, "watched_at": at }] }),
            Some((s, n)) => json!({ "shows": [{ "ids": { "trakt": id }, "seasons": [{ "number": s, "episodes": [{ "number": n, "watched_at": at }] }] }] }),
        };
        self.call(&format!("{}/sync/history", self.api), Some(access), Some(body)).map(|_| ())
    }

    // --- Signing in ---

    pub fn code(&self) -> Result<DeviceCode> {
        let (o, _) = self.call(&format!("{}/oauth/device/code", self.auth), None, Some(json!({ "client_id": CLIENT })))?;
        let t = |k: &str| o[k].as_str().map(String::from).ok_or_else(|| Error::data("Trakt gave no code"));
        Ok(DeviceCode { device: t("device_code")?, code: t("user_code")?, url: t("verification_url")?, expires_in: o["expires_in"].as_i64().unwrap_or(600), interval: o["interval"].as_u64().unwrap_or(5) })
    }
    /// Waits until the code was entered. False = refused, run out, or `wait` said to stop.
    pub fn connect(&self, c: &DeviceCode, wait: &dyn Fn(Duration) -> bool) -> Result<bool> {
        let (mut gap, end) = (c.interval, (self.now)() + c.expires_in * 1000);
        while (self.now)() < end {
            if !wait(Duration::from_secs(gap)) { return Ok(false); }
            let t = match self.token(json!({ "client_id": CLIENT, "code": c.device }), "oauth/device/token") {
                Ok(t) => t,
                Err(Error::Http(429)) => { gap += 1; continue }
                Err(e) if matches!(e, Error::Http(400)) || later(&e) || e.passing() => continue,
                Err(Error::Http(_)) => return Ok(false),
                Err(e) => return Err(e),
            };
            { let _one = lock(&self.token); self.keep(&t)?; }
            let (o, _) = self.call(&format!("{}/users/settings", self.api), Some(&t.access), None)?;
            let user = o["user"]["username"].as_str().unwrap_or("").to_string();
            self.change(|s| s.user = Some(user))?;
            return Ok(true);
        }
        Ok(false)
    }
    fn token(&self, body: Value, path: &str) -> Result<Token> {
        let (o, _) = self.call(&format!("{}/{path}", self.auth), None, Some(body))?;
        let t = |k: &str| o[k].as_str().map(String::from).ok_or_else(|| Error::data("Trakt gave no sign-in"));
        Ok(Token { access: t("access_token")?, refresh: t("refresh_token")?, until: (self.now)() + o["expires_in"].as_i64().unwrap_or(604_800) * 1000 })
    }
    fn keep(&self, t: &Token) -> Result<()> { self.db.set_secret("trakt", &serde_json::to_string(t)?) }
    pub fn disconnect(&self) -> Result<()> {
        let was = self.kept();
        self.db.set_secret("trakt", "")?;
        *lock(&self.state) = State::default();
        self.db.set_state("trakt", None)?;
        if let Some(t) = was { self.quietly(|| self.call(&format!("{}/oauth/revoke", self.auth), None, Some(json!({ "client_id": CLIENT, "token": t.access }))).map(|_| ())); }
        Ok(())
    }
    fn kept(&self) -> Option<Token> { self.db.secret("trakt").and_then(|s| serde_json::from_str(&s).ok()) }

    /// Runs `f` signed in, renewing the sign-in a day before it ends or when Trakt no longer takes it.
    fn signed_in<T>(&self, f: impl Fn(&str) -> Result<T>) -> Result<T> {
        let access = self.access(None)?;
        match f(&access) { Err(Error::Http(401)) => f(&self.access(Some(&access))?), r => r }
    }
    fn access(&self, refused: Option<&str>) -> Result<String> {
        let _one = lock(&self.token);
        let have = self.kept().ok_or(Error::Http(401))?;
        let (left, taken) = (have.until - (self.now)(), Some(have.access.as_str()) != refused);
        if taken && left > DAY { return Ok(have.access); }
        match self.token(json!({ "client_id": CLIENT, "refresh_token": have.refresh, "grant_type": "refresh_token" }), "oauth/token") {
            // Written before it's used: the old one stops working once this one exists.
            Ok(t) => { self.keep(&t)?; Ok(t.access) }
            Err(e @ Error::Http(400 | 401)) => {
                // The user took the app off their account. What's still to send waits for when they sign in again.
                self.db.set_secret("trakt", "")?;
                self.change(|s| s.user = None)?;
                Err(e)
            }
            Err(_) if taken && left > 0 => Ok(have.access),
            Err(e) => Err(e),
        }
    }

    // --- Reading ---

    /// Reads Trakt again: at most every half hour, unless `force`. False = it couldn't be reached. `playlists`: those in use.
    pub fn sync(&self, force: bool, playlists: &[i64]) -> bool {
        let _one = lock(&self.syncing);
        let was = lock(&self.state).synced_at;
        if self.account().is_none() || !force && (self.now)() - was < GAP { return true; }
        self.send();
        self.quietly(|| {
            // Everything the first time and when asked for; else only the last month, where late additions turn up.
            let since = if force || was == 0 { 0 } else { was - 30 * DAY };
            let at = (self.now)();
            let mut seen = self.signed_in(|t| self.history(t, Kind::Movie, since))?;
            seen.extend(self.signed_in(|t| self.history(t, Kind::Series, since))?);
            let list = self.signed_in(|t| self.wanted(t))?;
            self.change(|s| { s.watchlist = list; s.synced_at = at; for p in &seen { s.saw(p); } })?;
            self.mark_films(playlists)?;
            self.mark_series(None).map(|_| ())
        })
    }
    fn mark_films(&self, playlists: &[i64]) -> Result<()> {
        let s = lock(&self.state).clone();
        if s.movies.is_empty() { return Ok(()); }
        let find = finder(&s.movies);
        let mine: HashMap<i64, ProgressRow> = self.db.read(|c| all(c, "SELECT * FROM progress WHERE kind = 'MOVIE'", [], ProgressRow::from_row))?.into_iter().map(|r| (r.item_id, r)).collect();
        let of: HashMap<i64, i64> = self.db.read(|c| all(c, "SELECT id, providerId FROM movie", [], |r| Ok((r.get(0)?, r.get(1)?))))?.into_iter().collect();
        self.save(tmdb::library(&self.db, Kind::Movie, playlists)?.iter().filter_map(|f| {
            let k = tmdb::key(Kind::Movie, &f.name, f.year)?;
            let at = *find(&k).filter(|at| s.counts(&k, **at, mine.get(&f.id)))?;
            Some(watched_row(*of.get(&f.id)?, Kind::Movie, f.id, "", at))
        }).collect())
    }
    /// The episodes known here of `only`, or of every series Trakt has something of. True when some are watched now.
    pub fn mark_series(&self, only: Option<i64>) -> Result<bool> {
        let s = lock(&self.state).clone();
        if s.user.is_none() || s.episodes.is_empty() { return Ok(false); }
        let find = finder(&s.episodes);
        let l: Vec<(i64, i64, String, Option<i64>)> = self.db.read(|c| all(c, "SELECT id, providerId, name, year FROM series WHERE (?1 IS NULL OR id = ?1) AND EXISTS (SELECT 1 FROM episode WHERE seriesId = series.id)", [only],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))))?;
        let mut rows = vec![];
        for (id, provider, name, year) in l {
            let Some(key) = tmdb::key(Kind::Series, &name, year) else { continue };
            let Some(seen) = find(&key) else { continue };
            let mine: HashMap<String, ProgressRow> = self.db.read(|c| all(c, "SELECT * FROM progress WHERE kind = 'SERIES' AND itemId = ?", [id], ProgressRow::from_row))?.into_iter().map(|r| (r.episode.clone(), r)).collect();
            for (remote, part) in self.db.read(|c| all(c, "SELECT remoteId, season, number FROM episode WHERE seriesId = ?", [id], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?)))))? {
                let n = number(part);
                if let Some(at) = seen.get(&n) && s.counts(&format!("{key} {n}"), *at, mine.get(&remote)) { rows.push(watched_row(provider, Kind::Series, id, &remote, *at)); }
            }
        }
        let new = !rows.is_empty();
        self.save(rows).map(|_| new)
    }
    fn save(&self, l: Vec<ProgressRow>) -> Result<()> { if l.is_empty() { return Ok(()); } self.db.tx(|c| { for r in &l { r.insert(c)?; } Ok(()) }) }

    // --- Telling ---

    /// What a kept place is of; an episode has to be known here.
    pub fn play_of(&self, r: &ProgressRow) -> Result<Option<Play>> {
        self.db.read(|c| if r.kind == Kind::Movie { one(c, "SELECT name, year FROM movie WHERE id = ?", [r.item_id], |x| Ok(Play { name: x.get(0)?, year: x.get(1)?, part: None, at: r.updated_at })) }
            else { one(c, "SELECT s.name, s.year, e.season, e.number FROM series s JOIN episode e ON e.seriesId = s.id WHERE s.id = ? AND e.remoteId = ?", rusqlite::params![r.item_id, r.episode], |x| Ok(Play { name: x.get(0)?, year: x.get(1)?, part: Some((x.get(2)?, x.get(3)?)), at: r.updated_at })) })
    }
    /// Finished or marked watched here: on to Trakt, now or at the next sync.
    pub fn watched(&self, l: &[ProgressRow]) -> Result<()> {
        if self.account().is_none() { return Ok(()); }
        let mut plays = vec![];
        for r in l.iter().filter(|r| r.completed) { if let Some(p) = self.play_of(r)? && let Some(k) = p.key() { plays.push((k, p)); } }
        let mut new = false;
        if !plays.is_empty() {
            self.change(|s| for (k, p) in plays {
                // The place is saved through the credits too: one play.
                let last = match p.part { None => s.movies.get(&k), Some(n) => s.episodes.get(&k).and_then(|e| e.get(&number(n))) };
                if last.is_none_or(|l| p.at - l > AGAIN) { s.saw(&p); s.pending.push(p); new = true; }
            })?;
        }
        if new { self.send(); }
        Ok(())
    }
    /// Marked unwatched here, or taken out of Continue Watching.
    pub fn unwatched(&self, l: &[ProgressRow]) -> Result<()> {
        if self.account().is_none() { return Ok(()); }
        let mut keys = vec![];
        for r in l { keys.extend(self.play_of(r)?.and_then(|p| p.unwatched_key())); }
        let at = (self.now)();
        if keys.is_empty() { Ok(()) } else { self.change(|s| s.unwatched.extend(keys.into_iter().map(|k| (k, at)))) }
    }
    /// The watch history was cleared here.
    pub fn cleared(&self) -> Result<()> { let at = (self.now)(); if self.account().is_none() { Ok(()) } else { self.change(|s| { s.cleared_at = at; s.pending.clear(); }) } }

    /// Sends what's waiting, oldest first; without a connection it goes on waiting.
    fn send(&self) {
        let _one = lock(&self.sending);
        self.quietly(|| {
            let l = lock(&self.state).pending.clone();
            for p in l {
                match self.find(&p).and_then(|id| match id { Some(id) => self.signed_in(|t| self.add(t, &p, id)), None => { log::info!("not on Trakt: {}", p.name); Ok(()) } }) {
                    Err(e @ Error::Http(c)) if later(&e) || c == 401 || self.account().is_none() => return Err(e),
                    Err(Error::Http(c)) => log::info!("Trakt refused {}: {c}", p.name),
                    r => r?,
                }
                self.change(|s| s.pending.retain(|x| *x != p))?;
                std::thread::sleep(self.second); // Trakt takes one a second
            }
            Ok(())
        });
    }
    fn quietly(&self, f: impl FnOnce() -> Result<()>) -> bool { f().inspect_err(|e| log::info!("Trakt: {e}")).is_ok() }
}

fn watched_row(provider: i64, kind: Kind, item: i64, episode: &str, at: i64) -> ProgressRow { ProgressRow { provider_id: provider, kind, item_id: item, position_ms: 0, duration_ms: 0, updated_at: at, completed: true, episode: episode.into() } }
impl State {
    fn saw(&mut self, p: &Play) {
        let Some(k) = p.key() else { return };
        let last = match p.part { None => self.movies.entry(k), Some(n) => self.episodes.entry(k).or_default().entry(number(n)) }.or_insert(0);
        *last = p.at.max(*last);
    }
    /// Whether a play marks `mine` watched: not when it's been started, marked unwatched or cleared since.
    fn counts(&self, key: &str, at: i64, mine: Option<&ProgressRow>) -> bool {
        at > self.cleared_at && at > self.unwatched.get(key).copied().unwrap_or(0) && mine.is_none_or(|m| !m.completed && m.updated_at < at)
    }
}
/// The value for a library key: its year may be one off, and a title the playlist gives no year goes by name.
fn finder<'a, T>(map: &'a HashMap<String, T>) -> impl Fn(&str) -> Option<&'a T> {
    let by_name: HashMap<&str, &T> = map.iter().filter_map(|(k, v)| Some((k.rsplit_once('|')?.0, v))).collect();
    move |k| {
        let (n, y) = k.rsplit_once('|')?;
        map.get(k).or_else(|| match y.parse::<i64>() { Ok(y) => map.get(&format!("{n}|{}", y - 1)).or_else(|| map.get(&format!("{n}|{}", y + 1))), Err(_) => by_name.get(n).copied() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::{tempfile_dir::Dir, test_db}, http::testing::{Answer, Server}, lists::tests::{cat_of, provider}};
    use std::{collections::VecDeque, sync::atomic::{AtomicI64, Ordering::SeqCst}};

    const OFFICE: &str = r#"[{"watched_at":"2026-12-20T20:00:00.000Z","episode":{"season":1,"number":2},"show":{"title":"The Office","year":2005}}]"#;
    const ALIEN: &str = r#"[{"watched_at":"2026-12-20T20:00:00.000Z","movie":{"title":"Alien","year":1979}}]"#;
    type Answers = Arc<Mutex<HashMap<String, VecDeque<(u16, String, i64)>>>>;
    struct Setup { _d: Dir, db: Arc<Db>, s: Server, on: Answers, now: Arc<AtomicI64>, p: i64, cat: i64 }
    fn at(t: &str) -> i64 { chrono::DateTime::parse_from_rfc3339(t).unwrap().timestamp_millis() }
    fn token(a: &str, r: &str) -> String { format!(r#"{{"access_token":"{a}","refresh_token":"{r}","expires_in":604800}}"#) }
    impl Setup {
        fn new() -> Self {
            let (d, db) = test_db();
            let on: Answers = Default::default();
            let a = on.clone();
            // The last answer of a path is kept.
            let s = Server::new(move |path, _| { let mut m = a.lock().unwrap(); match m.get_mut(path.split('?').next().unwrap()) { None => "[]".into(), Some(q) => { let (c, b, n) = if q.len() > 1 { q.pop_front().unwrap() } else { q[0].clone() }; Answer { status: c, headers: vec![("X-Pagination-Page-Count".into(), n.to_string())], ..b.into() } } } });
            let p = provider(&db, "One");
            let cat = cat_of(&db, p, Kind::Movie, "m", 0, false);
            let x = Setup { _d: d, db: Arc::new(db), s, on, now: Arc::new(AtomicI64::new(at("2026-12-27T12:00:00Z"))), p, cat };
            x.on("/oauth/device/code", &[(200, r#"{"device_code":"d","user_code":"ABCD1234","verification_url":"https://auth.trakt.tv/activate","expires_in":600,"interval":5}"#)]);
            x.on("/oauth/device/token", &[(400, ""), (200, &token("a1", "r1"))]);
            x.on("/users/settings", &[(200, r#"{"user":{"username":"sam"}}"#)]);
            x.on("/sync/history", &[(200, "{}")]);
            x
        }
        fn on(&self, path: &str, l: &[(u16, &str)]) { self.on.lock().unwrap().insert(path.into(), l.iter().map(|(c, b)| (*c, b.to_string(), 1)).collect()); }
        fn trakt(&self) -> Trakt { let n = self.now.clone(); Trakt::at(Arc::new(Http::new()), self.db.clone(), &self.s.base, &self.s.base, Box::new(move || n.load(SeqCst)), Duration::ZERO) }
        fn connected(&self) -> Trakt { let t = self.trakt(); assert!(t.connect(&t.code().unwrap(), &|_| true).unwrap()); t }
        fn sync(&self, t: &Trakt) -> bool { t.sync(true, &[self.p]) }
        fn film(&self, name: &str, year: Option<i64>) -> i64 { self.db.tx(|c| { c.execute("INSERT INTO movie(providerId, categoryId, remoteId, name, year, addedAt) VALUES(?, ?, ?, ?, ?, 0)", rusqlite::params![self.p, self.cat, name, name, year])?; Ok(c.last_insert_rowid()) }).unwrap() }
        fn office(&self) -> i64 {
            self.db.tx(|c| {
                c.execute("INSERT INTO series(providerId, remoteId, name, year, addedAt) VALUES(?, 'o', 'EN - The Office', 2005, 0)", [self.p])?;
                let id = c.last_insert_rowid();
                for n in 1..=2 { c.execute("INSERT INTO episode(seriesId, remoteId, season, number, title, streamUrl) VALUES(?, ?, 1, ?, '', '')", rusqlite::params![id, format!("e{n}"), n])?; }
                Ok(id)
            }).unwrap()
        }
        fn rows(&self) -> Vec<ProgressRow> { self.db.read(|c| all(c, "SELECT * FROM progress WHERE completed = 1 ORDER BY itemId", [], ProgressRow::from_row)).unwrap() }
        fn done(&self) -> Vec<i64> { self.rows().iter().map(|r| r.item_id).collect() }
        fn wipe(&self) { self.db.tx(|c| c.execute("DELETE FROM progress", [])).unwrap(); }
        fn row(&self, k: Kind, id: i64, e: &str) -> ProgressRow { watched_row(self.p, k, id, e, self.now.load(SeqCst)) }
        fn sent(&self, path: &str) -> Vec<String> { let s = self.s.seen.lock().unwrap(); let b = self.s.bodies.lock().unwrap(); s.iter().zip(b.iter()).filter(|(p, _)| *p == path).map(|(_, b)| String::from_utf8_lossy(b).into()).collect() }
        fn later(&self, days: i64) { self.now.fetch_add(days * DAY, SeqCst); }
    }

    #[test] fn signs_in_by_code_and_stays_so_with_its_sign_in_sealed() {
        let x = Setup::new();
        assert_eq!(x.trakt().account(), None);
        let t = x.connected();
        assert_eq!((t.code().unwrap().code.as_str(), t.account().as_deref(), x.trakt().account().as_deref()), ("ABCD1234", Some("sam"), Some("sam")));
        // With its quotes: what is sealed looks random, and two letters turn up in it now and then.
        assert!(!x.db.state("secret_trakt").unwrap().unwrap().contains("\"a1\""));
    }
    #[test] fn a_refused_code_or_a_stop_ends_the_sign_in() {
        let x = Setup::new();
        x.on("/oauth/device/token", &[(418, "")]);
        let t = x.trakt();
        assert!(!t.connect(&t.code().unwrap(), &|_| true).unwrap() && t.account().is_none());
        assert!(!t.connect(&t.code().unwrap(), &|_| false).unwrap());
    }
    #[test] fn films_watched_on_trakt_are_watched_here() {
        let x = Setup::new();
        let l = [x.film("EN - Alien (1979)", None), x.film("DE - Alien (1979)", None), x.film("Alien (2019)", None), x.film("Heat", None), x.film("Dune", Some(2022))];
        x.db.tx(|c| ProgressRow { completed: false, ..x.row(Kind::Movie, l[3], "") }.insert(c).map(|_| ())).unwrap(); // being watched again since
        x.on("/sync/history/movies", &[(200, r#"[{"watched_at":"2026-12-20T20:00:00.000Z","movie":{"title":"Alien","year":1979}},{"watched_at":"2026-12-19T20:00:00.000Z","movie":{"title":"Heat","year":1995}},{"watched_at":"2026-12-19T20:00:00.000Z","movie":{"title":"Dune","year":2021}}]"#)]);
        x.sync(&x.connected());
        assert_eq!(x.done(), [l[0], l[1], l[4]]);
        assert_eq!(x.rows()[0].updated_at, at("2026-12-20T20:00:00Z"));
    }
    #[test] fn every_page_is_read() {
        let x = Setup::new();
        let l = [x.film("Alien", Some(1979)), x.film("Heat", Some(1995))];
        x.on.lock().unwrap().insert("/sync/history/movies".into(), [(200, ALIEN.into(), 2), (200, ALIEN.replace("Alien", "Heat").replace("1979", "1995"), 2)].into());
        x.sync(&x.connected());
        assert_eq!(x.done(), l);
    }
    #[test] fn episodes_watched_on_trakt_are_watched_once_the_series_is_known() {
        let x = Setup::new();
        x.on("/sync/history/episodes", &[(200, OFFICE)]);
        let t = x.connected();
        x.sync(&t);
        let id = x.office();
        t.mark_series(Some(id)).unwrap();
        assert_eq!(x.rows().iter().map(|r| r.episode.as_str()).collect::<Vec<_>>(), ["e2"]);
        // Taken out of Continue Watching, it stays out.
        let had = x.rows();
        x.wipe(); t.unwatched(&had).unwrap(); x.sync(&t);
        assert!(x.rows().is_empty());
    }
    #[test] fn a_finished_film_is_sent_once() {
        let x = Setup::new();
        let id = x.film("DE - Der Untergang (2004)", None);
        x.on("/search/movie/exact", &[(200, r#"[{"movie":{"title":"Untergang","year":1960,"ids":{"trakt":5}}},{"movie":{"title":"Downfall","year":2004,"ids":{"trakt":489}}}]"#)]);
        let t = x.connected();
        t.watched(&[x.row(Kind::Movie, id, "")]).unwrap();
        x.now.fetch_add(30_000, SeqCst);
        t.watched(&[x.row(Kind::Movie, id, "")]).unwrap(); // saved again during the credits
        assert_eq!(x.sent("/sync/history"), [r#"{"movies":[{"ids":{"trakt":489},"watched_at":"2026-12-27T12:00:00Z"}]}"#]);
        x.later(1); t.watched(&[x.row(Kind::Movie, id, "")]).unwrap(); // watched again another day
        assert_eq!(x.sent("/sync/history").len(), 2);
    }
    #[test] fn an_episode_is_sent_by_its_numbers() {
        let x = Setup::new();
        let id = x.office();
        x.on("/search/show/exact", &[(200, r#"[{"show":{"title":"The Office","year":2005,"ids":{"trakt":2302}}}]"#)]);
        x.connected().watched(&[x.row(Kind::Series, id, "e2")]).unwrap();
        let v: Value = serde_json::from_str(&x.sent("/sync/history")[0]).unwrap();
        assert_eq!(v, json!({"shows":[{"ids":{"trakt":2302},"seasons":[{"number":1,"episodes":[{"number":2,"watched_at":"2026-12-27T12:00:00Z"}]}]}]}));
    }
    #[test] fn an_unknown_film_is_not_sent_and_offline_it_waits_for_the_next_sync() {
        let x = Setup::new();
        let l = [x.film("Aliens (1986)", None), x.film("Alien", Some(1979))];
        x.on("/search/movie/exact", &[(200, r#"[{"movie":{"title":"Aliens","year":2019,"ids":{"trakt":9}}}]"#), (503, ""), (200, r#"[{"movie":{"title":"Alien","year":1979,"ids":{"trakt":295}}}]"#)]);
        let t = x.connected();
        t.watched(&[x.row(Kind::Movie, l[0], "")]).unwrap(); t.watched(&[x.row(Kind::Movie, l[1], "")]).unwrap();
        assert!(x.sent("/sync/history").is_empty());
        x.sync(&x.trakt()); // after a restart
        assert_eq!(x.sent("/sync/history").len(), 1);
    }
    #[test] fn unwatched_or_cleared_here_stays_so() {
        let x = Setup::new();
        let id = x.film("Alien", Some(1979));
        x.on("/sync/history/movies", &[(200, ALIEN)]);
        let t = x.connected();
        x.sync(&t); assert_eq!(x.done(), [id]);
        x.wipe(); t.unwatched(&[x.row(Kind::Movie, id, "")]).unwrap(); x.sync(&t);
        assert!(x.done().is_empty());
        let t = { t.disconnect().unwrap(); x.connected() };
        x.sync(&t); assert_eq!(x.done(), [id]);
        x.wipe(); t.cleared().unwrap(); x.sync(&t);
        assert!(x.done().is_empty());
    }
    #[test] fn the_watchlist_keeps_trakts_order_once() {
        let x = Setup::new();
        x.on("/sync/watchlist/movies/added/desc", &[(200, r#"[{"show":{"title":"Fool Night","year":2026}},{"movie":{"title":"Heat","year":1995}}]"#)]);
        x.on("/sync/watchlist/shows/added/desc", &[(200, r#"[{"show":{"title":"Fool Night","year":2026}}]"#)]);
        let t = x.connected(); x.sync(&t);
        assert_eq!(t.watchlist(), ["SERIES|fool night|2026", "MOVIE|heat|1995"]);
        t.disconnect().unwrap();
        assert!(t.account().is_none() && t.watchlist().is_empty() && x.sent("/oauth/revoke").len() == 1 && x.db.secret("trakt").is_none() && x.db.state("trakt").unwrap().is_none());
    }
    #[test] fn an_old_sign_in_is_renewed_and_the_new_one_kept() {
        let x = Setup::new();
        x.on("/oauth/token", &[(200, &token("a2", "r2")), (200, &token("a3", "r3"))]);
        let t = x.connected();
        x.later(7); x.sync(&t);
        x.later(7); x.sync(&x.trakt()); // each renewal works once only
        let l = x.sent("/oauth/token");
        assert!(l.len() == 2 && l[0].contains("\"r1\"") && l[1].contains("\"r2\""), "{l:?}");
    }
    #[test] fn a_refused_renewal_asks_to_sign_in_again_and_no_network_does_not() {
        let x = Setup::new();
        x.on("/oauth/token", &[(503, ""), (400, r#"{"error":"invalid_grant"}"#)]);
        let t = x.connected();
        x.later(8);
        assert!(!x.sync(&t) && t.account().is_some());
        x.sync(&t);
        assert_eq!(t.account(), None);
    }
    #[test] fn not_connected_nothing_is_asked_and_a_sync_waits_half_an_hour() {
        let x = Setup::new();
        let id = x.film("Alien", Some(1979));
        let t = x.trakt();
        t.watched(&[x.row(Kind::Movie, id, "")]).unwrap(); x.sync(&t); t.unwatched(&[x.row(Kind::Movie, id, "")]).unwrap();
        assert!(x.s.seen.lock().unwrap().is_empty());
        let t = x.connected(); x.sync(&t);
        let n = x.s.seen.lock().unwrap().len();
        t.sync(false, &[x.p]);
        assert_eq!(x.s.seen.lock().unwrap().len(), n);
    }
}
