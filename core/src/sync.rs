//! Updating a playlist: its lists are fetched first and then written, so a failure leaves what was there.
use crate::{Error, Result, db::{Db, all, each_ids, one, rows::*}, merge::{self, MergeOptions}, model::*, names::countries::{detect_country, matches_language}, now_ms, source::{Fetched, Page, PlaylistSource, side_by_side}};
use rusqlite::{Connection, ToSql, params, types::Value};
use std::collections::{HashMap, HashSet};

/// Remote id of the category made for items without a (known) one.
pub const UNCATEGORISED: &str = "";
/// On a first load, this many titles are saved as they arrive: a big portal takes many minutes.
const EARLY: usize = 500;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncResult {
    pub categories: usize, pub channels: usize, pub movies: usize, pub series: usize, pub newly_hidden: usize,
    /// Malformed entries left out.
    pub skipped: usize,
    /// A channel was added, changed or removed, so the guide has to be matched again.
    pub channels_changed: bool,
}

/// How far an update is.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    Connecting,
    Loading { kind: Kind, done: Option<usize>, total: Option<usize> },
    /// `items` none: this playlist doesn't load that kind.
    Loaded { kind: Kind, items: Option<usize> },
}

#[derive(Clone, Default)]
pub struct SyncOptions {
    /// Match my language: what new categories must be in to start shown.
    pub keep_language: Option<String>,
    pub merge: MergeOptions,
    /// Leave these alone for now.
    pub skip: Vec<Kind>,
    /// Media servers: only what changed since then (epoch ms), for a library with nothing removed.
    pub since: Option<i64>,
}

struct Part { categories: usize, items: usize, hidden: usize, changed: bool }

pub fn sync(db: &Db, provider: i64, source: &dyn PlaylistSource, o: &SyncOptions, on: &mut dyn FnMut(Stage)) -> Result<SyncResult> {
    // Asked again each time: a kind can be switched off, or the playlist removed, while this runs.
    let loads = |k: Kind| -> Result<bool> {
        let off: String = db.read(|c| one(c, "SELECT contentOff FROM provider WHERE id = ?", [provider], |r| r.get(0)))?.ok_or(Error::Cancelled)?;
        Ok(!off.split(',').any(|x| x == k.name()))
    };
    let first_time = db.read(|c| one(c, "SELECT lastSync FROM provider WHERE id = ?", [provider], |r| r.get::<_, Option<i64>>(0)))?.flatten().is_none();
    let mut r = SyncResult::default();
    let (mut connected, mut kept) = (false, false);
    on(Stage::Connecting);
    for &kind in Kind::ALL {
        if o.skip.contains(&kind) { on(Stage::Loaded { kind, items: None }); continue; }
        if !loads(kind)? { clear(db, provider, kind)?; on(Stage::Loaded { kind, items: None }); continue; }
        let start = Stage::Loading { kind, done: None, total: None };
        if connected { on(start.clone()); }
        let cats = match kind { Kind::Live => source.live_categories(), Kind::Movie => source.vod_categories(), Kind::Series => source.series_categories() }?;
        // A server in trouble answers with an empty list: what is here isn't thrown away for that.
        let cats = if cats.is_empty() { kept_categories(db, provider, kind)? } else { cats };
        if !connected { connected = true; on(start); }
        let mut early = 0;
        let part = match kind {
            Kind::Live => { let l = source.live_channels()?; whole(db, provider, kind, &cats, &l, o, source, on)? }
            Kind::Movie => match by_library(db, provider, &cats, o.since, on, kind, |c, s, f| source.movies_in(c, s, f))? {
                Some((l, keep)) if !l.is_empty() || !keep.is_empty() => Some(store(db, provider, kind, &cats, &l, o, Rest::GoesBut(&keep), on)?),
                Some((l, _)) => whole(db, provider, kind, &cats, &l, o, source, on)?,
                None => { let l = arriving(db, provider, kind, &cats, o, first_time, &mut early, on, |a| source.movies(a))?; whole(db, provider, kind, &cats, &l, o, source, on)? }
            },
            Kind::Series => match by_library(db, provider, &cats, o.since, on, kind, |c, s, f| source.series_in(c, s, f))? {
                Some((l, keep)) if !l.is_empty() || !keep.is_empty() => Some(store(db, provider, kind, &cats, &l, o, Rest::GoesBut(&keep), on)?),
                Some((l, _)) => whole(db, provider, kind, &cats, &l, o, source, on)?,
                None => { let l = arriving(db, provider, kind, &cats, o, first_time, &mut early, on, |a| source.series(a))?; whole(db, provider, kind, &cats, &l, o, source, on)? }
            },
        };
        let Some(part) = part else { kept = true; on(Stage::Loaded { kind, items: Some(0) }); continue };
        on(Stage::Loaded { kind, items: Some(part.items) });
        r.categories += part.categories;
        r.newly_hidden += part.hidden + early;
        match kind { Kind::Live => { r.channels = part.items; r.channels_changed = part.changed; } Kind::Movie => r.movies = part.items, Kind::Series => r.series = part.items }
    }
    for &k in Kind::ALL { if !loads(k)? { clear(db, provider, k)?; } }
    r.skipped = source.skipped();
    if kept && r.channels + r.movies + r.series == 0 { return Err(Error::data("The server sent an empty playlist, so nothing was changed")); }
    Ok(r)
}

/// The categories here, for a list that came without any.
fn kept_categories(db: &Db, provider: i64, kind: Kind) -> Result<Vec<Category>> {
    db.read(|c| all(c, "SELECT remoteId, name FROM category WHERE providerId = ? AND kind = ? AND remoteId != ? ORDER BY sortOrder", params![provider, kind, UNCATEGORISED], |r| Ok(Category { remote_id: r.get(0)?, name: r.get(1)?, kind })))
}
/// Writes a list that is all there is of its kind. None: it was empty and there are some here, which stay.
#[allow(clippy::too_many_arguments)]
fn whole<T: Item>(db: &Db, provider: i64, kind: Kind, cats: &[Category], items: &[T], o: &SyncOptions, source: &dyn PlaylistSource, on: &mut dyn FnMut(Stage)) -> Result<Option<Part>> {
    if items.is_empty() && db.read(|c| one(c, &format!("SELECT 1 FROM {} WHERE providerId = ? LIMIT 1", T::TABLE), [provider], |_| Ok(())))?.is_some() { return Ok(None); }
    store(db, provider, kind, cats, items, o, if source.incomplete(kind) { Rest::Stays } else { Rest::Goes }, on).map(Some)
}

/// Removes one kind of a playlist, with its favourites and watch positions, without fetching anything.
pub fn clear(db: &Db, provider: i64, kind: Kind) -> Result<()> {
    let (o, on) = (SyncOptions::default(), &mut |_| ());
    match kind {
        Kind::Live => store::<Channel>(db, provider, kind, &[], &[], &o, Rest::Goes, on),
        Kind::Movie => store::<Movie>(db, provider, kind, &[], &[], &o, Rest::Goes, on),
        Kind::Series => store::<Series>(db, provider, kind, &[], &[], &o, Rest::Goes, on),
    }.map(|_| ())
}

/// Fetches titles, counting them as they come and on a first load saving them too. The whole list settles what stays.
#[allow(clippy::too_many_arguments)]
fn arriving<T: Item + Clone>(db: &Db, provider: i64, kind: Kind, cats: &[Category], o: &SyncOptions, first_time: bool, hidden: &mut usize, on: &mut dyn FnMut(Stage), fetch: impl FnOnce(&mut dyn FnMut(&[T])) -> Result<Vec<T>>) -> Result<Vec<T>> {
    let (mut n, mut held, mut failed) = (0, Vec::new(), None);
    let list = fetch(&mut |got: &[T]| {
        n += got.len();
        on(Stage::Loading { kind, done: Some(n), total: None });
        if !first_time { return; }
        held.extend_from_slice(got);
        if held.len() >= EARLY && failed.is_none() {
            match store(db, provider, kind, cats, &held, o, Rest::Stays, &mut |_| ()) { Ok(p) => *hidden += p.hidden, Err(e) => failed = Some(e) }
            held.clear();
        }
    })?;
    failed.map_or(Ok(list), Err)
}

/// A channel, film or series, as its table's provider columns. The first column is always the category.
trait Item {
    const TABLE: &str;
    const COLS: &[&str];
    fn id(&self) -> &str;
    fn category(&self) -> Option<&str>;
    /// The columns after the category.
    fn values(&self) -> Vec<Value>;
}
fn v(x: &Option<String>) -> Value { x.clone().into() }
impl Item for Channel {
    const TABLE: &str = "channel";
    const COLS: &[&str] = &["categoryId", "name", "logo", "number", "tvgId", "streamUrl", "drmType", "drmKey", "archiveDays", "catchupSource"];
    fn id(&self) -> &str { &self.remote_id }
    fn category(&self) -> Option<&str> { self.category_remote_id.as_deref() }
    fn values(&self) -> Vec<Value> {
        vec![self.name.clone().into(), v(&self.logo), self.number.into(), v(&self.tvg_id), self.stream_url.clone().into(), self.drm.as_ref().map(|d| d.r#type.clone()).into(), self.drm.as_ref().and_then(|d| d.key.clone()).into(),
            self.archive_days.into(), v(&self.catchup_source)]
    }
}
impl Item for Movie {
    const TABLE: &str = "movie";
    const COLS: &[&str] = &["categoryId", "name", "poster", "year", "rating", "streamUrl", "addedAt"];
    fn id(&self) -> &str { &self.remote_id }
    fn category(&self) -> Option<&str> { self.category_remote_id.as_deref() }
    fn values(&self) -> Vec<Value> { vec![self.name.clone().into(), v(&self.poster), self.year.into(), self.rating.into(), v(&self.stream_url), self.added.into()] }
}
impl Item for Series {
    const TABLE: &str = "series";
    const COLS: &[&str] = &["categoryId", "name", "poster", "year", "rating", "addedAt"];
    fn id(&self) -> &str { &self.remote_id }
    fn category(&self) -> Option<&str> { self.category_remote_id.as_deref() }
    fn values(&self) -> Vec<Value> { vec![self.name.clone().into(), v(&self.poster), self.year.into(), self.rating.into(), self.added.into()] }
}

/// What isn't in the list being written: it goes, stays, or goes unless it is in one of these categories.
#[derive(Clone, Copy)]
enum Rest<'a> { Goes, Stays, GoesBut(&'a HashSet<String>) }

/// A media server's titles library by library, side by side, and the libraries whose other titles stay. None: it has no such thing.
/// With `since`, a library whose new titles and stored ones add up to its total had nothing removed, so its changes are enough.
#[allow(clippy::type_complexity)]
fn by_library<T: Item + Send>(db: &Db, provider: i64, cats: &[Category], since: Option<i64>, on: &mut dyn FnMut(Stage), kind: Kind, fetch: impl Fn(&str, Option<i64>, Fetched) -> Result<Option<Page<T>>> + Sync) -> Result<Option<(Vec<T>, HashSet<String>)>> {
    if cats.is_empty() || kind == Kind::Live { return Ok(None); }
    let mut have: HashMap<String, HashSet<String>> = HashMap::new();
    if since.is_some() { for (c, id) in db.read(|c| all(c, &format!("SELECT c.remoteId, t.remoteId FROM {} t JOIN category c ON c.id = t.categoryId WHERE t.providerId = ?", T::TABLE), [provider], |r| Ok((r.get(0)?, r.get(1)?))))? { have.entry(c).or_default().insert(id); } }
    let counts = std::sync::Mutex::new(HashMap::<String, (usize, Option<usize>)>::new());
    let (tell, told) = std::sync::mpsc::channel();
    let one = |c: &Category| -> Result<Option<(Vec<T>, Option<String>)>> {
        let hear = |done: usize, total: Option<usize>| {
            let mut l = counts.lock().unwrap();
            l.insert(c.remote_id.clone(), (done, total));
            let whole = if l.len() == cats.len() { l.values().map(|v| v.1).sum::<Option<usize>>() } else { None };
            let _ = tell.send((l.values().map(|v| v.0).sum(), whole));
        };
        let Some(p) = fetch(&c.remote_id, since, &hear)? else { return Ok(None) };
        if !p.changes_only { return Ok(Some((p.items, None))); }
        let mine = have.get(&c.remote_id);
        let new = p.items.iter().filter(|i| !mine.is_some_and(|m| m.contains(i.id()))).count();
        if mine.map_or(0, HashSet::len) + new == p.total { return Ok(Some((p.items, Some(c.remote_id.clone())))); }
        Ok(fetch(&c.remote_id, None, &hear)?.map(|p| (p.items, None)))
    };
    let parts = std::thread::scope(|s| {
        let work = s.spawn(|| side_by_side(cats.len().min(4), cats, one));
        loop { match told.recv_timeout(std::time::Duration::from_millis(50)) { Ok((done, total)) => on(Stage::Loading { kind, done: Some(done), total }), Err(_) if work.is_finished() => break, Err(_) => {} } }
        work.join().unwrap_or_else(|e| std::panic::resume_unwind(e))
    });
    let (mut l, mut keep) = (vec![], HashSet::new());
    for p in parts { let Some((items, stays)) = p? else { return Ok(None) }; l.extend(items); keep.extend(stays); }
    Ok(Some((l, keep)))
}

/// Writes one kind. Only what the provider changed is written, and never the user's own columns.
#[allow(clippy::too_many_arguments)]
fn store<T: Item>(db: &Db, provider: i64, kind: Kind, cats: &[Category], items: &[T], o: &SyncOptions, rest: Rest, on: &mut dyn FnMut(Stage)) -> Result<Part> {
    let mut seen = HashSet::with_capacity(items.len());
    let items: Vec<&T> = items.iter().filter(|i| seen.insert(i.id())).collect();
    let known: HashSet<&str> = cats.iter().map(|c| c.remote_id.as_str()).collect();
    let place = |i: &T| i.category().filter(|c| known.contains(c)).unwrap_or(UNCATEGORISED).to_string();
    let mut cats: Vec<Category> = cats.to_vec();
    if items.iter().any(|i| i.category().is_none_or(|c| !known.contains(c))) { cats.push(Category { remote_id: UNCATEGORISED.into(), name: "Uncategorised".into(), kind }); }
    let now = now_ms();
    let part = db.tx(|c| {
        // Removed while its lists were loading.
        if one(c, "SELECT 1 FROM provider WHERE id = ?", [provider], |_| Ok(()))?.is_none() { return Ok(None); }
        let (ids, hidden) = categories(c, provider, kind, &cats, o.keep_language.as_deref(), !matches!(rest, Rest::Stays))?;
        let stay: HashSet<i64> = if let Rest::GoesBut(k) = rest { k.iter().filter_map(|c| ids.get(c).copied()).collect() } else { HashSet::new() };
        let mut kept = 0;
        let by_id: HashMap<&str, usize> = items.iter().enumerate().map(|(n, i)| (i.id(), n)).collect();
        let mut stored = vec![false; items.len()];
        let row = |i: &T| -> Vec<Value> { let mut r = vec![Value::from(ids.get(&place(i)).copied())]; r.extend(i.values()); r };
        let dated = T::COLS.last() == Some(&"addedAt");
        let (mut changed, mut gone) = (Vec::new(), Vec::new());
        {
            let moved = if T::TABLE == "channel" { "movedFrom" } else { "NULL" };
            let mut q = c.prepare(&format!("SELECT id, remoteId, {moved}, {} FROM {} WHERE providerId = ?", T::COLS.join(","), T::TABLE))?;
            let mut rows = q.query([provider])?;
            while let Some(r) = rows.next()? {
                let id: i64 = r.get(0)?;
                let Some(&n) = by_id.get(r.get_ref(1)?.as_str()?) else { if r.get::<_, Option<i64>>(3)?.is_some_and(|c| stay.contains(&c)) { kept += 1; } else { gone.push(id); } continue };
                stored[n] = true;
                let old: Vec<Value> = (0..T::COLS.len()).map(|n| r.get(n + 3)).collect::<rusqlite::Result<_>>()?;
                let mut new = row(items[n]);
                // One the user moved stays where they put it, until that category goes.
                if r.get::<_, Option<i64>>(2)?.is_some() && old[0] != Value::Null { new[0] = old[0].clone(); }
                if dated && new.last() == Some(&Value::Null) { *new.last_mut().unwrap() = old.last().unwrap().clone(); }
                if new != old { new.push(id.into()); changed.push(new); }
            }
        }
        let fresh: Vec<&T> = items.iter().zip(&stored).filter(|(_, s)| !**s).map(|(i, _)| *i).collect();
        let (mut done, total) = (0, fresh.len() + changed.len());
        let mut tick = |last: bool| { if !last { done += 1; } if total > 0 && (last || done % 20_000 == 0 && done < total) { on(Stage::Loading { kind, done: Some(done), total: Some(total) }); } };
        let hidden_col = if T::TABLE == "channel" { (", hidden", ", 0") } else { ("", "") };
        let mut q = c.prepare(&format!("INSERT INTO {}(providerId, remoteId, {}{}) VALUES(?, ?, {}{})", T::TABLE, T::COLS.join(","), hidden_col.0, crate::db::marks(T::COLS.len()), hidden_col.1))?;
        for i in fresh {
            let mut r = row(i);
            if dated && r.last() == Some(&Value::Null) { *r.last_mut().unwrap() = now.into(); }
            let id = i.id();
            let mut p: Vec<&dyn ToSql> = vec![&provider, &id];
            p.extend(r.iter().map(|x| x as &dyn ToSql));
            q.execute(&p[..])?;
            tick(false);
        }
        let sets: Vec<String> = T::COLS.iter().map(|n| format!("{n} = ?")).collect();
        let mut q = c.prepare(&format!("UPDATE {} SET {} WHERE id = ?", T::TABLE, sets.join(",")))?;
        for r in &changed { q.execute(rusqlite::params_from_iter(r))?; tick(false); }
        tick(true);
        if matches!(rest, Rest::Stays) { gone.clear(); }
        remove(c, provider, kind, T::TABLE, &gone)?;
        Ok(Some(Part { categories: ids.len(), items: items.len() + kept, hidden, changed: total + gone.len() > 0 }))
    })?.ok_or(Error::Cancelled)?;
    if kind == Kind::Live { merge::apply_auto(db, provider, o.merge)?; } // new duplicates join, gone ones leave
    Ok(part)
}

/// Deletes items that are gone, with what refers to them by number only.
fn remove(c: &Connection, provider: i64, kind: Kind, table: &str, ids: &[i64]) -> rusqlite::Result<()> {
    if kind == Kind::Live { each_ids(c, "UPDATE channel SET mergedInto = NULL, mergedAuto = 0 WHERE mergedInto IN ({})", ids)?; }
    each_ids(c, &format!("DELETE FROM {table} WHERE id IN ({{}})"), ids)?;
    for t in ["favourite", "progress"] { each_ids(c, &format!("DELETE FROM {t} WHERE providerId = {provider} AND kind = '{}' AND itemId IN ({{}})", kind.name()), ids)?; }
    Ok(())
}

/// Row id by remote id, and how many were newly hidden.
fn categories(c: &Connection, provider: i64, kind: Kind, incoming: &[Category], language: Option<&str>, whole: bool) -> rusqlite::Result<(HashMap<String, i64>, usize)> {
    let rules: Vec<fancy_regex::Regex> = all(c, "SELECT regex FROM hide_rule WHERE providerId = ? AND kind = ?", params![provider, kind], |r| r.get::<_, String>(0))?.iter()
        .filter_map(|r| fancy_regex::Regex::new(&format!("(?i){r}")).ok()).collect();
    let of_kind = |k: Kind| all(c, "SELECT * FROM category WHERE providerId = ? AND kind = ?", params![provider, k], CategoryRow::from_row);
    let existing: HashMap<String, CategoryRow> = of_kind(kind)?.into_iter().map(|r| (r.remote_id.clone(), r)).collect();
    // Films that load after the channels keep to the countries picked meanwhile.
    let mut left_out: HashMap<String, bool> = HashMap::new();
    if kind != Kind::Live && existing.is_empty() { for r in of_kind(Kind::Live)? { if let Some(n) = r.country { *left_out.entry(n).or_insert(true) &= r.hidden; } } }
    let mut next = existing.values().map(|r| r.sort_order).max().unwrap_or(-1) + 1;
    let (mut ids, mut hidden) = (HashMap::new(), 0);
    for n in incoming {
        if ids.contains_key(&n.remote_id) { continue; }
        let country = detect_country(&n.name).map(|s| s.to_string());
        let foreign = |c: &Option<String>| language.is_some_and(|l| !matches_language(c.as_deref(), l));
        let id = match existing.get(&n.remote_id) {
            Some(e) => {
                // Newly seen as another language: hidden like a new one. Otherwise the user's own choice stays.
                let now_foreign = country != e.country && !e.hidden && !foreign(&e.country) && foreign(&country);
                hidden += now_foreign as usize;
                if now_foreign || e.name != n.name || e.country != country { c.execute("UPDATE category SET name = ?, country = ?, hidden = ? WHERE id = ?", params![n.name, country, e.hidden || now_foreign, e.id])?; }
                e.id
            }
            None => {
                let hide = rules.iter().any(|r| r.is_match(&n.name).unwrap_or(false)) || foreign(&country) || country.as_ref().is_some_and(|c| left_out.get(c) == Some(&true));
                hidden += hide as usize;
                next += 1;
                CategoryRow { provider_id: provider, kind, remote_id: n.remote_id.clone(), name: n.name.clone(), sort_order: next - 1, hidden: hide, country, ..Default::default() }.insert(c)?
            }
        };
        ids.insert(n.remote_id.clone(), id);
    }
    if whole {
        let gone: Vec<i64> = existing.values().filter(|e| !ids.contains_key(&e.remote_id)).map(|e| e.id).collect();
        each_ids(c, "DELETE FROM category WHERE id IN ({})", &gone)?;
    }
    Ok((ids, hidden))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::db::test_db;
    use std::cell::RefCell;

    #[derive(Default, Clone)]
    pub struct Fake { pub live_cats: Vec<Category>, pub channels: Vec<Channel>, pub vod_cats: Vec<Category>, pub movies: Vec<Movie>, pub series_cats: Vec<Category>, pub series: Vec<Series>, pub epg: Vec<String>, pub skipped: usize, pub incomplete: Vec<Kind> }
    impl PlaylistSource for Fake {
        fn live_categories(&self) -> Result<Vec<Category>> { Ok(self.live_cats.clone()) }
        fn live_channels(&self) -> Result<Vec<Channel>> { Ok(self.channels.clone()) }
        fn vod_categories(&self) -> Result<Vec<Category>> { Ok(self.vod_cats.clone()) }
        fn movies(&self, _: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { Ok(self.movies.clone()) }
        fn movie_detail(&self, _: &str) -> Result<MovieDetail> { unreachable!() }
        fn series_categories(&self) -> Result<Vec<Category>> { Ok(self.series_cats.clone()) }
        fn series(&self, _: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { Ok(self.series.clone()) }
        fn series_detail(&self, _: &str) -> Result<SeriesDetail> { unreachable!() }
        fn epg_urls(&self) -> Vec<String> { self.epg.clone() }
        fn skipped(&self) -> usize { self.skipped }
        fn incomplete(&self, k: Kind) -> bool { self.incomplete.contains(&k) }
    }
    pub fn cat(kind: Kind, id: &str, name: &str) -> Category { Category { remote_id: id.into(), name: name.into(), kind } }
    pub fn live(id: &str, name: &str) -> Category { cat(Kind::Live, id, name) }
    pub fn channel(id: &str, name: &str) -> Channel { Channel { remote_id: id.into(), category_remote_id: Some("5".into()), name: name.into(), stream_url: format!("http://h/live/u/p/{id}.ts"), ..Default::default() } }
    pub fn film(id: &str, name: &str) -> Movie { Movie { remote_id: id.into(), name: name.into(), stream_url: Some(format!("http://h/{id}.mkv")), added: Some(1), ..Default::default() } }
    fn one_series(id: &str) -> Series { Series { remote_id: id.into(), name: id.into(), ..Default::default() } }
    pub fn provider(db: &Db) -> i64 { db.save_provider(&ProviderRow { name: "P".into(), url: "http://h".into(), enabled: true, merge_on: true, ..Default::default() }).unwrap() }
    pub fn run(db: &Db, p: i64, s: &dyn PlaylistSource) -> SyncResult { sync(db, p, s, &SyncOptions::default(), &mut |_| ()).unwrap() }
    pub fn cats(db: &Db, p: i64, k: Kind) -> Vec<CategoryRow> { db.read(|c| all(c, "SELECT * FROM category WHERE providerId = ? AND kind = ? ORDER BY sortOrder, name", params![p, k], CategoryRow::from_row)).unwrap() }
    pub fn live_cat(db: &Db, p: i64, id: &str) -> CategoryRow { cats(db, p, Kind::Live).into_iter().find(|c| c.remote_id == id).unwrap() }
    pub fn channels(db: &Db, p: i64) -> Vec<ChannelRow> { db.read(|c| all(c, "SELECT * FROM channel WHERE providerId = ? ORDER BY id", [p], ChannelRow::from_row)).unwrap() }
    pub fn chan(db: &Db, p: i64, id: &str) -> Option<ChannelRow> { channels(db, p).into_iter().find(|c| c.remote_id == id) }
    pub fn movies(db: &Db, p: i64) -> Vec<MovieRow> { db.read(|c| all(c, "SELECT * FROM movie WHERE providerId = ? ORDER BY id", [p], MovieRow::from_row)).unwrap() }
    pub fn exec(db: &Db, sql: &str) { db.tx(|c| c.execute_batch(sql)).unwrap() }
    fn count(db: &Db, sql: &str) -> i64 { db.read(|c| c.query_row(sql, [], |r| r.get(0))).unwrap() }
    fn loading(kind: Kind, n: Option<usize>, total: Option<usize>) -> Stage { Stage::Loading { kind, done: n, total } }

    /// Films as (id, title, when changed), by library.
    #[derive(Default)]
    struct Libraries { libs: Vec<(&'static str, Vec<(&'static str, &'static str, i64)>)>, calls: std::sync::Mutex<Vec<(String, Option<i64>)>> }
    impl PlaylistSource for Libraries {
        fn live_categories(&self) -> Result<Vec<Category>> { Ok(vec![]) }
        fn live_channels(&self) -> Result<Vec<Channel>> { Ok(vec![]) }
        fn vod_categories(&self) -> Result<Vec<Category>> { Ok(self.libs.iter().map(|l| cat(Kind::Movie, l.0, l.0)).collect()) }
        fn movies(&self, _: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { unreachable!() }
        fn movies_in(&self, c: &str, since: Option<i64>, fetched: Fetched) -> Result<Option<Page<Movie>>> {
            self.calls.lock().unwrap().push((c.into(), since));
            let all = &self.libs.iter().find(|l| l.0 == c).unwrap().1;
            let items: Vec<Movie> = all.iter().filter(|f| since.is_none_or(|s| f.2 >= s)).map(|f| Movie { category_remote_id: Some(c.into()), ..film(f.0, f.1) }).collect();
            fetched(items.len(), Some(items.len()));
            Ok(Some(Page { items, total: all.len(), changes_only: since.is_some() }))
        }
        fn movie_detail(&self, _: &str) -> Result<MovieDetail> { unreachable!() }
        fn series_categories(&self) -> Result<Vec<Category>> { Ok(vec![]) }
        fn series(&self, _: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { Ok(vec![]) }
        fn series_detail(&self, _: &str) -> Result<SeriesDetail> { unreachable!() }
        fn epg_urls(&self) -> Vec<String> { vec![] }
    }
    #[test] fn a_library_with_nothing_removed_only_sends_its_changes() {
        let (_d, db) = test_db(); let p = provider(&db);
        let since = SyncOptions { since: Some(50), ..Default::default() };
        run(&db, p, &Libraries { libs: vec![("A", vec![("a1", "A1", 0), ("a2", "A2", 0)]), ("B", vec![("b1", "B1", 0), ("b2", "B2", 0)])], ..Default::default() });
        // A: one added. B: one removed and one renamed.
        let s = Libraries { libs: vec![("A", vec![("a1", "A1", 0), ("a2", "A2", 0), ("a3", "A3", 100)]), ("B", vec![("b1", "B1 renamed", 100)])], ..Default::default() };
        let mut told = vec![];
        let r = sync(&db, p, &s, &since, &mut |x| told.push(x)).unwrap();
        let mut calls = s.calls.lock().unwrap().clone();
        calls.sort();
        assert_eq!(calls, [("A".into(), Some(50)), ("B".into(), None), ("B".into(), Some(50))]);
        assert_eq!(movies(&db, p).into_iter().map(|m| (m.remote_id, m.name)).collect::<Vec<_>>(), [("a1", "A1"), ("a2", "A2"), ("b1", "B1 renamed"), ("a3", "A3")].map(|(a, b)| (a.to_string(), b.to_string())));
        assert_eq!(r.movies, 4);
        assert!(told.iter().any(|x| matches!(x, Stage::Loading { kind: Kind::Movie, done: Some(n), .. } if *n > 0)));
        // Nothing changed isn't an empty answer.
        let same = Libraries { libs: vec![("A", vec![("a1", "A1", 0), ("a2", "A2", 0), ("a3", "A3", 0)]), ("B", vec![("b1", "B1 renamed", 0)])], ..Default::default() };
        assert_eq!(sync(&db, p, &same, &since, &mut |_| ()).unwrap().movies, 4);
    }
    #[test] fn stages_are_reported_in_order() {
        let (_d, db) = test_db(); let p = provider(&db);
        exec(&db, "UPDATE provider SET contentOff = 'SERIES'");
        let mut seen = vec![];
        let s = Fake { live_cats: vec![live("5", "UK")], channels: vec![channel("a", "A"), channel("b", "B")], ..Default::default() };
        sync(&db, p, &s, &Default::default(), &mut |x| seen.push(x)).unwrap();
        assert_eq!(seen, [Stage::Connecting, loading(Kind::Live, None, None), loading(Kind::Live, Some(2), Some(2)), Stage::Loaded { kind: Kind::Live, items: Some(2) },
            loading(Kind::Movie, None, None), Stage::Loaded { kind: Kind::Movie, items: Some(0) }, Stage::Loaded { kind: Kind::Series, items: None }]);
    }
    struct Slow(Fake);
    impl PlaylistSource for Slow {
        fn live_categories(&self) -> Result<Vec<Category>> { self.0.live_categories() }
        fn live_channels(&self) -> Result<Vec<Channel>> { self.0.live_channels() }
        fn vod_categories(&self) -> Result<Vec<Category>> { self.0.vod_categories() }
        fn movies(&self, a: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { a(&films(1..=600)); a(&films(601..=700)); Err(Error::net("cut")) }
        fn movie_detail(&self, _: &str) -> Result<MovieDetail> { unreachable!() }
        fn series_categories(&self) -> Result<Vec<Category>> { Ok(vec![]) }
        fn series(&self, _: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { Ok(vec![]) }
        fn series_detail(&self, _: &str) -> Result<SeriesDetail> { unreachable!() }
        fn epg_urls(&self) -> Vec<String> { vec![] }
    }
    fn films(r: std::ops::RangeInclusive<i32>) -> Vec<Movie> { r.map(|n| film(&n.to_string(), &format!("Film {n}"))).collect() }
    #[test] fn a_first_load_saves_films_as_they_arrive() {
        let (_d, db) = test_db(); let p = provider(&db);
        let mut counts = vec![];
        let fake = Fake { vod_cats: vec![cat(Kind::Movie, "c", "Films")], ..Default::default() };
        assert_eq!(sync(&db, p, &Slow(fake.clone()), &Default::default(), &mut |s| if let Stage::Loading { kind: Kind::Movie, done: Some(n), total: None } = s { counts.push(n) }), Err(Error::net("cut")));
        assert_eq!((movies(&db, p).len(), counts), (600, vec![600, 700]));
        run(&db, p, &Fake { movies: films(2..=3), ..fake });
        assert_eq!(movies(&db, p).len(), 2);
    }
    #[test] fn a_failed_update_leaves_everything() {
        let (_d, db) = test_db(); let p = provider(&db);
        run(&db, p, &Fake { live_cats: vec![live("5", "UK")], channels: vec![channel("a", "A")], movies: films(1..=3), ..Default::default() });
        exec(&db, "UPDATE provider SET lastSync = 1");
        assert!(sync(&db, p, &Slow(Fake { live_cats: vec![live("5", "UK")], channels: vec![channel("a", "A")], ..Default::default() }), &Default::default(), &mut |_| ()).is_err());
        assert_eq!((channels(&db, p).len(), movies(&db, p).len()), (1, 3));
    }
    #[test] fn a_playlist_removed_during_its_update_stays_removed() {
        let (_d, db) = test_db(); let p = provider(&db);
        let s = Fake { live_cats: vec![live("5", "UK")], channels: vec![channel("a", "A")], ..Default::default() };
        let r = sync(&db, p, &s, &Default::default(), &mut |x| if x == loading(Kind::Live, None, None) { exec(&db, "DELETE FROM provider") });
        assert_eq!(r, Err(Error::Cancelled));
        assert_eq!(count(&db, "SELECT count(*) FROM channel"), 0);
    }
    #[test] fn films_loaded_later_keep_to_the_countries_picked() {
        let (_d, db) = test_db(); let p = provider(&db);
        let f = |id: &str, n: &str| cat(Kind::Movie, id, n);
        let s = Fake { live_cats: vec![live("1", "FR| Sport"), live("2", "UK| News"), live("3", "Radio")], vod_cats: vec![f("4", "FR| Films"), f("5", "UK| Films"), f("6", "Action")], ..Default::default() };
        sync(&db, p, &s, &SyncOptions { skip: vec![Kind::Movie, Kind::Series], ..Default::default() }, &mut |_| ()).unwrap();
        exec(&db, "UPDATE category SET hidden = 1 WHERE country = 'FR' OR country IS NULL");
        sync(&db, p, &s, &SyncOptions { skip: vec![Kind::Live], ..Default::default() }, &mut |_| ()).unwrap();
        let mut hidden: Vec<String> = [cats(&db, p, Kind::Live), cats(&db, p, Kind::Movie)].concat().into_iter().filter(|c| c.hidden).map(|c| c.remote_id).collect();
        hidden.sort();
        assert_eq!(hidden, ["1", "3", "4"]);
    }
    #[test] fn your_own_changes_to_a_category_stay() {
        let (_d, db) = test_db(); let p = provider(&db);
        run(&db, p, &Fake { live_cats: vec![live("1", "UK| News")], ..Default::default() });
        assert_eq!(live_cat(&db, p, "1").country.as_deref(), Some("GB"));
        exec(&db, "UPDATE category SET hidden = 1, sortOrder = 9, customName = 'Mine'");
        run(&db, p, &Fake { live_cats: vec![live("1", "US| News")], ..Default::default() });
        let c = live_cat(&db, p, "1");
        assert_eq!((c.name.as_str(), c.country.as_deref(), c.hidden, c.sort_order, c.custom_name.as_deref()), ("US| News", Some("US"), true, 9, Some("Mine")));
    }
    #[test] fn a_moved_channel_stays_put_until_its_category_goes() {
        let (_d, db) = test_db(); let p = provider(&db);
        let mut s = Fake { live_cats: vec![live("5", "UK"), live("6", "Sports")], channels: vec![channel("a", "A"), channel("b", "B")], ..Default::default() };
        run(&db, p, &s);
        let sports = live_cat(&db, p, "6").id;
        exec(&db, &format!("UPDATE channel SET movedFrom = categoryId, categoryId = {sports} WHERE remoteId = 'a'"));
        s.channels[0].name = "A HD".into();
        run(&db, p, &s);
        let a = chan(&db, p, "a").unwrap();
        assert_eq!((a.name.as_str(), a.category_id), ("A HD", Some(sports)));
        s.live_cats.pop();
        run(&db, p, &s);
        assert_eq!(chan(&db, p, "a").unwrap().category_id, Some(live_cat(&db, p, "5").id));
    }
    #[test] fn new_categories_follow_the_language_and_existing_ones_keep_their_state() {
        let (_d, db) = test_db(); let p = provider(&db);
        run(&db, p, &Fake { live_cats: vec![live("1", "AR| News")], ..Default::default() });
        let s = Fake { live_cats: vec![live("1", "AR| News"), live("2", "AR| Kids"), live("3", "UK| Kids"), live("4", "Sports")], ..Default::default() };
        sync(&db, p, &s, &SyncOptions { keep_language: Some("English".into()), ..Default::default() }, &mut |_| ()).unwrap();
        assert_eq!(cats(&db, p, Kind::Live).iter().map(|c| c.hidden).collect::<Vec<_>>(), [false, true, false, false]);
    }
    #[test] fn your_own_changes_to_a_channel_stay() {
        let (_d, db) = test_db(); let p = provider(&db);
        let mut s = Fake { live_cats: vec![live("5", "News"), live("6", "Sport")], channels: vec![Channel { number: Some(5), logo: Some("old.png".into()), ..channel("101", "BBC One HD") }], ..Default::default() };
        run(&db, p, &s);
        exec(&db, "UPDATE channel SET customName='BBC1', customNumber=1, hidden=1, epgOffsetMinutes=30, customLogo='c', packLogo='p', builtinLogo='b', parentalLock=1");
        s.channels = vec![Channel { number: Some(7), logo: Some("new.png".into()), category_remote_id: Some("6".into()), ..channel("101", "BBC One FHD") }];
        run(&db, p, &s);
        let c = chan(&db, p, "101").unwrap();
        assert_eq!(c, ChannelRow { id: c.id, provider_id: p, category_id: Some(live_cat(&db, p, "6").id), remote_id: "101".into(), name: "BBC One FHD".into(), custom_name: Some("BBC1".into()), logo: Some("new.png".into()), custom_logo: Some("c".into()),
            number: Some(7), custom_number: Some(1), hidden: true, epg_offset_minutes: Some(30), stream_url: "http://h/live/u/p/101.ts".into(), pack_logo: Some("p".into()), builtin_logo: Some("b".into()), parental_lock: true, ..Default::default() });
    }
    #[test] fn what_is_gone_goes_with_its_favourites() {
        let (_d, db) = test_db(); let p = provider(&db);
        let mut s = Fake { live_cats: vec![live("5", "News")], channels: vec![channel("101", "A"), channel("102", "B")], series: vec![one_series("s1"), one_series("s2")], ..Default::default() };
        run(&db, p, &s);
        exec(&db, &format!("INSERT INTO favourite(providerId, kind, itemId, addedAt) SELECT providerId, 'LIVE', id, 1 FROM channel; INSERT INTO favourite(providerId, kind, itemId, addedAt) SELECT providerId, 'SERIES', id, 1 FROM series;
            INSERT INTO progress(providerId, kind, itemId, positionMs, durationMs, updatedAt, completed, episode) SELECT {p}, 'SERIES', id, 1, 2, 3, 0, 'e1' FROM series"));
        s.channels.remove(0); s.series.remove(0);
        run(&db, p, &s);
        assert!(chan(&db, p, "101").is_none());
        assert_eq!(count(&db, "SELECT count(*) FROM favourite f JOIN channel c ON c.id = f.itemId AND f.kind = 'LIVE' WHERE c.remoteId = '102'"), 1);
        assert_eq!((count(&db, "SELECT count(*) FROM favourite"), count(&db, "SELECT count(*) FROM progress")), (2, 1));
    }
    #[test] fn a_hide_rule_is_for_new_categories_and_a_broken_one_is_ignored() {
        let (_d, db) = test_db(); let p = provider(&db);
        exec(&db, &format!(r"INSERT INTO hide_rule(providerId, kind, regex) VALUES({p}, 'LIVE', '^(ar|FR)\b'), ({p}, 'LIVE', '((')"));
        let mut s = Fake { live_cats: vec![live("1", "AR Sports"), live("2", "UK News")], ..Default::default() };
        assert_eq!(run(&db, p, &s).newly_hidden, 1);
        exec(&db, "UPDATE category SET hidden = 0; UPDATE category SET sortOrder = 20 WHERE remoteId = '1'");
        s.live_cats.push(live("3", "FR Kids"));
        assert_eq!(run(&db, p, &s).newly_hidden, 1);
        assert!(!live_cat(&db, p, "1").hidden && live_cat(&db, p, "3").hidden);
        assert_eq!(live_cat(&db, p, "3").sort_order, 21);
    }
    #[test] fn counts_and_whole_rows() {
        let (_d, db) = test_db(); let p = provider(&db);
        let s = Fake {
            live_cats: vec![live("5", "News")], channels: vec![Channel { number: Some(3), archive_days: Some(7), ..channel("101", "It's \"UK\" ☕") }, channel("101", "A dup"), channel("102", "B")], skipped: 3,
            vod_cats: vec![cat(Kind::Movie, "9", "Films")], movies: vec![Movie { category_remote_id: Some("9".into()), year: Some(2020), rating: Some(7.5), added: Some(123), ..film("501", "Film") }], ..Default::default()
        };
        assert_eq!(run(&db, p, &s), SyncResult { categories: 2, channels: 2, movies: 1, skipped: 3, channels_changed: true, ..Default::default() });
        let (c, m) = (chan(&db, p, "101").unwrap(), movies(&db, p).remove(0));
        assert_eq!((c.name.as_str(), c.number, c.archive_days, c.hidden, c.category_id), ("It's \"UK\" ☕", Some(3), Some(7), false, Some(live_cat(&db, p, "5").id)));
        assert_eq!(m, MovieRow { id: m.id, provider_id: p, category_id: Some(cats(&db, p, Kind::Movie)[0].id), remote_id: "501".into(), name: "Film".into(), year: Some(2020), rating: Some(7.5), stream_url: Some("http://h/501.mkv".into()), added_at: 123, ..Default::default() });
        assert!(!run(&db, p, &s).channels_changed);
        assert!(run(&db, p, &Fake { channels: s.channels[..1].to_vec(), ..s }).channels_changed);
    }
    #[test] fn a_kind_switched_off_is_removed_even_during_the_update() {
        let (_d, db) = test_db(); let p = provider(&db);
        let s = Fake { channels: vec![channel("101", "A")], movies: films(1..=2), ..Default::default() };
        let off = RefCell::new(false);
        sync(&db, p, &s, &Default::default(), &mut |x| if x == loading(Kind::Movie, None, None) { exec(&db, "UPDATE provider SET contentOff = 'MOVIE'"); off.replace(true); }).unwrap();
        assert!(off.take() && movies(&db, p).is_empty());
        exec(&db, "UPDATE provider SET contentOff = 'LIVE,MOVIE'");
        assert_eq!(run(&db, p, &s).channels, 0);
        assert!(channels(&db, p).is_empty() && cats(&db, p, Kind::Live).is_empty());
    }
    #[test] fn items_without_a_category_get_one() {
        let (_d, db) = test_db(); let p = provider(&db);
        let mut s = Fake { live_cats: vec![live("5", "News")], channels: vec![channel("101", "In news"), Channel { category_remote_id: None, ..channel("102", "None") }, Channel { category_remote_id: Some("99".into()), ..channel("103", "Unknown") }], ..Default::default() };
        run(&db, p, &s);
        let u = live_cat(&db, p, UNCATEGORISED);
        assert_eq!((u.name.as_str(), channels(&db, p).iter().filter(|c| c.category_id == Some(u.id)).count()), ("Uncategorised", 2));
        s.channels.truncate(1);
        run(&db, p, &s);
        assert_eq!(cats(&db, p, Kind::Live).len(), 1);
    }
    #[test] fn a_big_list_changes_only_what_changed() {
        let (_d, db) = test_db(); let (p, other) = (provider(&db), provider(&db));
        run(&db, other, &Fake { movies: films(1..=100), ..Default::default() });
        run(&db, p, &Fake { movies: films(1..=5000), ..Default::default() });
        let before = movies(&db, p);
        let mut l = films(2..=5001); l[4319].name = "New name".into();
        run(&db, p, &Fake { movies: l, ..Default::default() });
        let after = movies(&db, p);
        assert_eq!(after.len(), 5000);
        assert_eq!(after.iter().find(|m| m.remote_id == "4321").unwrap().name, "New name");
        assert!(before[1..].iter().zip(&after).all(|(a, b)| a.id == b.id && a.remote_id == b.remote_id));
        assert_eq!(movies(&db, other).len(), 100);
    }

    // --- A server that misbehaves ---

    fn stocked(db: &Db, p: i64) -> Fake {
        let s = Fake { live_cats: vec![live("5", "UK")], channels: vec![channel("a", "A"), channel("b", "B")], vod_cats: vec![cat(Kind::Movie, "c", "Films")], movies: films(1..=2), ..Default::default() };
        run(db, p, &s);
        exec(db, "UPDATE category SET parentalLock = 1; INSERT INTO favourite(providerId, kind, itemId, addedAt) SELECT providerId, 'LIVE', id, 0 FROM channel; UPDATE provider SET lastSync = 1");
        s
    }
    #[test] fn a_server_that_suddenly_has_nothing_is_not_believed() {
        let (_d, db) = test_db(); let p = provider(&db);
        let s = stocked(&db, p);
        assert!(matches!(sync(&db, p, &Fake::default(), &Default::default(), &mut |_| ()), Err(Error::Data(_))));
        assert_eq!((channels(&db, p).len(), movies(&db, p).len(), count(&db, "SELECT count(*) FROM favourite")), (2, 2, 2));
        // One kind only: that one stays as it was.
        run(&db, p, &Fake { movies: vec![], channels: vec![channel("a", "A")], ..s });
        assert_eq!((channels(&db, p).len(), movies(&db, p).len()), (1, 2));
    }
    #[test] fn channels_without_their_categories_stay_in_them_and_locked() {
        let (_d, db) = test_db(); let p = provider(&db);
        let s = stocked(&db, p);
        run(&db, p, &Fake { live_cats: vec![], ..s });
        let c = live_cat(&db, p, "5");
        assert!(c.parental_lock && chan(&db, p, "a").unwrap().category_id == Some(c.id));
    }
    #[test] fn what_a_source_could_not_ask_for_stays() {
        let (_d, db) = test_db(); let p = provider(&db);
        let s = stocked(&db, p);
        run(&db, p, &Fake { channels: vec![channel("a", "A2")], incomplete: vec![Kind::Live], ..s });
        assert_eq!(channels(&db, p).iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["A2", "B"]);
    }
}
