//! SportsHub, as 1.5's SportsScreen.kt, MatchScreen.kt and SportsViewModel.kt have it: the day's games with a preview, favourites, tables, and a game's own page.
use crate::tr::tr;
use crate::{CompLine, CompPick, EventLine, EventMark, FormLine, GameCard, GamePane, GameRow, HeroGame, MatchPage, MatchTeam, OrderLine, Page, PitchPlayer, SportsPart, StatLine, SubPlayer, TableKind, TableLine, TeamLine, TeamPick, WatchChip, WatchRow, Zone,
    keys::{self, Go}, live::put, ui::{App, Do, Form, Row, app, button, clock, field, info, item, switch, text}, vod::{Lines, model}};
use chrono::{Days, Local, NaiveDate, TimeZone, Timelike};
use crate::play::What;
use imd_core::{lists::ChannelItem, now_ms, search, settings::Settings, sports::{*, names::{driver_team, same_team}, parse::{here, kit_colours, lineup}, watch::{self, OnTv}}};
use slint::{Color, Image, Model, ModelRc, Timer, TimerMode, VecModel};
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}, rc::Rc, time::Duration};

/// Kept as the sport when Games shows all of them.
const ALL: &str = "all";
const MINUTE: i64 = 60_000;
/// Channels found for a game are looked for again after this.
const KEPT: i64 = 5 * MINUTE;
/// How long the highlight rests on a game before its preview.
const REST: Duration = Duration::from_millis(250);
const NEVER: i64 = i64::MAX;

/// The game in the preview. `tv`: where it is on, once `looked` for.
#[derive(Clone)]
struct Pane { game: Game, tv: Option<OnTv>, looked: bool }
/// The game whose page is open.
struct Open { game: Game, got: Option<Fetched<Match>>, failed: bool, on: Vec<OnTv>, from: (i32, i32) }

pub struct Sports {
    part: Cell<SportsPart>,
    offset: Cell<i64>,
    /// What `games` are of.
    shown: RefCell<Option<(Vec<Sport>, NaiveDate)>>,
    games: RefCell<Option<Fetched<Vec<Game>>>>,
    failed: Cell<bool>,
    pane: RefCell<Option<Pane>>,
    /// The user picked the preview: it stays until the day or sport changes.
    picked: Cell<bool>,
    /// The channel the preview was last given.
    given: Cell<Option<i64>>,
    /// The list's competitions, and the first game shown of each.
    sections: RefCell<Vec<(String, Vec<Game>)>>,
    firsts: RefCell<HashMap<String, usize>>,
    boxed: RefCell<Vec<Game>>,
    /// Sports with a game from yesterday still on, and those games' leagues.
    late: RefCell<Option<Vec<Sport>>>, late_leagues: RefCell<HashSet<String>>,
    tv: RefCell<HashMap<String, (i64, Vec<OnTv>)>>,
    /// Football's lineups: out (none), or when to ask next.
    lineups: RefCell<HashMap<String, Option<i64>>>,
    drivers: RefCell<Vec<DriverTeam>>, drivers_asked: Cell<bool>,
    reminded: RefCell<HashSet<String>>,
    /// When each is asked for next; an answer to an earlier question is dropped.
    due: Cell<i64>, late_due: Cell<i64>, game_due: Cell<i64>, remind_due: Cell<i64>,
    asked: Cell<u64>, asked_game: Cell<u64>, asked_list: Cell<u64>,
    open: RefCell<Option<Open>>,
    league: RefCell<Option<&'static League>>, teams: RefCell<Option<Vec<Side>>>,
    table: RefCell<Option<&'static League>>, tables: RefCell<Option<Fetched<Vec<Table>>>>, last_five: RefCell<HashMap<String, String>>,
    rest: Timer,
    rows: Rc<Lines<GameRow>>, team_rows: Rc<Lines<TeamLine>>, table_rows: Rc<VecModel<TableLine>>, order: Rc<VecModel<OrderLine>>, heroes: Rc<VecModel<HeroGame>>,
    pub form: Form,
}
impl Default for Sports {
    fn default() -> Self {
        Self {
            part: Cell::new(SportsPart::Games), offset: Default::default(), shown: Default::default(), games: Default::default(), failed: Default::default(), pane: Default::default(), picked: Default::default(), given: Default::default(),
            sections: Default::default(), firsts: Default::default(), boxed: Default::default(), late: Default::default(), late_leagues: Default::default(), tv: Default::default(), lineups: Default::default(),
            drivers: Default::default(), drivers_asked: Default::default(), reminded: Default::default(), due: Default::default(), late_due: Default::default(), game_due: Default::default(), remind_due: Default::default(),
            asked: Default::default(), asked_game: Default::default(), asked_list: Default::default(), open: Default::default(), league: Default::default(), teams: Default::default(), table: Default::default(), tables: Default::default(), last_five: Default::default(),
            rest: Default::default(), table_rows: Default::default(), order: Default::default(), heroes: Default::default(), form: Default::default(),
            rows: Rc::new(Lines { notify: Default::default(), count: |a| a.sports.sections.borrow().len(), line: |a, r| a.sports.row(a, r) }),
            team_rows: Rc::new(Lines { notify: Default::default(), count: |a| a.sports.teams.borrow().as_ref().map_or(0, |t| t.len().div_ceil(a.win().get_sports_teams_across().max(1) as usize)), line: |a, r| a.sports.team_row(a, r) }),
        }
    }
}

// --- Words ---

fn offered(s: &Settings) -> Vec<Sport> { Sport::ALL.iter().copied().filter(|x| s.sports.iter().any(|k| k == x.key())).collect() }
/// The one sport the other pages are for.
fn sport(s: &Settings) -> Sport { let l = offered(s); l.iter().copied().find(|x| x.key() == s.sports_sport).or(l.first().copied()).unwrap_or(Sport::Football) }
fn game_sports(s: &Settings) -> Vec<Sport> { if s.sports_sport == ALL { offered(s) } else { vec![sport(s)] } }
/// The leagues a day is asked of: those that come on request only when followed.
fn day_leagues(sports: &[Sport], s: &Settings) -> Vec<&'static League> { LEAGUES.iter().filter(|l| sports.contains(&l.sport) && (!l.opt_in || s.sports_leagues.contains(&l.id()))).collect() }

/// Today's games as they were last read, without asking anyone.
pub fn saved_today(e: &crate::engine::Engine, s: &Settings) -> Vec<Game> { if !s.sports_tab { return vec![]; } e.sports.day(&day_leagues(Sport::ALL, s), Local::now().date_naive(), true, &HashSet::new()).map_or(vec![], |f| f.value) }

/// "Thu 31/12"
fn day_date(ms: i64) -> String { Local.timestamp_millis_opt(ms).single().map_or(String::new(), |t| crate::tr::date(&t, "%a %-d/%-m")) }
fn start_time(g: &Game, s: &Settings) -> String { if g.timed { clock(g.start, s) } else { day_date(g.start) } }
/// What a card says beside the teams: the time, "63'" or "FT". `day`: the day shown, for a game that is on another here.
fn status(g: &Game, day: NaiveDate, s: &Settings) -> String {
    let weekday = || day_date(g.start).split(' ').next().unwrap_or("").to_string();
    // Five sets don't fit: the one being played.
    if g.league.sport == Sport::Tennis && g.state != GameState::Pre { return if g.state == GameState::In { g.detail.rsplit(' ').next().unwrap_or("").into() } else { "Final".into() }; }
    if g.state != GameState::Pre { g.detail.clone() } else if !g.timed { weekday() } else if here(g.start) != day { format!("{} {}", weekday(), clock(g.start, s)) } else { clock(g.start, s) }
}
/// The time left to `at`: "2d 5h", "3:52:15".
fn left(at: i64, now: i64) -> String {
    let t = ((at - now) / 1000).max(0);
    if t >= 86_400 { format!("{}d {}h", t / 86_400, t % 86_400 / 3600) } else { format!("{}:{:02}:{:02}", t / 3600, t % 3600 / 60, t % 60) }
}
fn versus(g: &Game) -> String { match &g.race { Some(r) => format!("{} · {}", r.gp, r.session_name()), None => format!("{} v {}", g.home.short, g.away.short) } }
fn with_score(name: &str, d: &Driver) -> String { match &d.score { Some(s) => format!("{name} {s}"), None => name.into() } }
/// "2:1" of a game's two figures, or its start.
fn middle(g: &Game, s: &Settings) -> String { if g.state == GameState::Pre { start_time(g, s) } else { format!("{} – {}", g.home.short_score(), g.away.short_score()) } }
fn follows(teams: &[String], g: &Game, side: &Side) -> bool { let k = team_key(g.league.sport, &side.id); teams.iter().any(|t| team_of(t) == k) }
/// The followed F1 teams' drivers: with their places once it has run, else just their names.
fn followed_drivers(g: &Game, teams: &[String], known: &[DriverTeam]) -> Vec<String> {
    let mine: Vec<&str> = teams.iter().filter(|t| t.starts_with("racing:")).map(|t| favourite_name(t)).collect();
    let is_mine = |t: &str| mine.iter().any(|m| same_team(m, t));
    let Some(r) = g.race.as_ref().filter(|_| g.league.sport == Sport::F1 && !mine.is_empty()) else { return vec![] };
    if g.state == GameState::Pre || r.order.is_empty() { return known.iter().filter(|t| is_mine(&t.team)).map(|t| t.name.clone()).collect(); }
    r.order.iter().enumerate().filter(|(_, d)| driver_team(d, known).is_some_and(|t| is_mine(&t.team))).map(|(i, d)| format!("{} P{}", d.short, i + 1)).collect()
}
/// The big cards: favourite teams' games, then the one picked below them.
fn big(heroes: Vec<Game>, picked: Option<&Game>) -> Vec<Game> { let new = picked.filter(|p| !heroes.is_empty() && !heroes.iter().any(|h| h.id == p.id)).cloned(); heroes.into_iter().chain(new).collect() }
fn sections(games: Vec<Game>, leagues: &[String]) -> Vec<(String, Vec<Game>)> {
    let mut out: Vec<(String, Vec<Game>)> = vec![];
    for g in games { let k = format!("{}{}", g.league.sport.key(), g.league_name); match out.iter_mut().find(|s| s.0 == k) { Some(s) => s.1.push(g), None => out.push((k, vec![g])) } }
    for s in &mut out { s.1 = live_first(std::mem::take(&mut s.1)); }
    out.sort_by_key(|s| !leagues.contains(&s.1[0].league.id()));
    out
}
/// How long until the day is asked for again.
fn wait(games: &[Game], bad: bool, now: i64) -> i64 {
    if bad || games.iter().any(|g| g.state == GameState::In) { return MINUTE; }
    games.iter().filter(|g| g.state == GameState::Pre && g.start > now).map(|g| g.start).min().map_or(15 * MINUTE, |t| (t - now + 30_000).clamp(MINUTE, 15 * MINUTE))
}
/// How long until a game's page is asked for again. `lineups`: they are out.
fn game_wait(g: &Game, lineups: bool, now: i64) -> i64 {
    match g.state {
        GameState::In => MINUTE,
        GameState::Pre if !lineups && has_lineups(g) && g.timed && g.start - now < 90 * MINUTE => 2 * MINUTE,
        GameState::Pre => (g.start - now + 30_000).clamp(MINUTE, 15 * MINUTE),
        GameState::Post => 15 * MINUTE,
    }
}
/// Which game to remind of now, and when to look again. `games`: those worth it, not reminded of yet.
fn reminder(games: &[Game], now: i64) -> (Option<usize>, i64) {
    let mut l: Vec<(i64, usize)> = games.iter().enumerate().map(|(i, g)| (g.start - REMIND_BEFORE, i)).collect();
    l.sort();
    let due = l.first().filter(|x| x.0 <= now).map(|x| x.1);
    let next = l.iter().find(|x| Some(x.1) != due).map_or(30 * MINUTE, |x| x.0 - now);
    (due, next.clamp(30_000, 30 * MINUTE))
}
fn colour(c: Option<u32>) -> Color { c.map_or(Color::from_rgb_u8(0xE5, 0xA0, 0x0D), |c| Color::from_argb_encoded(0xFF00_0000 | c)) }
/// Light enough to need dark digits on it.
fn is_light(c: Color) -> bool { let f = |v: u8| { let v = v as f32 / 255.0; if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }; 0.2126 * f(c.red()) + 0.7152 * f(c.green()) + 0.0722 * f(c.blue()) > 0.6 }

impl Sports {
    pub fn begin(&self, a: &Rc<App>) {
        let w = a.win();
        w.set_sports_rows(ModelRc::from(self.rows.clone()));
        w.set_sports_teams(ModelRc::from(self.team_rows.clone()));
        w.set_sports_table(ModelRc::from(self.table_rows.clone()));
        w.set_sports_heroes(ModelRc::from(self.heroes.clone()));
        self.reload(a);
    }
    fn badge(&self, a: &Rc<App>, url: Option<&String>, px: u32) -> Image { url.and_then(|u| a.images.get(vec![small_logo(u, px)], (px, px))).unwrap_or_default() }
    fn day(&self) -> NaiveDate { let t = Local::now().date_naive(); if self.offset.get() < 0 { t - Days::new(1) } else { t + Days::new(self.offset.get() as u64) } }
    fn on_games(&self, a: &Rc<App>) -> bool { a.win().get_page() == Page::Sports && self.part.get() == SportsPart::Games && self.open.borrow().is_none() }
    /// As it may be shown: without its result when those are to be kept secret.
    fn clean(&self, g: &Game, s: &Settings) -> Game { if s.spoiler_free { g.spoiler_free() } else { g.clone() } }

    pub fn open(&self, a: &Rc<App>) {
        *self.open.borrow_mut() = None;
        self.given.set(None);
        a.win().set_game_open(false);
        // A favourite team's game comes first again, not the last one looked at.
        if !self.boxed.borrow().is_empty() { self.picked.set(false); }
        self.offset.set(0);
        self.show_part(a, SportsPart::Games);
        self.spot(a, 0, 1);
        a.win().invoke_top_games();
    }
    fn show_part(&self, a: &Rc<App>, p: SportsPart) {
        let w = a.win();
        self.part.set(p);
        w.set_sports_part(p);
        if p != SportsPart::Games && a.play.anything() { a.play.stop(a); }
        self.given.set(None);
        let s = a.settings();
        w.set_sports_sport(tr(if p == SportsPart::Games && s.sports_sport == ALL { "All Sports" } else { sport(&s).name() }).into());
        match p {
            SportsPart::Games => { self.due.set(0); self.late_due.set(0); self.tick(a); }
            SportsPart::Teams => self.show_teams(a),
            SportsPart::Competitions => self.show_comps(a),
            SportsPart::Standings => self.show_tables(a),
            SportsPart::Settings => { w.set_sports_settings(self.form.show(crate::settings::sports(&s))); w.set_sports_settings_current(self.form.first()); }
        }
    }
    /// The settings, the playlist or its guide changed.
    pub fn reload(&self, a: &Rc<App>) {
        let (w, s) = (a.win(), a.settings());
        self.tv.borrow_mut().clear();
        self.remind_due.set(0);
        if w.get_page() != Page::Sports { return; }
        if !s.sports_tab { return a.go(a.base()); }
        w.set_sports_sport(tr(if self.part.get() == SportsPart::Games && s.sports_sport == ALL { "All Sports" } else { sport(&s).name() }).into());
        if self.open.borrow().is_some() { return self.draw_game(a); }
        match self.part.get() {
            // A league just followed may not have been asked for yet.
            SportsPart::Games => { self.due.set(0); self.draw(a); self.look_again(a); }
            SportsPart::Teams => self.draw_teams(a),
            SportsPart::Competitions => self.show_comps(a),
            SportsPart::Standings => self.draw_table(a),
            SportsPart::Settings => self.form.update(crate::settings::sports(&s)),
        }
    }
    /// More pictures are here, or there is more room.
    pub fn redraw(&self, a: &Rc<App>) {
        if a.win().get_page() != Page::Sports { return; }
        if self.open.borrow().is_some() { return self.draw_game(a); }
        match self.part.get() { SportsPart::Games => self.draw(a), SportsPart::Teams => self.draw_teams(a), SportsPart::Standings => self.draw_table(a), _ => {} }
    }
    /// Once a second.
    pub fn tick(&self, a: &Rc<App>) {
        let (now, s, w) = (now_ms(), a.settings(), a.win());
        if s.sports_reminders && !s.sports_teams.is_empty() && self.remind_due.get() <= now { self.remind(a); }
        if w.get_page() != Page::Sports || w.get_full() { return; }
        if self.open.borrow().is_some() { if self.game_due.get() <= now { self.ask_game(a); } return; }
        if self.part.get() != SportsPart::Games { return; }
        let moved = self.shown.borrow().as_ref().is_some_and(|k| *k != (game_sports(&s), self.day()));
        if moved || self.due.get() <= now { self.ask_day(a); }
        if self.late_due.get() <= now { self.ask_late(a); }
        self.draw_heroes(a);
        self.draw_pane(a);
        self.ask_lineups(a, now);
    }

    // --- Asking ---

    fn ask_day(&self, a: &Rc<App>) {
        let s = a.settings();
        let (sports, day) = (game_sports(&s), self.day());
        let key = Some((sports.clone(), day));
        let asked = self.asked.get() + 1;
        self.asked.set(asked);
        self.due.set(NEVER);
        if *self.shown.borrow() != key {
            *self.shown.borrow_mut() = key;
            *self.games.borrow_mut() = None;
            *self.pane.borrow_mut() = None;
            self.failed.set(false);
            self.picked.set(false);
            self.firsts.borrow_mut().clear();
            a.win().invoke_top_games();
            self.draw(a);
        }
        if sports.contains(&Sport::F1) { self.ask_drivers(a); }
        let leagues = day_leagues(&sports, &s);
        let now = now_ms();
        // All sports are over 50 leagues: each minute only those playing, or about to.
        let quiet = match &*self.games.borrow() {
            Some(f) if sports.len() > 1 && !f.stale => {
                let on: HashSet<String> = f.value.iter().filter(|g| g.state == GameState::In || g.state == GameState::Pre && g.start < now + 90_000).map(|g| g.league.id()).collect();
                leagues.iter().map(|l| l.id()).filter(|l| !on.contains(l)).collect()
            }
            _ => HashSet::new(),
        };
        let saved = self.games.borrow().is_none();
        a.job(move |e| {
            // The last saved games at once, while the service answers.
            if saved && let Some(f) = e.sports.day(&leagues, day, true, &HashSet::new()) { crate::ui::post(move |a| if a.sports.asked.get() == asked { *a.sports.games.borrow_mut() = Some(f); a.sports.draw(a); a.sports.aim(a); }); }
            let sdb = leagues.iter().any(|l| l.sdb());
            (e.sports.day(&leagues, day, false, &quiet), if sdb { e.sports.limited_until() } else { 0 })
        }, move |a, (got, limited)| {
            let me = &a.sports;
            if me.asked.get() != asked { return; }
            let bad = got.as_ref().is_none_or(|f| f.stale);
            if got.is_some() { *me.games.borrow_mut() = got; }
            me.failed.set(me.games.borrow().is_none());
            let now = now_ms();
            let mut next = wait(me.games.borrow().as_ref().map_or(&[], |f| &f.value), bad, now);
            // Leagues left out by TheSportsDB's limit: as soon as it allows.
            if limited > now { next = next.min(limited - now + 500); }
            me.due.set(now + next);
            me.draw(a);
            me.aim(a);
        });
    }
    /// Whether a game that began yesterday is still on. After noon none is.
    fn ask_late(&self, a: &Rc<App>) {
        self.late_due.set(now_ms() + MINUTE);
        let s = a.settings();
        let sports = game_sports(&s);
        if Local::now().hour() >= 12 { if self.late.take().is_some() { self.draw(a); } return; }
        // Golf and cricket that go on are among today's.
        let l = day_leagues(&sports.iter().copied().filter(|s| !matches!(s, Sport::Golf | Sport::Cricket)).collect::<Vec<_>>(), &s);
        let live = self.late_leagues.borrow().clone();
        a.job(move |e| {
            let today = Local::now().date_naive();
            let quiet = l.iter().map(|l| l.id()).filter(|l| !live.contains(l)).collect();
            let got = e.sports.day(&l, today - Days::new(1), false, &quiet).map_or(vec![], |f| f.value);
            on_since_yesterday(&got, today, &Local).iter().map(|g| g.league.id()).collect::<HashSet<_>>()
        }, move |a, on| {
            let late = (!on.is_empty()).then_some(sports);
            *a.sports.late_leagues.borrow_mut() = on;
            if a.sports.late.replace(late.clone()) != late { a.sports.draw(a); }
        });
    }
    fn ask_drivers(&self, a: &Rc<App>) {
        if self.drivers_asked.replace(true) { return; }
        a.job(|e| e.sports.driver_teams(), |a, r| match r { Ok(t) => { *a.sports.drivers.borrow_mut() = t; a.sports.redraw(a); } Err(_) => a.sports.drivers_asked.set(false) });
    }
    /// The lineups of the games in the big cards, from 90 minutes before kick-off until they are out.
    fn ask_lineups(&self, a: &Rc<App>, now: i64) {
        let all = self.boxed.borrow().clone();
        let at = a.win().get_sports_hero().max(0) as usize;
        let Some(g) = all.get(at).filter(|g| has_lineups(g) && g.timed && g.state == GameState::Pre && g.start - now < 90 * MINUTE).cloned() else { return };
        // Moving along the cards doesn't ask about each one passed.
        let due = *self.lineups.borrow_mut().entry(g.id.clone()).or_insert(Some(now + 1500));
        if due.is_none_or(|t| t > now) { return; }
        self.lineups.borrow_mut().insert(g.id.clone(), Some(now + 2 * MINUTE));
        a.job(move |e| { let out = e.sports.game(&g).is_ok_and(|m| m.value.teams.iter().any(|t| !t.starters.is_empty())); (out, g.id) }, |a, (out, id)| if out { a.sports.lineups.borrow_mut().insert(id, None); a.sports.draw_heroes(a); });
    }
    /// Where `g` is on: known already, or `then` hears when it has been looked for.
    fn look(&self, a: &Rc<App>, g: Game, then: impl FnOnce(&Rc<App>, Vec<OnTv>) + Send + 'static) {
        let known = self.tv.borrow().get(&g.id).filter(|x| now_ms() - x.0 < KEPT).map(|x| x.1.clone());
        if let Some(l) = known { return then(a, l); }
        let id = g.id.clone();
        a.job(move |e| match e.providers.active()? { Some(p) => watch::where_to_watch(&e.db, p, &g, &e.settings(), e.country.as_deref(), &e.language, now_ms()), None => Ok(vec![]) }, move |a, r: imd_core::Result<_>| {
            let l = match r { Ok(l) => { a.sports.tv.borrow_mut().insert(id, (now_ms(), l.clone())); l } Err(e) => { log::warn!("where to watch: {e}"); vec![] } };
            then(a, l);
        });
    }

    // --- The preview ---

    /// What the preview shows by itself: the first followed game a channel shows now, else the first one's score. One picked stays.
    fn aim(&self, a: &Rc<App>) {
        let s = a.settings();
        let games = self.games.borrow().as_ref().map_or(vec![], |f| f.value.clone());
        {
            let mut p = self.pane.borrow_mut();
            if let Some(p) = p.as_mut() && let Some(g) = games.iter().find(|g| g.id == p.game.id) { p.game = g.clone(); }
            if self.picked.get() && p.is_some() { drop(p); return self.draw(a); }
        }
        let now = now_ms();
        let l = followed(&games, &s.sports_teams, &s.sports_leagues, s.sports_team_results);
        if self.pane.borrow().is_none() { *self.pane.borrow_mut() = l.first().map(|g| Pane { game: g.clone(), tv: None, looked: false }); }
        self.draw(a);
        let on: Vec<Game> = l.iter().filter(|g| g.state == GameState::In || g.state == GameState::Pre && g.start - now < 15 * MINUTE).cloned().collect();
        self.try_next(a, on, l.into_iter().next(), self.asked.get());
    }
    fn try_next(&self, a: &Rc<App>, mut on: Vec<Game>, first: Option<Game>, asked: u64) {
        if on.is_empty() {
            let same = self.pane.borrow().as_ref().map(|p| &p.game.id) == first.as_ref().map(|g| &g.id);
            if !same { *self.pane.borrow_mut() = first.map(|game| Pane { game, tv: None, looked: false }); self.draw(a); }
            return;
        }
        let g = on.remove(0);
        self.look(a, g.clone(), move |a, l| {
            let me = &a.sports;
            if me.asked.get() != asked || me.picked.get() { return; }
            match l.into_iter().next().filter(|t| t.live_at(now_ms())) { Some(t) => { *me.pane.borrow_mut() = Some(Pane { game: g, tv: Some(t), looked: true }); me.draw(a); } None => me.try_next(a, on, first, asked) }
        });
    }
    /// Shows `g` there: its score at once, then its channel.
    fn preview(&self, a: &Rc<App>, g: Game, picked: bool) {
        self.picked.set(picked);
        if self.pane.borrow().as_ref().is_some_and(|p| p.game.id == g.id && p.looked) { return self.draw(a); }
        *self.pane.borrow_mut() = Some(Pane { game: g.clone(), tv: None, looked: false });
        self.draw(a);
        self.look(a, g.clone(), move |a, l| {
            if let Some(p) = a.sports.pane.borrow_mut().as_mut().filter(|p| p.game.id == g.id) { (p.tv, p.looked) = (l.into_iter().next(), true); }
            a.sports.draw(a);
        });
    }
    /// The channels changed: the preview's is looked for again.
    fn look_again(&self, a: &Rc<App>) { let p = self.pane.borrow().clone(); if let Some(p) = p.filter(|p| p.looked) { self.pane.borrow_mut().as_mut().unwrap().looked = false; self.preview(a, p.game, self.picked.get()); } }
    /// Back from full screen: the preview has its own channel again.
    pub fn back(&self, a: &Rc<App>) {
        if a.win().get_page() != Page::Sports || !a.play.anything() { return; }
        if self.on_games(a) { self.given.set(a.play.channel()); self.draw_pane(a); } else { a.play.stop(a); }
    }

    // --- Games, drawn ---

    fn draw(&self, a: &Rc<App>) {
        if !self.on_games(a) { return; }
        let (w, s) = (a.win(), a.settings());
        let all: Vec<Game> = self.games.borrow().as_ref().map_or(vec![], |f| f.value.iter().map(|g| self.clean(g, &s)).collect());
        let now = now_ms();
        let mut days: Vec<slint::SharedString> = (0..5).map(|d| match d { 0 => tr("Today").into(), 1 => tr("Tomorrow").into(), _ => day_date(now + d * 86_400_000).into() }).collect();
        // Kept while it is the day shown: its last game may end meanwhile.
        if self.has_late(&s) { days.insert(0, tr("Yesterday").into()); }
        w.set_sports_day((self.offset.get() + self.has_late(&s) as i64) as i32);
        w.set_sports_days(model(days));
        let (none, loaded) = (all.is_empty(), self.games.borrow().is_some());
        w.set_sports_stale(tr(&self.games.borrow().as_ref().filter(|f| f.stale).map_or(String::new(), |f| format!("Updated {}", clock(f.at, &s)))).into());
        let shown = if s.sports_followed_only { followed(&all, &s.sports_teams, &s.sports_leagues, true) } else { all.clone() };
        *self.sections.borrow_mut() = sections(shown, &s.sports_leagues);
        self.rows.notify.reset();
        w.set_sports_empty(tr(if self.failed.get() || !loaded { "" } else if none { "No games on this day." } else { "None of the leagues or teams you follow play on this day" }).into());

        // The box: favourite teams' games, or with none the game looked at below, one on now, or the first.
        let pane = self.pane.borrow().as_ref().map(|p| self.clean(&p.game, &s));
        let heroes: Vec<Game> = followed(&all, &s.sports_teams, &[], s.sports_team_results);
        let followed_any = !heroes.is_empty();
        let l = if followed_any { big(heroes, pane.as_ref().filter(|_| self.picked.get())) } else { pane.clone().or_else(|| all.iter().find(|g| g.state == GameState::In).cloned()).or_else(|| all.first().cloned()).into_iter().collect() };
        // The card of the game picked is the one shown.
        let was = self.boxed.borrow().get(w.get_sports_hero().max(0) as usize).map(|g| g.id.clone());
        let want = pane.as_ref().filter(|_| self.picked.get()).map(|g| g.id.clone()).or(was);
        w.set_sports_hero(l.iter().position(|g| Some(&g.id) == want.as_ref()).unwrap_or(0) as i32);
        w.set_sports_hero_empty(tr(if self.failed.get() { "Scores unavailable right now" } else if !loaded { "Loading…" } else { "No games for your teams or competitions on this day. Pick them in Favourite Teams and Favourite Competitions." }).into());
        *self.boxed.borrow_mut() = l;
        self.draw_heroes(a);
        self.draw_pane(a);
        self.keep_spot(a);
    }
    fn has_late(&self, s: &Settings) -> bool { self.offset.get() < 0 || self.late.borrow().as_ref() == Some(&game_sports(s)) }
    fn across(&self, a: &Rc<App>) -> usize { a.win().get_sports_across().max(2) as usize }
    fn first(&self, a: &Rc<App>, name: &str, len: usize) -> usize { self.firsts.borrow().get(name).copied().unwrap_or(0).min(len.saturating_sub(self.across(a))) }
    fn row(&self, a: &Rc<App>, r: usize) -> Option<GameRow> {
        let l = self.sections.borrow();
        let (name, games) = l.get(r)?;
        let (s, n, from, day) = (a.settings(), self.across(a), self.first(a, name, games.len()), self.day());
        let star = if s.sports_leagues.contains(&games[0].league.id()) { "★ " } else { "" };
        Some(GameRow { title: format!("{star}{}", games[0].league_name).into(), logo: self.badge(a, games[0].league_logo.as_ref(), 64), before: from > 0, after: from + n < games.len(), games: model(games.iter().skip(from).take(n).map(|g| self.card(a, g, day, &s)).collect()) })
    }
    fn card(&self, a: &Rc<App>, g: &Game, day: NaiveDate, s: &Settings) -> GameCard {
        let (status, live) = (status(g, day, s).into(), g.state == GameState::In);
        if let Some(r) = &g.race {
            let leader = r.order.first().filter(|_| g.state != GameState::Pre).map_or(String::new(), |d| format!(" · {}", with_score(&d.short, d)));
            return GameCard { home: r.gp.as_str().into(), away: format!("{}{leader}", r.session_name()).into(), status, live, race: true, ..Default::default() };
        }
        // Two innings leave no room for the name.
        let name = |x: &Side| if x.short_score().contains('&') { x.abbr.as_str().into() } else { x.short.as_str().into() };
        let score = |x: &Side| if g.state == GameState::Pre { "".into() } else { x.short_score().into() };
        GameCard { home: name(&g.home), away: name(&g.away), home_logo: self.badge(a, g.home.logo.as_ref(), 64), away_logo: self.badge(a, g.away.logo.as_ref(), 64), home_score: score(&g.home), away_score: score(&g.away),
            home_mine: follows(&s.sports_teams, g, &g.home), away_mine: follows(&s.sports_teams, g, &g.away), status, live, race: false }
    }
    fn draw_heroes(&self, a: &Rc<App>) {
        let l: Vec<HeroGame> = self.boxed.borrow().iter().map(|g| self.hero(a, g)).collect();
        put(&self.heroes, l);
    }
    fn hero(&self, a: &Rc<App>, g: &Game) -> HeroGame {
        let (s, now) = (a.settings(), now_ms());
        let (home, away) = (follows(&s.sports_teams, g, &g.home), follows(&s.sports_teams, g, &g.away));
        let started = g.state != GameState::Pre;
        let mut h = HeroGame { league: g.league_name.as_str().into(), league_logo: self.badge(a, g.league_logo.as_ref(), 64), home: g.home.name.as_str().into(), away: g.away.name.as_str().into(), home_logo: self.badge(a, g.home.logo.as_ref(), 400), away_logo: self.badge(a, g.away.logo.as_ref(), 400),
            home_mine: home, away_mine: away && !home, away_big: away && !home, started, middle: if started { format!("{} – {}", g.home.short_score(), g.away.short_score()) } else { "v".into() }.into(),
            stacked: started && g.league.sport == Sport::Cricket, home_score: g.home.short_score().into(), away_score: g.away.short_score().into(), ..Default::default() };
        if let Some(r) = &g.race {
            (h.race, h.home, h.away) = (true, r.gp.as_str().into(), r.session_name().into());
            h.drivers = followed_drivers(g, &s.sports_teams, &self.drivers.borrow()).join(" · ").into();
        }
        let (line, ink) = match g.state {
            GameState::Pre if !g.timed => (day_date(g.start), 0),
            GameState::Pre => (format!("{} in {}", if g.race.is_none() && g.league.sport.kicks_off() { "Kick-off" } else { "Starts" }, left(g.start, now)), 0),
            GameState::In => (g.detail.clone(), 1),
            GameState::Post => (g.detail.clone(), 2),
        };
        (h.line, h.ink) = (line.into(), ink);
        if g.state == GameState::Pre && g.timed && has_lineups(g) {
            let out = self.lineups.borrow().get(&g.id) == Some(&None);
            h.small_gold = out;
            h.small = if out { "Lineups announced".into() } else if now < lineups_at(g) { format!("Lineups in {}", left(lineups_at(g), now)).into() } else { "Lineups due any minute".into() };
        }
        if let Some(t) = self.pane.borrow().as_ref().filter(|p| p.game.id == g.id).and_then(|p| p.tv.as_ref()) { h.note = format!("On {}{}", t.channel.name, if t.live_at(now) { String::new() } else { format!(" · {}", clock(t.start, &s)) }).into(); }
        h
    }
    fn draw_pane(&self, a: &Rc<App>) {
        let (w, s, now) = (a.win(), a.settings(), now_ms());
        let Some(p) = self.pane.borrow().clone() else { w.set_sports_pane(GamePane::default()); if a.play.anything() && !w.get_full() { a.play.stop(a); } return };
        let tv = p.tv.as_ref().filter(|t| t.live_at(now));
        if !w.get_full() {
            match tv {
                Some(t) => if self.given.replace(Some(t.channel.id)) != Some(t.channel.id) { a.play.preview(a, t.channel.clone()); },
                None => if self.given.take().is_some() || a.play.anything() { a.play.stop(a); },
            }
        }
        let g = self.clean(&p.game, &s);
        let video = tv.is_some() && a.play.anything();
        let label = match &p.tv {
            _ if tv.is_some() => "Watch Full Screen".into(),
            Some(t) if p.looked => format!("On {} at {}", t.channel.name, clock(t.start, &s)),
            _ if p.looked => "Not on any of your channels right now".into(),
            _ => String::new(),
        };
        let started = g.state != GameState::Pre;
        let mut c = GamePane { shown: true, multi: tv.is_some() && !s.on("simpleMode"), video, framed: !s.sports_preview_fade, label: label.into(), league: g.league_name.as_str().into(), league_logo: self.badge(a, g.league_logo.as_ref(), 64), home: g.home.short.as_str().into(), away: g.away.short.as_str().into(),
            home_logo: self.badge(a, g.home.logo.as_ref(), 128), away_logo: self.badge(a, g.away.logo.as_ref(), 128), middle: middle(&g, &s).into(), detail: if started { g.detail.as_str().into() } else { "".into() }, live: g.state == GameState::In, ..Default::default() };
        if started && g.league.sport == Sport::Cricket { c.long = true; c.middle = format!("{}\n{}", g.home.short_score(), g.away.short_score()).into(); }
        if let Some(r) = &g.race {
            (c.race, c.home, c.away) = (true, r.gp.as_str().into(), r.session_name().into());
            if started { c.middle = "".into(); }
            let mut l: Vec<slint::SharedString> = if started { r.order.iter().take(3).enumerate().map(|(i, d)| with_score(&format!("{}. {}", i + 1, d.name), d).into()).collect() } else { vec![] };
            l.extend(r.matches.iter().take(3).map(|m| m.as_str().into()));
            c.lines = model(l);
        }
        // The lines are a new list each time: only what they say counts.
        let was = w.get_sports_pane();
        if was.lines.iter().eq(c.lines.iter()) { c.lines = was.lines.clone(); }
        if was != c { let frame = was.framed != c.framed; w.set_sports_pane(c); if frame { w.invoke_resized(); } }
    }

    // --- Using Games ---

    /// Puts the highlight there.
    pub fn spot(&self, a: &Rc<App>, r: i32, c: i32) { let w = a.win(); w.set_zone(Zone::Main); w.set_spot_row(r); w.set_spot_col(c); }
    fn at(&self, a: &Rc<App>) -> (i32, i32) { let w = a.win(); (w.get_spot_row(), w.get_spot_col()) }
    /// After the lists changed: still on something.
    fn keep_spot(&self, a: &Rc<App>) {
        let (r, c) = self.at(a);
        let n = self.sections.borrow().len() as i32;
        if r >= 3 { if n == 0 { self.spot_quiet(a, 0, 1) } else { let r = r.min(n + 2); self.spot_quiet(a, r, c.min(self.row_len(a, r) - 1).max(0)) } }
        else if r == 1 { self.spot_quiet(a, 1, c.min(4 + self.has_late(&a.settings()) as i32)) }
        else if r == 2 && c > 0 && self.pane.borrow().is_none() { self.spot_quiet(a, 2, 0) }
        else if r == 2 && c == 2 && !a.win().get_sports_pane().multi { self.spot_quiet(a, 2, 1) }
    }
    fn spot_quiet(&self, a: &Rc<App>, r: i32, c: i32) { let w = a.win(); w.set_spot_row(r); w.set_spot_col(c); }
    fn row_len(&self, a: &Rc<App>, r: i32) -> i32 { self.sections.borrow().get((r - 3).max(0) as usize).map_or(0, |s| s.1.len().min(self.across(a)) as i32) }
    fn game_at(&self, a: &Rc<App>, r: i32, c: i32) -> Option<Game> {
        let id = { let l = self.sections.borrow(); let (name, games) = l.get(r as usize)?; games.get(self.first(a, name, games.len()) + c as usize)?.id.clone() };
        self.games.borrow().as_ref()?.value.iter().find(|g| g.id == id).cloned()
    }
    fn hero_game(&self, a: &Rc<App>) -> Option<Game> {
        let id = self.boxed.borrow().get(a.win().get_sports_hero().max(0) as usize)?.id.clone();
        self.games.borrow().as_ref()?.value.iter().find(|g| g.id == id).cloned().or_else(|| self.pane.borrow().as_ref().map(|p| p.game.clone()).filter(|g| g.id == id))
    }
    /// The mouse or the arrows came to rest on something: its game is previewed a moment later.
    pub fn point(&self, a: &Rc<App>, r: i32, c: i32) {
        if a.win().get_zone() == Zone::Main && self.at(a) == (r, c) { return; }
        self.spot(a, r, c);
        self.rested(a, r, c);
    }
    fn rested(&self, a: &Rc<App>, r: i32, c: i32) {
        self.rest.stop();
        if !a.settings().sports_focus_preview || r < 2 || r == 2 && c > 0 { return; }
        self.rest.start(TimerMode::SingleShot, REST, move || if let Some(a) = app() {
            let me = &a.sports;
            if !me.on_games(&a) || me.at(&a) != (r, c) || a.win().get_menu() || a.win().get_dialog() || a.win().get_full() { return; }
            if r >= 3 { if let Some(g) = me.game_at(&a, r - 3, c) { me.preview(&a, g, true); } }
            // The card of a game picked below stays in the box while it is looked at.
            else if let Some(g) = me.hero_game(&a) { let mine = me.is_mine(&a, &g); if mine { me.preview(&a, g, false); } }
        });
    }
    fn is_mine(&self, a: &Rc<App>, g: &Game) -> bool { g.follows(&a.settings().sports_teams) }
    pub fn click_game(&self, a: &Rc<App>, r: i32, c: i32) {
        self.spot(a, r + 3, c);
        let Some(g) = self.game_at(a, r, c) else { return };
        // Already in the preview: a click there is a click on the preview.
        if self.pane.borrow().as_ref().is_some_and(|p| p.game.id == g.id && p.looked) { return self.open_pane(a); }
        self.preview(a, g, true);
    }
    pub fn open_pane(&self, a: &Rc<App>) {
        let Some(p) = self.pane.borrow().clone() else { return };
        match p.tv.filter(|t| t.live_at(now_ms())) { Some(t) => { self.given.set(Some(t.channel.id)); a.play.live(a, t.channel, true) } None => self.open_game(a, p.game) }
    }
    pub fn add_pane(&self, a: &Rc<App>) { let c = self.pane.borrow().as_ref().and_then(|p| p.tv.clone()).filter(|t| t.live_at(now_ms())); if let Some(t) = c { a.multi.add(a, What::Live(t.channel)); } }
    pub fn open_hero(&self, a: &Rc<App>) { self.spot(a, 2, 0); if let Some(g) = self.hero_game(a) { self.open_game(a, g); } }
    pub fn hero_step(&self, a: &Rc<App>, by: i32) {
        let w = a.win();
        let to = (w.get_sports_hero() + by).clamp(0, (self.boxed.borrow().len() as i32 - 1).max(0));
        w.set_sports_hero(to);
        self.spot(a, 2, 0);
        self.rested(a, 2, 0);
    }
    pub fn slide(&self, a: &Rc<App>, r: i32, by: i32) {
        { let l = self.sections.borrow(); let Some((name, games)) = l.get(r as usize) else { return }; let to = (self.first(a, name, games.len()) as i32 + by * self.across(a) as i32).clamp(0, games.len().saturating_sub(self.across(a)) as i32); self.firsts.borrow_mut().insert(name.clone(), to as usize); }
        self.rows.notify.row_changed(r as usize);
    }
    pub fn open_day(&self, a: &Rc<App>, i: i32) {
        self.spot(a, 1, i);
        self.offset.set(i as i64 - self.has_late(&a.settings()) as i64);
        self.draw(a);
        self.tick(a);
    }
    pub fn open_part(&self, a: &Rc<App>, i: i32) {
        self.spot(a, 0, i);
        let p = match i { 0 => return self.sport_menu(a), 1 => SportsPart::Games, 2 => SportsPart::Teams, 3 => SportsPart::Competitions, 4 => SportsPart::Standings, _ => SportsPart::Settings };
        if p != self.part.get() { self.show_part(a, p); }
    }
    fn sport_menu(&self, a: &Rc<App>) {
        let s = a.settings();
        let all = s.sports_sport == ALL && self.part.get() == SportsPart::Games;
        let pick = |key: &'static str| move |a: &Rc<App>| {
            a.sports.offset.set(0); // the sport picked may have none of yesterday's games on
            let games = key == ALL && a.sports.part.get() != SportsPart::Games;
            a.change(|s| s.sports_sport = key.into());
            // All sports is for Games; the other pages are one sport's.
            let p = if games { SportsPart::Games } else { a.sports.part.get() };
            a.sports.show_part(a, p);
        };
        let now = sport(&s);
        let items = std::iter::once(item("All Sports", all, pick(ALL))).chain(offered(&s).into_iter().map(|x| item(x.name(), !all && x == now, pick(x.key())))).collect();
        let u = a.win().get_u();
        a.open_menu("Sport", (24.0 * u, 92.0 * u), items);
        a.win().set_menu_current(if all { 0 } else { offered(&s).iter().position(|x| *x == now).map_or(0, |i| i as i32 + 1) });
    }
    pub fn hero_menu(&self, a: &Rc<App>, at: (f32, f32)) { self.spot(a, 2, 0); if let Some(g) = self.hero_game(a) { self.menu_of(a, g, at); } }
    pub fn game_menu(&self, a: &Rc<App>, r: i32, c: i32, at: (f32, f32)) { self.spot(a, r + 3, c); if let Some(g) = self.game_at(a, r, c) { self.menu_of(a, g, at); } }
    fn menu_of(&self, a: &Rc<App>, g: Game, at: (f32, f32)) {
        let of = |f: fn(&Sports, &Rc<App>, Game)| { let g = g.clone(); move |a: &Rc<App>| f(&a.sports, a, g.clone()) };
        let mut l: Vec<(String, bool, Do)> = vec![item("Preview", false, of(|m, a, g| m.preview(a, g, true))), item("Stats / All Streams", false, of(|m, a, g| m.open_game(a, g))), item("Choose Channels", false, of(|m, a, g| m.choose(a, g)))];
        // The channel showing it now; one that isn't on yet says so in the preview.
        if !a.settings().on("simpleMode") { l.insert(2, item("Add to Multi-Watch", false, of(|m, a, g| m.look(a, g.clone(), move |a, on| match on.into_iter().next().filter(|t| t.live_at(now_ms())) { Some(t) => a.multi.add(a, What::Live(t.channel)), None => a.sports.preview(a, g, true) })))); }
        // A session has every team in it: those are followed on Favourite Teams.
        if g.race.is_none() { for x in [&g.home, &g.away] {
            let (mine, sport, id, name) = (follows(&a.settings().sports_teams, &g, x), g.league.sport, x.id.clone(), x.name.clone());
            l.push(item(&if mine { format!("Remove {name} from Favourites") } else { format!("Add {name} to Favourites") }, false, move |a| a.change(|s| follow(s, sport, &id, &name, !mine, None))));
        } }
        a.open_menu(&versus(&g), at, l);
    }

    /// Which channels are listed for a game: those found, the user's own, and any other by name.
    fn choose(&self, a: &Rc<App>, g: Game) {
        self.look(a, g.clone(), move |a, on| {
            let t = text("");
            let find: Do = { let (g, t) = (g.clone(), t.clone()); Rc::new(move |a| a.sports.found(a, g.clone(), t.clone())) };
            let on = on.into_iter().map(|o| o.channel).collect();
            a.ask_with("Choose Channels", choose_rows(&g, &t, on, vec![], find.clone()), None, Some(find), Some(Rc::new(move |a| a.sports.look_again(a))));
        });
    }
    /// The channels named as typed, under the game's own.
    fn found(&self, a: &Rc<App>, g: Game, t: crate::ui::Text) {
        let q = t.borrow().trim().to_string();
        let me = g.clone();
        let find: Do = { let t = t.clone(); Rc::new(move |a| a.sports.found(a, g.clone(), t.clone())) };
        thread_local! { static ASKED: RefCell<Option<(crate::ui::Text, Do)>> = const { RefCell::new(None) }; }
        ASKED.set(Some((t, find)));
        a.job(move |e| -> imd_core::Result<_> {
            let Some(p) = e.providers.active()? else { return Ok((vec![], vec![], me)) };
            let s = e.settings();
            let on = watch::where_to_watch(&e.db, p, &me, &s, e.country.as_deref(), &e.language, now_ms())?.into_iter().map(|o| o.channel).collect();
            Ok((on, if q.is_empty() { vec![] } else { search::names(&e.db, &[p], &q, &s)?.channels.items }, me))
        }, |a, r| {
            let Some((t, find)) = ASKED.take() else { return };
            match r { Ok((on, others, g)) => { let at = a.win().get_dialog_current(); let rows = choose_rows(&g, &t, on, others, find); a.dialog_rows(rows, Some(at.max(1))); } Err(e) => a.say(e.to_string()) }
        });
    }

    // --- A game's page ---

    pub fn open_game(&self, a: &Rc<App>, g: Game) {
        let w = a.win();
        if w.get_page() != Page::Sports { a.go(Page::Sports); }
        self.rest.stop();
        if a.play.anything() { a.play.stop(a); }
        self.given.set(None);
        if g.league.sport == Sport::F1 { self.ask_drivers(a); }
        let id = g.id.clone();
        *self.open.borrow_mut() = Some(Open { game: g.clone(), got: None, failed: false, on: vec![], from: self.at(a) });
        self.asked_game.set(self.asked_game.get() + 1);
        put(&self.order, vec![]);
        w.set_game_open(true);
        w.invoke_begin_game();
        self.spot(a, 0, 0);
        self.draw_game(a);
        self.look(a, g, move |a, l| { if let Some(o) = a.sports.open.borrow_mut().as_mut().filter(|o| o.game.id == id) { o.on = l; } a.sports.draw_game(a); });
        self.ask_game(a);
    }
    pub fn close_game(&self, a: &Rc<App>) {
        let Some(o) = self.open.take() else { return };
        self.asked_game.set(self.asked_game.get() + 1);
        a.win().set_game_open(false);
        self.spot(a, o.from.0, o.from.1);
        self.given.set(None);
        self.draw(a);
        self.tick(a);
    }
    fn ask_game(&self, a: &Rc<App>) {
        let Some(g) = self.open.borrow().as_ref().map(|o| o.game.clone()) else { return };
        let asked = self.asked_game.get();
        self.game_due.set(NEVER);
        a.job(move |e| { let r = e.sports.game(&g); (r, g) }, move |a, (r, g)| {
            let me = &a.sports;
            if me.asked_game.get() != asked { return; }
            {
                let mut o = me.open.borrow_mut();
                let Some(o) = o.as_mut() else { return };
                match r { Ok(m) => { o.got = Some(m); o.failed = false; } Err(e) => { log::info!("a game's page: {e}"); o.failed = o.got.is_none(); } }
                let m = o.got.as_ref().map(|m| &m.value);
                let now = now_ms();
                me.game_due.set(now + game_wait(m.and_then(|m| m.game.as_ref()).unwrap_or(&g), m.is_some_and(|m| m.teams.iter().any(|t| !t.starters.is_empty())), now));
            }
            me.draw_game(a);
        });
    }
    fn chips(&self) -> Vec<Vec<Option<ChannelItem>>> {
        let o = self.open.borrow();
        let on: Vec<Option<ChannelItem>> = o.as_ref().map_or(vec![], |o| o.on.iter().map(|t| Some(t.channel.clone())).collect());
        let split = if on.len() < 3 { on.len() } else { on.len().div_ceil(2) };
        let (first, second) = on.split_at(split);
        // Find Another Channel ends the first row.
        let mut l = vec![first.iter().cloned().chain([None]).collect()];
        if !second.is_empty() { l.push(second.to_vec()); }
        l
    }
    pub fn open_chip(&self, a: &Rc<App>, r: i32, c: i32) {
        self.spot(a, r, c);
        match self.chips().get(r as usize).and_then(|l| l.get(c as usize)).cloned() { Some(Some(c)) => a.play.live(a, c, true), Some(None) => a.go(Page::Search), None => {} }
    }
    fn draw_game(&self, a: &Rc<App>) {
        let (w, s, now) = (a.win(), a.settings(), now_ms());
        let chips = self.chips();
        let o = self.open.borrow();
        let Some(o) = o.as_ref() else { return };
        let starts: HashMap<i64, &OnTv> = o.on.iter().map(|t| (t.channel.id, t)).collect();
        w.set_game_watch(model(chips.into_iter().map(|l| WatchRow { chips: model(l.into_iter().map(|c| match c {
            Some(c) => { let t = starts[&c.id]; let live = t.live_at(now); WatchChip { text: if live { c.name } else { format!("{}  {}", c.name, clock(t.start, &s)) }.into(), live } }
            None => WatchChip { text: "🔍 Find Another Channel".into(), live: false },
        }).collect()) }).collect()));
        w.set_game_waiting(o.got.is_none() && !o.failed);
        let m = o.got.as_ref().map(|f| if s.spoiler_free { f.value.spoiler_free() } else { f.value.clone() }).unwrap_or_default();
        let g = m.game.clone().unwrap_or_else(|| self.clean(&o.game, &s));
        let started = g.state != GameState::Pre;
        let mut p = MatchPage { trouble: if o.failed { "Scores unavailable right now".into() } else { "".into() }, football: g.league.sport == Sport::Football, race: g.race.is_some(), league_logo: self.badge(a, g.league_logo.as_ref(), 128), live: g.state == GameState::In,
            when: if started { g.detail.clone() } else if g.timed { format!("{} {}", day_date(g.start), clock(g.start, &s)) } else { day_date(g.start) }.into(), stale: o.got.as_ref().filter(|f| f.stale).map_or(String::new(), |f| format!("Updated {}", clock(f.at, &s))).into(), ..Default::default() };
        if let Some(r) = &g.race {
            let (known, mine) = (self.drivers.borrow(), s.sports_teams.iter().filter(|t| t.starts_with("racing:")).map(|t| favourite_name(t)).collect::<Vec<_>>());
            (p.title, p.session) = (r.gp.as_str().into(), r.session_name().into());
            let l = if !r.matches.is_empty() { r.matches.iter().map(|m| OrderLine { name: m.as_str().into(), ..Default::default() }).collect() } else if !started { vec![] } else {
                r.order.iter().enumerate().map(|(i, d)| {
                    let team = if g.league.sport == Sport::F1 { driver_team(d, &known) } else { None };
                    OrderLine { place: (i + 1).to_string().into(), name: d.name.as_str().into(), flag: self.badge(a, d.flag.as_ref(), 64), right: team.map_or(d.score.clone().unwrap_or_default(), |t| t.team.clone()).into(), right_dim: team.is_some(), mine: team.is_some_and(|t| mine.iter().any(|m| same_team(m, &t.team))) }
                }).collect()
            };
            put(&self.order, l);
            p.order = ModelRc::from(self.order.clone());
        } else if o.got.is_some() {
            let sheets = if m.teams.is_empty() { [&g.home, &g.away].map(|x| TeamSheet { side: x.clone(), ..Default::default() }).to_vec() } else { m.teams.clone() };
            let kits = kit_colours(&g.home, &g.away);
            let kit = |id: &str| colour(if id == g.away.id { kits.1 } else { kits.0 });
            let soon = if now < lineups_at(&g) { "Lineups appear about an hour before kick-off." } else { "Lineups due any minute" };
            p.teams = model(sheets.iter().take(2).map(|t| {
                let x = if t.side.id == g.away.id { &g.away } else { &g.home };
                let lines = if p.football { lineup(t.formation.as_deref(), &t.starters) } else { vec![] };
                let n = lines.len();
                let players: Vec<PitchPlayer> = lines.iter().enumerate().flat_map(|(li, l)| l.iter().enumerate().map(move |(i, q)| PitchPlayer { jersey: q.jersey.as_str().into(), name: format!("{}{}", if q.subbed_out { "↓ " } else { "" }, q.name.split_once(". ").map_or(q.name.as_str(), |x| x.1)).into(), x: (li as f32 + 0.5) / n as f32, y: (i as f32 + 0.5) / l.len() as f32 })).collect();
                let waiting = p.football && !started;
                let kit = kit(&t.side.id);
                MatchTeam { name: t.side.name.as_str().into(), logo: self.badge(a, t.side.logo.as_ref(), 128), score: if started { x.short_score().into() } else { "".into() }, below: x.short_score().contains('&'), overs: x.overs().into(),
                    form: model(t.form.iter().take(5).map(|f| FormLine { result: f.result.as_str().into(), text: format!("{}  {} {}", f.score, f.at_vs, f.opponent).into() }).collect()), kit, dark_digits: is_light(kit), formation: t.formation.clone().unwrap_or_default().into(),
                    note: if !players.is_empty() { "" } else if waiting { soon } else if m.stats.is_empty() { "No stats for this game yet." } else { "" }.into(), players: model(players),
                    subs: model(t.subs.iter().take(10).map(|q| SubPlayer { text: format!("{}{}  {}", if q.subbed_in { "↑ " } else { "" }, q.jersey, q.name).into(), on: q.subbed_in }).collect()) }
            }).collect());
            let n = |t: &str| t.trim().trim_end_matches('%').parse::<f32>().unwrap_or(0.0).max(0.0);
            p.stats = model(m.stats.iter().take(7).map(|x| { let (h, y) = (n(&x.home), n(&x.away)); StatLine { label: x.label.as_str().into(), home: x.home.as_str().into(), away: x.away.as_str().into(), share: if h + y > 0.0 { h / (h + y) } else { 0.5 } } }).collect());
            p.events = model(m.events.iter().map(|e| {
                let (mark, half) = match e.kind { EventKind::KickOff => (EventMark::Half, "Kick-off"), EventKind::HalfTime => (EventMark::Half, "Half-time"), EventKind::SecondHalf => (EventMark::Half, "Second Half"), EventKind::FullTime => (EventMark::Half, "Full Time"),
                    EventKind::Goal => (EventMark::Goal, ""), EventKind::Yellow => (EventMark::Yellow, ""), EventKind::Red => (EventMark::Red, ""), EventKind::Sub => (EventMark::Sub, "") };
                EventLine { minute: e.minute.as_str().into(), mark, who: if half.is_empty() { e.who.first().cloned().unwrap_or_default() } else { half.into() }.into(), off: e.who.get(1).filter(|_| e.kind == EventKind::Sub).cloned().unwrap_or_default().into(), kit: e.team.as_deref().map_or(colour(None), kit) }
            }).collect());
        }
        w.set_game_page(p);
    }

    // --- Reminders ---

    fn remind(&self, a: &Rc<App>) {
        self.remind_due.set(NEVER);
        let s = a.settings();
        let sports: Vec<Sport> = Sport::ALL.iter().copied().filter(|x| s.sports_teams.iter().any(|t| t.starts_with(&format!("{}:", x.key())))).collect();
        let (leagues, teams, done) = (day_leagues(&sports, &s), s.sports_teams.clone(), self.reminded.borrow().clone());
        a.job(move |e| {
            let l = e.sports.day(&leagues, Local::now().date_naive(), false, &HashSet::new()).map_or(vec![], |f| f.value);
            l.into_iter().filter(|g| remindable(g, &teams) && !done.contains(&g.id)).collect::<Vec<_>>()
        }, |a, l| {
            let now = now_ms();
            let (due, next) = reminder(&l, now);
            a.sports.remind_due.set(now + next);
            let Some(g) = due.map(|i| l[i].clone()) else { return };
            a.sports.reminded.borrow_mut().insert(g.id.clone());
            // Looked for first, so Watch is there from the start.
            a.sports.look(a, g.clone(), move |a, on| {
                let (s, c) = (a.settings(), on.into_iter().next().map(|t| t.channel));
                let what = format!("{} v {} starts at {}{}", g.home.name, g.away.name, clock(g.start, &s), c.as_ref().map_or(String::new(), |c| format!(" on {}", c.name)));
                let mut l = vec![info(what)];
                if let Some(c) = c { l.push(button("Watch", "", "", move |a| { a.close_dialog(); a.play.live(a, c.clone(), true); })); }
                l.push(button("Match Details", "", "", move |a| { a.close_dialog(); a.go(Page::Sports); a.sports.open_game(a, g.clone()); }));
                l.push(button("Dismiss", "", "", |a| a.cancel_dialog()));
                a.ask("Reminder", l);
            });
        });
    }

    // --- Favourite teams ---

    /// A cup's teams are its leagues' teams.
    fn team_leagues(&self, s: &Settings) -> Vec<&'static League> { let all: Vec<_> = LEAGUES.iter().filter(|l| l.sport == sport(s)).collect(); let l: Vec<_> = all.iter().copied().filter(|l| !l.cup).collect(); if l.is_empty() { all } else { l } }
    fn show_teams(&self, a: &Rc<App>) {
        let s = a.settings();
        if sport(&s) == Sport::F1 { self.ask_drivers(a); }
        let l = self.team_leagues(&s);
        a.win().set_sports_leagues(model(l.iter().map(|l| l.name.into()).collect()));
        a.win().invoke_show_league(0);
        self.pick_league(a, 0);
        self.spot(a, 0, 2);
    }
    pub fn pick_league(&self, a: &Rc<App>, i: i32) {
        self.spot(a, i + 1, -1);
        let Some(&l) = self.team_leagues(&a.settings()).get(i as usize) else { return };
        a.win().set_sports_league(i);
        *self.league.borrow_mut() = Some(l);
        *self.teams.borrow_mut() = None;
        let asked = self.asked_list.get() + 1;
        self.asked_list.set(asked);
        self.draw_teams(a);
        a.win().invoke_show_team(0);
        a.job(move |e| e.sports.teams(l), move |a, r| {
            if a.sports.asked_list.get() != asked { return; }
            let mut t = r.unwrap_or_else(|e| { log::info!("teams: {e}"); vec![] });
            t.sort_by_key(|t| t.name.to_lowercase());
            *a.sports.teams.borrow_mut() = Some(t);
            a.sports.draw_teams(a);
        });
    }
    fn mine(&self, s: &Settings) -> Vec<String> { let k = format!("{}:", sport(s).key()); s.sports_teams.iter().filter(|t| t.starts_with(&k)).cloned().collect() }
    fn draw_teams(&self, a: &Rc<App>) {
        let (w, s) = (a.win(), a.settings());
        let has = self.league.borrow().is_none_or(|l| l.has_teams());
        w.set_sports_mine(model(self.mine(&s).iter().map(|t| favourite_name(t).into()).collect()));
        w.set_sports_teams_note(tr(if has { "No favourite teams yet: pick a league on the left, then a team." } else { "" }).into());
        w.set_sports_teams_empty(tr(match &*self.teams.borrow() { None => "Loading…", Some(t) if !t.is_empty() => "", _ if has => "Scores unavailable right now", _ => "This sport has no teams to follow." }).into());
        self.team_rows.notify.reset();
    }
    fn team_row(&self, a: &Rc<App>, r: usize) -> Option<TeamLine> {
        let (t, s, n) = (self.teams.borrow(), a.settings(), a.win().get_sports_teams_across().max(1) as usize);
        let (t, sport, known) = (t.as_ref()?, sport(&s), self.drivers.borrow());
        let items = t.get(r * n..t.len().min((r + 1) * n))?.iter().map(|t| {
            let k = team_key(sport, &t.id);
            let note = if sport == Sport::F1 { known.iter().filter(|d| same_team(&d.team, &t.name)).map(|d| format!("{}{}", d.number.as_ref().map_or(String::new(), |n| format!("#{n} ")), d.name)).collect::<Vec<_>>().join(" · ") } else { String::new() };
            TeamPick { name: t.name.as_str().into(), note: note.into(), logo: self.badge(a, t.logo.as_ref(), 64), on: s.sports_teams.iter().any(|f| team_of(f) == k) }
        }).collect();
        Some(TeamLine { items: model(items) })
    }
    pub fn drop_team(&self, a: &Rc<App>, i: i32) {
        let Some(t) = self.mine(&a.settings()).get(i as usize).cloned() else { return };
        a.change(|s| s.sports_teams.retain(|x| *x != t));
        let n = self.mine(&a.settings()).len() as i32;
        if n == 0 { self.spot(a, 2, 0) } else { self.spot(a, 1, i.min(n - 1)) }
    }
    pub fn pick_team(&self, a: &Rc<App>, r: i32, c: i32) {
        self.spot(a, r + 2, c);
        let i = (r * a.win().get_sports_teams_across() + c) as usize;
        let Some(t) = self.teams.borrow().as_ref().and_then(|t| t.get(i).cloned()) else { return };
        let (sport, l) = (sport(&a.settings()), *self.league.borrow());
        let on = a.settings().sports_teams.iter().any(|f| team_of(f) == team_key(sport, &t.id));
        a.change(|s| follow(s, sport, &t.id, &t.name, !on, l));
    }

    // --- Favourite competitions ---

    fn comps(&self, s: &Settings) -> Vec<(&'static str, Vec<&'static League>)> {
        let mut regions: Vec<(Region, Vec<&'static League>)> = vec![];
        for l in LEAGUES.iter().filter(|l| l.sport == sport(s)) { match regions.iter_mut().find(|r| r.0 == l.region) { Some(r) => r.1.push(l), None => regions.push((l.region, vec![l])) } }
        regions.into_iter().flat_map(|(r, l)| l.chunks(2).enumerate().map(|(i, x)| (if i == 0 { r.name() } else { "" }, x.to_vec())).collect::<Vec<_>>()).collect()
    }
    fn show_comps(&self, a: &Rc<App>) {
        let (w, s) = (a.win(), a.settings());
        let mut at = 0.0;
        let l = self.comps(&s).into_iter().enumerate().map(|(i, (heading, l))| {
            // A region begins a little lower.
            if i > 0 && !heading.is_empty() { at += 4.0; }
            let line = CompLine { heading: heading.into(), at, items: model(l.iter().map(|l| CompPick { name: l.name.into(), on: s.sports_leagues.contains(&l.id()) }).collect()) };
            at += if heading.is_empty() { 46.0 } else { 69.0 };
            line
        }).collect();
        w.set_sports_comps(model(l));
        w.set_sports_comps_h(at);
    }
    pub fn pick_comp(&self, a: &Rc<App>, r: i32, c: i32) {
        self.spot(a, r + 1, c);
        let Some(id) = self.comps(&a.settings()).get(r as usize).and_then(|l| l.1.get(c as usize)).map(|l| l.id()) else { return };
        a.change(|s| if s.sports_leagues.contains(&id) { s.sports_leagues.retain(|x| *x != id) } else { s.sports_leagues.push(id) });
    }

    // --- Standings ---

    fn table_leagues(&self, s: &Settings) -> Vec<&'static League> {
        let all: Vec<_> = LEAGUES.iter().filter(|l| l.sport == sport(s) && l.sport != Sport::Cricket && l.table).collect();
        let mine: Vec<_> = all.iter().copied().filter(|l| s.sports_leagues.contains(&l.id())).collect();
        if mine.is_empty() { all } else { mine }
    }
    fn show_tables(&self, a: &Rc<App>) {
        let l = self.table_leagues(&a.settings());
        let was = self.table.borrow().filter(|t| l.contains(t));
        self.show_table(a, was.or(l.first().copied()));
    }
    fn show_table(&self, a: &Rc<App>, l: Option<&'static League>) {
        *self.table.borrow_mut() = l;
        *self.tables.borrow_mut() = None;
        self.last_five.borrow_mut().clear();
        let asked = self.asked_list.get() + 1;
        self.asked_list.set(asked);
        self.draw_table(a);
        a.win().invoke_show_table(0);
        let Some(l) = l else { return };
        a.job(move |e| e.sports.standings(l), move |a, r| {
            if a.sports.asked_list.get() != asked { return; }
            let t = r.unwrap_or_else(|e| { log::info!("standings: {e}"); Fetched { value: vec![], at: 0, stale: false } });
            let ids: Vec<String> = t.value.iter().flat_map(|t| t.rows.iter().map(|r| r.team.id.clone())).collect();
            *a.sports.tables.borrow_mut() = Some(t);
            a.sports.draw_table(a);
            if l.sport == Sport::Football && !ids.is_empty() && !a.settings().spoiler_free {
                a.job(move |e| e.sports.last_five(l, &ids), move |a, f| if a.sports.asked_list.get() == asked { *a.sports.last_five.borrow_mut() = f; a.sports.draw_table(a); });
            }
        });
    }
    fn draw_table(&self, a: &Rc<App>) {
        let (w, s) = (a.win(), a.settings());
        let Some(l) = *self.table.borrow() else { return w.set_sports_table_league("".into()) };
        w.set_sports_table_league(l.name.into());
        let football = l.sport == Sport::Football;
        let cols = columns(l.sport);
        w.set_sports_bold(cols.iter().position(|c| matches!(*c, "points" | "championshipPts" | "winPercent")).map_or(-1, |i| i as i32));
        let t = self.tables.borrow();
        w.set_sports_table_empty(tr(if t.is_none() { "Loading…" } else { "No tables for this sport" }).into());
        let mut out = vec![];
        if let Some(t) = t.as_ref() {
            if t.stale { out.push(TableLine { kind: TableKind::Note, name: format!("Updated {}", clock(t.at, &s)).into(), ..Default::default() }); }
            let heads: Vec<slint::SharedString> = if football { ["P", "W", "D", "L", "GF", "GA", "GD", "Pts"].map(Into::into).to_vec() } else { cols.iter().map(|c| t.value.iter().find_map(|t| t.heads.get(*c)).map_or(*c, |h| h).into()).collect() };
            let five = self.last_five.borrow();
            for table in &t.value {
                if t.value.len() > 1 { out.push(TableLine { kind: TableKind::Title, name: table.name.as_str().into(), ..Default::default() }); }
                let mut heads = heads.clone();
                if football && !s.spoiler_free { heads.push("Last 5".into()); }
                out.push(TableLine { kind: TableKind::Heads, rank: "#".into(), figures: model(heads), ..Default::default() });
                for r in &table.rows {
                    let k = team_key(l.sport, &r.team.id);
                    // "104.285714" is a percentage's worth of noise.
                    let figure = |c: &&str| { let v = r.stats.get(*c).cloned().unwrap_or_default(); if *c == "percentage" { v.split_once('.').map_or(v.clone(), |(a, b)| format!("{a}.{}", &b[..b.len().min(1)])) } else { v }.into() };
                    out.push(TableLine { kind: TableKind::Team, rank: if r.rank > 0 { r.rank.to_string().into() } else { "".into() }, logo: self.badge(a, r.team.logo.as_ref(), 64), name: r.team.name.as_str().into(), figures: model(cols.iter().map(figure).collect()),
                        form: model(if s.spoiler_free { vec![] } else { five.get(&r.team.id).map_or(vec![], |f| f.chars().map(|c| match c { 'W' => 1, 'L' => -1, _ => 0 }).collect()) }), zone: r.zone.map_or(Color::from_argb_u8(0, 0, 0, 0), |z| colour(Some(z))), mine: s.sports_teams.iter().any(|t| team_of(t) == k) });
                }
            }
        }
        put(&self.table_rows, out);
    }
    pub fn pick_table(&self, a: &Rc<App>) {
        self.spot(a, 1, 0);
        let (l, now, u) = (self.table_leagues(&a.settings()), *self.table.borrow(), a.win().get_u());
        a.open_menu("Competition", (24.0 * u, 134.0 * u), l.iter().map(|&l| item(l.name, Some(l) == now, move |a| a.sports.show_table(a, Some(l)))).collect());
        a.win().set_menu_current(l.iter().position(|l| Some(*l) == now).unwrap_or(0) as i32);
    }

    // --- The keyboard ---

    pub fn key(&self, a: &Rc<App>, g: Go, c: char) -> bool {
        if c == '/' { a.go(Page::Search); return true; }
        if self.open.borrow().is_some() { return self.game_key(a, g); }
        let (r, col) = self.at(a);
        if g == Go::Back { if self.part.get() != SportsPart::Games { self.show_part(a, SportsPart::Games); self.spot(a, 0, 1); } else if r > 0 { self.spot(a, 0, 1); a.win().invoke_top_games(); } else { a.go(a.base()); } return true; }
        if r == 0 {
            match g {
                Go::Up => keys::to_top(a), Go::Left => self.spot(a, 0, (col - 1).max(0)), Go::Right => self.spot(a, 0, (col + 1).min(5)), Go::Home => self.spot(a, 0, 0), Go::End => self.spot(a, 0, 5),
                Go::Enter | Go::Other(' ') => self.open_part(a, col),
                Go::Down | Go::PageDown => self.enter_part(a),
                _ => return false,
            }
            return true;
        }
        match self.part.get() { SportsPart::Games => self.games_key(a, g, r, col), SportsPart::Teams => self.teams_key(a, g, r, col), SportsPart::Competitions => self.comps_key(a, g, r, col), SportsPart::Standings => self.table_key(a, g, r), SportsPart::Settings => self.settings_key(a, g) }
    }
    /// Down from the pages.
    fn enter_part(&self, a: &Rc<App>) {
        match self.part.get() {
            SportsPart::Games => self.spot(a, 1, a.win().get_sports_day()),
            SportsPart::Teams => { let l = a.win().get_sports_league(); self.spot(a, l + 1, -1); a.win().invoke_show_league(l); }
            SportsPart::Standings if self.table.borrow().is_none() => {}
            SportsPart::Settings => { a.win().set_sports_settings_current(self.form.first()); a.win().invoke_show_sports_setting(0); self.spot(a, 1, 0) }
            _ => self.spot(a, 1, 0),
        }
    }
    fn games_key(&self, a: &Rc<App>, g: Go, r: i32, c: i32) -> bool {
        let w = a.win();
        let (rows, pane) = (self.sections.borrow().len() as i32, self.pane.borrow().is_some());
        let go = |r: i32, c: i32| { self.point(a, r, c); if r >= 3 { w.invoke_show_game(r - 3); } };
        let to_row = |r: i32| go(r, c.max(0).min(self.row_len(a, r) - 1).max(0));
        match (g, r) {
            (Go::Home, _) => { self.spot(a, 0, 1); w.invoke_top_games(); }
            (Go::End, _) => if rows > 0 { to_row(rows + 2) },
            (Go::Up, 1) => self.spot(a, 0, 1),
            (Go::Down, 1) => go(2, 0),
            (Go::Left | Go::Right, 1) => self.spot(a, 1, (c + if g == Go::Left { -1 } else { 1 }).clamp(0, 4 + self.has_late(&a.settings()) as i32)),
            (Go::Enter | Go::Other(' '), 1) => self.open_day(a, c),
            (Go::Up | Go::Down, 2) if c == 0 && (0..self.boxed.borrow().len() as i32).contains(&(w.get_sports_hero() + if g == Go::Up { -1 } else { 1 })) => self.hero_step(a, if g == Go::Up { -1 } else { 1 }),
            (Go::Up | Go::PageUp, 2) => self.spot(a, 1, w.get_sports_day()),
            (Go::Down | Go::PageDown, 2) => if rows > 0 { go(3, 0) },
            (Go::Left, 2) if c == 2 => go(2, 1),
            (Go::Left, 2) => go(2, 0),
            (Go::Right, 2) => if pane { go(2, if c > 0 && w.get_sports_pane().multi { 2 } else { 1 }) },
            (Go::Enter | Go::Other(' '), 2) => if c == 2 { self.add_pane(a) } else if c == 1 { self.open_pane(a) } else { self.open_hero(a) },
            (Go::Menu, 2) => { let u = w.get_u(); self.hero_menu(a, (300.0 * u, 200.0 * u)) }
            (Go::Up, 3) => { w.invoke_top_games(); go(2, 0) }
            (Go::Up, _) => to_row(r - 1),
            (Go::Down, _) => if r < rows + 2 { to_row(r + 1) },
            (Go::PageUp, _) => to_row((r - 3).max(3)),
            (Go::PageDown, _) => to_row((r + 3).min(rows + 2)),
            (Go::Left | Go::Right, _) => {
                let by = if g == Go::Left { -1 } else { 1 };
                if (0..self.row_len(a, r)).contains(&(c + by)) { go(r, c + by); } else {
                    // One more from beyond the edge.
                    let moved = { let l = self.sections.borrow(); let (name, games) = &l[(r - 3) as usize]; let from = self.first(a, name, games.len()) as i32; let to = (from + by).clamp(0, games.len().saturating_sub(self.across(a)) as i32); self.firsts.borrow_mut().insert(name.clone(), to as usize); to != from };
                    if moved { self.rows.notify.row_changed((r - 3) as usize); self.rested(a, r, c); }
                }
            }
            (Go::Enter | Go::Other(' '), _) => if let Some(x) = self.game_at(a, r - 3, c) { self.preview(a, x, true); self.spot(a, 2, 1); },
            (Go::Menu, _) => { let u = w.get_u(); self.game_menu(a, r - 3, c, (300.0 * u, 380.0 * u)) }
            _ => return false,
        }
        true
    }
    fn teams_key(&self, a: &Rc<App>, g: Go, r: i32, c: i32) -> bool {
        let w = a.win();
        if c < 0 {
            let n = self.team_leagues(&a.settings()).len() as i32;
            let to = match g { Go::Up if r == 1 => { self.spot(a, 0, 2); return true; } Go::Up => r - 1, Go::Down => r + 1, Go::PageUp => r - 8, Go::PageDown => r + 8, Go::Home => 1, Go::End => n,
                Go::Right => { if self.teams.borrow().as_ref().is_some_and(|t| !t.is_empty()) { self.spot(a, 2, 0); w.invoke_show_team(0); } return true; }
                Go::Enter | Go::Other(' ') => { self.pick_league(a, r - 1); return true; }
                _ => return false }.clamp(1, n.max(1));
            self.spot(a, to, -1);
            w.invoke_show_league(to - 1);
            return true;
        }
        let (mine, n, have) = (self.mine(&a.settings()).len() as i32, w.get_sports_teams_across().max(1), self.teams.borrow().as_ref().map_or(0, |t| t.len() as i32));
        let last = (have + n - 1) / n + 1;
        let len = |r: i32| if r == 1 { mine } else { (have - (r - 2) * n).min(n) };
        let to = match g {
            Go::Left if c == 0 => { let l = w.get_sports_league(); self.spot(a, l + 1, -1); w.invoke_show_league(l); return true; }
            Go::Left => (r, c - 1), Go::Right => (r, c + 1),
            Go::Up if r == 1 || r == 2 && mine == 0 => { self.spot(a, 0, 2); return true; }
            Go::Up => (r - 1, c), Go::Down => (r + 1, c), Go::PageUp => ((r - 6).max(2), c), Go::PageDown => (r + 6, c), Go::Home => (2, 0), Go::End => (last, n),
            Go::Enter | Go::Other(' ') => { if r == 1 { self.drop_team(a, c) } else { self.pick_team(a, r - 2, c) } return true; }
            _ => return false,
        };
        let to_r = to.0.clamp(1, last.max(1));
        self.spot(a, to_r, to.1.clamp(0, (len(to_r) - 1).max(0)));
        if to_r >= 2 { w.invoke_show_team(to_r - 2); }
        true
    }
    fn comps_key(&self, a: &Rc<App>, g: Go, r: i32, c: i32) -> bool {
        let w = a.win();
        let l = w.get_sports_comps();
        let n = l.row_count() as i32;
        let to = match g {
            Go::Up if r == 1 => { self.spot(a, 0, 3); return true; }
            Go::Up => (r - 1, c), Go::Down => (r + 1, c), Go::PageUp => (r - 6, c), Go::PageDown => (r + 6, c), Go::Home => (1, 0), Go::End => (n, c), Go::Left => (r, 0), Go::Right => (r, 1),
            Go::Enter | Go::Other(' ') => { self.pick_comp(a, r - 1, c); return true; }
            _ => return false,
        };
        let r = to.0.clamp(1, n.max(1));
        let Some(line) = l.row_data(r as usize - 1) else { return true };
        self.spot(a, r, to.1.min(line.items.row_count() as i32 - 1));
        w.invoke_show_comp(line.at, line.at + if line.heading.is_empty() { 40.0 } else { 63.0 });
        true
    }
    fn table_key(&self, a: &Rc<App>, g: Go, r: i32) -> bool {
        let w = a.win();
        let n = self.table_rows.row_count() as i32;
        let team = |r: i32| self.table_rows.row_data((r - 2).max(0) as usize).is_some_and(|l| l.kind == TableKind::Team);
        if r == 1 && matches!(g, Go::Enter | Go::Other(' ')) { self.pick_table(a); return true; }
        let (mut to, by) = match g { Go::Up if r == 1 => { self.spot(a, 0, 4); return true; } Go::Up => (r - 1, -1), Go::Down => (r + 1, 1), Go::PageUp => (r - 8, -1), Go::PageDown => (r + 8, 1), Go::Home => (1, -1), Go::End => (n + 1, 1), Go::Left | Go::Right | Go::Enter => return true, _ => return false };
        to = to.clamp(1, n + 1);
        // Headings aren't stopped at.
        while to > 1 && to <= n && !team(to) { to += by; }
        if to > 1 && !team(to) { return true; }
        self.spot(a, to, 0);
        w.invoke_show_table(if to <= 3 { 0 } else { to - 2 });
        true
    }
    fn settings_key(&self, a: &Rc<App>, g: Go) -> bool {
        let w = a.win();
        if !keys::form(&self.form, w.get_sports_settings_current(), g, |i, by| self.form.act(a, i, by), |i, _| { w.set_sports_settings_current(i); w.invoke_show_sports_setting(i); }) && g == Go::Up { self.spot(a, 0, 5); }
        true
    }
    fn game_key(&self, a: &Rc<App>, g: Go) -> bool {
        let w = a.win();
        let ((r, c), chips) = (self.at(a), self.chips());
        let row = |r: i32, c: i32| self.spot(a, r, c.clamp(0, chips[r as usize].len() as i32 - 1));
        match g {
            Go::Back => self.close_game(a),
            Go::Up | Go::PageUp if r == 2 => if !w.invoke_scroll_game(if g == Go::Up { -1 } else { -5 }) { row(chips.len() as i32 - 1, c) },
            Go::Down | Go::PageDown if r == 2 => { w.invoke_scroll_game(if g == Go::Down { 1 } else { 5 }); }
            Go::Up => if r > 0 { row(r - 1, c) },
            Go::Down => if r + 1 < chips.len() as i32 { row(r + 1, c) } else { self.spot(a, 2, c) },
            Go::Left if r < 2 => row(r, c - 1),
            Go::Right if r < 2 => row(r, c + 1),
            Go::Enter | Go::Other(' ') if r < 2 => self.open_chip(a, r, c),
            _ => return false,
        }
        true
    }

    /// For `--script`.
    pub fn state(&self, a: &Rc<App>) -> String {
        let w = a.win();
        let names = |m: ModelRc<slint::SharedString>| m.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let spot = format!(" spot={},{}", w.get_spot_row(), w.get_spot_col());
        if w.get_game_open() {
            let p = w.get_game_page();
            let team = |t: MatchTeam| format!("{} {} {} players={} subs={} form={} note={}", t.name, t.score, t.formation, t.players.row_count(), t.subs.row_count(), t.form.row_count(), t.note);
            return format!(" match=[{}] waiting={} trouble=[{}] when=[{}] chips=[{}] teams=[{}] stats={} events={} order={}{spot}", if p.race { format!("{} {}", p.title, p.session) } else { p.teams.iter().map(|t| t.name.to_string()).collect::<Vec<_>>().join(" v ") }, w.get_game_waiting(), p.trouble, p.when,
                w.get_game_watch().iter().map(|r| r.chips.iter().map(|c| format!("{}{}", if c.live { "*" } else { "" }, c.text)).collect::<Vec<_>>().join("|")).collect::<Vec<_>>().join(" / "), p.teams.iter().map(team).collect::<Vec<_>>().join(" / "), p.stats.row_count(), p.events.row_count(), p.order.row_count());
        }
        let on = |l: Vec<String>, at: i32| l.into_iter().enumerate().map(|(i, t)| if i as i32 == at { format!("*{t}") } else { t }).collect::<Vec<_>>().join("|");
        format!(" part={:?} sport=[{}] match=none{spot}", self.part.get(), w.get_sports_sport()) + &match self.part.get() {
            SportsPart::Games => {
                let p = w.get_sports_pane();
                let games = |r: GameRow| format!("{}{}: {}{}", if r.before { "◂" } else { "" }, r.title, r.games.iter().map(|g| format!("{} {}-{} {} {}", g.home, g.home_score, g.away_score, g.away, g.status)).collect::<Vec<_>>().join(", "), if r.after { " ▸" } else { "" });
                format!(" days=[{}] stale=[{}] box={}/{} [{}] pane=[{} {} {} v {} {}] games=[{}] empty=[{}]", on(names(w.get_sports_days()), w.get_sports_day()), w.get_sports_stale(), w.get_sports_hero(), self.heroes.row_count(),
                    self.heroes.iter().map(|h| format!("{} {} {} {}", h.home, h.middle, h.away, h.line)).collect::<Vec<_>>().join(" / "), if p.video { "video" } else { "card" }, p.label, p.home, p.away, p.middle, w.get_sports_rows().iter().map(games).collect::<Vec<_>>().join(" / "), w.get_sports_empty())
            }
            SportsPart::Teams => format!(" leagues=[{}] mine=[{}] teams=[{}] empty=[{}]", on(names(w.get_sports_leagues()), w.get_sports_league()), names(w.get_sports_mine()).join("|"), w.get_sports_teams().iter().flat_map(|l| l.items.iter().map(|t| format!("{}{}", if t.on { "★" } else { "" }, t.name)).collect::<Vec<_>>()).collect::<Vec<_>>().join("|"), w.get_sports_teams_empty()),
            SportsPart::Competitions => format!(" comps=[{}]", w.get_sports_comps().iter().flat_map(|l| std::iter::once(l.heading.to_string()).filter(|h| !h.is_empty()).chain(l.items.iter().map(|t| format!("{}{}", t.name, if t.on { "[on]" } else { "" }))).collect::<Vec<_>>()).collect::<Vec<_>>().join("|")),
            SportsPart::Standings => format!(" table=[{}: {}] empty=[{}]", w.get_sports_table_league(), self.table_rows.iter().map(|l| format!("{} {} {}", l.rank, l.name, names(l.figures).join(" "))).collect::<Vec<_>>().join("|"), w.get_sports_table_empty()),
            SportsPart::Settings => format!(" at={} rows={}", w.get_sports_settings_current(), self.form.len()),
        }
    }
}

/// Follows a team, or no longer. `league`: the one it was picked in; if it only shows once followed, it is too.
fn follow(s: &mut Settings, sport: Sport, id: &str, name: &str, on: bool, league: Option<&League>) {
    let k = team_key(sport, id);
    s.sports_teams.retain(|t| team_of(t) != k);
    if !on { return; }
    s.sports_teams.push(favourite_key(sport, id, name));
    if let Some(l) = league.filter(|l| l.opt_in).map(|l| l.id()).filter(|l| !s.sports_leagues.contains(l)) { s.sports_leagues.push(l); }
}

fn choose_rows(g: &Game, t: &crate::ui::Text, on: Vec<ChannelItem>, others: Vec<ChannelItem>, find: Do) -> Vec<Row> {
    let mut l = vec![info(versus(g)), field("Another channel", "Its name, then Enter", false, t), button("Find", "", "", move |a| find(a))];
    let shown: HashSet<i64> = on.iter().map(|c| c.id).collect();
    for (c, is) in on.into_iter().map(|c| (c, true)).chain(others.into_iter().filter(|c| !shown.contains(&c.id)).map(|c| (c, false))) {
        let (g, t, id) = (g.clone(), t.clone(), c.id);
        l.push(switch(c.name, "", is, move |a, _| {
            let (g2, g3, t) = (g.clone(), g.clone(), t.clone());
            a.sports.tv.borrow_mut().remove(&g.id);
            thread_local! { static TYPED: RefCell<Option<crate::ui::Text>> = const { RefCell::new(None) }; }
            TYPED.set(Some(t));
            a.job(move |e| match e.providers.active()? { Some(p) => watch::toggle(&e.db, p, &g2, id, &e.settings(), e.country.as_deref(), &e.language, now_ms()), None => Ok(()) }, move |a, r: imd_core::Result<()>| {
                if let Err(e) = r { a.say(e.to_string()); }
                if let Some(t) = TYPED.take() { a.sports.found(a, g3, t); }
            });
        }));
    }
    l.push(button("Done", "", "", |a| a.cancel_dialog()));
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    const H: i64 = 60 * MINUTE;
    fn game(id: &str, league_: &str, start: i64, state: GameState) -> Game {
        let side = |id: &str| Side { id: id.into(), name: format!("Team {id}"), short: format!("T{id}"), score: Some("1".into()), ..Default::default() };
        Game { id: id.into(), league: league(league_).unwrap(), league_name: league(league_).unwrap().name.into(), league_logo: None, start, state, detail: "63'".into(), home: side("1"), away: side("2"), race: None, series: None, timed: true }
    }

    #[test] fn time_left() {
        assert_eq!((left(3 * H + 52 * MINUTE + 15_000, 0), left(53 * H, 0), left(0, H)), ("3:52:15".into(), "2d 5h".into(), "0:00:00".into()));
    }
    #[test] fn a_card_says_when_it_is_or_how_it_stands() {
        let s = Settings { clock_24h: true, ..Default::default() };
        let day = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap();
        let at = Local.from_local_datetime(&day.and_hms_opt(19, 45, 0).unwrap()).unwrap().timestamp_millis();
        let mut g = game("g", "soccer/eng.1", at, GameState::Pre);
        assert_eq!(status(&g, day, &s), "19:45");
        assert_eq!(status(&g, day - Days::new(1), &s), "Tue 19:45");
        g.timed = false;
        assert_eq!(status(&g, day, &s), "Tue");
        g.state = GameState::In;
        assert_eq!(status(&g, day, &s), "63'");
        g = Game { detail: "6-4 3-2".into(), league: league("tennis/atp").unwrap(), ..g };
        assert_eq!(status(&g, day, &s), "3-2");
        assert_eq!(status(&Game { state: GameState::Post, ..g }, day, &s), "Final");
    }
    #[test] fn asked_again_when_something_may_have_changed() {
        let g = |start, state| game("g", "soccer/eng.1", start, state);
        assert_eq!(wait(&[g(0, GameState::In), g(9 * H, GameState::Pre)], false, H), MINUTE);
        assert_eq!(wait(&[], true, 0), MINUTE);
        assert_eq!((wait(&[g(H + 5 * MINUTE, GameState::Pre)], false, H), wait(&[g(9 * H, GameState::Pre)], false, H), wait(&[g(0, GameState::Post)], false, H)), (5 * MINUTE + 30_000, 15 * MINUTE, 15 * MINUTE));
        assert_eq!((game_wait(&g(2 * H, GameState::Pre), false, H), game_wait(&g(2 * H, GameState::Pre), true, H), game_wait(&g(0, GameState::In), true, H)), (2 * MINUTE, 15 * MINUTE, MINUTE));
    }
    #[test] fn reminds_five_minutes_before() {
        let g = |start| game("g", "soccer/eng.1", start, GameState::Pre);
        assert_eq!(reminder(&[g(3 * H), g(H + 4 * MINUTE)], H), (Some(1), 30 * MINUTE));
        assert_eq!(reminder(&[g(H + 25 * MINUTE)], H), (None, 20 * MINUTE));
        assert_eq!(reminder(&[], H), (None, 30 * MINUTE));
    }
    #[test] fn the_box_and_the_list() {
        let g = |id: &str, l: &str, s| game(id, l, 0, s);
        let ids = |l: &[Game]| l.iter().map(|g| g.id.clone()).collect::<Vec<_>>();
        let (a, b) = (g("a", "soccer/eng.1", GameState::Post), g("b", "soccer/eng.2", GameState::In));
        assert_eq!(ids(&big(vec![a.clone()], Some(&b))), ["a", "b"]);
        assert_eq!(ids(&big(vec![a.clone()], Some(&a))), ["a"]);
        assert!(big(vec![], Some(&b)).is_empty(), "with no favourite playing the box has its own rule");
        let l = sections(vec![a, g("c", "soccer/eng.1", GameState::In), b], &["soccer/eng.2".into()]);
        assert_eq!(l.iter().map(|s| ids(&s.1)).collect::<Vec<_>>(), [vec!["b"], vec!["c", "a"]]);
    }
    #[test] fn following_a_team() {
        let mut s = Settings { sports_teams: vec!["soccer:1:Old Name".into()], sports_leagues: vec![], ..Default::default() };
        let asked = LEAGUES.iter().find(|l| l.opt_in && l.sport == Sport::Football).unwrap();
        follow(&mut s, Sport::Football, "1", "New Name", true, Some(asked));
        assert_eq!((s.sports_teams.clone(), s.sports_leagues.clone()), (vec!["soccer:1:New Name".to_string()], vec![asked.id()]));
        follow(&mut s, Sport::Football, "1", "New Name", false, None);
        assert!(s.sports_teams.is_empty() && s.sports_leagues.len() == 1);
    }
    #[test] fn kit_digits_can_be_read() { assert!(is_light(colour(Some(0xFFFFFF))) && !is_light(colour(Some(0x0000FF))) && !is_light(colour(None))); }
}
