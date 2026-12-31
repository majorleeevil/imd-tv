//! Home, as 1.5's HomeScreen.kt has it: rows of what to watch under the guide's own preview.
use crate::tr::tr;
use crate::{Hit, HitKind, HitRow, Page, keys::Go, live::put, ui::{App, app, clock, day, item}, vod::model};
use imd_core::{db::rows::ProgrammeRow, epg::guide::CatchUpLeft, home::{self, Card, Row}, lists::{self, ChannelItem}, model::Kind, now_ms, sports::Game};
use slint::{ModelRc, Timer, TimerMode, VecModel};
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};

#[derive(Default)]
pub struct Home {
    asked: Cell<u64>,
    read: Cell<bool>,
    rows: RefCell<Vec<Row>>,
    /// Games in progress: what makes a programme sport that is on.
    playing: RefCell<Vec<Game>>,
    /// Where the keys were in each row.
    cols: RefCell<Vec<i32>>,
    /// Until something is pressed the first card stays the one, as rows come in.
    used: Cell<bool>,
    shown: Rc<VecModel<HitRow>>,
    rest: Timer,
    /// The card rested on is also on in UHD: its place, and the channels.
    uhd: RefCell<Option<(String, Vec<ChannelItem>)>>,
}

fn key(row: &Row, c: usize) -> String { format!("{}:{}", row.key, match row.cards.get(c) { Some(Card::Channel(c, _)) => c.id.to_string(), Some(Card::CatchUp(c, e)) => format!("{}@{}", c.id, e.start), Some(Card::Title(x, _)) => x.id.to_string(), Some(Card::Multi) | None => String::new() }) }
/// How high a row is, in 1.5's units.
fn height(r: &Row, wide: bool) -> f32 { 38.0 + match r.cards.first() { Some(Card::Title(..)) => if wide { 116.0 } else { 156.0 }, Some(Card::Multi) => 90.0, _ => 160.0 } }
fn part(from: i64, to: i64, at: i64) -> f32 { if to <= from { 0.0 } else { ((at - from) as f32 / (to - from) as f32).clamp(0.0, 1.0) } }
fn programme(e: &CatchUpLeft) -> ProgrammeRow { ProgrammeRow { title: e.title.clone(), desc: e.desc.clone(), start: e.start, stop: e.stop, icon: e.icon.clone(), ..Default::default() } }

impl Home {
    pub fn begin(&self, a: &Rc<App>) { a.win().set_home_rows(ModelRc::from(self.shown.clone())); }
    pub fn open(&self, a: &Rc<App>) { self.used.set(false); a.win().set_home_row(0); a.win().set_home_col(0); self.cols.borrow_mut().clear(); a.win().invoke_show_home(0.0, 0.0); self.draw(a); self.reload(a); }
    /// A film's page or a channel is left: the card again.
    pub fn back(&self, a: &Rc<App>) { let w = a.win(); let (r, c) = (w.get_home_row(), w.get_home_col()); a.go(Page::Home); self.used.set(true); self.go_to(a, r as usize, c); }
    pub fn reload(&self, a: &Rc<App>) {
        if a.win().get_page() != Page::Home { return; }
        self.asked.set(self.asked.get() + 1);
        let asked = self.asked.get();
        a.job(|e| {
            let (s, now) = (e.settings(), now_ms());
            let Some(p) = e.providers.active()? else { return Ok(Default::default()) };
            let playing = home::playing(crate::sports::saved_today(e, &s), now);
            let left = e.catch_up.lock().unwrap_or_else(|e| e.into_inner()).left.clone();
            let progress = [Kind::Movie, Kind::Series].iter().filter_map(|k| lists::vod_playlist(&e.db, Some(p), *k).ok()?).filter_map(|p| lists::progress(&e.db, p).ok()).flatten().collect();
            let mut rows = home::read(&e.db, p, &s, &left, &playing, now)?;
            if !s.on("simpleMode") && !s.words("homeHidden").iter().any(|h| h == "multiview") { rows.push(Row { key: "multiview", title: "Multi-Watch", cards: vec![Card::Multi] }); }
            Ok::<_, imd_core::Error>((rows, playing, progress))
        }, move |a, r| {
            let h = &a.home;
            if h.asked.get() != asked { return; }
            let (rows, playing, progress): (Vec<Row>, Vec<Game>, Vec<_>) = match r { Ok(x) => x, Err(e) => return a.say(e.to_string()) };
            let w = a.win();
            let (r, c) = (w.get_home_row() as usize, w.get_home_col() as usize);
            // The same card again, or what took its place in its row.
            let (was, old) = { let l = h.rows.borrow(); (l.get(r).map(|x| key(x, c)), l.get(r).map(|x| x.key)) };
            let to = if !h.used.get() { (0, 0) } else {
                rows.iter().enumerate().find_map(|(i, x)| (0..x.cards.len()).find(|&j| Some(key(x, j)) == was).map(|j| (i, j)))
                    .or_else(|| rows.iter().position(|x| Some(x.key) == old).map(|i| (i, c))).unwrap_or((r, 0))
            };
            h.read.set(true);
            a.vod.watched(progress);
            *h.rows.borrow_mut() = rows;
            *h.playing.borrow_mut() = playing;
            h.draw(a);
            if h.used.get() { h.go_to(a, to.0, to.1 as i32); } else { h.place(a, 0, 0); }
        });
    }
    fn wide(a: &App) -> bool { a.settings().continue_wide }

    pub fn draw(&self, a: &Rc<App>) {
        let (w, s, now, wide) = (a.win(), a.settings(), now_ms(), Self::wide(a));
        let mut at = 0.0;
        let logo = |c: &ChannelItem| a.images.get(imd_core::logos::shown_all(&c.logos, &s.logo_order), (320, 150));
        let channel = |c: &ChannelItem, p: Option<&ProgrammeRow>, sub: String, done: f32| {
            let (picture, small) = (p.and_then(|p| p.icon.clone()).filter(|i| !i.is_empty()).and_then(|i| a.images.get(vec![i], (420, 240))), logo(c));
            Hit { title: p.map_or(c.name.as_str(), |p| &p.title).into(), sub: sub.into(), has_picture: picture.is_some(), picture: picture.unwrap_or_default(), has_small: small.is_some(), small: small.unwrap_or_default(), done, ..Default::default() }
        };
        put(&self.shown, self.rows.borrow().iter().map(|r| {
            let h = height(r, wide);
            at += h;
            let later = r.later();
            let tiles = r.cards.iter().map(|x| match x {
                Card::Channel(c, p) => {
                    let p = p.as_ref();
                    channel(c, p, match p { Some(p) if later => format!("{} · {}", clock(p.start, &s), c.name), _ => c.name.clone() }, p.filter(|p| p.start <= now).map_or(-1.0, |p| part(p.start, p.stop, now)))
                }
                Card::CatchUp(c, e) => channel(c, Some(&programme(e)), format!("{} {} · {}", day(e.start), clock(e.start, &s), c.name), part(0, e.stop - e.start, e.position_ms)),
                Card::Multi => Hit { title: tr("Create Your Own Multi-Watch").into(), ..Default::default() },
                Card::Title(x, k) => { let p = a.vod.poster(a, x, *k, true, wide); Hit { title: p.title, line: p.label, picture: p.picture, has_picture: p.has_picture, done: p.done, score: p.score, ..Default::default() } }
            }).collect();
            let titles = matches!(r.cards.first(), Some(Card::Title(..)));
            HitRow { kind: if titles { HitKind::Title } else if r.cards == [Card::Multi] { HitKind::Multi } else { HitKind::Now }, title: tr(r.title).into(), tiles: model(tiles), at: at - h, h, size: if !titles { 0.0 } else if wide { 110.0 } else { 150.0 }, wide, ..Default::default() }
        }).collect());
        w.set_home_empty(tr(if self.read.get() && self.rows.borrow().iter().all(|r| r.key == "multiview") { "Nothing here yet. Channels, movies and series you watch show up here." } else { "" }).into());
        self.hero(a);
    }
    /// What the highlighted card is about, beside the preview.
    pub fn hero(&self, a: &Rc<App>) {
        let (w, s, now) = (a.win(), a.settings(), now_ms());
        if w.get_page() != Page::Home { return; }
        let (mut line, mut title, mut note, mut hint, mut about) = (String::new(), String::new(), String::new(), "", String::new());
        match self.at(a) {
            Some((r, Card::Channel(c, p))) => {
                let later = r == "soon" || r == "tonight";
                (line, title) = (c.name.clone(), c.name.clone());
                if let Some(p) = p {
                    if later { line = format!("{} · {}", clock(p.start, &s), c.name); } else { note = format!("{} min left", ((p.stop - now) / 60_000).max(0)); }
                    (title, about) = (p.title, p.desc.unwrap_or_default());
                }
                if a.settings().on("showNavHints") && self.uhd.borrow().as_ref().is_some_and(|u| Some(&u.0) == self.here(a).as_ref()) { hint = "Menu key or right-click to watch in UHD"; }
            }
            Some((_, Card::CatchUp(c, e))) => { line = format!("{} · {}", clock(e.start, &s), c.name); title = e.title; about = e.desc.unwrap_or_default(); }
            Some((_, Card::Title(x, k))) => { title = x.name.clone(); about = a.vod.plot(k, x.id); }
            Some((_, Card::Multi)) | None => {}
        }
        w.set_home_line(line.into()); w.set_home_title(title.into()); w.set_home_note(tr(&note).into()); w.set_home_hint(tr(hint).into()); w.set_home_about(about.into());
    }
    fn at(&self, a: &App) -> Option<(&'static str, Card)> { let w = a.win(); let l = self.rows.borrow(); let r = l.get(w.get_home_row() as usize)?; Some((r.key, r.cards.get(w.get_home_col() as usize)?.clone())) }
    fn here(&self, a: &App) -> Option<String> { let w = a.win(); self.rows.borrow().get(w.get_home_row() as usize).map(|r| key(r, w.get_home_col() as usize)) }

    fn place(&self, a: &Rc<App>, r: usize, c: i32) -> Option<(f32, f32)> {
        let wide = Self::wide(a);
        let (from, to, r, c) = {
            let l = self.rows.borrow();
            let r = r.min(l.len().checked_sub(1)?);
            let from: f32 = l[..r].iter().map(|x| height(x, wide)).sum();
            (from, from + height(&l[r], wide), r, c.clamp(0, l[r].cards.len() as i32 - 1))
        };
        let mut cols = self.cols.borrow_mut();
        if cols.len() <= r { cols.resize(r + 1, 0); }
        cols[r] = c;
        drop(cols);
        let w = a.win();
        w.set_home_row(r as i32);
        w.set_home_col(c);
        self.hero(a);
        self.rested(a);
        Some((from, to))
    }
    fn go_to(&self, a: &Rc<App>, r: usize, c: i32) { if let Some((from, to)) = self.place(a, r, c) { a.win().invoke_show_home(from, to); } }
    /// Once the highlight rests: a title's plot, a match in UHD, and the channel in the preview.
    fn rested(&self, a: &Rc<App>) {
        let Some((row, card)) = self.at(a) else { return self.rest.stop() };
        self.rest.start(TimerMode::SingleShot, Duration::from_millis(500), move || {
            let Some(a) = app() else { return };
            let w = a.win();
            if w.get_page() != Page::Home || w.get_full() || w.get_dialog() || w.get_menu() { return; }
            match &card {
                Card::Title(x, k) => { let s = a.settings(); if !(x.locked && s.parental_on && s.parental_pin.is_some()) { a.vod.ask(&a, x, *k); } }
                Card::Channel(c, p) => {
                    if row == "sport" && let Some(p) = p { a.home.find_uhd(&a, c.clone(), p.clone()); }
                    if !matches!(row, "soon" | "tonight") && a.settings().on("autoplayOnScroll") && a.play.aimed() != Some(c.id) { a.play.preview(&a, c.clone()); }
                }
                Card::CatchUp(..) | Card::Multi => {}
            }
        });
    }
    fn find_uhd(&self, a: &Rc<App>, c: ChannelItem, p: ProgrammeRow) {
        let Some(here) = self.here(a) else { return };
        if self.uhd.borrow().as_ref().is_some_and(|u| u.0 == here) { return; }
        let playing = self.playing.borrow().clone();
        a.job(move |e| home::uhd_for(&e.db, &c, &p, &playing, &e.settings(), now_ms()), move |a, r| if let Ok(l) = r && !l.is_empty() { *a.home.uhd.borrow_mut() = Some((here, l)); a.home.hero(a); });
    }

    // --- Keys and clicks ---

    pub fn key(&self, a: &Rc<App>, g: Go, c: char) -> bool {
        let w = a.win();
        let (r, at, len) = (w.get_home_row(), w.get_home_col(), self.rows.borrow().len() as i32);
        self.used.set(true);
        let col = |r: i32| self.cols.borrow().get(r as usize).copied().unwrap_or(0);
        match g {
            Go::Up | Go::Back if r <= 0 || len == 0 => crate::keys::to_top(a),
            Go::Back => self.go_to(a, 0, 0),
            Go::Up => self.go_to(a, r as usize - 1, col(r - 1)),
            Go::Down => if r + 1 < len { self.go_to(a, r as usize + 1, col(r + 1)) },
            Go::Left => self.go_to(a, r as usize, at - 1), Go::Right => self.go_to(a, r as usize, at + 1),
            Go::PageUp => self.go_to(a, r as usize, at - 5), Go::PageDown => self.go_to(a, r as usize, at + 5),
            Go::Home => self.go_to(a, r as usize, 0), Go::End => self.go_to(a, r as usize, i32::MAX),
            Go::Enter | Go::Other(' ') => self.enter(a, r, at),
            Go::Menu => self.menu(a, r, at, (120.0, 160.0)),
            _ if c == '/' => a.go(Page::Search),
            _ => return false,
        }
        true
    }
    pub fn enter(&self, a: &Rc<App>, r: i32, c: i32) {
        self.used.set(true);
        a.win().set_zone(crate::Zone::Main);
        self.place(a, r as usize, c);
        match self.at(a) {
            Some((row, Card::Channel(c, Some(p)))) if row == "soon" || row == "tonight" => a.live.about(a, &c, &p),
            Some((_, Card::Channel(c, _))) => a.play.live(a, c, true),
            Some((_, Card::CatchUp(c, e))) => a.play.catch_up(a, c, programme(&e), e.position_ms),
            Some((_, Card::Title(x, k))) => { a.go(if k == Kind::Movie { Page::Movies } else { Page::Series }); a.vod.show_from(a, x, k, Page::Home); }
            Some((_, Card::Multi)) => a.multi.show(a, true),
            None => {}
        }
    }
    pub fn menu(&self, a: &Rc<App>, r: i32, c: i32, at: (f32, f32)) {
        self.used.set(true);
        self.place(a, r as usize, c);
        match self.at(a) {
            Some((_, Card::Channel(c, p))) => {
                let uhd = self.uhd.borrow().as_ref().filter(|u| Some(&u.0) == self.here(a).as_ref()).map(|u| u.1.clone()).unwrap_or_default();
                let more = uhd.into_iter().map(|v| item(&format!("Watch in UHD: {}", v.name), false, move |a: &Rc<App>| a.play.live(a, v.clone(), true))).collect();
                a.live.menu_with(a, c, p, more, at);
            }
            Some((_, Card::CatchUp(_, e))) => a.open_menu(&e.title.clone(), at, vec![item("Remove from Continue Watching", false, move |a| { let e = e.clone(); a.job(move |x| x.catch_up.lock().unwrap_or_else(|e| e.into_inner()).save(e, true), |a, _| a.home.reload(a)); })]),
            Some((_, Card::Title(x, k))) => a.vod.menu_of(a, x, k, at),
            Some((_, Card::Multi)) | None => {}
        }
    }

    /// For tests.
    pub fn state(&self, a: &Rc<App>) -> String {
        let w = a.win();
        let name = |c: &Card| match c { Card::Channel(c, p) => format!("{}{}", p.as_ref().map_or(String::new(), |p| format!("{} on ", p.title)), c.name), Card::CatchUp(c, e) => format!("{} from {}", e.title, c.name), Card::Title(x, _) => x.name.clone(), Card::Multi => "Create Your Own Multi-Watch".into() };
        format!(" home=[{}] at={},{} on=[{}] told=[{} / {} / {} / {} / {}] empty=[{}]", self.rows.borrow().iter().map(|r| format!("{}: {}", r.title, r.cards.iter().take(3).map(name).collect::<Vec<_>>().join("|"))).collect::<Vec<_>>().join(" ; "), w.get_home_row(), w.get_home_col(),
            self.at(a).map(|x| name(&x.1)).unwrap_or_default(), w.get_home_line(), w.get_home_title(), w.get_home_note(), w.get_home_hint(), w.get_home_about(), w.get_home_empty())
    }
}
