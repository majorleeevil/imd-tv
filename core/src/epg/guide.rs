//! What is on: a channel's programmes on its own clock, its name standing in for them, and catch-up left part-way.
use crate::{Result, db::{CHUNK, Db, all, marks, rows::ProgrammeRow}, epg::matcher::effective_offset};
use regex::Regex;
use rusqlite::params_from_iter;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::PathBuf, sync::LazyLock};

const MIN: i64 = 60_000;
const DAY: i64 = 24 * 60 * MIN;

/// Grows when a guide is imported or matched, or an offset changes: open guides then read again.
pub fn version(db: &Db) -> Result<i64> {
    db.read(|c| c.query_row("SELECT coalesce((SELECT max(lastFetched) FROM epg_source), 0) + (SELECT count(*) FROM epg_link) + (SELECT coalesce(sum(offsetMinutes), 0) FROM epg_source)", [], |r| r.get(0)))
}

/// A channel's guide, and its offset in milliseconds.
type Guide = (String, i64);

/// Programmes overlapping [from, to) per channel id, in start order, times already shifted by the offset. Unlinked channels are
/// absent. A programme with `source_id` 0 is one [`with_names`] made.
pub fn window(db: &Db, channel_ids: &[i64], from: i64, to: i64) -> Result<HashMap<i64, Vec<ProgrammeRow>>> {
    let mut guides: Vec<(i64, Guide, Option<Guide>)> = Vec::new();
    for ids in channel_ids.chunks(CHUNK) {
        // The fill guide is the open-source one's match, where it isn't the guide used.
        let sql = format!("SELECT c.id, c.epgOffsetMinutes, l.sourceId, l.xmltvId, s.offsetMinutes, f.id, l.fillXmltvId, f.offsetMinutes FROM channel c
            JOIN epg_link l ON l.channelId = c.id JOIN epg_source s ON s.id = l.sourceId LEFT JOIN epg_source f ON f.id = l.fillSourceId WHERE c.id IN ({})", marks(ids.len()));
        guides.extend(db.read(|c| all(c, &sql, params_from_iter(ids), |r| {
            let own: Option<i64> = r.get(1)?;
            let guide = |source: i64, xmltv: String, offset: i64| (format!("{source}|{xmltv}"), effective_offset(own, offset) * MIN);
            let main = guide(r.get(2)?, r.get(3)?, r.get(4)?);
            let fill = match (r.get::<_, Option<i64>>(5)?, r.get::<_, Option<String>>(6)?) { (Some(f), Some(x)) => Some(guide(f, x, r.get(7)?)), _ => None };
            Ok((r.get(0)?, main, fill))
        }))?);
    }
    let all_guides = || guides.iter().flat_map(|g| std::iter::once(&g.1).chain(&g.2));
    let Some(slack) = all_guides().map(|g| g.1.abs()).max() else { return Ok(HashMap::new()) };
    let mut keys: Vec<&str> = all_guides().map(|g| g.0.as_str()).collect();
    keys.sort_unstable();
    keys.dedup();
    let mut by_key: HashMap<String, Vec<ProgrammeRow>> = HashMap::new();
    for keys in keys.chunks(CHUNK) {
        let sql = format!("SELECT * FROM programme WHERE epgChannelKey IN ({}) AND stop > {} AND start < {}
            AND gen = (SELECT gen FROM epg_source WHERE id = programme.sourceId) ORDER BY epgChannelKey, start", marks(keys.len()), from - slack, to + slack);
        for p in db.read(|c| all(c, &sql, params_from_iter(keys), ProgrammeRow::from_row))? { by_key.entry(p.epg_channel_key.clone()).or_default().push(p); }
    }
    let of = |g: &Guide| -> Vec<ProgrammeRow> {
        by_key.get(&g.0).map(|l| l.iter().filter(|p| p.stop + g.1 > from && p.start + g.1 < to)
            .map(|p| ProgrammeRow { start: p.start + g.1, stop: p.stop + g.1, ..p.clone() }).collect()).unwrap_or_default()
    };
    Ok(guides.iter().map(|(id, main, fill)| (*id, fill_in(of(main), fill.as_ref().map(of).unwrap_or_default()))).collect())
}

/// `main` (the guide used) with `fill`'s help (the open-source guide): a programme without a picture takes that of the fill
/// programme covering at least half of it, and fill programmes in `main`'s gaps (overlapping none of it) are added.
pub fn fill_in(mut main: Vec<ProgrammeRow>, fill: Vec<ProgrammeRow>) -> Vec<ProgrammeRow> {
    fn overlap(a: &ProgrammeRow, b: &ProgrammeRow) -> i64 { a.stop.min(b.stop) - a.start.max(b.start) }
    let gaps: Vec<_> = fill.iter().filter(|f| main.iter().all(|m| overlap(f, m) <= 0)).cloned().collect();
    for p in main.iter_mut().filter(|p| p.icon.is_none()) {
        // Of equals the first, as Kotlin's maxByOrNull.
        let best = fill.iter().filter(|f| f.icon.is_some()).rev().max_by_key(|f| overlap(p, f));
        if let Some(f) = best && overlap(p, f) * 2 >= p.stop - p.start { p.icon = f.icon.clone(); }
    }
    main.extend(gaps);
    main.sort_by_key(|p| p.start);
    main
}

/// Channel name as guide: event channels (ESPN+, Big Ten+, …) carry the event in their name and have no guide.
/// The event part: what follows the first ':' or '|' (the name itself when there's none).
pub fn name_guide_title(name: &str) -> String {
    match name.chars().position(|c| c == ':' || c == '|') {
        Some(i @ 1..=24) => Some(name.chars().skip(i + 1).collect::<String>().trim().to_string()).filter(|s| !s.is_empty()),
        _ => None,
    }.unwrap_or_else(|| name.trim().into())
}

/// The programme title for a channel without a guide whose name looks like an event ("ESPN+ 07: Duke vs UNC", "DAZN PPV 1").
pub fn event_title(name: &str) -> Option<String> {
    // A time, a date, "vs"/"v"/"@", or the words PPV or Event, anywhere in the name.
    static HINT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b[0-9]{1,2}[:.][0-9]{2}\b|\b[0-9]{1,2}\s?(am|pm)\b|\b[0-9]{1,2}/[0-9]{1,2}\b| (vs?\.?|@) |\b(ppv|event)\b").unwrap());
    Some(name_guide_title(name)).filter(|t| HINT.is_match(t))
}

/// Channels with nothing in the window that use their name as guide (`names`: id and the title, or none): one programme a day,
/// from local midnight, so the header has a title.
pub fn with_names(found: &mut HashMap<i64, Vec<ProgrammeRow>>, names: &[(i64, Option<String>)], from: i64, to: i64) {
    use chrono::{Local, TimeZone};
    let Some(day) = Local.timestamp_millis_opt(from).single().and_then(|t| Local.from_local_datetime(&t.date_naive().and_time(Default::default())).earliest()) else { return };
    for (id, title) in names {
        let Some(title) = title.as_ref().filter(|_| found.get(id).is_none_or(Vec::is_empty)) else { continue };
        let days = std::iter::successors(Some(day.timestamp_millis()), |d| Some(d + DAY)).take_while(|&d| d < to);
        found.insert(*id, days.map(|d| ProgrammeRow { start: d, stop: d + DAY, title: title.clone(), ..Default::default() }).collect());
    }
}

/// A catch-up programme left part-way, for Continue Watching.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CatchUpLeft { pub channel_id: i64, pub title: String, pub desc: Option<String>, pub start: i64, pub stop: i64, pub icon: Option<String>, pub position_ms: i64, pub at: i64 }

const KEPT: usize = 20;

/// The provider still has it: its channel (`channels`: id and catch-up days) exists, and it started within those days.
pub fn playable<'a>(left: &'a [CatchUpLeft], channels: &[(i64, Option<i64>)], now: i64) -> Vec<&'a CatchUpLeft> {
    left.iter().filter(|e| channels.iter().any(|c| c.0 == e.channel_id && c.1.is_some_and(|days| now - e.start < days * DAY))).collect()
}

/// Kept in a small file of its own: about this computer, so not in a backup.
pub struct CatchUpHistory { file: PathBuf, pub left: Vec<CatchUpLeft> }
impl CatchUpHistory {
    pub fn open(file: PathBuf) -> Self {
        let left = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { file, left }
    }
    /// `e` first in the list (one entry a programme, the newest kept); watched to the end (`done`): taken out.
    pub fn save(&mut self, e: CatchUpLeft, done: bool) {
        self.left.retain(|x| (x.channel_id, x.start) != (e.channel_id, e.start));
        if !done { self.left.insert(0, e); self.left.truncate(KEPT); }
        if let Err(e) = serde_json::to_vec(&self.left).map_err(crate::Error::from).and_then(|b| crate::settings::write_whole(&self.file, &b)) { log::warn!("catch-up list not saved: {e}"); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::rows::*, epg::testing::*};

    const MIN: i64 = 60_000;
    fn link(db: &Db, c: i64, s: i64, x: &str) { db.tx(|t| EpgLinkRow { channel_id: c, source_id: s, xmltv_id: x.into(), ..Default::default() }.insert(t)).unwrap(); }
    fn prog(db: &Db, s: i64, x: &str, from: i64, to: i64, title: &str) { programme(db, s, x, from * MIN, to * MIN, title) }
    fn titles(m: &HashMap<i64, Vec<ProgrammeRow>>, id: i64) -> Vec<&str> { m.get(&id).map(|l| l.iter().map(|p| p.title.as_str()).collect()).unwrap_or_default() }

    #[test] fn linked_channel_gets_programmes_in_window_unlinked_gets_none() {
        let (_d, db, p) = setup();
        let s = source(&db, p, "u", 0, "PLAYLIST");
        let (a, b) = (channel(&db, p, "a", "a", None), channel(&db, p, "b", "b", None));
        link(&db, a, s, "x");
        for (f, t, n) in [(0, 50, "Before"), (50, 120, "Now"), (120, 180, "Next"), (300, 360, "Later")] { prog(&db, s, "x", f, t, n) }
        let rows = window(&db, &[a, b], 60 * MIN, 240 * MIN).unwrap();
        assert_eq!(titles(&rows, a), ["Now", "Next"]);
        assert!(titles(&rows, b).is_empty());
    }
    #[test] fn offset_shifts_programme_times() {
        let (_d, db, p) = setup();
        let s = db.save_epg_source(&EpgSourceRow { provider_id: p, url: "u".into(), offset_minutes: 30, ..Default::default() }).unwrap();
        let a = channel(&db, p, "a", "a", None);
        let b = add(&db, ChannelRow { epg_offset_minutes: Some(-60), ..row(p, "b", "b", None) });
        link(&db, a, s, "x");
        link(&db, b, s, "x");
        prog(&db, s, "x", 600, 660, "Show");
        let rows = window(&db, &[a, b], 0, 2000 * MIN).unwrap();
        assert_eq!(rows[&a][0].start, 630 * MIN);
        assert_eq!((rows[&b][0].start, rows[&b][0].stop), (540 * MIN, 600 * MIN));
    }
    #[test] fn another_playlists_channel_uses_its_own_guide() {
        let (_d, db, p) = setup();
        let other = provider(&db, "http://other/list");
        let (s, s2) = (source(&db, p, "u", 0, "PLAYLIST"), source(&db, other, "u2", 0, "PLAYLIST"));
        let (a, o) = (channel(&db, p, "a", "a", None), channel(&db, other, "o", "a", None));
        link(&db, a, s, "x");
        link(&db, o, s2, "y");
        prog(&db, s, "x", 0, 60, "Mine");
        prog(&db, s2, "y", 0, 60, "Theirs");
        let rows = window(&db, &[a, o], 0, 60 * MIN).unwrap();
        assert_eq!((titles(&rows, a), titles(&rows, o)), (vec!["Mine"], vec!["Theirs"]));
    }
    #[test] fn the_fill_guide_gives_pictures_and_fills_gaps() {
        let (_d, db, p) = setup();
        let (s, f) = (source(&db, p, "u", 0, "PLAYLIST"), source(&db, p, "f", 0, "EPGSHARE"));
        let a = channel(&db, p, "a", "a", None);
        db.tx(|t| EpgLinkRow { channel_id: a, source_id: s, xmltv_id: "x".into(), fill_source_id: Some(f), fill_xmltv_id: Some("y".into()), ..Default::default() }.insert(t)).unwrap();
        prog(&db, s, "x", 0, 60, "Main");
        db.tx(|t| ProgrammeRow { source_id: f, epg_channel_key: format!("{f}|y"), start: 10 * MIN, stop: 60 * MIN, title: "Other".into(), icon: Some("pic".into()), ..Default::default() }.insert(t)).unwrap();
        prog(&db, f, "y", 60, 90, "Gap");
        let rows = window(&db, &[a], 0, 120 * MIN).unwrap();
        assert_eq!(titles(&rows, a), ["Main", "Gap"]);
        assert_eq!(rows[&a][0].icon.as_deref(), Some("pic"));
    }
    #[test] fn names_as_guide() {
        assert_eq!(name_guide_title("ESPN+ 07: Duke vs UNC"), "Duke vs UNC");
        assert_eq!(name_guide_title("Dave"), "Dave");
        assert_eq!(event_title("DAZN PPV 1").as_deref(), Some("DAZN PPV 1"));
        assert_eq!(event_title("BBC One"), None);
        let mut m = HashMap::new();
        let day = 24 * 60 * MIN;
        with_names(&mut m, &[(1, Some("Match".into())), (2, None)], 3 * day + MIN, 4 * day + 13 * 60 * MIN);
        assert!(m[&1].len() >= 2 && m[&1].iter().all(|p| p.title == "Match" && p.source_id == 0 && p.stop - p.start == day));
        assert!(!m.contains_key(&2));
    }
    #[test] fn catch_up_left_keeps_the_newest_and_forgets_the_finished() {
        let d = crate::db::tempfile_dir::Dir::new();
        let file = d.0.join("left.json");
        let e = |start| CatchUpLeft { channel_id: 1, start, stop: start + 1, title: "t".into(), ..Default::default() };
        let mut h = CatchUpHistory::open(file.clone());
        for i in 0..25 { h.save(e(i), false) }
        h.save(e(10), false);
        h.save(e(24), true);
        let h = CatchUpHistory::open(file);
        assert_eq!((h.left.len(), h.left[0].start, h.left[1].start), (19, 10, 23));
        assert_eq!(playable(&h.left, &[(1, Some(1))], 86_400_000 + 20).len(), 3);
    }
}
