//! Live TV: the category list, the guide and what can be done to a channel.
use crate::tr::tr;
use crate::{RailRow, guide::{self, GuideModel, MINUTE, STEP}, ui::{App, Do, Row, button, choice, clock, day, header, info, item}};
use imd_core::{db::rows::ProgrammeRow, edit, epg::{guide as programmes, matcher, status}, lists::{self, ChannelItem, RailItem, Selection}, merge, model::*, now_ms};
use slint::{Model, ModelRc, Timer, VecModel};
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}, rc::Rc, time::Duration};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry { pub provider: i64, pub sel: Selection, pub title: String, pub locked: bool }

/// Programmes read so far, for `from`..`to` (ms).
#[derive(Default)]
pub struct Held { pub held: HashMap<i64, Vec<ProgrammeRow>>, from: i64, to: i64 }

#[derive(Default)]
pub struct Live {
    entries: RefCell<Vec<Option<Entry>>>,
    pub entry: RefCell<Option<Entry>>,
    pub channels: RefCell<Rc<Vec<ChannelItem>>>,
    /// Row of each channel.
    rows: RefCell<HashMap<i64, usize>>,
    pub favourites: RefCell<HashSet<i64>>,
    pub guide: RefCell<Held>,
    /// The first minute shown and how many are, since 1970.
    pub from: Cell<i64>,
    pub span: Cell<i64>,
    /// The minute the highlight is on; none = the channel itself.
    focus: Cell<Option<i64>>,
    wanted: RefCell<Vec<i64>>,
    reading: Timer,
    /// Counts lists opened and guides read: an answer to an older question is dropped.
    asked: Cell<u64>,
    railed: Cell<u64>,
    pub model: Rc<GuideModel>,
    rail: Rc<VecModel<RailRow>>,
    carried: RefCell<Option<Carried>>,
    parts: RefCell<Vec<Part>>,
    pub folds: Folds,
}
/// A playlist's part of a category list. Closed, only its name shows.
pub struct Part { pub provider: i64, pub name: String, pub items: Vec<RailItem> }
/// Which playlists are open in a category list, until the app closes: the one in use is, the others aren't.
#[derive(Default)]
pub struct Folds { closed: Cell<bool>, open: RefCell<HashSet<i64>>, heads: RefCell<HashMap<i32, i64>>, active: Cell<i64> }
impl Folds {
    /// The rows of a list and what each opens. `parts`: the playlist in use, then the others; `lead`: how many of its rows stay above its name.
    pub fn rows(&self, a: &App, parts: &[Part], lead: usize) -> (Vec<RailRow>, Vec<Option<Entry>>) {
        let s = a.settings();
        // Celestial +'s tabs, Retro's pages and the blades have no names to open: all of it shows.
        let folds = !matches!(a.look(), crate::Look::Plus | crate::Look::Retro | crate::Look::Xcube | crate::Look::Game);
        let (mut rows, mut entries, mut heads) = (vec![], vec![], HashMap::new());
        self.active.set(parts.first().map_or(0, |p| p.provider));
        for (n, p) in parts.iter().enumerate() {
            let open = !folds || if n == 0 { !self.closed.get() || parts.len() == 1 } else { self.open.borrow().contains(&p.provider) };
            let lead = if n > 0 { 0 } else if parts.len() == 1 || !folds { p.items.len() } else { lead.min(p.items.len()) };
            let mut add = |l: &[RailItem], head: Option<RailRow>| {
                rows.extend(rail_rows(l, s.show_category_counts, s.parental_on).into_iter().map(|r| RailRow { deep: n > 0 && folds, ..r }));
                entries.extend(l.iter().map(|i| Some(Entry { provider: p.provider, sel: i.selection, title: i.title.clone(), locked: i.locked })));
                if let Some(h) = head { heads.insert(rows.len() as i32, p.provider); rows.push(h); entries.push(None); }
            };
            let head = (n > 0 || folds && parts.len() > 1).then(|| RailRow { text: p.name.as_str().into(), header: true, fold: if !folds { "" } else if open { "⌃" } else { "⌄" }.into(), ..Default::default() });
            add(&p.items[..lead], head);
            if open { add(&p.items[lead..], None); }
        }
        *self.heads.borrow_mut() = heads;
        (rows, entries)
    }
    /// Opens or closes the playlist whose name is in row `i`; gives it.
    pub fn turn(&self, i: i32) -> Option<i64> {
        let p = self.heads.borrow().get(&i).copied()?;
        if p == self.active.get() { self.closed.set(!self.closed.get()); } else if !self.open.borrow_mut().remove(&p) { self.open.borrow_mut().insert(p); }
        Some(p)
    }
    pub fn show(&self, provider: i64) { if provider != self.active.get() { self.open.borrow_mut().insert(provider); } }
    pub fn head_of(&self, provider: i64) -> Option<i32> { self.heads.borrow().iter().find(|h| *h.1 == provider).map(|h| *h.0) }
}
/// A channel picked up in the guide: to go somewhere else in the list, or into another channel.
struct Carried { channel: ChannelItem, from: usize, merge: bool }

/// Puts `new` where it differs, so what is on screen isn't made anew.
pub fn put<T: Clone + PartialEq + 'static>(m: &VecModel<T>, new: Vec<T>) {
    while m.row_count() > new.len() { m.remove(m.row_count() - 1); }
    for (i, r) in new.into_iter().enumerate() { match m.row_data(i) { None => m.push(r), Some(old) if old != r => m.set_row_data(i, r), _ => {} } }
}

/// The app's own categories in its language, the playlist's by their names.
pub fn shown_title(s: Selection, title: &str) -> String { if matches!(s, Selection::Category(_) | Selection::Group(_)) { title.into() } else { tr(title) } }
pub fn rail_rows(items: &[RailItem], counts: bool, parental: bool) -> Vec<RailRow> {
    items.iter().map(|i| RailRow { text: shown_title(i.selection, &i.title).into(), count: if counts { i.count.to_string().into() } else { Default::default() }, header: false, locked: i.locked && parental, fold: Default::default(), deep: false }).collect()
}

impl Live {
    pub fn begin(&self, a: &Rc<App>) {
        let w = a.win();
        w.set_rail_rows(ModelRc::from(self.rail.clone()));
        w.set_guide_rows(ModelRc::from(self.model.clone()));
        self.from.set(guide::first(now_ms()));
        self.sized(a);
    }
    /// How much time fits.
    pub fn sized(&self, a: &Rc<App>) { 
        // To the half hour that runs off the right edge.
        let span = ((a.win().get_guide_minutes() as f64 / STEP as f64).ceil() as i64 * STEP).max(60);
        if self.span.replace(span) != span { self.moved(a); }
    }
    pub fn want(&self, channel: i64) {
        self.wanted.borrow_mut().push(channel);
        if !self.reading.running() { self.reading.start(slint::TimerMode::SingleShot, Duration::ZERO, || { if let Some(a) = crate::ui::app() { a.live.read(&a); } }); }
    }
    /// Reads the programmes of the rows that came into view.
    fn read(&self, a: &Rc<App>) {
        let mut ids = std::mem::take(&mut *self.wanted.borrow_mut());
        ids.sort_unstable();
        ids.dedup();
        let channels = self.channels.borrow().clone();
        let rows = self.rows.borrow();
        let mut g = self.guide.borrow_mut();
        ids.retain(|id| !g.held.contains_key(id) && rows.contains_key(id));
        if ids.is_empty() { return; }
        if g.to == 0 { g.from = (self.from.get() - 180) * MINUTE; g.to = (self.from.get() + self.span.get() + 540) * MINUTE; }
        // Scrolled far down a long list: the rows left behind are let go.
        if g.held.len() > 600 { let near = rows[&ids[0]]; g.held.retain(|id, _| rows.get(id).is_some_and(|r| r.abs_diff(near) < 200)); }
        let (from, to, asked) = (g.from, g.to, self.asked.get());
        let names: Vec<(i64, String)> = ids.iter().filter_map(|id| Some((*id, channels.get(rows[id])?.name.clone()))).collect();
        let (auto, own) = (a.settings().on("nameGuideAuto"), a.settings().words("nameGuideChannels"));
        drop((g, rows));
        a.job(move |e| { let mut m = programmes::window(&e.db, &ids, from, to)?;
            let mut titles = vec![];
            for (id, n) in names {
                let by_name = !own.is_empty() && m.get(&id).is_none_or(Vec::is_empty) && e.channel(id)?.is_some_and(|c| own.contains(&name_guide_key(&c)));
                titles.push((id, if by_name { Some(programmes::name_guide_title(&n)) } else if auto { programmes::event_title(&n) } else { None }));
            }
            programmes::with_names(&mut m, &titles, from, to);
            Ok::<_, imd_core::Error>((ids, m)) }, move |a, r| {
            let l = &a.live;
            if l.asked.get() != asked { return; }
            let Ok((ids, mut m)) = r.inspect_err(|e| log::warn!("guide not read: {e}")) else { return };
            { let mut g = l.guide.borrow_mut(); for id in &ids { g.held.insert(*id, m.remove(id).unwrap_or_default()); } }
            let at: Vec<usize> = { let r = l.rows.borrow(); ids.iter().filter_map(|id| r.get(id).copied()).collect() };
            for i in at { l.model.notify.row_changed(i); a.play.up.notify.row_changed(i); }
            l.hero(a);
            a.play.draw(a);
        });
    }
    /// Rows drawn again, with what is known.
    pub fn redraw(&self) { let at: Vec<usize> = { let (g, r) = (self.guide.borrow(), self.rows.borrow()); g.held.keys().filter_map(|id| r.get(id).copied()).collect() }; let up = crate::ui::app().filter(|a| a.win().get_tiled()); for i in at { self.model.notify.row_changed(i); if let Some(a) = &up { a.play.up.notify.row_changed(i); } } }

    /// The category list again, then the list that was open.
    pub fn reload(&self, a: &Rc<App>) {
        let asked = self.railed.get() + 1;
        self.railed.set(asked);
        a.win().set_rail_docked(a.settings().rail_docked);
        self.sized(a);
        let first = self.entry.borrow().is_none();
        a.job(move |e| -> imd_core::Result<_> {
            let s = e.settings();
            let Some(active) = e.providers.active()? else { return Ok(None) };
            let own = lists::rail(&e.db, active, Kind::Live, &s, e.country.as_deref())?;
            let others = if s.rail_other_playlists { lists::other_playlists(&e.db, active, Kind::Live, &s)? } else { vec![] };
            Ok(Some((active, own, others, if first { e.db.state("entry")? } else { None })))
        }, move |a, r| {
            let l = &a.live;
            if l.railed.get() != asked { return; }
            let (mut parts, mut last) = (vec![], None);
            match r {
                Err(e) => return a.say(e.to_string()),
                Ok(None) => {}
                Ok(Some((active, own, others, was))) => {
                    last = was;
                    parts.push(Part { provider: active, name: a.playlist(active).0, items: own });
                    parts.extend(others.into_iter().map(|o| Part { provider: o.provider_id, name: o.name, items: o.items }));
                }
            }
            let first = l.parts.replace(parts).is_empty();
            // Left on another playlist's category: that one is open when the app starts.
            if first && let Some(p) = last.as_ref().and_then(|k: &String| k.split(' ').next()?.parse().ok()) { l.folds.active.set(a.active.get().unwrap_or(0)); l.folds.show(p); }
            let entries = l.build(a);
            let find = |f: &dyn Fn(&Entry) -> bool| entries.iter().position(|e| e.as_ref().is_some_and(f));
            let s = a.settings();
            let now = l.entry.borrow().clone();
            // Its playlist is closed in the list, but it is still there.
            if let Some(n) = now.as_ref().filter(|n| !entries.iter().flatten().any(|e| e.is(n)) && l.parts.borrow().iter().any(|p| p.provider == n.provider && p.items.iter().any(|i| i.selection == n.sel))) {
                *l.entries.borrow_mut() = entries;
                if a.win().get_page() == crate::Page::Live { a.win().set_rail_current(l.folds.head_of(n.provider).unwrap_or(0)); }
                return l.list(a, n.clone(), false);
            }
            let at = now.as_ref().and_then(|n| find(&|e| e.is(n)))
                .or_else(|| last.filter(|_| !s.start_on_favourite).and_then(|k| find(&|e| key(e) == k)))
                .or_else(|| s.start_on_favourite.then(|| find(&|e| e.sel == Selection::Favourites)).flatten())
                .or_else(|| find(&|e| matches!(e.sel, Selection::Category(_)))).or_else(|| find(&|_| true));
            *l.entries.borrow_mut() = entries;
            match at {
                Some(i) => l.open(a, i as i32),
                None => { *l.entry.borrow_mut() = None; l.listed(a, vec![], Default::default(), true); }
            }
        });
    }
    fn build(&self, a: &Rc<App>) -> Vec<Option<Entry>> {
        let parts = self.parts.borrow();
        let lead = if a.settings().on("groupsAbovePlaylists") { parts.first().map_or(0, |p| p.items.iter().take_while(|i| !matches!(i.selection, Selection::Category(_) | Selection::Genre(_))).count()) } else { 0 };
        let (rows, entries) = self.folds.rows(a, &parts, lead);
        put(&self.rail, rows);
        entries
    }
    /// Every category there is but Catch-Up, folded or not; another playlist's with its name in front.
    pub fn categories(&self) -> Vec<(String, Entry)> {
        self.parts.borrow().iter().enumerate().flat_map(|(n, p)| p.items.iter().filter(move |i| if n == 0 { i.selection != Selection::CatchUp } else { matches!(i.selection, Selection::Category(_)) })
            .map(move |i| (if n == 0 { i.title.clone() } else { format!("{} › {}", p.name, i.title) }, Entry { provider: p.provider, sel: i.selection, title: i.title.clone(), locked: i.locked }))).collect()
    }
    /// Row `i` is a playlist's name: opens or closes it.
    pub fn fold(&self, a: &Rc<App>, i: i32) -> bool {
        let Some(p) = self.folds.turn(i) else { return false };
        *self.entries.borrow_mut() = self.build(a);
        a.win().set_rail_current(self.folds.head_of(p).unwrap_or(i));
        true
    }
    /// Opens the category in row `i`.
    pub fn open(&self, a: &Rc<App>, i: i32) {
        let Some(e) = self.entries.borrow().get(i as usize).cloned().flatten() else { return };
        let same = self.entry.borrow().as_ref().is_some_and(|n| n.provider == e.provider && n.sel == e.sel);
        if a.win().get_page() == crate::Page::Live { a.win().set_rail_current(i); }
        *self.entry.borrow_mut() = Some(e.clone());
        self.list(a, e, !same);
    }
    fn list(&self, a: &Rc<App>, en: Entry, new: bool) {
        let asked = self.railed.get();
        a.job(move |e| {
            if new { e.keep("entry", key(&en)); }
            let l = lists::channels(&e.db, en.provider, en.sel, &e.settings(), e.country.as_deref())?;
            Ok::<_, imd_core::Error>((en, l, lists::favourite_ids(&e.db, Kind::Live)?))
        }, move |a, r| match r {
            Err(e) => a.say(e.to_string()),
            // Another category was picked, or the lists are being read again, meanwhile.
            Ok((en, l, f)) => if a.live.railed.get() == asked && a.live.entry.borrow().as_ref() == Some(&en) { a.live.listed(a, l, f, new) },
        });
    }
    fn listed(&self, a: &Rc<App>, l: Vec<ChannelItem>, favourites: HashSet<i64>, new: bool) {
        let w = a.win();
        self.let_go(a);
        let was = self.at(w.get_guide_current()).map(|c| c.id);
        *self.rows.borrow_mut() = l.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
        let playing = a.play.aimed();
        let at = if new { playing } else { was }.and_then(|id| self.rows.borrow().get(&id).copied())
            // It left this list: the one that took its place.
            .unwrap_or(if new { 0 } else { (w.get_guide_current().max(0) as usize).min(l.len().saturating_sub(1)) });
        let empty = l.is_empty();
        *self.channels.borrow_mut() = Rc::new(l);
        *self.favourites.borrow_mut() = favourites;
        self.forget_guide();
        self.model.notify.reset();
        a.play.up.notify.reset();
        w.set_category(self.entry.borrow().as_ref().map_or(String::new(), |e| shown_title(e.sel, &e.title)).into());
        a.told();
        if new { self.focus.set(None); }
        w.set_guide_current(at as i32);
        w.invoke_show_guide(at as i32);
        w.set_guide_empty(tr(if !empty { "" } else if a.active.get().is_none() { "Add a playlist to start: Settings › Playlists & Servers" } else { "No channels here" }).into());
        self.mark_playing(a);
        self.head(a);
        self.hero(a);
    }
    fn forget_guide(&self) { self.asked.set(self.asked.get() + 1); *self.guide.borrow_mut() = Held::default(); }

    pub fn at(&self, i: i32) -> Option<ChannelItem> { self.channels.borrow().get(usize::try_from(i).ok()?).cloned() }
    pub fn row_of(&self, channel: i64) -> Option<i32> { self.rows.borrow().get(&channel).map(|&i| i as i32) }
    pub fn mark_playing(&self, a: &Rc<App>) { a.win().set_guide_playing(a.play.channel().and_then(|id| self.row_of(id)).unwrap_or(-1)); }
    pub fn shown(&self, a: &Rc<App>) {
        // Films and series put their categories in the same place.
        a.win().set_rail_rows(ModelRc::from(self.rail.clone()));
        let at = { let now = self.entry.borrow(); now.as_ref().and_then(|n| self.entries.borrow().iter().position(|e| e.as_ref().is_some_and(|e| e.is(n)))) };
        a.win().set_rail_current(at.unwrap_or(0) as i32);
        self.mark_playing(a); self.hero(a);
    }
    /// The programme `channel` shows at `ms`, if it has been read.
    pub fn programme(&self, channel: i64, ms: i64) -> Option<ProgrammeRow> { self.guide.borrow().held.get(&channel)?.iter().find(|p| p.start <= ms && ms < p.stop).cloned() }

    // --- Time ---

    pub fn minute(&self, a: &Rc<App>) {
        let first = guide::first(now_ms());
        // The shown time follows the clock until someone moves it.
        if self.focus.get().is_none() && (1..=STEP).contains(&(first - self.from.get())) { self.from.set(first); self.moved(a); } else { self.redraw(); self.head(a); }
        self.hero(a);
    }
    pub fn slide(&self, a: &Rc<App>, minutes: i64) {
        let s = a.settings();
        let now = guide::first(now_ms());
        let to = (self.from.get() + minutes).clamp(now - s.epg_past_days.max(7) * 1440, now + s.epg_days_to_keep * 1440);
        if self.from.replace(to) != to { self.moved(a); }
    }
    fn moved(&self, a: &Rc<App>) {
        let (from, to) = (self.from.get() * MINUTE, (self.from.get() + self.span.get()) * MINUTE);
        let out = { let g = self.guide.borrow(); g.to != 0 && (from < g.from || to > g.to) };
        if out {
            let at: Vec<usize> = { let (g, r) = (self.guide.borrow(), self.rows.borrow()); g.held.keys().filter_map(|id| r.get(id).copied()).collect() };
            self.forget_guide();
            for i in at { self.model.notify.row_changed(i); }
        } else { self.redraw(); }
        self.head(a);
    }
    fn head(&self, a: &Rc<App>) {
        let (w, s, from) = (a.win(), a.settings(), self.from.get());
        let times: Vec<slint::SharedString> = (0..self.span.get() / STEP).map(|i| clock((from + i * STEP) * MINUTE, &s).into()).collect();
        w.set_guide_times(ModelRc::from(Rc::new(VecModel::from(times))));
        w.set_guide_day(day(from * MINUTE).into());
        w.set_guide_now(((now_ms() - from * MINUTE) as f64 / (self.span.get() * MINUTE) as f64) as f32);
        w.set_guide_focus(self.focus.get().map_or(-1, |m| m as i32));
    }
    pub fn focus(&self) -> Option<i64> { self.focus.get() }
    /// The highlight on `minute` of the row, the shown time moved so it can be seen.
    pub fn set_focus(&self, a: &Rc<App>, minute: Option<i64>) {
        self.focus.set(minute);
        let from = self.from.get();
        let to = match minute { None => guide::first(now_ms()), Some(m) if m < from || m >= from + a.win().get_guide_minutes() as i64 - 15 => m.div_euclid(STEP) * STEP - if m < from { 0 } else { STEP }, _ => from };
        if to != from { self.from.set(to); self.moved(a); }
        self.head(a);
        self.hero(a);
    }
    /// Left or right in the guide; false when it is already on the channel and goes left.
    pub fn step(&self, a: &Rc<App>, by: i32) -> bool {
        let Some(c) = self.at(a.win().get_guide_current()) else { return by > 0 };
        if by < 0 && self.focus.get().is_none() { return false; }
        let now = now_ms() / MINUTE;
        let days = c.archive_days.filter(|_| a.settings().catch_up_on);
        let to = { let g = self.guide.borrow(); guide::step(g.held.get(&c.id).map_or(&[][..], |l| l), self.focus.get(), by, now, days.map_or(now, |d| now - d * 1440)) };
        if by > 0 && to.is_some_and(|t| t > now + a.settings().epg_days_to_keep * 1440) { return true; }
        self.set_focus(a, to);
        by > 0 || to.is_some()
    }

    /// The highlighted channel's programme, next to the picture.
    pub fn hero(&self, a: &Rc<App>) {
        let w = a.win();
        let (s, now) = (a.settings(), now_ms());
        let Some(c) = self.at(w.get_guide_current()) else {
            w.set_hero_channel("".into()); w.set_hero_title("".into()); w.set_hero_line("".into()); w.set_hero_note("".into()); w.set_hero_about("".into()); w.set_hero_done(-1.0); w.set_hero_logo(Default::default()); w.set_hero_badges(Default::default());
            return;
        };
        let at = self.focus.get().map_or(now, |m| m * MINUTE + MINUTE / 2);
        let p = self.programme(c.id, at);
        let (mut start, mut long, mut picture) = (String::new(), String::new(), None);
        w.set_hero_channel(match c.number.filter(|_| s.show_channel_numbers) { Some(n) => format!("{n}  {}", c.name), None => c.name.clone() }.into());
        w.set_hero_logo(a.images.get(imd_core::logos::shown_all(&c.logos, &s.logo_order), (240, 172)).unwrap_or_default());
        match p {
            None => { w.set_hero_title(c.name.as_str().into()); w.set_hero_line(c.name.as_str().into()); w.set_hero_note(tr("No guide information").into()); w.set_hero_about("".into()); w.set_hero_done(-1.0); }
            Some(p) => {
                w.set_hero_title(p.title.as_str().into());
                w.set_hero_line(headline(&p, now, &s).into());
                if p.id != 0 { start = if day(p.start) == day(now) { clock(p.start, &s) } else { format!("{} {}", day(p.start), clock(p.start, &s)) }; long = times(&p, &s); }
                picture = p.icon.clone();
                w.set_hero_note("".into());
                w.set_hero_about(p.desc.clone().unwrap_or_default().into());
                w.set_hero_done(if p.id != 0 && p.start <= now && now < p.stop { (now - p.start) as f32 / (p.stop - p.start).max(1) as f32 } else { -1.0 });
            }
        }
        w.set_hero_start(start.into());
        w.set_hero_times(long.into());
        self.picture(a, picture);
        let known = if a.play.channel() == Some(c.id) { a.play.badges() } else { vec![] };
        w.set_hero_badges(ModelRc::from(Rc::new(VecModel::from(known.into_iter().map(Into::into).collect::<Vec<slint::SharedString>>()))));
    }

    /// Celestial Stream's picture of the programme, once the highlight rests: going down the guide doesn't fetch one for every row.
    fn picture(&self, a: &Rc<App>, from: Option<String>) {
        thread_local! { static REST: Timer = Timer::default(); static AT: RefCell<Option<String>> = const { RefCell::new(None) }; }
        let from = from.filter(|_| a.look() == crate::Look::Stream);
        let get = |a: &App| if let Some(p) = AT.with_borrow(|p| p.clone()) && let Some(i) = a.images.get(vec![p], (1060, 600)) { a.win().set_hero_picture(i); };
        // The same one still: it may be here by now.
        if AT.with_borrow(|p| *p == from) { return if !REST.with(|t| t.running()) { get(a) }; }
        AT.set(from.clone());
        a.win().set_hero_picture(Default::default());
        if from.is_some() { REST.with(|t| t.start(slint::TimerMode::SingleShot, Duration::from_millis(250), move || if let Some(a) = crate::ui::app() { get(&a); })); } else { REST.with(|t| t.stop()); }
    }

    pub fn select(&self, a: &Rc<App>, i: i32) {
        let n = self.channels.borrow().len() as i32;
        if n == 0 { return; }
        let w = a.win();
        let i = i.clamp(0, n - 1);
        w.set_guide_current(i);
        w.invoke_show_guide(i);
        self.hero(a);
        if a.settings().on("autoplayOnScroll") && a.look() != crate::Look::Retro && !w.get_tiled() && w.get_page() == crate::Page::Live && !w.get_full() {
            // Once the highlight rests.
            thread_local! { static REST: Timer = Timer::default(); }
            REST.with(|t| t.start(slint::TimerMode::SingleShot, Duration::from_millis(600), || if let Some(a) = crate::ui::app() {
                let w = a.win();
                if w.get_page() != crate::Page::Live || w.get_cross() || w.get_full() || w.get_dialog() || w.get_menu() { return; }
                if let Some(c) = a.live.at(w.get_guide_current()) && a.play.aimed() != Some(c.id) { a.play.preview(&a, c); }
            }));
        }
    }
    /// Enter, or a click, on row `i`: the channel, or the programme the highlight is on.
    pub fn enter(&self, a: &Rc<App>, i: i32, minute: Option<i64>) {
        let Some(c) = self.at(i) else { return };
        if self.carrying() { return self.put_down(a, i); }
        let (now, at) = (now_ms(), minute.map(|m| m * MINUTE + MINUTE / 2));
        let p = at.and_then(|t| self.programme(c.id, t));
        match p {
            Some(p) if p.stop <= now && p.id != 0 && c.archive_days.is_some_and(|d| a.settings().catch_up_on && now - p.start < d * 86_400_000) => a.play.catch_up(a, c, p, 0),
            Some(p) if p.start > now || p.stop <= now => self.about(a, &c, &p),
            _ => { let s = a.settings(); a.play.live(a, c, a.look() == crate::Look::Retro || a.win().get_tiled() || s.on("okFullScreen") || s.on("autoplayOnScroll")) }
        }
    }
    pub fn about(&self, a: &Rc<App>, c: &ChannelItem, p: &ProgrammeRow) {
        let s = a.settings();
        a.ask(&p.title, vec![info(format!("{}, {}, {}", c.name, day(p.start), times(p, &s))), info(p.desc.clone().unwrap_or("The guide says nothing more about it.".into())), button("Close", "", "", |a| a.close_dialog())]);
    }

    /// The channels that have catch-up here: what can still be watched.
    pub fn aired(&self, a: &Rc<App>, c: ChannelItem) {
        let days = c.archive_days.unwrap_or(0);
        a.job(move |e| { let now = now_ms(); let l = programmes::window(&e.db, &[c.id], now - days * 86_400_000, now)?.remove(&c.id).unwrap_or_default(); Ok::<_, imd_core::Error>((c, l)) }, |a, r| {
            let (c, l) = match r { Ok(x) => x, Err(e) => return a.say(e.to_string()) };
            let s = a.settings();
            let rows: Vec<Row> = l.into_iter().rev().filter(|p| p.start <= now_ms()).map(|p| {
                let (c, note) = (c.clone(), format!("{}, {}", day(p.start), times(&p, &s)));
                button(p.title.clone(), note, "", move |a| {
                    a.close_dialogs();
                    if !a.rec.on(a) || p.stop > now_ms() { return a.play.catch_up(a, c.clone(), p.clone(), 0); }
                    let (play, keep) = ((c.clone(), p.clone()), (c.clone(), p.clone()));
                    a.open_menu(&p.title, (300.0, 200.0), vec![item("Play", false, move |a| a.play.catch_up(a, play.0.clone(), play.1.clone(), 0)), item("Record", false, move |a| a.rec.past(a, &keep.0, &keep.1))]);
                })
            }).collect();
            if rows.is_empty() { a.say("The guide has no past programmes for this channel") } else { a.ask(&format!("Catch-Up on {}", c.name), rows); }
        });
    }

    // --- Menus ---

    pub fn channel_menu(&self, a: &Rc<App>, i: i32, minute: Option<i64>, at: (f32, f32)) {
        let Some(c) = self.at(i) else { return };
        if self.carrying() { return self.put_back(a); }
        self.select(a, i);
        let p = minute.and_then(|m| self.programme(c.id, m * MINUTE + MINUTE / 2));
        self.menu_of(a, c, p, at);
    }
    /// What can be done to a channel, wherever it is shown; `p`: the programme it was opened on.
    pub fn menu_of(&self, a: &Rc<App>, c: ChannelItem, p: Option<ProgrammeRow>, at: (f32, f32)) { self.menu_with(a, c, p, vec![], at) }
    /// `l`: what comes first.
    pub fn menu_with(&self, a: &Rc<App>, c: ChannelItem, p: Option<ProgrammeRow>, mut l: Vec<(String, bool, Do)>, at: (f32, f32)) {
        let (s, id) = (a.settings(), c.id);
        let fav = self.favourites.borrow().contains(&id);
        let entry = self.entry.borrow().clone().filter(|_| a.win().get_page() == crate::Page::Live);
        // The guide is on screen: rows can be picked up in it.
        let grid = entry.is_some() && !a.win().get_tiled() && (!a.win().get_full() || a.win().get_guide_over());
        { let c = c.clone(); l.push(item("Watch full screen", false, move |a| a.play.live(a, c.clone(), true))); }
        if let Some(p) = p {
            l.extend(a.rec.programme_items(a, &c, &p, at));
            if p.stop <= now_ms() && c.archive_days.is_some() && s.catch_up_on && a.rec.on(a) { let (c, p) = (c.clone(), p.clone()); l.push(item(&format!("Record {}", p.title.clone()), false, move |a| a.rec.past(a, &c, &p))); }
            let c = c.clone(); l.push(item("About this programme", false, move |a| a.live.about(a, &c, &p)));
        }
        { let p = c.provider_id; l.push(item(if fav { "Remove from Favourites" } else { "Add to Favourites" }, false, move |a| a.alter(move |e| lists::set_favourite(&e.db, p, Kind::Live, id, !fav)))); }
        { let c = c.clone(); l.push(item("Add to Category", false, move |a| a.live.groups(a, &c))); }
        match entry.as_ref().map(|e| e.sel) {
            Some(Selection::Category(_)) => { let c = c.clone(); l.push(item("Move to Another Category", false, move |a| a.live.move_page(a, &c))); }
            Some(Selection::Group(g)) => l.push(item(&format!("Remove from {}", entry.as_ref().map_or("", |e| &e.title)), false, move |a| a.alter(move |e| edit::remove_from_group(&e.db, g, id)))),
            Some(Selection::Recent) => l.push(item("Remove from Recently Watched", false, move |a| a.alter(move |e| lists::remove_recent(&e.db, id)))),
            _ => {}
        }
        if a.rec.on(a) { let c = c.clone(); l.push(item("Recording", false, move |a| a.rec.channel_menu(a, c.clone(), at))); }
        if c.archive_days.is_some() && s.catch_up_on {
            { let c = c.clone(); l.push(item("Watch from the Start", false, move |a| { let c = c.clone(); a.job(move |e| e.on_now(id, now_ms()), move |a, r| match r {
                Err(e) => a.say(e.to_string()), Ok(None) => a.say("No guide for this channel"), Ok(Some(p)) => a.play.catch_up(a, c, p, 0) }); })); }
            let c = c.clone(); l.push(item("Catch-Up", false, move |a| a.live.aired(a, c.clone())));
        }
        if s.on("externalPlayer") && !c.drm { let c = c.clone(); l.push(item("External Player", false, move |a| crate::outside::channel(a, c.clone()))); }
        { let c = c.clone(); l.push(item("Guide Options", false, move |a| a.live.guide_page(a, c.clone()))); }
        if grid || c.merge_head { let c = c.clone(); l.push(item("Merge Options", false, move |a| a.live.merge_page(a, &c, grid))); }
        { let c = c.clone(); l.push(item("Change Logo", false, move |a| a.live.logo_page(a, &c))); }
        if !s.number_per_category { let c = c.clone(); l.push(item("Change Channel Number", false, move |a| a.prompt("Change Channel Number", "New number", &c.number.map_or(String::new(), |n| n.to_string()), move |a, t| a.live.renumber(a, id, &t)))); }
        if s.parental_on {
            let was = c.own_lock;
            l.push(item(if was { "Disable Parental Lock" } else { "Enable Parental Lock" }, false, move |a| a.play.pin(a, "settings", i64::MAX, move |a| a.alter(move |e| edit::set_channel_lock(&e.db, id, !was)))));
        }
        if let Some(e) = entry.filter(|e| grid && matches!(e.sel, Selection::Favourites | Selection::Group(_) | Selection::Category(_))) { let c = c.clone(); l.push(item("Move", false, move |a| a.live.pick_up(a, &c, e.clone()))); }
        { let c = c.clone(); l.push(item("Rename", false, move |a| { let id = c.id; a.prompt("Rename Channel", &c.raw_name, &c.name, move |a, t| a.alter(move |e| edit::rename_channel(&e.db, id, Some(&t)))) })); }
        l.push(item("Hide", false, move |a| { a.alter(move |e| edit::hide_channels(&e.db, &[id], true)); a.say("Hidden. Settings › Channels & Categories › Channels › Manage Channels brings it back"); }));
        if s.on("simpleMode") { l.retain(|x| ["Watch full screen", "Remove from Favourites", "Add to Favourites", "Watch from the Start", "Catch-Up"].contains(&x.0.as_str())); }
        a.open_menu(&c.name, at, l);
    }

    fn renumber(&self, a: &Rc<App>, id: i64, t: &str) {
        let Some(n) = t.parse::<i64>().ok().filter(|n| (1..=99_999).contains(n)) else { return a.say("Enter a number from 1 to 99999") };
        a.job(move |e| edit::number_holder(&e.db, id, n), move |a, r| match r {
            Err(e) => a.say(e.to_string()),
            Ok(None) => a.alter(move |e| edit::change_number(&e.db, id, n)),
            Ok(Some((_, name, to))) => a.confirm("Change Channel Number", &format!("Channel {n} is assigned to {name}. If you press Confirm, {name} will move to {to}."), "Confirm", move |a| a.alter(move |e| edit::change_number(&e.db, id, n))),
        });
    }
    /// Its playlist's other categories.
    fn move_page(&self, a: &Rc<App>, c: &ChannelItem) {
        let (id, p, now) = (c.id, c.provider_id, c.category_id);
        let all: Vec<(i64, String)> = self.entries.borrow().iter().flatten().filter(|e| e.provider == p).filter_map(|e| match e.sel { Selection::Category(k) if Some(k) != now => Some((k, e.title.clone())), _ => None }).collect();
        let title = format!("Move {} to", c.name);
        a.job(move |e| e.channel(id), move |a, r| {
            let to = |k: Option<i64>| move |a: &Rc<App>| { a.close_dialog(); a.alter(move |e| edit::move_to_category(&e.db, id, k)); };
            let mut rows = vec![];
            if r.ok().flatten().is_some_and(|c| c.moved_from.is_some()) { rows.push(button("Put Back in Its Own Category", "", "", to(None))); }
            rows.extend(all.into_iter().map(|(k, n)| button(n, "", "", to(Some(k)))));
            if rows.is_empty() { a.say("This playlist has no other category") } else { a.ask(&title, rows); }
        });
    }
    fn merge_page(&self, a: &Rc<App>, c: &ChannelItem, grid: bool) {
        let (c, id) = (c.clone(), c.id);
        a.job(move |e| merge::sources(&e.db, id).map(|l| l.into_iter().filter(|x| x.id != id).map(|x| (x.id, x.custom_name.unwrap_or(x.name), true)).collect::<Vec<_>>()), move |a, r| {
            let l = match r { Ok(l) => l, Err(e) => return a.say(e.to_string()) };
            let mut rows = vec![];
            if grid && !c.merge_head { let c = c.clone(); rows.push(button("Merge Channel", "Pick the channel it is merged into", "", move |a| { a.close_dialog(); a.live.lift(a, &c, true); })); }
            if !l.is_empty() { let name = c.name.clone(); rows.push(button(format!("View Merged Channels ({})", l.len()), "", "›", move |a| { a.ask(&format!("Merged into {name}"), merged_rows(id, l.clone())); })); }
            if c.merge_head { rows.push(button("Unmerge All", "", "", move |a| { a.close_dialog(); a.alter(move |e| merge::unmerge(&e.db, id)); })); }
            a.ask(&format!("Merge Options · {}", c.name), rows);
        });
    }
    fn logo_page(&self, a: &Rc<App>, c: &ChannelItem) {
        let id = c.id;
        let set = move |a: &Rc<App>, work: Box<dyn FnOnce(&crate::engine::Engine) -> imd_core::Result<()> + Send>| { a.close_dialogs(); a.alter(work); };
        let rows = move |found: Option<Vec<String>>| {
            let mut l = vec![header("Open-Source Logos")];
            match found {
                None => l.push(info("Looking…")),
                Some(f) if f.is_empty() => l.push(info("None found")),
                Some(f) => l.extend(f.into_iter().map(|u| button(u.rsplit('/').next().unwrap_or("").to_string(), "", "", { let u = u.clone(); move |a: &Rc<App>| { let u = u.clone(); set(a, Box::new(move |e| e.logos.set_custom_url(&e.db, id, &u))) } }).pictured(u))),
            }
            l.push(header("On This Computer"));
            l.push(button("Browse Files…", "", "", move |a| crate::settings::pick_file(a, "Picture", &["png", "jpg", "jpeg", "webp"], move |a, f| {
                // Read before it is kept: a file that isn't a picture would leave the channel without one.
                a.job(move |e| if image::ImageReader::open(&f).ok().and_then(|r| r.with_guessed_format().ok()).is_some_and(|r| r.into_dimensions().is_ok()) { e.logos.set_custom_file(&e.db, id, &f) } else { Err(imd_core::Error::data("That isn't a PNG, JPG or WEBP image")) },
                    |a, r| { match r { Ok(()) => a.close_dialogs(), Err(e) => a.say(e.to_string()) } a.data_changed(); });
            })));
            l.push(button("Use Automatic Logo", "", "", move |a| set(a, Box::new(move |e| e.logos.clear_custom(&e.db, id)))));
            l
        };
        let asked = a.ask(&format!("Logo for {}", c.name), rows(None));
        a.job(move |e| e.logos.candidates(&e.db, id, e.settings().logo_countries.as_deref()), move |a, r| { a.tell_in(asked, rows(Some(r.unwrap_or_default()))); });
    }

    // --- A channel picked up ---

    pub fn carrying(&self) -> bool { self.carried.borrow().is_some() }
    /// Moving is for a list sorted by hand: another one is asked about first.
    fn pick_up(&self, a: &Rc<App>, c: &ChannelItem, en: Entry) {
        let c = c.clone();
        a.job(move |x| Ok::<_, imd_core::Error>((lists::sort_of(&x.db, en.provider, en.sel, &x.settings())?, en)), move |a, r| match r {
            Err(e) => a.say(e.to_string()),
            Ok((SortBy::Manual, _)) => a.live.lift(a, &c, false),
            Ok((_, en)) => a.confirm("Sort manually?", "Moving a channel sets this category's sorting to Manual. It starts from the order shown now.", "Confirm", move |a| {
                let (en, c) = (en.clone(), c.clone());
                a.job(move |x| sort_as(x, en, SortBy::Manual), move |a, r| { if let Err(e) = r { return a.say(e.to_string()); } a.live.lift(a, &c, false); });
            }),
        });
    }
    fn lift(&self, a: &Rc<App>, c: &ChannelItem, merge: bool) {
        let Some(from) = self.row_of(c.id) else { return };
        *self.carried.borrow_mut() = Some(Carried { channel: c.clone(), from: from as usize, merge });
        let w = a.win();
        w.set_zone(crate::Zone::Main);
        w.set_guide_current(from);
        w.set_guide_carried(from);
        w.set_hint(tr(&if merge { format!("↑ ↓ to pick a channel  ·  Enter or a click merges {} into it  ·  Esc to cancel", c.name) } else { "↑ ↓ to move  ·  → for the top  ·  Enter to drop, or click its new place  ·  Esc to cancel".into() }).into());
    }
    pub fn let_go(&self, a: &Rc<App>) { if self.carried.borrow_mut().take().is_some() { a.win().set_hint("".into()); a.win().set_guide_carried(-1); } }
    /// The keys while one is carried; `to`: where the list's highlight would go.
    pub fn carry(&self, a: &Rc<App>, g: crate::keys::Go, to: impl Fn(i32, i32) -> Option<i32>) {
        use crate::keys::Go;
        let at = a.win().get_guide_current();
        match g {
            Go::Enter | Go::Other(' ') => self.put_down(a, at),
            Go::Back => self.put_back(a),
            _ => if let Some(i) = if g == Go::Right { Some(0) } else { to(at, self.channels.borrow().len() as i32) } {
                if self.carried.borrow().as_ref().is_some_and(|c| !c.merge) { self.reorder(a, at, i); }
                self.select(a, i);
            }
        }
    }
    fn reorder(&self, a: &Rc<App>, from: i32, to: i32) {
        if from == to { return; }
        { let mut l = self.channels.borrow_mut(); let l = Rc::make_mut(&mut l); let c = l.remove(from as usize); l.insert(to as usize, c); }
        { let l = self.channels.borrow(); let mut r = self.rows.borrow_mut(); for i in from.min(to)..=from.max(to) { r.insert(l[i as usize].id, i as usize); } }
        for i in from.min(to)..=from.max(to) { self.model.notify.row_changed(i as usize); }
        a.win().set_guide_carried(to);
        self.mark_playing(a);
    }
    fn put_back(&self, a: &Rc<App>) {
        if let Some((id, from)) = self.carried.borrow().as_ref().filter(|c| !c.merge).map(|c| (c.channel.id, c.from as i32)) && let Some(now) = self.row_of(id) { self.reorder(a, now, from); self.select(a, from); }
        self.let_go(a);
    }
    /// Dropped on row `i`: there, or into its channel.
    fn put_down(&self, a: &Rc<App>, i: i32) {
        let Some(Carried { channel: c, from, merge }) = self.carried.borrow_mut().take() else { return };
        a.win().set_hint("".into());
        a.win().set_guide_carried(-1);
        let id = c.id;
        if merge {
            if let Some(into) = self.at(i).filter(|x| x.id != id) { a.alter(move |e| merge::merge(&e.db, id, into.id)); a.say(format!("{} is merged into {}", c.name, into.name)); }
            return;
        }
        if let Some(now) = self.row_of(id) { self.reorder(a, now, i); }
        a.win().set_guide_carried(-1);
        self.select(a, i);
        let by = i as i64 - from as i64;
        if by != 0 && let Some(e) = self.entry.borrow().clone() { a.alter(move |x| edit::move_in(&x.db, e.provider, e.sel, id, by, &x.settings())); }
    }

    pub fn groups(&self, a: &Rc<App>, c: &ChannelItem) {
        let (id, title) = (c.id, format!("Add {} to", c.name));
        a.job(move |e| { let s = e.settings(); let active = e.providers.active()?.unwrap_or(0); Ok::<_, imd_core::Error>((lists::groups(&e.db, active, &s)?, lists::groups_of(&e.db, id)?, active)) }, move |a, r| {
            let (all, has, active) = match r { Ok(x) => x, Err(e) => return a.say(e.to_string()) };
            let mut rows: Vec<Row> = all.into_iter().map(|g| { let on = has.contains(&g.id); crate::ui::switch(g.name, "", on, move |a, on| {
                a.alter(move |e| if on { edit::add_to_group(&e.db, g.id, id) } else { edit::remove_from_group(&e.db, g.id, id) });
                a.close_dialog();
            }) }).collect();
            rows.push(button("New Category", "", "", move |a| { a.close_dialog(); a.prompt("New Category", "Category Name", "", move |a, t| if !t.is_empty() { a.alter(move |e| { let g = edit::create_group(&e.db, active, &t)?; edit::add_to_group(&e.db, g, id) }) }) }));
            a.ask(&title, rows);
        });
    }
    /// Which guide a channel shows, and its clock.
    fn guide_page(&self, a: &Rc<App>, c: ChannelItem) {
        let id = c.id;
        a.job(move |e| { let (link, row) = (matcher::link_of(&e.db, id)?, e.channel(id)?); Ok::<_, imd_core::Error>((link, row.as_ref().and_then(|c| c.epg_offset_minutes), row.as_ref().map_or(String::new(), name_guide_key))) }, move |a, r| {
            let (link, offset, key) = match r { Ok(x) => x, Err(e) => return a.say(e.to_string()) };
            let steps: Vec<Option<i64>> = std::iter::once(None).chain(status::offset_steps().map(Some)).collect();
            let names = steps.iter().map(|o| o.map_or("As the guide".into(), status::format_offset)).collect();
            let at = steps.iter().position(|o| *o == offset).unwrap_or(0);
            let now = match &link { None => "No guide".into(), Some(l) if l.source_id == 0 => "No guide, by choice".into(), Some(l) => format!("{}{}", l.xmltv_id, if l.manual { format!(", {}", tr("picked by hand")) } else { String::new() }) };
            let named = a.settings().words("nameGuideChannels").contains(&key);
            a.ask(&format!("Guide Options · {}", c.name), vec![
                info(now),
                button("Use Guide From…", "Another channel, or one of your guides", "", move |a| { a.close_dialog(); let c = c.clone(); a.prompt("Find a guide", "Channel name", &c.name.clone(), move |a, t| a.live.pick_guide(a, id, t)); }),
                button("Pick by itself", "The best match by name", "", move |a| { a.close_dialog(); a.alter(move |e| matcher::use_automatic(&e.db, id, &e.settings()).map(|_| ())); }),
                button("No guide", "", "", move |a| { a.close_dialog(); a.alter(move |e| matcher::remove_guide(&e.db, id)); }),
                choice("Guide Time Offset", "Moves this channel's programmes", names, at, move |a, i| { let o = steps[i]; a.close_dialogs(); a.alter(move |e| edit::set_epg_offset(&e.db, id, o)); }),
                crate::ui::switch("Use Channel Name as Guide", "For events named after what is on", named, move |a, on| {
                    a.close_dialog();
                    a.change(|s| { let mut l = s.words("nameGuideChannels"); l.retain(|k| *k != key); if on { l.push(key.clone()); } s.set("nameGuideChannels", l); });
                }),
            ]);
        });
    }
    fn pick_guide(&self, a: &Rc<App>, id: i64, query: String) {
        a.job(move |e| matcher::Donors::load(&e.db, id)?.choices(&e.db, &query), move |a, r| {
            let l = match r { Ok(l) => l, Err(e) => return a.say(e.to_string()) };
            if l.is_empty() { return a.say("No guide with a name like that"); }
            a.ask("Pick a guide", l.into_iter().map(|g| {
                let (name, note, act): (String, String, Do) = match g {
                    matcher::GuideChoice::Source { channel: c, on_now, loaded } => {
                        let note = on_now.map_or(c.source.clone(), |n| format!("{}: {n}", c.source));
                        (c.name, note, Rc::new(move |a: &Rc<App>| {
                            let (s, x) = (c.source_id, c.xmltv_id.clone());
                            a.alter(move |e| matcher::link(&e.db, id, s, &x));
                            if !loaded { a.say("Its programmes come with the next guide update"); }
                        }))
                    }
                    matcher::GuideChoice::Channel { id: d, name, category, on_now } => (name, on_now.or(category).unwrap_or_default(), Rc::new(move |a: &Rc<App>| a.alter(move |e| matcher::use_guide_from(&e.db, id, d)))),
                };
                button(name, note, "", move |a| { a.close_dialogs(); act(a); })
            }).collect());
        });
    }

    pub fn rail_menu(&self, a: &Rc<App>, i: i32, at: (f32, f32)) {
        let Some(e) = self.entries.borrow().get(i as usize).cloned().flatten() else { return };
        let s = a.settings();
        if s.on("simpleMode") { return; }
        let mut l = vec![];
        let sort = |l: &mut Vec<_>| {
            let e = e.clone();
            l.push(item("Sort by…", false, move |a| {
                let e = e.clone();
                a.job(move |x| Ok::<_, imd_core::Error>((lists::sort_of(&x.db, e.provider, e.sel, &x.settings())?, e)), |a, r| { if let Ok((by, e)) = r {
                    let all = [(SortBy::Playlist, "Playlist's order"), (SortBy::Az, "A to Z"), (SortBy::Number, "Channel number"), (SortBy::Manual, "By hand")];
                    a.ask("Sort by", all.map(|(b, t)| { let e = e.clone(); button(t, "", if b == by { "✓" } else { "" }, move |a| { a.close_dialog(); let e = e.clone(); a.alter(move |x| sort_as(x, e, b)); }) }).to_vec());
                } });
            }));
        };
        match e.sel {
            Selection::Category(id) => {
                sort(&mut l);
                for (t, by) in [("Move up", -1), ("Move down", 1)] { l.push(item(t, false, move |a| a.alter(move |x| edit::move_category(&x.db, id, by, true)))); }
                l.extend(category_items(id, &e.title, e.locked, s.parental_on));
                if a.base() == crate::Page::Home { let p = e.provider; l.push(item("Sport On Now on Home…", false, move |a| a.job(move |x| imd_core::home::has_sport(&x.db, p, id, &x.settings()), move |a, r| { if let Ok(on) = r {
                    a.ask("Sport On Now on Home", vec![crate::ui::switch("Look for sport in this category", "With none picked, the categories named like “Sport”", on, move |a, _| { a.close_dialog(); a.alter(move |x| { let l = imd_core::home::toggle_sport(&x.db, p, id, &x.settings())?; x.change(|s| s.set("homeSportCats", l)) }); })]);
                } }))); }
            }
            Selection::Group(id) => {
                sort(&mut l);
                let p = e.provider;
                for (t, by) in [("Move up", -1), ("Move down", 1)] { l.push(item(t, false, move |a| a.alter(move |x| edit::move_group(&x.db, p, id, by, &x.settings())))); }
                for (t, at) in [("Keep at the top", GroupPlacement::Top), ("Keep with the others", GroupPlacement::Normal), ("Keep at the bottom", GroupPlacement::Bottom)] { l.push(item(t, false, move |a| a.alter(move |x| edit::place_group(&x.db, id, at)))); }
                { let t = e.title.clone(); l.push(item("Rename…", false, move |a| a.prompt("Category name", "Name", &t, move |a, t| if !t.is_empty() { a.alter(move |x| edit::rename_group(&x.db, id, &t)) }))); }
                { let t = e.title.clone(); l.push(item("Delete…", false, move |a| a.confirm(&format!("Delete {t}?"), "Its channels stay in the playlist.", "Delete", move |a| a.alter(move |x| edit::delete_group(&x.db, id))))); }
            }
            Selection::Favourites => sort(&mut l),
            Selection::Recent => l.push(item("Clear watch history…", false, |a| a.confirm("Clear watch history?", "Recently watched channels, and where every film and episode was left.", "Clear", |a| a.alter(|x| x.clear_history())))),
            _ => {}
        }
        l.push(item("New category…", false, |a| a.prompt("New category", "Name", "", |a, t| if !t.is_empty() { a.alter(move |x| { let p = x.providers.active()?.unwrap_or(0); edit::create_group(&x.db, p, &t).map(|_| ()) }); a.say("Add channels to it from their menu") })));
        a.open_menu(&e.title, at, l);
    }

    /// `c` was found by number or search: its category opens when it isn't in the open list, so up and down go on from it.
    pub fn find(&self, a: &Rc<App>, c: &ChannelItem) {
        if let Some(i) = self.row_of(c.id) { if a.win().get_full() { self.select(a, i); } return; }
        let i = self.entries.borrow().iter().position(|e| e.as_ref().is_some_and(|e| e.provider == c.provider_id && Some(e.sel) == c.category_id.map(Selection::Category)));
        if let Some(i) = i { self.open(a, i as i32); }
    }
    /// The channel `by` rows on from the one playing, in the open list.
    pub fn beside(&self, a: &Rc<App>, by: i32) -> Option<ChannelItem> {
        let n = self.channels.borrow().len() as i32;
        if n == 0 { return None; }
        let at = a.play.aimed().and_then(|id| self.row_of(id)).map_or(a.win().get_guide_current(), |i| (i + by).rem_euclid(n));
        self.select(a, at);
        self.at(at)
    }
    /// A number typed: its channel plays.
    pub fn number(&self, a: &Rc<App>, n: i64) {
        // As the list shows them first: "Number each category from 1" gives other numbers than the playlist's.
        if let Some(i) = self.channels.borrow().iter().position(|c| c.number == Some(n)) { self.select(a, i as i32); let c = self.at(i as i32); if let Some(c) = c { a.play.live(a, c, false); } return; }
        a.job(move |e| lists::channels_by_number(&e.db, e.providers.active()?.unwrap_or(0), n, &e.settings()), move |a, r| match r.ok().and_then(|l| l.into_iter().next()) {
            Some(c) => a.play.live(a, c, false),
            None => a.say(format!("No channel {n}")),
        });
    }
}

/// Rename, hide and lock, the same for every kind of category.
pub fn category_items(id: i64, title: &str, locked: bool, parental: bool) -> Vec<(String, bool, Do)> {
    let t = title.to_string();
    let mut l = vec![item("Rename…", false, move |a| a.prompt("Category name", "The playlist's name", &t, move |a, t| a.alter(move |x| edit::rename_category(&x.db, id, &t)))),
        item("Hide this category", false, move |a| { a.alter(move |x| edit::hide_category(&x.db, id, true)); a.say("Hidden. Settings › Channels & Categories › Categories brings it back"); })];
    if parental { l.push(item(if locked { "Unlock category" } else { "Lock category" }, false, move |a| a.play.pin(a, "settings", i64::MAX, move |a| a.alter(move |x| edit::lock_category(&x.db, id, !locked))))); }
    l
}

/// A channel's name among those that use it as their guide.
fn name_guide_key(c: &imd_core::db::rows::ChannelRow) -> String { format!("{}:{}", c.provider_id, c.remote_id) }
fn sort_as(x: &crate::engine::Engine, e: Entry, by: SortBy) -> imd_core::Result<()> { let mut s = x.settings(); edit::set_sort(&x.db, e.provider, e.sel, by, &mut s)?; x.change(|n| n.favourites_sort_by = s.favourites_sort_by) }
/// The channels merged into `head`, each with a switch; one switched off stays listed until this is closed.
fn merged_rows(head: i64, l: Vec<(i64, String, bool)>) -> Vec<Row> {
    l.iter().enumerate().map(|(i, (id, name, on))| { let (id, l) = (*id, l.clone()); crate::ui::switch(name.clone(), "", *on, move |a, on| {
        a.alter(move |e| if on { merge::merge(&e.db, id, head) } else { merge::unmerge_one(&e.db, id) });
        let mut l = l.clone(); l[i].2 = on;
        a.dialog_rows(merged_rows(head, l), Some(i as i32));
    }) }).collect()
}
fn key(e: &Entry) -> String { format!("{} {}", e.provider, e.sel.key()) }
/// "55m · Started at 02:50".
pub fn headline(p: &ProgrammeRow, now: i64, s: &imd_core::settings::Settings) -> String {
    if p.id == 0 { return String::new(); }
    let m = (p.stop - p.start) / MINUTE;
    let long = if m >= 60 { format!("{}h {}m", m / 60, m % 60) } else { format!("{m}m") };
    let (when, on) = (if p.start > now { "Starts" } else if p.stop <= now { "Aired" } else { "Started" }, day(p.start));
    tr(&format!("{long} · {when} at {}{}", clock(p.start, s), if p.stop <= now && on != day(now) { format!(" · {on}") } else { String::new() }))
}
/// What is known of the picture, as 1.5 words it.
pub fn badges(height: i64, fps: f64) -> Vec<String> {
    if height == 0 { return vec![]; }
    let size = match height { ..720 => "SD", 720 => "HD", 721..=1440 => "FULL HD", _ => "4K" };
    std::iter::once(size.into()).chain((fps > 1.0).then(|| format!("{fps:.0} FPS"))).collect()
}

pub fn times(p: &ProgrammeRow, s: &imd_core::settings::Settings) -> String { format!("{} – {}", clock(p.start, s), clock(p.stop, s)) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn the_headline_says_when() {
        let s = imd_core::settings::Settings::default();
        let p = |from: i64, to: i64| ProgrammeRow { id: 1, start: from * MINUTE, stop: to * MINUTE, ..Default::default() };
        let now = now_ms() / MINUTE;
        let t = |m: i64| clock(m * MINUTE, &s);
        assert_eq!(headline(&p(now - 5, now + 50), now * MINUTE, &s), format!("55m · Started at {}", t(now - 5)));
        assert_eq!(headline(&p(now + 5, now + 145), now * MINUTE, &s), format!("2h 20m · Starts at {}", t(now + 5)));
        // The last hour of a day is aired the day before.
        let on = Some(day(now * MINUTE)).filter(|d| *d != day((now + 60) * MINUTE)).map_or(String::new(), |d| format!(" · {d}"));
        assert_eq!(headline(&p(now, now + 60), (now + 60) * MINUTE, &s), format!("1h 0m · Aired at {}{on}", t(now)));
        let old = p(now - 3 * 1440, now - 3 * 1440 + 30);
        assert_eq!(headline(&old, now * MINUTE, &s), format!("30m · Aired at {} · {}", t(now), day(old.start)));
        assert_eq!(headline(&ProgrammeRow { id: 0, ..p(now, now + 60) }, now * MINUTE, &s), "", "made from the channel's name");
    }
    #[test] fn badges_are_worded_as_on_the_tv() {
        assert_eq!(badges(1080, 50.0), ["FULL HD", "50 FPS"]);
        assert_eq!(badges(720, 24.97), ["HD", "25 FPS"]);
        assert_eq!((badges(576, 0.0), badges(2160, 1.0), badges(0, 25.0)), (vec!["SD".to_string()], vec!["4K".to_string()], vec![]));
    }
}
