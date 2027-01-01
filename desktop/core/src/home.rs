//! What 1.5's Home shows (HomeScreen.kt): its rows, and what counts as sport that is on.
use crate::{Result, db::{Db, all, rows::ProgrammeRow}, epg::guide::{self, CatchUpLeft, window}, lists::{self, ChannelItem, Selection, VodItem}, merge, model::Kind,
    names::{countries::PopularRow, merge_key::{base_name, merge_key, quality_rank, uhd_of}}, settings::Settings, sports::{Game, GameState, names::{game_match, norm}}};
use chrono::{DateTime, Local, TimeZone};
use regex::Regex;
use std::{collections::HashMap, sync::LazyLock};

const HOUR: i64 = 3_600_000;
/// Every row's key and name, in the usual order; Multi-Watch always comes last.
pub const ROWS: [(&str, &str); 8] = [("sport", "Sport On Now"), ("favourites", "Favourites On Now"), ("soon", "Starting Soon"), ("tonight", "Tonight"), ("recent", "Recently Watched"),
    ("movies", "Continue Watching · Movies"), ("series", "Continue Watching · Series"), ("catchup", "Continue Watching · Catch-Up")];

/// The saved order; unknown rows are left out and missing ones come last.
pub fn row_order(saved: &[String]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = vec![];
    for k in saved.iter().filter_map(|s| ROWS.iter().find(|r| r.0 == s)).chain(&ROWS) { if !out.contains(&k.0) { out.push(k.0); } }
    out
}
/// `key` at place `to`, swapped with the row that was there.
pub fn move_row(saved: &[String], key: &str, to: usize) -> Vec<&'static str> {
    let mut o = row_order(saved);
    if let Some(i) = o.iter().position(|k| *k == key) && to < o.len() { o.swap(i, to); }
    o
}

macro_rules! re { ($name:ident, $re:literal) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap()); }; }
re!(NOT_EVENT, r"(?i)\b(highlights?|hlts|review|replay|rewind|classics?|preview|reaction)\b");
// What event channels show between events: "Next game: Arsenal v Spurs".
re!(FILLER, r"(?i)\b(next (?:game|match|event|fixture|broadcast)|(?:up|on) next|coming up|upcoming|no (?:live )?(?:events?|games?|match(?:es)?))\b");
re!(LIVE_MARK, r"(?i)^\W*live\b|\blive\s*[:|-]");
re!(FIXTURE, r"(?i)\S\s+(?:v|vs\.?|versus)\s+\S");
re!(LIVE_WORD, r"\blive\b");

/// An event, not a sport channel's news or magazine shows: marked live, a fixture, or a game in progress. Never highlights.
pub fn is_sport_event(p: &ProgrammeRow, playing: &[Game]) -> bool {
    let d = p.desc.as_deref().unwrap_or("");
    if NOT_EVENT.is_match(&p.title) || FILLER.is_match(&p.title) || FILLER.find(d).is_some_and(|m| m.start() < 5) { return false; }
    if LIVE_MARK.is_match(&p.title) || FIXTURE.is_match(&p.title) { return true; }
    // Short titles ("MNF") carry the fixture in the description instead.
    if LIVE_MARK.is_match(d) || FIXTURE.is_match(d) && !NOT_EVENT.is_match(d) { return true; }
    let text = format!("{}. {d}", p.title);
    playing.iter().any(|g| game_match(&text, &g.home, &g.away).is_some())
}
/// "Live: Arsenal v Spurs" = "LIVE Arsenal vs Spurs".
fn event_key(title: &str) -> String { norm(&LIVE_WORD.replace_all(&title.to_lowercase(), " ")).replace(" vs ", " v ") }
/// `b` shows the event `a` does: the same game in progress, the same fixture, or the same title and description.
pub fn same_event(a: &ProgrammeRow, b: &ProgrammeRow, playing: &[Game]) -> bool {
    if !is_sport_event(b, playing) { return false; }
    // A title alone can be any event ("Live Golf"), unless it names the fixture.
    if event_key(&a.title) == event_key(&b.title) && (FIXTURE.is_match(&a.title) || a.desc.as_ref().is_some_and(|d| !d.trim().is_empty()) && a.desc == b.desc) { return true; }
    // 0 = the only fixture named: a goals show lists many.
    let names = |p: &ProgrammeRow, g: &Game| [p.title.as_str(), p.desc.as_deref().unwrap_or("")].iter().any(|t| game_match(t, &g.home, &g.away) == Some(0));
    playing.iter().any(|g| names(a, g) && names(b, g))
}
/// The UHD channels among `rows` to watch `p` on instead of the channel `id`: its own UHD versions, then any showing the same event
/// by the guide or, without one, by their name ("UHD EVENT 01: Arsenal v Spurs").
fn uhd_events<'a>(id: i64, name: &str, p: &ProgrammeRow, rows: &[PopularRow], on_now: impl Fn(i64) -> Option<&'a ProgrammeRow>, playing: &[Game], strip: &[String]) -> Vec<i64> {
    if quality_rank(name) == 4 { return vec![]; }
    let mut out = uhd_of(id, name, rows, strip);
    for r in rows.iter().filter(|r| r.id != id && quality_rank(&r.name) == 4) {
        let named = ProgrammeRow { title: guide::name_guide_title(&base_name(&r.name)), start: p.start, stop: p.stop, ..Default::default() };
        if same_event(p, on_now(r.id).unwrap_or(&named), playing) && !out.contains(&r.id) { out.push(r.id); }
    }
    out
}
/// The same, from the database.
pub fn uhd_for(db: &Db, channel: &ChannelItem, p: &ProgrammeRow, playing: &[Game], s: &Settings, now: i64) -> Result<Vec<ChannelItem>> {
    if quality_rank(&channel.raw_name) == 4 { return Ok(vec![]); }
    let (rows, strip) = db.read(|c| Ok((merge::popular_rows(c, channel.provider_id)?, lists::name_strip(c, channel.provider_id, s)?)))?;
    let rows: Vec<_> = rows.into_iter().filter(|r| r.id == channel.id || quality_rank(&r.name) == 4).collect();
    let held = window(db, &rows.iter().map(|r| r.id).collect::<Vec<_>>(), now, now + 60_000)?;
    let ids = uhd_events(channel.id, &channel.raw_name, p, &rows, |id| held.get(&id).and_then(|l| on_now(l, now)), playing, &strip);
    lists::by_ids(db, channel.provider_id, &ids, s)
}

pub fn on_now(l: &[ProgrammeRow], now: i64) -> Option<&ProgrammeRow> { l.iter().find(|p| p.start <= now && now < p.stop) }
/// Copies of a channel (HD and 4K, or two playlists) are one card.
fn same_channel(c: &ChannelItem) -> String { Some(merge_key(&c.raw_name, &[])).filter(|k| !k.is_empty()).unwrap_or_else(|| c.raw_name.clone()) }
/// Each channel's first programme of 20 minutes or more that starts from `from` until `until`, soonest first.
fn starting_in(held: &HashMap<i64, Vec<ProgrammeRow>>, channels: &[ChannelItem], from: i64, until: i64) -> Vec<(ChannelItem, ProgrammeRow)> {
    let (mut ids, mut out) = (vec![], vec![]);
    for c in channels {
        if ids.contains(&c.id) { continue; }
        ids.push(c.id);
        if let Some(p) = held.get(&c.id).and_then(|l| l.iter().find(|p| (from..until).contains(&p.start) && p.stop - p.start >= 20 * 60_000 && p.id != 0)) { out.push((c.clone(), p.clone())); }
    }
    out.sort_by_key(|x| x.1.start);
    let mut seen = vec![];
    out.retain(|(c, p)| { let k = (same_channel(c), p.start); let new = !seen.contains(&k); if new { seen.push(k); } new });
    out.truncate(20);
    out
}
/// This evening, 7 pm to midnight.
fn evening<Z: TimeZone>(now: DateTime<Z>) -> (i64, i64) {
    let at = |d: chrono::NaiveDate, h| now.timezone().from_local_datetime(&d.and_hms_opt(h, 0, 0).unwrap_or_default()).earliest().map_or(0, |t| t.timestamp_millis());
    let d = now.date_naive();
    (at(d, 19), at(d + chrono::Days::new(1), 0))
}
/// The categories the sport row looks in: those picked, or with none of them here those named like "Sport".
pub fn sport_categories<'a>(names: &[&'a str], picked: &[String]) -> Vec<&'a str> {
    let l: Vec<_> = names.iter().copied().filter(|n| picked.iter().any(|p| p == n)).collect();
    if l.is_empty() { names.iter().copied().filter(|n| n.to_lowercase().contains("sport")).collect() } else { l }
}
fn visible(db: &Db, active: i64) -> Result<Vec<crate::db::rows::CategoryRow>> { Ok(lists::categories(db, active, Kind::Live)?.into_iter().filter(|c| !c.hidden).collect()) }
/// Whether the sport row looks in this category.
pub fn has_sport(db: &Db, active: i64, category: i64, s: &Settings) -> Result<bool> {
    let l = visible(db, active)?;
    let on = sport_categories(&l.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), &s.words("homeSportCats"));
    Ok(l.iter().any(|c| c.id == category && on.contains(&c.name.as_str())))
}
/// The categories picked once this one is put in or taken out. shortcut: with the last one taken out it is the "Sport" ones again; the row itself is hidden in Settings.
pub fn toggle_sport(db: &Db, active: i64, category: i64, s: &Settings) -> Result<Vec<String>> {
    let (l, was) = (visible(db, active)?, s.words("homeSportCats"));
    let names: Vec<&str> = l.iter().map(|c| c.name.as_str()).collect();
    let Some(name) = l.iter().find(|c| c.id == category).map(|c| c.name.as_str()) else { return Ok(was) };
    let mut picked = sport_categories(&names, &was);
    if picked.contains(&name) { picked.retain(|n| *n != name); } else { picked.push(name); }
    // Back to exactly the "Sport" ones is no pick, so one the provider adds later joins by itself. Other playlists' picks stay.
    let mut usual = sport_categories(&names, &[]);
    let mut same = picked.clone();
    (usual.sort(), same.sort());
    let mut out: Vec<String> = was.into_iter().filter(|w| !names.contains(&w.as_str())).collect();
    if usual != same { out.extend(picked.into_iter().map(Into::into)); }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Card {
    /// With what is on, or for a later row what is to come.
    Channel(ChannelItem, Option<ProgrammeRow>),
    CatchUp(ChannelItem, CatchUpLeft),
    Title(VodItem, Kind),
    /// "Create Your Own Multi-Watch".
    Multi,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Row { pub key: &'static str, pub title: &'static str, pub cards: Vec<Card> }
impl Row { pub fn later(&self) -> bool { matches!(self.key, "soon" | "tonight") } }

/// Home's rows, in order; one with nothing in it is left out. `playing`: the games in progress.
pub fn read(db: &Db, active: i64, s: &Settings, left: &[CatchUpLeft], playing: &[Game], now: i64) -> Result<Vec<Row>> {
    let hidden = s.words("homeHidden");
    let shown = |k: &str| !hidden.iter().any(|h| h == k);
    let (favourites, recents) = (lists::channels(db, active, Selection::Favourites, s, None)?, lists::channels(db, active, Selection::Recent, s, None)?);
    let from = s.word("homeChannels");
    // A category since deleted: favourites and recents again.
    let group = if from.is_empty() || from == "fav" { None } else { all_groups(db)?.into_iter().filter(|g| g.2 == from).min_by_key(|g| g.1 != active) };
    let upcoming = match group {
        Some(g) => { let mut l = lists::channels(db, g.1, Selection::Group(g.0), s, None)?; l.truncate(200); l }
        None => { let mut l = favourites.clone(); if from != "fav" { l.extend(recents.iter().cloned()); } l }
    };
    let mut ids: Vec<i64> = favourites.iter().chain(&recents).chain(&upcoming).map(|c| c.id).collect();
    ids.sort(); ids.dedup();
    let (tonight, midnight) = Local.timestamp_millis_opt(now).single().map_or((0, 0), evening);
    let held = window(db, &ids, now, midnight.max(now + 2 * HOUR))?;
    let channels = |l: Vec<ChannelItem>| l.into_iter().map(|c| { let p = held.get(&c.id).and_then(|l| on_now(l, now)).cloned(); Card::Channel(c, p) }).collect::<Vec<_>>();
    let later = |from, until| starting_in(&held, &upcoming, from, until).into_iter().map(|(c, p)| Card::Channel(c, Some(p))).collect::<Vec<_>>();
    let titles = |k| -> Result<Vec<Card>> {
        let Some(p) = lists::vod_playlist(db, Some(active), k)? else { return Ok(vec![]) };
        Ok(lists::first_titles(db, p, k, Selection::Continue, usize::MAX >> 1, s)?.into_iter().map(|x| Card::Title(x, k)).collect())
    };
    let mut out = vec![];
    for key in row_order(&s.words("homeOrder")) {
        if !shown(key) { continue; }
        let cards = match key {
            "movies" => titles(Kind::Movie)?,
            "series" => titles(Kind::Series)?,
            "catchup" if s.catch_up_on && !left.is_empty() => {
                let l = lists::by_ids(db, active, &left.iter().map(|e| e.channel_id).collect::<Vec<_>>(), s)?;
                let days: Vec<_> = l.iter().map(|c| (c.id, c.archive_days)).collect();
                guide::playable(left, &days, now).into_iter().filter_map(|e| Some(Card::CatchUp(l.iter().find(|c| c.id == e.channel_id)?.clone(), e.clone()))).collect()
            }
            "favourites" => channels(favourites.clone()),
            "recent" => channels(recents.clone()),
            "sport" => sport(db, active, s, playing, now)?,
            "soon" => later(now + 1, now + HOUR),
            "tonight" => later(tonight.max(now + HOUR), midnight),
            _ => vec![],
        };
        if !cards.is_empty() { out.push(Row { key, title: ROWS.iter().find(|r| r.0 == key).map_or("", |r| r.1), cards }); }
    }
    Ok(out)
}
fn all_groups(db: &Db) -> Result<Vec<(i64, i64, String)>> { db.read(|c| all(c, "SELECT g.id, g.providerId, g.name FROM custom_group g JOIN provider p ON p.id = g.providerId WHERE p.enabled = 1 ORDER BY g.sortOrder, g.name", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))) }
fn sport(db: &Db, active: i64, s: &Settings, playing: &[Game], now: i64) -> Result<Vec<Card>> {
    let cats = visible(db, active)?;
    let names = sport_categories(&cats.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), &s.words("homeSportCats"));
    let ids: Vec<String> = cats.iter().filter(|c| !c.parental_lock && names.contains(&c.name.as_str())).map(|c| c.id.to_string()).collect();
    let l: Vec<i64> = db.read(|c| all(c, &format!("SELECT id FROM channel WHERE categoryId IN ({}) AND hidden = 0 AND mergedInto IS NULL AND parentalLock = 0 ORDER BY coalesce(customNumber, number) IS NULL, coalesce(customNumber, number) LIMIT 300", ids.join(",")), [], |r| r.get(0)))?;
    let mut held = window(db, &l, now, now + 60_000)?;
    let on: Vec<(i64, ProgrammeRow)> = l.into_iter().filter_map(|id| held.remove(&id)?.into_iter().find(|p| p.start <= now && now < p.stop && is_sport_event(p, playing)).map(|p| (id, p))).collect();
    let mut channels: HashMap<i64, ChannelItem> = lists::by_ids(db, active, &on.iter().map(|x| x.0).collect::<Vec<_>>(), s)?.into_iter().map(|c| (c.id, c)).collect();
    let (mut seen, mut out) = (vec![], vec![]);
    for (id, p) in on {
        let Some(c) = channels.remove(&id) else { continue };
        let k = (same_channel(&c), p.title.clone());
        if !seen.contains(&k) && out.len() < 20 { seen.push(k); out.push(Card::Channel(c, Some(p))); }
    }
    Ok(out)
}
/// Saved states go stale: a game is on from its start, unless it is known to be over, for four hours.
pub fn playing(games: Vec<Game>, now: i64) -> Vec<Game> { games.into_iter().filter(|g| g.state != GameState::Post && g.start <= now && now - g.start < 4 * HOUR).collect() }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::test_db, epg::testing::programme, lists::tests::{cat, ch, provider}, sports::{Side, leagues::league}};

    const MIN: i64 = 60_000;
    fn p(title: &str, desc: Option<&str>) -> ProgrammeRow { ProgrammeRow { id: 1, title: title.into(), desc: desc.map(Into::into), start: 0, stop: 1, ..Default::default() } }
    fn ev(title: &str) -> bool { is_sport_event(&p(title, None), &[]) }
    fn game(home: &str, away: &str) -> Game {
        let side = |n: &str| Side { id: n.into(), name: n.into(), short: n.into(), abbr: n.into(), ..Default::default() };
        Game { id: "1".into(), league: league("soccer/eng.2").unwrap(), league_name: "EFL".into(), league_logo: None, start: 0, state: GameState::In, detail: "".into(), home: side(home), away: side(away), race: None, series: None, timed: true }
    }

    #[test] fn the_rows_order() {
        let s = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(row_order(&[]), ["sport", "favourites", "soon", "tonight", "recent", "movies", "series", "catchup"]);
        assert_eq!(row_order(&s(&["recent", "gone", "movies"])), ["recent", "movies", "sport", "favourites", "soon", "tonight", "series", "catchup"]);
        assert_eq!(move_row(&[], "recent", 0), ["recent", "favourites", "soon", "tonight", "sport", "movies", "series", "catchup"]);
        assert_eq!(move_row(&[], "sport", 9), row_order(&[]));
    }
    #[test] fn sport_shows_events_only() {
        for t in ["Live EFL: West Brom v Sheffield United", "LIVE: Test Cricket", "Arsenal vs Spurs", "Live PDC World Darts"] { assert!(ev(t), "{t}"); }
        for t in ["Paper Talk", "NFL Fantasy", "1st Test Day 2: SA v ENG Hlts", "Best of ENG v SA Highlights", "Law & Order: SVU", "Next Game: Arsenal v Spurs @ 20:00", "Sky Sports+ | Up Next Fulham v Everton", "No Live Event"] { assert!(!ev(t), "{t}"); }
        let ev = |t: &str, d: &str| is_sport_event(&p(t, Some(d)), &[]);
        assert!(ev("MNF", "Brentford v Leeds United. Coverage of the Premier League clash from the Gtech Community Stadium."));
        assert!(ev("FNF", "Live coverage of the Premier League match between Fulham and Everton."));
        assert!(!ev("MNF", "Highlights of Brentford v Leeds United.") && !ev("Sky Sports News", "The latest sports news, with live updates throughout the day."));
        assert!(!ev("Sky Sports+", "Next match: Leeds v Hull") && ev("Arsenal v Spurs", "Live. Coming up next: Fulham v Everton."));
    }
    #[test] fn the_event_in_uhd() {
        let rows: Vec<_> = [(1, "UK: Sky Sports Main Event HD"), (2, "UK: TNT Sports Ultimate UHD"), (3, "UK: Sky Sports Main Event UHD"), (4, "UK: Sky Sports Golf UHD"), (5, "UK: Sky Sports Main Event FHD"),
            (6, "UHD EVENT 01: Arsenal v Everton"), (7, "UHD EVENT 02: Leeds v Hull")].map(|(id, n)| PopularRow { id, name: n.into(), country: Some("GB".into()) }).into();
        let find = |card: ProgrammeRow, now: &[(i64, ProgrammeRow)], games: &[Game], id: i64| uhd_events(id, &rows[id as usize - 1].name, &card, &rows, |i| now.iter().find(|x| x.0 == i).map(|x| &x.1), games, &[]);
        let on = [game("Arsenal", "Everton")];
        let live = || p("Live: Arsenal v Everton", None);
        assert_eq!(find(live(), &[(2, p("PL Football", Some("Arsenal vs Everton from the Emirates."))), (4, p("Live Golf", None))], &on, 1), [3, 2, 6]);
        assert_eq!(find(p("Live Darts", None), &[], &[], 1), [3]);
        assert_eq!(find(live(), &[(2, p("LIVE Arsenal v Everton", None))], &[], 1), [3, 2, 6]);
        // A usual title needs the same description.
        assert_eq!(find(p("Live Golf", Some("Day one")), &[(4, p("Live Golf", Some("The Masters")))], &[], 1), [3]);
        assert_eq!(find(p("Live Golf", None), &[(4, p("Live Golf", None))], &[], 1), [3]);
        assert_eq!(find(p("Live Golf", Some("Day one")), &[(4, p("Live Golf", Some("Day one")))], &[], 1), [3, 4]);
        // Never highlights, a goals show or another game.
        assert_eq!(find(live(), &[(2, p("Arsenal v Everton Highlights", None)), (4, p("Goals Show", Some("Arsenal v Everton, Leeds v Hull and Fulham v Stoke")))], &on, 1), [3, 6]);
        assert!(find(live(), &[], &on, 3).is_empty());
    }
    #[test] fn what_starts_soon() {
        let c = |id, n: &str| ChannelItem { id, raw_name: n.into(), ..Default::default() };
        let q = |t: &str, from: i64, long: i64| ProgrammeRow { start: from * MIN, stop: (from + long) * MIN, ..p(t, None) };
        let held = HashMap::from([(1, vec![q("on", 0, 30), q("trailer", 30, 5), q("later", 35, 30), q("last", 65, 30)]), (2, vec![q("first", 20, 30)]), (3, vec![q("too late", 61, 30)])]);
        let l = [c(1, "c1"), c(2, "c2"), c(3, "c3"), c(1, "c1")];
        assert_eq!(starting_in(&held, &l, 10 * MIN, 60 * MIN).iter().map(|x| x.1.title.as_str()).collect::<Vec<_>>(), ["first", "later"]);
        let held = HashMap::from([(1, vec![q("The Polar Express", 20, 30)]), (2, vec![q("The Polar Express (2004)", 20, 30)]), (3, vec![q("The Polar Express", 20, 30)])]);
        assert_eq!(starting_in(&held, &[c(1, "ITV 1 HD"), c(2, "ITV 1 4K"), c(3, "ITV 2")], 10 * MIN, 60 * MIN).iter().map(|x| x.0.id).collect::<Vec<_>>(), [1, 3]);
        let at = |h, d| chrono::Utc.with_ymd_and_hms(2026, 6, d, h, 0, 0).unwrap();
        assert_eq!(evening(at(9, 10)), (at(19, 10).timestamp_millis(), at(0, 11).timestamp_millis()));
    }
    #[test] fn the_sport_categories() {
        let pick = |l: &[&str]| sport_categories(&["UK Sports", "Events", "News"], &l.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert_eq!((pick(&[]), pick(&["Events"]), pick(&["Another playlist's"])), (vec!["UK Sports"], vec!["Events"], vec!["UK Sports"]));
        let (_d, db) = test_db(); let p = provider(&db, "a");
        let (sports, events) = (cat(&db, p, "UK Sports", 1), cat(&db, p, "Events", 2));
        let mut s = Settings::default();
        s.set("homeSportCats", vec!["Theirs".to_string()]);
        let on = toggle_sport(&db, p, events, &s).unwrap();
        assert_eq!(on, ["Theirs", "UK Sports", "Events"]);
        s.set("homeSportCats", on);
        assert!(has_sport(&db, p, events, &s).unwrap());
        assert_eq!(toggle_sport(&db, p, events, &s).unwrap(), ["Theirs"]); // the usual ones again: no pick
        assert_eq!(toggle_sport(&db, p, sports, &s).unwrap(), ["Theirs", "Events"]);
    }
    #[test] fn the_rows_as_they_are_read() {
        let (_d, db) = test_db(); let p = provider(&db, "a");
        let k = cat(&db, p, "UK Sports", 1);
        let (a, b, locked) = (ch(&db, p, k, "One"), ch(&db, p, k, "Two"), ch(&db, p, k, "Three"));
        crate::edit::set_channel_lock(&db, locked, true).unwrap();
        lists::set_favourite(&db, p, Kind::Live, a, true).unwrap();
        lists::watched(&db, p, b).unwrap();
        let now = crate::now_ms();
        let src = crate::epg::testing::source(&db, p, "u", 0, "PLAYLIST");
        for (c, x) in [(a, "a"), (b, "b"), (locked, "c")] { db.tx(|t| crate::db::rows::EpgLinkRow { channel_id: c, source_id: src, xmltv_id: x.into(), ..Default::default() }.insert(t)).unwrap(); }
        for (x, t) in [("a", "Leeds v Hull"), ("b", "News"), ("c", "Stoke v Derby")] { programme(&db, src, x, now - MIN, now + 10 * MIN, t); programme(&db, src, x, now + 10 * MIN, now + 50 * MIN, "After it"); }
        let read = |s: &Settings, left: &[CatchUpLeft]| read(&db, p, s, left, &[], now).unwrap();
        let mut s = Settings::default();
        let names = |l: &[Row]| l.iter().map(|r| format!("{}{}", r.key, r.cards.len())).collect::<Vec<_>>().join(" ");
        let l = read(&s, &[]);
        assert!(names(&l).starts_with("sport1 favourites1 soon2 "), "{}", names(&l)); // the locked channel's match isn't told
        assert!(matches!(&l[0].cards[0], Card::Channel(c, Some(p)) if c.id == a && p.title == "Leeds v Hull"));
        s.set("homeHidden", vec!["sport".to_string(), "soon".into(), "tonight".into()]);
        s.set("homeOrder", vec!["recent".to_string()]);
        assert_eq!(names(&read(&s, &[])), "recent1 favourites1");
        let left = [CatchUpLeft { channel_id: a, title: "x".into(), start: now - HOUR, stop: now, position_ms: 60_000, ..Default::default() }];
        assert_eq!(names(&read(&s, &left)), "recent1 favourites1"); // no catch-up on it
        db.tx(|t| t.execute("UPDATE channel SET archiveDays = 2 WHERE id = ?", [a])).unwrap();
        assert_eq!(names(&read(&s, &left)), "recent1 favourites1 catchup1");
    }
}
