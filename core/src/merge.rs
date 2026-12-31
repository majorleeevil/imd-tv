//! Duplicate channels shown as one: joining them, by itself or by hand, and which copy to play. The naming rules are in `names::merge_key`.
use crate::{Result, db::{Db, all, each_ids, one, rows::*}, http::{Http, Req}, names::{display_name::{is_header_channel, parse_strip_list}, merge_key::{Quality, Source, best_by_quality, merge_key, quality_rank}}, settings::{MergeBy, Settings}, source::stream_headers::stream_request};
use rusqlite::{Connection, params};
use std::{cmp::Reverse, collections::{HashMap, HashSet}, io::Read, sync::Mutex, time::{Duration, Instant}};

/// "Merge duplicate channels": within a category or `across` them; `by_resolution` the best-tagged copy is the one shown.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MergeOptions { pub on: bool, pub across: bool, pub by_resolution: bool }
impl From<&Settings> for MergeOptions { fn from(s: &Settings) -> Self { Self { on: s.merge_channels, across: s.merge_across, by_resolution: s.merge_by == MergeBy::Resolution } } }

struct Row { id: i64, category: Option<i64>, name: String, shown: String, order: Option<i64>, number: Option<i64>, into: Option<i64>, auto: bool, hidden: bool }

/// Joins one playlist's channels whose names match but for their quality tags; the first in the guide, or the best, keeps its place.
/// Hidden channels, header rows and merges made by hand are left alone. Switched off, it only undoes its own. Writes only what changed.
pub fn apply_auto(db: &Db, provider: i64, o: MergeOptions) -> Result<()> {
    db.tx(|c| {
        let Some((on, strip)) = one(c, "SELECT mergeOn, nameStrip FROM provider WHERE id = ?", [provider], |r| Ok((r.get::<_, bool>(0)?, r.get::<_, String>(1)?)))? else { return Ok(()) };
        if !o.on || !on {
            if c.execute("UPDATE channel SET mergedInto = NULL, mergedAuto = 0 WHERE providerId = ? AND mergedAuto = 1", [provider])? > 0 { refresh_heads(c)?; }
            return Ok(());
        }
        let strip = parse_strip_list(&strip);
        let rows = all(c, "SELECT id, categoryId, name, coalesce(customName, name), sortOrder, coalesce(customNumber, number), mergedInto, mergedAuto, hidden FROM channel WHERE providerId = ? ORDER BY id", [provider], |r| Ok(Row {
            id: r.get(0)?, category: r.get(1)?, name: r.get(2)?, shown: r.get(3)?, order: r.get(4)?, number: r.get(5)?, into: r.get(6)?, auto: r.get(7)?, hidden: r.get(8)?,
        }))?;
        let mut groups: HashMap<(Option<i64>, String), Vec<&Row>> = HashMap::new();
        for r in rows.iter().filter(|r| !r.hidden && (r.into.is_none() || r.auto) && !is_header_channel(&r.name)) {
            let key = merge_key(&r.name, &strip);
            if !key.is_empty() { groups.entry((r.category.filter(|_| !o.across), key)).or_default().push(r); }
        }
        let mut want: HashMap<i64, i64> = HashMap::new(); // channel → the one it plays through
        for g in groups.values_mut().filter(|g| g.len() > 1) {
            g.sort_by_key(|r| (Reverse(if o.by_resolution { quality_rank(&r.name) } else { 0 }), r.order.is_none(), r.order, r.number.is_none(), r.number, &r.shown));
            want.extend(g[1..].iter().map(|r| (r.id, g[0].id)));
        }
        let have: HashMap<i64, i64> = rows.iter().filter(|r| r.auto).filter_map(|r| Some((r.id, r.into?))).collect();
        if want == have { return Ok(()); }
        let gone: Vec<i64> = have.keys().filter(|k| !want.contains_key(k)).copied().collect();
        each_ids(c, "UPDATE channel SET mergedInto = NULL, mergedAuto = 0 WHERE id IN ({})", &gone)?;
        let mut q = c.prepare_cached("UPDATE channel SET mergedInto = ?, mergedAuto = 1 WHERE id = ?")?;
        for (id, head) in want.iter().filter(|(id, head)| have.get(id) != Some(head)) { q.execute([head, id])?; }
        refresh_heads(c)
    })
}

/// A channel is a head exactly when another is merged into it.
pub(crate) fn refresh_heads(c: &Connection) -> rusqlite::Result<()> {
    c.execute("UPDATE channel SET mergeHead = NOT mergeHead WHERE mergeHead != (id IN (SELECT mergedInto FROM channel WHERE mergedInto IS NOT NULL))", []).map(|_| ())
}

/// By hand: `channel` becomes a copy of `into`, which can be another playlist's.
pub fn merge(db: &Db, channel: i64, into: i64) -> Result<()> {
    if channel == into { return Ok(()); }
    db.tx(|c| { c.execute("UPDATE channel SET mergedInto = ?1, mergedAuto = 0 WHERE id = ?2 AND EXISTS (SELECT 1 FROM channel WHERE id = ?1)", [into, channel])?; refresh_heads(c) })
}
/// Every channel merged into `head` shows on its own again.
pub fn unmerge(db: &Db, head: i64) -> Result<()> { db.tx(|c| { c.execute("UPDATE channel SET mergedInto = NULL, mergedAuto = 0 WHERE mergedInto = ?", [head])?; refresh_heads(c) }) }
/// `channel` shows on its own again; the others stay merged.
pub fn unmerge_one(db: &Db, channel: i64) -> Result<()> { db.tx(|c| { c.execute("UPDATE channel SET mergedInto = NULL, mergedAuto = 0 WHERE id = ?", [channel])?; refresh_heads(c) }) }

fn channel(c: &Connection, id: i64) -> rusqlite::Result<Option<ChannelRow>> { one(c, "SELECT * FROM channel WHERE id = ?", [id], ChannelRow::from_row) }

/// `head` first, then every shown channel merged into it, and into those.
pub fn sources(db: &Db, head: i64) -> Result<Vec<ChannelRow>> {
    db.read(|c| {
        let mut out: Vec<ChannelRow> = channel(c, head)?.into_iter().collect();
        let mut seen = HashSet::from([head]);
        let mut i = 0;
        while let Some(at) = out.get(i).map(|s| s.id) {
            for m in all(c, "SELECT * FROM channel WHERE mergedInto = ? ORDER BY id", [at], ChannelRow::from_row)? { if !m.hidden && seen.insert(m.id) { out.push(m); } }
            i += 1;
        }
        Ok(out)
    })
}
/// The UHD versions of a channel in its own playlist: the same name but for its tags, not another country's. None for one that is UHD itself.
pub fn uhd_of(db: &Db, id: i64, strip: &[String]) -> Result<Vec<i64>> {
    db.read(|c| {
        let Some(ch) = channel(c, id)? else { return Ok(vec![]) };
        let key = merge_key(&ch.name, strip);
        if key.is_empty() || quality_rank(&ch.name) == 4 { return Ok(vec![]); }
        let country = |k: Option<i64>| -> rusqlite::Result<Option<String>> { match k { None => Ok(None), Some(k) => Ok(one(c, "SELECT country FROM category WHERE id = ?", [k], |r| r.get(0))?.flatten()) } };
        let own = country(ch.category_id)?;
        let rows = all(c, "SELECT x.id, x.name, k.country FROM channel x LEFT JOIN category k ON k.id = x.categoryId WHERE x.providerId = ? AND x.hidden = 0 AND coalesce(k.hidden, 0) = 0 ORDER BY x.id", [ch.provider_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)))?;
        Ok(rows.into_iter().filter(|(i, n, k)| *i != id && quality_rank(n) == 4 && (own.is_none() || k.is_none() || *k == own) && merge_key(n, strip) == key).map(|r| r.0).collect())
    })
}
/// The channel, or the one it has since been merged into: a saved channel plays the merged one's best copy.
pub fn merged(db: &Db, id: i64) -> Result<Option<ChannelRow>> {
    db.read(|c| {
        let Some(mut ch) = channel(c, id)? else { return Ok(None) };
        let mut seen = HashSet::from([id]);
        while let Some(next) = ch.merged_into.filter(|&n| seen.insert(n)) { match channel(c, next)? { Some(n) => ch = n, None => break } }
        Ok(Some(ch))
    })
}

/// The copy at `saved_url` plays at this height and frame rate (0 = not known): from now on that counts, not its name's tags.
/// The highest seen stays, since HLS starts low; the frame rate is the one seen at that height.
pub fn learn(db: &Db, saved_url: &str, height: i64, fps: i64) -> Result<()> {
    if height <= 0 { return Ok(()); }
    // shortcut: never pruned (a few bytes for each copy played); prune in an update if it grows.
    db.tx(|c| c.execute("INSERT INTO measured(streamUrl, height, fps) VALUES(?, ?, ?) ON CONFLICT DO UPDATE SET height = excluded.height, fps = excluded.fps
        WHERE excluded.height > height OR (excluded.height = height AND excluded.fps > fps)", params![saved_url, height, fps]).map(|_| ()))
}

const HOLDS: Duration = Duration::from_secs(30 * 60);
#[derive(Default)]
struct Seen { failed: HashMap<i64, Instant>, last: HashMap<i64, Vec<i64>>, fastest: HashMap<i64, (Instant, Vec<i64>, i64)> }
impl Seen { fn failed_lately(&self, id: i64) -> bool { self.failed.get(&id).is_some_and(|t| t.elapsed() < HOLDS) } }

/// Picks which copy of a merged channel to play. Keep one for as long as the app runs.
#[derive(Default)]
pub struct Picker { seen: Mutex<Seen> }
impl Picker {
    /// The copy to play for `head`: itself unless others are merged into it. None: the channel is gone.
    /// By latency this asks each copy's server the first time, so call it from a background thread.
    pub fn pick(&self, db: &Db, http: &Http, head: i64, by: MergeBy) -> Result<Option<ChannelRow>> {
        let mut all = sources(db, head)?;
        let ids: Vec<i64> = all.iter().map(|s| s.id).collect();
        {
            let mut seen = self.seen.lock().unwrap();
            seen.last.insert(head, ids.clone());
            if all.iter().any(|s| !seen.failed_lately(s.id)) { all.retain(|s| !seen.failed_lately(s.id)); }
            if by == MergeBy::Latency && let Some((at, of, id)) = seen.fastest.get(&head) && at.elapsed() < HOLDS && *of == ids && let Some(i) = all.iter().position(|s| s.id == *id) { return Ok(Some(all.swap_remove(i))); }
        }
        if all.len() < 2 { return Ok(all.pop()); }
        let named: Vec<Source> = all.iter().map(|s| Source { id: s.id, name: &s.name }).collect();
        // By resolution nothing is asked: measuring each copy first made the first change to a merged channel seconds slower.
        let best = match by {
            MergeBy::Resolution => {
                let known = db.read(|c| {
                    let mut q = HashMap::new();
                    for s in &all { if let Some(v) = one(c, "SELECT height, fps FROM measured WHERE streamUrl = ?", [&s.stream_url], |r| Ok(Quality { height: r.get(0)?, bitrate: 0, fps: r.get(1)? }))? { q.insert(s.id, v); } }
                    Ok(q)
                })?;
                best_by_quality(&named, &known).map(|s| s.id)
            }
            MergeBy::Latency => {
                // One at a time: a playlist may allow a single connection. One that fails loses; if all do, the best-tagged one plays.
                let mut timed: Vec<(Duration, i64)> = Vec::new();
                for s in &all { if let Some(p) = db.provider(s.provider_id)? && let Some(t) = latency(http, &p, &s.stream_url) { timed.push((t, s.id)); } }
                let id = timed.into_iter().min().map(|t| t.1).or_else(|| named.iter().rev().max_by_key(|s| quality_rank(s.name)).map(|s| s.id));
                if let Some(id) = id { self.seen.lock().unwrap().fastest.insert(head, (Instant::now(), ids, id)); }
                id
            }
        };
        Ok(all.into_iter().find(|s| Some(s.id) == best))
    }
    /// A copy that couldn't be played is passed over for a while. True when `head` has another left to try.
    pub fn mark_failed(&self, head: i64, source: i64) -> bool {
        let mut seen = self.seen.lock().unwrap();
        seen.failed.insert(source, Instant::now());
        seen.last.get(&head).is_some_and(|l| l.iter().any(|&s| !seen.failed_lately(s)))
    }
}

/// Time to the first byte; none if it fails.
fn latency(http: &Http, p: &ProviderRow, saved_url: &str) -> Option<Duration> {
    let r = stream_request(saved_url, p.user_agent.as_deref(), p.login().as_ref());
    let headers: Vec<(&str, &str)> = r.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let start = Instant::now();
    let a = http.get(&r.url, &Req { headers: &headers, timeout: Some(Duration::from_secs(3)), ..Default::default() }).ok()?;
    (a.reader().read(&mut [0]).ok()? > 0).then(|| start.elapsed())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::test_db, http::testing::{Answer, Server}, model::*, sync::{self, SyncOptions, tests::{Fake, chan, channel, channels, exec, live, provider, run}}};

    const ON: MergeOptions = MergeOptions { on: true, across: false, by_resolution: true };
    fn remote(db: &Db, p: i64, head: i64) -> Vec<String> { channels(db, p).into_iter().filter(|c| c.merged_into == Some(head)).map(|c| c.remote_id).collect() }
    fn id(db: &Db, p: i64, r: &str) -> i64 { chan(db, p, r).unwrap().id }

    #[test] fn merges_across_playlists() {
        let (_d, db) = test_db(); let (a, b) = (provider(&db), provider(&db));
        let one = |n: &str| Fake { live_cats: vec![live("5", "UK")], channels: vec![channel("1", n)], ..Default::default() };
        let (src, hd) = (one("BBC One"), one("BBC One HD"));
        run(&db, a, &src); run(&db, b, &hd);
        let (x, y) = (id(&db, a, "1"), id(&db, b, "1"));
        merge(&db, y, x).unwrap();
        run(&db, a, &src); run(&db, b, &hd); // both updates leave it
        assert!(chan(&db, a, "1").unwrap().merge_head);
        assert_eq!(chan(&db, b, "1").unwrap().merged_into, Some(x));
        assert_eq!(Picker::default().pick(&db, &Http::new(), x, MergeBy::Resolution).unwrap().unwrap().provider_id, b);
        unmerge_one(&db, y).unwrap();
        assert!(!chan(&db, a, "1").unwrap().merge_head);
        merge(&db, x, x).unwrap(); // into itself: nothing
        assert_eq!(chan(&db, a, "1").unwrap().merged_into, None);
    }
    #[test] fn the_uhd_channels_of_the_same_name_and_country() {
        let (_d, db) = test_db(); let p = provider(&db);
        let l = [("1", "BBC One HD"), ("2", "BBC One UHD"), ("3", "BBC Two UHD"), ("4", "BBC One 4K")];
        run(&db, p, &Fake { live_cats: vec![live("5", "UK")], channels: l.map(|(i, n)| channel(i, n)).into(), ..Default::default() });
        assert_eq!(uhd_of(&db, id(&db, p, "1"), &[]).unwrap(), [id(&db, p, "2"), id(&db, p, "4")]);
        assert!(uhd_of(&db, id(&db, p, "2"), &[]).unwrap().is_empty()); // already UHD
    }
    #[test] fn merges_per_category_and_undoes() {
        let (_d, db) = test_db(); let p = provider(&db);
        let ch = |r: &str, n: &str, number: i64| Channel { number: Some(number), ..channel(r, n) };
        run(&db, p, &Fake { live_cats: vec![live("5", "UK"), live("6", "UK 4K")], channels: vec![ch("1", "BBC One HD", 1), ch("2", "BBC One HEVC", 2), ch("3", "BBC One 4K", 3),
            Channel { category_remote_id: Some("6".into()), ..channel("4", "BBC One 4K") }, ch("5", "BBC Two HD", 5)], ..Default::default() });
        apply_auto(&db, p, ON).unwrap();
        let head = id(&db, p, "3"); // the 4K one is kept, not the first in the guide
        assert!(chan(&db, p, "3").unwrap().merge_head);
        assert_eq!(remote(&db, p, head), ["1", "2"]);
        assert_eq!(chan(&db, p, "4").unwrap().merged_into, None);
        let (k, http) = (Picker::default(), Http::new());
        let pick = || k.pick(&db, &http, head, MergeBy::Resolution).unwrap().unwrap().remote_id;
        assert_eq!(pick(), "3");
        // A channel saved before the merge opens the merged one.
        assert_eq!(merged(&db, id(&db, p, "1")).unwrap().unwrap().id, head);
        assert_eq!(merged(&db, head).unwrap().unwrap().id, head);
        // One that failed is passed over while others are left.
        assert!(k.mark_failed(head, head));
        assert_eq!(pick(), "2");
        assert!(k.mark_failed(head, id(&db, p, "2")) && !k.mark_failed(head, id(&db, p, "1")));
        let k = Picker::default();
        let pick = || k.pick(&db, &http, head, MergeBy::Resolution).unwrap().unwrap().remote_id;
        // The "4K" one plays at 720 lines: the HEVC one wins from then on. A lower picture seen later changes nothing.
        let url = chan(&db, p, "3").unwrap().stream_url;
        learn(&db, &url, 720, 0).unwrap(); learn(&db, &url, 480, 50).unwrap();
        assert_eq!(db.read(|c| one(c, "SELECT height, fps FROM measured WHERE streamUrl = ?", [&url], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))).unwrap(), Some((720, 0)));
        assert_eq!(pick(), "2");

        apply_auto(&db, p, MergeOptions { across: true, ..ON }).unwrap();
        assert_eq!(chan(&db, p, "4").unwrap().merged_into, Some(head));
        apply_auto(&db, p, ON).unwrap();
        assert_eq!(chan(&db, p, "4").unwrap().merged_into, None);
        // By latency the first in the guide is kept.
        apply_auto(&db, p, MergeOptions { by_resolution: false, ..ON }).unwrap();
        assert_eq!(remote(&db, p, id(&db, p, "1")), ["2", "3"]);

        // One made by hand survives switching it off; the others go.
        merge(&db, id(&db, p, "5"), id(&db, p, "4")).unwrap();
        exec(&db, "UPDATE provider SET mergeOn = 0");
        apply_auto(&db, p, ON).unwrap();
        assert_eq!(channels(&db, p).iter().filter(|c| c.merged_into.is_some()).map(|c| c.remote_id.as_str()).collect::<Vec<_>>(), ["5"]);
        assert_eq!(channels(&db, p).iter().filter(|c| c.merge_head).map(|c| c.remote_id.as_str()).collect::<Vec<_>>(), ["4"]);
        unmerge(&db, id(&db, p, "4")).unwrap();
        assert!(channels(&db, p).iter().all(|c| c.merged_into.is_none() && !c.merge_head));
    }
    #[test] fn an_update_merges_new_duplicates_and_shows_what_a_gone_one_hid() {
        let (_d, db) = test_db(); let p = provider(&db);
        let mut s = Fake { live_cats: vec![live("5", "UK")], channels: vec![channel("1", "One HD"), channel("2", "One FHD"), channel("3", "# One HD"), channel("4", "One SD")], ..Default::default() };
        let o = SyncOptions { merge: ON, ..Default::default() };
        let go = |s: &Fake| { sync::sync(&db, p, s, &o, &mut |_| ()).unwrap(); };
        go(&s);
        assert_eq!(remote(&db, p, id(&db, p, "2")), ["1", "4"]);
        s.channels.remove(1);
        go(&s);
        assert_eq!(remote(&db, p, id(&db, p, "1")), ["4"]);
        exec(&db, "UPDATE channel SET hidden = 1 WHERE remoteId = '1'");
        go(&s);
        assert!(channels(&db, p).iter().all(|c| c.merged_into.is_none() && !c.merge_head));
    }
    #[test] fn the_fastest_is_asked_for_once_and_one_at_a_time() {
        let (_d, db) = test_db(); let p = provider(&db);
        let slow = Server::new(|_, _| { std::thread::sleep(Duration::from_millis(300)); "x".into() });
        let quick = Server::new(|_, _| "x".into());
        let broken = Server::new(|_, _| Answer::status(500));
        let at = |r: &str, n: &str, s: &Server| Channel { number: r.parse().ok(), stream_url: format!("{}/live/~iptvu~/~iptvp~/{r}.ts", s.base), ..channel(r, n) };
        run(&db, p, &Fake { live_cats: vec![live("5", "UK")], channels: vec![at("1", "One HD", &slow), at("2", "One", &quick), at("3", "One 4K", &broken)], ..Default::default() });
        exec(&db, "UPDATE provider SET type = 'XTREAM'");
        db.save_provider(&ProviderRow { username: Some("me".into()), password: Some("pw".into()), ..db.provider(p).unwrap().unwrap() }).unwrap();
        apply_auto(&db, p, MergeOptions { by_resolution: false, ..ON }).unwrap();
        let (k, http, head) = (Picker::default(), Http::new(), id(&db, p, "1"));
        for _ in 0..2 { assert_eq!(k.pick(&db, &http, head, MergeBy::Latency).unwrap().unwrap().remote_id, "2"); }
        assert_eq!(*quick.seen.lock().unwrap(), ["/live/me/pw/2.ts"]);
        assert_eq!((slow.seen.lock().unwrap().len(), broken.seen.lock().unwrap().len()), (1, 1));
    }
}
