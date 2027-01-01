//! What TMDB adds to films and series, with the user's own key: scores on posters, casts, logos and plots on a title's page, the people
//! in it, what is like it, and a person's titles in the search.
use crate::{OverRow, Person as Shown, Poster, ui::App, vod::model};
use imd_core::{lists::VodItem, model::Kind, tmdb::{Details, EpisodeInfo, Person, Status}};
use std::{cell::{Cell, RefCell}, collections::{BTreeMap, HashMap}, rc::Rc};

/// Known of one title.
#[derive(Default)]
pub struct Said { pub score: Option<f64>, pub details: Option<Details>, pub similar: Vec<VodItem> }

#[derive(Default)]
pub struct More {
    /// None = asked for, or it has none.
    scores: RefCell<HashMap<(Kind, i64), Option<f64>>>,
    wanted: RefCell<Vec<(VodItem, Kind)>>,
    working: Cell<usize>,
    said: RefCell<HashMap<(Kind, i64), Rc<Said>>>,
    seasons: RefCell<HashMap<(i64, i64), Rc<BTreeMap<i64, EpisodeInfo>>>>,
    /// What TMDB said to the key; `checking` it now.
    status: Cell<Option<Status>>,
    checking: Cell<bool>,
}
pub fn points(s: f64) -> String { format!("{s:.1}") }
/// "2022-02-18" as people write it; none when it isn't a date.
pub fn aired(iso: &str) -> Option<String> { Some(crate::tr::just_date(&chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d").ok()?, "%-d %b %Y")) }

impl More {
    pub fn on(&self, a: &App) -> bool { a.settings().on("tmdbOn") && a.e.tmdb.has_key() }
    /// Whether TMDB takes the key, in Settings. `again`: also when that is known, and everything it had no answer to is asked again.
    pub fn check(&self, a: &Rc<App>, again: bool) {
        if !a.e.tmdb.has_key() || self.checking.get() || !again && self.status.get().is_some() { return; }
        if again { self.scores.borrow_mut().retain(|_, s| s.is_some()); self.said.borrow_mut().clear(); self.seasons.borrow_mut().clear(); }
        self.checking.set(true);
        let key = a.e.tmdb.key();
        a.job(|e| e.tmdb.check(), move |a, s| {
            a.more.checking.set(false);
            // Another key was given meanwhile.
            if a.e.tmdb.key() != key { return a.more.check(a, true); }
            a.more.status.set(Some(s));
            a.pages.refresh(a);
        });
    }
    pub fn status(&self, a: &App) -> &'static str {
        match self.status.get() {
            _ if !a.e.tmdb.has_key() => "Not set",
            _ if self.checking.get() => "Checking…",
            Some(Status::Ok) => "Connected", Some(Status::Refused) => "Key Invalid", Some(Status::Busy) => "Too many requests, try later", Some(Status::Offline) => "Can't reach TMDB", None => "",
        }
    }

    /// For a poster's corner; blank until it is known, and asked for.
    pub fn score(&self, a: &Rc<App>, x: &VodItem, k: Kind) -> String {
        if !self.on(a) || !a.settings().on("tmdbTag") { return String::new(); }
        if let Some(s) = self.scores.borrow().get(&(k, x.id)) { return s.map(points).unwrap_or_default(); }
        self.scores.borrow_mut().insert((k, x.id), None);
        let mut l = self.wanted.borrow_mut();
        l.push((x.clone(), k));
        // Scrolled past: asked again if they come back.
        if l.len() > 200 { let (x, k) = l.remove(0); self.scores.borrow_mut().remove(&(k, x.id)); }
        drop(l);
        self.work(a);
        String::new()
    }
    /// Four at a time, a few titles each, the last asked for first: they are on the screen now.
    fn work(&self, a: &Rc<App>) {
        while self.working.get() < 4 {
            let l: Vec<_> = { let mut w = self.wanted.borrow_mut(); let n = w.len(); w.drain(n.saturating_sub(4)..).rev().collect() };
            if l.is_empty() { return; }
            self.working.set(self.working.get() + 1);
            a.job(move |e| l.into_iter().map(|(x, k)| ((k, x.id), e.tmdb.score(k, &x.name, x.year))).collect::<Vec<_>>(), |a, l| {
                let m = &a.more;
                m.working.set(m.working.get() - 1);
                let new = l.iter().any(|x| x.1.is_some());
                m.scores.borrow_mut().extend(l);
                m.work(a);
                if new { a.arrived(); }
            });
        }
    }

    pub fn of(&self, k: Kind, id: i64) -> Option<Rc<Said>> { self.said.borrow().get(&(k, id)).cloned() }
    /// For a title's page, once: its cast and logo, then what is like it.
    pub fn ask(&self, a: &Rc<App>, x: &VodItem, k: Kind) {
        let (id, y) = (x.id, x.clone());
        if !self.on(a) || self.said.borrow().contains_key(&(k, id)) { return; }
        self.said.borrow_mut().insert((k, id), Rc::default());
        a.job(move |e| (e.tmdb.score(k, &y.name, y.year), e.tmdb.details(k, &y.name, y.year, &e.language_code), y), move |a, (score, details, y)| {
            a.more.said.borrow_mut().insert((k, id), Rc::new(Said { score, details, ..Default::default() }));
            a.vod.said(a, k, id);
            a.job(move |e| e.titles_named(&e.tmdb.recommended(k, &y.name, y.year)), move |a, l| {
                let similar: Vec<VodItem> = l.into_iter().filter(|x| x.1 == k && x.0.id != id).map(|x| x.0).collect();
                if similar.is_empty() { return; }
                let new = a.more.of(k, id).map(|s| Said { score: s.score, details: s.details.clone(), similar });
                if let Some(s) = new { a.more.said.borrow_mut().insert((k, id), Rc::new(s)); a.vod.said(a, k, id); }
            });
        });
    }
    /// A season's episodes, asked for once.
    pub fn season(&self, a: &Rc<App>, x: &VodItem, season: i64) -> Rc<BTreeMap<i64, EpisodeInfo>> {
        if !self.on(a) { return Rc::default(); }
        let key = (x.id, season);
        if let Some(l) = self.seasons.borrow().get(&key) { return l.clone(); }
        self.seasons.borrow_mut().insert(key, Rc::default());
        let y = x.clone();
        a.job(move |e| e.tmdb.season(&y.name, y.year, season, &e.language_code), move |a, l| if !l.is_empty() { a.more.seasons.borrow_mut().insert(key, Rc::new(l)); a.vod.said(a, Kind::Series, key.0); });
        Rc::default()
    }

    pub fn person(&self, a: &App, p: &Person) -> Shown {
        let photo = p.photo.clone().and_then(|u| a.images.get(vec![u], (185, 278)));
        let role = if p.jobs.is_empty() { p.role.clone().unwrap_or_default() } else { p.jobs.iter().map(|j| j.name()).collect::<Vec<_>>().join(", ") };
        Shown { name: p.name.as_str().into(), role: role.into(), has_photo: photo.is_some(), photo: photo.unwrap_or_default(), initial: p.name.chars().next().map(String::from).unwrap_or_default().into() }
    }
}

/// What is open over a title's page. `at`: the one highlighted, or opened last.
#[derive(Clone)]
pub enum Over {
    /// Everyone in it: who directed and produced it, then the cast.
    People { at: usize },
    /// Titles with someone or like another; none while they are looked for.
    Titles { name: String, items: Option<Vec<(VodItem, Kind)>>, at: usize },
}
impl Over {
    pub fn at(&self) -> usize { match self { Self::People { at } | Self::Titles { at, .. } => *at } }
    pub fn set(&mut self, to: usize) { match self { Self::People { at } | Self::Titles { at, .. } => *at = to } }
}
/// A line of an [`Over`]: a heading, or `from..to` of what it lists.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line { pub heading: &'static str, pub from: usize, pub to: usize }
impl Line { pub fn height(&self, people: bool) -> f32 { if !self.heading.is_empty() { 34.0 } else if people { 128.0 } else { 219.0 } } }
/// Groups under their headings, `n` side by side.
pub fn lines(groups: &[(&'static str, usize)], n: usize) -> Vec<Line> {
    let (mut l, mut at) = (vec![], 0);
    for &(heading, many) in groups.iter().filter(|g| g.1 > 0) {
        if !heading.is_empty() { l.push(Line { heading, from: at, to: at }); }
        for from in (at..at + many).step_by(n.max(1)) { l.push(Line { heading: "", from, to: (from + n.max(1)).min(at + many) }); }
        at += many;
    }
    l
}
/// The place above (-1) or below (1) `at`; the same one at the end.
pub fn beside(l: &[Line], at: usize, by: i32) -> usize {
    let rows: Vec<&Line> = l.iter().filter(|x| x.heading.is_empty()).collect();
    let Some(r) = rows.iter().position(|x| (x.from..x.to).contains(&at)) else { return at };
    let Some(to) = r.checked_add_signed(by as isize).and_then(|r| rows.get(r)) else { return at };
    (to.from + at - rows[r].from).min(to.to - 1)
}
pub fn heading_row(l: &Line) -> OverRow { OverRow { heading: l.heading.into(), first: -1, h: l.height(true), ..Default::default() } }
pub fn people_row(l: &Line, p: Vec<Shown>) -> OverRow { OverRow { people: model(p), first: l.from as i32, h: l.height(true), ..Default::default() } }
pub fn titles_row(l: &Line, p: Vec<Poster>) -> OverRow { OverRow { posters: model(p), first: l.from as i32, h: l.height(false), ..Default::default() } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn lines_under_their_headings_and_the_keys_between_them() {
        let l = lines(&[("Director & Producers", 2), ("Starring", 7)], 5);
        assert_eq!(l.iter().map(|x| (x.heading, x.from, x.to)).collect::<Vec<_>>(), [("Director & Producers", 0, 0), ("", 0, 2), ("Starring", 2, 2), ("", 2, 7), ("", 7, 9)]);
        assert_eq!((beside(&l, 1, 1), beside(&l, 6, 1), beside(&l, 6, -1), beside(&l, 8, 1), beside(&l, 0, -1)), (3, 8, 1, 8, 0));
        assert!(lines(&[("", 0)], 5).is_empty());
        assert_eq!((aired("2022-02-18").as_deref(), aired("soon")), (Some("18 Feb 2022"), None));
    }
}
