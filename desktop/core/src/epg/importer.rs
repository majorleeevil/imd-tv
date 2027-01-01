//! Fetches a playlist's guide files and stores them. A guide is written beside the old one in short transactions and shown only
//! once complete, so a failed or cut-off download changes nothing and user writes never wait for a whole import.
use crate::{Error, Result, db::{Db, all, one, rows::*}, epg::{matcher, share::*, status, xmltv}, http::{Http, Req},
    model::ORIGIN_EPGSHARE, names::{countries::countries_of_language, genres::{Genre, main_genre, programme_genre}}, now_ms, secrets::with_login, settings::Settings};
use flate2::read::MultiGzDecoder;
use rusqlite::params;
use std::{cell::RefCell, collections::{HashMap, HashSet}, fs::File, io::{BufRead, BufReader}, path::PathBuf, sync::Mutex, time::Duration};

const DAY: i64 = 86_400_000;
const MAX_ARCHIVE_DAYS: i64 = 7;
/// Programmes written a transaction.
const BATCH: usize = 2000;
/// Two imports at once would write one guide twice into one generation.
static RUNNING: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImportStage { Downloading, Saving }
/// Guide `i` of `n`.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportProgress { pub stage: ImportStage, pub source: String, pub i: usize, pub n: usize }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImportResult { pub imported: usize, pub failed: usize, pub programmes: usize }

/// Past its interval. The hour's grace leaves a guide that is just due to the periodic run.
pub fn overdue(last_fetched: Option<i64>, now: i64, hours: i64) -> bool { last_fetched.is_none_or(|t| now - t > (hours + 1) * 3_600_000) }

/// Fetches every guide of a playlist that is used, one after another; [`matcher::rematch`] links them afterwards.
pub fn import(db: &Db, http: &Http, provider: i64, s: &Settings, on: &mut dyn FnMut(ImportProgress)) -> Result<ImportResult> { run(db, http, provider, s, false, on) }
/// Only the guides past their update interval (the app is back on screen).
pub fn import_overdue(db: &Db, http: &Http, provider: i64, s: &Settings, on: &mut dyn FnMut(ImportProgress)) -> Result<ImportResult> { run(db, http, provider, s, true, on) }

fn run(db: &Db, http: &Http, provider: i64, s: &Settings, only_overdue: bool, on: &mut dyn FnMut(ImportProgress)) -> Result<ImportResult> {
    let _one = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let Some(p) = db.provider(provider)? else { return Err(Error::Cancelled) };
    let all_sources = db.epg_sources(provider)?;
    // A guide picked by hand stays fed even when its kind isn't in the order.
    let picked: HashSet<i64> = db.read(|c| all(c, "SELECT DISTINCT sourceId FROM epg_link WHERE manual = 1 AND channelId IN (SELECT id FROM channel WHERE providerId = ?)", [provider], |r| r.get(0)))?.into_iter().collect();
    let off: HashSet<String> = s.guides_off.iter().cloned().collect();
    let mut sources = select_sources(&all_sources, &s.guide_kinds, Some(&matcher::own_guide_urls(&p)), &off);
    for e in &all_sources { if picked.contains(&e.id) && !sources.iter().any(|x| x.id == e.id) { sources.push(e); } }
    let started = now_ms();
    if only_overdue { sources.retain(|e| overdue(e.last_fetched, started, s.epg_update_interval_hours)); }
    let n = sources.len();
    let mut r = ImportResult::default();
    for (i, source) in sources.into_iter().enumerate() {
        let name = source.name.clone().unwrap_or_else(|| url::Url::parse(&source.url).ok().and_then(|u| u.host_str().map(Into::into)).unwrap_or_default());
        let mut tell = |stage| on(ImportProgress { stage, source: name.clone(), i: i + 1, n });
        tell(ImportStage::Downloading);
        // One bad guide must not stop the others; it keeps what it had.
        let done = matcher::wanted(db, provider).and_then(|w| {
            let of = |rows: &[EpgChannelRow]| w.of(rows);
            let o = Opts { now: now_ms(), days: s.epg_days_to_keep, past: s.epg_past_days, batch: BATCH, catch_up: s.catch_up_on, wanted: Some(&of) };
            import_source(db, http, source, &o, &mut |step| if step == Step::Downloaded { tell(ImportStage::Saving) })
        });
        let status = match done {
            Ok(n) => { r.imported += 1; r.programmes += n; status::ok_status(now_ms(), n, &chrono::Local) }
            Err(e) => { r.failed += 1; log::warn!("guide {} failed: {e}", source.id); status::error_status(&e) }
        };
        db.tx(|c| c.execute("UPDATE epg_source SET lastStatus = ? WHERE id = ?", params![status, source.id]))?;
    }
    Ok(r)
}

struct Opts<'a> {
    now: i64,
    days: i64,
    past: i64,
    batch: usize,
    /// Keep catch-up channels' programmes as far back as their archive goes.
    catch_up: bool,
    /// Which of the guide's channels may be shown; none = all.
    wanted: Option<&'a dyn Fn(&[EpgChannelRow]) -> HashSet<String>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Step { Downloaded, Saved(usize) }

/// Runs `f`, twice more after a momentary network failure (a DNS miss, a refused or timed-out connection). Answers aren't retried.
fn retry<T>(f: impl Fn() -> Result<T>) -> Result<T> {
    for wait in [2, 5] {
        match f() {
            Err(Error::Net(e)) => { log::warn!("{e}; trying again in {wait} s"); std::thread::sleep(Duration::from_secs(wait)); }
            r => return r,
        }
    }
    f()
}

/// The downloaded file, removed when done with.
struct Spool(PathBuf);
impl Drop for Spool { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }

/// To a file first, so reading it doesn't depend on a server that stays. Beside the database: /tmp is often memory, and a guide can be
/// hundreds of megabytes. One name, as only one is read at a time: what a crash leaves is written over.
fn download(db: &Db, http: &Http, url: &str, agent: Option<&str>) -> Result<Spool> {
    let dir = db.read(|c| Ok(c.path().and_then(|p| Some(std::path::Path::new(p).parent()?.to_path_buf()))))?;
    let spool = Spool(dir.unwrap_or_else(std::env::temp_dir).join("guide.part"));
    retry(|| {
        // no-cache: a cache in between may hold an old guide.
        let answer = http.get(url, &Req { user_agent: agent, headers: &[("Cache-Control", "no-cache")], ..Default::default() })?;
        std::io::copy(&mut answer.reader(), &mut File::create(&spool.0)?)?;
        Ok(())
    })?;
    Ok(spool)
}

/// Gzip is told by the first bytes, not by the address or headers.
fn open(path: &PathBuf) -> Result<Box<dyn BufRead>> {
    let mut file = BufReader::with_capacity(64 * 1024, File::open(path)?);
    Ok(if file.fill_buf()?.starts_with(&[0x1f, 0x8b]) { Box::new(BufReader::with_capacity(64 * 1024, MultiGzDecoder::new(file))) } else { Box::new(file) })
}

enum Keep { All, Only(HashSet<String>) }

#[derive(Default)]
struct Reading {
    channels: Vec<EpgChannelRow>,
    keep: Option<Keep>,
    /// Per channel, its programmes by genre.
    genres: HashMap<String, [i64; Genre::ALL.len()]>,
    /// A guide repeats a few hundred sets of categories.
    known: HashMap<Vec<String>, Option<Genre>>,
    batch: Vec<ProgrammeRow>,
    stored: usize,
    failed: Option<Error>,
}

/// Downloads one guide file and replaces its channels and programmes. Gives the number of programmes stored.
fn import_source(db: &Db, http: &Http, source: &EpgSourceRow, o: &Opts, on: &mut dyn FnMut(Step)) -> Result<usize> {
    let t = o.now;
    let (from, to) = (t - o.past * DAY, t + o.days * DAY);
    let provider = db.provider(source.provider_id)?.ok_or(Error::Cancelled)?;
    // The playlist's own user agent on its own server only.
    let host = |u: &str| url::Url::parse(u).ok().and_then(|u| u.host_str().map(str::to_string));
    let agent = provider.user_agent.as_deref().filter(|_| host(&source.url) == host(&provider.url));
    let file = download(db, http, &with_login(&source.url, provider.login().as_ref()), agent)?;
    on(Step::Downloaded);
    // The generation from the database: the caller's copy of the source may be older than the last import.
    let Some(shown) = db.read(|c| one(c, "SELECT gen FROM epg_source WHERE id = ?", [source.id], |r| r.get::<_, i64>(0)))? else { return Ok(0) };
    let archive: HashMap<String, i64> = if !o.catch_up { HashMap::new() } else {
        db.read(|c| all(c, "SELECT l.xmltvId, MAX(ch.archiveDays) FROM epg_link l JOIN channel ch ON ch.id = l.channelId WHERE l.sourceId = ? AND ch.archiveDays IS NOT NULL GROUP BY l.xmltvId",
            [source.id], |r| Ok((r.get::<_, String>(0)?, t - r.get::<_, i64>(1)?.min(MAX_ARCHIVE_DAYS) * DAY))))?.into_iter().collect()
    };
    let generation = shown + 1;
    drop_other_gens(db, source.id, shown)?; // leftovers of an import that failed half-way
    let write = |rows: &[ProgrammeRow]| db.tx(|c| {
        let mut q = c.prepare_cached("INSERT INTO programme(sourceId, epgChannelKey, start, stop, title, desc, episodeNum, icon, gen, ageRating) VALUES(?,?,?,?,?,?,?,?,?,?)")?;
        for p in rows { q.execute(params![p.source_id, p.epg_channel_key, p.start, p.stop, p.title, p.desc, p.episode_num, p.icon, p.generation, p.age_rating])?; }
        Ok(())
    });
    let state = RefCell::new(Reading::default());
    let on = RefCell::new(on);
    let flush = |r: &mut Reading| {
        if r.batch.is_empty() || r.failed.is_some() { return; }
        match write(&r.batch) {
            Ok(()) => { r.stored += r.batch.len(); (on.borrow_mut())(Step::Saved(r.batch.len())); r.batch.clear(); }
            Err(e) => r.failed = Some(e),
        }
    };
    let skipped = xmltv::parse(open(&file.0)?,
        |c| {
            let r = &mut *state.borrow_mut();
            // A channel after a programme: this guide puts each channel's programmes after it, so it is stored whole.
            if r.keep.is_some() { r.keep = Some(Keep::All); }
            // A channel with no display-name is still matched by its id.
            let mut names = c.display_names;
            if names.is_empty() { names.push(c.id.clone()); }
            let mut seen = HashSet::new();
            names.retain(|n| seen.insert(n.clone()));
            r.channels.extend(names.into_iter().map(|n| EpgChannelRow { source_id: source.id, xmltv_id: c.id.clone(), normalised_name: matcher::simple_normalise(&n), display_name: n, icon: c.icon.clone(), genre: None }));
        },
        |p| {
            let r = &mut *state.borrow_mut();
            // At the first programme every channel has been read (XMLTV lists them first).
            if r.keep.is_none() && let Some(w) = o.wanted && !r.channels.is_empty() { r.keep = Some(Keep::Only(w(&r.channels))); }
            if r.failed.is_some() || matches!(&r.keep, Some(Keep::Only(k)) if !k.contains(&p.channel_id)) { return; }
            if p.stop < archive.get(&p.channel_id).map_or(from, |&a| a.min(from)) || p.start > to { return; }
            if !p.categories.is_empty() {
                let g = match r.known.get(&p.categories) { Some(g) => *g, None => { let g = programme_genre(&p.categories); r.known.insert(p.categories, g); g } };
                if let Some(g) = g { r.genres.entry(p.channel_id.clone()).or_default()[g as usize] += 1; }
            }
            r.batch.push(ProgrammeRow { source_id: source.id, epg_channel_key: format!("{}|{}", source.id, p.channel_id), start: p.start, stop: p.stop,
                title: p.title, desc: p.desc, episode_num: p.episode_num, icon: p.icon, generation, age_rating: p.age_rating, id: 0 });
            if r.batch.len() >= o.batch { flush(r); }
        })?;
    let mut r = state.into_inner();
    flush(&mut r);
    if let Some(e) = r.failed { return Err(e); }
    // Also a web page saying "try later", which reads as a guide without anything in it.
    if r.channels.is_empty() && r.stored == 0 { return Err(Error::data("The guide is empty")); }
    let genre: HashMap<&str, &str> = r.genres.iter().filter_map(|(id, n)| Some((id.as_str(), main_genre(n)?.name()))).collect();
    // The new guide is shown, its channels with it.
    db.tx(|c| {
        c.execute("DELETE FROM epg_channel WHERE sourceId = ?", [source.id])?;
        let mut q = c.prepare_cached("INSERT OR REPLACE INTO epg_channel(sourceId, xmltvId, displayName, normalisedName, icon, genre) VALUES(?,?,?,?,?,?)")?;
        for ch in &r.channels { q.execute(params![ch.source_id, ch.xmltv_id, ch.display_name, ch.normalised_name, ch.icon, genre.get(ch.xmltv_id.as_str())])?; }
        c.execute("UPDATE epg_source SET gen = ?, lastFetched = ? WHERE id = ?", params![generation, t, source.id])
    })?;
    drop_other_gens(db, source.id, generation)?;
    log::info!("guide {}: {} programmes, {skipped} skipped", source.id, r.stored);
    Ok(r.stored)
}

/// In small deletes, so other writes get their turn.
fn drop_other_gens(db: &Db, source: i64, keep: i64) -> Result<()> {
    while db.tx(|c| c.execute("DELETE FROM programme WHERE id IN (SELECT id FROM programme WHERE sourceId = ? AND gen != ? LIMIT 5000)", [source, keep]))? > 0 {}
    Ok(())
}

/// Keeps one open-source guide per epgshare01 file for the countries of `language` (the computer's, in English: "English"). Gives the
/// number kept. 1.5 does this before importing when open-source guides are in the order, for the playlist in use (or all of them).
pub fn sync_share(db: &Db, http: &Http, provider: i64, language: &str) -> Result<usize> { sync_share_from(db, http, provider, language, EPGSHARE_BASE) }

fn sync_share_from(db: &Db, http: &Http, provider: i64, language: &str, index: &str) -> Result<usize> {
    let page = retry(|| http.get(index, &Req { strict: true, ..Default::default() })?.text(8 << 20))?;
    let wanted = epg_share_wanted(&page, countries_of_language(language).into_iter().map(Some))?;
    let existing: Vec<EpgSourceRow> = db.epg_sources(provider)?.into_iter().filter(|e| e.origin == ORIGIN_EPGSHARE).collect();
    let new = wanted.iter().enumerate().filter(|(_, u)| !existing.iter().any(|e| e.url == **u))
        .map(|(i, u)| db.sealed_source(&EpgSourceRow { provider_id: provider, url: u.clone(), priority: i as i64, name: Some(epg_share_name(u)), origin: ORIGIN_EPGSHARE.into(), ..Default::default() }))
        .collect::<Result<Vec<_>>>()?;
    db.tx(|c| {
        for e in existing.iter().filter(|e| !wanted.contains(&e.url)) {
            for sql in ["DELETE FROM programme WHERE sourceId = ?", "DELETE FROM epg_link WHERE sourceId = ?", "DELETE FROM epg_source WHERE id = ?"] { c.execute(sql, [e.id])?; }
        }
        for e in &new { e.insert(c)?; }
        Ok(())
    })?;
    Ok(wanted.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{epg::testing::*, http::testing::{Answer, Server}};
    use std::io::Write;

    const DAY: i64 = 86_400_000;
    fn now() -> i64 { chrono::DateTime::parse_from_rfc3339("2026-11-08T18:15:00Z").unwrap().timestamp_millis() }
    fn fixture() -> Vec<u8> { include_bytes!("../../tests/data/xmltv/guide.xml").to_vec() }
    fn gzip(b: &[u8]) -> Vec<u8> { let mut e = flate2::write::GzEncoder::new(Vec::new(), Default::default()); e.write_all(b).unwrap(); e.finish().unwrap() }
    /// A server that gives `bodies` in turn, the last one for good.
    fn serve(bodies: Vec<Vec<u8>>) -> Server {
        let n = std::sync::Mutex::new(0);
        Server::new(move |_, _| { let mut n = n.lock().unwrap(); let b = bodies[(*n).min(bodies.len() - 1)].clone(); *n += 1; Answer::from(b) })
    }
    fn setup_at(body: Vec<Vec<u8>>) -> (crate::db::tempfile_dir::Dir, Db, Server, EpgSourceRow) {
        let (d, db, p) = setup();
        let s = serve(body);
        source(&db, p, &format!("{}/guide.xml", s.base), 0, "PLAYLIST");
        let src = db.epg_sources(p).unwrap().remove(0);
        (d, db, s, src)
    }
    fn opts<'a>() -> Opts<'a> { Opts { now: now(), days: 7, past: 1, batch: 2000, catch_up: false, wanted: None } }
    fn run(db: &Db, src: &EpgSourceRow, o: &Opts) -> Result<usize> { import_source(db, &Http::new(), src, o, &mut |_| ()) }
    fn time(ms: i64) -> String { chrono::DateTime::from_timestamp_millis(ms).unwrap().format("%Y%m%d%H%M%S").to_string() }
    fn prog(ch: &str, start: i64, title: &str) -> String { format!("<programme start=\"{} +0000\" stop=\"{} +0000\" channel=\"{ch}\"><title>{title}</title></programme>", time(start), time(start + 60_000)) }
    fn progs(count: i64, start: i64) -> String { (0..count).map(|i| prog("c", start + i * 60_000, &format!("P{i}"))).collect() }
    const C: &str = "<channel id=\"c\"><display-name>C</display-name></channel>";
    fn generated(count: i64, start: i64) -> Vec<u8> { format!("<tv>{C}{}</tv>", progs(count, start)).into_bytes() }
    fn programmes(db: &Db) -> i64 { count(db, "SELECT count(*) FROM programme") }
    fn channel_ids(db: &Db) -> HashSet<String> { db.read(|c| all(c, "SELECT xmltvId FROM epg_channel", [], |r| r.get(0))).unwrap().into_iter().collect() }

    #[test] fn imports_plain_fixture() {
        let (_d, db, _s, src) = setup_at(vec![fixture()]);
        assert_eq!(run(&db, &src, &opts()).unwrap(), 3);
        let titles: Vec<String> = db.read(|c| all(c, "SELECT title FROM programme WHERE epgChannelKey = ? ORDER BY start", [format!("{}|bbc1.uk", src.id)], |r| r.get(0))).unwrap();
        assert_eq!(titles, ["News at Six", "Regional News"]);
        let names: Vec<(String, String)> = db.read(|c| all(c, "SELECT displayName, normalisedName FROM epg_channel WHERE xmltvId = 'bbc1.uk' ORDER BY displayName", [], |r| Ok((r.get(0)?, r.get(1)?)))).unwrap();
        assert_eq!(names, [("BBC One".into(), "bbc one".into()), ("BBC One HD".to_string(), "bbc one hd".to_string())]);
    }
    fn import_wanted(xml: String, wanted: &[&str]) -> HashSet<String> {
        let (_d, db, _s, src) = setup_at(vec![xml.into_bytes()]);
        let w: HashSet<String> = wanted.iter().map(|s| s.to_string()).collect();
        let f = move |_: &[EpgChannelRow]| w.clone();
        run(&db, &src, &Opts { wanted: Some(&f), ..opts() }).unwrap();
        db.read(|c| all(c, "SELECT DISTINCT substr(epgChannelKey, instr(epgChannelKey, '|') + 1) FROM programme", [], |r| r.get(0))).unwrap().into_iter().collect()
    }
    fn set(v: &[&str]) -> HashSet<String> { v.iter().map(|s| s.to_string()).collect() }
    fn chan(id: &str) -> String { format!("<channel id=\"{id}\"><display-name>{id}</display-name></channel>") }
    #[test] fn channels_first_guide_stores_only_wanted_channels() {
        let xml = format!("<tv>{}{}</tv>", ["a", "b", "c"].map(chan).join(""), ["a", "b", "c"].map(|c| prog(c, now(), "x")).join(""));
        assert_eq!(import_wanted(xml, &["a", "c"]), set(&["a", "c"]));
    }
    #[test] fn interleaved_guide_keeps_every_channel() {
        let xml = format!("<tv>{}</tv>", ["a", "b", "c"].map(|c| chan(c) + &prog(c, now(), "x")).join(""));
        assert_eq!(import_wanted(xml, &["a"]), set(&["a", "b", "c"]));
    }
    #[test] fn asks_for_a_fresh_guide_with_the_playlists_user_agent() {
        let (_d, db, p) = setup();
        let s = Server::new(|_, all| { let l = all.to_lowercase(); if l.contains("user-agent: agent/1\r\n") && l.contains("cache-control: no-cache\r\n") { include_bytes!("../../tests/data/xmltv/guide.xml").to_vec().into() } else { Answer::status(400) } });
        let row = db.provider(p).unwrap().unwrap();
        db.save_provider(&ProviderRow { url: s.base.clone(), user_agent: Some("Agent/1".into()), ..row }).unwrap();
        source(&db, p, &format!("{}/guide.xml", s.base), 0, "PLAYLIST");
        assert_eq!(run(&db, &db.epg_sources(p).unwrap()[0], &opts()).unwrap(), 3);
    }
    #[test] fn gzip_detected() {
        let (_d, db, _s, src) = setup_at(vec![gzip(&fixture())]);
        run(&db, &src, &opts()).unwrap();
        assert_eq!(programmes(&db), 3);
    }
    #[test] fn batches_inserts() {
        let (_d, db, _s, src) = setup_at(vec![generated(4500, now())]);
        let mut batches = vec![];
        import_source(&db, &Http::new(), &src, &opts(), &mut |e| if let Step::Saved(n) = e { batches.push(n) }).unwrap();
        assert_eq!(programmes(&db), 4500);
        assert_eq!(batches, [2000, 2000, 500]);
    }
    #[test] fn retention_window() {
        let xml = format!("<tv>{C}{}{}{}</tv>", progs(2, now() - 10 * DAY), progs(2, now()), progs(2, now() + 9 * DAY));
        let (_d, db, _s, src) = setup_at(vec![xml.into_bytes()]);
        assert_eq!(run(&db, &src, &opts()).unwrap(), 2);
        assert_eq!(programmes(&db), 2);
    }
    #[test] fn replaces_previous_import() {
        let (_d, db, _s, src) = setup_at(vec![fixture()]);
        run(&db, &src, &opts()).unwrap();
        run(&db, &src, &opts()).unwrap();
        assert_eq!((programmes(&db), count(&db, "SELECT count(*) FROM epg_channel")), (3, 3));
        assert_eq!(db.epg_sources(src.provider_id).unwrap()[0].last_fetched, Some(now()));
    }
    #[test] fn channel_without_display_name_keeps_its_id() {
        let (_d, db, _s, src) = setup_at(vec![b"<tv><channel id=\"bare.id\"/><channel id=\"empty.id\"><display-name> </display-name></channel></tv>".to_vec()]);
        run(&db, &src, &opts()).unwrap();
        assert_eq!(channel_ids(&db), set(&["bare.id", "empty.id"]));
    }
    #[test] fn failed_download_keeps_previous_data() {
        let cut = b"<tv><programme start=\"20261108180000\" stop=\"20261108183000\" channel=\"x\"><title>T</title>".to_vec();
        let (_d, db, _s, src) = setup_at(vec![fixture(), cut]);
        run(&db, &src, &opts()).unwrap();
        assert!(run(&db, &src, &opts()).is_err());
        assert_eq!(programmes(&db), 3);
    }
    #[test] fn guide_keeps_the_old_import_until_the_new_one_is_complete() {
        let (_d, db, _s, src) = setup_at(vec![fixture()]);
        run(&db, &src, &opts()).unwrap();
        let shown = || count(&db, "SELECT count(*) FROM programme p WHERE gen = (SELECT gen FROM epg_source WHERE id = p.sourceId)");
        let mut seen = vec![];
        import_source(&db, &Http::new(), &src, &Opts { batch: 1, ..opts() }, &mut |e| if let Step::Saved(_) = e { seen.push(shown()) }).unwrap();
        assert_eq!(seen, [3, 3, 3]);
        assert_eq!((shown(), programmes(&db)), (3, 3));
    }
    #[test] fn a_dropped_connection_is_retried() {
        let (_d, db, p) = setup();
        let n = std::sync::atomic::AtomicUsize::new(0);
        let s = Server::new(move |_, _| { if n.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 { panic!("dropped on purpose") } include_bytes!("../../tests/data/xmltv/guide.xml").to_vec().into() });
        source(&db, p, &format!("{}/g", s.base), 0, "PLAYLIST");
        assert!(run(&db, &db.epg_sources(p).unwrap()[0], &opts()).unwrap() > 0);
    }
    #[test] fn keeps_a_catch_up_channels_archive() {
        let (_d, db, _s, src) = setup_at(vec![generated(2, now() - 3 * DAY)]);
        let ch = add(&db, ChannelRow { archive_days: Some(5), ..row(src.provider_id, "c", "C", None) });
        db.tx(|t| EpgLinkRow { channel_id: ch, source_id: src.id, xmltv_id: "c".into(), ..Default::default() }.insert(t)).unwrap();
        assert_eq!(run(&db, &src, &opts()).unwrap(), 0);
        assert_eq!(run(&db, &src, &Opts { catch_up: true, ..opts() }).unwrap(), 2);
    }
    #[test] fn a_channels_genre_comes_from_its_programmes() {
        let xml = String::from_utf8(generated(10, now())).unwrap().replace("</title>", "</title><category lang=\"en\">Sports</category><category>Football</category>");
        let (_d, db, _s, src) = setup_at(vec![xml.into_bytes()]);
        run(&db, &src, &Opts { days: 2, past: 0, ..opts() }).unwrap();
        let g: Vec<String> = db.read(|c| all(c, "SELECT genre FROM epg_channel", [], |r| r.get(0))).unwrap();
        assert_eq!(g, ["SPORTS"]);
    }
    #[test] fn a_whole_playlist_records_each_guides_status() {
        let (_d, db, p) = setup();
        let body = format!("<tv>{C}{}</tv>", progs(3, now_ms()));
        let s = Server::new(move |path, _| if path.starts_with("/good") { body.clone().into() } else { Answer::status(404) });
        source(&db, p, &format!("{}/good", s.base), 0, "PLAYLIST");
        source(&db, p, &format!("{}/bad?password=S3cretPw", s.base), 1, "PLAYLIST");
        let settings = Settings { epg_past_days: 1, ..Default::default() };
        let mut stages = vec![];
        let r = import(&db, &Http::new(), p, &settings, &mut |e| stages.push((e.stage, e.i, e.n))).unwrap();
        assert_eq!(r, ImportResult { imported: 1, failed: 1, programmes: 3 });
        let st: Vec<String> = db.epg_sources(p).unwrap().into_iter().map(|e| e.last_status.unwrap()).collect();
        assert!(st[0].starts_with("OK · ") && st[0].ends_with("3 programmes"), "{st:?}");
        assert_eq!(st[1], "The server answered with error 404");
        assert_eq!(stages[..2], [(ImportStage::Downloading, 1, 2), (ImportStage::Saving, 1, 2)]);
        // Both guides are fresh or never fetched: only the failed one is overdue.
        let r = import_overdue(&db, &Http::new(), p, &settings, &mut |_| ()).unwrap();
        assert_eq!((r.imported, r.failed), (0, 1));
    }
    #[test] fn open_source_guides_follow_the_language() {
        let (_d, db, p) = setup();
        let old = source(&db, p, "https://epgshare01.online/epgshare01/epg_ripper_DE1.xml.gz", 0, "EPGSHARE");
        programme(&db, old, "x", 0, 1, "t");
        let s = Server::new(|_, _| include_str!("../../tests/data/epgshare/index.html").into());
        let h = Http::new();
        for _ in 0..2 { assert_eq!(sync_share_from(&db, &h, p, "English", &s.base).unwrap(), 3); }
        let l = db.epg_sources(p).unwrap();
        assert_eq!(l.iter().map(|e| e.name.clone().unwrap()).collect::<Vec<_>>(), ["Open-source UK1", "Open-source UK2", "Open-source US1"]);
        assert!(l.iter().all(|e| e.origin == "EPGSHARE" && e.url.starts_with("https://epgshare01.online/")));
        assert_eq!(programmes(&db), 0);
        let blocked = Server::new(|_, _| "<html>Checking your browser</html>".into());
        assert!(sync_share_from(&db, &h, p, "English", &blocked.base).is_err());
        assert_eq!(db.epg_sources(p).unwrap().len(), 3);
    }
    #[test] fn an_empty_answer_or_a_web_page_leaves_the_guide() {
        for bad in ["<tv></tv>", "<html><body><h1>Try later</h1></body></html>"] {
            let (_d, db, _s, src) = setup_at(vec![generated(5, now()), bad.into()]);
            run(&db, &src, &opts()).unwrap();
            assert!(run(&db, &src, &opts()).is_err(), "{bad}");
            assert_eq!((programmes(&db), channel_ids(&db).len()), (5, 1));
        }
    }
}
