//! Search over the names and the guide of the playlists in use (1.5's SearchRepository).
use crate::{Result, db::{CHUNK, Db, all, marks, one}, lists::{self, ChannelItem, VodItem}, model::Kind, names::{display_name::{display_name, is_header_channel}, search_match::{Hit, fold_for_search, matches_all, query_words, rank, share}}, settings::Settings};
use rusqlite::{Connection, params_from_iter, types::Value};
use std::collections::HashMap;

/// Names shown of each kind, and catch-up programmes.
const CAP: usize = 50;
/// Guide matches per playlist.
const GUIDE_CAP: usize = 300;
const DAY: i64 = 86_400_000;

/// The first matches, and how many there are.
#[derive(Clone, Debug, PartialEq)]
pub struct Section<T> { pub items: Vec<T>, pub total: usize }
impl<T> Default for Section<T> { fn default() -> Self { Self { items: vec![], total: 0 } } }

/// A programme (on the channel's clock) and the channel showing it.
#[derive(Clone, Debug, PartialEq)]
pub struct GuideHit { pub channel: ChannelItem, pub title: String, pub desc: Option<String>, pub episode_num: Option<String>, pub start: i64, pub stop: i64, pub age_rating: Option<i64>, pub icon: Option<String> }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Results {
    pub channels: Section<ChannelItem>,
    pub movies: Section<VodItem>,
    pub series: Section<VodItem>,
    /// Not yet ended, soonest first.
    pub programmes: Vec<GuideHit>,
    /// Over and still in the archive (the first playlist's, with catch-up on), newest first.
    pub past: Section<GuideHit>,
}

/// Everything at once; `playlists` are those in use, the active one first. The names alone ([`names`]) are much quicker.
pub fn search(db: &Db, playlists: &[i64], query: &str, s: &Settings, now: i64) -> Result<Results> {
    let mut r = names(db, playlists, query, s)?;
    for &p in playlists { r.programmes.append(&mut programmes(db, playlists[0], p, query, s, now)?); }
    r.programmes.sort_by_key(|h| h.start);
    if let Some(&p) = playlists.first() && s.catch_up_on {
        let mut l = past(db, p, query, s, now)?;
        r.past = Section { total: l.len(), items: { l.truncate(CAP); l } };
    }
    Ok(r)
}

/// Channels, films and series whose names have every word, each playlist getting its share of the places.
pub fn names(db: &Db, playlists: &[i64], query: &str, s: &Settings) -> Result<Results> {
    let words = query_words(query);
    let Some(&active) = playlists.first() else { return Ok(Results::default()) };
    if words.is_empty() { return Ok(Results::default()); }
    db.read(|c| {
        let strip = lists::name_strip(c, active, s)?;
        let found = |kind| -> rusqlite::Result<(Vec<i64>, usize)> {
            let per = playlists.iter().map(|&p| find(c, p, kind, &strip, &words, None)).collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((share(&per, CAP), per.iter().map(Vec::len).sum()))
        };
        let (ch, mv, se) = (found(Kind::Live)?, found(Kind::Movie)?, found(Kind::Series)?);
        Ok(Results {
            channels: Section { items: lists::channels_by_id(c, &ch.0, false, &strip)?, total: ch.1 },
            movies: Section { items: lists::titles_by_id(c, Kind::Movie, &mv.0, s)?, total: mv.1 },
            series: Section { items: lists::titles_by_id(c, Kind::Series, &se.0, s)?, total: se.1 },
            ..Default::default()
        })
    })
}

/// The films or series of one category, or of all shown ones, whose names match. No cap.
pub fn in_category(db: &Db, provider: i64, kind: Kind, category: Option<i64>, query: &str, s: &Settings) -> Result<Vec<VodItem>> {
    let words = query_words(query);
    if words.is_empty() || kind == Kind::Live { return Ok(vec![]); }
    db.read(|c| lists::titles_by_id(c, kind, &find(c, provider, kind, &[], &words, category)?, s))
}

/// Ranked ids of a playlist's visible items whose names match.
// shortcut: every name is read and folded for each query (1.5 keeps them folded in memory); cache them if typing lags.
fn find(c: &Connection, provider: i64, kind: Kind, strip: &[String], words: &[String], category: Option<i64>) -> rusqlite::Result<Vec<i64>> {
    let live = kind == Kind::Live;
    let sql = match kind {
        Kind::Live => "SELECT x.id, x.name, x.customName, coalesce(x.customNumber, x.number) FROM channel x LEFT JOIN category c ON c.id = x.categoryId WHERE x.providerId = ?1 AND x.hidden = 0 AND x.mergedInto IS NULL",
        Kind::Movie => "SELECT x.id, x.name, NULL, NULL FROM movie x LEFT JOIN category c ON c.id = x.categoryId WHERE x.providerId = ?1",
        Kind::Series => "SELECT x.id, x.name, NULL, NULL FROM series x LEFT JOIN category c ON c.id = x.categoryId WHERE x.providerId = ?1",
    };
    let mut q = c.prepare_cached(&format!("{sql} AND coalesce(c.hidden, 0) = 0 AND (?2 IS NULL OR x.categoryId = ?2)"))?;
    let mut rows = q.query(rusqlite::params![provider, category])?;
    let mut hits = vec![];
    while let Some(r) = rows.next()? {
        let name = r.get_ref(1)?.as_str()?;
        // "#### SKY CINEMA ####" divider rows are not channels.
        if live && is_header_channel(name) { continue; }
        let mut folded = fold_for_search(name);
        // Shown name first (ranking reads its start), then the playlist's so a stripped tag still matches.
        if live { folded = fold_for_search(&display_name(name, r.get::<_, Option<String>>(2)?.as_deref(), strip)) + " " + &folded; }
        if matches_all(&folded, words) { hits.push(Hit { item: r.get(0)?, folded, number: r.get(3)? }); }
    }
    Ok(rank(hits, words))
}

/// A visible channel with a guide: what a programme row needs to be put on it.
#[derive(Clone, Copy)]
struct Linked { channel: i64, category: Option<i64>, offset: Option<i64>, days: Option<i64> }

/// A playlist's visible channels with a guide, by guide key, in channel order.
fn linked(c: &Connection, provider: i64) -> rusqlite::Result<HashMap<String, Vec<Linked>>> {
    let rows = all(c, "SELECT l.sourceId, l.xmltvId, ch.id, ch.name, ch.epgOffsetMinutes, ch.archiveDays, ch.categoryId FROM epg_link l JOIN channel ch ON ch.id = l.channelId LEFT JOIN category c ON c.id = ch.categoryId \
        WHERE ch.providerId = ? AND ch.hidden = 0 AND ch.mergedInto IS NULL AND coalesce(c.hidden, 0) = 0 AND l.xmltvId != '' ORDER BY ch.id", [provider],
        |r| Ok((format!("{}|{}", r.get::<_, i64>(0)?, r.get::<_, String>(1)?), r.get::<_, String>(3)?, Linked { channel: r.get(2)?, category: r.get(6)?, offset: r.get(4)?, days: r.get(5)? })))?;
    let mut out: HashMap<String, Vec<Linked>> = HashMap::new();
    for (key, name, l) in rows { if !is_header_channel(&name) { out.entry(key).or_default().push(l); } }
    Ok(out)
}

/// Each guide file's offset, and how far the guide's clock can be from a channel's, in ms.
fn offsets(c: &Connection, provider: i64) -> rusqlite::Result<(HashMap<i64, i64>, i64)> {
    let sources: HashMap<i64, i64> = all(c, "SELECT id, offsetMinutes FROM epg_source WHERE providerId = ?", [provider], |r| Ok((r.get(0)?, r.get(1)?)))?.into_iter().collect();
    let channels: i64 = one(c, "SELECT coalesce(max(abs(epgOffsetMinutes)), 0) FROM channel WHERE providerId = ?", [provider], |r| r.get(0))?.unwrap_or(0);
    let slack = sources.values().map(|o| o.abs()).fold(channels, i64::max) * 60_000;
    Ok((sources, slack))
}

struct Programme { source: i64, key: String, start: i64, stop: i64, title: String, desc: Option<String>, episode_num: Option<String>, icon: Option<String>, age_rating: Option<i64> }

/// Programmes of `keys` whose title has every word, within `when` (on `from` and `to`).
fn matching(c: &Connection, keys: Vec<&String>, when: &str, from: i64, to: Option<i64>, order: &str, cap: usize, words: &[String]) -> rusqlite::Result<Vec<Programme>> {
    // SQLite's LIKE folds ASCII case only, so the longest word narrows in SQL and the rest are checked here.
    let longest = words.iter().max_by_key(|w| w.chars().count()).map_or("", String::as_str);
    let pattern = format!("%{}%", longest.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    let mut out = vec![];
    for part in keys.chunks(CHUNK - 3) {
        let mut p: Vec<Value> = part.iter().map(|k| Value::from((*k).clone())).collect();
        p.push(from.into());
        p.extend(to.map(Value::from));
        p.push(pattern.clone().into());
        let sql = format!("SELECT sourceId, epgChannelKey, start, stop, title, desc, episodeNum, icon, ageRating FROM programme WHERE epgChannelKey IN ({}) AND {when} AND title LIKE ? ESCAPE '\\' \
            AND gen = (SELECT gen FROM epg_source WHERE id = programme.sourceId) ORDER BY start {order} LIMIT {cap}", marks(part.len()));
        out.extend(all(c, &sql, params_from_iter(p), |r| Ok(Programme { source: r.get(0)?, key: r.get(1)?, start: r.get(2)?, stop: r.get(3)?, title: r.get(4)?, desc: r.get(5)?, episode_num: r.get(6)?, icon: r.get(7)?, age_rating: r.get(8)? }))?);
    }
    out.retain(|p| matches_all(&fold_for_search(&p.title), words));
    Ok(out)
}

/// The rows on their channels, on the channel's clock.
fn hits(c: &Connection, found: Vec<(Programme, Linked)>, sources: &HashMap<i64, i64>, strip: &[String]) -> rusqlite::Result<Vec<GuideHit>> {
    let ids: Vec<i64> = found.iter().map(|f| f.1.channel).collect::<std::collections::HashSet<_>>().into_iter().collect();
    let channels: HashMap<i64, ChannelItem> = lists::channels_by_id(c, &ids, false, strip)?.into_iter().map(|c| (c.id, c)).collect();
    Ok(found.into_iter().filter_map(|(p, l)| {
        let off = sources.get(&p.source).map_or(0, |&o| l.offset.unwrap_or(o) * 60_000);
        Some(GuideHit { channel: channels.get(&l.channel)?.clone(), title: p.title, desc: p.desc, episode_num: p.episode_num, start: p.start + off, stop: p.stop + off, age_rating: p.age_rating, icon: p.icon })
    }).collect())
}

/// Programmes not yet ended on `playlist`'s channels, soonest first. A guide channel shown by several channels (HD and SD) lists once.
pub fn programmes(db: &Db, active: i64, playlist: i64, query: &str, s: &Settings, now: i64) -> Result<Vec<GuideHit>> { coming(db, active, playlist, query, s, now, GUIDE_CAP, |_, _| true) }
/// The same on the channels (id, category) that `keep` takes, `cap` of them.
#[allow(clippy::too_many_arguments)]
pub fn coming(db: &Db, active: i64, playlist: i64, query: &str, s: &Settings, now: i64, cap: usize, keep: impl Fn(i64, Option<i64>) -> bool) -> Result<Vec<GuideHit>> {
    let words = query_words(query);
    if words.is_empty() { return Ok(vec![]); }
    db.read(|c| {
        let mut links = linked(c, playlist)?;
        for l in links.values_mut() { l.retain(|l| keep(l.channel, l.category)); }
        links.retain(|_, l| !l.is_empty());
        let (sources, slack) = offsets(c, playlist)?;
        // Rows are on the guide's clock until shifted: widened by the largest offset, so none ending "now" is missed.
        let found = matching(c, links.keys().collect(), "stop > ?", now - slack, None, "", cap, &words)?;
        let found = found.into_iter().filter_map(|p| { let l = *links.get(&p.key)?.first()?; Some((p, l)) }).collect();
        let mut out = hits(c, found, &sources, &lists::name_strip(c, active, s)?)?;
        out.retain(|h| h.stop > now);
        out.sort_by_key(|h| h.start);
        out.truncate(cap);
        Ok(out)
    })
}

/// What each of the playlist's channels shows at `at`, or within ten minutes of it, on the channel's clock.
pub(crate) fn on_at(db: &Db, playlist: i64, at: i64, s: &Settings, wanted: impl Fn(&str, &str) -> bool) -> Result<Vec<GuideHit>> {
    let soon = at + 10 * 60_000;
    db.read(|c| {
        let links = linked(c, playlist)?;
        let (sources, slack) = offsets(c, playlist)?;
        let keys: Vec<&String> = links.keys().collect();
        let mut found = vec![];
        for part in keys.chunks(CHUNK - 2) {
            let mut p: Vec<Value> = part.iter().map(|k| Value::from((*k).clone())).collect();
            // Nothing lasts over a day: the index is by start.
            p.extend([Value::from(soon + slack), Value::from(at - slack - DAY)]);
            let sql = format!("SELECT sourceId, epgChannelKey, start, stop, title, desc FROM programme WHERE epgChannelKey IN ({}) AND start <= ? AND start > ? AND stop > {} AND gen = (SELECT gen FROM epg_source WHERE id = programme.sourceId)", marks(part.len()), at - slack);
            for p in all(c, &sql, params_from_iter(p), |r| Ok(Programme { source: r.get(0)?, key: r.get(1)?, start: r.get(2)?, stop: r.get(3)?, title: r.get(4)?, desc: r.get(5)?, episode_num: None, icon: None, age_rating: None }))? {
                if !wanted(&p.title, p.desc.as_deref().unwrap_or("")) { continue; }
                // Every channel with this guide shows it.
                for l in &links[&p.key] { found.push((Programme { key: p.key.clone(), title: p.title.clone(), desc: p.desc.clone(), episode_num: None, icon: None, ..p }, *l)); }
            }
        }
        let mut out = hits(c, found, &sources, &lists::name_strip(c, playlist, s)?)?;
        out.retain(|h| h.start <= soon && h.stop > at);
        out.sort_by_key(|h| h.start);
        Ok(out)
    })
}

/// Catch-up: programmes that are over, still in their channel's archive, newest first.
pub fn past(db: &Db, playlist: i64, query: &str, s: &Settings, now: i64) -> Result<Vec<GuideHit>> {
    let words = query_words(query);
    if words.is_empty() { return Ok(vec![]); }
    db.read(|c| {
        let mut links = linked(c, playlist)?;
        // One result per programme: the channel keeping it longest (the first of equals).
        for l in links.values_mut() { l.retain(|l| l.days.is_some()); l.sort_by_key(|l| std::cmp::Reverse(l.days)); }
        links.retain(|_, l| !l.is_empty());
        let Some(days) = links.values().filter_map(|l| l[0].days).max() else { return Ok(vec![]) };
        let (sources, slack) = offsets(c, playlist)?;
        let found = matching(c, links.keys().collect(), "stop > ? AND stop <= ?", now - days * DAY - slack, Some(now + slack), "DESC", GUIDE_CAP, &words)?;
        let found: Vec<(Programme, Linked)> = found.into_iter().filter_map(|p| { let l = links.get(&p.key)?[0]; Some((p, l)) }).collect();
        let mut out = hits(c, found, &sources, &lists::name_strip(c, playlist, s)?)?;
        out.retain(|h| h.stop <= now && h.start >= now - h.channel.archive_days.unwrap_or(0) * DAY);
        out.sort_by_key(|h| std::cmp::Reverse(h.start));
        out.truncate(GUIDE_CAP);
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::{rows::*, test_db}, edit, lists::tests::{add, cat_of, film, provider, row}, sync::tests::exec};

    const H: i64 = 3_600_000;
    fn setup() -> (crate::db::tempfile_dir::Dir, Db, i64) { let (d, db) = test_db(); let p = provider(&db, "p"); (d, db, p) }
    fn cat(db: &Db, p: i64, kind: Kind, r: &str, hidden: bool) -> i64 { cat_of(db, p, kind, r, 0, hidden) }
    fn ch(db: &Db, p: i64, cat: i64, r: &str, name: &str) -> i64 { add(db, ChannelRow { name: name.into(), ..row(p, cat, r) }) }
    fn source(db: &Db, p: i64, offset: i64) -> i64 { db.save_epg_source(&EpgSourceRow { provider_id: p, url: "u".into(), offset_minutes: offset, ..Default::default() }).unwrap() }
    fn link(db: &Db, channel: i64, src: i64, x: &str) { db.tx(|c| EpgLinkRow { channel_id: channel, source_id: src, xmltv_id: x.into(), ..Default::default() }.insert(c)).unwrap(); }
    fn prog(db: &Db, src: i64, x: &str, title: &str, start: i64, stop: i64) {
        db.tx(|c| ProgrammeRow { source_id: src, epg_channel_key: format!("{src}|{x}"), start, stop, title: title.into(), ..Default::default() }.insert(c)).unwrap();
    }
    fn all_of(db: &Db, p: i64, q: &str) -> Results { names(db, &[p], q, &Settings::default()).unwrap() }
    fn channel_names(r: &Results) -> Vec<String> { r.channels.items.iter().map(|c| c.raw_name.clone()).collect() }
    fn titles(l: &[VodItem]) -> Vec<String> { l.iter().map(|m| m.name.clone()).collect() }

    #[test] fn guide_search() {
        let (_d, db, p) = setup();
        let news = cat(&db, p, Kind::Live, "news", false);
        let (hd, sd) = (ch(&db, p, news, "1", "BBC One HD"), ch(&db, p, news, "2", "BBC One SD"));
        add(&db, ChannelRow { hidden: true, name: "Gone".into(), ..row(p, news, "3") });
        let itv = ch(&db, p, news, "4", "ITV");
        let src = source(&db, p, 60);
        for (c, x) in [(hd, "bbc1"), (sd, "bbc1"), (itv, "itv")] { link(&db, c, src, x); } // same guide: listed once
        let now = 100 * H;
        prog(&db, src, "bbc1", "Doctor Who", now + 5 * H, now + 6 * H);
        prog(&db, src, "bbc1", "Doctor Who", now - 3 * H, now - 2 * H); // ended (2 h ago, +1 h offset: still ended)
        prog(&db, src, "bbc1", "Doctor Who", now - H - H / 2, now - H / 2); // +1 h offset: on now
        prog(&db, src, "itv", "Doctor Foster", now + H, now + 2 * H);
        prog(&db, src, "itv", "100% Doctor Who", now + 2 * H, now + 3 * H);
        let find = |q| programmes(&db, p, p, q, &Settings::default(), now).unwrap();
        assert_eq!(find("doctor who").iter().map(|h| (h.start, h.channel.name.as_str())).collect::<Vec<_>>(), [(now - H / 2, "BBC One HD"), (now + 3 * H, "ITV"), (now + 6 * H, "BBC One HD")]);
        assert_eq!(find("100%").iter().map(|h| h.title.as_str()).collect::<Vec<_>>(), ["100% Doctor Who"]); // % is literal
    }
    #[test] fn hidden_excluded() {
        let (_d, db, p) = setup();
        let (shown, gone) = (cat(&db, p, Kind::Live, "news", false), cat(&db, p, Kind::Live, "gone", true));
        ch(&db, p, shown, "1", "BBC News");
        add(&db, ChannelRow { hidden: true, name: "BBC Hidden".into(), ..row(p, shown, "2") });
        ch(&db, p, shown, "4", "#### BBC ####");
        ch(&db, p, gone, "3", "BBC In Hidden Cat");
        film(&db, p, cat(&db, p, Kind::Movie, "films", false), "BBC Film", 0);
        film(&db, p, cat(&db, p, Kind::Movie, "hiddenfilms", true), "BBC Secret", 0);
        let r = all_of(&db, p, "bbc");
        assert_eq!((channel_names(&r), titles(&r.movies.items), r.series.total), (vec!["BBC News".to_string()], vec!["BBC Film".to_string()], 0));
    }
    #[test] fn either_name_matches() {
        let (_d, db, p) = setup();
        let x = ch(&db, p, cat(&db, p, Kind::Live, "uk", false), "1", "UK: BBC ONE ᴴᴰ");
        edit::rename_channel(&db, x, Some("Beeb")).unwrap();
        exec(&db, "UPDATE provider SET nameStrip = 'UK:'");
        assert_eq!([all_of(&db, p, "beeb").channels.total, all_of(&db, p, "hd").channels.total, all_of(&db, p, "itv").channels.total], [1, 1, 0]);
    }
    #[test] fn cap_and_total() {
        let (_d, db, p) = setup();
        let c = cat(&db, p, Kind::Movie, "all", false);
        for i in 1..=60 { film(&db, p, c, &format!("Minecraft {i:02}"), 0); }
        let r = all_of(&db, p, "minecraft");
        assert_eq!((r.movies.items.len(), r.movies.total, r.movies.items[0].name.as_str()), (50, 60, "Minecraft 01"));
        assert!(all_of(&db, p, "   ").movies.items.is_empty());
    }
    #[test] fn movies_from_every_playlist_given() {
        let (_d, db, p) = setup(); let q = provider(&db, "q");
        film(&db, p, cat(&db, p, Kind::Movie, "all", false), "Alien", 0);
        film(&db, q, cat(&db, q, Kind::Movie, "1", false), "Aliens", 0);
        assert_eq!(titles(&all_of(&db, p, "alien").movies.items), ["Alien"]);
        assert_eq!(titles(&names(&db, &[p, q], "alien", &Settings::default()).unwrap().movies.items), ["Alien", "Aliens"]);
    }
    #[test] fn in_category_scoped() {
        let (_d, db, p) = setup();
        let [a, b] = ["a", "b"].map(|r| cat(&db, p, Kind::Series, r, false));
        for (c, n) in [(a, "Doctor Who"), (b, "Doctor Foster")] { db.tx(|x| SeriesRow { provider_id: p, category_id: Some(c), remote_id: n.into(), name: n.into(), ..Default::default() }.insert(x)).unwrap(); }
        let find = |c, q| titles(&in_category(&db, p, Kind::Series, c, q, &Settings::default()).unwrap());
        assert_eq!((find(Some(a), "doctor"), find(None, "doctor"), find(None, "")), (vec!["Doctor Who".to_string()], vec!["Doctor Foster".to_string(), "Doctor Who".into()], vec![]));
    }
    #[test] fn results_follow_strip_and_sync_changes() {
        let (_d, db, p) = setup();
        let c = cat(&db, p, Kind::Live, "uk", false);
        let (news, sports) = (ch(&db, p, c, "1", "UK: Sky News"), ch(&db, p, c, "2", "UK: Sky Sports"));
        assert_eq!(all_of(&db, p, "sky").channels.total, 2);
        edit::hide_channels(&db, &[sports], true).unwrap();
        assert_eq!(channel_names(&all_of(&db, p, "sky")), ["UK: Sky News"]);
        edit::rename_channel(&db, news, Some("Rolling")).unwrap();
        assert_eq!(all_of(&db, p, "rolling").channels.total, 1);
        edit::rename_channel(&db, news, None).unwrap();
        edit::hide_channels(&db, &[sports], false).unwrap();
        ch(&db, p, c, "3", "Sky Zebra");
        let ids = || all_of(&db, p, "sky").channels.items.iter().map(|c| c.raw_name.clone()).collect::<Vec<_>>();
        assert_eq!(ids(), ["Sky Zebra", "UK: Sky News", "UK: Sky Sports"]);
        // Stripped, the shown names start with "sky" too, so they rank alphabetically.
        exec(&db, "UPDATE provider SET nameStrip = 'UK:'");
        assert_eq!(ids(), ["UK: Sky News", "UK: Sky Sports", "Sky Zebra"]);
    }
    #[test] fn catch_up_search() {
        let (_d, db, p) = setup();
        let c = cat(&db, p, Kind::Live, "news", false);
        let (hd, two) = (ch(&db, p, c, "1", "One HD"), ch(&db, p, c, "3", "Two"));
        let sd = add(&db, ChannelRow { name: "One SD".into(), archive_days: Some(2), ..row(p, c, "2") });
        let src = source(&db, p, 0);
        for (c, x) in [(hd, "one"), (sd, "one"), (two, "two")] { link(&db, c, src, x); }
        let now = 1000 * H;
        // Over and in the archive; on now; too old for 2 days; on a channel without catch-up.
        for (x, start) in [("one", now - 5 * H), ("one", now - 3 * H), ("one", now - H / 2), ("one", now - 60 * H), ("two", now - 5 * H)] { prog(&db, src, x, "Doctor Who", start, start + H); }
        let got = past(&db, p, "doctor", &Settings::default(), now).unwrap();
        assert_eq!(got.iter().map(|h| (h.start, h.channel.name.as_str())).collect::<Vec<_>>(), [(now - 3 * H, "One SD"), (now - 5 * H, "One SD")]);
        let r = search(&db, &[p], "doctor", &Settings::default(), now).unwrap();
        assert_eq!((r.past.total, r.programmes.len()), (2, 1));
    }
}
