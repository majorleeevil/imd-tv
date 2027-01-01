//! TMDB: scores, casts, logos and what is like a title, looked up with the user's own key (1.5's Tmdb.kt, TitleFinder and AutoLibrary),
//! and IntroDB: where episodes' intros are.
use crate::{Error, Result, db::{Db, all, marks, one}, http::{Http, Req}, lists::{self, VodItem}, model::Kind, names::{countries::{detect_country, language_of}, search_match::{fold_for_search, query_words}, title::{plain_title, year_in}}, now_ms, settings::Settings};
use rusqlite::params;
use serde_json::Value;
use std::{collections::{BTreeMap, HashMap, HashSet}, sync::{Arc, Mutex, RwLock}, time::Duration};

/// Fewer votes than this say nothing.
const MIN_VOTES: i64 = 10;
/// A score is kept a week, "not there" a day.
const HIT_MS: i64 = 7 * 86_400_000;
const MISS_MS: i64 = 86_400_000;
const PICTURES: &str = "https://image.tmdb.org/t/p/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status { Ok, Refused, Busy, Offline }
/// Why nothing came: `Refused` and `Busy` are TMDB's own no.
#[derive(Debug)]
enum No { Refused, Busy, Other }
type Asked<T> = std::result::Result<T, No>;

/// One episode; no score = too few votes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EpisodeInfo { pub plot: Option<String>, pub still: Option<String>, pub score: Option<f64>, pub aired: Option<String> }
/// The crew the Starring page lists, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Job { Director, Producer, ExecutiveProducer }
impl Job {
    const ALL: [Job; 3] = [Job::Director, Job::Producer, Job::ExecutiveProducer];
    /// TMDB's name for it, and the page's.
    pub fn name(self) -> &'static str { match self { Job::Director => "Director", Job::Producer => "Producer", Job::ExecutiveProducer => "Executive Producer" } }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Person { pub id: Option<i64>, pub name: String, pub role: Option<String>, pub photo: Option<String>, pub jobs: Vec<Job> }
/// A title's logo (a picture of its name), its actors in billing order, who directed and produced it, and its plot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details { pub logo: Option<String>, pub cast: Vec<Person>, pub crew: Vec<Person>, pub plot: Option<String> }
/// What TMDB says of a title in a list, under [`key`].
#[derive(Clone, Debug, PartialEq)]
struct Listed { key: String, genres: String, popularity: f64 }

/// "MOVIE|title|year" for a playlist's name for it (cleaned; the year in the name first, else the one given); none = no title.
pub fn key(k: Kind, name: &str, year: Option<i64>) -> Option<String> {
    let t = plain_title(name);
    if t.is_empty() { return None; }
    Some(format!("{}|{}|{}", k.name(), t.to_lowercase(), year_in(name).or(year).map_or(String::new(), |y| y.to_string())))
}
fn kind_of(key: &str) -> Kind { if key.starts_with("SERIES|") { Kind::Series } else { Kind::Movie } }
/// The key without its year, and the year.
fn cut(key: &str) -> (&str, &str) { key.rsplit_once('|').unwrap_or((key, "")) }

fn text(o: &Value, k: &str) -> Option<String> { o[k].as_str().map(str::trim).filter(|t| !t.is_empty()).map(Into::into) }
fn list<'a>(o: &'a Value, k: &str) -> &'a [Value] { o[k].as_array().map_or(&[], Vec::as_slice) }
fn score_of(o: &Value) -> Option<f64> { o["vote_average"].as_f64().filter(|_| o["vote_count"].as_i64().unwrap_or(0) >= MIN_VOTES).map(|v| (v * 10.0).round() / 10.0) }
fn genres_of(o: &Value) -> Vec<i64> { list(o, "genre_ids").iter().filter_map(Value::as_i64).collect() }
fn joined(l: &[i64]) -> String { l.iter().map(i64::to_string).collect::<Vec<_>>().join(",") }
/// A film's and a series' fields have other names.
fn title_of(o: &Value, k: Kind) -> Option<String> { text(o, if k == Kind::Series { "name" } else { "title" }) }
fn year_of(o: &Value, k: Kind) -> Option<i64> { o[if k == Kind::Series { "first_air_date" } else { "release_date" }].as_str()?.get(..4)?.parse().ok() }
fn part(k: Kind) -> &'static str { if k == Kind::Series { "tv" } else { "movie" } }

pub struct Tmdb { http: Arc<Http>, db: Arc<Db>, key: RwLock<String>, refused: Mutex<String>, index: Mutex<HashMap<Kind, (Vec<i64>, Arc<HashMap<String, i64>>)>> }

impl Tmdb {
    pub fn new(http: Arc<Http>, db: Arc<Db>) -> Self {
        let key = db.secret("tmdb").unwrap_or_default();
        Self { http, db, key: RwLock::new(key), refused: Default::default(), index: Default::default() }
    }
    /// The user's key; blank = none.
    pub fn key(&self) -> String { self.key.read().unwrap().clone() }
    pub fn has_key(&self) -> bool { !self.key.read().unwrap().is_empty() }
    pub fn set_key(&self, k: &str) -> Result<()> {
        self.db.set_secret("tmdb", k.trim())?;
        *self.key.write().unwrap() = k.trim().into();
        self.refused.lock().unwrap().clear();
        Ok(())
    }
    /// Whether TMDB takes the key.
    pub fn check(&self) -> Status {
        self.refused.lock().unwrap().clear();
        match self.get("configuration", &[]) { Ok(_) => Status::Ok, Err(No::Refused) => Status::Refused, Err(No::Busy) => Status::Busy, Err(No::Other) => Status::Offline }
    }

    fn get(&self, path: &str, q: &[(&str, &str)]) -> Asked<Value> {
        let key = self.key();
        // A screen of posters asks at once: none more with a key that was refused.
        if key.is_empty() || *self.refused.lock().unwrap() == key { return Err(No::Refused); }
        // A v4 read token is a JWT; anything else is a v3 key.
        let (bearer, token) = (format!("Bearer {key}"), key.starts_with("eyJ"));
        let mut u = url::Url::parse("https://api.themoviedb.org/3/").and_then(|b| b.join(path)).map_err(|_| No::Other)?;
        { let mut l = u.query_pairs_mut(); for (k, v) in q { l.append_pair(k, v); } if !token { l.append_pair("api_key", &key); } }
        let headers = [("Accept", "application/json"), ("Authorization", bearer.as_str())];
        // Never the address in a message: the key is in it.
        let r = self.http.send(u.as_str(), &Req { strict: true, timeout: Some(Duration::from_secs(20)), headers: &headers[..if token { 2 } else { 1 }], ..Default::default() }).map_err(|_| No::Other)?;
        match r.status() {
            401 => { log::info!("TMDB refused the key"); *self.refused.lock().unwrap() = key; Err(No::Refused) }
            429 => Err(No::Busy),
            200..300 => serde_json::from_str(&r.text(16 << 20).map_err(|_| No::Other)?).map_err(|_| No::Other),
            n => { log::info!("TMDB answered {n}"); Err(No::Other) }
        }
    }

    // --- One title ---

    /// The first match.
    fn search(&self, k: Kind, title: &str, year: Option<i64>) -> Asked<Option<Value>> {
        let (path, y) = (format!("search/{}", part(k)), year.map(|y| y.to_string()));
        let field = if k == Kind::Series { "first_air_date_year" } else { "year" };
        let mut q = vec![("query", title)];
        if let Some(y) = &y { q.push((field, y)); }
        if let Some(o) = list(&self.get(&path, &q)?, "results").first() { return Ok(Some(o.clone())); }
        // A playlist's year is often one off: without it, but then only a title that is the very same.
        let Some(y) = year else { return Ok(None) };
        let l = self.get(&path, &q[..1])?;
        Ok(list(&l, "results").iter().find(|o| title_of(o, k).is_some_and(|t| fold_for_search(&t) == fold_for_search(title)) && year_of(o, k).is_some_and(|x| (x - y).abs() <= 1)).cloned())
    }
    /// Its score and TMDB's number for it, from the last days' answers if it can.
    fn matched(&self, k: Kind, name: &str, year: Option<i64>) -> (Option<f64>, Option<i64>) {
        let Some(key) = key(k, name, year) else { return (None, None) };
        let now = now_ms();
        let held = self.db.read(|c| one(c, "SELECT score, tmdbId, fetchedAt FROM tmdb_score WHERE key = ?", [&key], |r| Ok((r.get::<_, Option<f64>>(0)?, r.get(1)?, r.get::<_, i64>(2)?)))).ok().flatten();
        if let Some((s, id, at)) = held && now - at < (if s.is_some() { HIT_MS } else { MISS_MS }) { return (s, id); }
        let Ok(o) = self.search(k, &plain_title(name), cut(&key).1.parse().ok()) else { return (None, None) };
        let (s, id) = (o.as_ref().and_then(score_of), o.as_ref().and_then(|o| o["id"].as_i64()));
        let (g, p) = o.map_or((String::new(), 0.0), |o| (joined(&genres_of(&o)), o["popularity"].as_f64().unwrap_or(0.0)));
        let kept = self.db.tx(|c| {
            c.execute("REPLACE INTO tmdb_score VALUES(?, ?, ?, ?)", params![key, s, id, now])?;
            c.execute("REPLACE INTO tmdb_title VALUES(?, ?, ?, ?)", params![key, g, p, now])
        });
        if let Err(e) = kept { log::warn!("a score wasn't kept: {e}"); }
        (s, id)
    }
    pub fn score(&self, k: Kind, name: &str, year: Option<i64>) -> Option<f64> { self.matched(k, name, year).0 }
    /// A season's episodes by number, their texts in `language` ("de").
    pub fn season(&self, name: &str, year: Option<i64>, season: i64, language: &str) -> BTreeMap<i64, EpisodeInfo> {
        let Some(id) = self.matched(Kind::Series, name, year).1 else { return Default::default() };
        let Ok(o) = self.get(&format!("tv/{id}/season/{season}"), &[("language", language)]) else { return Default::default() };
        list(&o, "episodes").iter().filter_map(|e| Some((e["episode_number"].as_i64()?, EpisodeInfo { plot: text(e, "overview"), still: text(e, "still_path").map(|p| format!("{PICTURES}w500{p}")), score: score_of(e), aired: text(e, "air_date") }))).collect()
    }
    pub fn details(&self, k: Kind, name: &str, year: Option<i64>, language: &str) -> Option<Details> {
        let id = self.matched(k, name, year).1?;
        let o = self.get(&format!("{}/{id}", part(k)), &[("append_to_response", "credits,images,translations"), ("include_image_language", &format!("{language},en,null"))]).ok()?;
        Some(details_of(&o, language))
    }
    /// What TMDB recommends to those who liked it, as keys.
    pub fn recommended(&self, k: Kind, name: &str, year: Option<i64>) -> Vec<String> {
        let Some(id) = self.matched(k, name, year).1 else { return vec![] };
        self.get(&format!("{}/{id}/recommendations", part(k)), &[]).map_or(vec![], |o| listed(&o, k).into_iter().map(|t| t.key).collect())
    }
    /// A series' number at IMDb ("tt0903747"), which IntroDB goes by.
    pub fn imdb_id(&self, name: &str, year: Option<i64>) -> Option<String> {
        let id = self.matched(Kind::Series, name, year).1?;
        text(&self.get(&format!("tv/{id}/external_ids"), &[]).ok()?, "imdb_id").filter(|t| t.starts_with("tt"))
    }

    // --- People ---

    /// The best-known person of that name: the whole of it, or how it starts once a second word is typed (a film's title mustn't find people).
    pub fn person(&self, query: &str) -> Option<(i64, String)> {
        let q = query_words(query).join(" ");
        if q.chars().count() < 4 { return None; }
        let o = self.get("search/person", &[("query", &q)]).ok()?;
        let popular = |p: &&Value| p["popularity"].as_f64().unwrap_or(0.0);
        let of = |p: &&Value| text(p, "name").is_some_and(|n| { let n = fold_for_search(&n); n == q || q.contains(' ') && n.starts_with(&q) }) && p["id"].is_i64();
        // Of two as popular the first, as 1.5's.
        let best = list(&o, "results").iter().filter(of).rev().max_by(|a, b| popular(a).total_cmp(&popular(b)))?;
        Some((best["id"].as_i64()?, text(best, "name")?))
    }
    /// What they acted in or directed (or `produced`), the most popular first; not talk shows and news, where everyone has been a guest.
    pub fn titles_with(&self, person: i64, produced: bool) -> Vec<String> {
        let Ok(o) = self.get(&format!("person/{person}/combined_credits"), &[]) else { return vec![] };
        let made = |r: &&Value| Job::ALL.iter().any(|j| (produced || *j == Job::Director) && r["job"] == j.name());
        let mut l: Vec<&Value> = list(&o, "cast").iter().chain(list(&o, "crew").iter().filter(made)).filter(|r| !genres_of(r).iter().any(|g| matches!(g, 10767 | 10763))).collect();
        l.sort_by(|a, b| b["popularity"].as_f64().unwrap_or(0.0).total_cmp(&a["popularity"].as_f64().unwrap_or(0.0)));
        let mut seen = HashSet::new();
        l.into_iter().filter_map(|r| { let k = if r["media_type"] == "tv" { Kind::Series } else { Kind::Movie }; key(k, &title_of(r, k)?, year_of(r, k)) }).filter(|k| seen.insert(k.clone())).collect()
    }

    // --- The playlists' own titles ---

    /// Those of `keys` the playlists have, in that order. `playlists`: those in use for a kind; `language`: the wanted copy's, in English.
    pub fn find(&self, keys: &[String], playlists: &dyn Fn(Kind) -> Result<Vec<i64>>, language: &str, s: &Settings) -> Result<Vec<(VodItem, Kind)>> {
        let mut found = HashMap::new();
        for k in [Kind::Movie, Kind::Series] {
            let wanted: Vec<&String> = keys.iter().filter(|x| kind_of(x) == k).collect();
            if wanted.is_empty() { continue; }
            let index = self.index(k, &playlists(k)?, language)?;
            let ids: Vec<(&String, i64)> = wanted.into_iter().filter_map(|x| Some((x, id_of(&index, x)?))).collect();
            let items: HashMap<i64, VodItem> = lists::titles_of(&self.db, k, &ids.iter().map(|x| x.1).collect::<Vec<_>>(), s)?.into_iter().map(|t| (t.id, t)).collect();
            for (key, id) in ids { if let Some(t) = items.get(&id) { found.insert(key.clone(), t.clone()); } }
        }
        let mut seen = HashSet::new();
        Ok(keys.iter().filter_map(|x| Some((found.get(x)?.clone(), kind_of(x)))).filter(|(t, k)| seen.insert((*k, t.id))).collect())
    }
    /// Kept until the playlists change: a big library takes a moment.
    fn index(&self, k: Kind, playlists: &[i64], language: &str) -> Result<Arc<HashMap<String, i64>>> {
        let mut of = playlists.to_vec();
        of.extend(library_stamp(&self.db, k)?);
        if let Some((was, i)) = self.index.lock().unwrap().get(&k) && *was == of { return Ok(i.clone()); }
        let i = Arc::new(title_index(&library(&self.db, k, playlists)?, k, language));
        self.index.lock().unwrap().insert(k, (of, i.clone()));
        Ok(i)
    }

    // --- Trending and the automatic library ---

    /// Fills `tmdb_title` from TMDB alone: its popular titles by genre first (a day apart), then each title those didn't cover, a few a
    /// second. What is stored stays, so later runs only look up new ones. `rows`: a kind's titles; `stored` hears of each batch and `pause`
    /// waits, false to stop. A refused key or no network ends it; "too many requests" waits a minute.
    pub fn fill(&self, library: bool, trending: bool, language: &str, rows: &dyn Fn(Kind) -> Result<Vec<TitleRow>>, stored: &dyn Fn(), pause: &dyn Fn(Duration) -> bool) -> Result<()> {
        let ask = |path: &str, q: &[(&str, &str)]| -> Result<Value> {
            for _ in 0..3 { match self.get(path, q) { Ok(v) => return Ok(v), Err(No::Busy) => if !pause(Duration::from_secs(60)) { break }, Err(_) => break } }
            Err(Error::net("TMDB didn't answer"))
        };
        let old = |name: &str, k: Kind, ms: i64| -> Result<bool> { Ok(self.db.state(&format!("{name}_{}", k.name()))?.and_then(|t| t.parse::<i64>().ok()).is_none_or(|t| now_ms() - t > ms)) };
        let kinds = [Kind::Movie, Kind::Series];
        for k in kinds {
            if library {
                let o = ask(&format!("genre/{}/list", part(k)), &[("language", language)])?;
                let names: BTreeMap<String, &str> = list(&o, "genres").iter().filter_map(|g| Some((g["id"].as_i64()?.to_string(), g["name"].as_str()?))).collect();
                self.db.set_state(&format!("genres_{}", k.name()), Some(&serde_json::to_string(&names)?))?;
            }
            if trending && old("trending_at", k, 6 * 3_600_000)? {
                let mut l: Vec<String> = vec![];
                for p in 1..=3 { for t in listed(&ask(&format!("trending/{}/week", part(k)), &[("page", &p.to_string())])?, k) { if !l.contains(&t.key) { l.push(t.key); } } }
                self.db.set_state(&format!("trending_{}", k.name()), Some(&l.join("\n")))?;
                self.db.set_state(&format!("trending_at_{}", k.name()), Some(&now_ms().to_string()))?;
                stored();
            }
        }
        if !library { return Ok(()); }
        for k in kinds {
            if !old("lists_at", k, 24 * 3_600_000)? { continue; }
            for g in genre_names(&self.db, k)?.keys() {
                for p in 1..=5 { let l = listed(&ask(&format!("discover/{}", part(k)), &[("with_genres", &g.to_string()), ("sort_by", "popularity.desc"), ("page", &p.to_string())])?, k); self.keep(&l)?; }
                stored();
            }
            self.db.set_state(&format!("lists_at_{}", k.name()), Some(&now_ms().to_string()))?;
        }
        for k in kinds {
            let mut have: HashSet<String> = self.db.read(|c| all(c, "SELECT key FROM tmdb_title", [], |r| r.get(0)))?.into_iter().collect();
            let names: HashSet<String> = have.iter().map(|x| cut(x).0.to_string()).collect();
            let mut batch = vec![];
            for r in rows(k)? {
                let Some(x) = key(k, &r.name, r.year) else { continue };
                // A title the library gives no year matches a listed one by name, as the categories do.
                if have.contains(&x) || cut(&x).1.is_empty() && names.contains(cut(&x).0) { continue; }
                let y = cut(&x).1.to_string();
                let title = plain_title(&r.name);
                let mut q = vec![("query", title.as_str())];
                if !y.is_empty() { q.push((if k == Kind::Series { "first_air_date_year" } else { "year" }, &y)); }
                let o = ask(&format!("search/{}", part(k)), &q);
                if o.is_err() { self.keep(&batch)?; }
                let o = o?;
                let first = list(&o, "results").first();
                batch.push(Listed { key: x.clone(), genres: first.map_or(String::new(), |o| joined(&genres_of(o))), popularity: first.and_then(|o| o["popularity"].as_f64()).unwrap_or(0.0) });
                have.insert(x);
                let go = pause(Duration::from_millis(250));
                if batch.len() >= 50 || !go { self.keep(&batch)?; batch.clear(); stored(); }
                if !go { return Ok(()); }
            }
            self.keep(&batch)?;
        }
        stored();
        Ok(())
    }
    fn keep(&self, l: &[Listed]) -> Result<()> { self.db.tx(|c| { for t in l { c.execute("REPLACE INTO tmdb_title VALUES(?, ?, ?, ?)", params![t.key, t.genres, t.popularity, now_ms()])?; } Ok(()) }) }
}

fn details_of(o: &Value, language: &str) -> Details {
    // Some logos are .svg, which the app doesn't draw.
    let logos: Vec<&Value> = list(&o["images"], "logos").iter().filter(|l| l["file_path"].as_str().is_some_and(|p| p.ends_with(".png"))).collect();
    let logo = logos.iter().find(|l| l["iso_639_1"] == language).or(logos.iter().find(|l| l["iso_639_1"] == "en")).or(logos.first());
    let people = |k: &str| -> Vec<Person> { list(&o["credits"], k).iter().filter_map(|a| Some(Person { id: a["id"].as_i64(), name: text(a, "name")?, role: text(a, "character"), photo: text(a, "profile_path").map(|p| format!("{PICTURES}w185{p}")), jobs: Job::ALL.into_iter().filter(|j| a["job"] == j.name()).collect() })).collect() };
    // One entry a person: who directed and produced is in the list once for each.
    let mut crew: Vec<Person> = vec![];
    for p in people("crew").into_iter().filter(|p| !p.jobs.is_empty()) {
        match crew.iter_mut().find(|c| if c.id.is_some() || p.id.is_some() { c.id == p.id } else { c.name == p.name }) { Some(c) => { for j in p.jobs { if !c.jobs.contains(&j) { c.jobs.push(j); } } c.jobs.sort(); } None => crew.push(p) }
    }
    crew.sort_by_key(|p| p.jobs[0]);
    let plot = list(&o["translations"], "translations").iter().filter(|t| t["iso_639_1"] == language).find_map(|t| text(&t["data"], "overview")).or_else(|| text(o, "overview"));
    Details { logo: logo.and_then(|l| text(l, "file_path")).map(|p| format!("{PICTURES}w500{p}")), cast: people("cast"), crew, plot }
}
fn listed(o: &Value, k: Kind) -> Vec<Listed> { list(o, "results").iter().filter_map(|r| Some(Listed { key: key(k, &title_of(r, k)?, year_of(r, k))?, genres: joined(&genres_of(r)), popularity: r["popularity"].as_f64().unwrap_or(0.0) })).collect() }

// --- Over the library ---

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TitleRow { pub id: i64, pub name: String, pub year: Option<i64> }
fn table(k: Kind) -> &'static str { if k == Kind::Series { "series" } else { "movie" } }
/// The titles of these playlists in shown, unlocked categories, newest first.
pub fn library(db: &Db, k: Kind, playlists: &[i64]) -> Result<Vec<TitleRow>> {
    db.read(|c| all(c, &format!("SELECT m.id, m.name, m.year FROM {} m JOIN category c ON c.id = m.categoryId WHERE m.providerId IN ({}) AND c.hidden = 0 AND c.locked = 0 AND c.parentalLock = 0 ORDER BY m.addedAt DESC, m.id", table(k), marks(playlists.len())), rusqlite::params_from_iter(playlists), |r| Ok(TitleRow { id: r.get(0)?, name: r.get(1)?, year: r.get(2)? })))
}
/// Changes when [`library`]'s answer may have.
pub fn library_stamp(db: &Db, k: Kind) -> Result<[i64; 3]> {
    db.read(|c| c.query_row(&format!("SELECT (SELECT count(*) FROM {0}), (SELECT coalesce(max(id), 0) FROM {0}), (SELECT coalesce(sum(id * (1 + hidden + 2 * locked + 4 * parentalLock)), 0) FROM category)", table(k)), [], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?])))
}

/// The library's titles by [`key`]: of several copies the one tagged as in `language` ("EN - "), else with no tag, else the first.
fn title_index(l: &[TitleRow], k: Kind, language: &str) -> HashMap<String, i64> {
    let mut best: HashMap<String, (u8, i64)> = HashMap::new();
    for r in l {
        let Some(x) = key(k, &r.name, r.year) else { continue };
        let had = best.get(&x).map(|b| b.0);
        if had == Some(0) { continue; }
        let rank = match language_of(detect_country(&r.name).as_deref()) { x if x == language => 0, "Other" => 1, _ => 2 };
        if had.is_none_or(|h| rank < h) { best.insert(x, (rank, r.id)); }
    }
    best.into_iter().map(|(k, v)| (k, v.1)).collect()
}
/// A title the library gives no year is found by its name.
fn id_of(index: &HashMap<String, i64>, key: &str) -> Option<i64> { index.get(key).or_else(|| index.get(&format!("{}|", cut(key).0))).copied() }

/// The titles by genre, most popular first and each once, and this week's trending ones the library has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Auto { pub genres: Vec<(i64, String, Vec<i64>)>, pub trending: Vec<i64> }
/// A genre lists this many titles.
const MOST: usize = 600;

fn genre_names(db: &Db, k: Kind) -> Result<BTreeMap<i64, String>> { Ok(db.state(&format!("genres_{}", k.name()))?.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()) }
fn genre_index(l: &[TitleRow], known: &HashMap<String, (String, f64)>, k: Kind) -> HashMap<i64, Vec<i64>> {
    // A title with no year takes the most popular of that name.
    let mut by_name: HashMap<&str, &String> = HashMap::new();
    for (x, v) in known { let n = by_name.entry(cut(x).0).or_insert(x); if known[*n].1 < v.1 { *n = x; } }
    let (mut seen, mut out) = (HashSet::new(), HashMap::<i64, Vec<(f64, i64)>>::new());
    for r in l {
        let Some(x) = key(k, &r.name, r.year) else { continue };
        let Some(x) = known.get_key_value(&x).map(|e| e.0).or_else(|| cut(&x).1.is_empty().then(|| by_name.get(cut(&x).0).copied()).flatten()) else { continue };
        let (genres, popular) = &known[x];
        if genres.is_empty() || !seen.insert(x) { continue; }
        for g in genres.split(',').filter_map(|g| g.parse().ok()) { out.entry(g).or_default().push((*popular, r.id)); }
    }
    out.into_iter().map(|(g, mut l)| { l.sort_by(|a, b| b.0.total_cmp(&a.0)); (g, l.into_iter().take(MOST).map(|x| x.1).collect()) }).collect()
}
/// `own`: the playlists the genres gather from; `every`: those Trending looks in.
pub fn auto(db: &Db, k: Kind, own: Option<&[i64]>, every: Option<&[i64]>, language: &str) -> Result<Auto> {
    let mut a = Auto::default();
    if let Some(p) = own {
        let known: HashMap<String, (String, f64)> = db.read(|c| all(c, "SELECT key, genres, popularity FROM tmdb_title", [], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?)))))?.into_iter().collect();
        let names = genre_names(db, k)?;
        a.genres = genre_index(&library(db, k, p)?, &known, k).into_iter().filter_map(|(g, l)| Some((g, names.get(&g)?.clone(), l))).collect();
        a.genres.sort_by(|a, b| a.1.cmp(&b.1));
    }
    if let Some(p) = every && let Some(l) = db.state(&format!("trending_{}", k.name()))?.filter(|l| !l.is_empty()) {
        let index = title_index(&library(db, k, p)?, k, language);
        let mut seen = HashSet::new();
        a.trending = l.lines().filter_map(|x| id_of(&index, x)).filter(|i| seen.insert(*i)).collect();
    }
    Ok(a)
}

// --- IntroDB ---

/// A part of an episode to offer to skip, in ms: its intro, or the recap of earlier ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkipPart { pub from: i64, pub to: i64, pub recap: bool }
/// Where the series' intros and recaps are, from introdb.app's users. No key; one it doesn't know gives nothing.
pub fn intro_parts(http: &Http, imdb: &str, season: i64, episode: i64) -> Result<Vec<SkipPart>> {
    let r = http.get(&format!("https://api.introdb.app/segments?imdb_id={imdb}&season={season}&episode={episode}"), &Req { strict: true, timeout: Some(Duration::from_secs(20)), headers: &[("Accept", "application/json")], ..Default::default() })?;
    Ok(parts_of(&serde_json::from_str(&r.text(1 << 20)?)?))
}
fn parts_of(o: &Value) -> Vec<SkipPart> {
    ["recap", "intro"].iter().filter_map(|k| { let p = &o[k]; Some(SkipPart { from: p["start_ms"].as_i64().unwrap_or(0), to: p["end_ms"].as_i64()?, recap: *k == "recap" }) }).filter(|p| p.to - p.from >= 5_000).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::{rows::{CategoryRow, MovieRow, ProviderRow}, test_db, tempfile_dir::Dir}, http::testing::{Answer, Server}};
    use serde_json::json;

    fn tmdb(k: &str, f: impl Fn(&str, &str) -> Answer + Send + Sync + 'static) -> (Dir, Server, Tmdb) {
        let (d, db) = test_db();
        let s = Server::new(move |p, all| f(p.strip_prefix("/web/api.themoviedb.org").unwrap_or("elsewhere"), all));
        let t = Tmdb::new(Arc::new(Http::pretending(&s.base)), Arc::new(db));
        t.set_key(k).unwrap();
        (d, s, t)
    }
    fn found(avg: f64, votes: i64) -> Answer { json!({"results": [{"id": 603, "vote_average": avg, "vote_count": votes}, {"id": 1, "vote_average": 2.0, "vote_count": 99}]}).to_string().into() }
    fn asked(s: &Server) -> Vec<String> { s.seen.lock().unwrap().iter().map(|p| p.replace("/web/api.themoviedb.org", "")).collect() }

    #[test] fn a_key_in_the_address_or_a_token_as_bearer() {
        let (_d, s, t) = tmdb(" abc123 ", |_, _| found(8.234, 25000));
        assert_eq!(t.score(Kind::Movie, "EN - The Matrix (1999)", None), Some(8.2));
        assert_eq!(asked(&s), ["/3/search/movie?query=The+Matrix&year=1999&api_key=abc123"]);
        let (_d, s, t) = tmdb("eyJhbGciOi.x.y", |_, all| if all.to_lowercase().contains("authorization: bearer eyjhbgcioi.x.y") { found(7.0, 100) } else { Answer::status(401) });
        assert_eq!(t.score(Kind::Series, "Severance", Some(2022)), Some(7.0));
        assert_eq!(asked(&s), ["/3/search/tv?query=Severance&first_air_date_year=2022"]);
    }
    #[test] fn the_key_is_kept_sealed() {
        let (d, _s, t) = tmdb("S3cretKey", |_, _| found(7.0, 9));
        assert_eq!((t.score(Kind::Movie, "Tiny Film", None), t.db.secret("tmdb").as_deref()), (None, Some("S3cretKey")));
        for f in std::fs::read_dir(&d.0).unwrap() { assert!(!std::fs::read(f.unwrap().path()).unwrap().windows(9).any(|w| w == b"S3cretKey")); }
    }
    #[test] fn a_refused_key_asks_no_more_and_nothing_is_kept_of_it() {
        let (_d, s, t) = tmdb("k", |_, all| if all.contains("api_key=k ") { Answer::status(401) } else { Answer::status(429) });
        assert_eq!((t.score(Kind::Movie, "Alien", Some(1979)), t.score(Kind::Movie, "Aliens", Some(1986)), asked(&s).len()), (None, None, 1));
        assert_eq!(t.check(), Status::Refused);
        t.set_key("other").unwrap();
        assert_eq!((t.check(), t.score(Kind::Movie, "Alien", Some(1979))), (Status::Busy, None));
        assert_eq!(t.db.read(|c| c.query_row("SELECT count(*) FROM tmdb_score", [], |r| r.get::<_, i64>(0))).unwrap(), 0);
        let (_d, s, t) = tmdb("", |_, _| found(1.0, 99));
        assert!(t.score(Kind::Movie, "Heat", None).is_none() && asked(&s).is_empty());
    }
    #[test] fn scores_are_kept_a_week_and_misses_a_day() {
        let (_d, s, t) = tmdb("k", |p, _| if p.contains("Heat") { found(6.5, 50) } else { "{\"results\":[]}".into() });
        let older = |by: i64| t.db.tx(|c| c.execute("UPDATE tmdb_score SET fetchedAt = fetchedAt - ?", [by])).unwrap();
        for _ in 0..2 { assert_eq!((t.score(Kind::Movie, "Heat", Some(1995)), t.score(Kind::Movie, "Nothing", None)), (Some(6.5), None)); }
        assert_eq!(asked(&s).len(), 2);
        older(MISS_MS + 1);
        for _ in 0..2 { t.score(Kind::Movie, "Heat", Some(1995)); t.score(Kind::Movie, "Nothing", None); }
        assert_eq!(asked(&s).len(), 3);
        older(HIT_MS);
        t.score(Kind::Movie, "Heat", Some(1995));
        assert_eq!(asked(&s).len(), 4);
    }
    #[test] fn a_year_one_off_still_finds_the_same_title() {
        let (_d, _s, t) = tmdb("k", |p, _| if p.contains("year=") { "{\"results\":[]}".into() } else { json!({"results": [{"id": 1, "title": "Heat Wave", "release_date": "1996-01-01"}, {"id": 2, "title": "Heat", "release_date": "1995-12-15"}]}).to_string().into() });
        assert_eq!((t.matched(Kind::Movie, "Heat", Some(1996)).1, t.matched(Kind::Movie, "Heat", Some(1999)).1), (Some(2), None));
    }
    #[test] fn a_season_by_number() {
        let (_d, s, t) = tmdb("k", |p, _| if p.contains("season") { json!({"episodes": [{"episode_number": 1, "overview": "It starts.", "still_path": "/a.jpg", "vote_average": 8.14, "vote_count": 50, "air_date": "2022-02-18"}, {"episode_number": 2, "overview": "", "still_path": null, "vote_average": 9.0, "vote_count": 2}]}).to_string().into() } else { found(8.0, 100) });
        let e = t.season("Severance", Some(2022), 1, "de");
        assert!(asked(&s)[1].starts_with("/3/tv/603/season/1?language=de"));
        assert_eq!(e[&1], EpisodeInfo { plot: Some("It starts.".into()), still: Some("https://image.tmdb.org/t/p/w500/a.jpg".into()), score: Some(8.1), aired: Some("2022-02-18".into()) });
        assert_eq!(e[&2], EpisodeInfo::default());
    }
    #[test] fn logo_cast_crew_and_plot() {
        let o = json!({"overview": "A heist.", "translations": {"translations": [{"iso_639_1": "de", "data": {"overview": "Ein Coup."}}, {"iso_639_1": "fr", "data": {"overview": ""}}]},
            "images": {"logos": [{"file_path": "/a.svg", "iso_639_1": "de"}, {"file_path": "/en.png", "iso_639_1": "en"}, {"file_path": "/de.png", "iso_639_1": "de"}]},
            "credits": {"cast": [{"name": "Al Pacino", "character": "Vincent", "profile_path": "/p.jpg"}, {"name": "Extra", "character": "", "profile_path": null}],
                "crew": [{"id": 7, "name": "Art Linson", "job": "Producer"}, {"id": 8, "name": "Someone", "job": "Editor"}, {"id": 9, "name": "Michael Mann", "job": "Producer"}, {"id": 9, "name": "Michael Mann", "job": "Director"}]}});
        let d = details_of(&o, "de");
        assert_eq!((d.logo.as_deref(), d.plot.as_deref()), (Some("https://image.tmdb.org/t/p/w500/de.png"), Some("Ein Coup.")));
        assert_eq!(d.cast[0], Person { name: "Al Pacino".into(), role: Some("Vincent".into()), photo: Some("https://image.tmdb.org/t/p/w185/p.jpg".into()), ..Default::default() });
        assert_eq!(d.crew.iter().map(|p| (p.name.as_str(), p.jobs.as_slice())).collect::<Vec<_>>(), [("Michael Mann", &[Job::Director, Job::Producer][..]), ("Art Linson", &[Job::Producer])]);
        assert_eq!((details_of(&o, "fr").plot.as_deref(), details_of(&o, "fr").logo.as_deref()), (Some("A heist."), Some("https://image.tmdb.org/t/p/w500/en.png")));
    }
    #[test] fn people_are_found_by_name_not_by_a_title() {
        let (_d, s, t) = tmdb("k", |_, _| json!({"results": [{"id": 1, "name": "Tom Hanks", "popularity": 50.0}, {"id": 2, "name": "Tom Hanks Jr", "popularity": 1.0}, {"id": 3, "name": "Alien Ant", "popularity": 2.0}]}).to_string().into());
        assert_eq!(["tom hanks", "Tom Han", "alien", "tom"].map(|q| t.person(q).map(|p| p.0)), [Some(1), Some(1), None, None]);
        assert_eq!(asked(&s).len(), 3, "too short to ask");
    }
    #[test] fn a_person_s_titles() {
        let (_d, _s, t) = tmdb("k", |_, _| json!({"cast": [{"media_type": "movie", "title": "Big", "release_date": "1988-06-03", "popularity": 5}, {"media_type": "tv", "name": "Late Show", "first_air_date": "2015-01-01", "popularity": 99, "genre_ids": [10767]}],
            "crew": [{"media_type": "movie", "title": "Larry Crowne", "release_date": "2011-06-30", "popularity": 9, "job": "Director"}, {"media_type": "movie", "title": "Produced", "release_date": "2001-01-01", "popularity": 70, "job": "Producer"}]}).to_string().into());
        assert_eq!(t.titles_with(31, false), ["MOVIE|larry crowne|2011", "MOVIE|big|1988"]);
        assert_eq!(t.titles_with(31, true)[0], "MOVIE|produced|2001");
    }

    fn rows(l: &[(i64, &str, Option<i64>)]) -> Vec<TitleRow> { l.iter().map(|(id, n, y)| TitleRow { id: *id, name: n.to_string(), year: *y }).collect() }
    fn known(l: &[(&str, &str, f64)]) -> HashMap<String, (String, f64)> { l.iter().map(|(k, g, p)| (k.to_string(), (g.to_string(), *p))).collect() }
    #[test] fn genres_most_popular_first_and_each_title_once() {
        let l = rows(&[(1, "Small", Some(2001)), (2, "Big", Some(2002)), (3, "Unknown", Some(2003)), (4, "Alien (1979)", None), (5, "Alien [1979]", None), (6, "Solo", None)]);
        let g = genre_index(&l, &known(&[("MOVIE|small|2001", "27", 5.0), ("MOVIE|big|2002", "27", 50.0), ("MOVIE|unknown|2003", "", 0.0), ("MOVIE|alien|1979", "27,878", 20.0), ("MOVIE|solo|1996", "18", 1.0), ("MOVIE|solo|2018", "878", 9.0)]), Kind::Movie);
        assert_eq!((&g[&27], &g[&878], g.len()), (&vec![2, 4, 1], &vec![4, 6], 2));
    }
    #[test] fn the_copy_in_the_computer_s_language_first() {
        let l = rows(&[(0, "ES - Inception (2010)", None), (1, "8K - Inception (2010)", None), (2, "EN - Inception (2010)", None), (3, "4K-DE-DV - Inception (2010)", None)]);
        let pick = |n: usize, lang| title_index(&l[..n], Kind::Movie, lang)["MOVIE|inception|2010"];
        assert_eq!((pick(4, "English"), pick(4, "German"), pick(4, "French"), pick(1, "English")), (2, 3, 1, 0));
    }
    #[test] fn fills_the_library_asks_once_and_trending_keeps_its_order() {
        let (_d, s, t) = tmdb("k", |p, _| match p {
            p if p.starts_with("/3/genre/") => json!({"genres": [{"id": 27, "name": "Horror"}]}).to_string(),
            p if p.starts_with("/3/discover/movie") => json!({"results": [{"title": "Alien", "release_date": "1979-05-25", "genre_ids": [27], "popularity": 50.0}]}).to_string(),
            p if p.starts_with("/3/search/movie") && p.contains("Obscure") => json!({"results": [{"title": "Obscure Film", "genre_ids": [18], "popularity": 1.0}]}).to_string(),
            p if p.starts_with("/3/trending/movie") => json!({"results": [{"title": "Obscure Film", "release_date": "2026-01-01"}, {"title": "Not there"}, {"title": "Alien", "release_date": "1979-05-25"}]}).to_string(),
            _ => "{\"results\":[]}".into() }.into());
        let p = t.db.save_provider(&ProviderRow { name: "P".into(), enabled: true, ..Default::default() }).unwrap();
        let ids: Vec<i64> = t.db.tx(|c| {
            let k = CategoryRow { provider_id: p, kind: Kind::Movie, remote_id: "1".into(), name: "All".into(), ..Default::default() }.insert(c)?;
            ["Alien (1979)", "Obscure Film", "Nobody Knows"].iter().map(|n| MovieRow { provider_id: p, category_id: Some(k), remote_id: n.to_string(), name: n.to_string(), ..Default::default() }.insert(c)).collect()
        }).unwrap();
        let run = || t.fill(true, true, "en", &|k| library(&t.db, k, &[p]), &|| (), &|_| true).unwrap();
        run();
        let searches = || asked(&s).iter().filter(|p| p.starts_with("/3/search")).count();
        assert_eq!(searches(), 2, "Alien came with its genre");
        let a = auto(&t.db, Kind::Movie, Some(&[p]), Some(&[p]), "English").unwrap();
        assert_eq!((a.genres, a.trending), (vec![(27, "Horror".to_string(), vec![ids[0]])], vec![ids[1], ids[0]]));
        run();
        assert_eq!(searches(), 2, "what isn't there isn't asked for again");
        let l = t.find(&["MOVIE|alien|1979".into(), "SERIES|x|".into(), "MOVIE|obscure film|2020".into()], &|_| Ok(vec![p]), "English", &Settings::default()).unwrap();
        assert_eq!(l.iter().map(|x| x.0.id).collect::<Vec<_>>(), [ids[0], ids[1]]);
    }
    #[test] fn a_refused_key_stops_the_fill() {
        let (_d, s, t) = tmdb("k", |_, _| Answer::status(401));
        assert!(t.fill(true, true, "en", &|_| Ok(vec![]), &|| (), &|_| true).is_err());
        assert_eq!(asked(&s).len(), 1);
    }
    #[test] fn intros_and_recaps() {
        assert_eq!(parts_of(&json!({"intro": {"start_ms": 60000, "end_ms": 90000}, "recap": {"start_ms": null, "end_ms": 45000}, "outro": null})), [SkipPart { from: 0, to: 45_000, recap: true }, SkipPart { from: 60_000, to: 90_000, recap: false }]);
        assert!(parts_of(&json!({"intro": null, "recap": {"end_ms": 3000}})).is_empty());
    }
}
