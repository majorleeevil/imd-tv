//! How well a programme's or channel's words name a game (Espn.kt's matching): none = not this game, 0 = this game, 1 = perhaps.
use super::*;
use regex::Regex;
use std::{collections::BTreeSet, sync::LazyLock};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

const ALIASES: &[(&str, &[&str])] = &[("manchester united", &["man utd", "man united"]), ("manchester city", &["man city"]), ("tottenham hotspur", &["spurs", "tottenham"]), ("wolverhampton wanderers", &["wolves"]),
    ("brighton & hove albion", &["brighton"]), ("nottingham forest", &["nott'm forest", "forest"]), ("paris saint-germain", &["psg", "paris sg"]), ("internazionale", &["inter milan", "inter"]), ("afc bournemouth", &["bournemouth"]),
    ("west ham united", &["west ham"]), ("newcastle united", &["newcastle"]), ("sheffield united", &["sheff utd"]), ("sheffield wednesday", &["sheff wed"]), ("queens park rangers", &["qpr"]), ("west bromwich albion", &["west brom"]),
    ("bayern munich", &["bayern"]), ("borussia dortmund", &["dortmund"])];
/// Last words many clubs share: on their own they'd name the wrong team.
const SHARED: &[&str] = &["united", "city", "town", "county", "albion", "rovers", "wanderers", "athletic", "rangers", "hotspur", "wednesday", "forest", "sporting", "club", "milan", "real", "athletico", "atletico", "olympique", "dynamo", "dinamo"];

/// Lower case, no accents, "FC" or punctuation.
pub fn norm(s: &str) -> String {
    let mut plain = String::with_capacity(s.len());
    for c in s.to_lowercase().nfd().filter(|c| !is_combining_mark(*c)) { match c { 'a'..='z' | '0'..='9' | '\'' => plain.push(c), '&' => plain.push_str(" and "), _ => plain.push(' ') } }
    plain.split(' ').filter(|w| !matches!(*w, "" | "fc" | "afc" | "cf")).collect::<Vec<_>>().join(" ")
}
fn padded(s: &str) -> String { format!(" {} ", norm(s)) }
fn has(padded: &str, words: &str) -> bool { padded.contains(&format!(" {words} ")) }
fn last_word(s: &str) -> Option<&str> { s.rsplit_once(' ').map(|x| x.1) }

/// The names a team may go by.
pub fn team_names(t: &Side) -> BTreeSet<String> {
    let more = ALIASES.iter().find(|a| a.0 == t.name.to_lowercase()).map_or(&[][..], |a| a.1);
    let mut n: BTreeSet<String> = [t.name.as_str(), t.short.as_str()].into_iter().chain(more.iter().copied()).map(norm).collect();
    let last: Vec<String> = n.iter().filter_map(|n| last_word(n)).filter(|w| w.len() >= 4 && !SHARED.contains(w)).map(Into::into).collect(); // "CSU Craiova" → "craiova"
    n.extend(last);
    n.retain(|n| n.len() >= 3);
    n
}

/// 0 = as a fixture ("Arsenal v Dortmund", either order) and the only one named; 1 = both teams loosely, or among several fixtures.
pub fn game_match(text: &str, home: &Side, away: &Side) -> Option<i32> { matcher(home, away)(text) }
/// [`game_match`] for many texts.
pub fn matcher<'a>(home: &'a Side, away: &'a Side) -> impl Fn(&str) -> Option<i32> + 'a {
    let (hs, os) = (team_names(home), team_names(away));
    move |text| {
        static FIXTURES: LazyLock<Regex> = LazyLock::new(|| Regex::new(" (v|vs|versus) ").unwrap());
        let t = padded(text);
        let h: Vec<&String> = hs.iter().filter(|n| has(&t, n)).collect();
        let a: Vec<&String> = os.iter().filter(|n| has(&t, n)).collect();
        if h.is_empty() && a.is_empty() { return None; }
        if h.is_empty() || a.is_empty() {
            // One side named, the other only by its shared last word ("City's defence … at home to Bradford"): loose, and only
            // the word on its own, not ending another club's name ("Newcastle United").
            let word = last_word(if h.is_empty() { &home.name } else { &away.name }).filter(|w| SHARED.contains(&w.to_lowercase().as_str()))?;
            let alone = Regex::new(&format!(r"\b{}(?:'s|’s)?\b", regex::escape(word))).ok()?.find_iter(text).any(|m| {
                let before = text[..m.start()].trim_end();
                before.is_empty() || before.ends_with(['.', '!', '?', ':', ';', ',', '|', '-']) || before.rsplit(|c: char| !c.is_alphabetic()).next().and_then(|w| w.chars().next()).is_some_and(char::is_lowercase)
            });
            return alone.then_some(1);
        }
        // Up to two words between "v" and the second name, which may be the club's last word only ("Brighton vs Universitatea Craiova").
        let pair = |x: &str, y: &str| Regex::new(&format!(r" {} (\S* )?((?:\S+ ){{0,2}}){} ", regex::escape(x), regex::escape(y))).is_ok_and(|r| r.captures_iter(&t).any(|m| {
            let v = m.get(1).map_or("", |g| g.as_str().trim());
            if v.is_empty() { m[2].is_empty() } else { matches!(v, "v" | "vs" | "versus" | "x" | "at" | "gegen" | "contra" | "contre") }
        }));
        let fixture = h.iter().any(|x| a.iter().any(|y| pair(x, y) || pair(y, x)));
        Some(if fixture && FIXTURES.find_iter(&t).count() <= 1 { 0 } else { 1 })
    }
}

/// 0 = this session, 1 = the weekend only. The longest session words win: "Sprint Qualifying" isn't the sprint.
pub fn race_match(text: &str, r: &Race) -> Option<i32> {
    use Session::*;
    const WORDS: &[(Session, &[&str])] = &[(Fp1, &["practice 1", "first practice", "fp1", "practice one"]), (Fp2, &["practice 2", "second practice", "fp2", "practice two"]), (Fp3, &["practice 3", "third practice", "fp3", "practice three"]),
        (SprintQualifying, &["sprint qualifying", "sprint shootout"]), (Sprint, &["sprint"]), (Qualifying, &["qualifying"])];
    let t = padded(text);
    if !["formula 1", "formula one", "f1", "grand prix"].iter().any(|w| has(&t, w)) || !r.place.iter().any(|w| has(&t, w)) { return None; }
    let named = WORDS.iter().flat_map(|(s, l)| l.iter().map(move |w| (*s, *w))).filter(|(_, w)| has(&t, w)).max_by_key(|(_, w)| w.len()).map(|x| x.0).or(has(&t, "race").then_some(Race));
    match named { None => Some(1), Some(s) if s == r.session => Some(0), _ => None }
}

/// 0 = this tournament, 1 = golf.
pub fn golf_match(text: &str, r: &Race) -> Option<i32> {
    let t = padded(text);
    ["golf", "pga", "lpga", "dp world tour"].iter().any(|w| has(&t, w)).then(|| !r.place.iter().any(|w| has(&t, w)) as i32)
}

/// 0 = at this track, 1 = no track named; another of its series is none.
pub fn nascar_match(text: &str, r: &Race) -> Option<i32> {
    let t = padded(text);
    if !has(&t, "nascar") { return None; }
    let series = |x: &str| if x.contains(" truck") { Some(2) } else if x.contains(" xfinity ") || x.contains(" reilly ") { Some(1) } else if x.contains(" cup ") { Some(0) } else { None };
    if let (Some(a), Some(b)) = (series(&padded(&r.gp)), series(&t)) && a != b { return None; }
    let track = norm(r.gp.split_once(" at ").map_or("", |x| x.1));
    Some(!(track.len() >= 3 && has(&t, &track)) as i32)
}

/// The players' match by name, else any tennis: most programmes name only the tournament.
pub fn tennis_match(text: &str, g: &Game) -> Option<i32> { game_match(text, &g.home, &g.away).or_else(|| has(&padded(text), "tennis").then_some(1)) }

/// TheSportsDB's events with no teams: 0 = this one by name, 1 = the sport only.
pub fn sdb_match(text: &str, g: &Game) -> Option<i32> {
    // Words an event's name shares with any other.
    const COMMON: &[&str] = &["race", "grand", "final", "finals", "prix", "eprix", "practice", "free", "qualifying", "sprint", "shootout", "round", "championship", "world", "players", "darts", "boxing", "motogp", "snooker", "quarterfinals", "semifinals"];
    let t = padded(text);
    if !g.league.words.iter().any(|w| has(&t, w)) { return None; }
    Some(!norm(&g.home.name).split(' ').any(|w| w.len() >= 4 && w.parse::<i64>().is_err() && !COMMON.contains(&w) && has(&t, w)) as i32)
}

/// "Haas F1 Team" and "Haas" are the same team.
pub fn same_team(a: &str, b: &str) -> bool {
    let n = |s: &str| { let s = norm(s); let s = s.strip_suffix(" f1 team").unwrap_or(&s); let s = s.strip_suffix(" team").unwrap_or(s); match s { "rb" | "visa cash app rb" => "racing bulls", "kick sauber" => "sauber", s => s }.to_string() };
    n(a) == n(b)
}
/// ESPN's driver among those with teams: the same surname, and the first name too when two share it.
pub fn driver_team<'a>(d: &Driver, teams: &'a [DriverTeam]) -> Option<&'a DriverTeam> {
    let name = norm(&d.name);
    let l: Vec<&DriverTeam> = teams.iter().filter(|t| { let n = norm(&t.name); name.ends_with(last_word(&n).unwrap_or(&n)) }).collect();
    if let [one] = l[..] { Some(one) } else { l.into_iter().find(|t| norm(&t.name) == name) }
}
