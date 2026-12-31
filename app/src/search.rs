//! Search over everything: channels, programmes, films and series.
use crate::{Page, ui::{App, Form, Row, button, day, header, info}};
use imd_core::{lists::VodItem, model::Kind, now_ms, search::{self, GuideHit, Results}};
use slint::Timer;
use std::{cell::{Cell, RefCell}, rc::Rc, time::Duration};

#[derive(Default)]
pub struct Search { typed: Timer, asked: Cell<u64>, /** The search whose whole answer is shown. */ full: Cell<u64>, query: RefCell<String>, pub form: Form }

impl Search {
    pub fn typed(&self, a: &Rc<App>, q: &str) {
        *self.query.borrow_mut() = q.into();
        self.asked.set(self.asked.get() + 1);
        if q.trim().is_empty() { self.typed.stop(); a.win().set_results(self.form.show(vec![])); return; }
        self.typed.start(slint::TimerMode::SingleShot, Duration::from_millis(200), || { if let Some(a) = crate::ui::app() { a.search.run(&a); } });
    }
    fn run(&self, a: &Rc<App>) {
        let (asked, q) = (self.asked.get(), self.query.borrow().clone());
        let find = |guide: bool| {
            let q = q.clone();
            a.job(move |e| -> imd_core::Result<Option<Results>> {
                let Some(active) = e.providers.active()? else { return Ok(None) };
                // Live's playlists cover the others: a playlist without films gives none.
                let mut l = e.providers.in_use(active, Kind::Live)?;
                for k in [Kind::Movie, Kind::Series] { for p in e.providers.in_use(active, k)? { if !l.contains(&p) { l.push(p); } } }
                let s = e.settings();
                (if guide { search::search(&e.db, &l, &q, &s, now_ms()) } else { search::names(&e.db, &l, &q, &s) }).map(Some)
            }, move |a, r| {
                if a.search.asked.get() != asked { return; }
                match r { Ok(r) => a.search.found(a, r.unwrap_or_default(), guide), Err(e) => a.say(e.to_string()) }
            });
        };
        // The names come at once; the guide takes longer.
        find(false);
        find(true);
    }
    fn found(&self, a: &Rc<App>, r: Results, all: bool) {
        // Finished out of turn: the fuller answer is already shown.
        if !all && self.full.get() == self.asked.get() { return; }
        let rows = rows(r, all, &a.settings());
        a.win().set_results(self.form.show(rows));
        a.win().set_results_current(-1);
        if all { self.full.set(self.asked.get()); }
    }
}

fn title(x: VodItem, k: Kind) -> Row {
    let note = [x.year.map(|y| y.to_string()), x.rating.filter(|r| *r > 0.0).map(|r| format!("★ {r:.1}"))].into_iter().flatten().collect::<Vec<_>>().join("   ");
    let page = if k == Kind::Movie { Page::Movies } else { Page::Series };
    button(x.name.clone(), note, if k == Kind::Movie { "Film" } else { "Series" }, move |a| { a.go(page); a.vod.show(a, x.clone(), k); })
}
fn hit(h: GuideHit, past: bool, s: &imd_core::settings::Settings) -> Row {
    let p = imd_core::db::rows::ProgrammeRow { start: h.start, stop: h.stop, title: h.title, desc: h.desc, icon: h.icon, age_rating: h.age_rating, ..Default::default() };
    let on = h.start <= now_ms();
    let note = format!("{}   {}, {}", h.channel.name, day(h.start), crate::live::times(&p, s));
    button(p.title.clone(), note, if past { "Catch-up" } else if on { "On now" } else { "" }, move |a| {
        if past { a.play.catch_up(a, h.channel.clone(), p.clone(), 0) }
        else if on { a.go(Page::Live); a.play.live(a, h.channel.clone(), true) }
        else { a.ask(&p.title, vec![info(format!("{}, {}, {}", h.channel.name, day(p.start), crate::live::times(&p, &a.settings()))), info(p.desc.clone().unwrap_or("The guide says nothing more about it.".into())), button("Close", "", "", |a| a.close_dialog())]); }
    })
}
fn rows(r: Results, all: bool, s: &imd_core::settings::Settings) -> Vec<Row> {
    let mut l = vec![];
    let head = |t: &str, shown: usize, total: usize| header(if total > shown { format!("{t}: the first {shown} of {total}") } else { t.into() });
    if !r.channels.items.is_empty() {
        l.push(head("Channels", r.channels.items.len(), r.channels.total));
        l.extend(r.channels.items.into_iter().map(|c| button(c.name.clone(), "", c.number.map_or(String::new(), |n| n.to_string()), move |a| { a.go(Page::Live); a.play.live(a, c.clone(), true); })));
    }
    if !r.programmes.is_empty() { l.push(header("Programmes")); l.extend(r.programmes.into_iter().take(200).map(|h| hit(h, false, s))); }
    for (t, k, x) in [("Films", Kind::Movie, r.movies), ("Series", Kind::Series, r.series)] {
        if !x.items.is_empty() { l.push(head(t, x.items.len(), x.total)); l.extend(x.items.into_iter().map(|i| title(i, k))); }
    }
    if !r.past.items.is_empty() { l.push(head("Catch-up", r.past.items.len(), r.past.total)); l.extend(r.past.items.into_iter().map(|h| hit(h, true, s))); }
    if l.is_empty() { l.push(info(if all { "Nothing found" } else { "Searching…" })); }
    l
}
