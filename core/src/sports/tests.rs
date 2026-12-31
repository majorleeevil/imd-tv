//! 1.5's own tests (EspnTest, EspnClientTest, SpoilerFreeTest), on its samples of the real answers.
use super::{client::*, leagues::*, names::*, parse::*, *};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

macro_rules! fx { ($f:literal) => { serde_json::from_str::<Value>(include_str!(concat!("../../samples/espn/", $f))).unwrap() }; }
fn l(id: &str) -> &'static League { league(id).unwrap() }
fn ms(iso: &str) -> i64 { DateTime::parse_from_rfc3339(iso).unwrap().timestamp_millis() }
fn day(s: &str) -> NaiveDate { s.parse().unwrap() }
fn side(id: &str, name: &str, short: &str) -> Side { Side { id: id.into(), name: name.into(), short: short.into(), abbr: "X".into(), ..Default::default() } }
fn js(s: &str) -> Value { serde_json::from_str(s).unwrap() }
fn names(l: Vec<Vec<Player>>) -> Vec<Vec<String>> { l.into_iter().map(|l| l.into_iter().map(|p| p.name).collect()).collect() }

#[test] fn scoreboards_of_every_sport() {
    let games = scoreboard(&fx!("scoreboard-soccer-ucl-20261124.json"), l("soccer/uefa.champions"));
    let villa = games.iter().find(|g| g.id == "401915300").unwrap();
    assert_eq!((villa.away.name.as_str(), villa.home.name.as_str(), villa.start, villa.state, villa.league_name.as_str()), ("Aston Villa", "Galatasaray", ms("2026-11-24T17:45:00Z"), GameState::Pre, "UEFA Champions League"));
    assert_eq!(scoreboard(&fx!("scoreboard-soccer-eng2-20261124.json"), l("soccer/eng.2")).len(), 8);
    for (f, id) in [(fx!("scoreboard-nfl.json"), "football/nfl"), (fx!("scoreboard-nba.json"), "basketball/nba"), (fx!("scoreboard-nhl.json"), "hockey/nhl"), (fx!("scoreboard-rugby-urc.json"), "rugby/270557")] { assert!(!scoreboard(&f, l(id)).is_empty(), "{id}"); }
    let c = cricket(&fx!("cricket-header.json"), l("cricket/header"));
    assert!(c.iter().any(|g| g.state == GameState::Post && g.home.score.is_some()));
    assert!(c.iter().all(|g| g.series.as_ref().is_some_and(|s| s.parse::<i64>().is_ok())));
}
#[test] fn bad_shapes_drop_games_not_the_page() {
    let bad = json!({"events": [{"id": "1"}, {"id": "2", "date": "x", "competitions": [{"competitors": "no"}]}, 3], "leagues": "?"});
    assert!(scoreboard(&bad, l("soccer/eng.2")).is_empty());
    assert!(summary(&json!([]), l("soccer/eng.2")).teams.is_empty() && standings(&json!({})).is_empty());
}
#[test] fn a_match_has_lineups_form_and_stats() {
    let m = summary(&fx!("summary-soccer-eng2-post.json"), l("soccer/eng.2"));
    assert_eq!(m.game.as_ref().unwrap().state, GameState::Post);
    let s = m.teams.iter().find(|t| t.side.name == "Southampton").unwrap();
    assert_eq!((s.formation.as_deref(), s.starters.len(), s.subs.len(), s.form.len()), (Some("4-2-3-1"), 11, 9, 5));
    assert!(m.stats.iter().any(|s| s.label == "Possession"));
    assert_eq!(names(lineup(s.formation.as_deref(), &s.starters)), [vec!["D. Peretz"], vec!["R. Manning", "J. Stephens", "Z. Abbott", "F. Downes"], vec!["J. Ward-Prowse", "C. Bragg"], vec!["S. Edozie", "F. Azaz", "T. Fellows"], vec!["C. Larin"]]);
}
#[test] fn before_a_match_the_places_say_where_players_stand() {
    let m = summary(&fx!("summary-soccer-ucl-pre-lineups.json"), l("soccer/uefa.champions"));
    let t = |n: &str| m.teams.iter().find(|t| t.side.name == n).unwrap();
    let v = t("Aston Villa");
    assert_eq!(names(lineup(v.formation.as_deref(), &v.starters)), [vec!["Z. Suzuki"], vec!["I. Maatsen", "T. Mings", "V. Lindelöf", "T. Harwood-Bellis"], vec!["J. Gomes", "B. Kamara"], vec!["J. McGinn", "J. Manzambi", "Alysson"], vec!["N. Jackson"]]);
    let g = t("Galatasaray");
    assert_eq!(lineup(g.formation.as_deref(), &g.starters).iter().map(Vec::len).collect::<Vec<_>>(), [1, 4, 3, 3]);
    let (g, v) = (g.side.clone(), v.side.clone());
    assert_eq!(kit_colours(&g, &v), (Some(0xaa0031), Some(0)));
    assert_eq!(kit_colours(&Side { color: Some(0xffffff), ..g }, &Side { alt_color: Some(0xfefefe), ..v }), (Some(0xffffff), Some(0x660e36)), "both white: the visitors wear their home colour");
}
#[test] fn a_lineup_without_a_formation_still_places_everyone() {
    let ps: Vec<Player> = ["G", "LB", "CD", "RB", "CM", "F"].iter().enumerate().map(|(i, p)| Player { jersey: i.to_string(), name: p.to_string(), position: p.to_string(), starter: true, place: i as i32 + 1, ..Default::default() }).collect();
    let l = lineup(None, &ps);
    assert_eq!((l.iter().flatten().count(), l[0][0].position.as_str()), (6, "G"));
}
#[test] fn standings_and_teams() {
    let t = super::parse::standings(&fx!("standings-eng1.json"));
    assert_eq!((t.len(), t[0].rows.len(), t[0].rows[0].rank), (1, 20, 1));
    assert_eq!(teams(&fx!("teams-eng1.json")).len(), 20);
}
fn two_days() -> Vec<Game> { let mut g = scoreboard(&fx!("scoreboard-soccer-eng2-20261124.json"), l("soccer/eng.2")); g.extend(scoreboard(&fx!("scoreboard-soccer-ucl-20261124.json"), l("soccer/uefa.champions"))); g }
#[test] fn a_favourite_team_beats_a_followed_league() {
    let villa = vec![favourite_key(Sport::Football, "362", "Aston Villa")];
    let f = followed(&two_days(), &villa, &["soccer/eng.1".into(), "soccer/eng.2".into()], true);
    assert_eq!((f[0].id.as_str(), f.len()), ("401915300", 9));
    let mut ended = two_days();
    ended.iter_mut().find(|g| g.id == "401915300").unwrap().state = GameState::Post;
    assert!(followed(&ended, &villa, &[], true).iter().any(|g| g.id == "401915300") && followed(&ended, &villa, &[], false).is_empty());
}
#[test] fn names_that_mean_the_game() {
    let (wolves, leeds) = (side("380", "Wolverhampton Wanderers", "Wolves"), side("357", "Leeds United", "Leeds"));
    assert!(game_match("UK| EPL 03: Wolves v Leeds 20:00", &wolves, &leeds).is_some() && game_match("UK| Championship PPV 03", &wolves, &leeds).is_none());
    let (city, bradford) = (side("382", "Manchester City", "Man City"), side("3", "Bradford City", "Bradford"));
    assert_eq!(game_match("Live Carabao Cup Football. City's defence of the Carabao cup continues with a quarter final clash at home to third-tier Bradford", &city, &bradford), Some(1));
    assert_eq!(game_match("Bradford City: The Season So Far", &city, &bradford), None);
    assert_eq!(game_match("Live EFL: Bradford City v Walsall", &city, &bradford), None);
    let (gala, villa) = (side("1", "Galatasaray", "Galatasaray"), side("362", "Aston Villa", "Aston Villa"));
    let m = |t| game_match(t, &gala, &villa);
    assert_eq!(m("Live: Galatasaray v Aston Villa"), Some(0));
    assert_eq!(m("Live UEFA Champions League"), None);
    assert_eq!(m("Live UEFA Champions League Galatasaray v Aston Villa (Kick-off 5.45pm). Coverage of the league phase match from Rams Park."), Some(0));
    assert_eq!(m("UEFA Champions League - Galatasaray vs Aston Villa FC"), Some(0));
    assert_eq!(m("UCL: Aston Villa @ Galatasaray"), Some(0));
    assert_eq!(m("Live: UEFA Champions League Goals Show Xtra Coverage of all the goals from Tuesday's fixtures, including Manchester City v Napoli, Arsenal v Borussia Dortmund, and Galatasaray v Aston Villa."), Some(1));
    assert_eq!(m("Galatasaray host Aston Villa in Istanbul"), Some(1));
    assert_eq!(m("Aston Villa: Season Review"), None);
    let (utd, spurs, brighton) = (side("360", "Manchester United", "Man United"), side("367", "Tottenham Hotspur", "Tottenham"), side("331", "Brighton & Hove Albion", "Brighton"));
    assert!(game_match("Live PL: Man Utd v Spurs", &utd, &spurs).is_some() && game_match("Brighton & Hove Albion v Man Utd", &brighton, &utd).is_some());
    let craiova = side("2", "CSU Craiova", "CSU Craiova");
    assert_eq!(game_match("Brighton vs. Universitatea Craiova", &brighton, &craiova), Some(0));
    assert_eq!(game_match("Live UEFA Conference League Brighton v Universitatea Craiova (Kick-off 5.45pm).", &brighton, &craiova), Some(0));
    assert_eq!((game_match("Brighton v Newcastle United", &brighton, &side("357", "Leeds United", "Leeds United")), game_match("Brighton v Aston Villa", &brighton, &craiova)), (None, None));
}
#[test] fn match_events_newest_first() {
    let ev = summary(&fx!("summary-soccer-eng2-post.json"), l("soccer/eng.2")).events;
    assert_eq!((ev[0].kind, ev.last().unwrap().kind, ev.iter().filter(|e| e.kind == EventKind::Goal).count()), (EventKind::FullTime, EventKind::KickOff, 2));
    let sub = ev.iter().rev().find(|e| e.kind == EventKind::Sub).unwrap();
    assert_eq!((sub.who.clone(), sub.minute.as_str()), (vec!["Kuryu Matsuki".to_string(), "Cameron Bragg".into()], "45'"));
    let goal = ev.iter().find(|e| e.kind == EventKind::Goal).unwrap();
    assert_eq!((goal.minute.as_str(), goal.team.as_deref(), goal.who[0].as_str()), ("90'+5'", Some("376"), "Divin Mubama"));
}
#[test] fn an_f1_weekend_is_a_game_for_each_session() {
    let s = racing(&fx!("scoreboard-f1-20261121.json"), l("racing/f1"));
    assert_eq!(s.iter().map(|g| g.race.as_ref().unwrap().session).collect::<Vec<_>>(), [Session::Fp1, Session::Fp2, Session::Fp3, Session::Qualifying, Session::Race]);
    let race = s.last().unwrap();
    let r = race.race.as_ref().unwrap();
    assert_eq!((r.gp.as_str(), race.state, r.order[0].name.as_str()), ("Las Vegas Grand Prix", GameState::Post, "Max Verstappen"));
    assert!(race.has("racing:106893") && !race.has("soccer:362"));
    assert_eq!((usual_end(&s[0]) - s[0].start, usual_end(race) - race.start), (3_600_000, 7_200_000));
    let teams = driver_teams(&fx!("jolpica-driverstandings.json"));
    assert!(teams.len() >= 20 && r.order.iter().filter(|d| driver_team(d, &teams).is_some()).count() >= 20);
    assert!(same_team("Haas F1 Team", "Haas") && same_team("RB F1 Team", "Racing Bulls") && !same_team("Red Bull", "Racing Bulls"));
    let t = super::parse::standings(&fx!("standings-f1.json"));
    assert!(t.len() == 2 && !t[0].rows[0].stats["championshipPts"].is_empty());
}
#[test] fn a_grand_prix_without_its_sponsor() {
    for (a, b) in [("Qatar Airways Qatar Grand Prix", "Qatar Grand Prix"), ("MSC Cruises São Paulo Grand Prix", "São Paulo Grand Prix"), ("Mexico City Grand Prix", "Mexico City Grand Prix"), ("Monaco Grand Prix", "Monaco Grand Prix"),
        ("Gulf Air Bahrain Grand Prix in Malaysia", "Bahrain Grand Prix in Malaysia")] { assert_eq!(gp_name(a), b); }
}
fn race(gp: &str, session: Session, place: &[&str]) -> Race { Race { gp: gp.into(), session, place: place.iter().map(|p| p.to_string()).collect(), order: vec![], note: None, matches: vec![] } }
#[test] fn a_programme_names_the_session() {
    let r = race("Qatar Grand Prix", Session::Qualifying, &["qatar", "lusail"]);
    let of = |s| race("Qatar Grand Prix", s, &["qatar", "lusail"]);
    for (t, want) in [("Formula 1: Qatar Grand Prix Qualifying", Some(0)), ("F1: Qatar Grand Prix", Some(1)), ("F1: Qatar Grand Prix Sprint Qualifying", None), ("Formula 1: Qatar Grand Prix - Race", None),
        ("Formula 1: Las Vegas Grand Prix Qualifying", None), ("Qatar v Oman", None)] { assert_eq!(race_match(t, &r), want, "{t}"); }
    assert_eq!((race_match("Formula 1: Qatar GP Race", &of(Session::Race)), race_match("F1 Sprint Qualifying Lusail", &of(Session::SprintQualifying))), (Some(0), Some(0)));
}
#[test] fn a_level_score_settled_on_penalties_is_a_draw() {
    for (r, s, want) in [("L", "1-1", "D"), ("W", "2 - 2", "D"), ("L", "0-1", "L"), ("W", "", "W")] { assert_eq!(form_result(r, s), want); }
}
#[test] fn golf_is_a_leaderboard_and_a_fight_night_a_card() {
    let g = golf(&fx!("scoreboard-golf-lpga.json"), l("golf/lpga"));
    let r = g[0].race.as_ref().unwrap();
    assert_eq!((g.len(), r.gp.as_str(), g[0].state, r.order[0].name.as_str(), r.order[0].score.as_deref()), (1, "CME Group Tour Championship", GameState::Post, "Jeeno Thitikul", Some("-24")));
    assert_eq!((golf_match("Live Golf: CME Group Tour Championship", r), golf_match("LPGA Tour Golf highlights", r), golf_match("CME Group news", r)), (Some(0), Some(1), None));
    let cup = race("NASCAR Cup Series at Miami", Session::Race, &["miami"]);
    for (t, want) in [("NASCAR Cup Series: Miami", Some(0)), ("Live NASCAR", Some(1)), ("NASCAR Truck Series: Miami", None), ("Miami Dolphins", None)] { assert_eq!(nascar_match(t, &cup), want, "{t}"); }
    assert_eq!(l("nascar/nascar-premier").sport.path(), "racing");
    let f = fights(&fx!("scoreboard-ufc.json"), l("mma/ufc"));
    assert_eq!((f.len(), f[0].league_name.as_str()), (14, "UFC Fight Night: Adesanya vs Magomedov"));
    assert!(f.iter().all(|g| !g.home.name.is_empty() && !g.away.name.is_empty() && g.home.logo.is_some()));
}
#[test] fn the_sports_db_events_become_games() {
    let day = |id: &str, e: Value, now: &str| sports_db(&json!({"events": [e]}), l(id), ms(now)).remove(0);
    let gp = day("motorsport/4407", json!({"idEvent": "1", "strEvent": "Valencia GP", "strTimestamp": "2026-11-29T13:00:00", "strTime": "13:00:00", "strStatus": "FT", "strVenue": "Circuit Ricardo Tormo", "strHomeTeam": null,
        "strResult": "1\t/Raul Fernandez\t\t/Trackhouse\t/40:46.900\r\n2\t/Marc Marquez\t/Ducati"}), "2026-11-29T18:00:00Z");
    assert_eq!((gp.state, gp.race.as_ref().unwrap().order.iter().map(|d| d.name.as_str()).collect::<Vec<_>>()), (GameState::Post, vec!["Raul Fernandez", "Marc Marquez"]));
    assert_eq!((sdb_match("MotoGP: Valencia", &gp), sdb_match("Moto GP review", &gp), sdb_match("Valencia v Betis", &gp)), (Some(0), Some(1), None));
    let ball = json!({"idEvent": "2", "strEvent": "A vs B", "strTimestamp": "2026-12-06T15:00:00", "strTime": "15:00:00", "strStatus": "NS", "strHomeTeam": "TBV Lemgo", "strAwayTeam": "Bergischer HC", "idHomeTeam": "7", "idAwayTeam": "8", "intHomeScore": null});
    assert_eq!(["14:00", "15:30", "20:00"].map(|t| day("handball/4533", ball.clone(), &format!("2026-12-06T{t}:00Z")).state), [GameState::Pre, GameState::In, GameState::Post]);
    let gaa = day("gaelic/5564", json!({"idEvent": "3", "strEvent": "x", "strTimestamp": "2026-07-26T14:30:00", "strTime": "14:30:00", "strStatus": "FT", "strHomeTeam": "Kerry GAA Football", "strAwayTeam": "Mayo GAA Football", "intHomeScore": "1", "intAwayScore": "1"}), "2026-07-27T00:00:00Z");
    assert_eq!((gaa.home.name.as_str(), gaa.home.score), ("Kerry", None), "goals without points");
    let fight = day("boxing/4445", json!({"idEvent": "4", "strEvent": "Conah Walker vs Alexis Rocha", "strTimestamp": "2026-12-05T00:00:00", "strTime": "00:00:00", "strStatus": null, "strHomeTeam": null}), "2026-12-05T12:00:00Z");
    assert_eq!((fight.home.name.as_str(), fight.away.name.as_str(), fight.timed, fight.state), ("Conah Walker", "Alexis Rocha", false, GameState::Pre));
    assert!(sports_db(&json!({"events": null}), l("darts/4554"), 0).is_empty());
}
#[test] fn snooker_days_list_their_matches() {
    let day = |name: &str, result: &str, now: &str| sports_db(&json!({"events": [{"idEvent": "1", "strEvent": name, "strTimestamp": "2027-01-11T13:00:00", "strTime": "13:00:00", "strStatus": "", "strHomeTeam": null, "strResult": result}]}), l("snooker/4555"), ms(now)).remove(0);
    let masters = day(" Johnstone's Paint Masters Round 1, Day2", "1 Judd Trump v Mark Williams \r\n2 Zhao Xintong v Xiao Guodong", "2027-01-11T09:00:00Z");
    let r = masters.race.as_ref().unwrap();
    assert_eq!((masters.state, r.gp.as_str(), r.matches.clone()), (GameState::Pre, "Johnstone's Paint Masters Round 1, Day2", vec!["Judd Trump v Mark Williams".to_string(), "Zhao Xintong v Xiao Guodong".into()]));
    assert_eq!((sdb_match("Live Snooker: The Masters", &masters), sdb_match("Snooker", &masters), sdb_match("The Masters Golf", &masters)), (Some(0), Some(1), None));
    let played = "1 Judd Trump 6-3 Hossein Vafaei\r\n0-114, 32-59, 69-44\r\n\r\n2 Joe O'Connor 6-5 Chris Wakelin \r\n\r\nSession 1:\r\n75-0 (75), 84-46 (64)";
    let evening = day("UK Championship, Round 1", played, "2027-01-11T21:30:00Z");
    assert_eq!((evening.state, evening.race.as_ref().unwrap().matches.clone()), (GameState::In, vec!["Judd Trump 6-3 Hossein Vafaei".to_string(), "Joe O'Connor 6-5 Chris Wakelin".into()]));
    assert_eq!(evening.spoiler_free().race.unwrap().matches, ["Judd Trump v Hossein Vafaei", "Joe O'Connor v Chris Wakelin"]);
    assert_eq!(day("UK Championship, Round 1", played, "2027-01-12T00:00:00Z").state, GameState::Post);
}
#[test] fn a_cricket_score_without_its_overs() {
    let s = |score: Option<&str>| Side { score: score.map(Into::into), ..Default::default() };
    let a = s(Some("78 (23.2/50 ov, target 224)"));
    assert_eq!((a.short_score(), a.overs()), ("78", "23.2/50 ov, target 224"));
    assert_eq!((s(Some("250 & 123/3")).short_score(), s(Some("2")).overs(), s(None).short_score()), ("250 & 123/3", "", ""));
}
#[test] fn a_test_match_stays_on_today_while_it_is_played() {
    let first = day("2026-11-27");
    let on = |state, d: i64, today: i64| { let g = Game { start: ms("2026-11-27T05:00:00Z"), state, ..cricket(&fx!("cricket-header.json"), l("cricket/header")).remove(0) }; let p = |n| first + chrono::Days::new(n as u64); cricket_on(&g, p(d), p(today), &Utc) };
    assert!(on(GameState::Pre, 0, 0) && on(GameState::In, 3, 3) && !on(GameState::In, 4, 3) && !on(GameState::Post, 3, 3));
    let p = cricket_panel(&fx!("cricket-panel.json"), l("cricket/header"));
    assert_eq!(p.iter().map(|g| g.home.name.as_str()).collect::<Vec<_>>(), ["Namibia", "South Africa", "Baroda"], "internationals first, no youth or clubs");
    assert_eq!((p[0].series.as_deref(), p[0].league_name.as_str()), (Some("21320"), "ICC Cricket World Cup Qualifier Play-off"));
}
#[test] fn the_request_limit() {
    let mut l = Limit::new(3);
    assert!((0..3).all(|i| l.take(1000 * i)));
    assert!(!l.take(3000));
    assert_eq!(l.until, 60_001);
    assert!(!l.take(59_000) && l.take(60_500) && !l.take(60_600));
    l.refused(100_000, 120);
    assert!(!l.take(219_000) && l.take(220_000));
}
fn at(iso: &str, state: GameState, detail: &str) -> Game { Game { id: iso.into(), league: l("handball/4533"), league_name: "X".into(), league_logo: None, start: ms(iso), state, detail: detail.into(), home: side("1", "A", "A"), away: side("1", "A", "A"), race: None, series: None, timed: true } }
#[test] fn tennis_is_the_tours_singles_of_the_day() {
    let d = day("2026-09-01");
    let t = |id: &str, d| tennis(&fx!("scoreboard-tennis.json"), l(id), d, &Utc);
    let (men, women) = (t("tennis/atp", d), t("tennis/wta", d));
    assert_eq!((men.len(), women.len(), men[0].league_name.as_str(), t("tennis/atp", d.succ_opt().unwrap()).len()), (3, 3, "US Open · ATP", 0));
    assert!(men.iter().all(|m| !women.iter().any(|w| w.id == m.id) && m.state == GameState::Post && m.home.logo.is_some() && m.detail.split(' ').all(|s| s.split('-').all(|n| n.parse::<i32>().is_ok()))));
    let m = &men[0];
    assert_eq!((tennis_match(&format!("{} v {}", m.home.name, m.away.name), m), tennis_match("Live Tennis: US Open", m), tennis_match("US Open golf", m)), (Some(0), Some(1), None));
}
#[test] fn a_full_sports_db_day_asks_for_its_rounds() {
    let rounds = |r: &[&str]| sdb_rounds(&json!({"events": r.iter().map(|n| json!({"intRound": n, "strSeason": "2026"})).collect::<Vec<_>>()}));
    assert_eq!(rounds(&["15", "15", "15"]), [("15".to_string(), "2026".to_string())]);
    assert_eq!((rounds(&["15", "15"]).len(), rounds(&["0", "0", "0"]).len(), rounds(&["121", "122", "123"]).len(), sdb_rounds(&json!({"events": null})).len()), (0, 0, 3, 0));
    let d = day("2026-12-05");
    for (e, want) in [("null", false), (r#"[{"dateEvent":"2027-03-06"}]"#, false), (r#"[{"dateEvent":"2026-12-07"}]"#, true), (r#"[{"dateEvent":"2026-12-03"}]"#, true), (r#"[{"dateEvent":null}]"#, true)] { assert_eq!(sdb_may_play(&js(&format!(r#"{{"events":{e}}}"#)), d), want, "{e}"); }
    let h = 3_600_000;
    let g = |iso, s, dt| vec![at(iso, s, dt)];
    let (next, before) = (d.succ_opt().unwrap(), day("2026-12-03"));
    for (games, of, want) in [(None, d, 0), (Some(vec![]), d, 6 * h), (Some(g("2026-12-05T15:00:00Z", GameState::Pre, "")), d, h / 2), (Some(g("2026-12-05T15:00:00Z", GameState::Post, "")), d, h / 2), (Some(g("2026-12-05T15:00:00Z", GameState::Post, "FT")), d, 6 * h),
        (Some(g("2026-12-06T15:00:00Z", GameState::Pre, "")), next, 6 * h), (Some(vec![]), before, i64::MAX)] { assert_eq!(sdb_max_age(games.as_deref(), of, d), want); }
}
#[test] fn yesterday_shows_only_while_one_of_its_games_is_on() {
    let on = |g: &[Game]| on_since_yesterday(g, day("2026-12-05"), &Utc).len();
    assert_eq!(on(&[at("2026-12-04T23:00:00Z", GameState::In, "")]), 1);
    assert_eq!(on(&[at("2026-12-04T19:00:00Z", GameState::Post, ""), at("2026-12-04T23:55:00Z", GameState::Pre, "")]), 0);
    assert_eq!(on(&[at("2026-12-05T00:10:00Z", GameState::In, ""), at("2026-12-02T10:00:00Z", GameState::In, "")]), 0);
}
#[test] fn games_after_midnight_are_in_espns_day_before() {
    let b = |id, h| starts_the_day_before(l(id), h);
    assert!(b("basketball/nba", 0) && b("soccer/usa.1", 0) && !b("soccer/eng.1", 0) && b("soccer/eng.1", 10) && !b("tennis/atp", 10) && !b("handball/4533", 10));
    let now = ms("2026-12-05T00:40:00Z");
    for (iso, s, want) in [("2026-12-05T00:30:00Z", GameState::In, 0), ("2026-12-05T00:41:00Z", GameState::Pre, 0), ("2026-12-05T03:00:00Z", GameState::Pre, 30 * 60_000), ("2026-12-05T00:10:00Z", GameState::Post, 6 * 3_600_000)] { assert_eq!(spill_max_age(&[at(iso, s, "")], now), want); }
}
#[test] fn every_league_is_there_once() {
    assert_eq!(LEAGUES.len(), 132);
    assert_eq!(LEAGUES.iter().map(League::id).collect::<HashSet<_>>().len(), LEAGUES.len());
    assert_eq!(LEAGUES.iter().map(|l| (l.sport, l.name)).collect::<HashSet<_>>().len(), LEAGUES.len(), "the pickers list them without their country");
    assert_eq!(Sport::ALL.iter().map(|s| s.key()).collect::<HashSet<_>>().len(), Sport::ALL.len());
    assert!(Sport::ALL.iter().all(|s| LEAGUES.iter().any(|l| l.sport == *s)));
}
#[test] fn spoiler_free_says_only_that_it_is_over() {
    let g = |state, detail| { let mut g = at("2026-12-05T15:00:00Z", state, detail); g.home.score = Some("2".into()); g.spoiler_free() };
    let live = g(GameState::In, "63'");
    assert_eq!((live.home.score, live.detail.as_str()), (None, "63'"));
    assert_eq!((g(GameState::Post, "India won by 5 wickets").detail.as_str(), g(GameState::In, "India need 45 runs").detail.as_str()), ("FT", ""));
}

// --- Asking ---

use std::sync::{Arc, Mutex};
type Asked = Arc<Mutex<Vec<String>>>;
fn espn(answer: impl Fn(&str) -> (u16, String) + Send + Sync + 'static) -> (Espn, Asked, crate::db::tempfile_dir::Dir) {
    let (asked, dir) = (Asked::default(), crate::db::tempfile_dir::Dir::new());
    let a = asked.clone();
    (Espn::with(dir.0.clone(), Box::new(move |url| { a.lock().unwrap().push(url.into()); let (status, body) = answer(url); Ok(Answer { status, retry: None, body }) })), asked, dir)
}
const EMPTY: &str = r#"{"events":[],"children":[]}"#;
fn today() -> NaiveDate { chrono::Local::now().date_naive() }
fn back(n: u64) -> NaiveDate { today() - chrono::Days::new(n) }
fn none() -> HashSet<String> { HashSet::new() }

#[test] fn past_days_and_standings_are_asked_once_today_every_time() {
    let (e, asked, _d) = espn(|_| (200, EMPTY.into()));
    let pl = l("soccer/eng.1");
    for _ in 0..2 { e.day(&[pl], back(5), false, &none()); let _ = e.standings(pl); e.day(&[pl], today(), false, &none()); }
    // In other time zones a day also asks for the one before.
    let a = asked.lock().unwrap();
    assert_eq!((a.iter().filter(|u| u.contains(&back(5).format("%Y%m%d").to_string())).count(), a.iter().filter(|u| u.contains("standings")).count(), a.iter().filter(|u| u.contains(&today().format("%Y%m%d").to_string())).count()), (1, 1, 2));
}
#[test] fn the_last_five_are_the_leagues_own_this_season() {
    let month = |m: u32| (today().with_day0(0).unwrap() - chrono::Months::new(m)).format("%Y-%m").to_string();
    use chrono::Datelike;
    let game = move |m: u32, d: u32, a: i32, b: i32, season: i32, done: bool| json!({"id": format!("{m}{d}"), "date": format!("{}-0{d}T15:00Z", month(m)), "season": {"year": season}, "status": {"type": {"state": "post", "completed": done}},
        "competitions": [{"competitors": [{"id": "1", "score": a.to_string(), "form": "LLLLL"}, {"id": "2", "score": b.to_string(), "form": "LLLLL"}]}]});
    let (e, asked, _d) = espn(move |url| {
        let m = (0..9).find(|m| url.ends_with(&format!("dates={}", month(*m).replace('-', "")))).unwrap();
        (200, json!({"events": match m { 0 => vec![game(0, 1, 2, 1, 2026, true), game(0, 2, 0, 0, 2026, false)], 1 => vec![game(1, 1, 1, 1, 2026, true), game(1, 2, 0, 3, 2026, true)], 2 => vec![game(2, 1, 4, 0, 2025, true)], _ => vec![] }}).to_string())
    });
    let f = e.last_five(l("soccer/eng.1"), &["1".into(), "2".into()]);
    assert_eq!(f.into_iter().collect::<BTreeMap<_, _>>(), BTreeMap::from([("1".into(), "DLW".into()), ("2".into(), "DWL".into())]));
    assert_eq!(asked.lock().unwrap().len(), 3, "stops at last season");
}
#[test] fn empty_days_ahead_are_one_request_for_a_sports_db_league() {
    let (e, asked, _d) = espn(|_| (200, EMPTY.into()));
    for n in 1..5 { e.day(&[l("darts/4554")], today() + chrono::Days::new(n), false, &none()); }
    let a = asked.lock().unwrap();
    assert!(a.len() == 1 && a[0].contains("eventsnextleague"), "{a:?}");
}
#[test] fn espn_is_left_alone_once_it_refuses() {
    let (e, asked, _d) = espn(|_| (429, String::new()));
    for _ in 0..3 { assert!(e.day(&[l("soccer/eng.1")], today(), false, &none()).is_none()); }
    assert_eq!(asked.lock().unwrap().len(), 1);
}
#[test] fn one_host_refusing_asks_the_other_and_keeps_going() {
    let (e, asked, _d) = espn(|u| if u.contains("site.web.api") { (403, "<HTML>Access Denied</HTML>".into()) } else { (200, EMPTY.into()) });
    for _ in 0..2 { assert!(e.day(&[l("soccer/eng.1")], today(), false, &none()).is_some()); }
    let a = asked.lock().unwrap();
    assert_eq!(a.iter().filter(|u| u.contains("//site.api.espn.com/")).count(), a.len() / 2);
}
#[test] fn a_busy_boxing_day_shows_every_card() {
    let d = today();
    let card = move |n: i32| { let on = if (9..=13).contains(&n) { d } else { d + chrono::Days::new(7) }; json!({"idEvent": n.to_string(), "strEvent": format!("A{n} vs B{n}"), "intRound": n.to_string(), "strSeason": "2026", "dateEvent": on.to_string(), "strTimestamp": format!("{on}T20:00:00"), "strTime": "20:00:00", "strStatus": "NS"}) };
    let (e, asked, _d) = espn(move |u| (200, json!({"events": match u.split("&r=").nth(1) { Some(r) => vec![card(r.split('&').next().unwrap().parse().unwrap())], None => vec![card(10), card(11), card(12)] }}).to_string()));
    let got = e.day(&[l("boxing/4445")], d, false, &none()).unwrap().value;
    assert_eq!(got.iter().map(|g| g.id[3..].parse::<i32>().unwrap()).collect::<HashSet<_>>(), (9..=13).collect());
    assert_eq!(asked.lock().unwrap().len(), 5, "the day, 13, 14 (another day's), 9, 8");
}
#[test] fn the_day_before_is_not_read_again_every_minute_and_gives_the_games_after_midnight() {
    let (e, asked, _d) = espn(|_| (200, EMPTY.into()));
    for _ in 0..3 { e.day(&[l("basketball/nba")], today(), false, &none()); }
    assert_eq!(asked.lock().unwrap().len(), 4, "today three times, yesterday once");
    let start = chrono::Local.from_local_datetime(&back(1).and_hms_opt(0, 30, 0).unwrap()).unwrap().to_rfc3339();
    let team = |id: &str, at: &str| json!({"id": id, "homeAway": at, "score": "1", "team": {"id": id, "displayName": format!("T{id}")}});
    let game = json!({"events": [{"id": "9", "date": start, "status": {"type": {"state": "post", "shortDetail": "FT"}}, "competitions": [{"competitors": [team("1", "home"), team("2", "away")]}]}]}).to_string();
    let before = back(2).format("dates=%Y%m%d").to_string();
    let (e, _a, _d) = espn(move |u| (200, if u.contains(&before) { game.clone() } else { EMPTY.into() }));
    assert_eq!(e.day(&[l("basketball/nba")], back(1), false, &none()).unwrap().value.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["9"]);
}
#[test] fn what_was_saved_shows_when_the_network_is_gone() {
    let gone = Arc::new(Mutex::new(false));
    let g = gone.clone();
    let dir = crate::db::tempfile_dir::Dir::new();
    let e = Espn::with(dir.0.clone(), Box::new(move |_| if *g.lock().unwrap() { Err(crate::Error::net("no network")) } else { Ok(Answer { status: 200, retry: None, body: include_str!("../../samples/espn/scoreboard-soccer-eng2-20261124.json").into() }) }));
    let pl = [l("soccer/eng.2")];
    assert!(e.day(&pl, today(), true, &none()).is_none(), "nothing saved yet");
    assert!(!e.day(&pl, today(), false, &none()).unwrap().stale);
    *gone.lock().unwrap() = true;
    let f = e.day(&pl, today(), false, &none()).unwrap();
    assert!(f.stale && f.value.len() == 8);
}
