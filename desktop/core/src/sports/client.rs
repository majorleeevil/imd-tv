//! Asks ESPN (and, for what it lacks, TheSportsDB and Jolpica), as rarely as it can: every answer is kept and used again (Espn.kt's EspnClient).
use super::{parse::*, *};
use crate::{Error, Result, http::{Http, Req}, now_ms, settings::write_whole};
use chrono::{Days, Local};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::{HashMap, HashSet, VecDeque}, path::PathBuf, sync::{Arc, Mutex, MutexGuard, atomic::{AtomicUsize, Ordering}}, time::Duration};

const ESPN: &str = "https://site.api.espn.com";
const ESPN_WEB: &str = "https://site.web.api.espn.com";
/// 123 is the key TheSportsDB gives everyone.
const SDB: &str = "https://www.thesportsdb.com/api/v1/json/123";
const HOUR: i64 = 3_600_000;
/// More cards than this either side of the three known ones: not looked for.
const MORE_CARDS: i64 = 4;
/// Answers older than this are thrown away when the app starts.
const KEPT: Duration = Duration::from_secs(14 * 86_400);

/// At most `max` requests a minute, and none before `until`.
pub struct Limit { max: usize, asked: VecDeque<i64>, pub until: i64 }
impl Limit {
    pub fn new(max: usize) -> Self { Self { max, asked: VecDeque::new(), until: 0 } }
    pub fn take(&mut self, now: i64) -> bool {
        while self.asked.front().is_some_and(|t| *t <= now - 60_000) { self.asked.pop_front(); }
        if now < self.until { return false; }
        if self.asked.len() >= self.max { self.until = self.asked[0] + 60_001; return false; }
        self.asked.push_back(now);
        true
    }
    pub fn refused(&mut self, now: i64, seconds: i64) { self.until = self.until.max(now + seconds * 1000); }
}

pub struct Answer { pub status: u16, /** Seconds to leave it alone. */ pub retry: Option<i64>, pub body: String }
type Ask = Box<dyn Fn(&str) -> Result<Answer> + Send + Sync>;

pub struct Espn { ask: Ask, dir: PathBuf, espn: Mutex<Limit>, sdb: Mutex<Limit>, /** Games after midnight, by day and address: when read, and those on the day shown. */ spills: Mutex<HashMap<String, (i64, Vec<Game>)>> }

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl Espn {
    pub fn new(http: Arc<Http>, dir: PathBuf) -> Self {
        Self::with(dir, Box::new(move |url| {
            let r = http.send(url, &Req { strict: true, timeout: Some(Duration::from_secs(20)), ..Default::default() })?;
            Ok(Answer { status: r.status(), retry: r.header("Retry-After").and_then(|s| s.parse().ok()), body: r.text(32 << 20)? })
        }))
    }
    pub fn with(dir: PathBuf, ask: Ask) -> Self {
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() { if f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > KEPT)) { let _ = std::fs::remove_file(f.path()); } }
        // TheSportsDB says 30 a minute; the 12th was refused, then everything for two minutes.
        Self { ask, dir, espn: Mutex::new(Limit::new(usize::MAX)), sdb: Mutex::new(Limit::new(8)), spills: Default::default() }
    }
    /// When the leagues left out by TheSportsDB's limit can be asked for; in the past = none were.
    pub fn limited_until(&self) -> i64 { lock(&self.sdb).until }

    /// The answer, a saved one if it is younger than `max_age`; when asking fails the last good one, stale. `saved`: nothing is asked.
    fn get(&self, url: &str, saved: bool, max_age: i64) -> Result<Fetched<Value>> {
        let file = self.dir.join(Sha256::digest(url).iter().take(12).map(|b| format!("{b:02x}")).collect::<String>());
        let at = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
        let kept = |stale| -> Result<Fetched<Value>> { let at = at.ok_or_else(|| Error::net("Nothing saved"))?; Ok(Fetched { value: serde_json::from_slice(&std::fs::read(&file)?)?, at, stale }) };
        if saved { return kept(true); }
        if at.is_some_and(|t| now_ms() - t < max_age) && let Ok(f) = kept(false) { return Ok(f); }
        match self.fresh(url) {
            Ok((value, body)) => { let _ = std::fs::create_dir_all(&self.dir); let _ = write_whole(&file, body.as_bytes()); Ok(Fetched { value, at: now_ms(), stale: false }) }
            Err(e) => kept(true).map_err(|_| e),
        }
    }
    fn fresh(&self, url: &str) -> Result<(Value, String)> {
        let sdb = url.starts_with(SDB);
        let limit = if sdb { Some(&self.sdb) } else if url.contains(".espn.com/") { Some(&self.espn) } else { None };
        if limit.is_some_and(|l| !lock(l).take(now_ms())) { return Err(Error::net("Asked too often")); }
        let mut a = (self.ask)(url)?;
        // One of ESPN's hosts refuses VPN addresses; the other gives the same answers.
        if a.status == 403 && let Some(other) = url.strip_prefix(ESPN_WEB).map(|p| format!("{ESPN}{p}")).or_else(|| url.strip_prefix(ESPN).map(|p| format!("{ESPN_WEB}{p}"))) { a = (self.ask)(&other)?; }
        if (a.status == 429 || a.status == 403 && !sdb) && let Some(l) = limit { lock(l).refused(now_ms(), a.retry.map_or(120, |s| s.clamp(1, 600))); }
        if !(200..300).contains(&a.status) { return Err(Error::Http(a.status)); }
        Ok((serde_json::from_str(&a.body)?, a.body))
    }

    /// One day's games; a league that fails and has nothing saved is left out. None = all of them. `saved`: only what is here,
    /// to show at once. `quiet`: leagues with nothing on now, asked again only once their answer is ten minutes old.
    pub fn day(&self, leagues: &[&'static League], day: NaiveDate, saved: bool, quiet: &HashSet<String>) -> Option<Fetched<Vec<Game>>> {
        // All sports are over 50 leagues: a few at a time.
        let (next, out) = (AtomicUsize::new(0), Mutex::new(vec![]));
        std::thread::scope(|s| for _ in 0..leagues.len().min(6) { s.spawn(|| while let Some(l) = { let i = next.fetch_add(1, Ordering::Relaxed); leagues.get(i).map(|l| (i, *l)) } {
            match self.league_day(l.1, day, saved, quiet.contains(&l.1.id())) { Ok(f) => lock(&out).push((l.0, f)), Err(e) => if !saved { log::info!("{}: {e}", l.1.name) } }
        }); });
        let mut parts = out.into_inner().unwrap_or_else(|e| e.into_inner());
        parts.sort_by_key(|p| p.0);
        let (at, stale) = (parts.iter().map(|p| p.1.at).min()?, parts.iter().any(|p| p.1.stale));
        Some(Fetched { value: parts.into_iter().flat_map(|p| p.1.value).collect(), at, stale })
    }

    fn league_day(&self, l: &'static League, day: NaiveDate, saved: bool, quiet: bool) -> Result<Fetched<Vec<Game>>> {
        let today = Local::now().date_naive();
        let old = day < today - Days::new(1);
        // Results from before yesterday don't change. A golf tournament runs for days; a tennis Grand Slam comes whole, 1.7 MB.
        let past = if old { i64::MAX } else { 0 };
        let age = if quiet { 10 * 60_000 } else { match l.sport { Sport::Golf => 0, Sport::Tennis => past.max(120_000), _ => past } };
        let board = |d: NaiveDate| format!("{ESPN_WEB}/apis/site/v2/sports/{}/{}/scoreboard?dates={}{}", l.sport.path(), l.slug, d.format("%Y%m%d"), l.query);
        if l.sport == Sport::Cricket {
            if day <= today { let f = self.get(&format!("{ESPN_WEB}/apis/personalized/v2/scoreboard/header?sport=cricket&region=gb"), saved, age)?; return Ok(f.map(|v| { let mut g = cricket(&v, l); g.retain(|g| cricket_on(g, day, today, &Local)); g })); }
            // Days ahead: the panel of every series. Its days are each ground's own, so the ones either side too.
            let fs: Vec<Fetched<Value>> = [day - Days::new(1), day, day + Days::new(1)].iter().filter_map(|d| self.get(&format!("{ESPN_WEB}/apis/site/v2/sports/cricket/scorepanel?dates={}", d.format("%Y%m%d")), saved, 30 * 60_000).ok()).collect();
            let at = fs.iter().map(|f| f.at).min().ok_or_else(|| Error::net("No answer"))?;
            return Ok(Fetched { at, stale: fs.iter().any(|f| f.stale), value: distinct(fs.iter().flat_map(|f| cricket_panel(&f.value, l)).filter(|g| here(g.start) == day).collect()) });
        }
        if l.sdb() { return self.sdb_day(l, day, today, saved); }
        let f = self.get(&board(day), saved, age)?;
        // The weekend comes whole: the sessions of this day are kept.
        if l.sport == Sport::F1 { return Ok(f.map(|v| { let mut g = racing(&v, l); g.retain(|g| here(g.start) == day); g })); }
        let games = |v: &Value| match l.sport { Sport::Golf | Sport::Nascar => golf(v, l), Sport::Mma => fights(v, l), Sport::Tennis => tennis(v, l, day, &Local), _ => scoreboard(v, l) };
        let mut all = games(&f.value);
        if !old && starts_the_day_before(l, Local::now().offset().local_minus_utc() / 3600) { all.extend(self.spill(&board(day - Days::new(1)), day, saved, &games)); }
        Ok(Fetched { value: distinct(all), at: f.at, stale: f.stale })
    }
    /// The games after midnight here, from ESPN's answer for the day before. A busy day's isn't read again every minute.
    fn spill(&self, url: &str, day: NaiveDate, saved: bool, games: &dyn Fn(&Value) -> Vec<Game>) -> Vec<Game> {
        let (key, now) = (format!("{day} {url}"), now_ms());
        if let Some((read, l)) = lock(&self.spills).get(&key) && now - read < spill_max_age(l, now) { return l.clone(); }
        let read = |only_saved| self.get(url, only_saved, 0).ok().map(|f| f.map(|v| { let mut g = games(&v); g.retain(|g| here(g.start) == day); g }));
        let f = read(true).filter(|f| saved || now - f.at < spill_max_age(&f.value, now)).or_else(|| if saved { None } else { read(false) });
        f.map_or(vec![], |f| { lock(&self.spills).insert(key, (f.at, f.value.clone())); f.value })
    }
    /// TheSportsDB's day in as few requests as it can.
    fn sdb_day(&self, l: &'static League, day: NaiveDate, today: NaiveDate, saved: bool) -> Result<Fetched<Vec<Game>>> {
        let url = format!("{SDB}/eventsday.php?d={day}&l={}", l.slug);
        let had = self.get(&url, true, 0).ok().map(|f| sports_db(&f.value, l, now_ms()));
        // One answer says which of the days ahead have nothing.
        if !saved && day > today && had.as_ref().is_none_or(Vec::is_empty) && let Ok(n) = self.get(&format!("{SDB}/eventsnextleague.php?id={}", l.slug), false, 12 * HOUR) && !n.stale && !sdb_may_play(&n.value, day) { return Ok(n.map(|_| vec![])); }
        let age = sdb_max_age(had.as_deref(), day, today);
        let f = self.get(&url, saved, age)?;
        let round = |r: &str, y: &str| -> Vec<Value> { self.get(&format!("{SDB}/eventsround.php?id={}&r={r}&s={y}", l.slug), saved, age).map_or(vec![], |f| list(&f.value["events"]).iter().filter(|e| e["dateEvent"] == day.to_string()).cloned().collect()) };
        let full = sdb_rounds(&f.value);
        let mut events = list(&f.value["events"]).to_vec();
        if full.len() < SDB_CAP { for (r, y) in &full { events.extend(round(r, y)); } } else {
            // Every event is a round of its own (boxing's cards, in number order): the numbers between, then outwards until one is another day's.
            let known: Vec<i64> = full.iter().filter_map(|r| r.0.parse().ok()).collect();
            if let (Some(&a), Some(&b)) = (known.iter().min(), known.iter().max()) {
                for n in (a..=b).filter(|n| !known.contains(n)).take(MORE_CARDS as usize) { events.extend(round(&n.to_string(), &full[0].1)); }
                for (from, by) in [(b, 1), (a, -1)] { for i in 1..=MORE_CARDS { let n = from + i * by; let l = if n > 0 { round(&n.to_string(), &full[0].1) } else { vec![] }; if l.is_empty() { break; } events.extend(l); } }
            }
        }
        Ok(Fetched { value: distinct(sports_db(&json!({ "events": events }), l, now_ms())), at: f.at, stale: f.stale })
    }

    /// Each team's last five in the league itself this season, oldest first ("WDLWW"), a month at a time until every team has five.
    /// ESPN's own form counts every competition.
    pub fn last_five(&self, l: &'static League, teams: &[String]) -> HashMap<String, String> {
        use chrono::Datelike;
        let first = Local::now().date_naive().with_day0(0).unwrap_or_default();
        let mut all: Vec<LeagueResult> = vec![];
        let mut out: HashMap<String, String> = HashMap::new();
        for back in 0..5 {
            // An earlier month's answer may have been saved before that month was over, so it isn't kept for good.
            let url = format!("{ESPN_WEB}/apis/site/v2/sports/{}/{}/scoreboard?dates={}", l.sport.path(), l.slug, (first - chrono::Months::new(back)).format("%Y%m"));
            if let Ok(f) = self.get(&url, false, if back == 0 { 0 } else { 12 * HOUR }) { all.extend(league_results(&f.value)); }
            all.sort_by_key(|r| std::cmp::Reverse(r.start));
            let season = all.first().and_then(|r| r.season.clone());
            out.clear();
            for r in all.iter().filter(|r| r.season == season) { let t = out.entry(r.team.clone()).or_default(); if t.len() < 5 { t.insert(0, r.result); } }
            if teams.iter().all(|t| out.get(t).is_some_and(|f| f.len() >= 5)) || all.iter().any(|r| r.season != season) { break; }
        }
        out
    }

    /// Races, golf, tennis, fights and TheSportsDB have no page of their own at ESPN: they come back with their day.
    pub fn game(&self, g: &Game) -> Result<Fetched<Match>> {
        if g.race.is_none() && !matches!(g.league.sport, Sport::Mma | Sport::Tennis) && !g.league.sdb() {
            return Ok(self.get(&format!("{ESPN_WEB}/apis/site/v2/sports/{}/{}/summary?event={}", g.league.sport.path(), g.series.as_deref().unwrap_or(g.league.slug), g.id), false, 0)?.map(|v| summary(&v, g.league)));
        }
        let f = self.league_day(g.league, here(g.start), false, false)?;
        let it = f.value.iter().find(|x| x.id == g.id).cloned().ok_or_else(|| Error::data("The game isn't listed any more"))?;
        Ok(f.map(|_| Match { game: Some(it), ..Default::default() }))
    }
    pub fn standings(&self, l: &'static League) -> Result<Fetched<Vec<Table>>> { Ok(self.get(&format!("{ESPN_WEB}/apis/v2/sports/{}/{}/standings", l.sport.path(), l.slug), false, 15 * 60_000)?.map(|v| parse::standings(&v))) }
    pub fn teams(&self, l: &'static League) -> Result<Vec<Side>> {
        // ESPN has no list for cricket: the Test nations, by the ids its scoreboards use.
        const NATIONS: &[(&str, &str)] = &[("1", "England"), ("2", "Australia"), ("3", "South Africa"), ("4", "West Indies"), ("5", "New Zealand"), ("6", "India"), ("7", "Pakistan"), ("8", "Sri Lanka"), ("9", "Zimbabwe"), ("25", "Bangladesh"), ("29", "Ireland"), ("40", "Afghanistan")];
        if l.sport == Sport::Cricket { return Ok(NATIONS.iter().map(|(id, n)| Side { id: (*id).into(), name: (*n).into(), short: (*n).into(), abbr: (*n).into(), logo: Some(format!("https://a.espncdn.com/i/teamlogos/cricket/500/{id}.png")), ..Default::default() }).collect()); }
        if !l.has_teams() { return Ok(vec![]); }
        Ok(parse::teams(&self.get(&format!("{ESPN_WEB}/apis/site/v2/sports/{}/{}/teams?limit=1000", l.sport.path(), l.slug), false, 24 * HOUR)?.value))
    }
    /// F1 drivers' teams, from Jolpica.
    pub fn driver_teams(&self) -> Result<Vec<DriverTeam>> { Ok(parse::driver_teams(&self.get("https://api.jolpi.ca/ergast/f1/current/driverStandings.json", false, 12 * HOUR)?.value)) }
}

impl<T> Fetched<T> { fn map<U>(self, f: impl FnOnce(T) -> U) -> Fetched<U> { Fetched { value: f(self.value), at: self.at, stale: self.stale } } }
fn distinct(l: Vec<Game>) -> Vec<Game> { let mut seen = HashSet::new(); l.into_iter().filter(|g| seen.insert(g.id.clone())).collect() }
