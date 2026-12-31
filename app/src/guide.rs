//! The guide as the screen draws it: one row a channel, made only when it is about to be seen.
use crate::{Cell, GuideRow, live::Live, ui};
use imd_core::{db::rows::ProgrammeRow, lists::ChannelItem};
use slint::{Model, ModelNotify, ModelRc, ModelTracker, VecModel};
use std::rc::Rc;

pub const MINUTE: i64 = 60_000;
/// Half an hour: how far the times move, and the space between them.
pub const STEP: i64 = 30;

/// The start of the shown time: the half hour that `now` is in, in minutes since 1970.
pub fn first(now_ms: i64) -> i64 { now_ms.div_euclid(MINUTE).div_euclid(STEP) * STEP }

/// The programmes that fall in the `span` minutes from `from` (since 1970).
pub fn cells(programmes: &[ProgrammeRow], from: i64, span: i64, now_ms: i64, archive_days: Option<i64>, rec: impl Fn(&ProgrammeRow) -> bool) -> Vec<Cell> {
    let to = from + span;
    programmes.iter().filter_map(|p| {
        let (a, b) = (p.start.div_euclid(MINUTE), (p.stop + MINUTE - 1).div_euclid(MINUTE));
        let (x, y) = (a.max(from), b.min(to));
        (x < y).then(|| Cell { rec: rec(p),
            title: p.title.as_str().into(), x: (x - from) as f32 / span as f32, w: (y - x) as f32 / span as f32, start: a as i32, end: b as i32,
            before: a < from, after: b > to,
            when: if p.start > now_ms { 0 } else if p.stop > now_ms { 1 } else if archive_days.is_some_and(|d| now_ms - p.start < d * 86_400_000) { 3 } else { 2 },
        })
    }).collect()
}

/// Where the highlight goes from `at` (a minute, none = the channel itself) one programme later (`by` 1) or earlier (-1).
/// `oldest`: nothing before this can be watched or read. Leaving the front, it is on the channel again.
pub fn step(programmes: &[ProgrammeRow], at: Option<i64>, by: i32, now: i64, oldest: i64) -> Option<i64> {
    let here = |m: i64| programmes.iter().find(|p| p.start <= m * MINUTE && m * MINUTE < p.stop);
    if at.is_none() && by <= 0 { return None; }
    // On the channel, its programme on now is lit already.
    let at = at.unwrap_or(now);
    if by > 0 { return Some(here(at).map_or((at.div_euclid(STEP) + 1) * STEP, |p| (p.stop + MINUTE - 1).div_euclid(MINUTE)).max(at + 1)); }
    let before = here(at).map_or(at.div_euclid(STEP) * STEP, |p| p.start.div_euclid(MINUTE)) - 1;
    // From a later programme back to the one on now: at now, not at its last minute.
    let on_now = here(before).map_or(before.div_euclid(STEP) == now.div_euclid(STEP), |p| p.start <= now * MINUTE && now * MINUTE < p.stop);
    if at > now && (on_now || before <= now) { return Some(now); }
    // Back past now only where there is something to go back to.
    (before >= oldest).then_some(before)
}

#[derive(Default)]
pub struct GuideModel { pub notify: ModelNotify }
impl Model for GuideModel {
    type Data = GuideRow;
    fn row_count(&self) -> usize { ui::app().map_or(0, |a| a.live.channels.borrow().len()) }
    fn row_data(&self, i: usize) -> Option<GuideRow> { let a = ui::app()?; let c = a.live.channels.borrow().get(i)?.clone(); Some(row(&a.live, &a, &c)) }
    fn model_tracker(&self) -> &dyn ModelTracker { &self.notify }
    fn as_any(&self) -> &dyn std::any::Any { self }
}

/// The open list over full-screen video, with what is on now and next (1.5's Up guide).
#[derive(Default)]
pub struct UpModel { pub notify: ModelNotify }
impl Model for UpModel {
    type Data = crate::UpRow;
    fn row_count(&self) -> usize { ui::app().map_or(0, |a| a.live.channels.borrow().len()) }
    fn row_data(&self, i: usize) -> Option<crate::UpRow> {
        let a = ui::app()?;
        let c = a.live.channels.borrow().get(i)?.clone();
        let (s, now) = (a.settings(), imd_core::now_ms());
        let g = a.live.guide.borrow();
        let held = g.held.get(&c.id);
        if held.is_none() { a.live.want(c.id); }
        let (on, next) = now_next(held.map_or(&[][..], |l| l), now);
        Some(crate::UpRow {
            name: c.name.as_str().into(), title: on.map_or("No guide information", |p| p.title.as_str()).into(), next: next.map_or(String::new(), |p| format!("{}  {}", ui::clock(p.start, &s), p.title)).into(),
            logo: a.images.get(imd_core::logos::shown_all(&c.logos, &s.logo_order), (160, 100)).unwrap_or_default(),
            done: on.map_or(-1.0, |p| (now - p.start) as f32 / (p.stop - p.start).max(1) as f32), playing: a.play.channel() == Some(c.id),
        })
    }
    fn model_tracker(&self) -> &dyn ModelTracker { &self.notify }
    fn as_any(&self) -> &dyn std::any::Any { self }
}
/// What is on and what comes after it; ones made from the channel's name are neither.
pub fn now_next(l: &[ProgrammeRow], now: i64) -> (Option<&ProgrammeRow>, Option<&ProgrammeRow>) {
    let real = || l.iter().filter(|p| p.id != 0);
    let on = real().find(|p| p.start <= now && now < p.stop);
    let from = on.map_or(now, |p| p.stop);
    (on, real().filter(|p| p.start >= from).min_by_key(|p| p.start))
}

fn row(live: &Live, a: &ui::App, c: &ChannelItem) -> GuideRow {
    let (s, now) = (a.settings(), imd_core::now_ms());
    let g = live.guide.borrow();
    let programmes = g.held.get(&c.id);
    if programmes.is_none() { live.want(c.id); }
    let display = s.word("guideDisplay");
    let logo = if display == "NAME" { Default::default() } else { a.images.get(imd_core::logos::shown_all(&c.logos, &s.logo_order), (160, 100)).unwrap_or_default() };
    let days = c.archive_days.filter(|_| s.catch_up_on);
    let mut marks = String::new();
    if live.favourites.borrow().contains(&c.id) { marks.push('★'); }
    if c.locked && s.parental_on { marks.push_str("🔒"); }
    GuideRow {
        number: c.number.filter(|_| s.show_channel_numbers).map(|n| n.to_string()).unwrap_or_default().into(), name: c.name.as_str().into(), named: display != "LOGO", dot: a.playlist(c.provider_id).1, logo, marks: marks.into(), aired: days.is_some(), wait: programmes.is_none(),
        cells: ModelRc::from(Rc::new(VecModel::from(programmes.map_or(vec![], |p| cells(p, live.from.get(), live.span.get(), now, days, |p| a.rec.marked(c.id, p, now)))))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn now_and_next_pass_over_names_as_guides() {
        let l = [ProgrammeRow { id: 0, start: 0, stop: 100, ..Default::default() }, ProgrammeRow { id: 1, start: 10, stop: 20, ..Default::default() }, ProgrammeRow { id: 2, start: 30, stop: 40, ..Default::default() }];
        let ids = |t| { let (a, b) = now_next(&l, t); (a.map(|p| p.id), b.map(|p| p.id)) };
        assert_eq!((ids(15), ids(25), ids(35)), ((Some(1), Some(2)), (None, Some(2)), (Some(2), None)));
    }
    fn p(from: i64, to: i64) -> ProgrammeRow { ProgrammeRow { start: from * MINUTE, stop: to * MINUTE, title: format!("{from}"), ..Default::default() } }

    #[test] fn cells_are_cut_to_the_shown_time() {
        let l = [p(0, 30), p(30, 90), p(90, 400), p(400, 500)];
        let c = cells(&l, 60, 120, 95 * MINUTE, None, |p| p.start == 0);
        assert_eq!(c.iter().map(|c| (c.start, c.when, c.x, c.w)).collect::<Vec<_>>(), [(30, 2, 0.0, 0.25), (90, 1, 0.25, 0.75)]);
        assert_eq!(cells(&l, 0, 60, 95 * MINUTE, Some(1), |_| false)[0].when, 3);
        assert!(cells(&[p(5, 5)], 0, 60, 0, None, |_| false).is_empty());
    }
    #[test] fn the_highlight_moves_by_programme() {
        let l = [p(0, 60), p(60, 120), p(120, 180), p(180, 200)];
        let go = |at, by, oldest| step(&l, at, by, 130, oldest);
        assert_eq!(go(None, 1, 130), Some(180), "the one on now is lit already");
        assert_eq!(go(None, -1, 130), None);
        assert_eq!(go(Some(130), 1, 130), Some(180));
        assert_eq!(go(Some(180), -1, 130), Some(130), "back to the one on now, at now");
        assert_eq!(go(Some(130), -1, 130), None, "no catch-up: the channel");
        assert_eq!(go(Some(130), -1, -500), Some(119));
        assert_eq!(go(Some(119), -1, 80), None, "older than the archive");
        assert_eq!(step(&[], Some(130), 1, 130, 130), Some(150), "no guide: by the half hour");
        assert_eq!(first(95 * MINUTE), 90);
    }
}
