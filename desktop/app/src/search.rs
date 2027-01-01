//! Search over everything (1.5's SearchScreen): channels, films, series and the guide, a row of tiles for each.
use crate::tr::tr;
use crate::{Hit, HitKind, HitRow, Page, Zone, keys::Go, ui::{App, clock}, vod::model};
use imd_core::{db::rows::ProgrammeRow, lists::{ChannelItem, VodItem}, model::Kind, now_ms, search::{self, GuideHit, Results}, settings::Settings};
use slint::Timer;
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};

/// Tiles shown of what is on today, and of later.
const CAP: usize = 50;

#[derive(Clone)]
enum Found { Channel(ChannelItem), Title(VodItem, Kind), Programme(Box<GuideHit>) }
struct Line { kind: HitKind, group: &'static str, title: String, none: &'static str, items: Vec<Found> }

#[derive(Default)]
pub struct Search {
    typed: Timer,
    asked: Cell<u64>,
    /// The search whose whole answer is shown.
    full: Cell<u64>,
    query: RefCell<String>,
    lines: RefCell<Vec<Line>>,
    /// Someone of that name and their titles in the playlists, for the search of that number.
    person: RefCell<Option<(u64, String, Vec<(VodItem, Kind)>)>>,
    /// More than one playlist is searched, so each result names its own.
    many: Cell<bool>,
    /// Where the keys were in each row.
    cols: RefCell<Vec<i32>>,
}

/// "Channels  12", "Movies  50 of 312".
fn heading(t: &str, shown: usize, total: usize) -> String { if total > shown { format!("{t}  {shown} of {total}") } else { format!("{t}  {total}") } }
/// "On Now", "21:00" today, else "Sat 22/11 21:00".
fn when(start: i64, stop: i64, now: i64, s: &Settings) -> String {
    use chrono::{Local, TimeZone};
    if start <= now && now < stop { return tr("On Now"); }
    let day = |ms| Local.timestamp_millis_opt(ms).single();
    match (day(start), day(now)) { (Some(d), Some(n)) if d.date_naive() != n.date_naive() => format!("{} {}", crate::tr::date(&d, "%a %-d/%-m"), clock(start, s)), _ => clock(start, s) }
}
/// How high a row is, in 1.5's units.
fn height(l: &Line, many: bool) -> f32 {
    let tiles = if l.items.is_empty() { 31.0 } else { match l.kind { HitKind::Channel | HitKind::Now | HitKind::Multi => 139.0, HitKind::Programme => 122.0, HitKind::Title => if many { 237.0 } else { 221.0 } } };
    (if l.group.is_empty() { 0.0 } else { 42.0 }) + 34.0 + tiles
}

impl Search {
    pub fn typed(&self, a: &Rc<App>, q: &str) {
        *self.query.borrow_mut() = q.into();
        self.asked.set(self.asked.get() + 1);
        if q.trim().is_empty() { self.typed.stop(); self.lines.borrow_mut().clear(); return self.draw(a, true); }
        self.typed.start(slint::TimerMode::SingleShot, Duration::from_millis(300), || { if let Some(a) = crate::ui::app() { a.search.run(&a); } });
    }
    /// Something was hidden, renamed or updated: the same search again.
    pub fn reload(&self, a: &Rc<App>) { if !self.query.borrow().trim().is_empty() { self.asked.set(self.asked.get() + 1); self.run(a); } }
    fn run(&self, a: &Rc<App>) {
        let (asked, q) = (self.asked.get(), self.query.borrow().clone());
        let find = |guide: bool| {
            let q = q.clone();
            a.job(move |e| -> imd_core::Result<Option<(Results, bool)>> {
                let Some(active) = e.providers.active()? else { return Ok(None) };
                // Live's playlists cover the others: a playlist without films gives none.
                let mut l = e.providers.in_use(active, Kind::Live)?;
                for k in [Kind::Movie, Kind::Series] { for p in e.providers.in_use(active, k)? { if !l.contains(&p) { l.push(p); } } }
                let s = e.settings();
                (if guide { search::search(&e.db, &l, &q, &s, now_ms()) } else { search::names(&e.db, &l, &q, &s) }).map(|r| Some((r, l.len() > 1)))
            }, move |a, r| {
                if a.search.asked.get() != asked { return; }
                match r { Ok(r) => { let (r, many) = r.unwrap_or_default(); a.search.many.set(many); a.search.found(a, r, guide) } Err(e) => a.say(e.to_string()) }
            });
        };
        // The names come at once; the guide takes longer.
        find(false);
        find(true);
        if a.more.on(a) {
            a.job(move |e| { let (id, name) = e.tmdb.person(&q)?; Some((name, e.titles_named(&e.tmdb.titles_with(id, false)))) }, move |a, r| {
                let s = &a.search;
                if s.asked.get() != asked { return; }
                *s.person.borrow_mut() = r.filter(|r| !r.1.is_empty()).map(|(name, l)| (asked, name, l));
                s.with_person();
                s.draw(a, false);
            });
        }
    }
    fn found(&self, a: &Rc<App>, r: Results, all: bool) {
        // Finished out of turn: the fuller answer is already shown.
        if !all && self.full.get() == self.asked.get() { return; }
        // The same words again keep the place; the guide's rows only follow the names'.
        let again = all;
        if all { self.full.set(self.asked.get()); }
        *self.lines.borrow_mut() = lines(r, all, now_ms());
        self.with_person();
        self.draw(a, !again);
    }
    /// Their row after the series; the highlight stays on what it was on.
    fn with_person(&self) {
        let (p, mut l) = (self.person.borrow(), self.lines.borrow_mut());
        let Some((_, name, titles)) = p.as_ref().filter(|p| p.0 == self.asked.get()) else { return };
        if l.is_empty() || l.iter().any(|x| x.title.starts_with("With ")) { return; }
        l.insert(3, Line { kind: HitKind::Title, group: "", title: heading(&format!("With {name}"), titles.len(), titles.len()), none: "", items: titles.iter().map(|(x, k)| Found::Title(x.clone(), *k)).collect() });
        if let Some(a) = crate::ui::app() && a.win().get_hit_row() >= 3 { let r = a.win().get_hit_row(); a.win().set_hit_row(r + 1); self.cols.borrow_mut().insert(3, 0); }
    }
    pub fn first(&self) -> Option<usize> { self.lines.borrow().iter().position(|l| !l.items.is_empty()) }

    fn draw(&self, a: &Rc<App>, new: bool) {
        let (w, s, many, now) = (a.win(), a.settings(), self.many.get(), now_ms());
        let from = |p: i64| if many { a.playlist(p).0 } else { String::new() };
        let mut at = 0.0;
        let rows: Vec<HitRow> = self.lines.borrow().iter().map(|l| {
            let h = height(l, many);
            let tiles = l.items.iter().map(|f| match f {
                Found::Channel(c) => {
                    let p = a.images.get(imd_core::logos::shown_all(&c.logos, &s.logo_order), (280, 120));
                    let sub = [c.number.filter(|_| s.show_channel_numbers).map(|n| n.to_string()).unwrap_or_default(), from(c.provider_id)].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("  ·  ");
                    Hit { title: c.name.as_str().into(), sub: sub.into(), has_picture: p.is_some(), picture: p.unwrap_or_default(), ..Default::default() }
                }
                Found::Title(x, k) => { let p = a.vod.picture(a, x); Hit { score: a.more.score(a, x, *k).into(), title: x.name.as_str().into(), sub: from(x.provider_id).into(), has_picture: p.is_some(), picture: p.unwrap_or_default(), ..Default::default() } }
                Found::Programme(h) => {
                    let list = from(h.channel.provider_id);
                    let line = h.episode_num.clone().unwrap_or_else(|| h.desc.as_deref().unwrap_or("").lines().next().unwrap_or("").into());
                    Hit { title: h.title.as_str().into(), sub: if list.is_empty() { h.channel.name.clone() } else { format!("{}  ·  {list}", h.channel.name) }.into(), line: line.into(), time: when(h.start, h.stop, now, &s).into(), ..Default::default() }
                }
            }).collect();
            at += h;
            HitRow { kind: l.kind, group: tr(l.group).into(), title: tr(&l.title).into(), none: tr(l.none).into(), tiles: model(tiles), at: at - h, h, ..Default::default() }
        }).collect();
        if new { self.cols.borrow_mut().clear(); w.set_hit_row(-1); w.set_hit_col(0); w.invoke_top_hits(); }
        w.set_hits(model(rows));
        if w.get_hit_row() >= 0 { self.go_to(a, w.get_hit_row() as usize, w.get_hit_col()); }
    }
    /// Pictures have come.
    pub fn arrived(&self, a: &Rc<App>) { self.draw(a, false); }

    fn go_to(&self, a: &Rc<App>, r: usize, c: i32) {
        let (from, to, c) = {
            let l = self.lines.borrow();
            let Some(line) = l.get(r) else { return };
            let from: f32 = l[..r].iter().map(|l| height(l, self.many.get())).sum();
            (from, from + height(line, self.many.get()), c.clamp(0, (line.items.len() as i32 - 1).max(0)))
        };
        let mut cols = self.cols.borrow_mut();
        if cols.len() <= r { cols.resize(r + 1, 0); }
        cols[r] = c;
        let w = a.win();
        w.set_hit_row(r as i32);
        w.set_hit_col(c);
        w.invoke_show_hit(from, to);
    }
    /// Out of the field: the first tile, the top bar or the page before.
    pub fn leave(&self, a: &Rc<App>, by: i32) {
        a.win().invoke_take_keys();
        match by { 0 => a.go(a.base()), 1.. => if let Some(r) = self.first() { self.go_to(a, r, 0) }, _ => crate::keys::to_top(a) }
    }
    fn type_on(&self, a: &Rc<App>) { a.win().set_hit_row(-1); a.win().invoke_type_search(); }
    /// The film's page or the channel is left: the result again.
    pub fn back(&self, a: &Rc<App>) {
        let w = a.win();
        let (r, c) = (w.get_hit_row(), w.get_hit_col());
        a.go(Page::Search);
        if r >= 0 { w.invoke_take_keys(); self.go_to(a, r as usize, c); }
    }
    pub fn key(&self, a: &Rc<App>, g: Go, c: char) -> bool {
        let w = a.win();
        let (r, at) = (w.get_hit_row(), w.get_hit_col());
        if r < 0 {
            match g { Go::Back => a.go(a.base()), Go::Up => crate::keys::to_top(a), Go::Down => if let Some(r) = self.first() { self.go_to(a, r, 0) }, _ => { w.invoke_type_search(); return matches!(g, Go::Enter); } }
            return true;
        }
        let next = |by: i32| { let l = self.lines.borrow(); let mut i = r + by; while let Some(x) = usize::try_from(i).ok().and_then(|i| l.get(i)) { if !x.items.is_empty() { return Some(i as usize); } i += by; } None };
        let col = |r: usize| self.cols.borrow().get(r).copied().unwrap_or(0);
        match g {
            Go::Up => match next(-1) { Some(r) => self.go_to(a, r, col(r)), None => { w.invoke_top_hits(); self.type_on(a) } },
            Go::Down => if let Some(r) = next(1) { self.go_to(a, r, col(r)) },
            Go::Left => self.go_to(a, r as usize, at - 1),
            Go::Right => self.go_to(a, r as usize, at + 1),
            Go::PageUp => self.go_to(a, r as usize, at - 5),
            Go::PageDown => self.go_to(a, r as usize, at + 5),
            Go::Home => self.go_to(a, r as usize, 0),
            Go::End => self.go_to(a, r as usize, i32::MAX),
            Go::Enter | Go::Other(' ') => self.open(a, r, at),
            Go::Menu => self.menu(a, r, at, (120.0, 160.0)),
            Go::Back => self.type_on(a),
            Go::Other(_) if c != '\0' => { w.invoke_type_search(); return false; }
            _ => return false,
        }
        true
    }

    fn at(&self, r: i32, c: i32) -> Option<Found> { self.lines.borrow().get(r as usize)?.items.get(c as usize).cloned() }
    /// Over: its catch-up. On now: the channel. Later: what it is.
    pub fn open(&self, a: &Rc<App>, r: i32, c: i32) {
        let Some(f) = self.at(r, c) else { return };
        a.win().invoke_take_keys();
        a.win().set_zone(Zone::Main);
        self.go_to(a, r as usize, c);
        match f {
            Found::Channel(c) => a.play.live(a, c, true),
            Found::Title(x, k) => { a.go(if k == Kind::Movie { Page::Movies } else { Page::Series }); a.vod.show_from(a, x, k, Page::Search); }
            Found::Programme(h) => {
                let p = programme(&h);
                let now = now_ms();
                if p.stop <= now { a.play.catch_up(a, h.channel, p, 0) } else if p.start <= now { a.play.live(a, h.channel, true) } else { a.live.about(a, &h.channel, &p) }
            }
        }
    }
    pub fn menu(&self, a: &Rc<App>, r: i32, c: i32, at: (f32, f32)) {
        let Some(f) = self.at(r, c) else { return };
        a.win().invoke_take_keys();
        self.go_to(a, r as usize, c);
        match f { Found::Channel(c) => a.live.menu_of(a, c, None, at), Found::Programme(h) => { let p = programme(&h); a.live.menu_of(a, h.channel, Some(p), at) }, Found::Title(..) => {} }
    }

    /// For tests.
    pub fn state(&self, a: &Rc<App>) -> String {
        let w = a.win();
        let l = self.lines.borrow();
        let name = |f: &Found| match f { Found::Channel(c) => c.name.clone(), Found::Title(x, _) => x.name.clone(), Found::Programme(h) => format!("{} on {}", h.title, h.channel.name) };
        format!(" query={} results=[{}] at={},{} on=[{}]", w.get_query(), l.iter().map(|l| format!("{}{}: {}", if l.group.is_empty() { String::new() } else { format!("{} / ", l.group) }, l.title, if l.items.is_empty() { l.none.into() } else { l.items.iter().take(3).map(name).collect::<Vec<_>>().join("|") })).collect::<Vec<_>>().join(" ; "),
            w.get_hit_row(), w.get_hit_col(), self.at(w.get_hit_row(), w.get_hit_col()).as_ref().map(name).unwrap_or_default())
    }
}

/// Its id says only that the guide has it.
fn programme(h: &GuideHit) -> ProgrammeRow { ProgrammeRow { id: 1, start: h.start, stop: h.stop, title: h.title.clone(), desc: h.desc.clone(), episode_num: h.episode_num.clone(), icon: h.icon.clone(), age_rating: h.age_rating, ..Default::default() } }

/// `all`: the guide has been searched too.
fn lines(r: Results, all: bool, now: i64) -> Vec<Line> {
    use chrono::{Local, TimeZone};
    let line = |kind, group, t: &str, none: &'static str, total: usize, items: Vec<Found>| Line { kind, group, title: heading(t, items.len(), total), none, items };
    let hit = |h: GuideHit| Found::Programme(Box::new(h));
    let titles = |l: Vec<VodItem>, k: Kind| l.into_iter().map(|x| Found::Title(x, k)).collect();
    let mut out = vec![
        line(HitKind::Channel, "", "Channels", "No channels found", r.channels.total, r.channels.items.into_iter().map(Found::Channel).collect()),
        line(HitKind::Title, "", "Movies", "No movies found", r.movies.total, titles(r.movies.items, Kind::Movie)),
        line(HitKind::Title, "", "Series", "No series found", r.series.total, titles(r.series.items, Kind::Series)),
    ];
    let midnight = Local.timestamp_millis_opt(now).single().and_then(|t| (t.date_naive() + chrono::Days::new(1)).and_hms_opt(0, 0, 0)).and_then(|t| Local.from_local_datetime(&t).earliest()).map_or(i64::MAX, |t| t.timestamp_millis());
    let (today, later): (Vec<_>, Vec<_>) = r.programmes.into_iter().partition(|h| h.start < midnight);
    let none = if all { "No programmes found" } else { "Searching…" };
    for (group, t, l) in [("TV Guide (EPG)", "Today", today), ("", "Later", later)] { let n = l.len(); out.push(line(HitKind::Programme, group, t, none, n, l.into_iter().take(CAP).map(hit).collect())); }
    if !r.past.items.is_empty() { out.push(line(HitKind::Programme, "", "Catch-Up", none, r.past.total, r.past.items.into_iter().map(hit).collect())); }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn headings_and_times() {
        assert_eq!((heading("Channels", 12, 12), heading("Channels", 50, 312)), ("Channels  12".into(), "Channels  50 of 312".into()));
        use chrono::{Local, TimeZone};
        let s = Settings { clock_24h: true, ..Default::default() };
        let t = |d, h| Local.with_ymd_and_hms(2026, 11, d, h, 0, 0).unwrap().timestamp_millis();
        assert_eq!((when(t(21, 20), t(21, 22), t(21, 21), &s), when(t(21, 22), t(21, 23), t(21, 21), &s), when(t(22, 21), t(22, 22), t(21, 21), &s)), ("On Now".into(), "22:00".into(), "Sun 22/11 21:00".into()));
    }
    #[test] fn the_guide_is_split_at_midnight() {
        use chrono::{Local, TimeZone};
        let t = |d, h| Local.with_ymd_and_hms(2026, 11, d, h, 0, 0).unwrap().timestamp_millis();
        let h = |start| GuideHit { channel: Default::default(), title: "x".into(), desc: None, episode_num: None, start, stop: start + 1, age_rating: None, icon: None };
        let l = lines(Results { programmes: vec![h(t(21, 23)), h(t(22, 0)), h(t(23, 5))], ..Default::default() }, true, t(21, 20));
        assert_eq!(l.iter().map(|l| (l.title.as_str(), l.items.len())).collect::<Vec<_>>(), [("Channels  0", 0), ("Movies  0", 0), ("Series  0", 0), ("Today  1", 1), ("Later  2", 2)]);
        assert_eq!(height(&l[3], false) - height(&l[4], false), 42.0, "the guide's heading");
    }
}
