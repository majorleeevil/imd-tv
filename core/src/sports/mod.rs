//! SportsHub's games, results and tables, and which channels show them (1.5's data/sports).
pub mod client;
pub mod leagues;
pub mod names;
pub mod parse;
#[cfg(test)]
mod tests;
pub mod watch;

pub use leagues::{LEAGUES, League, Region, Sport, league};
use chrono::{NaiveDate, TimeZone};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GameState { #[default] Pre, In, Post }

/// A team, player or fighter. Colours are ESPN's home and away ones.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Side { pub id: String, pub name: String, pub short: String, pub abbr: String, pub logo: Option<String>, pub score: Option<String>, pub color: Option<u32>, pub alt_color: Option<u32> }
impl Side {
    /// Cricket's score carries its overs ("78 (23.2/50 ov, target 224)"), which fit only small print.
    pub fn short_score(&self) -> &str { let s = self.score.as_deref().unwrap_or(""); s.split_once(" (").map_or(s, |x| x.0) }
    pub fn overs(&self) -> &str { self.score.as_deref().and_then(|s| s.split_once(" (")).map_or("", |x| x.1.strip_suffix(')').unwrap_or(x.1)) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub id: String,
    pub league: &'static League,
    pub league_name: String,
    pub league_logo: Option<String>,
    pub start: i64,
    pub state: GameState,
    /// "FT", "63'", "Q3 4:12"; before the start the local time is shown instead.
    pub detail: String,
    pub home: Side,
    pub away: Side,
    /// A session or tournament: both sides are then the event itself.
    pub race: Option<Race>,
    /// Cricket: the series its match page is asked for by.
    pub series: Option<String>,
    /// False: the day is known, the time isn't.
    pub timed: bool,
}
impl Game {
    /// Whether this team ("soccer:362") plays. Every F1 team is in every session.
    pub fn has(&self, team: &str) -> bool {
        let Some(id) = team.strip_prefix(self.league.sport.key()).and_then(|t| t.strip_prefix(':')) else { return false };
        self.race.is_some() || id == self.home.id || id == self.away.id
    }
    pub fn follows(&self, teams: &[String]) -> bool { teams.iter().any(|t| self.has(team_of(t))) }
    /// No scores, results or finishing order; a finished game only says it's over.
    pub fn spoiler_free(&self) -> Game {
        let mut g = self.clone();
        (g.home.score, g.away.score) = (None, None);
        g.detail = match g.state { GameState::Post => "FT".into(), GameState::In if g.race.is_none() && !g.detail.chars().any(char::is_lowercase) => g.detail, _ => String::new() };
        if let Some(r) = &mut g.race { r.order.clear(); for m in &mut r.matches { *m = parse::without_frames(m); } }
        g
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Session { Fp1, Fp2, Fp3, SprintQualifying, Sprint, Qualifying, Race }
impl Session {
    pub fn name(self) -> &'static str { match self { Self::Fp1 => "Practice 1", Self::Fp2 => "Practice 2", Self::Fp3 => "Practice 3", Self::SprintQualifying => "Sprint Qualifying", Self::Sprint => "Sprint", Self::Qualifying => "Qualifying", Self::Race => "Race" } }
}
/// One session of a race weekend, or a golf tournament (`note` is then its round), or a day of snooker (its `matches`).
/// `place`: the words a guide may name it by. `order`: the drivers as they finished or are running.
#[derive(Clone, Debug, PartialEq)]
pub struct Race { pub gp: String, pub session: Session, pub place: BTreeSet<String>, pub order: Vec<Driver>, pub note: Option<String>, pub matches: Vec<String> }
impl Race { pub fn session_name(&self) -> &str { self.note.as_deref().unwrap_or(self.session.name()) } }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Driver { pub id: String, pub name: String, pub short: String, pub flag: Option<String>, /** Golf's, to par. */ pub score: Option<String> }
/// An F1 driver's team and number: ESPN has no teams for drivers.
#[derive(Clone, Debug, PartialEq)]
pub struct DriverTeam { pub name: String, pub number: Option<String>, pub team: String }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player { pub jersey: String, pub name: String, pub position: String, pub starter: bool, pub place: i32, pub subbed_in: bool, pub subbed_out: bool }
#[derive(Clone, Debug, PartialEq)]
pub struct FormGame { pub result: String, pub score: String, pub opponent: String, pub at_vs: String }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TeamSheet { pub side: Side, pub formation: Option<String>, pub starters: Vec<Player>, pub subs: Vec<Player>, pub form: Vec<FormGame> }
#[derive(Clone, Debug, PartialEq)]
pub struct Stat { pub label: String, pub home: String, pub away: String }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind { KickOff, HalfTime, SecondHalf, FullTime, Goal, Yellow, Red, Sub }
/// `who`: the scorer or booked player, or in and out for a substitution.
#[derive(Clone, Debug, PartialEq)]
pub struct Event { pub kind: EventKind, pub minute: String, pub team: Option<String>, pub who: Vec<String> }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Match { pub game: Option<Game>, pub teams: Vec<TeamSheet>, pub stats: Vec<Stat>, pub events: Vec<Event> }
impl Match {
    pub fn spoiler_free(&self) -> Match {
        Match { game: self.game.as_ref().map(Game::spoiler_free), stats: vec![], events: vec![], teams: self.teams.iter().map(|t| TeamSheet { side: Side { score: None, ..t.side.clone() }, form: vec![], ..t.clone() }).collect() }
    }
}

/// `stats`: ESPN's figures by name; `zone`: its colour for the place (a European place, relegation).
#[derive(Clone, Debug, PartialEq)]
pub struct TableRow { pub rank: i32, pub team: Side, pub stats: HashMap<String, String>, pub zone: Option<u32> }
/// `heads`: ESPN's short heading for each figure.
#[derive(Clone, Debug, PartialEq)]
pub struct Table { pub name: String, pub rows: Vec<TableRow>, pub heads: HashMap<String, String> }
/// A table's columns, by ESPN's names, as each sport's fans know them.
pub fn columns(s: Sport) -> &'static [&'static str] {
    use Sport::*;
    match s {
        Football => &["gamesPlayed", "wins", "ties", "losses", "pointsFor", "pointsAgainst", "pointDifferential", "points"],
        AmericanFootball => &["wins", "losses", "ties", "winPercent", "pointsFor", "pointsAgainst", "differential"],
        Basketball | Baseball => &["wins", "losses", "winPercent", "gamesBehind", "streak"],
        Hockey => &["gamesPlayed", "wins", "losses", "otLosses", "pointsFor", "pointsAgainst", "points"],
        Rugby => &["gamesPlayed", "gamesWon", "gamesDrawn", "gamesLost", "pointsFor", "pointsAgainst", "pointsDifference", "bonusPoints", "points"],
        RugbyLeague => &["gamesPlayed", "gamesWon", "gamesDrawn", "gamesLost", "pointsFor", "pointsAgainst", "pointsDifference", "points"],
        AussieRules => &["gamesPlayed", "wins", "losses", "ties", "pointsFor", "pointsAgainst", "percentage", "points"],
        F1 => &["championshipPts"],
        _ => &[],
    }
}

/// An answer, fresh or saved. `stale`: the network failed and this is the last good one, from `at`.
#[derive(Clone, Debug)]
pub struct Fetched<T> { pub value: T, pub at: i64, pub stale: bool }

// --- Favourites: a team is kept as "soccer:362:Aston Villa" (ESPN's ids are per sport). ---

pub fn team_key(s: Sport, id: &str) -> String { format!("{}:{id}", s.key()) }
pub fn favourite_key(s: Sport, id: &str, name: &str) -> String { format!("{}:{id}:{name}", s.key()) }
pub fn favourite_name(fav: &str) -> &str { fav.splitn(3, ':').nth(2).unwrap_or("") }
/// "soccer:362:Aston Villa" → "soccer:362"
pub fn team_of(fav: &str) -> &str { fav.match_indices(':').nth(1).map_or(fav, |(i, _)| &fav[..i]) }

fn live_order(g: &Game) -> u8 { match g.state { GameState::In => 0, GameState::Pre => 1, GameState::Post => 2 } }
/// Games of a favourite team first, then the followed competitions'; live before upcoming before finished.
/// `results` false: a favourite team's finished game doesn't count.
pub fn followed(games: &[Game], teams: &[String], leagues: &[String], results: bool) -> Vec<Game> {
    let mut out: Vec<(bool, &Game)> = games.iter().map(|g| (g.follows(teams), g)).filter(|(f, g)| *f && (results || g.state != GameState::Post) || leagues.contains(&g.league.id())).collect();
    out.sort_by_key(|(f, g)| (!f, live_order(g), g.start));
    out.into_iter().map(|x| x.1.clone()).collect()
}
/// A competition's row: live games, then those to come, then the finished.
pub fn live_first(mut games: Vec<Game>) -> Vec<Game> { games.sort_by_key(|g| (live_order(g), g.start)); games }

pub fn local_day<Z: TimeZone>(at: i64, zone: &Z) -> NaiveDate { zone.timestamp_millis_opt(at).single().map(|t| t.date_naive()).unwrap_or_default() }
/// Those that started the day before `today` and are still being played.
pub fn on_since_yesterday<'a, Z: TimeZone>(games: &'a [Game], today: NaiveDate, zone: &Z) -> Vec<&'a Game> { games.iter().filter(|g| g.state == GameState::In && Some(local_day(g.start, zone)) == today.pred_opt()).collect() }

/// When a game most likely ends: its start and the sport's usual length with breaks.
// shortcut: ESPN gives no end; a long game (extra time, rain) loses its channels early. Note when "post" is first seen if that matters.
pub fn usual_end(g: &Game) -> i64 {
    use Sport::*;
    let s = g.league.sport;
    let minutes = match g.race.as_ref().map(|r| r.session).filter(|_| !matches!(s, Darts | Snooker)) {
        Some(Session::Race) => 120, Some(Session::Sprint) => 45, Some(_) => 60,
        None => match s {
            Football => 115, Rugby | Handball | Gaelic => 100, AmericanFootball => 195, Basketball | Hockey | AussieRules | Tennis | Lacrosse => 150, Cricket => 480, F1 | Motorsport => 120, Golf | Snooker => 600, Baseball => 190,
            RugbyLeague => 105, Mma => 30, Nascar | Boxing | Darts => 240, Wrestling => 180,
        },
    };
    g.start + minutes * 60_000
}

/// When lineups come out: 75 minutes before kick-off in UEFA's competitions, 60 elsewhere.
pub fn lineups_at(g: &Game) -> i64 { g.start - if g.league.slug.starts_with("uefa.") { 75 } else { 60 } * 60_000 }
/// Only ESPN's football has them.
pub fn has_lineups(g: &Game) -> bool { g.league.sport == Sport::Football && !g.league.sdb() }
/// Reminders come this long before the start.
pub const REMIND_BEFORE: i64 = 5 * 60_000;
/// Still to start, at a known time, a followed team playing. Not race weekends: every session would remind.
pub fn remindable(g: &Game, teams: &[String]) -> bool { g.state == GameState::Pre && g.timed && g.race.is_none() && g.follows(teams) }

/// ESPN's pictures come 500 pixels wide; its resizer sends the size drawn.
pub fn small_logo(url: &str, px: u32) -> String {
    match url.strip_prefix("https://a.espncdn.com") { Some(p) if p.starts_with("/i/") => format!("https://a.espncdn.com/combiner/i?img={p}&w={px}&h={px}"), _ => url.into() }
}
