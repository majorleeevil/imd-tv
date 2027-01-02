//! What every screen uses: the app itself, work in the background, forms, questions, menus and messages.
use crate::tr::tr;
use crate::{FormRow, Look, MainWindow, MenuItem, Page, RowKind, Zone, engine::Engine, images::Images, live::Live, play::Play, record::Rec, search::Search, settings::Pages, sports::Sports, vod::Vod};
use imd_core::{merge::MergeOptions, settings::Settings};
use imd_player::Player;
use slint::{ComponentHandle, Model, ModelRc, Timer, VecModel};
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc, sync::Arc, time::{Duration, Instant}};

pub struct App {
    win: slint::Weak<MainWindow>,
    pub e: Arc<Engine>,
    pub player: Player,
    pub images: Images,
    pub home: crate::home::Home,
    pub multi: crate::multi::Multi,
    /// While other boxes can follow this computer.
    pub master: RefCell<Option<imd_core::follow::master::Master>>,
    pub live: Live,
    pub vod: Vod,
    pub more: crate::more::More,
    filled: Cell<Option<Instant>>,
    pub sports: Sports,
    pub play: Play,
    pub search: Search,
    pub rec: Rec,
    pub pages: Pages,
    /// The playlist in use.
    pub active: Cell<Option<i64>>,
    /// Every playlist's name, and its colour's place: in the order they were added.
    pub playlists: RefCell<HashMap<i64, (String, usize)>>,
    /// The last key or click.
    pub touched: Cell<Instant>,
    ping: RefCell<(Option<Instant>, String)>,
    settings: RefCell<Rc<Settings>>,
    dialogs: RefCell<Vec<Dialog>>, dialog_ids: Cell<u64>,
    menu: RefCell<Vec<Do>>,
    toast: Timer,
}

thread_local! { static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) }; }
/// The app, on the screen thread, while there is one.
pub fn app() -> Option<Rc<App>> { APP.with_borrow(Clone::clone) }
pub fn set_app(a: Option<Rc<App>>) { let _old = APP.replace(a); }
/// Runs `f` on the screen thread soon.
pub fn post(f: impl FnOnce(&Rc<App>) + Send + 'static) { let _ = slint::invoke_from_event_loop(move || { if let Some(a) = app() { f(&a); } }); }

pub type Do = Rc<dyn Fn(&Rc<App>)>;
type By = Rc<dyn Fn(&Rc<App>, i32)>;
type Edit = Rc<dyn Fn(&Rc<App>, &str)>;
/// Text being typed in a form.
pub type Text = Rc<RefCell<String>>;
pub fn text(s: impl Into<String>) -> Text { Rc::new(RefCell::new(s.into())) }

/// A line of a form, and what it does.
#[derive(Clone)]
pub struct Row { pub row: FormRow, act: Option<By>, edit: Option<Edit>, logo: Vec<String>, /** A language by its own name: not translated. */ own: bool }

fn row(kind: RowKind, title: impl Into<String>, note: impl Into<String>, value: impl Into<String>) -> Row {
    Row { row: FormRow { kind, title: title.into().into(), note: note.into().into(), value: value.into().into(), ..Default::default() }, act: None, edit: None, logo: vec![], own: false }
}
pub fn header(title: impl Into<String>) -> Row { row(RowKind::Header, title, "", "") }
/// A code to type elsewhere: large.
pub fn code(title: impl Into<String>) -> Row { row(RowKind::Header, title, "", "large") }
pub fn info(title: impl Into<String>) -> Row { row(RowKind::Info, title, "", "") }
pub fn button(title: impl Into<String>, note: impl Into<String>, value: impl Into<String>, f: impl Fn(&Rc<App>) + 'static) -> Row {
    Row { act: Some(Rc::new(move |a, by| if by == 0 { f(a) })), ..row(RowKind::Button, title, note, value) }
}
pub fn switch(title: impl Into<String>, note: impl Into<String>, on: bool, f: impl Fn(&Rc<App>, bool) + 'static) -> Row {
    let mut r = row(RowKind::Switch, title, note, "");
    r.row.on = on;
    r.act = Some(Rc::new(move |a, by| if by == 0 || (by > 0) != on { f(a, !on) }));
    r
}
/// A setting 1.5 has for something this app can't do yet. `value`: how it is meanwhile, if that says anything.
pub fn later(title: impl Into<String>, note: impl Into<String>, value: impl Into<String>) -> Row { let mut r = button(title, note, value, |a| a.say("Not in the desktop app yet")); r.row.off = true; r }
/// Left and Right step through `names`; a click or Enter shows them all.
pub fn choice(title: impl Into<String>, note: impl Into<String>, names: Vec<String>, at: usize, f: impl Fn(&Rc<App>, usize) + 'static) -> Row {
    let (title, f) = (title.into(), Rc::new(f));
    let mut r = row(RowKind::Choice, title.clone(), note, names.get(at).cloned().unwrap_or_default());
    r.act = Some(Rc::new(move |a, by| {
        if names.is_empty() { return; }
        if by != 0 { return f(a, (at as i32 + by).rem_euclid(names.len() as i32) as usize); }
        let rows = names.iter().enumerate().map(|(i, n)| { let f = f.clone(); button(n.clone(), "", if i == at { "✓" } else { "" }, move |a| { a.close_dialog(); f(a, i); }) }).map(|mut r| { r.own = title == "Language" && crate::tr::LANGS.iter().any(|l| r.row.title == l.1); r }).collect();
        a.ask_at(&title, rows, at);
    }));
    r
}
pub fn field(title: impl Into<String>, hint: impl Into<String>, secret: bool, to: &Text) -> Row {
    let mut r = row(RowKind::Field, title, hint, to.borrow().clone());
    r.row.secret = secret;
    let to = to.clone();
    r.edit = Some(Rc::new(move |_, t| *to.borrow_mut() = t.into()));
    r
}

impl Row {
    /// With the picture from `address` in front.
    pub fn pictured(mut self, address: String) -> Row { self.logo = vec![address]; self }
    /// Asks for the parental controls' PIN first, whatever has been unlocked before.
    pub fn guarded(mut self) -> Row {
        if let Some(f) = self.act.take() { self.act = Some(Rc::new(move |a, by| { let f = f.clone(); a.play.ask_always(a, move |a| f(a, by)); })); }
        self
    }
}

/// Rows, and the list the screen shows them from.
#[derive(Default)]
pub struct Form { rows: RefCell<Vec<Row>>, shown: RefCell<Rc<VecModel<FormRow>>> }
impl Form {
    /// Another page: the screen makes every row anew.
    pub fn show(&self, rows: Vec<Row>) -> ModelRc<FormRow> {
        let m = Rc::new(VecModel::from(Self::rows_of(&rows)));
        *self.rows.borrow_mut() = rows;
        *self.shown.borrow_mut() = m.clone();
        ModelRc::from(m)
    }
    /// The same page after a change: only rows that differ are drawn again, and the scroll stays.
    pub fn update(&self, rows: Vec<Row>) {
        let new = Self::rows_of(&rows);
        *self.rows.borrow_mut() = rows;
        let m = self.shown.borrow().clone();
        while m.row_count() > new.len() { m.remove(m.row_count() - 1); }
        for (i, r) in new.into_iter().enumerate() { match m.row_data(i) { None => m.push(r), Some(old) if old != r => m.set_row_data(i, r), _ => {} } }
    }
    fn rows_of(rows: &[Row]) -> Vec<FormRow> { rows.iter().enumerate().map(|(i, r)| FormRow { id: i as i32, logo: app().filter(|_| !r.logo.is_empty()).and_then(|a| a.images.get(r.logo.clone(), (160, 100))).unwrap_or_default(), title: if r.own { r.row.title.clone() } else { tr(&r.row.title).into() }, note: tr(&r.row.note).into(), value: if r.row.kind == RowKind::Field { r.row.value.clone() } else { tr(&r.row.value).into() }, ..r.row.clone() }).collect() }
    /// Pictures that came since.
    pub fn arrived(&self) { let l = self.rows.borrow().clone(); if l.iter().any(|r| !r.logo.is_empty()) { self.update(l); } }
    pub fn act(&self, a: &Rc<App>, i: i32, by: i32) { let f = self.rows.borrow().get(i as usize).and_then(|r| r.act.clone()); if let Some(f) = f { f(a, by); } }
    pub fn kind(&self, i: i32) -> Option<RowKind> { usize::try_from(i).ok().and_then(|i| Some(self.rows.borrow().get(i)?.row.kind)) }
    /// The next row that can be chosen from `at`; none at the end.
    pub fn next(&self, at: i32, by: i32) -> Option<i32> {
        let mut i = at + by;
        while let Some(k) = self.kind(i) { if !matches!(k, RowKind::Info | RowKind::Header) { return Some(i); } i += by; }
        None
    }
    pub fn first(&self) -> i32 { self.next(-1, 1).unwrap_or(-1) }
    pub fn len(&self) -> i32 { self.rows.borrow().len() as i32 }
}

struct Dialog { id: u64, title: String, form: Form, current: Cell<i32>, model: ModelRc<FormRow>, enter: Option<Do>, closed: Option<Do> }

pub fn clock(ms: i64, s: &Settings) -> String {
    use chrono::{Local, TimeZone};
    let f = if s.clock_24h { "%H:%M" } else if s.clock_12_colon { "%-I:%M%P" } else { "%-I.%M%P" };
    Local.timestamp_millis_opt(ms).single().map_or(String::new(), |t| t.format(f).to_string())
}
pub fn day(ms: i64) -> String {
    use chrono::{Local, TimeZone};
    let Some(t) = Local.timestamp_millis_opt(ms).single() else { return String::new() };
    match (t.date_naive() - Local::now().date_naive()).num_days() { 0 => tr("Today"), 1 => tr("Tomorrow"), -1 => tr("Yesterday"), _ => crate::tr::date(&t, "%a %-d %b") }
}

impl App {
    pub fn new(win: &MainWindow, e: Arc<Engine>, player: Player, images: Images) -> Rc<App> {
        let settings = RefCell::new(Rc::new(e.settings()));
        let active = Cell::new(e.providers.active().ok().flatten());
        Rc::new(App { win: win.as_weak(), player, images, active, settings, e, playlists: Default::default(), touched: Cell::new(Instant::now()), ping: Default::default(), home: Default::default(), master: Default::default(), multi: Default::default(), rec: Default::default(), live: Live::default(), vod: Vod::default(), more: Default::default(), filled: Default::default(), sports: Sports::default(), play: Play::default(), search: Search::default(), pages: Pages::default(), dialogs: Default::default(), dialog_ids: Default::default(), menu: Default::default(), toast: Default::default() })
    }
    /// Only called while the window is there: the app is taken away before it goes.
    pub fn win(&self) -> MainWindow { self.win.unwrap() }
    pub fn settings(&self) -> Rc<Settings> { self.settings.borrow().clone() }

    pub fn job<T: Send + 'static>(self: &Rc<Self>, work: impl FnOnce(&Engine) -> T + Send + 'static, done: impl FnOnce(&Rc<App>, T) + Send + 'static) {
        let e = self.e.clone();
        let r = std::thread::Builder::new().name("job".into()).spawn(move || { let t = work(&e); post(move |a| done(a, t)); });
        if let Err(e) = r { log::error!("no thread: {e}"); }
    }
    /// A change to the database, then the lists again. A failure is told.
    pub fn alter(self: &Rc<Self>, work: impl FnOnce(&Engine) -> imd_core::Result<()> + Send + 'static) {
        self.job(work, |a, r| { if let Err(e) = r { a.say(e.to_string()); } a.data_changed(); });
    }
    pub fn change(self: &Rc<Self>, f: impl FnOnce(&mut Settings)) {
        let was = self.settings();
        if let Err(e) = self.e.change(f) { self.say(e.to_string()); }
        let now = Rc::new(self.e.settings());
        *self.settings.borrow_mut() = now.clone();
        if *was != *now { self.play.options(self); self.multi.options(self); self.data_changed(); self.minute(); }
        if MergeOptions::from(&*was) != MergeOptions::from(&*now) { self.alter(|e| e.merge_again()); }
        self.pages.refresh(self);
    }
    /// The database or the settings are not what the screens were made from.
    /// The app's words in the language picked, else the computer's.
    pub fn speak(&self) {
        crate::tr::set(self.e.db.state("language").ok().flatten().as_deref().unwrap_or(&self.e.language_code));
        self.win().global::<crate::Say>().set_lang(crate::tr::at() as i32);
    }
    pub fn data_changed(self: &Rc<Self>) {
        *self.settings.borrow_mut() = Rc::new(self.e.settings());
        self.active.set(self.e.providers.active().ok().flatten());
        self.win().set_ready(self.active.get().is_some());
        let mut l: Vec<(i64, String)> = self.e.providers.in_order().unwrap_or_default().into_iter().map(|p| (p.id, p.name)).collect();
        l.sort();
        *self.playlists.borrow_mut() = l.into_iter().enumerate().map(|(i, (id, name))| (id, (name, i))).collect();
        crate::look::apply(self);
        self.told();
        self.home.reload(self);
        self.live.reload(self);
        self.vod.reload(self);
        self.sports.reload(self);
        self.search.reload(self);
        self.pages.refresh(self);
    }
    /// A playlist's name, and its colour if they are asked for.
    pub fn playlist(&self, id: i64) -> (String, slint::Color) {
        const COLOURS: [u32; 8] = [0x4FC3F7, 0xFFB300, 0x66BB6A, 0xF06292, 0xBA68C8, 0xFF7043, 0x26A69A, 0xD4E157];
        match self.playlists.borrow().get(&id) { None => Default::default(), Some((n, i)) => (n.clone(), if self.settings().on("playlistColours") { slint::Color::from_argb_encoded(0xFF00_0000 | COLOURS[i % 8]) } else { Default::default() }) }
    }
    /// Under the clock: the guide's playlist and the ping.
    pub fn told(&self) {
        let s = self.settings();
        let (name, dot) = if s.on("playlistInGuide") && self.win().get_page() == Page::Live { self.live.entry.borrow().as_ref().map(|e| e.provider).or(self.active.get()).map_or(Default::default(), |p| self.playlist(p)) } else { Default::default() };
        let ping = if s.on("showPing") { self.ping.borrow().1.clone() } else { String::new() };
        self.win().set_clock_note([name, ping].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ").into());
        self.win().set_clock_dot(dot);
    }
    /// Every half minute, when it is shown: how long Cloudflare takes to answer.
    pub fn measure(self: &Rc<Self>) {
        if !self.settings().on("showPing") || self.ping.borrow().0.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) { return; }
        self.ping.borrow_mut().0 = Some(Instant::now());
        self.job(|_| { let t = Instant::now(); std::net::TcpStream::connect_timeout(&([1, 1, 1, 1], 443).into(), Duration::from_secs(5)).ok().map(|_| t.elapsed().as_millis()) }, |a, ms| { a.ping.borrow_mut().1 = ms.map_or("No connection".into(), |n| format!("{n} ms")); a.told(); });
    }
    /// Teletext's clock.
    pub fn seconds(&self) {
        let (s, now) = (self.settings(), imd_core::now_ms());
        self.win().set_clock_seconds(if s.clock_24h { format!("{}:{:02}", clock(now, &s), now / 1000 % 60) } else { clock(now, &s) }.into());
    }
    /// Once a minute: the clock and what is on now.
    pub fn minute(self: &Rc<Self>) {
        let (s, now) = (self.settings(), imd_core::now_ms());
        let c = if !s.show_date_time { String::new() } else if s.show_date { format!("{} {}", clock(now, &s), crate::look::date(chrono::Local::now(), s.word("dateFormat"))) } else { clock(now, &s) };
        self.win().set_clock(c.into());
        self.win().set_clock_time(if s.show_date_time { clock(now, &s) } else { String::new() }.into());
        self.win().set_clock_date(if s.show_date { crate::look::date(chrono::Local::now(), s.word("dateFormat")) } else { String::new() }.into());
        self.seconds();
        self.home.reload(self);
        self.live.minute(self);
        self.play.minute(self);
        self.multi.minute(self);
    }

    /// Trending and the automatic library, once an hour or when something about them was changed.
    pub fn fill_library(self: &Rc<Self>, now: bool) {
        if !now && self.filled.get().is_some_and(|t| t.elapsed() < Duration::from_secs(3600)) { return; }
        self.filled.set(Some(Instant::now()));
        self.job(|e| e.fill_library(), |a, _| a.vod.reload(a));
    }

    pub fn say(&self, t: impl Into<String>) {
        self.win().set_toast(tr(&t.into()).into());
        self.toast.start(slint::TimerMode::SingleShot, Duration::from_secs(5), || { if let Some(a) = app() { a.win().set_toast(Default::default()); } });
    }

    /// The page the app opens on, and goes back to.
    pub fn look(&self) -> crate::Look { crate::look::look(&self.settings()) }
    pub fn base(&self) -> Page { if crate::look::tabs(&self.settings()).iter().any(|t| t.1 == Page::Home) { Page::Home } else { Page::Live } }
    pub fn go(self: &Rc<Self>, p: Page) {
        let w = self.win();
        if p == Page::Settings && self.settings().lock_settings && w.get_page() != Page::Settings && self.settings().parental_on {
            return self.play.pin(self, "settings", i64::MAX, |a| a.go_now(Page::Settings));
        }
        self.go_now(p);
    }
    fn go_now(self: &Rc<Self>, p: Page) {
        let w = self.win();
        if w.get_page() != p { self.play.forget(); }
        self.close_menu();
        self.multi.leave(self, false, false);
        self.live.let_go(self);
        w.set_full(false);
        w.set_guide_over(false);
        w.set_page(p);
        w.set_cross(false);
        w.set_zone(Zone::Main);
        w.set_details(false);
        self.vod.from.set(None);
        w.invoke_take_keys();
        self.told();
        // Films and series play on their own screen; live carries on in the corner when the guide is back.
        // Celestial Q keeps it in its column.
        if !matches!(p, Page::Live | Page::Home) && !(self.look() == Look::Q && !matches!(p, Page::Sports | Page::Search) && self.play.is_live()) { self.play.left(self); }
        match p {
            Page::Home => self.home.open(self),
            Page::Live => self.live.shown(self),
            Page::Movies => self.vod.open(self, imd_core::model::Kind::Movie),
            Page::Series => self.vod.open(self, imd_core::model::Kind::Series),
            Page::Sports => self.sports.open(self),
            Page::Recordings => self.rec.open(self),
            Page::Search => { w.set_hit_row(-1); w.invoke_type_search(); }
            Page::Settings => { w.set_zone(Zone::Rail); self.pages.open(self); }
        }
        // What was watched elsewhere since; asked of the servers now and then only.
        if matches!(p, Page::Home | Page::Movies | Page::Series) { self.job(|e| e.places_elsewhere(), |a, r| match r { Ok(true) => a.vod.progressed(a), Ok(false) => {} Err(e) => log::warn!("places elsewhere: {e}") }); }
        // Celestial Retro: the numbered categories first.
        if crate::keys::bars(self) { crate::keys::categories(self); }
    }

    // --- Questions ---

    pub fn ask(self: &Rc<Self>, title: &str, rows: Vec<Row>) -> u64 { self.ask_with(title, rows, None, None, None) }
    pub fn ask_at(self: &Rc<Self>, title: &str, rows: Vec<Row>, at: usize) { self.ask_with(title, rows, Some(at as i32), None, None); }
    /// `enter` runs on Enter in a field, `closed` when it is left without an answer. Gives what
    /// [`App::tell_in`] and [`App::close_one`] need, for work that may outlast the question.
    pub fn ask_with(self: &Rc<Self>, title: &str, rows: Vec<Row>, at: Option<i32>, enter: Option<Do>, closed: Option<Do>) -> u64 {
        if let Some(d) = self.dialogs.borrow().last() { d.current.set(self.win().get_dialog_current()); }
        let form = Form::default();
        let model = form.show(rows);
        let at = at.unwrap_or_else(|| form.first());
        let id = self.dialog_ids.get() + 1;
        self.dialog_ids.set(id);
        self.dialogs.borrow_mut().push(Dialog { id, title: title.into(), form, current: Cell::new(at), model, enter, closed });
        self.show_dialog();
        id
    }
    pub fn dialog_arrived(self: &Rc<Self>) { if let Some(d) = self.dialogs.borrow().last() { d.form.arrived(); } }
    fn show_dialog(self: &Rc<Self>) {
        let w = self.win();
        w.set_dialog_typing(-1);
        let (current, field, first) = {
            let d = self.dialogs.borrow();
            let Some(d) = d.last() else { w.set_dialog(false); w.set_dialog_rows(Default::default()); return w.invoke_take_keys() };
            w.set_dialog_title(tr(&d.title).into());
            w.set_dialog_rows(d.model.clone());
            w.set_dialog(true);
            (d.current.get(), d.form.kind(d.current.get()) == Some(RowKind::Field), d.form.first())
        };
        w.set_dialog_current(current);
        // With what is said above the first row that can be chosen, such as what was typed wrong.
        w.invoke_show_dialog_row(if current == first { 0 } else { current.max(0) });
        w.invoke_take_keys();
        if field { w.set_dialog_typing(current); }
    }
    /// The same question with other rows (a message under a field, another kind of playlist).
    pub fn dialog_rows(self: &Rc<Self>, rows: Vec<Row>, at: Option<i32>) {
        {
            let mut d = self.dialogs.borrow_mut();
            let Some(d) = d.last_mut() else { return };
            d.model = d.form.show(rows);
            d.current.set(at.unwrap_or_else(|| d.form.first()));
        }
        self.show_dialog();
    }
    /// How work is going, or what came of it, in the question it began with. False when that was left meanwhile.
    pub fn tell_in(self: &Rc<Self>, id: u64, rows: Vec<Row>) -> bool {
        if self.dialogs.borrow().last().is_some_and(|d| d.id == id) { self.dialog_rows(rows, None); return true; }
        self.dialogs.borrow().iter().any(|d| d.id == id)
    }
    /// Only this question goes, whatever has been opened over it. False when it was left before.
    pub fn close_one(self: &Rc<Self>, id: u64) -> bool {
        let Some(i) = self.dialogs.borrow().iter().position(|d| d.id == id) else { return false };
        if i + 1 == self.dialogs.borrow().len() { self.close_dialog(); } else { self.dialogs.borrow_mut().remove(i); }
        true
    }
    pub fn dialog_id(&self) -> Option<u64> { self.dialogs.borrow().last().map(|d| d.id) }
    pub fn dialog_len(&self) -> i32 { self.dialogs.borrow().last().map_or(0, |d| d.form.len()) }
    pub fn close_dialog(self: &Rc<Self>) { self.dialogs.borrow_mut().pop(); self.show_dialog(); }
    /// Left without an answer.
    pub fn cancel_dialog(self: &Rc<Self>) { let d = self.dialogs.borrow_mut().pop(); self.show_dialog(); if let Some(f) = d.and_then(|d| d.closed) { f(self); } }
    pub fn close_dialogs(self: &Rc<Self>) { self.dialogs.borrow_mut().clear(); self.show_dialog(); }
    pub fn dialog_act(self: &Rc<Self>, i: i32, by: i32) { let f = self.dialogs.borrow().last().and_then(|d| d.form.rows.borrow().get(i as usize)?.act.clone()); if let Some(f) = f { f(self, by); } }
    pub fn dialog_edit(self: &Rc<Self>, i: i32, t: &str) { let f = self.dialogs.borrow().last().and_then(|d| d.form.rows.borrow().get(i as usize)?.edit.clone()); if let Some(f) = f { f(self, t); } }
    pub fn dialog_enter(self: &Rc<Self>) { let f = self.dialogs.borrow().last().and_then(|d| d.enter.clone()); match f { Some(f) => f(self), None => self.dialog_move(1) } }
    /// Up or down to the next row that can be chosen; a field takes the typing.
    pub fn dialog_move(self: &Rc<Self>, by: i32) {
        let w = self.win();
        let to = { let d = self.dialogs.borrow(); let Some(d) = d.last() else { return }; d.form.next(w.get_dialog_current(), by).map(|i| (i, d.form.kind(i) == Some(RowKind::Field))) };
        let Some((i, field)) = to else { return };
        w.set_dialog_current(i);
        w.invoke_show_dialog_row(i);
        if field { w.set_dialog_typing(i) } else { w.set_dialog_typing(-1); w.invoke_take_keys() }
    }
    pub fn confirm(self: &Rc<Self>, title: &str, about: &str, yes: &str, f: impl Fn(&Rc<App>) + 'static) {
        self.ask(title, vec![info(about), button("Cancel", "", "", |a| a.cancel_dialog()), button(yes, "", "", move |a| { a.close_dialog(); f(a); })]);
    }
    /// One line to type, shown as dots.
    pub fn prompt_secret(self: &Rc<Self>, title: &str, hint: &str, f: impl Fn(&Rc<App>, String) + 'static) { self.prompt_with(title, hint, "", true, f) }
    /// One line to type.
    pub fn prompt(self: &Rc<Self>, title: &str, hint: &str, now: &str, f: impl Fn(&Rc<App>, String) + 'static) { self.prompt_with(title, hint, now, false, f) }
    fn prompt_with(self: &Rc<Self>, title: &str, hint: &str, now: &str, secret: bool, f: impl Fn(&Rc<App>, String) + 'static) {
        let t = text(now);
        let ok: Do = { let t = t.clone(); Rc::new(move |a| { a.close_dialog(); f(a, t.borrow().trim().to_string()); }) };
        let save = ok.clone();
        self.ask_with(title, vec![field("", hint, secret, &t), button("Save", "", "", move |a| save(a)), button("Cancel", "", "", |a| a.cancel_dialog())], None, Some(ok), None);
    }

    // --- Menus ---

    pub fn open_menu(self: &Rc<Self>, title: &str, at: (f32, f32), items: Vec<(String, bool, Do)>) {
        if items.is_empty() { return; }
        let w = self.win();
        w.set_menu_title(tr(title).into());
        w.set_menu_items(ModelRc::from(Rc::new(VecModel::from(items.iter().enumerate().map(|(i, m)| MenuItem { id: i as i32, text: tr(&m.0).into(), checked: m.1, enabled: true }).collect::<Vec<_>>()))));
        *self.menu.borrow_mut() = items.into_iter().map(|m| m.2).collect();
        w.set_menu_current(0);
        w.set_menu_x(at.0);
        w.set_menu_y(at.1);
        w.set_menu(true);
        w.invoke_take_keys();
    }
    pub fn close_menu(&self) { self.win().set_menu(false); self.menu.borrow_mut().clear(); }
    pub fn menu_act(self: &Rc<Self>, i: i32) { let f = self.menu.borrow().get(i as usize).cloned(); self.close_menu(); if let Some(f) = f { f(self); } }
    pub fn menu_len(&self) -> i32 { self.menu.borrow().len() as i32 }

    /// What an update says it is doing; the last word is taken away when it ends.
    pub fn busy(t: String) { post(move |a| a.win().set_busy(tr(&t).into())); }
    /// Playlists and guides in the background.
    pub fn update(self: &Rc<Self>, all: bool, starting: bool) {
        self.job(move |e| {
            let follows = imd_core::follow::client::follow_state(&e.db).ok().flatten();
            let r: imd_core::Result<bool> = match follows {
                Some(f) if all || f.last_synced.is_none_or(|t| imd_core::now_ms() - t > 6 * 3_600_000) => e.follow(false, &App::busy).or_else(|e| { log::warn!("the TV box: {e}"); Ok(false) }),
                _ => Ok(false),
            };
            r.and_then(|copied| Ok(e.update(all, starting, &App::busy)? || copied))
        }, move |a, r| {
            a.win().set_busy(Default::default());
            match r { Ok(true) => { a.images.try_again(); a.data_changed(); } Ok(false) => {} Err(e) => a.say(e.to_string()) }
        });
    }
}

pub fn item(t: &str, on: bool, f: impl Fn(&Rc<App>) + 'static) -> (String, bool, Do) { (t.into(), on, Rc::new(f)) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn a_form_skips_what_cannot_be_chosen_and_keeps_its_rows() {
        let f = Form::default();
        let t = text("");
        let m = f.show(vec![header("H"), info("i"), switch("S", "", false, |_, _| ()), info("j"), field("F", "", false, &t)]);
        assert_eq!((f.first(), f.next(2, 1), f.next(4, 1), f.next(2, -1)), (2, Some(4), None, None));
        f.update(vec![header("H"), info("i"), switch("S", "", true, |_, _| ())]);
        assert_eq!((m.row_count(), m.row_data(2).unwrap().on), (3, true));
        assert_eq!(Form::default().first(), -1);
    }
}
