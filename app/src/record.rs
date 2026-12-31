//! Recordings on the screen (1.5's RecordingsScreen, RecordingPrompts and Reminders): the tab, what can be recorded from the guide, the
//! questions about a login's one connection, and the reminders.
use crate::{RecLine, engine::Engine, keys::Go, live::put, ui::{App, Do, button, clock, day, info, item}};
use imd_core::{Error, Result, db::{all, rows::*}, epg::guide::window, lists::{self, ChannelItem, VodItem}, logos, model::{Episode, Kind}, now_ms, record::{self, Channel, Choices, Prompt, Status, from_past, playable, rules::{self, Hit}}, search, source::{stream_headers::StreamRequest, xtream::XtreamSource}};
use slint::{ModelRc, SharedString, Timer, VecModel};
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}, path::PathBuf, rc::Rc, sync::{Weak, atomic::Ordering}, time::Duration};

const MIN: i64 = 60_000;
/// A reminder shows this long before the programme, and is dropped this long after its start.
const REMIND_BEFORE: i64 = 2 * MIN;
const REMIND_LATE: i64 = 15 * MIN;
/// A common word matches much of the guide: the soonest of these are looked at.
const AIRINGS: usize = 5_000;

/// Where recordings go; the usual place is the person's Videos folder.
pub fn folder(s: &imd_core::settings::Settings) -> PathBuf {
    match s.word("recordDir") {
        "" => crate::arg("--data").and_then(|d| std::path::absolute(d).ok()).or_else(dirs::video_dir).or_else(dirs::home_dir).unwrap_or_else(crate::data_dir).join("IMD TV Recordings"),
        d => d.into(),
    }
}
pub fn programme(p: &ProgrammeRow) -> record::Programme { record::Programme { title: p.title.clone(), desc: p.desc.clone(), episode_num: p.episode_num.clone(), start: p.start, stop: p.stop } }

/// What recordings need of the app; every call comes from a worker thread.
pub struct Host { pub e: Weak<Engine> }
impl Host {
    fn e(&self) -> Result<std::sync::Arc<Engine>> { self.e.upgrade().ok_or_else(|| Error::data("The app is closing")) }
}
impl record::Host for Host {
    fn settings(&self) -> Choices {
        let Some(e) = self.e.upgrade() else { return Default::default() };
        let s = e.settings();
        Choices { on: s.on("recordingOn"), folder: folder(&s), early: s.num("startEarlyMin"), late: s.num("endLateMin"), one_download: s.on("oneDownload") }
    }
    fn limit(&self, provider: i64) -> Option<i64> {
        let e = self.e.upgrade()?;
        let p = e.db.provider(provider).ok()??;
        if p.r#type != imd_core::model::ProviderType::Xtream { return None; }
        let text = |s: &Option<String>| s.clone().unwrap_or_default();
        XtreamSource::new(&p.url, text(&p.username), text(&p.password), p.stream_format, e.http.clone(), p.user_agent.clone()).max_connections()
    }
    fn watching(&self) -> Option<i64> { let e = self.e.upgrade()?; Some(e.watching.load(Ordering::Relaxed)).filter(|p| *p != 0).or_else(|| tiled(&e).first().copied()) }
    fn watched(&self, provider: i64) -> i64 { self.e.upgrade().map_or(0, |e| (e.watching.load(Ordering::Relaxed) == provider) as i64 + tiled(&e).iter().filter(|p| **p == provider).count() as i64) }
    fn stop_player(&self) { if let Some(e) = self.e.upgrade() { e.watching.store(0, Ordering::Relaxed); }
        let (tell, tiles) = std::sync::mpsc::channel();
        crate::ui::post(move |a| { let _ = tell.send(if a.multi.open(a) { let l = a.multi.hush(a); a.multi.leave(a, false, false); l } else { vec![] }); });
        for t in tiles.recv_timeout(Duration::from_secs(2)).unwrap_or_default() { let _ = t.recv_timeout(Duration::from_secs(2)); }
        // Its connection is closed before the recording opens one: many logins allow one.
        let ((done, closed), (tell, kept)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel());
        crate::ui::post(move |a| if a.play.recorded() { let _ = done.send(()); } else { a.play.stop(a); let _ = tell.send(a.play.closing()); a.player.closed(done); });
        let _ = closed.recv_timeout(Duration::from_secs(2));
        if let Ok(Some(g)) = kept.recv_timeout(Duration::ZERO) { g.wait(); }
    }
    fn prompt(&self, p: Prompt) { crate::ui::post(move |a| a.rec.prompt(a, p)); }
    fn channel(&self, id: i64) -> Option<Channel> {
        let e = self.e.upgrade()?;
        channels(&e, &[id]).ok()?.pop().map(|c| channel(&c, &e.settings()))
    }
    fn open(&self, provider: i64, link: &str) -> Result<StreamRequest> { self.e()?.providers.play(provider, link) }
    fn catch_up(&self, channel: i64, start: i64, stop: i64) -> Result<Vec<StreamRequest>> { self.e()?.catch_up(channel, start, stop) }
    fn programmes(&self, channel: i64, from: i64, to: i64) -> Result<Vec<record::Programme>> { Ok(window(&self.e()?.db, &[channel], from, to)?.remove(&channel).unwrap_or_default().iter().map(programme).collect()) }
    fn airings(&self, r: &RecordRuleRow) -> Result<Vec<Hit>> {
        let (e, cats) = (self.e()?, rules::categories(r));
        let keep = |id: i64, cat: Option<i64>| (r.any_channel || Some(id) == r.channel_id) && (cats.is_empty() || cat.is_some_and(|c| cats.contains(&c)));
        Ok(search::coming(&e.db, r.provider_id, r.provider_id, &r.text, &e.settings(), now_ms(), AIRINGS, keep)?.into_iter()
            .map(|h| Hit { channel: h.channel.id, p: record::Programme { title: h.title, desc: h.desc, episode_num: h.episode_num, start: h.start, stop: h.stop } }).collect())
    }
}
fn tiled(e: &Engine) -> std::sync::MutexGuard<'_, Vec<i64>> { e.tiled.lock().unwrap_or_else(|e| e.into_inner()) }
fn channels(e: &Engine, ids: &[i64]) -> Result<Vec<ChannelItem>> { lists::by_ids(&e.db, e.providers.active()?.unwrap_or(0), ids, &e.settings()) }
fn channel(c: &ChannelItem, s: &imd_core::settings::Settings) -> Channel { Channel { id: c.id, provider_id: c.provider_id, name: c.name.clone(), logo: logos::shown_all(&c.logos, &s.logo_order).into_iter().next() } }

#[derive(Default)]
pub struct Rec {
    /// The core's count of changes as last read.
    seen: Cell<u64>,
    rows: RefCell<Vec<RecordingRow>>,
    over: RefCell<HashSet<i64>>,
    marks: RefCell<HashSet<(i64, i64)>>,
    /// Channels recorded now, with the recording.
    live: RefCell<HashMap<i64, i64>>,
    any: Cell<bool>,
    read: Cell<bool>,
    shown: Rc<VecModel<RecLine>>,
    /// The row the keys are on, and which recording that is.
    at: Cell<i32>, on: Cell<i64>,
    /// What to play once a recording has let go of the connection.
    retry: RefCell<Option<Do>>,
    reminders: RefCell<Vec<ReminderRow>>,
    due: RefCell<Option<Due>>,
}
struct Due { r: ReminderRow, dialog: u64, channel: Option<ChannelItem>, by_itself: bool }

/// The reminder to show now: the earliest one that is due and not gone.
fn first_due(l: &[ReminderRow], now: i64) -> Option<&ReminderRow> { l.iter().filter(|r| r.programme_start - REMIND_BEFORE <= now && now < r.programme_start + REMIND_LATE).min_by_key(|r| r.programme_start) }

fn status(r: &RecordingRow, s: &imd_core::settings::Settings) -> String {
    let or = |t: &str| r.reason.clone().unwrap_or(t.into());
    let film = r.vod_url.is_some();
    match r.status {
        Status::Scheduled => if film { "Waiting to download" } else { "Scheduled" }.into(),
        Status::Recording if from_past(r) => format!("{} · {}", if film { "Downloading" } else { "Saving from catch-up" }, size(r.bytes)),
        Status::Recording => format!("Recording · ends {}", clock(r.scheduled_end, s)),
        Status::Done => String::new(),
        Status::Stopped => or("Stopped"), Status::Failed => or("Failed"), Status::Skipped => or("Skipped — you were watching"), Status::Missed => or("Missed — the app wasn't open"),
    }
}
/// "820 MB", "1.4 GB".
fn size(b: i64) -> String { let b = b.max(0) as f64; if b >= 1e9 { format!("{:.1} GB", b / 1e9) } else if b >= 1e6 { format!("{:.0} MB", b / 1e6) } else { format!("{:.0} kB", b / 1e3) } }
fn when(r: &RecordingRow, s: &imd_core::settings::Settings) -> String {
    let began = r.actual_start.unwrap_or(r.scheduled_start);
    if r.vod_url.is_some() { return day(began); }
    // Saved from catch-up: when it was on, not when it was saved.
    let past = from_past(r);
    let start = if past { r.scheduled_start } else { began };
    let length = if past { Some(r.scheduled_end - start) } else { r.actual_end.map(|e| e - start).or((r.status == Status::Scheduled).then_some(r.scheduled_end - start)) };
    format!("{} {}{}", day(start), clock(start, s), length.filter(|l| *l > 0).map_or(String::new(), |l| format!(" · {}", crate::vod::length(l))))
}
fn dated(ms: i64, s: &imd_core::settings::Settings) -> String { let d = day(ms); if d == "Today" { clock(ms, s) } else { format!("{d} {}", clock(ms, s)) } }

impl Rec {
    pub fn begin(&self, a: &Rc<App>) {
        a.win().set_recordings(ModelRc::from(self.shown.clone()));
        self.read_reminders(a);
        a.job(|e| e.rec().begin(), |a, r| { if let Err(e) = r { a.say(e.to_string()); } a.rec.reload(a); });
    }
    /// Twice a second.
    pub fn tick(&self, a: &Rc<App>) { let v = a.e.rec().version(); if self.seen.replace(v) != v { self.reload(a); } }
    /// Something is being recorded or downloaded.
    pub fn any(&self) -> bool { self.any.get() }
    pub fn reload(&self, a: &Rc<App>) {
        a.job(|e| { let r = e.rec(); let rows = r.list()?; let over = r.over(&rows); Ok::<_, Error>((rows, over, r.marks()?, r.live_channels(), !r.running().is_empty())) }, |a, r| {
            let me = &a.rec;
            let (rows, over, marks, live, any) = match r { Ok(x) => x, Err(e) => return a.say(e.to_string()) };
            (*me.over.borrow_mut(), *me.marks.borrow_mut(), *me.live.borrow_mut()) = (over, marks, live);
            me.any.set(any);
            me.read.set(true);
            // The one the keys were on, else what took its place.
            let at = rows.iter().position(|r| r.id == me.on.get()).map_or(me.at.get(), |i| i as i32 + 1).clamp(0, rows.len() as i32);
            *me.rows.borrow_mut() = rows;
            me.draw(a);
            me.go_to(a, at);
            a.live.redraw();
            a.play.draw(a);
        });
    }
    /// The page is opened: Dispatcharr's own list is asked for too.
    pub fn open(&self, a: &Rc<App>) {
        self.reload(a);
        if self.at.get() == 0 && !self.rows.borrow().is_empty() { self.go_to(a, 1); }
        a.job(|e| e.rec().sync_servers(), |_, r| if let Err(e) = r { log::info!("server recordings: {e}"); });
    }
    pub fn draw(&self, a: &Rc<App>) {
        let (s, rows, over) = (a.settings(), self.rows.borrow(), self.over.borrow());
        let waits = |r: &RecordingRow| matches!(r.status, Status::Scheduled | Status::Recording);
        let waiting = rows.iter().filter(|r| waits(r)).count();
        let mut l = vec![RecLine { title: "Series and Keywords".into(), plain: true, ..Default::default() }];
        l.extend(rows.iter().enumerate().map(|(i, r)| RecLine {
            heading: if i == 0 && waiting > 0 { "Scheduled" } else if i == waiting { "Recorded" } else { "" }.into(),
            title: r.title.as_str().into(), line: format!("{} · {}", r.channel_name, when(r, &s)).into(),
            about: [r.episode_num.as_deref().map(rules::episode_label), r.description.clone()].into_iter().flatten().filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join(" · ").into(),
            over: over.contains(&r.id), status: status(r, &s).into(), red: r.status == Status::Recording,
            logo: r.channel_logo.clone().and_then(|l| a.images.get(vec![l], (160, 100))).unwrap_or_default(), short: r.channel_name.chars().take(3).collect::<String>().into(), plain: false,
        }));
        put(&self.shown, l);
        a.win().set_recordings_empty(if self.read.get() && rows.is_empty() { "No recordings yet. Right-click a channel in the guide to record it." } else { "" }.into());
    }
    fn go_to(&self, a: &Rc<App>, i: i32) {
        let i = i.clamp(0, self.rows.borrow().len() as i32);
        self.at.set(i);
        self.on.set(if i > 0 { self.rows.borrow()[i as usize - 1].id } else { 0 });
        a.win().set_recordings_at(i);
    }
    fn row(&self, i: i32) -> Option<RecordingRow> { self.rows.borrow().get(usize::try_from(i - 1).ok()?).cloned() }

    pub fn key(&self, a: &Rc<App>, g: Go) -> bool {
        let at = self.at.get();
        match g {
            Go::Up | Go::Back if at == 0 || g == Go::Back => crate::keys::to_top(a),
            Go::Up => self.go_to(a, at - 1), Go::Down => self.go_to(a, at + 1), Go::PageUp => self.go_to(a, at - 5), Go::PageDown => self.go_to(a, at + 5), Go::Home => self.go_to(a, 0), Go::End => self.go_to(a, i32::MAX),
            Go::Enter | Go::Other(' ') => self.press(a, at, (300.0, 200.0)),
            Go::Menu => self.menu(a, at, (300.0, 200.0)),
            Go::Left | Go::Right => {}
            _ => return false,
        }
        true
    }
    pub fn press(&self, a: &Rc<App>, i: i32, at: (f32, f32)) {
        a.win().set_zone(crate::Zone::Main);
        self.go_to(a, i);
        match self.row(i) { None => self.rules(a), Some(r) if playable(&r) => a.play.recording(a, r), Some(_) => self.menu(a, i, at) }
    }
    pub fn menu(&self, a: &Rc<App>, i: i32, at: (f32, f32)) {
        self.go_to(a, i);
        let Some(r) = self.row(i) else { return self.rules(a) };
        let (id, film) = (r.id, r.vod_url.is_some());
        let mut l = vec![];
        if playable(&r) { let r = r.clone(); l.push(item("Play", false, move |a| a.play.recording(a, r.clone()))); }
        match r.status {
            Status::Scheduled => {
                l.push(item(if film { "Don’t Download" } else { "Cancel Recording" }, false, move |a| a.rec.act(a, move |e| e.rec().cancel(id))));
                if r.server_id.is_none() && !film { let r = r.clone(); l.push(item("Change Times…", false, move |a| a.rec.times(a, r.clone(), at, 0))); }
            }
            Status::Recording => l.push(item(if film { "Stop Downloading" } else { "Stop Recording" }, false, move |a| a.rec.act(a, move |e| e.rec().stop(id)))),
            _ => {
                if from_past(&r) && r.status == Status::Stopped && r.location.is_some() { l.push(item("Resume Download", false, move |a| a.rec.act(a, move |e| e.rec().resume(id)))); }
                if id > 0 { let t = r.title.clone(); l.push(item("Delete…", false, move |a| a.confirm(&format!("Delete {t}?"), "Its file is deleted too.", "Delete", move |a| a.rec.act(a, move |e| e.rec().delete(id))))); }
            }
        }
        a.open_menu(&r.title, at, l);
    }
    /// 5 minutes at a time; the menu stays and its title shows the times.
    fn times(&self, a: &Rc<App>, r: RecordingRow, at: (f32, f32), on: i32) {
        const STEP: i64 = 5 * MIN;
        let s = a.settings();
        let l = [("Start 5 min Earlier", -STEP, 0), ("Start 5 min Later", STEP, 0), ("End 5 min Earlier", 0, -STEP), ("End 5 min Later", 0, STEP)].into_iter().enumerate().map(|(i, (t, from, to))| {
            let r = r.clone();
            item(t, false, move |a| {
                let mut n = r.clone();
                (n.scheduled_start, n.scheduled_end) = ((r.scheduled_start + from).max(now_ms()), r.scheduled_end + to);
                if n.scheduled_end - n.scheduled_start < STEP { return a.rec.times(a, r.clone(), at, i as i32); }
                let m = n.clone();
                a.rec.act(a, move |e| e.rec().retime(&m, m.scheduled_start, m.scheduled_end));
                a.rec.times(a, n, at, i as i32);
            })
        }).collect();
        a.open_menu(&format!("{} · {} – {}", r.title, clock(r.scheduled_start, &s), clock(r.scheduled_end, &s)), at, l);
        a.win().set_menu_current(on);
    }
    /// Work on the recordings; what goes wrong is told, the lists follow by themselves.
    pub fn act(&self, a: &Rc<App>, f: impl FnOnce(&Engine) -> Result<()> + Send + 'static) { a.job(f, |a, r| { if let Err(e) = r { a.say(e.to_string()); } a.rec.tick(a); }); }

    // --- Series and keywords ---

    pub fn rules(&self, a: &Rc<App>) {
        a.job(|e| e.rec().rules(), |a, r| {
            let l = match r { Ok(l) => l, Err(e) => return a.say(e.to_string()) };
            let mut rows = vec![info("Records every new episode of a series, or every programme with your words in its title")];
            rows.push(button("Add a Keyword…", "", "", |a| { a.close_dialog(); a.prompt("Add a Keyword", "Words in the programme's title", "", |a, t| if !t.is_empty() {
                a.rec.act(a, move |e| { let Some(p) = e.providers.active()? else { return Ok(()) }; e.rec().save_rule(RecordRuleRow { provider_id: p, text: t, keyword: true, any_channel: true, ..Default::default() }) });
            }) }));
            rows.extend(l.into_iter().map(|r| { let t = if r.keyword { format!("“{}”", r.text) } else { r.text.clone() }; button(t, "", "›", move |a| { a.close_dialog(); a.rec.rule(a, r.clone()); }) }));
            a.ask("Series and Keywords", rows);
        });
    }
    fn rule(&self, a: &Rc<App>, r: RecordRuleRow) {
        let save = |a: &Rc<App>, r: RecordRuleRow| { let n = r.clone(); a.rec.act(a, move |e| e.rec().save_rule(n)); a.close_dialog(); a.rec.rule(a, r); };
        let mut l = vec![];
        if r.channel_id.is_some() { let r = r.clone(); l.push(button("Channels", "Where new episodes are looked for", if r.any_channel { "Any Channel" } else { "This Channel Only" }, move |a| save(a, RecordRuleRow { any_channel: !r.any_channel, ..r.clone() }))); }
        if r.any_channel {
            let (n, r) = (rules::categories(&r).len(), r.clone());
            l.push(button("Look in These Categories", "", if n == 0 { "All Categories".into() } else { format!("Categories Chosen: {n}") }, move |a| { a.close_dialog(); a.rec.pick_categories(a, r.clone()); }));
        }
        let id = r.id;
        l.push(button("Stop Recording This", "What it recorded is kept", "", move |a| { a.close_dialog(); a.rec.act(a, move |e| e.rec().delete_rule(id)); }));
        l.push(button("Close", "", "", |a| a.close_dialog()));
        a.ask(&r.text, l);
    }
    fn pick_categories(&self, a: &Rc<App>, r: RecordRuleRow) {
        let p = r.provider_id;
        a.job(move |e| lists::rail(&e.db, p, Kind::Live, &e.settings(), e.country.as_deref()), move |a, l| {
            let l: Vec<(i64, String)> = l.unwrap_or_default().into_iter().filter_map(|i| match i.selection { lists::Selection::Category(id) => Some((id, i.title)), _ => None }).collect();
            a.rec.categories(a, r, Rc::new(l), None, 0);
        });
    }
    /// `dialog`: the list as it is open; it stays while categories are picked, and closing it keeps the choice.
    fn categories(&self, a: &Rc<App>, r: RecordRuleRow, l: Rc<Vec<(i64, String)>>, dialog: Option<()>, at: i32) {
        let picked = rules::categories(&r);
        let again = |to: Vec<i64>, r: &RecordRuleRow, l: &Rc<Vec<(i64, String)>>, at: i32| { let (r, l) = (RecordRuleRow { category_ids: to.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","), ..r.clone() }, l.clone()); move |a: &Rc<App>| a.rec.categories(a, r.clone(), l.clone(), Some(()), at) };
        let done: Do = { let r = r.clone(); Rc::new(move |a| { let n = r.clone(); a.rec.act(a, move |e| if e.rec().rules()?.contains(&n) { Ok(()) } else { e.rec().save_rule(n) }); a.rec.rule(a, r.clone()); }) };
        let mark = |on: bool| if on { "✓" } else { "" };
        let mut rows = vec![{ let d = done.clone(); button("Done", "", "", move |a| { a.close_dialog(); d(a); }) }, button("All Categories", "", mark(picked.is_empty()), again(vec![], &r, &l, 1))];
        for (i, (id, name)) in l.iter().enumerate() {
            let on = picked.contains(id);
            let to = if on { picked.iter().copied().filter(|x| x != id).collect() } else { picked.iter().copied().chain([*id]).collect() };
            rows.push(button(name.clone(), "", mark(on), again(to, &r, &l, i as i32 + 2)));
        }
        if dialog.is_some() { a.close_dialog(); }
        a.ask_with("Look in These Categories", rows, Some(at), None, Some(done));
    }

    // --- From the guide ---

    pub fn on(&self, a: &App) -> bool { a.settings().on("recordingOn") }
    /// The red dot: `p` is waiting to be recorded, or running.
    pub fn marked(&self, channel: i64, p: &ProgrammeRow, now: i64) -> bool { self.marks.borrow().contains(&(channel, p.start)) || p.start <= now && now < p.stop && self.live.borrow().contains_key(&channel) }
    /// The recording of what a channel shows now.
    pub fn of(&self, channel: i64) -> Option<i64> { self.live.borrow().get(&channel).copied() }
    pub fn now(&self, a: &Rc<App>, c: &ChannelItem) {
        let c = channel(c, &a.settings());
        self.act(a, move |e| { let on = e.on_now(c.id, now_ms())?; e.rec().record_now(&c, on.as_ref().map(programme).as_ref()) });
    }
    pub fn stop(&self, a: &Rc<App>, id: i64) { self.act(a, move |e| e.rec().stop(id)); }
    pub fn past(&self, a: &Rc<App>, c: &ChannelItem, p: &ProgrammeRow) { let (c, p) = (channel(c, &a.settings()), programme(p)); self.act(a, move |e| e.rec().record_past(&c, &p)); }
    fn schedule(&self, a: &Rc<App>, c: &ChannelItem, p: record::Programme) { let c = channel(c, &a.settings()); self.act(a, move |e| e.rec().schedule(&c, &p)); }
    /// The waiting or running recording of the programme that starts at `start`.
    fn cancel(&self, a: &Rc<App>, channel: i64, start: i64) {
        let r = self.rows.borrow().iter().find(|r| r.channel_id == Some(channel) && r.programme_start == Some(start) && matches!(r.status, Status::Scheduled | Status::Recording)).map(|r| (r.id, r.status)).or_else(|| self.of(channel).map(|id| (id, Status::Recording)));
        if let Some((id, st)) = r { self.act(a, move |e| if st == Status::Recording { e.rec().stop(id) } else { e.rec().cancel(id) }); }
    }
    /// What the guide's menus offer for a programme (not one that is over).
    pub fn programme_items(&self, a: &Rc<App>, c: &ChannelItem, p: &ProgrammeRow, at: (f32, f32)) -> Vec<(String, bool, Do)> {
        let (now, start, id) = (now_ms(), p.start, c.id);
        let mut l = vec![];
        if p.stop <= now { return l; }
        if self.on(a) {
            if self.marked(id, p, now) { l.push(item(if p.start <= now { "Stop Recording" } else { "Cancel Recording" }, false, move |a| a.rec.cancel(a, id, start))); }
            else { let (c, p) = (c.clone(), p.clone()); l.push(item("Record", false, move |a| if p.start <= now_ms() { a.rec.now(a, &c) } else { a.rec.schedule(a, &c, programme(&p)) })); }
            if p.id != 0 { let (c, t) = (c.clone(), p.title.clone()); l.push(item("Record Series…", false, move |a| a.rec.series(a, &c, &t, at))); }
        }
        if p.start > now {
            if self.reminders.borrow().iter().any(|r| (r.channel_id, r.programme_start) == (id, start)) { l.push(item("Cancel Reminder", false, move |a| a.rec.forget(a, id, start))); }
            else { let r = ReminderRow { id: 0, channel_id: id, programme_start: start, title: p.title.clone() }; l.push(item("Remind Me", false, move |a| {
                let (r, s) = (r.clone(), a.settings());
                a.say(format!("Reminder set: {} at {}", r.title, dated(r.programme_start, &s)));
                a.job(move |e| e.db.tx(|c| r.insert(c).map(|_| ())), |a, r| { if let Err(e) = r { a.say(e.to_string()); } a.rec.read_reminders(a); });
            })); }
        }
        l
    }
    fn series(&self, a: &Rc<App>, c: &ChannelItem, title: &str, at: (f32, f32)) {
        let rule = |any| { let r = RecordRuleRow { provider_id: c.provider_id, text: title.into(), channel_id: Some(c.id), any_channel: any, ..Default::default() }; move |a: &Rc<App>| { let r = r.clone(); a.rec.act(a, move |e| e.rec().save_rule(r)); } };
        a.open_menu(&format!("Record Series: {title}"), at, vec![item("This Channel Only", false, rule(false)), item("Any Channel", false, rule(true))]);
    }
    /// A channel's Recording menu.
    pub fn channel_menu(&self, a: &Rc<App>, c: ChannelItem, at: (f32, f32)) {
        let id = c.id;
        a.job(move |e| { let now = now_ms(); Ok::<_, Error>(window(&e.db, &[id], now, now + 86_400_000)?.remove(&id).unwrap_or_default().into_iter().filter(|p| p.stop > now).take(8).collect::<Vec<_>>()) }, move |a, r| {
            let next = match r { Ok(l) => l, Err(e) => return a.say(e.to_string()) };
            let on = next.iter().find(|p| p.start <= now_ms() && p.id != 0).cloned();
            let mut l = vec![a.rec.record_item(&c)];
            { let c = c.clone(); l.push(item("Record a Later Programme…", false, move |a| {
                if next.is_empty() { return a.say("No guide for this channel"); }
                let s = a.settings();
                let l = next.iter().map(|p| {
                    let (c, p, marked) = (c.clone(), p.clone(), a.rec.marked(c.id, p, now_ms()));
                    item(&format!("{}  {}", dated(p.start, &s), p.title), marked, move |a| if marked {
                        let start = p.start;
                        a.open_menu(&p.title, at, vec![item(if start <= now_ms() { "Stop Recording" } else { "Cancel Recording" }, false, move |a| a.rec.cancel(a, id, start)), item("Keep It", false, |_| ())]);
                    } else { a.rec.schedule(a, &c, programme(&p)) })
                }).collect();
                a.open_menu(&format!("Record on {}", c.name), at, l);
            })); }
            { let c = c.clone(); l.push(item("Record at a Set Time…", false, move |a| a.rec.timed(a, c.clone(), at))); }
            if let Some(p) = on { let c = c.clone(); l.push(item(&format!("Record Series: {}…", p.title), false, move |a| a.rec.series(a, &c, &p.title, at))); }
            a.open_menu(&format!("Recording · {}", c.name), at, l);
        });
    }
    /// Record Now, or Stop Recording while it does.
    pub fn record_item(&self, c: &ChannelItem) -> (String, bool, Do) {
        let c = c.clone();
        match self.of(c.id) { Some(r) => item("Stop Recording", false, move |a| a.rec.stop(a, r)), None => item("Record Now", false, move |a| a.rec.now(a, &c)) }
    }
    /// Without the guide: the start first, then how long.
    fn timed(&self, a: &Rc<App>, c: ChannelItem, at: (f32, f32)) {
        let (s, half) = (a.settings(), 30 * MIN);
        a.open_menu("Start Recording At", at, (1..=48).map(|i| {
            let (t, c) = (now_ms() / half * half + i * half, c.clone());
            item(&dated(t, &s), false, move |a| {
                let l = [30, 60, 90, 120, 180, 240, 360].map(|m| { let c = c.clone(); item(&crate::vod::length(m * MIN), false, move |a| a.rec.schedule(a, &c, record::Programme { title: c.name.clone(), start: t, stop: t + m * MIN, ..Default::default() })) });
                a.open_menu(&format!("From {}, Record For", clock(t, &a.settings())), at, l.into());
            })
        }).collect());
    }

    /// A film, or an episode of a series, to a file.
    pub fn download(&self, a: &Rc<App>, x: VodItem, k: Kind, e: Option<Episode>) { self.download_unlocked(a, x, k, e, false) }
    fn download_unlocked(&self, a: &Rc<App>, x: VodItem, k: Kind, ep: Option<Episode>, allowed: bool) {
        let key = format!("v{}{}", k.name(), x.id);
        let (pin, y, epi) = (key.clone(), x.clone(), ep.clone());
        a.job(move |e| {
            if !allowed && e.title_needs_pin(y.category_id, &key)? { return Ok(false); }
            let (link, plot) = match &epi { Some(p) => (Some(p.stream_url.clone()), p.plot.clone()), None => (e.film(y.id)?.and_then(|m| m.stream_url), None) };
            let link = link.filter(|l| l.starts_with("http") || l.starts_with("stalker://")).ok_or_else(|| Error::data("This can't be downloaded"))?;
            let (group, title) = match &epi { Some(p) => (y.name.clone(), crate::play::episode_name(p)), None => (e.db.provider(y.provider_id)?.map_or(String::new(), |p| p.name), y.name.clone()) };
            e.rec().download(y.provider_id, &group, &title, plot, y.poster.clone(), &link)?;
            Ok::<_, Error>(true)
        }, move |a, r| match r {
            Err(e) => a.say(e.to_string()),
            Ok(true) => a.rec.tick(a),
            Ok(false) => a.play.pin(a, &pin, i64::MAX, move |a| a.rec.download_unlocked(a, x.clone(), k, ep.clone(), true)),
        });
    }

    // --- Questions ---

    /// Asked before a stream of `provider` plays: true = not now. `again` plays it if the recording is given up for it.
    pub fn blocks(&self, a: &Rc<App>, provider: i64, again: impl Fn(&Rc<App>) + 'static) -> bool {
        // Nothing runs nearly always, and then nothing is asked.
        if a.e.rec().holder(provider).is_none() { return false; }
        *self.retry.borrow_mut() = Some(Rc::new(again));
        a.e.rec().blocks(provider)
    }
    fn prompt(&self, a: &Rc<App>, p: Prompt) {
        let s = a.settings();
        match p {
            Prompt::StartsSoon { id, title, channel, deadline } => {
                let said = a.ask("Recording starts soon", vec![info(format!("Recording {title} on {channel} starts in 1 minute. Your login allows one stream, so watching will stop.")),
                    button("Record", "", "", |a| a.close_dialog()), button("Keep Watching", "", "", move |a| { a.close_dialog(); a.rec.act(a, move |e| e.rec().keep_watching(id)); })]);
                // No answer: it records, and the question goes.
                Timer::single_shot(Duration::from_millis((deadline - now_ms()).max(0) as u64), move || if let Some(a) = crate::ui::app() { a.close_one(said); });
            }
            Prompt::StopToWatch { title, ids } => {
                let keep = |a: &Rc<App>| { a.e.rec().keep_recording(); a.rec.retry.take(); };
                a.ask_with("Stop recording?", vec![info(format!("Watching needs your only connection, so recording {title} will stop. Stop recording?")), button("Keep Recording", "", "", move |a| { a.close_dialog(); keep(a); }),
                    button("Stop Recording", "", "", move |a| { a.close_dialog(); let ids = ids.clone(); a.job(move |e| e.rec().stop_to_watch(&ids), |a, _| if let Some(f) = a.rec.retry.take() { f(a); }); })], None, None, Some(Rc::new(keep)));
            }
            Prompt::StopsWatching { channel, row } => {
                a.ask(&format!("Record {channel}?"), vec![info("Recording needs your only connection, so watching will stop."), button("Record", "", "", move |a| { a.close_dialog(); let r = (*row).clone(); a.rec.act(a, move |e| e.rec().record_instead(r)); }), button("Cancel", "", "", |a| a.close_dialog())]);
            }
            Prompt::Resume { id, title } => { a.ask(&format!("Download of {title} was interrupted. Resume?"), vec![button("Resume Download", "", "", move |a| { a.close_dialog(); a.rec.act(a, move |e| e.rec().resume(id)); }), button("Not Now", "", "", |a| a.close_dialog())]); }
            Prompt::Scheduled { title, start, over } => a.say(format!("Scheduled {title}, {} {}{}", day(start), clock(start, &s), if over { ". It overlaps more recordings than your playlist allows at once." } else { "" })),
            Prompt::Notice { text, leave } => { if leave && a.win().get_full() { a.play.full(a, false); } a.say(text); }
        }
    }
    /// The window is about to close: false when recordings run and the question was put.
    pub fn may_close(&self, a: &Rc<App>) -> bool {
        let l = a.e.rec().running();
        if l.is_empty() { return true; }
        a.confirm("Stop recording and close?", &format!("{} being recorded or downloaded. What was saved so far is kept.", match &l[..] { [r] => format!("{} is", r.title), l => format!("{} things are", l.len()) }), "Close", |_| { let _ = slint::quit_event_loop(); });
        false
    }

    // --- Reminders ---

    fn read_reminders(&self, a: &Rc<App>) { a.job(|e| e.db.read(|c| all(c, "SELECT * FROM reminder", [], ReminderRow::from_row)), |a, r| if let Ok(l) = r { *a.rec.reminders.borrow_mut() = l; }); }
    fn forget(&self, a: &Rc<App>, channel: i64, start: i64) {
        self.reminders.borrow_mut().retain(|r| (r.channel_id, r.programme_start) != (channel, start));
        a.job(move |e| e.db.tx(|c| c.execute("DELETE FROM reminder WHERE channelId = ? AND programmeStart = ?", [channel, start]).map(|_| ())), |a, _| a.rec.read_reminders(a));
    }
    /// The question goes and the reminder with it; `watch` plays its channel.
    fn answer(&self, a: &Rc<App>, watch: bool) {
        let Some(d) = self.due.take() else { return };
        a.close_one(d.dialog);
        self.forget(a, d.r.channel_id, d.r.programme_start);
        if let Some(c) = d.channel.filter(|_| watch) { a.play.live(a, c, true); }
    }
    /// Once a second.
    pub fn remind(&self, a: &Rc<App>) {
        let now = now_ms();
        let shown = self.due.borrow().as_ref().map(|d| (d.r.programme_start, d.by_itself));
        if let Some((start, by_itself)) = shown { if now >= start + REMIND_LATE { self.answer(a, false); } else if by_itself && now >= start { self.answer(a, true); } return; }
        if self.reminders.borrow().is_empty() { return; }
        let gone: Vec<_> = self.reminders.borrow().iter().filter(|r| now >= r.programme_start + REMIND_LATE).map(|r| (r.channel_id, r.programme_start)).collect();
        for (c, s) in gone { self.forget(a, c, s); }
        let Some(r) = first_due(&self.reminders.borrow(), now).cloned() else { return };
        *self.due.borrow_mut() = Some(Due { r: r.clone(), dialog: 0, channel: None, by_itself: false });
        let id = r.channel_id;
        a.job(move |e| channels(e, &[id]).ok().and_then(|mut l| l.pop()), move |a, c| {
            let s = a.settings();
            // Not when it was opened after the start.
            let by_itself = s.on("reminderSwitch") && c.is_some() && now_ms() < r.programme_start;
            let mut l = vec![info(format!("{} starts at {} on {}", r.title, clock(r.programme_start, &s), c.as_ref().map_or("", |c| &c.name)))];
            if by_itself { l.push(info(format!("Switches to it at {}", clock(r.programme_start, &s)))); }
            if c.is_some() { l.push(button("Watch", "", "", |a| a.rec.answer(a, true))); }
            l.push(button("Dismiss", "", "", |a| a.rec.answer(a, false)));
            let dialog = a.ask_with("Reminder", l, None, None, Some(Rc::new(|a| a.rec.answer(a, false))));
            if let Some(d) = a.rec.due.borrow_mut().as_mut() { (d.dialog, d.channel, d.by_itself) = (dialog, c, by_itself); }
        });
    }

    /// For tests.
    pub fn state(&self, a: &App) -> String {
        let s = a.settings();
        format!(" recordings=[{}] at={} empty=[{}]", self.rows.borrow().iter().map(|r| format!("{} on {}: {}", r.title, r.channel_name, Some(status(r, &s)).filter(|t| !t.is_empty()).unwrap_or("done".into()))).collect::<Vec<_>>().join("|"), self.at.get(), a.win().get_recordings_empty())
    }
}
/// For tests: a reminder for a channel's programme that begins in `s` seconds.
pub fn due(a: &Rc<App>, channel: i64, s: i64) {
    a.job(move |e| e.db.tx(|c| c.execute("INSERT INTO reminder(channelId, programmeStart, title) VALUES (?, ?, 'Soon')", [channel, now_ms() + s * 1000]).map(|_| ())), |a, r| { if let Err(e) = r { a.say(e.to_string()); } a.rec.read_reminders(a); });
}
/// For tests: what is recorded and waited for, whatever page is open.
pub fn told(a: &App) -> SharedString { format!(" recording={} marks={} reminders={}", a.rec.any(), a.rec.marks.borrow().len(), a.rec.reminders.borrow().len()).into() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn the_earliest_reminder_that_is_due() {
        let r = |start: i64| ReminderRow { id: 0, channel_id: 1, programme_start: start * MIN, title: String::new() };
        let l = [r(30), r(12), r(11), r(1)];
        let due = |now: i64| first_due(&l, now * MIN).map(|r| r.programme_start / MIN);
        assert_eq!((due(8), due(9), due(16), due(27), due(28), due(45)), (Some(1), Some(1), Some(11), None, Some(30), None));
    }
    #[test] fn a_row_says_how_it_is() {
        let s = imd_core::settings::Settings { clock_24h: true, ..Default::default() };
        let r = |st| RecordingRow { status: st, scheduled_start: 1000 * MIN, scheduled_end: 1090 * MIN, ..Default::default() };
        assert_eq!(status(&r(Status::Recording), &s), format!("Recording · ends {}", clock(1090 * MIN, &s)));
        // Begun after it had ended: from catch-up.
        assert_eq!(status(&RecordingRow { actual_start: Some(2000 * MIN), bytes: 820_400_000, ..r(Status::Recording) }, &s), "Saving from catch-up · 820 MB");
        assert_eq!(status(&RecordingRow { actual_start: Some(2000 * MIN), bytes: 1_449_000_000, vod_url: Some("x".into()), ..r(Status::Recording) }, &s), "Downloading · 1.4 GB");
        assert_eq!((status(&r(Status::Done), &s), status(&RecordingRow { reason: Some("Stopped — stream lost".into()), ..r(Status::Stopped) }, &s)), (String::new(), "Stopped — stream lost".into()));
        assert!(when(&r(Status::Scheduled), &s).ends_with(&format!("{} · {}", clock(1000 * MIN, &s), crate::vod::length(90 * MIN))));
        assert!(when(&RecordingRow { actual_start: Some(1000 * MIN), actual_end: Some(1030 * MIN), ..r(Status::Done) }, &s).ends_with(&crate::vod::length(30 * MIN)));
    }
}
