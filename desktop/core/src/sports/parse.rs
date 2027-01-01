//! ESPN's, TheSportsDB's and Jolpica's answers (Espn.kt). Anything of the wrong shape reads as empty: it costs a game, not the page.
use super::{names::norm, *};
use chrono::{DateTime, Local};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

/// Text, a number or a yes/no as text. `v["a"]["b"]` of anything missing is null.
fn s(v: &Value) -> Option<String> { match v { Value::String(s) => Some(s.clone()), Value::Number(n) => Some(n.to_string()), Value::Bool(b) => Some(b.to_string()), _ => None } }
fn st(v: &Value) -> String { s(v).unwrap_or_default() }
pub fn list(v: &Value) -> &[Value] { v.as_array().map_or(&[], |a| a) }
fn num<T: std::str::FromStr>(v: &Value) -> Option<T> { s(v)?.trim().parse().ok() }

fn time(iso: Option<String>) -> Option<i64> {
    let t = iso?;
    // "…T17:45Z" has no seconds.
    let t = if t.len() == 17 && t.ends_with('Z') { format!("{}:00Z", &t[..16]) } else { t };
    DateTime::parse_from_rfc3339(&t).ok().map(|t| t.timestamp_millis())
}
fn hex(v: &Value) -> Option<u32> { let h = v.as_str()?.trim_start_matches('#'); (h.len() == 6).then(|| u32::from_str_radix(h, 16).ok()).flatten() }

/// Near enough the same that the kits would clash (white and off-white).
fn clash(a: Option<u32>, b: Option<u32>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return false };
    [16, 8, 0].iter().map(|n| { let d = (a >> n & 255) as i32 - (b >> n & 255) as i32; d * d }).sum::<i32>() < 3600
}
/// Home in its home colour, away in its away colour, or its home colour if that would clash.
pub fn kit_colours(home: &Side, away: &Side) -> (Option<u32>, Option<u32>) { (home.color, away.alt_color.filter(|c| !clash(Some(*c), home.color)).or(away.color)) }

fn state(v: &Value) -> GameState { match v.as_str() { Some("in") => GameState::In, Some("post") => GameState::Post, _ => GameState::Pre } }

fn side(c: &Value) -> Option<Side> {
    // Cricket's header puts the team on the competitor itself; F1's standings have drivers.
    let t = [&c["team"], &c["athlete"]].into_iter().find(|t| t.is_object()).unwrap_or(c);
    let name = s(&t["displayName"]).or_else(|| s(&t["name"]))?;
    Some(Side { id: s(&t["id"]).or_else(|| s(&c["id"]))?, short: s(&t["shortDisplayName"]).unwrap_or_else(|| name.clone()), abbr: s(&t["abbreviation"]).unwrap_or_else(|| name.chars().take(3).collect::<String>().to_uppercase()),
        logo: s(&t["logo"]).or_else(|| s(&t["logos"][0]["href"])).or_else(|| s(&c["logo"])).or_else(|| s(&t["flag"]["href"])), score: s(&c["score"]).or_else(|| s(&c["score"]["displayValue"])), color: hex(&t["color"]), alt_color: hex(&t["alternateColor"]), name })
}

/// The competition's own name and picture in an answer.
fn head(root: &Value, l: &League) -> (String, Option<String>) { let h = &root["leagues"][0]; (s(&h["name"]).unwrap_or_else(|| l.name.into()), s(&h["logos"][0]["href"])) }

fn game(e: &Value, comp: &Value, league: &'static League, (league_name, league_logo): (String, Option<String>)) -> Option<Game> {
    let cs = [&comp["competitors"], &e["competitors"]].into_iter().map(list).find(|l| !l.is_empty())?;
    let sides: Vec<(String, Side)> = cs.iter().filter_map(|c| Some((st(&c["homeAway"]), side(c)?))).collect();
    let [a, b] = &sides[..] else { return None };
    let (home, away) = if b.0 == "home" && a.0 != "home" { (b, a) } else { (a, b) };
    let status = if e["status"].is_null() { &comp["status"] } else { &e["status"] };
    let kind = &status["type"];
    Some(Game { id: s(&e["id"])?, league, league_name, league_logo, start: time(s(&e["date"]).or_else(|| s(&comp["date"])))?, state: state(if kind["state"].is_null() { status } else { &kind["state"] }),
        detail: s(&kind["shortDetail"]).or_else(|| s(&e["summary"])).unwrap_or_default(), home: home.1.clone(), away: away.1.clone(), race: None, series: None, timed: true })
}

pub fn scoreboard(root: &Value, l: &'static League) -> Vec<Game> {
    let mut h = head(root, l);
    if l.sport == Sport::RugbyLeague { h.0 = l.name.into(); } // ESPN calls the NRL "Rugby League"
    list(&root["events"]).iter().filter_map(|e| game(e, &e["competitions"][0], l, h.clone())).collect()
}

/// "Qatar Airways Qatar Grand Prix" → "Qatar Grand Prix": the sponsor goes, what comes after stays.
pub fn gp_name(name: &str) -> String {
    static GP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\S+ )?(\S+) Grand Prix").unwrap());
    let Some(m) = GP.captures_iter(name).last() else { return name.into() };
    // The first word of a two-word place.
    let two = m.get(1).is_some_and(|w| ["saudi", "united", "mexico", "são", "sao", "las", "abu", "emilia"].contains(&w.as_str().trim().to_lowercase().as_str()));
    name[if two { m.get(0) } else { m.get(2) }.map_or(0, |g| g.start())..].into()
}
fn driver(d: &Value) -> Option<Driver> { let a = &d["athlete"]; let name = s(&a["displayName"])?; Some(Driver { id: st(&d["id"]), short: s(&a["shortName"]).unwrap_or_else(|| name.clone()), flag: s(&a["flag"]["href"]), score: s(&d["score"]), name }) }
fn in_order(c: &Value) -> Vec<Driver> { let mut l: Vec<&Value> = list(&c["competitors"]).iter().collect(); l.sort_by_key(|d| num::<i64>(&d["order"]).unwrap_or(999)); l.into_iter().filter_map(driver).collect() }

/// An F1 weekend → one game a session.
pub fn racing(root: &Value, l: &'static League) -> Vec<Game> {
    let h = head(root, l);
    list(&root["events"]).iter().flat_map(|e| {
        let gp = gp_name(&st(&e["name"]));
        let addr = &e["circuit"]["address"];
        let place: BTreeSet<String> = [Some(gp.split(" Grand Prix").next().unwrap_or("").to_string()), s(&addr["city"]), s(&addr["country"])].into_iter().flatten().map(|p| norm(&p)).filter(|p| p.len() >= 3).collect();
        let it = Side { id: st(&e["id"]), name: gp.clone(), short: gp.clone(), abbr: "F1".into(), logo: h.1.clone(), ..Default::default() };
        let h = &h;
        list(&e["competitions"]).iter().filter_map(move |c| {
            let session = match c["type"]["abbreviation"].as_str()? { "FP1" => Session::Fp1, "FP2" => Session::Fp2, "FP3" => Session::Fp3, "SS" => Session::SprintQualifying, "SR" => Session::Sprint, "Qual" => Session::Qualifying, "Race" => Session::Race, _ => return None };
            let kind = &c["status"]["type"];
            let mut order = in_order(c);
            for d in &mut order { d.score = None; }
            Some(Game { id: s(&c["id"])?, league: l, league_name: h.0.clone(), league_logo: h.1.clone(), start: time(s(&c["date"]))?, state: state(&kind["state"]), detail: st(&kind["shortDetail"]), home: it.clone(), away: it.clone(),
                race: Some(Race { gp: gp.clone(), session, place: place.clone(), order, note: None, matches: vec![] }), series: None, timed: true })
        }).collect::<Vec<_>>()
    }).collect()
}

/// Jolpica's standings → each driver's team now (the last one listed).
pub fn driver_teams(root: &Value) -> Vec<DriverTeam> {
    list(&root["MRData"]["StandingsTable"]["StandingsLists"][0]["DriverStandings"]).iter().filter_map(|x| {
        let d = &x["Driver"];
        Some(DriverTeam { name: format!("{} {}", st(&d["givenName"]), s(&d["familyName"])?).trim().into(), number: s(&d["permanentNumber"]), team: s(&list(&x["Constructors"]).last()?["name"])? })
    }).collect()
}

/// A golf tour's or NASCAR series' scoreboard → one "game" a tournament, its leaderboard as the order.
pub fn golf(root: &Value, l: &'static League) -> Vec<Game> {
    let h = head(root, l);
    list(&root["events"]).iter().filter_map(|e| {
        let c = &e["competitions"][0];
        let name = s(&e["name"])?;
        let kind = if e["status"].is_null() { &c["status"]["type"] } else { &e["status"]["type"] };
        let note = s(&kind["detail"]).or_else(|| s(&kind["description"]));
        let it = Side { id: s(&e["id"])?, name: name.clone(), short: name.clone(), abbr: String::new(), logo: h.1.clone(), ..Default::default() };
        Some(Game { id: it.id.clone(), league: l, league_name: h.0.clone(), league_logo: h.1.clone(), start: time(s(&e["date"]))?, state: state(&kind["state"]), detail: note.clone().unwrap_or_default(), home: it.clone(), away: it,
            race: Some(Race { place: [norm(&name)].into(), gp: name, session: Session::Race, order: in_order(c), note, matches: vec![] }), series: None, timed: true })
    }).collect()
}

/// A fight night → one game a fight.
pub fn fights(root: &Value, l: &'static League) -> Vec<Game> {
    let h = head(root, l);
    list(&root["events"]).iter().flat_map(|e| { let card = s(&e["name"]).unwrap_or_else(|| h.0.clone()); let logo = h.1.clone(); list(&e["competitions"]).iter().filter_map(move |c| game(c, c, l, (card.clone(), logo.clone()))) }).collect()
}

/// A tour's scoreboard comes as whole tournaments with both tours' matches: `day`'s singles of its own. The score is the sets won.
pub fn tennis<Z: TimeZone>(root: &Value, l: &'static League, day: NaiveDate, zone: &Z) -> Vec<Game> {
    let draw = if l.slug == "wta" { "womens-singles" } else { "mens-singles" };
    let mut out = vec![];
    for e in list(&root["events"]) {
        for c in list(&e["groupings"]).iter().filter(|g| g["grouping"]["slug"] == draw).flat_map(|g| list(&g["competitions"])) {
            let one = || -> Option<Game> {
                let start = time(s(&c["date"]))?;
                if local_day(start, zone) != day { return None; }
                let mut cs: Vec<&Value> = list(&c["competitors"]).iter().collect();
                cs.sort_by_key(|p| p["homeAway"] != "home");
                let sides: Vec<Side> = cs.iter().filter_map(|p| {
                    let a = &p["athlete"];
                    let name = s(&a["displayName"])?; // none: not drawn yet
                    Some(Side { id: s(&p["id"])?, short: s(&a["shortName"]).unwrap_or_else(|| name.clone()), abbr: name.rsplit(' ').next()?.chars().take(3).collect::<String>().to_uppercase(), logo: s(&a["flag"]["href"]),
                        score: Some(list(&p["linescores"]).iter().filter(|x| x["winner"] == true).count().to_string()), name, ..Default::default() })
                }).collect();
                let [home, away] = <[Side; 2]>::try_from(sides).ok()?;
                let sets = |p: &Value| list(&p["linescores"]).iter().filter_map(|x| x["value"].as_f64()).map(|v| v as i64).collect::<Vec<_>>();
                let score = sets(cs[0]).iter().zip(sets(cs[1])).map(|(a, b)| format!("{a}-{b}")).collect::<Vec<_>>().join(" ");
                let kind = &c["status"]["type"];
                Some(Game { id: s(&c["id"])?, league: l, league_name: s(&e["name"]).map_or(l.name.into(), |n| format!("{n} · {}", l.name)), league_logo: None, start, state: state(&kind["state"]),
                    detail: if score.is_empty() { st(&kind["shortDetail"]) } else { score }, home, away, race: None, series: None, timed: c["timeValid"] != false })
            };
            out.extend(one());
        }
    }
    out
}

const DB_DONE: &[&str] = &["FT", "AET", "AP", "AOT", "PEN", "Match Finished", "Race Finished", "CANC", "Cancelled", "ABD", "PST", "Postponed"];
const DB_NOT_STARTED: &[&str] = &["", "NS", "Not Started", "TBD"];
/// "Judd Trump 6-3 Hossein Vafaei" → "… v …"
pub fn without_frames(m: &str) -> String { static F: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" \d+-\d+ ").unwrap()); F.replace_all(m, " v ").into() }

/// TheSportsDB's day of one league (its free key: three events, no live scores). Its pictures aren't cleared for use in apps, so
/// none is taken. Where it gives no status, the usual length says whether the event is on.
pub fn sports_db(root: &Value, l: &'static League, now: i64) -> Vec<Game> {
    static GAA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" GAA( Football| Hurling)?$").unwrap());
    static FRAMES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:\d+\s+)?(\p{L}.*?)\s+(\d+-\d+|vs?)\s+(\p{L}.*)$").unwrap());
    static TABS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\t+/?").unwrap());
    list(&root["events"]).iter().filter_map(|e| {
        let id = format!("sdb{}", s(&e["idEvent"])?);
        let name = s(&e["strEvent"])?.trim().to_string();
        let stamp = s(&e["strTimestamp"]);
        let timed = e["strTime"] != "00:00:00" && stamp.is_some();
        let stamp = stamp.unwrap_or_else(|| format!("{}T00:00:00", st(&e["dateEvent"])));
        let start = time(Some(format!("{}Z", stamp.trim_end_matches('Z').trim_end_matches("+00:00"))))?;
        let boxing = if l.sport == Sport::Boxing { name.split_once(" vs ") } else { None };
        let team = |key: &str, half: Option<&str>| Some(st(&e[key])).filter(|n| !n.is_empty()).or(half.map(Into::into));
        let side = |n: String, key: &str, score: &str| { let n = GAA.replace(&n, "").into_owned(); Side { id: s(&e[key]).unwrap_or_else(|| format!("sdb{n}")), short: n.clone(), abbr: n.chars().take(3).collect::<String>().to_uppercase(),
            // GAA scores come as goals without the points: none is better than a wrong one.
            score: s(&e[score]).filter(|_| l.sport != Sport::Gaelic), name: n, ..Default::default() } };
        let result = st(&e["strResult"]);
        let status = st(&e["strStatus"]);
        let (home, away, race) = match (team("strHomeTeam", boxing.map(|b| b.0)), team("strAwayTeam", boxing.map(|b| b.1))) {
            (Some(h), Some(a)) => (side(h, "idHomeTeam", "intHomeScore"), side(a, "idAwayTeam", "intAwayScore"), None),
            _ => {
                let mut order: Vec<Driver> = vec![];
                for x in result.lines() {
                    let f: Vec<&str> = TABS.split(x).map(str::trim).collect();
                    if f.len() >= 2 && f[0].parse::<i64>().is_ok() && !f[1].is_empty() && !order.iter().any(|d| d.id == f[1]) { order.push(Driver { id: f[1].into(), name: f[1].into(), short: f[1].into(), ..Default::default() }); }
                }
                let snooker = l.sport == Sport::Snooker;
                let matches = if snooker { result.lines().filter_map(|x| { let m = FRAMES.captures(x.trim())?; Some(format!("{} {} {}", &m[1], if &m[2] == "vs" { "v" } else { &m[2] }, &m[3])) }).collect() } else { vec![] };
                let it = Side { id: id.clone(), name: name.clone(), short: name.clone(), abbr: l.name.into(), ..Default::default() };
                let note = Some(st(&e["strVenue"])).filter(|v| !v.is_empty() && !snooker).unwrap_or_else(|| l.name.into());
                (it.clone(), it, Some(Race { place: [norm(&name)].into(), gp: name.clone(), session: Session::Race, order, note: Some(note), matches }))
            }
        };
        let not_started = DB_NOT_STARTED.contains(&status.as_str());
        let mut g = Game { id, league: l, league_name: l.name.into(), league_logo: None, start, state: GameState::Pre, detail: if not_started { String::new() } else { status.clone() }, home, away, race, series: None, timed };
        g.state = if DB_DONE.contains(&status.as_str()) || now > if timed { usual_end(&g) } else { start + 86_400_000 } { GameState::Post } else if !not_started || timed && now >= start { GameState::In } else { GameState::Pre };
        Some(g)
    }).collect()
}

/// How long TheSportsDB's games of `day` keep (none saved: not at all): half an hour only where a score is still to come.
pub fn sdb_max_age(games: Option<&[Game]>, day: NaiveDate, today: NaiveDate) -> i64 {
    let Some(games) = games else { return 0 };
    if today.pred_opt().is_some_and(|y| day < y) { i64::MAX } else if day > today || games.iter().all(|g| g.state == GameState::Post && DB_DONE.contains(&g.detail.as_str())) { 6 * 3_600_000 } else { 30 * 60_000 }
}
/// False: the league's next event is well after `day`, or there is none. A race's practice comes before the event it names.
pub fn sdb_may_play(next: &Value, day: NaiveDate) -> bool { list(&next["events"]).iter().any(|e| e["dateEvent"].as_str().and_then(|d| d.parse::<NaiveDate>().ok()).is_none_or(|d| d <= day + chrono::Days::new(3))) }
/// The free key gives this many events a day, but a round whole.
pub const SDB_CAP: usize = 3;
/// The rounds (number, season) a full day's events are in.
pub fn sdb_rounds(day: &Value) -> Vec<(String, String)> {
    let l = list(&day["events"]);
    let mut out = vec![];
    if l.len() >= SDB_CAP { for e in l { if let (Some(r), Some(y)) = (s(&e["intRound"]).filter(|r| !matches!(r.as_str(), "" | "0")), s(&e["strSeason"]).filter(|y| !y.is_empty())) && !out.contains(&(r.clone(), y.clone())) { out.push((r, y)); } } }
    out
}

/// Every current series at once.
pub fn cricket(root: &Value, l: &'static League) -> Vec<Game> {
    list(&root["sports"][0]["leagues"]).iter().flat_map(|x| list(&x["events"]).iter().filter_map(move |e| Some(Game { series: s(&x["id"]), ..game(e, e, l, (s(&x["name"])?, None))? }))).collect()
}
/// One date of ESPN's cricket panel: every series, so youth, club and unclassed matches and undrawn teams are left out; internationals first.
pub fn cricket_panel(root: &Value, l: &'static League) -> Vec<Game> {
    static YOUTH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(Under-?\d+|U-?\d\d)").unwrap());
    let mut out = vec![];
    for x in list(&root["scores"]) {
        let h = &x["leagues"][0];
        let Some(name) = s(&h["name"]).filter(|n| !YOUTH.is_match(n)) else { continue };
        for e in list(&x["events"]) {
            let c = &e["competitions"][0];
            let not = |t: String| YOUTH.is_match(&t) || t == "TBA" || t == "TBC" || t.ends_with(" Club");
            if list(&c["competitors"]).iter().any(|c| not(st(&c["team"]["displayName"]))) || st(&c["class"]["generalClassCard"]).starts_with("Other") { continue; }
            if let Some(g) = game(e, c, l, (name.clone(), None)) { out.push((num::<i64>(&c["class"]["internationalClassId"]).unwrap_or(0) > 0, Game { series: s(&h["id"]), ..g })); }
        }
    }
    out.sort_by_key(|x| !x.0);
    out.into_iter().map(|x| x.1).collect()
}
/// A match is on its first day and, as a Test lasts five, on `today` while it's being played.
pub fn cricket_on<Z: TimeZone>(g: &Game, day: NaiveDate, today: NaiveDate, zone: &Z) -> bool { local_day(g.start, zone) == day || day == today && g.state == GameState::In }

/// ESPN's day is the US Eastern one, so a game after midnight here is in its answer for the day before. True where this league's
/// games can be: not Europe's own leagues in Europe, which are most of them, and a request each.
pub fn starts_the_day_before(l: &League, offset_hours: i32) -> bool {
    !matches!(l.sport, Sport::Cricket | Sport::F1 | Sport::Golf | Sport::Nascar | Sport::Tennis) && !l.sdb() && (offset_hours >= 4 || l.region.late() && !(l.sport == Sport::Rugby && l.region == Region::International))
}
/// How long the day before's answer keeps: while one of its games on the day shown is on, or about to be, not at all.
pub fn spill_max_age(spill: &[Game], now: i64) -> i64 {
    let to_come = |g: &&Game| g.state != GameState::Post;
    if spill.iter().filter(to_come).any(|g| g.start < now + 90_000) { 0 } else if spill.iter().any(|g| to_come(&g)) { 30 * 60_000 } else { 6 * 3_600_000 }
}

/// ESPN marks a level game settled on penalties W or L; football counts it as a draw.
pub fn form_result(result: &str, score: &str) -> String { match score.split_once('-') { Some((a, b)) if !a.trim().is_empty() && a.trim() == b.trim() => "D", _ => result }.into() }

/// One team's result in a finished league game.
pub struct LeagueResult { pub season: Option<String>, pub start: i64, pub team: String, pub result: char }
/// Twice for each finished game, once for each team; one put off counts as "post" too, but not as completed.
pub fn league_results(root: &Value) -> Vec<LeagueResult> {
    list(&root["events"]).iter().filter(|e| e["status"]["type"]["completed"] == true).filter_map(|e| {
        let c: Vec<(String, i64)> = list(&e["competitions"][0]["competitors"]).iter().filter_map(|c| Some((s(&c["id"])?, num(&c["score"])?))).collect();
        let ([a, b], start) = (&c[..], time(s(&e["date"]))?) else { return None };
        let of = |x: &(String, i64), y: &(String, i64)| LeagueResult { season: s(&e["season"]["year"]), start, team: x.0.clone(), result: match x.1.cmp(&y.1) { std::cmp::Ordering::Greater => 'W', std::cmp::Ordering::Less => 'L', _ => 'D' } };
        Some([of(a, b), of(b, a)])
    }).flatten().collect()
}

pub fn summary(root: &Value, l: &'static League) -> Match {
    let (header, comp) = (&root["header"], &root["header"]["competitions"][0]);
    let game = game(header, comp, l, (s(&header["league"]["name"]).unwrap_or_else(|| l.name.into()), s(&header["league"]["logos"][0]["href"])));
    let sides: Vec<Side> = list(&comp["competitors"]).iter().filter_map(side).collect();
    let of = |list_: &str, id: &str| list(&root[list_]).iter().find(|x| s(&x["team"]["id"]).as_deref() == Some(id)).cloned().unwrap_or_default();
    let teams = sides.iter().map(|side| {
        let r = of("rosters", &side.id);
        let players: Vec<Player> = list(&r["roster"]).iter().filter_map(|p| Some(Player { jersey: st(&p["jersey"]), name: s(&p["athlete"]["shortName"]).or_else(|| s(&p["athlete"]["displayName"]))?, position: st(&p["position"]["abbreviation"]),
            starter: p["starter"] == true, place: num(&p["formationPlace"]).unwrap_or(0), subbed_in: p["subbedIn"] == true, subbed_out: p["subbedOut"] == true })).collect();
        let (starters, subs) = players.into_iter().partition(|p| p.starter);
        let form = list(&of("lastFiveGames", &side.id)["events"]).iter().filter_map(|e| { let score = st(&e["score"]); Some(FormGame { result: form_result(&s(&e["gameResult"])?, &score), score, opponent: st(&e["opponent"]["displayName"]), at_vs: st(&e["atVs"]) }) }).collect();
        TeamSheet { side: side.clone(), formation: s(&r["formation"]).filter(|f| !f.trim().is_empty()), starters, subs, form }
    }).collect();
    let figures = |i: usize| -> Vec<(String, String)> { sides.get(i).map_or(vec![], |x| list(&list(&root["boxscore"]["teams"]).iter().find(|t| s(&t["team"]["id"]).as_ref() == Some(&x.id)).cloned().unwrap_or_default()["statistics"]).iter().map(|f| (st(&f["label"]), st(&f["displayValue"]))).collect()) };
    let away = figures(1);
    let stats = figures(0).into_iter().filter(|f| !f.0.is_empty()).filter_map(|(label, home)| { let a = away.iter().find(|a| a.0 == label)?.1.clone(); Some(Stat { label, home, away: a }) }).collect();
    Match { game, teams, stats, events: events(root) }
}

/// Football's, newest first; delays and other noise left out.
fn events(root: &Value) -> Vec<Event> {
    list(&root["keyEvents"]).iter().rev().filter_map(|e| {
        let t = st(&e["type"]["type"]);
        let kind = match t.as_str() {
            _ if e["scoringPlay"] == true || t.starts_with("goal") || t == "own-goal" => EventKind::Goal,
            "kickoff" => EventKind::KickOff, "halftime" => EventKind::HalfTime, "start-2nd-half" => EventKind::SecondHalf, "end-regular-time" | "full-time" => EventKind::FullTime,
            "yellow-card" => EventKind::Yellow, "red-card" | "second-yellow-card" => EventKind::Red, "substitution" => EventKind::Sub, _ => return None,
        };
        Some(Event { kind, minute: st(&e["clock"]["displayValue"]), team: s(&e["team"]["id"]), who: list(&e["participants"]).iter().filter_map(|p| s(&p["athlete"]["displayName"])).collect() })
    }).collect()
}

pub fn standings(root: &Value) -> Vec<Table> {
    let children = list(&root["children"]);
    let children = if children.is_empty() { std::slice::from_ref(root) } else { children };
    children.iter().filter_map(|c| {
        let entries = list(&c["standings"]["entries"]);
        if entries.is_empty() { return None; }
        let mut heads = HashMap::new();
        let mut rows: Vec<TableRow> = entries.iter().filter_map(|e| {
            let team = side(e)?;
            for x in list(&e["stats"]) { if let (Some(n), Some(a)) = (s(&x["name"]), s(&x["abbreviation"])) { heads.entry(n).or_insert(a); } }
            let stats: HashMap<String, String> = list(&e["stats"]).iter().map(|x| (st(&x["name"]), st(&x["displayValue"]))).collect();
            // The NBA and NFL have no rank: their playoff seed orders the conference.
            let rank = stats.get("rank").or(stats.get("playoffSeed")).and_then(|r| r.parse().ok()).unwrap_or(0);
            Some(TableRow { rank, team, stats, zone: hex(&e["note"]["color"]) })
        }).collect();
        rows.sort_by_key(|r| if r.rank == 0 { i32::MAX } else { r.rank });
        Some(Table { name: s(&c["name"]).or_else(|| s(&root["name"])).unwrap_or_default(), rows, heads })
    }).collect()
}
pub fn teams(root: &Value) -> Vec<Side> { list(&root["sports"][0]["leagues"][0]["teams"]).iter().filter_map(|t| side(&t["team"])).collect() }

// --- A team on the pitch ---

const DEPTH: &[(&str, i32)] = &[("G", 0), ("CD", 1), ("CB", 1), ("LB", 1), ("RB", 1), ("SW", 1), ("D", 1), ("LWB", 2), ("RWB", 2), ("DM", 2), ("CM", 3), ("LM", 3), ("RM", 3), ("M", 3), ("AM", 4), ("LW", 4), ("RW", 4), ("CF", 5), ("F", 5), ("ST", 5)];
fn depth(p: &Player) -> i32 {
    // A plain midfielder at 7, 10 or 11 is the attacking line of a 4-2-3-1.
    if p.position == "M" && [7, 10, 11].contains(&p.place) { return 4; }
    let pos = p.position.split('-').next().unwrap_or("");
    DEPTH.iter().find(|d| d.0 == pos).map_or(3, |d| d.1)
}
/// Left of the team to its right, -2 to 2. Before kick-off ESPN gives only D, M or F, so the side comes from the place, which
/// follows the usual numbering: 2 right back, 3 left back, 5 and 6 the centre backs, 4 and 8 the deeper midfielders, 7 and 11 wide.
fn lateral(p: &Player) -> i32 {
    let pos = p.position.as_str();
    if matches!(pos, "D" | "M" | "F") { return match p.place { 2 | 7 => 2, 3 | 11 => -2, 4 | 6 => -1, 5 | 8 => 1, _ => 0 }; }
    if pos.ends_with("-L") { -1 } else if pos.ends_with("-R") { 1 } else if pos.len() > 1 && pos.starts_with('L') { -2 } else if pos.len() > 1 && pos.starts_with('R') { 2 } else { 0 }
}
/// The starters in lines, keeper first, each from the team's left to its right: by position, cut by the formation's sizes ("4-2-3-1").
pub fn lineup(formation: Option<&str>, starters: &[Player]) -> Vec<Vec<Player>> {
    let mut all = starters.to_vec();
    all.sort_by_key(|p| (depth(p), p.place));
    if all.is_empty() { return vec![]; }
    let mut rest = all.split_off(1);
    let sizes: Vec<usize> = formation.unwrap_or("").split('-').filter_map(|n| n.trim().parse().ok()).collect();
    let mut lines = vec![all];
    if sizes.iter().sum::<usize>() == rest.len() { for n in sizes { let after = rest.split_off(n); lines.push(std::mem::replace(&mut rest, after)); } }
    // No formation, or an odd one: a line for each depth.
    else { for p in rest { match lines.last_mut() { Some(l) if lines_depth(l) == depth(&p) => l.push(p), _ => lines.push(vec![p]) } } }
    for l in &mut lines { l.sort_by_key(|p| (lateral(p), p.place)); }
    lines
}
fn lines_depth(l: &[Player]) -> i32 { l.first().map_or(-1, depth) }

/// This computer's own day of a moment.
pub fn here(at: i64) -> NaiveDate { local_day(at, &Local) }
