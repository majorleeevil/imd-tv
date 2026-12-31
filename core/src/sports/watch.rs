//! Which of the user's channels show a game (SportsViewModel's whereToWatch), and what they changed about it (GameChannels.kt).
use super::{names::*, *};
use crate::{Result, db::{Db, all}, lists::{self, ChannelItem}, names::{countries::{detect_country, language_of, matches_language}, display_name::is_header_channel, logo_key::logo_key}, search, settings::Settings};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// A channel, and when what it shows of the game starts and stops.
#[derive(Clone, Debug, PartialEq)]
pub struct OnTv { pub channel: ChannelItem, pub start: i64, pub stop: i64 }
impl OnTv { pub fn live_at(&self, t: i64) -> bool { self.start <= t && t < self.stop } }

const THREE_HOURS: i64 = 3 * 3_600_000;

/// How `text` names the game: 0 = this game, 1 = perhaps.
fn strength<'a>(g: &'a Game) -> Box<dyn Fn(&str) -> Option<i32> + 'a> {
    match &g.race {
        Some(_) if g.league.sdb() => Box::new(|t| sdb_match(t, g)),
        Some(r) => match g.league.sport { Sport::Nascar => Box::new(|t| nascar_match(t, r)), Sport::Golf => Box::new(|t| golf_match(t, r)), _ => Box::new(|t| race_match(t, r)) },
        None if g.league.sport == Sport::Tennis => Box::new(|t| tennis_match(t, g)),
        None => Box::new(matcher(&g.home, &g.away)),
    }
}

/// Sound only, and its commentary runs ahead of every picture.
fn is_radio(name: &str) -> bool { static R: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\bradio\b|\btalk\s?sport\b").unwrap()); R.is_match(name) }
/// Renamed by the provider as over: "ENDED | Australia - New Zealand".
fn is_over(name: &str) -> bool { static R: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\W*(ended|end)\b").unwrap()); R.is_match(name) }

/// Every channel of the playlist showing the game at its start, or now, best first: TV before radio; the game named as the only
/// fixture; on now; the user's country, then language; then the earliest. None an hour after the game.
pub fn where_to_watch(db: &Db, playlist: i64, g: &Game, s: &Settings, country: Option<&str>, language: &str, now: i64) -> Result<Vec<OnTv>> {
    if g.state == GameState::Post && now > usual_end(g) + 3_600_000 { return Ok(vec![]); }
    let edit = edits(db)?.remove(&g.id).unwrap_or_default();
    let found = found(db, playlist, g, s, country, language, now)?;
    let own = lists::by_ids(db, playlist, &edit.added, s)?;
    Ok(own.into_iter().map(|channel| OnTv { channel, start: g.start, stop: g.start + THREE_HOURS })
        .chain(found.into_iter().filter(|o| !edit.added.contains(&o.channel.id) && !edit.removed.contains(&o.channel.id))).collect())
}

fn found(db: &Db, playlist: i64, g: &Game, s: &Settings, country: Option<&str>, language: &str, now: i64) -> Result<Vec<OnTv>> {
    let how = strength(g);
    // The description starts a sentence.
    let of = |title: &str, desc: &str| how(&format!("{title}. {desc}"));
    let mut hits: Vec<(i64, i32, i64, i64)> = vec![];
    let mut names: Vec<String> = vec![];
    for h in search::on_at(db, playlist, now.max(g.start), s, |t, d| of(t, d).is_some())? {
        let Some(m) = of(&h.title, h.desc.as_deref().unwrap_or("")) else { continue };
        let new = (h.channel.id, m, h.start, h.stop);
        match hits.iter().position(|x| x.0 == new.0) { Some(i) => if m < hits[i].1 { hits[i] = new; }, None => { hits.push(new); names.push(h.channel.raw_name); } }
    }
    let channels: Vec<(i64, String, Option<String>)> = db.read(|c| all(c, "SELECT x.id, x.name, c.name FROM channel x LEFT JOIN category c ON c.id = x.categoryId WHERE x.providerId = ? AND x.hidden = 0 AND x.mergedInto IS NULL AND coalesce(c.hidden, 0) = 0", [playlist], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))))?;
    // The same channel in other categories ("TNT Sports 1" as HD, RAW, VIP): often only one copy carries the guide. Not another
    // country's of that name; "VIP:" names none.
    let named: Vec<_> = hits.iter().zip(&names).filter_map(|(h, n)| Some((logo_key(n, true)?.key, detect_country(n), *h))).collect();
    let firsts: Vec<&str> = named.iter().map(|n| n.0.split('-').next().unwrap_or("")).collect();
    for (id, name, _) in &channels {
        if hits.iter().any(|h| h.0 == *id) || is_header_channel(name) { continue; }
        // The key costs far more than this look for its first word.
        if name.is_ascii() && { let low = name.to_ascii_lowercase(); !firsts.iter().any(|f| low.contains(f)) } { continue; }
        let Some(k) = logo_key(name, true) else { continue };
        if let Some((_, _, h)) = named.iter().find(|n| n.0 == k.key && match (&n.1, detect_country(name)) { (Some(a), Some(b)) => *a == b, _ => true }) { hits.push((*id, h.1, h.2, h.3)); }
    }
    // Event channels with no guide, named for the game ("EPL 03: Wolves v Leeds"): on from the start for three hours.
    for (id, name, _) in &channels {
        if hits.iter().any(|h| h.0 == *id) || is_header_channel(name) || is_over(name) { continue; }
        if let Some(m) = how(name) { hits.push((*id, m, g.start, g.start + THREE_HOURS)); }
    }
    let about: HashMap<i64, (Option<String>, Option<String>, bool)> = channels.iter().filter(|c| hits.iter().any(|h| h.0 == c.0)).map(|(id, n, cat)| (*id, (detect_country(n), cat.as_deref().and_then(detect_country), is_radio(n)))).collect();
    // "Match TV language": a channel named for another language stays out.
    hits.retain(|h| about.get(&h.0).is_some_and(|a| !s.match_tv_language || matches_language(a.0.as_deref(), language)));
    hits.sort_by_key(|h| {
        let a = &about[&h.0];
        let c = a.0.as_deref().or(a.1.as_deref());
        (a.2, h.1, h.2 > now, if c.is_some() && c == country { 0 } else if language_of(c) == language { 1 } else { 2 }, h.2)
    });
    let ids: Vec<i64> = hits.iter().map(|h| h.0).collect();
    let mut items: HashMap<i64, ChannelItem> = lists::by_ids(db, playlist, &ids, s)?.into_iter().map(|c| (c.id, c)).collect();
    Ok(hits.into_iter().filter_map(|h| Some(OnTv { channel: items.remove(&h.0)?, start: h.2, stop: h.3 })).collect())
}

/// The user's own channels for a game, and those they took off.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Edit { start: i64, added: Vec<i64>, removed: Vec<i64> }
const KEY: &str = "game_channels";
fn edits(db: &Db) -> Result<HashMap<String, Edit>> { Ok(db.state(KEY)?.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()) }

/// Puts a channel on the game's list, or takes it off. Kept until a week after the game.
pub fn toggle(db: &Db, playlist: i64, g: &Game, channel: i64, s: &Settings, country: Option<&str>, language: &str, now: i64) -> Result<()> {
    let shown = where_to_watch(db, playlist, g, s, country, language, now)?.iter().any(|o| o.channel.id == channel);
    let known = found(db, playlist, g, s, country, language, now)?.iter().any(|o| o.channel.id == channel);
    let mut all = edits(db)?;
    all.retain(|_, e| e.start > now - 7 * 86_400_000);
    let e = all.entry(g.id.clone()).or_default();
    e.start = g.start;
    e.added.retain(|c| *c != channel);
    e.removed.retain(|c| *c != channel);
    if shown && known { e.removed.push(channel); } else if !shown && !known { e.added.push(channel); }
    db.set_state(KEY, Some(&serde_json::to_string(&all)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::{rows::*, test_db}, lists::tests::*, model::*};

    const H: i64 = 3_600_000;
    fn game() -> Game {
        let t = |id: &str, name: &str, short: &str| Side { id: id.into(), name: name.into(), short: short.into(), ..Default::default() };
        Game { id: "g".into(), league: league("soccer/eng.1").unwrap(), league_name: "Premier League".into(), league_logo: None, start: 1000 * H, state: GameState::Pre, detail: String::new(), home: t("1", "Wolverhampton Wanderers", "Wolves"), away: t("2", "Leeds United", "Leeds"), race: None, series: None, timed: true }
    }
    struct Set { _d: crate::db::tempfile_dir::Dir, db: Db, p: i64, src: i64 }
    fn set() -> Set {
        let (d, db) = test_db();
        let p = provider(&db, "p");
        let src = db.tx(|c| EpgSourceRow { provider_id: p, url: "u".into(), ..Default::default() }.insert(c)).unwrap();
        Set { _d: d, db, p, src }
    }
    impl Set {
        fn on(&self, channel: i64, title: &str, desc: &str, start: i64) {
            let x = format!("x{channel}");
            self.db.tx(|c| { c.execute("INSERT INTO epg_link (channelId, sourceId, xmltvId, manual) VALUES (?, ?, ?, 0)", rusqlite::params![channel, self.src, x])?;
                ProgrammeRow { source_id: self.src, epg_channel_key: format!("{}|{x}", self.src), start, stop: start + 2 * H, title: title.into(), desc: Some(desc.into()), ..Default::default() }.insert(c) }).unwrap();
        }
        fn found(&self, s: &Settings, now: i64) -> Vec<String> { where_to_watch(&self.db, self.p, &game(), s, Some("GB"), "English", now).unwrap().into_iter().map(|o| o.channel.raw_name).collect() }
    }

    #[test] fn best_channel_first() {
        let t = set();
        let (uk, au, off) = (cat(&t.db, t.p, "UK| SPORT", 1), cat(&t.db, t.p, "AU| SPORT", 2), cat_of(&t.db, t.p, Kind::Live, "gone", 3, true));
        let start = 1000 * H;
        let radio = ch(&t.db, t.p, uk, "BBC Radio Leeds"); t.on(radio, "Wolves v Leeds", "", start);
        let goals = ch(&t.db, t.p, uk, "UK: Goals Show"); t.on(goals, "Goals", "Wolves v Leeds, Arsenal v Everton", start);
        let kayo = ch(&t.db, t.p, au, "AU: Optus 1"); t.on(kayo, "Wolves v Leeds", "", start);
        let sky = ch(&t.db, t.p, uk, "UK: Sky Sports Main Event HD"); t.on(sky, "Live Premier League", "Wolves v Leeds United from Molineux.", start + 5 * 60_000);
        ch(&t.db, t.p, uk, "VIP: Sky Sports Main Event 4K"); // the same channel, without a guide
        ch(&t.db, t.p, au, "DE: Sky Sports Main Event"); // another country's
        ch(&t.db, t.p, uk, "EPL 03: Wolves v Leeds");
        ch(&t.db, t.p, uk, "ENDED | Wolves v Leeds");
        let gone = ch(&t.db, t.p, off, "Hidden"); t.on(gone, "Wolves v Leeds", "", start);
        let later = ch(&t.db, t.p, uk, "Later"); t.on(later, "Wolves v Leeds", "", start + 3 * H);
        let s = Settings::default();
        assert_eq!(t.found(&s, start + 6 * 60_000), ["EPL 03: Wolves v Leeds", "UK: Sky Sports Main Event HD", "VIP: Sky Sports Main Event 4K", "AU: Optus 1", "UK: Goals Show", "BBC Radio Leeds"]);
    }
    #[test] fn other_languages_stay_out_when_asked_and_nothing_shows_long_after() {
        let t = set();
        let c = cat(&t.db, t.p, "x", 1);
        for n in ["PL| Canal: Wolves v Leeds", "UK: Wolves v Leeds"] { ch(&t.db, t.p, c, n); }
        assert_eq!(t.found(&Settings::default(), 1000 * H).len(), 2);
        assert_eq!(t.found(&Settings { match_tv_language: true, ..Default::default() }, 1000 * H), ["UK: Wolves v Leeds"]);
        let over = Game { state: GameState::Post, ..game() };
        let on = |now| where_to_watch(&t.db, t.p, &over, &Settings::default(), None, "English", now).unwrap().len();
        assert_eq!((on(usual_end(&over) + H / 2), on(usual_end(&over) + 2 * H)), (2, 0));
    }
    #[test] fn the_user_changes_a_games_channels() {
        let t = set();
        let c = cat(&t.db, t.p, "x", 1);
        ch(&t.db, t.p, c, "Wolves v Leeds 1"); let two = ch(&t.db, t.p, c, "Wolves v Leeds 2"); let other = ch(&t.db, t.p, c, "ITV");
        let (s, now) = (Settings::default(), 1000 * H);
        let flip = |id, now| toggle(&t.db, t.p, &game(), id, &s, None, "English", now).unwrap();
        flip(two, now); flip(other, now);
        assert_eq!(t.found(&s, now), ["ITV", "Wolves v Leeds 1"], "their own first");
        flip(two, now); flip(other, now);
        assert_eq!(t.found(&s, now), ["Wolves v Leeds 1", "Wolves v Leeds 2"]);
        flip(two, now);
        toggle(&t.db, t.p, &Game { id: "later".into(), start: now + 9 * 24 * H, ..game() }, other, &s, None, "English", now + 8 * 24 * H).unwrap();
        assert_eq!(edits(&t.db).unwrap().into_keys().collect::<Vec<_>>(), ["later"], "a week after the game it goes");
    }
}
