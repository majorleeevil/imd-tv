//! Films and series, as 1.5's VodScreens.kt has them: a row of posters for each category, one category as a grid, and a title's own page.
use crate::tr::tr;
use crate::{images::POSTER, Look, EpisodeCard, EpisodeRow, Fact, Page, Poster, PosterRow, RailRow, Zone, engine::next_episode, keys::Go, more::{self, Over}, live::{Entry, Folds, Part, category_items, shown_title, put}, play::{What, episode_name}, ui::{App, Do, app, item}};
use imd_core::{db::rows::ProgressRow, lists::{self, RailItem, Selection, VodItem}, model::*, names::search_match::query_words, search, settings::Settings};
use slint::{ComponentHandle, Image, LogicalPosition, Model, ModelNotify, ModelRc, ModelTracker, Timer, TimerMode, VecModel, platform::WindowEvent};
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}, rc::{Rc, Weak}, sync::Arc, time::{Duration, Instant}};

/// The picture behind the page is asked for at this size.
const BEHIND: (u32, u32) = (1280, 1280);
/// The posters stand still this long after the wheel: its movement takes 180 ms.
const STILL: Duration = Duration::from_millis(250);
/// Read for a row; the widest window shows fewer.
const SHELF: usize = 26;

impl Entry { pub fn is(&self, o: &Entry) -> bool { self.provider == o.provider && self.sel == o.sel } }

/// A category's row. `old`: what it holds is from before a change, and is asked for again when next drawn.
struct Shelf { entry: Entry, title: String, items: Vec<VodItem>, read: bool, old: bool, asked: bool }

/// What the server says about one title.
#[derive(Default)]
struct Detail { backdrop: Option<String>, plot: String, genre: String, credits: String, secs: i64, height: Option<i64>, episodes: Arc<Vec<Episode>>, /** Trakt had some of its episodes watched. */ marked: bool, trouble: String, /** A film with several links to pick from. */ choose: bool, /** One that Multi-Watch can play. */ apart: bool }

/// The title whose page is open.
/// `like`: of its category; `over`: what was opened over the page.
struct Open { item: VodItem, kind: Kind, season: Option<i64>, progress: HashMap<String, ProgressRow>, like: Vec<VodItem>, over: Vec<Over> }

#[derive(Default)]
pub struct Vod {
    pub from: Cell<Option<Page>>,
    kind: Cell<Kind>,
    entries: RefCell<Vec<Option<Entry>>>,
    /// The category shown as a grid; none = all of them, a row each.
    grid: RefCell<Option<Entry>>,
    shelves: RefCell<Vec<Shelf>>,
    /// A grid's titles, or what the search found; none = rows are shown.
    flat: RefCell<Option<Vec<VodItem>>>,
    favourites: RefCell<HashSet<(Kind, i64)>>,
    /// Newest first.
    progress: RefCell<Vec<ProgressRow>>,
    /// None = asked for.
    details: RefCell<HashMap<(Kind, i64), Option<Rc<Detail>>>>,
    /// The room for posters, in 1.5's units.
    across: Cell<f32>,
    size: Cell<f32>,
    /// Posters in a row of a grid.
    cols: Cell<usize>,
    asked: Cell<u64>,
    lines: Rc<Lines<PosterRow>>,
    /// The posters of the rows on screen; a row that has scrolled off lets go of its own.
    made: RefCell<Vec<(usize, Weak<VecModel<Poster>>)>>,
    /// When the wheel was last turned, and the poster the mouse came to meanwhile.
    rolled: Cell<Option<Instant>>,
    under: Cell<Option<(i32, i32)>>,
    /// Where the mouse is in the window.
    pub mouse: Cell<LogicalPosition>,
    still: Timer,
    cards: Rc<Lines<EpisodeRow>>,
    rail: Rc<VecModel<RailRow>>,
    parts: RefCell<Vec<Part>>,
    folds: Folds,
    open: RefCell<Option<Open>>,
    /// The pages it was opened from, with the row and place the highlight had.
    trail: RefCell<Vec<(Open, i32, i32)>>,
    over: Rc<VecModel<crate::OverRow>>,
    people: Rc<VecModel<crate::Person>>,
    buttons: RefCell<Vec<Do>>,
    rest: Timer,
    typing: Timer,
}

/// Rows made when they are drawn: a grid may hold a hundred thousand titles.
pub struct Lines<T> { pub notify: ModelNotify, pub count: fn(&Rc<App>) -> usize, pub line: fn(&Rc<App>, usize) -> Option<T> }
impl<T: 'static> Model for Lines<T> {
    type Data = T;
    fn row_count(&self) -> usize { app().map_or(0, |a| (self.count)(&a)) }
    fn row_data(&self, r: usize) -> Option<T> { (self.line)(&app()?, r) }
    fn model_tracker(&self) -> &dyn ModelTracker { &self.notify }
    fn as_any(&self) -> &dyn std::any::Any { self }
}
impl Default for Lines<PosterRow> { fn default() -> Self { Self { notify: Default::default(), count: |a| a.vod.line_count(&a.settings()), line: |a, r| a.vod.line(a, r) } } }
impl Default for Lines<EpisodeRow> { fn default() -> Self { Self { notify: Default::default(), count: |a| a.vod.of_season().len().div_ceil(a.vod.tiles()), line: |a, r| a.vod.tile_line(a, r) } } }

pub fn length(ms: i64) -> String { let m = ms / 60_000; if m >= 60 { format!("{}h {}m", m / 60, m % 60) } else { format!("{m}m") } }
fn resolution(height: i64) -> &'static str { match height { ..720 => "SD", 720 => "HD", ..=1440 => "FULL HD", _ => "4K" } }
/// How far in its last play got; none if never played, or watched to the end.
fn part(k: Kind, id: i64, rows: &[ProgressRow]) -> Option<f32> { rows.iter().find(|p| p.kind == k && p.item_id == id).filter(|p| !p.completed && p.duration_ms > 0).map(|p| (p.position_ms as f32 / p.duration_ms as f32).clamp(0.0, 1.0)) }
/// Episodes still to come, `next` included; of a special, only the specials.
fn episodes_left(eps: &[Episode], next: &Episode) -> usize { eps.iter().filter(|e| if next.season == 0 { e.season == 0 && e.number >= next.number } else { (e.season, e.number) >= (next.season, next.number) }).count() }
/// Posters in a row that far across, and whether See More takes the last place.
fn fits(across: f32, wide: bool, two_rows: bool, have: usize) -> (usize, bool) {
    let size = if two_rows { 90.0 } else { 165.0 };
    let pitch = if wide { size * 16.0 / 9.0 } else { size * 2.0 / 3.0 } + 17.0;
    let n = (((across - 7.0) / pitch) as usize).max(2);
    if have > n { (n - 1, true) } else { (have, false) }
}
fn columns(across: f32) -> usize { (((across - 50.0) / 122.0) as usize).max(2) }
fn fact(t: impl Into<String>) -> Fact { Fact { text: t.into().into(), ..Default::default() } }
fn facts(x: &VodItem, d: Option<&Detail>, tmdb: Option<f64>, page: bool) -> Vec<Fact> {
    let mut l: Vec<Fact> = x.year.map(|y| fact(y.to_string())).into_iter().collect();
    if let Some(d) = d.filter(|_| page) {
        let n = d.episodes.iter().map(|e| e.season).collect::<HashSet<_>>().len();
        if n > 0 { l.push(fact(if n == 1 { "1 Season".into() } else { format!("{n} Seasons") })); }
        if let Some(h) = d.height { l.push(Fact { boxed: true, ..fact(resolution(h)) }); }
    }
    if let Some(d) = d.filter(|d| d.secs > 0) { l.push(fact(length(d.secs * 1000))); }
    if let Some(r) = x.rating.filter(|r| *r > 0.0) { l.push(Fact { gold: true, ..fact(format!("★ {r:.1}")) }); }
    if let Some(s) = tmdb { l.push(Fact { gold: true, ..fact(format!("TMDB {}", more::points(s))) }); }
    if let Some(d) = d.filter(|d| !d.genre.is_empty()) { l.push(Fact { long: true, ..fact(d.genre.replace(", ", " · ")) }); }
    l
}
pub fn model<T: Clone + 'static>(l: Vec<T>) -> ModelRc<T> { ModelRc::from(Rc::new(VecModel::from(l))) }
fn places(l: &[&Option<String>]) -> Vec<String> { l.iter().filter_map(|p| p.as_ref().filter(|p| !p.is_empty()).cloned()).collect() }

/// A link of its own, as a download needs: 1.5's `canDownload`.
fn apart(link: &str) -> bool { link.starts_with("http") || link.starts_with("stalker://") }
impl Vod {
    pub fn begin(&self, a: &Rc<App>) {
        let w = a.win();
        w.set_posters(ModelRc::from(self.lines.clone()));
        w.set_details_episodes(ModelRc::from(self.cards.clone()));
        w.set_details_cast(ModelRc::from(self.people.clone()));
        w.set_over_rows(ModelRc::from(self.over.clone()));
        self.sized(a);
    }
    fn all_title(&self) -> &'static str { if self.kind.get() == Kind::Movie { "All Movies" } else { "All Series" } }
    fn on_screen(&self, a: &Rc<App>) -> bool { matches!(a.win().get_page(), Page::Movies | Page::Series) }

    // --- The rows and the grid ---

    pub fn sized(&self, a: &Rc<App>) {
        let across = a.win().get_poster_across();
        // Xcube 360's grid has a part of its page only; Gamestation's is a list of names.
        let (l, grid) = (a.look(), a.win().get_grid_across());
        let cols = match l { Look::Game => 1, Look::Xcube => ((grid / 122.0) as usize).max(3), _ => columns(across) };
        let same = self.cols.replace(cols) == cols;
        if l == Look::Xcube { a.win().set_poster_size(((grid - 12.0) / cols as f32 - 14.0) * 1.5); } else if self.size.get() > 0.0 { a.win().set_poster_size(self.size.get()); }
        a.win().set_poster_pitch(if l == Look::Xcube { (grid - 12.0) / cols as f32 } else { (across - 42.0) / columns(across) as f32 });
        if self.across.replace(across) == across && same { return; }
        let (r, c) = self.at(a);
        let id = self.flat.borrow().as_ref().and_then(|l| l.get(r * self.wide_was(a) + c).map(|x| x.id));
        a.win().set_poster_columns(cols as i32);
        self.lines.notify.reset();
        match id.and_then(|id| self.find(id)) { Some((r, c)) => self.select(a, r, c, true), None => self.select(a, r, c, true) }
        self.cards.notify.reset();
        if self.open.borrow().is_some() { self.page(a); }
    }
    fn wide_was(&self, a: &Rc<App>) -> usize { a.win().get_poster_columns().max(1) as usize }
    fn find(&self, id: i64) -> Option<(usize, usize)> { let (l, n) = (self.flat.borrow(), self.cols.get().max(1)); l.as_ref()?.iter().position(|x| x.id == id).map(|i| (i / n, i % n)) }
    fn at(&self, a: &Rc<App>) -> (usize, usize) { let w = a.win(); (w.get_poster_row().max(0) as usize, w.get_poster_col().max(0) as usize) }
    fn line_count(&self, _: &Settings) -> usize { match &*self.flat.borrow() { Some(l) => l.len().div_ceil(self.cols.get().max(1)), None => self.shelves.borrow().len() } }
    /// How many can be chosen in row `r`.
    fn line_len(&self, a: &Rc<App>, r: usize) -> usize {
        if let Some(l) = &*self.flat.borrow() { let n = self.cols.get().max(1); return l.len().saturating_sub(r * n).min(n); }
        self.shelves.borrow().get(r).map_or(0, |s| { let (n, more) = self.shown(a, s); n + more as usize })
    }
    fn shown(&self, a: &Rc<App>, s: &Shelf) -> (usize, bool) { let o = a.settings(); fits(self.across.get(), s.entry.sel == Selection::Continue && o.continue_wide, o.vod_two_rows, s.items.len()) }
    fn title_at(&self, a: &Rc<App>, r: usize, c: usize) -> Option<VodItem> {
        if let Some(l) = &*self.flat.borrow() { return l.get(r * self.cols.get().max(1) + c).cloned(); }
        let l = self.shelves.borrow();
        let s = l.get(r)?;
        (c < self.shown(a, s).0).then(|| s.items[c].clone())
    }
    pub fn picture(&self, a: &Rc<App>, x: &VodItem) -> Option<Image> { a.images.get(places(&[&x.poster]), POSTER) }
    pub fn poster(&self, a: &Rc<App>, x: &VodItem, k: Kind, cont: bool, wide: bool) -> Poster {
        let s = a.settings();
        let next = cont && k == Kind::Series && s.continue_episode;
        if wide || next { self.ask(a, x, k); }
        let d = self.detail(k, x.id);
        let label = d.as_ref().filter(|_| next).and_then(|d| {
            let rows: Vec<_> = self.progress.borrow().iter().filter(|p| p.kind == k && p.item_id == x.id).cloned().collect();
            let e = next_episode(&d.episodes, &rows)?.0;
            Some(format!("S{} · E{} · {} left", e.season, e.number, episodes_left(&d.episodes, e)))
        });
        let picture = match d.as_ref().and_then(|d| d.backdrop.clone()).filter(|_| wide) { Some(b) => a.images.get(places(&[&Some(b), &x.poster]), (640, 360)), None => a.images.get(places(&[&x.poster]), POSTER) };
        Poster { title: x.name.as_str().into(), has_picture: picture.is_some(), picture: picture.unwrap_or_default(), done: if cont { part(k, x.id, &self.progress.borrow()).unwrap_or(-1.0) } else { -1.0 }, label: label.unwrap_or_default().into(), score: a.more.score(a, x, k).into() }
    }
    fn line(&self, a: &Rc<App>, r: usize) -> Option<PosterRow> {
        if self.flat.borrow().is_none() { self.read_shelf(a, r); }
        let (items, line) = self.posters(a, r)?;
        let items = Rc::new(VecModel::from(items));
        let mut made = self.made.borrow_mut();
        made.retain(|m| m.1.strong_count() > 0);
        made.push((r, Rc::downgrade(&items)));
        Some(PosterRow { items: items.into(), ..line })
    }
    /// What changed on the posters on screen, and nothing else: making a row's cards again for each picture that comes is what made scrolling stutter.
    fn redraw(&self, a: &Rc<App>) {
        let made: Vec<_> = self.made.borrow().iter().filter_map(|(r, m)| Some((*r, m.upgrade()?))).collect();
        let look = |p: &Poster| (p.title.clone(), p.has_picture, p.picture.size(), p.done, p.label.clone(), p.score.clone());
        for (r, m) in made { for (i, p) in self.posters(a, r).into_iter().flat_map(|l| l.0).enumerate() { if m.row_data(i).is_some_and(|old| look(&old) != look(&p)) { m.set_row_data(i, p); } } }
    }
    /// Row `r`'s posters, and the rest of it.
    fn posters(&self, a: &Rc<App>, r: usize) -> Option<(Vec<Poster>, PosterRow)> {
        if let Some(l) = &*self.flat.borrow() {
            let (n, cont) = (self.cols.get().max(1), self.query(a).is_empty() && self.grid.borrow().as_ref().is_some_and(|g| g.sel == Selection::Continue));
            return Some((l.get(r * n..l.len().min((r + 1) * n))?.iter().map(|x| self.poster(a, x, self.kind.get(), cont, false)).collect(), PosterRow::default()));
        }
        let l = self.shelves.borrow();
        let s = l.get(r)?;
        let (cont, wide) = (s.entry.sel == Selection::Continue, s.entry.sel == Selection::Continue && a.settings().continue_wide);
        let (n, more) = self.shown(a, s);
        // Empty cards until they are read, as many as a row holds.
        let items = if s.read { s.items[..n].iter().map(|x| self.poster(a, x, self.kind.get(), cont, wide)).collect() } else { vec![Poster { done: -1.0, ..Default::default() }; fits(self.across.get(), wide, a.settings().vod_two_rows, SHELF).0] };
        Some((items, PosterRow { title: s.title.as_str().into(), more, wide, ..Default::default() }))
    }
    fn read_shelf(&self, a: &Rc<App>, r: usize) {
        let en = { let mut l = self.shelves.borrow_mut(); let Some(s) = l.get_mut(r).filter(|s| s.old && !s.asked) else { return }; s.asked = true; s.entry.clone() };
        let (k, asked) = (self.kind.get(), self.asked.get());
        a.job(move |e| (e.vod_titles(en.provider, k, en.sel, Some(SHELF), &e.settings()), en), move |a, (l, en)| {
            let v = &a.vod;
            if v.asked.get() != asked { return; }
            let Some(r) = v.shelves.borrow().iter().position(|s| s.entry.is(&en)) else { return };
            { let mut s = v.shelves.borrow_mut(); let s = &mut s[r]; (s.read, s.old) = (true, false); s.items = l.unwrap_or_else(|e| { log::warn!("{}: {e}", s.title); vec![] }); }
            if v.flat.borrow().is_none() { v.lines.notify.row_changed(r); if v.at(a).0 == r { v.hero(a); } }
        });
    }

    pub fn open(&self, a: &Rc<App>, k: Kind) {
        let w = a.win();
        if self.kind.replace(k) != k {
            a.e.forget_source();
            *self.grid.borrow_mut() = None;
            *self.flat.borrow_mut() = None;
            self.shelves.borrow_mut().clear();
            w.set_vod_query(Default::default());
            self.lines.notify.reset();
            self.select(a, 0, 0, true);
        }
        self.shut(a);
        a.fill_library(false);
        w.set_vod_category(self.grid.borrow().as_ref().map_or(tr(self.all_title()).into(), |g| shown_title(g.sel, &g.title).into()));
        w.set_rail_rows(ModelRc::from(self.rail.clone()));
        self.reload(a);
    }
    /// The categories, then what is shown of them.
    pub fn reload(&self, a: &Rc<App>) {
        if !self.on_screen(a) { return; }
        let (k, asked) = (self.kind.get(), self.asked.get() + 1);
        self.asked.set(asked);
        a.job(move |e| -> imd_core::Result<_> {
            let s = e.settings();
            // The playlist in use may have no films: then the first that does.
            let Some(active) = lists::vod_playlist(&e.db, e.providers.active()?, k)? else { return Ok(None) };
            let others = lists::other_playlists(&e.db, active, k, &s)?;
            let favourites: HashSet<(Kind, i64)> = [Kind::Movie, Kind::Series].into_iter().map(|k| Ok(lists::favourite_ids(&e.db, k)?.into_iter().map(move |i| (k, i)))).collect::<imd_core::Result<Vec<_>>>()?.into_iter().flatten().collect();
            let (own, old) = e.vod_rail(active, k, &s)?;
            Ok(Some((active, own, old, others, favourites, lists::progress(&e.db, active)?)))
        }, move |a, r| {
            let v = &a.vod;
            if v.asked.get() != asked || !v.on_screen(a) { return; }
            let s = a.settings();
            let (mut parts, mut shelves) = (vec![], vec![]);
            match r {
                Err(e) => return a.say(e.to_string()),
                Ok(None) => {}
                Ok(Some((active, own, old, others, favourites, progress))) => {
                    if old { a.job(move |e| e.auto_again(k, active), |a, r| match r { Ok(()) => a.vod.reload(a), Err(e) => log::warn!("the automatic library: {e}") }); }
                    *v.favourites.borrow_mut() = favourites;
                    *v.progress.borrow_mut() = progress;
                    for (name, p, items) in std::iter::once((None, active, own.clone())).chain(others.iter().map(|o| (Some(o.name.clone()), o.provider_id, o.items.clone()))) {
                        // All covers every playlist in use, also when the list leaves the others out.
                        for i in &items {
                            let title = name.as_ref().map_or(i.title.clone(), |n| format!("{n} › {}", i.title));
                            shelves.push(Shelf { entry: Entry { provider: p, sel: i.selection, title: i.title.clone(), locked: i.locked }, title, items: vec![], read: false, old: true, asked: false });
                        }
                    }
                    let mut items = vec![RailItem { selection: Selection::All, title: "All".into(), count: 0, locked: false }];
                    items.extend(own);
                    parts.push(Part { provider: active, name: a.playlist(active).0, items });
                    if s.rail_other_playlists { parts.extend(others.into_iter().map(|o| Part { provider: o.provider_id, name: o.name, items: o.items })); }
                }
            }
            *v.parts.borrow_mut() = parts;
            v.build(a);
            // A category that is gone (hidden, or its last title watched) gives way to all of them.
            let gone = v.grid.borrow().as_ref().is_some_and(|g| !shelves.iter().any(|s: &Shelf| s.entry.is(g)));
            if gone { *v.grid.borrow_mut() = None; }
            let (was, (r, c)) = (v.shelves.borrow().get(v.at(a).0).map(|s| s.entry.clone()), v.at(a));
            for s in &mut shelves { if let Some(o) = v.shelves.borrow_mut().iter_mut().find(|o| o.read && o.entry.is(&s.entry)) { (s.items, s.read) = (std::mem::take(&mut o.items), true); } }
            *v.shelves.borrow_mut() = shelves;
            v.size.set(if s.vod_two_rows { 90.0 } else { 165.0 });
            v.sized(a);
            if v.flat.borrow().is_none() {
                v.lines.notify.reset();
                // The row stays the one it was, but the top stays the top: Continue Watching appears there.
                let r = was.filter(|_| r > 0).and_then(|w| v.shelves.borrow().iter().position(|s| s.entry.is(&w))).unwrap_or(r);
                v.select(a, r, c, false);
            }
            v.show_list(a, false);
        });
    }
    fn build(&self, a: &Rc<App>) {
        let parts = self.parts.borrow();
        // All and the ones made here (Continue Watching, Trending, genres) stay above the playlist's name.
        let lead = parts.first().map_or(0, |p| p.items.iter().take_while(|i| !matches!(i.selection, Selection::Category(_))).count());
        let (mut rows, mut entries) = self.folds.rows(a, &parts, lead);
        if let Some(r) = rows.first_mut() { r.count = Default::default(); }
        if let Some(Some(e)) = entries.first_mut() { e.title = self.all_title().into(); }
        put(&self.rail, rows);
        *self.entries.borrow_mut() = entries;
    }
    /// Row `i` is a playlist's name: opens or closes it.
    pub fn fold(&self, a: &Rc<App>, i: i32) -> bool {
        let Some(p) = self.folds.turn(i) else { return false };
        self.build(a);
        a.win().set_rail_current(self.folds.head_of(p).unwrap_or(i));
        true
    }
    fn query(&self, a: &Rc<App>) -> String { a.win().get_vod_query().trim().to_string() }
    /// The grid, the matches or the rows, whichever is asked for. `new`: from the top.
    fn show_list(&self, a: &Rc<App>, new: bool) {
        let (w, k, s, q) = (a.win(), self.kind.get(), a.settings(), self.query(a));
        let grid = self.grid.borrow().clone();
        w.set_vod_category(grid.as_ref().map_or(tr(self.all_title()).into(), |g| shown_title(g.sel, &g.title).into()));
        if a.win().get_zone() != Zone::Rail { w.set_rail_current(self.entry_at(grid.as_ref())); }
        let searching = !query_words(&q).is_empty();
        w.set_vod_back_on(grid.is_some());
        w.set_poster_empty(Default::default());
        if !searching && grid.is_none() && !s.vod_all_one_list && !matches!(a.look(), Look::Xcube | Look::Game) {
            let was = self.flat.borrow_mut().take().is_some();
            w.set_poster_grid(false);
            w.set_vod_heading(Default::default());
            if was || new { self.lines.notify.reset(); self.select(a, 0, 0, true); }
            if self.shelves.borrow().is_empty() { w.set_poster_empty(tr("Nothing to show here yet. If your playlist has movies or series, their categories may be hidden in Settings.").into()); }
            return;
        }
        let heading = if searching { String::new() } else { grid.as_ref().map_or(tr(self.all_title()).into(), |g| shown_title(g.sel, &g.title)) };
        let playlists: Vec<i64> = { let mut l: Vec<i64> = vec![]; for e in self.shelves.borrow().iter().map(|s| s.entry.provider) { if !l.contains(&e) { l.push(e); } } l };
        let first = playlists.first().copied().unwrap_or(0);
        let asked = self.asked.get() + 1;
        self.asked.set(asked);
        for s in self.shelves.borrow_mut().iter_mut() { s.asked = false; }
        a.job(move |e| -> imd_core::Result<Vec<VodItem>> {
            let s = e.settings();
            if searching {
                // All looks in every playlist in use, a category only in its own.
                return match &grid {
                    None => Ok(playlists.iter().map(|&p| search::in_category(&e.db, p, k, None, &q, &s)).collect::<Result<Vec<_>, _>>()?.concat()),
                    Some(g) => search::in_category(&e.db, g.provider, k, if let Selection::Category(id) = g.sel { Some(id) } else { None }, &q, &s),
                };
            }
            let (p, sel) = grid.map_or((first, Selection::All), |g| (g.provider, g.sel));
            e.vod_titles(p, k, sel, None, &s)
        }, move |a, r| {
            let v = &a.vod;
            if v.asked.get() != asked { return; }
            let w = a.win();
            let l = match r { Ok(l) => l, Err(e) => return a.say(e.to_string()) };
            let new = new || v.flat.borrow().is_none();
            let ((r, c), n) = (v.at(a), v.cols.get().max(1));
            let was = v.flat.borrow().as_ref().and_then(|l| l.get(r * n + c).map(|x| x.id)).filter(|_| !new);
            w.set_poster_empty(tr(if l.is_empty() { if searching { "No matches" } else { "Nothing here" } } else { "" }).into());
            w.set_poster_grid(true);
            w.set_vod_heading(heading.into());
            let last = l.len().saturating_sub(1);
            *v.flat.borrow_mut() = Some(l);
            v.lines.notify.reset();
            // One taken out leaves the highlight on the next.
            let (r, c) = if new { (0, 0) } else { was.and_then(|id| v.find(id)).unwrap_or({ let i = (r * n + c).min(last); (i / n, i % n) }) };
            v.select(a, r, c, new);
        });
    }
    fn entry_at(&self, grid: Option<&Entry>) -> i32 { grid.and_then(|g| self.entries.borrow().iter().position(|e| e.as_ref().is_some_and(|e| e.is(g)))).unwrap_or(0) as i32 }
    /// Opens the category in row `i` of the list.
    pub fn pick(&self, a: &Rc<App>, i: i32) { if let Some(en) = self.entries.borrow().get(i as usize).cloned().flatten() { a.win().set_rail_current(i); self.pick_entry(a, Some(en).filter(|e| e.sel != Selection::All)); } }
    fn pick_entry(&self, a: &Rc<App>, en: Option<Entry>) {
        *self.grid.borrow_mut() = en;
        a.win().set_vod_query(Default::default());
        a.win().set_zone(Zone::Main);
        self.show_list(a, true);
    }
    /// Typed in the search line: looked for after a moment.
    pub fn searched(&self, _: &Rc<App>) { self.typing.start(TimerMode::SingleShot, Duration::from_millis(300), || if let Some(a) = app() { a.vod.show_list(&a, true); }); }
    pub fn leave_search(&self, a: &Rc<App>, by: i32) {
        let w = a.win();
        w.invoke_take_keys();
        w.set_zone(Zone::Main);
        if by == 0 && !w.get_vod_query().is_empty() { w.set_vod_query(Default::default()); self.show_list(a, true); }
        if by < 0 { crate::keys::to_top(a); }
    }

    /// Highlights a poster. `far`: its row is scrolled to the top.
    pub fn select(&self, a: &Rc<App>, r: usize, c: usize, far: bool) {
        let w = a.win();
        let r = r.min(self.line_count(&a.settings()).saturating_sub(1));
        w.set_poster_row(r as i32);
        w.set_poster_col(c.min(self.line_len(a, r).saturating_sub(1)) as i32);
        if far { w.invoke_show_posters(r as i32); }
        self.hero(a);
    }
    /// The mouse is over a poster.
    pub fn pointed(&self, a: &Rc<App>, r: i32, c: i32) {
        // While they move past under it, the mouse points at none: each would load its title and big picture.
        if self.rolled.get().is_some_and(|t| t.elapsed() < STILL) { self.under.set(Some((r, c))); return; }
        let w = a.win(); if w.get_zone() == Zone::Rail || (w.get_poster_row(), w.get_poster_col()) == (r, c) && w.get_zone() == Zone::Main { return; } w.set_zone(Zone::Main);
        self.select(a, r as usize, c as usize, false);
    }
    /// The wheel was turned. Not told by the list itself: watching where it is makes Slint stop its movement halfway.
    pub fn rolled(&self) {
        self.rolled.set(Some(Instant::now()));
        self.still.start(TimerMode::SingleShot, STILL, || if let Some(a) = app() {
            if let Some((r, c)) = a.vod.under.take() { a.vod.pointed(&a, r, c); }
            // Slint looks for what is under the mouse only when it moves.
            a.win().window().dispatch_event(WindowEvent::PointerMoved { position: a.vod.mouse.get() });
        });
    }
    /// Opens the title, or the whole category from See More.
    pub fn enter(&self, a: &Rc<App>, r: i32, c: i32) {
        a.win().set_zone(Zone::Main);
        self.select(a, r as usize, c as usize, false);
        if let Some(x) = self.title_at(a, r as usize, c as usize) { return self.show(a, x, self.kind.get()); }
        let en = self.shelves.borrow().get(r as usize).filter(|s| s.read && self.flat.borrow().is_none()).map(|s| s.entry.clone());
        if en.is_some() { self.pick_entry(a, en); }
    }
    /// The title highlighted, above the posters.
    fn hero(&self, a: &Rc<App>) {
        let (w, k, (r, c)) = (a.win(), self.kind.get(), self.at(a));
        let Some(x) = self.title_at(a, r, c) else {
            if self.line_len(a, r) == 0 { w.set_vod_title(Default::default()); w.set_vod_facts(Default::default()); w.set_vod_about(Default::default()); w.set_vod_picture(Default::default()); }
            return;
        };
        let d = self.detail(k, x.id);
        w.set_vod_title(x.name.as_str().into());
        w.set_vod_facts(model(facts(&x, d.as_deref(), None, false)));
        w.set_vod_about(d.as_ref().map_or(Default::default(), |d| d.plot.as_str().into()));
        w.set_vod_picture(self.behind(a, &x, d.as_deref()));
        let s = a.settings();
        // A locked title's picture is all it says here.
        if d.is_some() || x.locked && s.parental_on && s.parental_pin.is_some() { self.rest.stop(); return; }
        self.rest.start(TimerMode::SingleShot, Duration::from_millis(500), move || if let Some(a) = app() { a.vod.ask(&a, &x, k); });
    }
    fn behind(&self, a: &Rc<App>, x: &VodItem, d: Option<&Detail>) -> Image {
        let small = || a.images.get(places(&[&x.poster]), POSTER);
        a.images.get(places(&[&d.and_then(|d| d.backdrop.clone()), &x.poster]), BEHIND).or_else(small).unwrap_or_default()
    }

    // --- What the server says about a title ---

    /// "2022 · Drama · ★ 7.7", over the player.
    pub fn info(&self, k: Kind, x: &VodItem) -> String {
        let genre = self.detail(k, x.id).map(|d| d.genre.split(',').map(str::trim).filter(|g| !g.is_empty()).collect::<Vec<_>>().join(" · ")).unwrap_or_default();
        [x.year.map(|y| y.to_string()).unwrap_or_default(), genre, x.rating.filter(|r| *r > 0.0).map(|r| format!("★ {r:.1}")).unwrap_or_default()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("  ·  ")
    }
    fn detail(&self, k: Kind, id: i64) -> Option<Rc<Detail>> { self.details.borrow().get(&(k, id)).cloned().flatten() }
    /// Once for each title.
    pub fn plot(&self, k: Kind, id: i64) -> String { self.detail(k, id).map_or(String::new(), |d| d.plot.clone()) }
    /// How far everything is, as Home read it.
    pub fn watched(&self, l: Vec<ProgressRow>) { *self.progress.borrow_mut() = l; }
    pub fn ask(&self, a: &Rc<App>, x: &VodItem, k: Kind) {
        let id = x.id;
        {
            let mut l = self.details.borrow_mut();
            if l.contains_key(&(k, id)) { return; }
            if l.len() > 400 { l.retain(|_, d| d.is_none()); }
            l.insert((k, id), None);
        }
        a.job(move |e| -> imd_core::Result<Detail> {
            // What is known already first; the server may be slow or not say.
            let mut o = Detail::default();
            if k == Kind::Movie {
                let Some(m) = e.film(id)? else { return Ok(o) };
                let d = e.film_detail(&m).unwrap_or_else(|e| { log::info!("no film details: {e}"); None }).unwrap_or_default();
                o.apart = m.stream_url.as_deref().is_some_and(apart);
                o.choose = m.stream_url.as_deref().is_some_and(|u| u.starts_with(imd_core::source::stremio::PLAY));
                (o.backdrop, o.height, o.secs) = (d.backdrop, d.height, d.duration_secs.or(m.duration_secs).unwrap_or(0));
                (o.plot, o.genre) = (d.plot.or(m.plot).unwrap_or_default(), d.genre.or(m.genre).unwrap_or_default());
                o.credits = [("Director", d.director.or(m.director)), ("Cast", d.cast.or(m.cast))].into_iter().filter_map(|(n, v)| v.filter(|v| !v.trim().is_empty()).map(|v| format!("{n}: {v}"))).collect::<Vec<_>>().join("  ·  ");
            } else if let Some(s) = e.series(id)? {
                match e.series_detail(&s) {
                    Ok(mut d) => { d.episodes.sort_by_key(|e| (e.season, e.number)); (o.backdrop, o.plot, o.genre, o.episodes) = (d.backdrop, d.plot.or(s.plot).unwrap_or_default(), d.genre.or(s.genre).unwrap_or_default(), Arc::new(d.episodes)); o.marked = e.trakt.mark_series(Some(id))?; }
                    Err(x) => { o.plot = s.plot.unwrap_or_default(); o.trouble = format!("The episodes couldn't be read. {x}"); }
                }
            }
            Ok(o)
        }, move |a, r| {
            let v = &a.vod;
            let d = Rc::new(r.unwrap_or_else(|e| Detail { trouble: e.to_string(), ..Default::default() }));
            if d.marked { v.progressed(a); }
            v.details.borrow_mut().insert((k, id), Some(d));
            if a.win().get_page() == Page::Home { return a.home.draw(a); }
            if v.open.borrow().as_ref().is_some_and(|o| o.kind == k && o.item.id == id) { v.page(a); }
            if v.kind.get() != k { return; }
            if v.on_screen(a) { let (r, c) = v.at(a); if v.title_at(a, r, c).is_some_and(|x| x.id == id) { v.hero(a); } if v.flat.borrow().is_none() || v.grid.borrow().as_ref().is_some_and(|g| g.sel == Selection::Continue) { v.redraw(a); } }
        });
    }
    /// More pictures are here.
    pub fn arrived(&self, a: &Rc<App>) {
        if !self.on_screen(a) { return; }
        if self.open.borrow().is_some() { return self.page(a); }
        self.redraw(a);
        self.hero(a);
    }

    // --- A title's page ---

    /// `from`: the page a title was opened on, where Back goes again.
    pub fn show_from(&self, a: &Rc<App>, x: VodItem, k: Kind, from: Page) { self.from.set(Some(from)); self.show(a, x, k); }
    pub fn show(&self, a: &Rc<App>, x: VodItem, k: Kind) {
        let key = format!("v{}{}", k.name(), x.id);
        let (cat, id) = (x.category_id, x.id);
        let k2 = key.clone();
        // A locked title's page says as much as its picture does.
        a.job(move |e| e.title_needs_pin(cat, &k2), move |a, r| match r {
            Ok(false) => a.vod.opened(a, x, k),
            Ok(true) => a.play.pin(a, &key, i64::MAX, move |a| a.vod.opened(a, x.clone(), k)),
            Err(e) => a.say(format!("{e} ({id})")),
        });
    }
    fn opened(&self, a: &Rc<App>, x: VodItem, k: Kind) {
        let w = a.win();
        // What failed before may work now.
        if self.detail(k, x.id).is_some_and(|d| !d.trouble.is_empty()) { self.details.borrow_mut().remove(&(k, x.id)); }
        let (id, provider, cat) = (x.id, x.provider_id, x.category_id);
        if let Some(o) = self.open.borrow_mut().take() { self.trail.borrow_mut().push((o, w.get_details_row(), w.get_details_col())); }
        *self.open.borrow_mut() = Some(Open { item: x.clone(), kind: k, season: None, progress: Default::default(), like: vec![], over: vec![] });
        w.set_details_row(0);
        w.set_details_col(0);
        w.set_details(true);
        w.set_zone(Zone::Main);
        w.invoke_take_keys();
        w.invoke_show_episodes(0);
        self.ask(a, &x, k);
        a.more.ask(a, &x, k);
        self.page(a);
        self.draw_over(a, false);
        a.job(move |e| -> imd_core::Result<_> {
            let more = match cat { Some(c) if k == Kind::Movie => lists::first_titles(&e.db, provider, k, Selection::Category(c), SHELF, &e.settings())?, _ => vec![] };
            Ok((e.progress_of(provider, k, id)?, more))
        }, move |a, r| {
            { let mut o = a.vod.open.borrow_mut(); let Some(o) = o.as_mut().filter(|o| o.item.id == id) else { return }; if let Ok((p, more)) = r { o.progress = p; o.like = more.into_iter().filter(|m| m.id != id).collect(); } }
            a.vod.page(a);
        });
    }
    fn page_kind(&self) -> Kind { self.open.borrow().as_ref().map_or(self.kind.get(), |o| o.kind) }
    /// TMDB has said more about a title.
    pub fn said(&self, a: &Rc<App>, k: Kind, id: i64) { if self.open.borrow().as_ref().is_some_and(|o| o.kind == k && o.item.id == id) { self.page(a); self.draw_over(a, false); } }
    /// What is like the open title: TMDB's recommendations first, then the rest of its category.
    fn like(&self, a: &App) -> Vec<VodItem> {
        let o = self.open.borrow();
        let Some(o) = o.as_ref() else { return vec![] };
        let mut l = a.more.of(o.kind, o.item.id).map(|s| s.similar.clone()).unwrap_or_default();
        for x in &o.like { if !l.iter().any(|y| y.id == x.id) { l.push(x.clone()); } }
        l
    }
    fn seasons(&self) -> Vec<i64> { let mut l: Vec<i64> = self.episodes().iter().map(|e| e.season).collect(); l.sort(); l.dedup(); l }
    fn episodes(&self) -> Arc<Vec<Episode>> { self.open.borrow().as_ref().and_then(|o| self.detail(o.kind, o.item.id)).map_or(Default::default(), |d| d.episodes.clone()) }
    fn season(&self) -> Option<i64> {
        let eps = self.episodes();
        let o = self.open.borrow();
        let o = o.as_ref()?;
        o.season.or_else(|| Some(next_episode(&eps, &o.progress.values().cloned().collect::<Vec<_>>())?.0.season))
    }
    fn of_season(&self) -> Vec<Episode> { let s = self.season(); self.episodes().iter().filter(|e| Some(e.season) == s).cloned().collect() }
    /// Episodes side by side.
    fn tiles(&self) -> usize { (((self.across.get() + 5.0) / 229.0) as usize).max(1) }
    fn tile_line(&self, a: &Rc<App>, r: usize) -> Option<EpisodeRow> {
        let (l, n) = (self.of_season(), self.tiles());
        let o = self.open.borrow();
        let o = o.as_ref()?;
        let backdrop = self.detail(o.kind, o.item.id).and_then(|d| d.backdrop.clone());
        let told = l.first().map(|e| a.more.season(a, &o.item, e.season)).unwrap_or_default();
        Some(EpisodeRow { items: model(l.get(r * n..l.len().min((r + 1) * n))?.iter().map(|e| {
            let p = o.progress.get(&e.remote_id);
            let t = told.get(&e.number).cloned().unwrap_or_default();
            let picture = a.images.get(places(&[&e.thumb, &t.still, &backdrop]), (480, 270));
            let facts = [t.score.map(|s| format!("★ {}", more::points(s))), t.aired.as_deref().and_then(more::aired)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            EpisodeCard {
                tag: format!("E{}", e.number).into(), title: e.title.as_str().into(), facts: facts.into(), about: e.plot.as_deref().filter(|p| !p.trim().is_empty()).or(t.plot.as_deref()).unwrap_or("").into(), length: e.duration_secs.filter(|s| *s > 0).map(|s| length(s * 1000)).unwrap_or_default().into(),
                has_picture: picture.is_some(), picture: picture.unwrap_or_default(), done: p.filter(|p| !p.completed && p.duration_ms > 0).map_or(-1.0, |p| p.position_ms as f32 / p.duration_ms as f32), seen: p.is_some_and(|p| p.completed),
            }
        }).collect()) })
    }
    /// Everything on the page, from what is known now.
    fn page(&self, a: &Rc<App>) {
        let w = a.win();
        let Some((x, k, progress)) = self.open.borrow().as_ref().map(|o| (o.item.clone(), o.kind, o.progress.clone())) else { return };
        let (more, said) = (self.like(a), a.more.of(k, x.id));
        let told = said.as_ref().and_then(|s| s.details.as_ref());
        let shown = told.filter(|_| a.settings().on("tmdbDetails"));
        let d = self.detail(k, x.id);
        let eps = self.episodes();
        let play = |ep: Option<Episode>, at: i64| -> Do { let (x, eps) = (x.clone(), eps.clone()); Rc::new(move |a: &Rc<App>| a.play.title(a, x.clone(), k, ep.clone(), eps.clone(), at)) };
        let mut l: Vec<(String, Do)> = vec![];
        let next = next_episode(&eps, &progress.values().cloned().collect::<Vec<_>>()).map(|(e, at, on)| (e.clone(), at, on));
        if k == Kind::Movie {
            match progress.get("").filter(|p| !p.completed && p.position_ms > 0) {
                Some(p) => { l.push((format!("▶  Resume from {}", length(p.position_ms)), play(None, p.position_ms))); l.push(("↺  From Start".into(), play(None, 0))); }
                None => l.push(("▶  Play".into(), play(None, 0))),
            }
        } else if let Some((e, at, on)) = &next {
            l.push((format!("▶  {} S{} · E{}", if *on { "Resume" } else { "Play" }, e.season, e.number), play(Some(e.clone()), *at)));
            if *on { l.push(("↺  From Start".into(), play(Some(e.clone()), 0))); }
        }
        if a.settings().on("externalPlayer") && !l.is_empty() {
            let (x, ep, at) = (x.clone(), next.as_ref().filter(|_| k == Kind::Series).map(|n| n.0.clone()), if k == Kind::Series { next.as_ref().map_or(0, |n| n.1) } else { progress.get("").filter(|p| !p.completed).map_or(0, |p| p.position_ms) });
            l.insert(1, ("↗  External Player".into(), Rc::new(move |a| crate::outside::title(a, x.clone(), k, ep.clone(), at))));
        }
        let fav = self.favourites.borrow().contains(&(k, x.id));
        let (p, id) = (x.provider_id, x.id);
        l.push((if fav { "★  Favourited" } else { "☆  Favourite" }.into(), Rc::new(move |a| {
            { let mut f = a.vod.favourites.borrow_mut(); if fav { f.remove(&(k, id)); } else { f.insert((k, id)); } }
            a.vod.page(a);
            a.alter(move |e| lists::set_favourite(&e.db, p, k, id, !fav));
        })));
        if k == Kind::Movie {
            let done = progress.get("").is_some_and(|p| p.completed);
            l.push((if done { "✓  Watched" } else { "Mark Watched" }.into(), Rc::new(move |a| a.vod.mark(a, vec![String::new()], !done))));
        } else if let Some((e, ..)) = next { l.push((format!("Mark E{} Watched", e.number), Rc::new(move |a| a.vod.mark(a, vec![e.remote_id.clone()], true)))); }
        if let Some(s) = said.as_ref().filter(|s| k == Kind::Series && !s.similar.is_empty()) {
            let similar: Vec<_> = s.similar.iter().map(|x| (x.clone(), k)).collect();
            l.push(("More Like This".into(), Rc::new(move |a| a.vod.open_over(a, Over::Titles { name: "More Like This".into(), items: Some(similar.clone()), at: 0 }))));
        }
        if d.as_ref().is_some_and(|d| d.choose) { let x = x.clone(); l.push(("Choose Source".into(), Rc::new(move |a| a.vod.choose_source(a, x.clone(), k, None)))); }
        if k == Kind::Movie && !a.settings().on("simpleMode") && d.as_ref().is_some_and(|d| d.apart) { let what = What::Title { item: x.clone(), kind: k, episode: None, episodes: Default::default() }; l.push(("Add to Multi-Watch".into(), Rc::new(move |a| a.multi.add(a, what.clone())))); }
        if k == Kind::Movie && a.rec.on(a) { let x = x.clone(); l.push(("Download".into(), Rc::new(move |a| a.rec.download(a, x.clone(), k, None)))); }
        w.set_details_buttons(model(l.iter().map(|b| tr(&b.0).into()).collect()));
        if w.get_details_row() == 0 { w.set_details_col(w.get_details_col().min(l.len() as i32 - 1)); }
        *self.buttons.borrow_mut() = l.into_iter().map(|b| b.1).collect();
        w.set_details_series(k == Kind::Series);
        w.set_details_title(x.name.as_str().into());
        w.set_details_facts(model(facts(&x, d.as_deref(), said.as_ref().and_then(|s| s.score), true)));
        w.set_details_about(d.as_ref().map(|d| d.plot.as_str()).filter(|p| !p.trim().is_empty()).or(told.and_then(|t| t.plot.as_deref())).unwrap_or("").into());
        w.set_details_logo(shown.and_then(|t| t.logo.clone()).and_then(|l| a.images.get(vec![l], (800, 128))).unwrap_or_default());
        // The first few actors, then the way to everyone.
        put(&self.people, told.filter(|t| t.cast.len() + t.crew.len() > 0).map_or(vec![], |t| {
            let n = if shown.is_some() { t.cast.len().min(4) } else { 0 };
            let rest = t.cast.len() + t.crew.len() - n;
            t.cast[..n].iter().map(|p| a.more.person(a, p)).chain([crate::Person { name: tr("Starring").into(), initial: if rest > 0 { format!("+{rest}") } else { "›".into() }.into(), ..Default::default() }]).collect()
        }));
        w.set_details_credits(d.as_ref().map_or(Default::default(), |d| d.credits.as_str().into()));
        w.set_details_note(match &d { None if k == Kind::Series => "Loading episodes…".into(), Some(d) if !d.trouble.is_empty() => d.trouble.as_str().into(), Some(d) if k == Kind::Series && d.episodes.is_empty() => "No episodes".into(), _ => Default::default() });
        w.set_details_picture(self.behind(a, &x, d.as_deref()));
        let (n, see) = fits(self.across.get(), false, false, more.len());
        w.set_details_more(PosterRow { items: model(more[..n].iter().map(|m| self.poster(a, m, k, false, false)).collect()), more: see, ..Default::default() });
        let (seasons, season) = (self.seasons(), self.season());
        w.set_details_season(seasons.iter().position(|s| Some(*s) == season).map_or(-1, |i| i as i32));
        w.set_details_seasons(model(seasons.iter().map(|s| if *s == 0 { tr("Specials").into() } else { tr(&format!("Season {s}")).into() }).collect()));
        self.cards.notify.reset();
    }
    /// Back: out of what is over the page, then to the page it was opened from, then to the posters.
    pub fn close(&self, a: &Rc<App>) {
        if self.open.borrow_mut().as_mut().is_some_and(|o| o.over.pop().is_some()) { return self.draw_over(a, true); }
        let from = self.trail.borrow_mut().pop();
        if let Some((o, r, c)) = from {
            a.play.forget();
            *self.open.borrow_mut() = Some(o);
            let w = a.win();
            w.set_details_row(r);
            w.set_details_col(c);
            self.page(a);
            self.draw_over(a, true);
            return self.progressed(a);
        }
        self.shut(a);
        match self.from.take() { Some(Page::Search) => a.search.back(a), Some(Page::Home) => a.home.back(a), _ => {} }
    }
    fn shut(&self, a: &Rc<App>) { a.play.forget(); self.trail.borrow_mut().clear(); *self.open.borrow_mut() = None; a.win().set_details(false); a.win().set_over(false); a.win().invoke_take_keys(); self.redraw(a); }

    // --- Over a title's page: the people in it, and titles ---

    pub fn open_over(&self, a: &Rc<App>, o: Over) { if let Some(p) = self.open.borrow_mut().as_mut() { p.over.push(o); } self.draw_over(a, true); }
    fn top(&self) -> Option<Over> { self.open.borrow().as_ref()?.over.last().cloned() }
    /// Who directed and produced it, then its cast.
    fn everyone(&self, a: &App) -> Vec<imd_core::tmdb::Person> { let Some((k, id)) = self.open.borrow().as_ref().map(|o| (o.kind, o.item.id)) else { return vec![] }; a.more.of(k, id).and_then(|s| s.details.as_ref().map(|d| d.crew.iter().chain(&d.cast).cloned().collect())).unwrap_or_default() }
    fn over_lines(&self, a: &App, o: &Over) -> Vec<more::Line> {
        match o {
            Over::People { .. } => { let l = self.everyone(a); let crew = l.iter().filter(|p| !p.jobs.is_empty()).count(); more::lines(&[("Director & Producers", crew), ("Starring", l.len() - crew)], self.persons()) }
            Over::Titles { items, .. } => more::lines(&[("", items.as_ref().map_or(0, Vec::len))], columns(self.across.get())),
        }
    }
    /// People side by side.
    fn persons(&self) -> usize { (((self.across.get() - 50.0) / 100.0) as usize).max(2) }
    /// `new`: the page has just come, so its place is scrolled to.
    fn draw_over(&self, a: &Rc<App>, new: bool) {
        let w = a.win();
        let Some(o) = self.top() else { w.set_over(false); return w.invoke_take_keys() };
        let (lines, title) = (self.over_lines(a, &o), self.open.borrow().as_ref().map(|o| o.item.name.clone()).unwrap_or_default());
        w.set_person_pitch((self.across.get() - 42.0) / self.persons() as f32);
        w.set_over_title(match &o { Over::People { .. } => title, Over::Titles { name, .. } => name.clone() }.into());
        w.set_over_note(tr(match &o { Over::Titles { items: None, .. } => "Looking…", Over::Titles { items: Some(l), .. } if l.is_empty() => "None of these are in your playlists", _ => "" }).into());
        let all = if matches!(o, Over::People { .. }) { self.everyone(a) } else { vec![] };
        put(&self.over, lines.iter().map(|l| match &o {
            _ if !l.heading.is_empty() => more::heading_row(l),
            Over::People { .. } => more::people_row(l, all[l.from..l.to].iter().map(|p| a.more.person(a, p)).collect()),
            Over::Titles { items, .. } => more::titles_row(l, items.as_ref().map_or(vec![], |i| i[l.from..l.to].iter().map(|(x, k)| self.poster(a, x, *k, false, false)).collect())),
        }).collect());
        w.set_over(true);
        w.set_over_at(o.at() as i32);
        if new { w.invoke_take_keys(); w.invoke_top_over(); self.reveal(a, &o, &lines); }
    }
    fn reveal(&self, a: &Rc<App>, o: &Over, lines: &[more::Line]) {
        let people = matches!(o, Over::People { .. });
        let Some(i) = lines.iter().position(|l| (l.from..l.to).contains(&o.at())) else { return };
        // The first line under a heading brings that with it.
        let from: f32 = lines[..if i == 1 { 0 } else { i }].iter().map(|l| l.height(people)).sum();
        let to: f32 = lines[..=i].iter().map(|l| l.height(people)).sum();
        a.win().invoke_show_over(from, to);
    }
    fn over_to(&self, a: &Rc<App>, at: usize) {
        if let Some(o) = self.open.borrow_mut().as_mut().and_then(|o| o.over.last_mut()) { o.set(at); }
        a.win().set_over_at(at as i32);
        if let Some(o) = self.top() { self.reveal(a, &o, &self.over_lines(a, &o)); }
    }
    pub fn over_open(&self, a: &Rc<App>, i: i32) {
        self.over_to(a, i as usize);
        match self.top() {
            Some(Over::People { .. }) => if let Some(p) = self.everyone(a).get(i as usize) { self.titles_with(a, p); },
            Some(Over::Titles { items: Some(l), .. }) => if let Some((x, k)) = l.get(i as usize).cloned() { self.show(a, x, k); },
            _ => {}
        }
    }
    pub fn over_menu(&self, a: &Rc<App>, i: i32, at: (f32, f32)) { if let Some(Over::Titles { items: Some(l), .. }) = self.top() && let Some((x, k)) = l.get(i as usize).cloned() { self.over_to(a, i as usize); self.menu_of(a, x, k, at); } }
    /// One of the actors beside the title, or everyone.
    pub fn person_open(&self, a: &Rc<App>, i: i32) {
        a.win().set_details_row(-1);
        a.win().set_details_col(i);
        if i + 1 == self.people.row_count() as i32 { return self.open_over(a, Over::People { at: 0 }); }
        let p = self.everyone(a).into_iter().filter(|p| p.jobs.is_empty()).nth(i as usize);
        if let Some(p) = p { self.titles_with(a, &p); }
    }
    fn titles_with(&self, a: &Rc<App>, p: &imd_core::tmdb::Person) {
        let Some(id) = p.id else { return };
        let (name, produced) = (p.name.clone(), p.jobs.iter().any(|j| *j != imd_core::tmdb::Job::Director));
        self.open_over(a, Over::Titles { name: name.clone(), items: None, at: 0 });
        a.job(move |e| e.titles_named(&e.tmdb.titles_with(id, produced)), move |a, l| {
            // Left meanwhile, or another is open.
            let waits = match a.vod.open.borrow_mut().as_mut().and_then(|o| o.over.last_mut()) { Some(Over::Titles { name: n, items: items @ None, .. }) if *n == name => { *items = Some(l); true } _ => false };
            if waits { a.vod.draw_over(a, true); }
        });
    }
    fn over_key(&self, a: &Rc<App>, o: &Over, g: Go) -> bool {
        let (lines, at) = (self.over_lines(a, o), o.at());
        let n = lines.last().map_or(0, |l| l.to);
        let by = |at: usize, by: i32| more::beside(&lines, at, by);
        let to = match g {
            Go::Back => { self.close(a); return true; }
            Go::Left => at.saturating_sub(1), Go::Right => at + 1, Go::Up => by(at, -1), Go::Down => by(at, 1), Go::PageUp => by(by(at, -1), -1), Go::PageDown => by(by(at, 1), 1), Go::Home => 0, Go::End => n,
            Go::Enter | Go::Other(' ') => { if n > 0 { self.over_open(a, at as i32); } return true; }
            Go::Menu => { self.over_menu(a, at as i32, (300.0, 260.0)); return true; }
            _ => return false,
        };
        if n > 0 { self.over_to(a, to.min(n - 1)); }
        true
    }
    pub fn press(&self, a: &Rc<App>, i: i32) { a.win().set_details_row(0); a.win().set_details_col(i); let f = self.buttons.borrow().get(i as usize).cloned(); if let Some(f) = f { f(a); } }
    pub fn more_open(&self, a: &Rc<App>, c: i32) {
        let Some((k, item)) = self.open.borrow().as_ref().map(|o| (o.kind, o.item.clone())) else { return };
        a.win().set_details_row(1);
        a.win().set_details_col(c);
        let m = self.like(a).get(c as usize).cloned();
        let see = c == a.win().get_details_more().items.row_count() as i32;
        if let Some(m) = m.filter(|_| !see) { return self.show(a, m, k); }
        let en = self.entries.borrow().iter().flatten().find(|e| e.provider == item.provider_id && Some(e.sel) == item.category_id.map(Selection::Category)).cloned();
        if en.is_some() { self.shut(a); self.from.set(None); self.pick_entry(a, en); }
    }
    pub fn more_menu(&self, a: &Rc<App>, c: i32, at: (f32, f32)) { if let Some(x) = self.like(a).get(c as usize).cloned() { self.menu_of(a, x, self.page_kind(), at); } }
    pub fn pick_season(&self, a: &Rc<App>, i: i32) {
        let Some(s) = self.seasons().get(i as usize).copied() else { return };
        if let Some(o) = self.open.borrow_mut().as_mut() { o.season = Some(s); }
        let w = a.win();
        w.set_details_row(1);
        w.set_details_col(i);
        self.page(a);
        w.invoke_show_season(i);
        w.invoke_show_episodes(0);
    }
    fn episode_at(&self, r: i32, c: i32) -> Option<Episode> { self.of_season().get(r as usize * self.tiles() + c as usize).cloned() }
    pub fn episode(&self, a: &Rc<App>, r: i32, c: i32) {
        let Some(e) = self.episode_at(r, c) else { return };
        let (w, eps) = (a.win(), self.episodes());
        w.set_details_row(r + 2);
        w.set_details_col(c);
        let Some((x, at)) = self.open.borrow().as_ref().map(|o| (o.item.clone(), o.progress.get(&e.remote_id).filter(|p| !p.completed).map_or(0, |p| p.position_ms))) else { return };
        a.play.title(a, x, self.page_kind(), Some(e), eps, at);
    }
    fn mark(&self, a: &Rc<App>, episodes: Vec<String>, on: bool) {
        let Some((p, id)) = self.open.borrow().as_ref().map(|o| (o.item.provider_id, o.item.id)) else { return };
        let k = self.page_kind();
        a.job(move |e| e.mark(p, k, id, &episodes, on), |a, r| { if let Err(e) = r { a.say(e.to_string()); } a.vod.progressed(a); });
    }
    /// Something was watched or marked: the page and the posters show it.
    pub fn progressed(&self, a: &Rc<App>) {
        a.home.reload(a);
        let k = self.page_kind();
        self.reload(a);
        let Some((p, id)) = self.open.borrow().as_ref().map(|o| (o.item.provider_id, o.item.id)) else { return };
        a.job(move |e| e.progress_of(p, k, id), move |a, r| {
            let Ok(of) = r else { return };
            if let Some(o) = a.vod.open.borrow_mut().as_mut().filter(|o| o.item.id == id) { o.progress = of; }
            a.vod.page(a);
        });
    }

    // --- Keys ---

    pub fn key(&self, a: &Rc<App>, g: Go, c: char) -> bool {
        let w = a.win();
        let ((r, col), n) = (self.at(a), self.line_count(&a.settings()));
        let to = match g {
            // Gamestation has names in one column: nothing beside them.
            Go::Right if a.look() == Look::Game => return true,
            Go::Left if col == 0 && a.look() == Look::Game => { crate::keys::to_top(a); return true; }
            Go::Up if r == 0 => { w.invoke_type_vod(); return true; }
            Go::Left if col == 0 => { crate::keys::categories(a); return true; }
            Go::Up => (r - 1, col), Go::Down => (r + 1, col), Go::Left => (r, col - 1), Go::Right => (r, col + 1),
            Go::PageUp => (r.saturating_sub(3), col), Go::PageDown => (r + 3, col), Go::Home => (0, 0), Go::End => (n, usize::MAX),
            Go::Enter | Go::Other(' ') => { self.enter(a, r as i32, col as i32); return true; }
            Go::Menu => { self.poster_menu(a, r as i32, col as i32, (300.0, 260.0)); return true; }
            // Out of the search, then out of the category, then to the category list.
            Go::Back => { if !self.query(a).is_empty() { self.leave_search(a, 0) } else if self.grid.borrow().is_some() && !matches!(a.look(), Look::Xcube | Look::Game | Look::Retro) { self.pick_entry(a, None) } else { crate::keys::categories(a) } return true; }
            _ if c == '/' => { w.invoke_type_vod(); return true; }
            _ => return false,
        };
        self.select(a, to.0, to.1, true);
        true
    }
    pub fn page_key(&self, a: &Rc<App>, g: Go) -> bool {
        if let Some(o) = self.top() { return self.over_key(a, &o, g); }
        let w = a.win();
        let (r, c) = (w.get_details_row(), w.get_details_col());
        let cast = self.people.row_count() as i32;
        let (tiles, have) = (self.tiles() as i32, self.of_season().len() as i32);
        let series = w.get_details_series();
        let len = |r: i32| match r { -1 => cast, 0 => self.buttons.borrow().len() as i32, 1 if series => self.seasons().len() as i32, 1 => { let m = w.get_details_more(); m.items.row_count() as i32 + m.more as i32 } _ if series => (have - (r - 2) * tiles).clamp(0, tiles), _ => 0 };
        let last_ep = (2 + (have - 1).max(0) / tiles.max(1), (have - 1).max(0) % tiles.max(1));
        let to = match g {
            Go::Back => { self.close(a); return true; }
            Go::Left if series && have > 1 && r == 2 && c == 0 => last_ep,
            Go::Right if series && have > 1 && (r, c) == last_ep => (2, 0),
            Go::Left => (r, (c - 1).max(0)), Go::Right => (r, (c + 1).min(len(r) - 1)),
            Go::Up => (r - 1, c), Go::Down => (r + 1, c), Go::PageUp => (r - 2, c), Go::PageDown => (r + 2, c), Go::Home => (0, 0), Go::End => (1 + (have + tiles - 1) / tiles.max(1), c),
            Go::Enter | Go::Other(' ') => { match r { -1 => self.person_open(a, c), 0 => self.press(a, c), 1 if series => self.pick_season(a, c), 1 => self.more_open(a, c), _ => self.episode(a, r - 2, c) } return true; }
            Go::Menu => { if !series && r == 1 { self.more_menu(a, c, (300.0, 300.0)) } else if r >= 2 { self.episode_menu(a, r - 2, c, (300.0, 300.0)) } return true; }
            _ => return false,
        };
        let mut to_r = to.0.max(if cast > 0 && r <= 0 { -1 } else { 0 });
        while to_r > 0 && len(to_r) == 0 { to_r -= 1; }
        // The seasons are entered at the one shown.
        let to_c = if to_r != r && to_r == 1 && series { w.get_details_season().max(0) } else { to.1.clamp(0, (len(to_r) - 1).max(0)) };
        if to_r == 1 && series && to_r == r && to_c != c { self.pick_season(a, to_c); return true; }
        w.set_details_row(to_r);
        w.set_details_col(to_c);
        if to_r >= 2 { w.invoke_show_episodes(to_r - 2); }
        true
    }

    // --- Menus ---

    pub fn poster_menu(&self, a: &Rc<App>, r: i32, c: i32, at: (f32, f32)) {
        let Some(x) = self.title_at(a, r as usize, c as usize) else { return };
        a.win().set_zone(Zone::Main);
        self.select(a, r as usize, c as usize, false);
        self.title_menu(a, x, at);
    }
    fn title_menu(&self, a: &Rc<App>, x: VodItem, at: (f32, f32)) { self.menu_of(a, x, self.kind.get(), at) }
    pub fn menu_of(&self, a: &Rc<App>, x: VodItem, k: Kind, at: (f32, f32)) {
        let (k, p, id, fav, y) = (k, x.provider_id, x.id, self.favourites.borrow().contains(&(k, x.id)), x.clone());
        let mut l = vec![item("Open", false, move |a| a.vod.show(a, y.clone(), k)), item(if fav { "Remove from Favourites" } else { "Add to Favourites" }, false, move |a| a.alter(move |e| lists::set_favourite(&e.db, p, k, id, !fav)))];
        if self.progress.borrow().iter().any(|r| r.kind == k && r.item_id == id) { l.push(item("Remove from Continue Watching", false, move |a| a.alter(move |e| e.forget_place(p, k, id)))); }
        if k == Kind::Movie && a.settings().on("externalPlayer") { let x = x.clone(); l.push(item("External Player", false, move |a| crate::outside::title(a, x.clone(), k, None, 0))); }
        a.open_menu(&x.name, at, l);
    }
    pub fn episode_menu(&self, a: &Rc<App>, r: i32, c: i32, at: (f32, f32)) {
        let Some(e) = self.episode_at(r, c) else { return };
        a.win().set_details_row(r + 2);
        a.win().set_details_col(c);
        let all = self.episodes();
        let Some((x, p)) = self.open.borrow().as_ref().map(|o| (o.item.clone(), o.progress.get(&e.remote_id).cloned())) else { return };
        let done = p.as_ref().is_some_and(|p| p.completed);
        let ids = |f: &dyn Fn(&Episode) -> bool| -> Vec<String> { all.iter().filter(|x| f(x)).map(|x| x.remote_id.clone()).collect() };
        let up_to = ids(&|x| (x.season > 0 || e.season == 0) && (x.season, x.number) <= (e.season, e.number));
        let season = ids(&|x| x.season == e.season);
        let (id, title, k, y, ep) = (e.remote_id.clone(), episode_name(&e), self.page_kind(), x.clone(), e.clone());
        let mut l = vec![];
        if p.is_some_and(|p| !p.completed && p.position_ms > 0) { let all = all.clone(); l.push(item("Play from Start", false, move |a| a.play.title(a, x.clone(), k, Some(e.clone()), all.clone(), 0))); }
        if ep.stream_url.starts_with(imd_core::source::stremio::PLAY) { let (y, ep) = (y.clone(), ep.clone()); l.push(item("Choose Source", false, move |a| a.vod.choose_source(a, y.clone(), k, Some(ep.clone())))); }
        l.push(item(if done { "Mark Unwatched" } else { "Mark Watched" }, false, move |a| a.vod.mark(a, vec![id.clone()], !done)));
        l.push(item("Watched up to Here", false, move |a| a.vod.mark(a, up_to.clone(), true)));
        l.push(item("Mark Season Watched", false, move |a| a.vod.mark(a, season.clone(), true)));
        if !a.settings().on("simpleMode") && apart(&ep.stream_url) { let what = What::Title { item: y.clone(), kind: k, episode: Some(ep.clone()), episodes: Default::default() }; l.push(item("Add to Multi-Watch", false, move |a| a.multi.add(a, what.clone()))); }
        if a.settings().on("externalPlayer") { let (y, ep) = (y.clone(), ep.clone()); l.push(item("External Player", false, move |a| crate::outside::title(a, y.clone(), k, Some(ep.clone()), 0))); }
        if a.rec.on(a) { l.push(item("Download", false, move |a| a.rec.download(a, y.clone(), k, Some(ep.clone())))); }
        a.open_menu(&title, at, l);
    }
    /// Every link the add-ons give; Play takes the first.
    fn choose_source(&self, a: &Rc<App>, x: VodItem, k: Kind, ep: Option<Episode>) {
        let (id, p, link) = (x.id, x.provider_id, ep.as_ref().map(|e| e.stream_url.clone()));
        a.say("Looking for sources…");
        a.job(move |e| { let link = match link { Some(l) => l, None => e.film(id)?.and_then(|m| m.stream_url).unwrap_or_default() }; e.sources(p, &link) }, move |a, r| match r {
            Err(e) => a.say(e.to_string()),
            Ok(l) if l.is_empty() => a.say(imd_core::providers::NO_STREAM),
            Ok(l) => {
                a.win().set_toast(Default::default());
                let (at, eps) = (a.vod.open.borrow().as_ref().and_then(|o| o.progress.get(ep.as_ref().map_or("", |e| e.remote_id.as_str())).filter(|p| !p.completed).map(|p| p.position_ms)).unwrap_or(0), a.vod.episodes());
                a.ask("Choose Source", l.into_iter().map(|(name, url)| { let (x, ep, eps) = (x.clone(), ep.clone(), eps.clone()); crate::ui::button(name, "", "", move |a| { a.close_dialog(); a.play.title_from(a, x.clone(), k, ep.clone(), eps.clone(), at, url.clone()); }) }).collect());
            }
        });
    }
    pub fn rail_menu(&self, a: &Rc<App>, i: i32, at: (f32, f32)) {
        let Some(e) = self.entries.borrow().get(i as usize).cloned().flatten() else { return };
        if let Selection::Category(id) = e.sel && !a.settings().on("simpleMode") { a.open_menu(&e.title, at, category_items(id, &e.title, e.locked, a.settings().parental_on)); }
    }

    /// For tests: what is on the screen.
    pub fn state(&self, a: &Rc<App>) -> String {
        let (w, (r, c)) = (a.win(), self.at(a));
        let said = |f: ModelRc<Fact>| f.iter().map(|f| f.text.to_string()).collect::<Vec<_>>().join(" ");
        let list = match &*self.flat.borrow() { Some(l) => format!("grid=[{}] titles={}", w.get_vod_heading(), l.len()), None => { let l = self.shelves.borrow(); format!("rows={} row=[{}]", l.len(), l.get(r).map_or("", |s| &s.title)) } };
        let score = self.lines.row_data(r).and_then(|l| l.items.row_data(c)).map(|p| p.score).unwrap_or_default();
        let mut s = format!(" {list} poster={r},{c} title=[{} / {} / {}]", w.get_vod_title(), said(w.get_vod_facts()), w.get_vod_about());
        s += &format!(" score=[{score}]");
        if w.get_details() {
            s += &format!(" details=[{} / {} / {}] at={},{} season={} episodes={} more={} note=[{}]", w.get_details_title(), said(w.get_details_facts()), w.get_details_buttons().iter().map(|b| b.to_string()).collect::<Vec<_>>().join("|"),
                w.get_details_row(), w.get_details_col(), w.get_details_season(), self.of_season().len(), w.get_details_more().items.row_count(), w.get_details_note());
            s += &format!(" about=[{}] cast=[{}] logo={} pages={}", w.get_details_about(), self.people.iter().map(|p| if p.role.is_empty() { format!("{} {}", p.name, p.initial) } else { format!("{} as {}", p.name, p.role) }).collect::<Vec<_>>().join("|"), w.get_details_logo().size().width > 0, self.trail.borrow().len());
            if let Some(e) = self.cards.row_data(0) { s += &format!(" tiles=[{}]", e.items.iter().map(|e| format!("{}: {}", e.title, e.facts)).collect::<Vec<_>>().join("|")); }
            if w.get_over() { s += &format!(" over=[{}: {}] over-at={} note=[{}]", w.get_over_title(), self.over.iter().map(|r| format!("{}{}{}", r.heading, r.people.iter().map(|p| format!("{} ({})", p.name, p.role)).collect::<Vec<_>>().join("|"), r.posters.iter().map(|p| p.title.to_string()).collect::<Vec<_>>().join("|"))).collect::<Vec<_>>().join(" ; "), w.get_over_at(), w.get_over_note()); }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn facts_in_1_5s_order() {
        let x = VodItem { year: Some(2001), rating: Some(7.25), ..Default::default() };
        let said = |l: Vec<Fact>| l.into_iter().map(|f| f.text.to_string()).collect::<Vec<_>>();
        assert_eq!(said(facts(&x, None, None, false)), ["2001", "★ 7.2"]);
        let ep = |season| Episode { season, ..Default::default() };
        let d = Detail { genre: "Drama, Crime".into(), secs: 5400, height: Some(1080), episodes: Arc::new(vec![ep(1), ep(2)]), ..Default::default() };
        assert_eq!(said(facts(&x, Some(&d), Some(8.0), true)), ["2001", "2 Seasons", "FULL HD", "1h 30m", "★ 7.2", "TMDB 8.0", "Drama · Crime"]);
        assert!(facts(&VodItem { rating: Some(0.0), ..Default::default() }, None, None, false).is_empty());
    }
    #[test] fn a_row_fills_the_window() {
        // A TV: six posters and See More.
        assert_eq!((fits(918.0, false, false, 26), fits(918.0, false, false, 7), columns(918.0)), ((6, true), (7, false), 7));
        assert_eq!((fits(918.0, true, false, 9), fits(300.0, false, false, 9), fits(0.0, false, false, 0)), ((1, true), (1, true), (0, false)));
        assert!(fits(2700.0, false, false, SHELF).1, "enough are read for the widest window");
    }
    #[test] fn how_far_and_how_many_left() {
        let p = |id, pos, done| ProgressRow { kind: Kind::Movie, item_id: id, position_ms: pos, duration_ms: 10, completed: done, ..Default::default() };
        let l = [p(1, 5, false), p(1, 9, false), p(2, 10, true)];
        assert_eq!((part(Kind::Movie, 1, &l), part(Kind::Movie, 2, &l), part(Kind::Series, 1, &l)), (Some(0.5), None, None));
        let e = |season, number| Episode { season, number, ..Default::default() };
        let eps = [e(0, 1), e(0, 2), e(1, 1), e(1, 2), e(2, 1)];
        assert_eq!((episodes_left(&eps, &eps[3]), episodes_left(&eps, &eps[0])), (2, 2));
        assert_eq!((length(5_400_000), length(600_000)), ("1h 30m".into(), "10m".into()));
    }
}
