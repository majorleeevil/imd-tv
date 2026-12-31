//! Films and series: the poster lists and a title's own page.
use crate::{Poster, PosterRow, RailRow, Zone, engine::next_episode, live::{category_items, put, rail_rows}, play::episode_name, ui::{App, Form, Row, button, header, info, item}};
use imd_core::{db::rows::ProgressRow, lists::{self, Selection, VodItem}, model::*};
use slint::{Model, ModelNotify, ModelRc, ModelTracker, VecModel};
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}, rc::Rc, sync::Arc};

/// Poster pictures are asked for at this size.
const POSTER: (u32, u32) = (300, 450);

#[derive(Clone, Debug, PartialEq)]
pub struct Entry { provider: i64, sel: Selection, title: String, locked: bool }

/// The title whose page is open.
struct Open { item: VodItem, facts: String, about: String, episodes: Arc<Vec<Episode>>, progress: HashMap<String, ProgressRow>, trouble: String, loading: bool }

#[derive(Default)]
pub struct Vod {
    kind: Cell<Kind>,
    entries: RefCell<Vec<Option<Entry>>>,
    /// The entry open for films and for series.
    entry: RefCell<HashMap<&'static str, Entry>>,
    items: RefCell<Vec<VodItem>>,
    favourites: RefCell<HashSet<i64>>,
    /// How far in, by title: films, and series by the episode last seen.
    done: RefCell<HashMap<(Kind, i64), f32>>,
    columns: Cell<usize>,
    asked: Cell<u64>,
    model: Rc<Posters>,
    rail: Rc<VecModel<RailRow>>,
    open: RefCell<Option<Open>>,
    pub form: Form,
}

#[derive(Default)]
struct Posters { notify: ModelNotify }
impl Model for Posters {
    type Data = PosterRow;
    fn row_count(&self) -> usize { crate::ui::app().map_or(0, |a| a.vod.items.borrow().len().div_ceil(a.vod.columns.get().max(1))) }
    fn row_data(&self, r: usize) -> Option<PosterRow> {
        let a = crate::ui::app()?;
        let v = &a.vod;
        let (n, items) = (v.columns.get().max(1), v.items.borrow());
        let l: Vec<Poster> = items.get(r * n..items.len().min((r + 1) * n))?.iter().map(|i| {
            let picture = a.images.get(i.poster.iter().filter(|p| !p.is_empty()).cloned().collect(), POSTER);
            Poster {
                title: i.name.as_str().into(), note: note(i).into(), has_picture: picture.is_some(), picture: picture.unwrap_or_default(),
                done: v.done.borrow().get(&(v.kind.get(), i.id)).copied().unwrap_or(0.0), favourite: v.favourites.borrow().contains(&i.id),
            }
        }).collect();
        Some(PosterRow { items: ModelRc::from(Rc::new(VecModel::from(l))) })
    }
    fn model_tracker(&self) -> &dyn ModelTracker { &self.notify }
    fn as_any(&self) -> &dyn std::any::Any { self }
}

fn note(i: &VodItem) -> String {
    let rating = i.rating.filter(|r| *r > 0.0).map(|r| format!("★ {r:.1}"));
    [i.year.map(|y| y.to_string()), rating].into_iter().flatten().collect::<Vec<_>>().join("   ")
}
fn part(p: &ProgressRow) -> f32 { if p.completed { 1.0 } else if p.duration_ms > 0 { p.position_ms as f32 / p.duration_ms as f32 } else { 0.0 } }
fn length(s: i64) -> String { let m = s / 60; if m >= 60 { format!("{} h {} min", m / 60, m % 60) } else { format!("{m} min") } }
fn left(ms: i64) -> String { let s = ms / 1000; if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) } }

impl Vod {
    pub fn begin(&self, a: &Rc<App>) { a.win().set_posters(ModelRc::from(self.model.clone())); self.columns.set(1); }
    pub fn columns(&self, a: &Rc<App>, n: i32) {
        let n = n.max(1) as usize;
        if self.columns.replace(n) == n { return; }
        a.win().set_poster_columns(n as i32);
        self.model.notify.reset();
        a.win().invoke_show_poster(a.win().get_poster_current());
    }
    pub fn open(&self, a: &Rc<App>, k: Kind) {
        if self.kind.replace(k) != k { a.e.forget_source(); self.items.borrow_mut().clear(); self.model.notify.reset(); }
        self.close(a);
        a.win().set_rail_rows(ModelRc::from(self.rail.clone()));
        self.reload(a);
    }
    fn on_screen(&self, a: &Rc<App>) -> bool { matches!(a.win().get_page(), crate::Page::Movies | crate::Page::Series) }
    /// The category list, then the open category's titles.
    pub fn reload(&self, a: &Rc<App>) {
        if !self.on_screen(a) { return; }
        let (k, asked) = (self.kind.get(), self.asked.get() + 1);
        self.asked.set(asked);
        a.job(move |e| -> imd_core::Result<_> {
            let s = e.settings();
            // The playlist in use may have no films: then the first that does.
            let Some(active) = lists::vod_playlist(&e.db, e.providers.active()?, k)? else { return Ok(None) };
            let others = if s.rail_other_playlists { lists::other_playlists(&e.db, active, k, &s)? } else { vec![] };
            Ok(Some((active, lists::rail(&e.db, active, k, &s, e.country.as_deref())?, others)))
        }, move |a, r| {
            let v = &a.vod;
            if v.asked.get() != asked || !v.on_screen(a) { return; }
            let (mut rows, mut entries) = (vec![], vec![]);
            match r {
                Err(e) => return a.say(e.to_string()),
                Ok(None) => {}
                Ok(Some((active, own, others))) => {
                    let s = a.settings();
                    for (name, p, items) in std::iter::once((None, active, own)).chain(others.into_iter().map(|o| (Some(o.name), o.provider_id, o.items))) {
                        if let Some(n) = name { rows.push(RailRow { text: n.into(), header: true, ..Default::default() }); entries.push(None); }
                        rows.extend(rail_rows(&items, s.show_category_counts, s.parental_on));
                        entries.extend(items.into_iter().map(|i| Some(Entry { provider: p, sel: i.selection, title: i.title, locked: i.locked })));
                    }
                }
            }
            put(&v.rail, rows);
            let was = v.entry.borrow().get(k.name()).cloned();
            let at = was.and_then(|w| entries.iter().position(|e| e.as_ref().is_some_and(|e| e.provider == w.provider && e.sel == w.sel))).or_else(|| entries.iter().position(|e| e.as_ref().is_some_and(|e| matches!(e.sel, Selection::Category(_)))));
            *v.entries.borrow_mut() = entries;
            match at { Some(i) => v.pick(a, i as i32), None => v.listed(a, vec![], Default::default(), vec![], true) }
        });
    }
    /// Opens the category in row `i`.
    pub fn pick(&self, a: &Rc<App>, i: i32) {
        let Some(en) = self.entries.borrow().get(i as usize).cloned().flatten() else { return };
        a.win().set_rail_current(i);
        let k = self.kind.get();
        let new = self.entry.borrow_mut().insert(k.name(), en.clone()).is_none_or(|w| w.provider != en.provider || w.sel != en.sel) || self.items.borrow().is_empty();
        let asked = self.asked.get() + 1;
        self.asked.set(asked);
        a.job(move |e| {
            let s = e.settings();
            let l = if k == Kind::Movie { lists::movies(&e.db, en.provider, en.sel, &s)? } else { lists::series(&e.db, en.provider, en.sel, &s)? };
            Ok::<_, imd_core::Error>((l, lists::favourite_ids(&e.db, k)?, lists::progress(&e.db, en.provider)?))
        }, move |a, r| {
            if a.vod.asked.get() != asked { return; }
            match r { Ok((l, f, p)) => a.vod.listed(a, l, f, p, new), Err(e) => a.say(e.to_string()) }
        });
    }
    fn listed(&self, a: &Rc<App>, l: Vec<VodItem>, favourites: HashSet<i64>, progress: Vec<ProgressRow>, new: bool) {
        let w = a.win();
        let was = self.items.borrow().get(w.get_poster_current() as usize).map(|i| i.id);
        let at = if new { 0 } else { was.and_then(|id| l.iter().position(|i| i.id == id)).unwrap_or(0) };
        w.set_poster_empty(if !l.is_empty() { "" } else if self.kind.get() == Kind::Movie { "No films here" } else { "No series here" }.into());
        *self.items.borrow_mut() = l;
        *self.favourites.borrow_mut() = favourites;
        self.placed(progress);
        self.model.notify.reset();
        w.set_poster_current(at as i32);
        if new { w.invoke_posters_top(); }
        w.invoke_show_poster(at as i32);
    }
    fn placed(&self, progress: Vec<ProgressRow>) {
        let mut d = self.done.borrow_mut();
        d.clear();
        // Newest first: a series shows its last episode.
        for p in progress { d.entry((p.kind, p.item_id)).or_insert_with(|| part(&p)); }
    }
    pub fn arrived(&self, a: &Rc<App>) {
        if !self.on_screen(a) { return; }
        for r in 0..self.model.row_count() { self.model.notify.row_changed(r); }
        self.picture(a);
    }
    pub fn len(&self) -> i32 { self.items.borrow().len() as i32 }
    pub fn select(&self, a: &Rc<App>, i: i32) { let i = i.clamp(0, (self.len() - 1).max(0)); a.win().set_poster_current(i); a.win().invoke_show_poster(i); }

    // --- A title's page ---

    pub fn details(&self, a: &Rc<App>, i: i32) { let x = self.items.borrow().get(i as usize).cloned(); if let Some(x) = x { a.win().set_poster_current(i); self.show(a, x, self.kind.get()); } }
    pub fn show(&self, a: &Rc<App>, x: VodItem, k: Kind) {
        self.kind.set(k);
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
        let (id, provider) = (x.id, x.provider_id);
        *self.open.borrow_mut() = Some(Open { facts: note(&x), about: String::new(), episodes: Default::default(), progress: Default::default(), trouble: String::new(), loading: true, item: x });
        w.set_details(true);
        w.set_zone(Zone::Main);
        self.fill(a, true);
        a.job(move |e| -> imd_core::Result<_> {
            let progress = e.progress_of(provider, k, id)?;
            // What is known already first; the server may be slow or not say.
            let (mut about, mut facts, mut episodes, mut trouble) = (String::new(), vec![], vec![], String::new());
            if k == Kind::Movie {
                if let Some(m) = e.film(id)? {
                    let d = e.film_detail(&m).unwrap_or_else(|e| { log::info!("no film details: {e}"); None });
                    let (plot, genre, director, cast, secs) = d.map_or((m.plot, m.genre, m.director, m.cast, m.duration_secs), |d| (d.plot, d.genre, d.director, d.cast, d.duration_secs));
                    about = [plot, director.map(|d| format!("Director: {d}")), cast.map(|c| format!("Cast: {c}"))].into_iter().flatten().filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("\n");
                    facts = vec![secs.filter(|s| *s > 0).map(length), genre];
                }
            } else if let Some(s) = e.series(id)? {
                match e.series_detail(&s) {
                    Ok(d) => { about = d.plot.or(s.plot).unwrap_or_default(); facts = vec![d.genre.or(s.genre)]; episodes = d.episodes; }
                    Err(x) => { about = s.plot.unwrap_or_default(); trouble = format!("The episodes couldn't be read. {x}"); }
                }
            }
            episodes.sort_by_key(|e| (e.season, e.number));
            Ok((progress, about, facts.into_iter().flatten().filter(|f| !f.is_empty()).collect::<Vec<_>>(), episodes, trouble))
        }, move |a, r| {
            let first = {
                let mut o = a.vod.open.borrow_mut();
                let Some(o) = o.as_mut().filter(|o| o.item.id == id) else { return };
                o.loading = false;
                match r {
                    Err(e) => o.trouble = e.to_string(),
                    Ok((p, about, facts, eps, t)) => { o.progress = p; o.about = about; o.episodes = Arc::new(eps); o.trouble = t; for f in facts { if !o.facts.is_empty() { o.facts.push_str("   "); } o.facts.push_str(&f); } }
                }
                true
            };
            a.vod.fill(a, first);
        });
    }
    fn rows(&self) -> Vec<Row> {
        let o = self.open.borrow();
        let Some(o) = o.as_ref() else { return vec![] };
        let (k, x) = (self.kind.get(), &o.item);
        let mut l = vec![];
        let play = |t: String, note: String, ep: Option<Episode>, at: i64| { let (x, eps) = (x.clone(), o.episodes.clone()); button(t, note, "", move |a| a.play.title(a, x.clone(), k, ep.clone(), eps.clone(), at)) };
        if k == Kind::Movie {
            match o.progress.get("").filter(|p| !p.completed && p.position_ms > 0) {
                Some(p) => { l.push(play(format!("Carry on from {}", left(p.position_ms)), String::new(), None, p.position_ms)); l.push(play("Play from the start".into(), String::new(), None, 0)); }
                None => l.push(play("Play".into(), String::new(), None, 0)),
            }
        } else if let Some((e, at, on)) = next_episode(&o.episodes, &o.progress.values().cloned().collect::<Vec<_>>()) {
            l.push(play(format!("{} {}", if on { "Carry on with" } else { "Play" }, episode_name(e)), if on { format!("From {}", left(at)) } else { String::new() }, Some(e.clone()), at));
        }
        let fav = self.favourites.borrow().contains(&x.id);
        let (p, id) = (x.provider_id, x.id);
        l.push(button(if fav { "Remove from Favourites" } else { "Add to Favourites" }, "", "", move |a| {
            { let mut f = a.vod.favourites.borrow_mut(); if fav { f.remove(&id); } else { f.insert(id); } }
            a.vod.fill(a, false);
            a.alter(move |e| lists::set_favourite(&e.db, p, k, id, !fav));
        }));
        if k == Kind::Movie {
            let done = o.progress.get("").is_some_and(|p| p.completed);
            l.push(button(if done { "Mark as not watched" } else { "Mark as watched" }, "", "", move |a| a.vod.mark(a, vec![String::new()], !done)));
        }
        if o.loading { l.push(info("Asking the server…")); }
        if !o.trouble.is_empty() { l.push(info(o.trouble.clone())); }
        let mut season = None;
        for e in o.episodes.iter() {
            if season.replace(e.season) != Some(e.season) { l.push(header(if e.season == 0 { "Specials".into() } else { format!("Season {}", e.season) })); }
            let p = o.progress.get(&e.remote_id);
            let at = p.filter(|p| !p.completed).map_or(0, |p| p.position_ms);
            let mut r = play(format!("{}. {}", e.number, e.title), e.plot.clone().unwrap_or_default(), Some(e.clone()), at);
            r.row.value = match p { Some(p) if p.completed => "✓ watched".into(), Some(_) if at > 0 => format!("at {}", left(at)), _ => e.duration_secs.filter(|s| *s > 0).map(length).unwrap_or_default() }.into();
            l.push(r);
        }
        l
    }
    fn fill(&self, a: &Rc<App>, new: bool) {
        let w = a.win();
        let rows = self.rows();
        if new { w.set_details_rows(self.form.show(rows)); w.set_details_current(self.form.first()); } else { self.form.update(rows); }
        if let Some(o) = self.open.borrow().as_ref() { w.set_details_title(o.item.name.as_str().into()); w.set_details_facts(o.facts.as_str().into()); w.set_details_about(o.about.as_str().into()); }
        self.picture(a);
    }
    fn picture(&self, a: &Rc<App>) { if let Some(o) = self.open.borrow().as_ref() { a.win().set_details_picture(a.images.get(o.item.poster.iter().filter(|p| !p.is_empty()).cloned().collect(), POSTER).unwrap_or_default()); } }
    pub fn close(&self, a: &Rc<App>) { a.play.forget(); *self.open.borrow_mut() = None; a.win().set_details(false); a.win().invoke_take_keys(); }
    fn mark(&self, a: &Rc<App>, episodes: Vec<String>, on: bool) {
        let Some((p, id)) = self.open.borrow().as_ref().map(|o| (o.item.provider_id, o.item.id)) else { return };
        let k = self.kind.get();
        a.job(move |e| { for x in &episodes { lists::set_watched(&e.db, p, k, id, x, on)?; } Ok::<_, imd_core::Error>(()) }, |a, r| { if let Err(e) = r { a.say(e.to_string()); } a.vod.progressed(a); });
    }
    /// Something was watched or marked: the page and the posters show it.
    pub fn progressed(&self, a: &Rc<App>) {
        let k = self.kind.get();
        let Some((p, id)) = self.open.borrow().as_ref().map(|o| (o.item.provider_id, o.item.id)) else { return self.reload(a) };
        a.job(move |e| Ok::<_, imd_core::Error>((e.progress_of(p, k, id)?, lists::progress(&e.db, p)?)), move |a, r| {
            let Ok((of, all)) = r else { return };
            if let Some(o) = a.vod.open.borrow_mut().as_mut().filter(|o| o.item.id == id) { o.progress = of; }
            a.vod.placed(all);
            a.vod.fill(a, false);
            a.vod.arrived(a);
        });
    }

    // --- Menus ---

    pub fn poster_menu(&self, a: &Rc<App>, i: i32, at: (f32, f32)) {
        let Some(x) = self.items.borrow().get(i as usize).cloned() else { return };
        self.select(a, i);
        let (k, p, id, fav) = (self.kind.get(), x.provider_id, x.id, self.favourites.borrow().contains(&x.id));
        let mut l = vec![item("Open", false, move |a| a.vod.details(a, i)), item(if fav { "Remove from Favourites" } else { "Add to Favourites" }, false, move |a| a.alter(move |e| lists::set_favourite(&e.db, p, k, id, !fav)))];
        if self.done.borrow().contains_key(&(k, id)) { l.push(item("Forget where I was", false, move |a| a.alter(move |e| lists::remove_from_continue(&e.db, p, k, id)))); }
        a.open_menu(&x.name, at, l);
    }
    pub fn details_menu(&self, a: &Rc<App>, row: i32, at: (f32, f32)) {
        let e = { let o = self.open.borrow(); let Some(o) = o.as_ref() else { return }; let first = self.form.len() - o.episodes.len() as i32 - o.episodes.iter().map(|e| e.season).collect::<HashSet<_>>().len() as i32;
            // Rows after the buttons: a heading for each season, then its episodes.
            let (mut n, mut season, mut found) = (first, None, None);
            for e in o.episodes.iter() { if season.replace(e.season) != Some(e.season) { n += 1; } if n == row { found = Some((e.clone(), o.progress.get(&e.remote_id).is_some_and(|p| p.completed), o.episodes.clone())); break; } n += 1; }
            found };
        let Some((e, done, all)) = e else { return };
        let id = e.remote_id.clone();
        let up_to: Vec<String> = all.iter().filter(|x| (x.season > 0 || e.season == 0) && (x.season, x.number) <= (e.season, e.number)).map(|x| x.remote_id.clone()).collect();
        a.open_menu(&episode_name(&e), at, vec![item(if done { "Mark as not watched" } else { "Mark as watched" }, false, move |a| a.vod.mark(a, vec![id.clone()], !done)), item("Mark this and earlier as watched", false, move |a| a.vod.mark(a, up_to.clone(), true))]);
    }
    pub fn rail_menu(&self, a: &Rc<App>, i: i32, at: (f32, f32)) {
        let Some(e) = self.entries.borrow().get(i as usize).cloned().flatten() else { return };
        if let Selection::Category(id) = e.sel { a.open_menu(&e.title, at, category_items(id, &e.title, e.locked, a.settings().parental_on)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn notes_and_lengths() {
        assert_eq!(note(&VodItem { year: Some(2001), rating: Some(7.25), ..Default::default() }), "2001   ★ 7.2");
        assert_eq!(note(&VodItem { rating: Some(0.0), ..Default::default() }), "");
        assert_eq!((length(5400), length(600), left(3_725_000)), ("1 h 30 min".into(), "10 min".into(), "1:02:05".into()));
        assert_eq!(part(&ProgressRow { position_ms: 5, duration_ms: 10, ..Default::default() }), 0.5);
    }
}
