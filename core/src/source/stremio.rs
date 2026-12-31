//! Stremio: an account's add-ons, or add-ons by their addresses, as a playlist without live TV. A title's link is looked up when it plays.
use super::*;
use crate::{Error, db::Db, http::{Http, Req}};
use std::{collections::HashMap, sync::{Arc, Mutex, OnceLock}};

/// Saved instead of a stream link: "stremio:movie/tt123".
pub const PLAY: &str = "stremio:";
/// Saved in place of an account key: add-ons by their addresses, one a line, which may hold keys of their own.
pub const ADDONS: &str = "addons:";
/// Such a playlist's address.
pub const ADDONS_URL: &str = "stremio:addons";
/// Stremio's own list of titles: with add-ons that only give streams there would be nothing to show.
pub const CINEMETA: &str = "https://v3-cinemeta.strem.io/manifest.json";
const MOST: usize = 500;
/// Where an account's add-ons are kept, encrypted.
const KEPT: &str = "stremio";

pub fn addon_urls(key: &str) -> Option<Vec<String>> { Some(key.strip_prefix(ADDONS)?.lines().filter(|l| !l.trim().is_empty()).map(Into::into).collect()) }
/// "stremio://host/…/manifest.json", a host or a configure page as its manifest's address; none if it can't be one.
pub fn addon_manifest(typed: &str) -> Option<String> {
    let t = typed.trim();
    let t = t.strip_prefix("stremio://").map_or(t.to_string(), |r| format!("https://{r}"));
    let t = if t.starts_with("http://") || t.starts_with("https://") { t } else { format!("https://{t}") };
    let b = t.split('#').next().unwrap_or("").trim_end_matches('/');
    let b = b.strip_suffix("/configure").unwrap_or(b);
    let u = if b.split('?').next().unwrap_or("").ends_with("/manifest.json") { b.to_string() } else { format!("{b}/manifest.json") };
    (!u.contains(' ') && url::Url::parse(&u).is_ok_and(|u| u.has_host())).then_some(u)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Catalog { pub key: String, of: String, id: String, pub name: String, pub kind: Kind }
struct Resource { name: String, types: Vec<String>, prefixes: Vec<String> }
/// Where an add-on lives, what it lists and what it answers for.
pub struct Addon { pub base: String, pub id: String, pub name: String, pub catalogs: Vec<Catalog>, resources: Vec<Resource> }
impl Addon {
    fn of(url: &str, m: &Json) -> Self {
        let words = |v: &Json, k: &str| list(v, k).iter().filter_map(|x| Some(x.as_str()?.to_string())).collect::<Vec<_>>();
        let (types, prefixes) = (words(m, "types"), words(m, "idPrefixes"));
        let or = |l: Vec<String>, d: &Vec<String>| if l.is_empty() { d.clone() } else { l };
        // "stream", or {name, types, idPrefixes} that narrows what the manifest says.
        let resources = list(m, "resources").iter().filter_map(|r| Some(match r.as_str() {
            Some(n) => Resource { name: n.into(), types: types.clone(), prefixes: prefixes.clone() },
            None => Resource { name: text(r, "name")?, types: or(words(r, "types"), &types), prefixes: or(words(r, "idPrefixes"), &prefixes) },
        })).collect();
        let id = text(m, "id").unwrap_or_default();
        let catalogs = list(m, "catalogs").iter().filter_map(|c| {
            let of = text(c, "type")?;
            let kind = match of.as_str() { "movie" => Kind::Movie, "series" => Kind::Series, _ => return None };
            // One that needs a search or a genre can't be listed.
            if list(c, "extra").iter().any(|e| e["isRequired"] == true) || !list(c, "extraRequired").is_empty() { return None; }
            let cid = text(c, "id")?;
            Some(Catalog { key: format!("{id}/{of}/{cid}"), name: text(c, "name").unwrap_or_else(|| cid.clone()), of, id: cid, kind })
        }).collect();
        Self { base: url.strip_suffix("/manifest.json").unwrap_or(url).trim_end_matches('/').into(), name: text(m, "name").unwrap_or_else(|| id.clone()), id, catalogs, resources }
    }
    fn serves(&self, what: &str, of: &str, id: &str) -> bool { self.resources.iter().any(|r| r.name == what && r.types.iter().any(|t| t == of) && (r.prefixes.is_empty() || r.prefixes.iter().any(|p| id.starts_with(p)))) }
}
/// What an account or add-ons list, as the switches when adding them.
pub fn catalogs(l: &[Addon]) -> Vec<Category> { l.iter().flat_map(|a| a.catalogs.iter().map(|c| Category { remote_id: c.key.clone(), name: format!("{} · {}", c.name, a.name), kind: c.kind })).collect() }

fn get(http: &Http, url: &str) -> Result<Json> { json(http.get(url, &Req { headers: &[("Accept", "application/json")], ..Default::default() })?) }
/// The API's answer, or its error.
fn result(mut v: Json) -> Result<Json> {
    if v["error"].is_object() { return Err(Error::data(if v["error"]["code"] == 3 { "Wrong email or password".into() } else { format!("Stremio: {}", text(&v["error"], "message").unwrap_or_default()) })); }
    Ok(if v["result"].is_null() { v } else { v["result"].take() })
}

/// Signing in with a code (approved where the user is signed in) or email and password, and what the account holds.
#[derive(Clone)]
pub struct Account { pub http: Arc<Http>, /// Keeps the account's add-ons for when its session ends.
    pub db: Arc<Db> }
impl Account {
    fn post(&self, path: &str, body: Json) -> Result<Json> { result(json(self.http.get(&format!("https://api.strem.io/api/{path}"), &Req { post: Some(("application/json", body.to_string().as_bytes())), strict: true, ..Default::default() })?)?) }
    /// (the code, the address to enter it at or scan)
    pub fn code(&self) -> Result<(String, String)> { let v = result(get(&self.http, "https://link.stremio.com/api/v2/create?type=Create")?)?; text(&v, "code").zip(text(&v, "link")).ok_or_else(|| Error::data("Stremio gave no code")) }
    /// The account's key once the code was approved. Any error is "not yet": the API says one before that too.
    pub fn approved(&self, code: &str) -> Option<String> { text(&result(get(&self.http, &format!("https://link.stremio.com/api/v2/read?type=Read&code={code}")).ok()?).ok()?, "authKey") }
    pub fn with_password(&self, email: &str, password: &str) -> Result<String> { text(&self.post("login", serde_json::json!({ "type": "Login", "email": email, "password": password, "facebook": false }))?, "authKey").ok_or_else(|| Error::data("Stremio: no authKey")) }

    pub fn addon(&self, url: &str) -> Result<Addon> { Some(Addon::of(url, &get(&self.http, url)?)).filter(|a| !a.id.is_empty()).ok_or_else(|| Error::data("No Stremio add-on answered at that address")) }
    fn by_address(&self, urls: &[String]) -> Result<Vec<Addon>> {
        let l: Vec<Addon> = side_by_side(4, urls, |u| self.addon(u).inspect_err(|e| log::warn!("a Stremio add-on didn't load: {e}")).ok()).into_iter().flatten().collect();
        if l.is_empty() { Err(Error::data("Stremio: no add-on answered")) } else { Ok(l) }
    }
    fn kept(&self) -> HashMap<String, Vec<String>> { self.db.secret(KEPT).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default() }
    /// The add-ons, in the account's order.
    pub fn addons(&self, key: &str) -> Result<Vec<Addon>> {
        if let Some(u) = addon_urls(key) { return self.by_address(&u); }
        match self.post("addonCollectionGet", serde_json::json!({ "type": "AddonCollectionGet", "authKey": key, "update": true })) {
            Ok(v) => {
                let l: Vec<Addon> = list(&v, "addons").iter().filter(|a| a["manifest"].is_object()).filter_map(|a| Some(Addon::of(a["transportUrl"].as_str()?, &a["manifest"]))).collect();
                let urls: Vec<String> = l.iter().map(|a| format!("{}/manifest.json", a.base)).collect();
                let mut kept = self.kept();
                if !l.is_empty() && kept.get(key) != Some(&urls) { kept.insert(key.into(), urls); self.db.set_secret(KEPT, &serde_json::to_string(&kept)?)?; }
                Ok(l)
            }
            // Stremio ends sessions after a day or two: the add-ons themselves need no account, so films go on playing.
            Err(e) => match self.kept().get(key) { Some(u) => { log::warn!("the Stremio account isn't answering: its add-ons as last seen"); self.by_address(u) } None => Err(e) },
        }
    }

    /// Stremio's own rule: a title with a position that is in the library or only watched. A series' position is on its last video.
    fn continue_watching(&self, key: &str) -> Result<Vec<ResumePoint>> {
        if addon_urls(key).is_some() { return Ok(vec![]); }
        let v = self.post("datastoreGet", serde_json::json!({ "type": "DatastoreGet", "authKey": key, "collection": "libraryItem", "ids": [], "all": true }))?;
        Ok(v.as_array().into_iter().flatten().filter_map(|i| {
            let (id, s) = (text(i, "_id")?, &i["state"]);
            let position_ms = number(s, "timeOffset").filter(|n| *n > 0)?;
            if i["removed"] == true && i["temp"] != true { return None; }
            let (kind, episode) = match i["type"].as_str()? { "movie" => (Kind::Movie, String::new()), "series" => (Kind::Series, text(s, "video_id")?), _ => return None };
            Some(ResumePoint { kind, remote_id: id, episode, position_ms, duration_ms: number(s, "duration").unwrap_or(0), at: s["lastWatched"].as_str().and_then(when).unwrap_or(0) })
        }).collect())
    }
    /// As Stremio's apps save it: the library's item with its state changed, or a new one that is watched but not in the library.
    fn save(&self, key: &str, r: &Report, now: i64) -> Result<()> {
        if addon_urls(key).is_some() { return Ok(()); }
        use serde_json::json;
        let mut old = self.post("datastoreGet", json!({ "type": "DatastoreGet", "authKey": key, "collection": "libraryItem", "ids": [r.remote_id], "all": false }))?;
        let at = iso(now);
        let mut item = old.get_mut(0).map(Json::take).filter(Json::is_object).unwrap_or_else(|| json!({ "_id": r.remote_id, "name": r.title, "type": if r.kind == Kind::Movie { "movie" } else { "series" }, "poster": r.poster, "posterShape": "poster",
            "removed": true, "temp": true, "_ctime": at, "behaviorHints": { "defaultVideoId": null, "featuredVideoId": null, "hasScheduledVideos": false } }));
        let mut s = Some(item["state"].take()).filter(Json::is_object).unwrap_or_else(|| json!({ "timeWatched": 0, "overallTimeWatched": 0, "watched": null, "noNotif": false }));
        let was = |k: &str| number(&s, k).unwrap_or(0);
        let new = [("lastWatched", json!(at)), ("timeOffset", json!(if r.watched { 0 } else { r.position_ms })), ("duration", json!(if r.duration_ms > 0 { r.duration_ms } else { was("duration") })),
            ("video_id", json!(if r.episode.is_empty() { &r.remote_id } else { &r.episode })), ("timesWatched", json!(was("timesWatched") + r.watched as i64)), ("flaggedWatched", json!(if r.watched { 1 } else if r.position_ms == 0 { 0 } else { was("flaggedWatched") }))];
        for (k, v) in new { s[k] = v; }
        (item["state"], item["_mtime"]) = (s, json!(at));
        self.post("datastorePut", json!({ "type": "DatastorePut", "authKey": key, "collection": "libraryItem", "changes": [item] })).map(|_| ())
    }
}

/// Add-ons' film and series catalogs as categories.
pub struct StremioSource { account: Account, key: String, skip: Vec<String>, held: Mutex<Option<Arc<Vec<Addon>>>> }
impl StremioSource {
    pub fn new(key: String, skip: Vec<String>, account: Account) -> Self { Self { account, key, skip, held: Default::default() } }
    fn addons(&self) -> Result<Arc<Vec<Addon>>> {
        let mut h = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if h.is_none() { *h = Some(Arc::new(self.account.addons(&self.key)?)); }
        Ok(h.clone().expect("just read"))
    }
    fn categories(&self, kind: Kind) -> Result<Vec<Category>> { Ok(catalogs(&self.addons()?).into_iter().filter(|c| c.kind == kind && !self.skip.contains(&c.remote_id)).collect()) }
    fn get(&self, url: &str) -> Result<Json> { get(&self.account.http, url) }
    /// A catalog's pages, up to a count: they are open-ended. One that fails is empty, the others stay.
    fn catalog<T>(&self, key: &str, fetched: Fetched, make: impl Fn(&Json) -> Option<T>) -> Result<Option<Page<T>>> {
        let all = self.addons()?;
        let Some((a, c)) = all.iter().find_map(|a| Some((a, a.catalogs.iter().find(|c| c.key == key)?))) else { return Ok(Some(Page { items: vec![], total: 0, changes_only: false })) };
        let mut l: Vec<Json> = vec![];
        while l.len() < MOST {
            let skip = if l.is_empty() { String::new() } else { format!("/skip={}", l.len()) };
            let page = match self.get(&format!("{}/catalog/{}/{}{skip}.json", a.base, c.of, c.id)) { Ok(mut v) => match v["metas"].take() { Json::Array(p) => p, _ => vec![] }, Err(e) => { log::warn!("a Stremio catalog failed: {e}"); l.clear(); break } };
            let n = page.len();
            l.extend(page);
            fetched(l.len().min(MOST), None);
            if n < 10 { break; } // a short page is the last
        }
        l.truncate(MOST);
        let items: Vec<T> = l.iter().filter_map(make).collect();
        Ok(Some(Page { total: items.len(), items, changes_only: false }))
    }
    fn year(m: &Json) -> Option<i64> { text(m, "releaseInfo").or_else(|| text(m, "year"))?.get(..4)?.parse().ok() }
    fn rating(m: &Json) -> Option<f64> { m["imdbRating"].as_f64().or_else(|| m["imdbRating"].as_str()?.parse().ok()) }
    fn movie(m: &Json, cat: Option<&str>) -> Option<Movie> { let id = text(m, "id")?; Some(Movie { stream_url: Some(format!("{PLAY}movie/{id}")), remote_id: id, category_remote_id: cat.map(Into::into), name: text(m, "name").unwrap_or_default(), poster: text(m, "poster"), year: Self::year(m), rating: Self::rating(m), added: None }) }
    fn one_series(m: &Json, cat: Option<&str>) -> Option<Series> { Some(Series { remote_id: text(m, "id")?, category_remote_id: cat.map(Into::into), name: text(m, "name").unwrap_or_default(), poster: text(m, "poster"), year: Self::year(m), rating: Self::rating(m), added: None }) }
    fn meta(&self, of: &str, id: &str) -> Result<Json> {
        self.addons()?.iter().filter(|a| a.serves("meta", of, id)).find_map(|a| Some(self.get(&format!("{}/meta/{of}/{id}.json", a.base)).ok()?["meta"].take()).filter(|m| !m.is_null())).ok_or_else(|| Error::data("The add-ons have no details for that"))
    }
}
fn names(m: &Json, k: &str, most: usize) -> Option<String> { joined(list(m, k).iter().take(most).filter_map(|x| Some(x.as_str()?.to_string()))) }

impl PlaylistSource for StremioSource {
    fn live_categories(&self) -> Result<Vec<Category>> { Ok(vec![]) }
    fn live_channels(&self) -> Result<Vec<Channel>> { Ok(vec![]) }
    fn epg_urls(&self) -> Vec<String> { vec![] }
    fn vod_categories(&self) -> Result<Vec<Category>> { self.categories(Kind::Movie) }
    fn series_categories(&self) -> Result<Vec<Category>> { self.categories(Kind::Series) }
    fn movies(&self, _: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { whole(self.categories(Kind::Movie)?, |c| self.movies_in(c, None, &|_, _| ())) }
    fn series(&self, _: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { whole(self.categories(Kind::Series)?, |c| self.series_in(c, None, &|_, _| ())) }
    // Catalogs are rankings: there is no asking for changes only.
    fn movies_in(&self, cat: &str, _: Option<i64>, fetched: Fetched) -> Result<Option<Page<Movie>>> { self.catalog(cat, fetched, |m| Self::movie(m, Some(cat))) }
    fn series_in(&self, cat: &str, _: Option<i64>, fetched: Fetched) -> Result<Option<Page<Series>>> { self.catalog(cat, fetched, |m| Self::one_series(m, Some(cat))) }

    fn movie_detail(&self, id: &str) -> Result<MovieDetail> {
        let m = self.meta("movie", id)?;
        let mins = text(&m, "runtime").and_then(|r| r.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<i64>().ok());
        Ok(MovieDetail { movie: Self::movie(&m, None).unwrap_or_default(), backdrop: text(&m, "background"), plot: text(&m, "description"), genre: names(&m, "genres", 99), director: names(&m, "director", 99), cast: names(&m, "cast", 6), duration_secs: mins.map(|m| m * 60), height: None })
    }
    fn series_detail(&self, id: &str) -> Result<SeriesDetail> {
        let m = self.meta("series", id)?;
        let mut episodes: Vec<Episode> = list(&m, "videos").iter().filter_map(|v| {
            let vid = text(v, "id")?;
            Some(Episode { stream_url: format!("{PLAY}series/{vid}"), remote_id: vid, season: number(v, "season").unwrap_or(0), number: number(v, "episode").or_else(|| number(v, "number")).unwrap_or(0), title: text(v, "name").or_else(|| text(v, "title")).unwrap_or_default(), plot: text(v, "overview").or_else(|| text(v, "description")), thumb: text(v, "thumbnail"), duration_secs: None })
        }).filter(|e| e.season > 0).collect(); // season 0: specials and trailers
        episodes.sort_by_key(|e| (e.season, e.number));
        Ok(SeriesDetail { series: Self::one_series(&m, None).unwrap_or_default(), backdrop: text(&m, "background"), plot: text(&m, "description"), genre: names(&m, "genres", 99), episodes })
    }
    // shortcut: only titles in the chosen catalogs can show, the rest have no row here; add them to a category if people ask.
    fn resume_points(&self) -> Result<Vec<ResumePoint>> { self.account.continue_watching(&self.key) }
    fn report(&self, r: &Report) -> Result<()> { self.account.save(&self.key, r, crate::now_ms()) }
    /// Direct links only, in the add-ons' order: torrents and links to other sites can't play here.
    fn links(&self, saved_url: &str, first: bool) -> Result<Vec<(String, String)>> {
        static BREAK: OnceLock<regex::Regex> = OnceLock::new();
        let lines = BREAK.get_or_init(|| regex::Regex::new(r"\s*\n\s*").expect("a pattern"));
        let Some((of, id)) = saved_url.strip_prefix(PLAY).and_then(|p| p.split_once('/')) else { return Ok(vec![]) };
        let mut l = vec![];
        for a in self.addons()?.iter().filter(|a| a.serves("stream", of, id)) {
            let v = self.get(&format!("{}/stream/{of}/{id}.json", a.base)).unwrap_or_else(|e| { log::warn!("a Stremio add-on gave no streams: {e}"); Json::Null });
            for s in list(&v, "streams") {
                let Some(url) = text(s, "url").filter(|u| u.starts_with("http")) else { continue };
                let label = [text(s, "name"), text(s, "title").or_else(|| text(s, "description"))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                let label = lines.replace_all(&label, " ").trim().to_string();
                l.push((if label.is_empty() { a.name.clone() } else { label }.chars().take(140).collect(), url));
                if first { return Ok(l); }
            }
        }
        Ok(l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::test_db, http::testing::*};
    use serde_json::json;

    // As api.strem.io and Cinemeta answer, shortened. Cinemeta gives 50 a page.
    fn manifest(id: &str, more: Json) -> Json { let mut m = json!({ "id": id, "name": id.to_uppercase(), "types": ["movie", "series"], "idPrefixes": ["tt"] }); for (k, v) in more.as_object().unwrap() { m[k] = v.clone(); } m }
    fn cinemeta() -> Json { manifest("cinemeta", json!({ "resources": ["catalog", "meta"], "catalogs": [{ "type": "movie", "id": "top", "name": "Popular", "extra": [{ "name": "genre" }, { "name": "skip" }] }, { "type": "movie", "id": "year", "name": "New", "extra": [{ "name": "genre", "isRequired": true }] },
        { "type": "series", "id": "top", "name": "Popular", "extra": [] }, { "type": "series", "id": "last-videos", "extraRequired": ["lastVideosIds"] }] })) }
    fn direct() -> Json { manifest("direct", json!({ "resources": ["stream"], "catalogs": [] })) }
    fn metas(from: usize, n: usize) -> Json { json!({ "metas": (from..from + n).map(|i| json!({ "id": format!("tt{i}"), "type": "movie", "name": format!("Film {i}"), "releaseInfo": "2024", "imdbRating": "7.5", "poster": format!("https://p/{i}") })).collect::<Vec<_>>() }) }
    fn answer(p: &str, all: &str) -> Option<Json> {
        let addon = |p: &str, m: Json| json!({ "transportUrl": format!("https://a/{p}/manifest.json"), "manifest": m });
        Some(match p.strip_prefix("/web/")? {
            "api.strem.io/api/login" => if all.contains(r#""password":"good""#) { json!({ "result": { "authKey": "KEY" } }) } else { json!({ "error": { "code": 3, "message": "Wrong passphrase" } }) },
            "api.strem.io/api/addonCollectionGet" if all.contains(r#""KEY""#) => json!({ "result": { "addons": [addon("cm", cinemeta()), addon("tor", manifest("torrents", json!({ "resources": [{ "name": "stream", "types": ["movie"], "idPrefixes": ["tt"] }], "catalogs": [] }))), addon("dir", direct())] } }),
            "api.strem.io/api/addonCollectionGet" => json!({ "error": { "code": 1, "message": "Session does not exist" } }),
            "api.strem.io/api/datastorePut" => json!({ "result": { "success": true } }),
            "api.strem.io/api/datastoreGet" if all.contains(r#""all":false"#) => if all.contains("tt1") { json!({ "result": [{ "_id": "tt1", "type": "movie", "name": "Film", "removed": false, "temp": false, "_mtime": "x", "myField": 7, "state": { "timeOffset": 600000, "duration": 5400000, "timesWatched": 2, "flaggedWatched": 0, "timeWatched": 5 } }] }) } else { json!({ "result": [] }) },
            "api.strem.io/api/datastoreGet" => json!({ "result": [{ "_id": "tt1", "type": "movie", "removed": false, "temp": false, "state": { "timeOffset": 600000, "duration": 5400000, "lastWatched": "2026-11-20T21:00:00.000Z" } }, { "_id": "tt2", "type": "movie", "removed": false, "state": { "timeOffset": 0 } },
                { "_id": "tt3", "type": "movie", "removed": true, "temp": false, "state": { "timeOffset": 5000 } }, { "_id": "tt9", "type": "series", "removed": true, "temp": true, "state": { "timeOffset": 1200000, "duration": 3400000, "video_id": "tt9:1:2", "lastWatched": "2026-11-21T20:00:00.000Z" } }] }),
            "a/cm/manifest.json" => cinemeta(),
            "a/dir/manifest.json" => direct(),
            "a/cm/catalog/movie/top.json" => metas(0, 50),
            "a/cm/catalog/movie/top/skip=50.json" => metas(50, 3),
            "a/cm/catalog/series/top.json" => json!({ "metas": [{ "id": "tt9", "name": "Show", "releaseInfo": "2011–2019" }] }),
            "a/cm/meta/series/tt9.json" => json!({ "meta": { "id": "tt9", "name": "Show", "genres": ["Drama"], "background": "https://b", "videos": [{ "id": "tt9:1:2", "name": "Two", "season": 1, "episode": 2 }, { "id": "tt9:0:1", "name": "Preview", "season": 0, "episode": 1 }, { "id": "tt9:1:1", "name": "One", "season": 1, "episode": 1 }] } }),
            "a/tor/stream/movie/tt1.json" => json!({ "streams": [{ "name": "1080p", "infoHash": "abc" }] }),
            "a/dir/stream/movie/tt1.json" => json!({ "streams": [{ "ytId": "x" }, { "name": "HD", "url": "https://cdn/film.mp4" }, { "name": "Dir\n4K", "title": "Film.2160p\n20 GB", "url": "https://cdn/film-4k.mp4" }] }),
            "a/dir/stream/series/tt9:1:1.json" => json!({ "streams": [{ "infoHash": "def" }] }),
            _ => return None,
        })
    }
    fn setup() -> (crate::db::tempfile_dir::Dir, Server, Account) {
        let s = Server::new(|p, all| answer(p, all).map_or(Answer::status(404), |v| v.to_string().as_str().into()));
        let (d, db) = test_db();
        let a = Account { http: Arc::new(Http::pretending(&s.base)), db: Arc::new(db) };
        (d, s, a)
    }
    fn source(a: &Account, key: &str, skip: &[&str]) -> StremioSource { StremioSource::new(key.into(), skip.iter().map(|s| s.to_string()).collect(), a.clone()) }
    fn ids(l: &[Addon]) -> Vec<&str> { l.iter().map(|a| a.id.as_str()).collect() }
    fn report(id: &str, ep: &str, position_ms: i64, watched: bool) -> Report { Report { kind: if ep.is_empty() { Kind::Movie } else { Kind::Series }, remote_id: id.into(), episode: ep.into(), position_ms, duration_ms: 5_400_000, watched, title: "Film".into(), poster: None } }

    #[test] fn add_ons_by_address_need_no_account() {
        let (_d, s, a) = setup();
        let key = format!("{ADDONS}https://a/cm/manifest.json\nhttps://a/dir/manifest.json\nhttps://a/gone/manifest.json");
        assert_eq!(ids(&a.addons(&key).unwrap()), ["cinemeta", "direct"]);
        let x = source(&a, &key, &[]);
        assert_eq!(x.movies(&mut |_| ()).unwrap().len(), 53);
        assert_eq!(x.links("stremio:movie/tt1", true).unwrap()[0].1, "https://cdn/film.mp4");
        assert!(x.resume_points().unwrap().is_empty());
        x.report(&report("tt1", "", 900_000, false)).unwrap();
        assert!(!s.seen.lock().unwrap().iter().any(|p| p.contains("api.strem.io")));
        assert!(a.addons("addons:https://a/gone/manifest.json").is_err());
    }
    #[test] fn an_ended_session_keeps_the_add_ons() {
        let (_d, _s, a) = setup();
        a.db.set_secret(KEPT, r#"{"ENDED":["https://a/cm/manifest.json","https://a/tor/manifest.json","https://a/dir/manifest.json"]}"#).unwrap();
        assert_eq!(a.addons("KEY").unwrap().len(), 3);
        assert_eq!(a.kept()["KEY"].len(), 3);
        assert_eq!(ids(&a.addons("ENDED").unwrap()), ["cinemeta", "direct"]);
        assert!(a.addons("OTHER").is_err());
    }
    #[test] fn add_on_addresses_as_people_type_them() {
        assert_eq!(["a.b", "stremio://a.b/k=1/manifest.json", " http://10.0.0.2:7000/ ", "https://a.b/c/configure", "not an address"].map(|t| addon_manifest(t).unwrap_or_default()),
            ["https://a.b/manifest.json", "https://a.b/k=1/manifest.json", "http://10.0.0.2:7000/manifest.json", "https://a.b/c/manifest.json", ""]);
    }
    #[test] fn progress_keeps_the_librarys_item_and_makes_one_when_new() {
        let (_d, s, a) = setup();
        let t = when("2026-11-22T22:00:00Z").unwrap();
        a.save("KEY", &report("tt1", "", 900_000, false), t).unwrap();
        a.save("KEY", &report("tt9", "tt9:1:2", 0, true), t).unwrap();
        let put: Vec<Json> = s.bodies.lock().unwrap().iter().filter_map(|b| serde_json::from_slice::<Json>(b.as_ref()).ok()).filter(|b| b["type"] == "DatastorePut").map(|b| b["changes"][0].clone()).collect();
        let (kept, made) = (&put[0], &put[1]);
        assert_eq!((&kept["myField"], &kept["temp"], &kept["_mtime"]), (&json!(7), &json!(false), &json!("2026-11-22T22:00:00Z")));
        assert_eq!((&kept["state"]["timeOffset"], &kept["state"]["timesWatched"], &kept["state"]["timeWatched"]), (&json!(900_000), &json!(2), &json!(5)));
        assert_eq!((&made["temp"], &made["removed"], &made["type"]), (&json!(true), &json!(true), &json!("series")));
        assert_eq!((&made["state"]["timeOffset"], &made["state"]["flaggedWatched"], &made["state"]["video_id"]), (&json!(0), &json!(1), &json!("tt9:1:2")));
        assert_eq!(made["behaviorHints"]["hasScheduledVideos"], false);
    }
    #[test] fn continue_watching_follows_stremios_rule() {
        let (_d, _s, a) = setup();
        let at = |kind, id: &str, ep: &str, position_ms, duration_ms, t| ResumePoint { kind, remote_id: id.into(), episode: ep.into(), position_ms, duration_ms, at: when(t).unwrap() };
        assert_eq!(a.continue_watching("KEY").unwrap(), [at(Kind::Movie, "tt1", "", 600_000, 5_400_000, "2026-11-20T21:00:00Z"), at(Kind::Series, "tt9", "tt9:1:2", 1_200_000, 3_400_000, "2026-11-21T20:00:00Z")]);
    }
    #[test] fn signing_in_and_what_can_be_listed() {
        let (_d, _s, a) = setup();
        assert_eq!(a.with_password("me@x", "good").unwrap(), "KEY");
        assert_eq!(a.with_password("me@x", "bad").unwrap_err().to_string(), "Wrong email or password");
        assert_eq!(catalogs(&a.addons("KEY").unwrap()).iter().map(|c| (c.remote_id.as_str(), c.name.as_str(), c.kind)).collect::<Vec<_>>(), [("cinemeta/movie/top", "Popular · CINEMETA", Kind::Movie), ("cinemeta/series/top", "Popular · CINEMETA", Kind::Series)]);
    }
    #[test] fn titles_details_and_links() {
        let (_d, s, a) = setup();
        let x = source(&a, "KEY", &[]);
        let l = x.movies(&mut |_| ()).unwrap();
        assert_eq!((l.len(), l[0].name.as_str(), l[0].year, l[0].rating, l[0].stream_url.as_deref()), (53, "Film 0", Some(2024), Some(7.5), Some("stremio:movie/tt0")));
        assert_eq!(x.series(&mut |_| ()).unwrap()[0].name, "Show");
        assert_eq!(x.series_detail("tt9").unwrap().episodes.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["One", "Two"]);
        let links = |u| x.links(u, false).unwrap();
        assert_eq!(links("stremio:movie/tt1"), [("HD".to_string(), "https://cdn/film.mp4".to_string()), ("Dir 4K · Film.2160p 20 GB".into(), "https://cdn/film-4k.mp4".into())]);
        assert!(links("stremio:series/tt9:1:1").is_empty());
        s.seen.lock().unwrap().clear();
        assert!(source(&a, "KEY", &["cinemeta/movie/top"]).movies(&mut |_| ()).unwrap().is_empty());
        assert!(!s.seen.lock().unwrap().iter().any(|p| p.contains("catalog")));
    }
}
