//! Multi-Watch, as 1.5's MultiWatchScreen.kt and MultiPicker.kt have it: up to four channels, films or episodes at once, each in
//! its own player. Only the one the keys are on has sound.
use crate::{MultiRow, MultiRowKind, MultiTile, feed, keys::Go, live::{Entry, put}, play::{What, numbered, player_options, trouble}, ui::{App, app, button, item, post}};
use imd_core::{db::rows::ProgrammeRow, epg::guide::window, lists::{self, ChannelItem}, now_ms};
use imd_player::{Media, Player, State, Status};
use slint::{ComponentHandle, Image, ModelRc, Timer, VecModel};
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc, sync::{Arc, mpsc::{Receiver, channel}, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};

pub const MOST: usize = 4;
const AGAIN: Duration = Duration::from_secs(10);
const GAP: f32 = 8.0;

struct Tile {
    what: What,
    key: String,
    /// Which player it has.
    slot: usize,
    /// Counts what was asked for: a slow answer to an earlier one is dropped.
    asked: u64,
    /// The player's number for its stream; 0 until it has been asked to open.
    play: u64,
    /// The copy of a merged channel that plays, and the playlist it is from.
    source: Option<i64>,
    provider: i64,
    on: Option<ProgrammeRow>,
    status: Status,
    trouble: String,
    again: Option<Instant>,
    /// mpv has to open the address itself.
    plain: bool,
    delay: Option<i64>,
}

type Back = Box<dyn Fn(&Rc<App>)>;
#[derive(Default)]
pub struct Multi {
    tiles: RefCell<Vec<Tile>>,
    players: RefCell<[Option<Player>; MOST]>,
    asked: Cell<u64>,
    /// Which tile the keys are on; the one after the last is "Add a Channel". The sound stays with the last real one.
    at: Cell<usize>,
    heard: RefCell<String>,
    /// Counts openings; the main player's connection has closed, so the tiles may open theirs.
    opened: Cell<u64>, ready: Cell<bool>,
    /// What to go on with afterwards.
    aside: RefCell<Option<Back>>,
    /// The hint goes away then.
    hint: Cell<Option<Instant>>,
    shown: Rc<VecModel<MultiTile>>, pictures: Rc<VecModel<Image>>,
    /// The panel to choose from: the categories with their names, and the open one's channels with what is on.
    entries: RefCell<Vec<(String, Entry)>>, entry: Cell<usize>, list: RefCell<Vec<ChannelItem>>, on: RefCell<HashMap<i64, ProgrammeRow>>, listed: Cell<u64>,
    rows: Rc<VecModel<MultiRow>>, row: Cell<usize>,
}

pub fn key_of(w: &What) -> Option<String> {
    match w { What::Live(c) => Some(format!("c{}", c.id)), What::Title { item, kind, episode, .. } => Some(format!("v{}{}/{}", kind.name(), item.id, episode.as_ref().map_or("", |e| &e.remote_id))), _ => None }
}
/// Where tile `i` of `n` goes on a screen of `w` by `h`: 1.5's `multiRect`.
fn rect(i: usize, n: usize, layout: &str, w: f32, h: f32) -> (f32, f32, f32, f32) {
    let k = i as f32;
    match layout {
        "PIP" if i == 0 => (0.0, 0.0, w, h),
        // Up from the bottom right corner.
        "PIP" => { let (tw, th) = (w / 4.0, w / 4.0 * 9.0 / 16.0); (w - tw - 24.0, h - 24.0 - th * k - GAP * (k - 1.0), tw, th) }
        // Two thirds of the width, not half: in a half a 16:9 picture is no larger than a tile.
        "LARGE" if n > 1 => {
            let m = n as f32;
            let side = (w - GAP * 3.0) / 3.0;
            let sh = ((h - GAP * m) / (m - 1.0)).min(side * 9.0 / 16.0);
            let top = (h - sh * (m - 1.0) - GAP * (m - 2.0)) / 2.0;
            if i == 0 { (GAP, GAP, side * 2.0, h - GAP * 2.0) } else { (GAP * 2.0 + side * 2.0, top + (k - 1.0) * (sh + GAP), side, sh) }
        }
        "STACKED" if n == 2 || n == 3 => {
            let th = (h - GAP * 3.0) / 2.0;
            let tw = if n == 3 && i > 0 { (w - GAP * 3.0) / 2.0 } else { w - GAP * 2.0 };
            (if i == 2 { GAP * 2.0 + tw } else { GAP }, if i == 0 { GAP } else { GAP * 2.0 + th }, tw, th)
        }
        _ => {
            let (cols, rows) = (if n == 1 { 1 } else { 2 }, if n <= 2 { 1 } else { 2 });
            let (tw, th) = ((w - GAP * (cols + 1) as f32) / cols as f32, (h - GAP * (rows + 1) as f32) / rows as f32);
            (GAP + (i % cols) as f32 * (tw + GAP), GAP + (i / cols) as f32 * (th + GAP), tw, th)
        }
    }
}
/// The picture's own shape, in the middle of its tile.
fn framed((x, y, w, h): (f32, f32, f32, f32)) -> (f32, f32, f32, f32) { let fw = w.min(h * 16.0 / 9.0); let fh = fw * 9.0 / 16.0; (x + (w - fw) / 2.0, y + (h - fh) / 2.0, fw, fh) }
/// "Add a Channel" has a place of its own: not in the corner layout, not with nothing chosen yet, and with two or more only if wanted.
fn has_add(n: usize, layout: &str, wanted: bool) -> bool { layout != "PIP" && n > 0 && n < MOST && (wanted || n < 2) }
/// The tile next to `i` that way: the nearest whose middle lies there. In the corner layout they lie on the first one.
fn beside(i: usize, n: usize, layout: &str, g: Go) -> Option<usize> {
    if layout == "PIP" { return match (i, g) { (0, Go::Right | Go::Down) => Some(1), (0, _) => None, (_, Go::Left) => Some(0), (_, Go::Up) => Some(i + 1), (_, Go::Down) => Some(i - 1), _ => None }.filter(|t| *t < n); }
    let middle = |i| { let r = rect(i, n, layout, 960.0, 540.0); (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0) };
    let (x, y) = middle(i);
    (0..n).filter(|t| *t != i).filter_map(|t| {
        let m = middle(t);
        let (dx, dy) = (m.0 - x, m.1 - y);
        let (along, off) = match g { Go::Left => (-dx, dy), Go::Right => (dx, dy), Go::Up => (-dy, dx), Go::Down => (dy, dx), _ => return None };
        (along > 1.0).then_some((t, along + off.abs() * 2.0))
    }).min_by(|a, b| a.1.total_cmp(&b.1)).map(|t| t.0)
}

impl Multi {
    pub fn begin(&self, a: &Rc<App>) {
        for _ in 0..MOST { self.pictures.push(Image::default()); }
        let w = a.win();
        w.set_multi_tiles(ModelRc::from(self.shown.clone()));
        w.set_multi_pictures(ModelRc::from(self.pictures.clone()));
        w.set_multi_rows(ModelRc::from(self.rows.clone()));
    }
    pub fn open(&self, a: &App) -> bool { a.win().get_multi() }

    // --- For the window's drawing ---

    pub fn player(&self, slot: usize) -> Option<Player> { self.players.borrow()[slot].clone() }
    pub fn picture(&self, slot: usize, p: Image) { self.pictures.set_vec_at(slot, p); }
    /// Where in the window player `slot` is seen.
    pub fn place(&self, a: &App, slot: usize) -> Option<(f32, f32, f32, f32)> {
        if !self.open(a) { return None; }
        let i = self.tiles.borrow().iter().position(|t| t.slot == slot && t.play != 0)?;
        let (u, t) = (a.win().get_u(), slint::Model::row_data(&*self.shown, i)?);
        Some((t.x * u, t.y * u, t.w * u, t.h * u))
    }

    // --- Opening, adding and leaving ---

    /// Opens it; the main player lets go of its stream until it closes. `panel`: to choose channels.
    pub fn show(&self, a: &Rc<App>, panel: bool) {
        let w = a.win();
        if !self.open(a) {
            a.close_menu();
            *self.aside.borrow_mut() = a.play.aside();
            let full = w.get_full();
            a.play.stop(a);
            let (done, closed) = channel();
            a.player.closed(done);
            let kept = a.play.closing();
            w.set_multi_full(full);
            w.set_multi(true);
            self.ready.set(false);
            self.at.set(0);
            self.opened.set(self.opened.get() + 1);
            let opened = self.opened.get();
            // Many logins allow one connection.
            a.job(move |_| { let _ = closed.recv_timeout(Duration::from_secs(3)); if let Some(g) = kept { g.wait(); } }, move |a, ()| {
                let m = &a.multi;
                if m.opened.get() != opened || !m.open(a) { return; }
                m.ready.set(true);
                let keys: Vec<String> = m.tiles.borrow().iter().map(|t| t.key.clone()).collect();
                for k in keys { m.play(a, k, false); }
            });
        }
        self.hint.set(Some(Instant::now() + Duration::from_secs(6)));
        self.panel(a, panel);
        w.invoke_take_keys();
        self.draw(a);
    }
    /// Adds it (a fifth replaces the last) and opens Multi-Watch.
    pub fn add(&self, a: &Rc<App>, what: What) {
        let Some(key) = key_of(&what) else { return };
        if !self.tiles.borrow().iter().any(|t| t.key == key) {
            let slot = {
                let mut l = self.tiles.borrow_mut();
                // Its player closes that stream before it opens the new one.
                let last = if l.len() >= MOST { l.pop() } else { None };
                last.map_or_else(|| (0..MOST).find(|s| l.iter().all(|t| t.slot != *s)).unwrap_or(0), |t| t.slot)
            };
            self.tiles.borrow_mut().push(Tile { what, key: key.clone(), slot, asked: 0, play: 0, source: None, provider: 0, on: None, status: Status::default(), trouble: String::new(), again: None, plain: false, delay: None });
            if self.open(a) && self.ready.get() { self.play(a, key, false); }
        }
        let panel = a.win().get_multi_panel();
        self.show(a, panel);
    }
    fn remove(&self, a: &Rc<App>, key: &str) {
        let Some(i) = self.tiles.borrow().iter().position(|t| t.key == key) else { return };
        let t = self.tiles.borrow_mut().remove(i);
        if let Some(p) = self.player(t.slot) { p.stop(); }
        self.at.set(self.at.get().min(self.tiles.borrow().len().saturating_sub(1)));
        self.hint.set(Some(Instant::now() + Duration::from_secs(6)));
        if self.tiles.borrow().is_empty() && !a.win().get_multi_panel() { return self.leave(a, true, true); }
        self.held(a);
        self.draw(a);
    }
    /// Every tile's stream ends. Gives what tells when each has.
    pub fn hush(&self, a: &App) -> Vec<Receiver<()>> {
        for t in self.tiles.borrow_mut().iter_mut() { (t.asked, t.play, t.again, t.status) = (0, 0, None, Status::default()); t.trouble.clear(); }
        a.e.tiled.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.players.borrow().iter().flatten().map(|p| { p.stop(); let (done, closed) = channel(); p.closed(done); closed }).collect()
    }
    /// `forget`: its channels go; otherwise they are there next time. `back`: what played before goes on.
    pub fn leave(&self, a: &Rc<App>, forget: bool, back: bool) {
        let w = a.win();
        if !self.open(a) { return; }
        let gone = self.hush(a);
        if forget { self.tiles.borrow_mut().clear(); }
        if !back { self.aside.take(); }
        self.opened.set(self.opened.get() + 1);
        w.set_multi(false);
        w.set_multi_panel(false);
        self.draw(a);
        w.invoke_take_keys();
        if self.aside.borrow().is_none() { return w.set_multi_full(false); }
        let opened = self.opened.get();
        a.job(move |_| for g in gone { let _ = g.recv_timeout(Duration::from_secs(3)); }, move |a, ()| {
            if a.multi.opened.get() != opened { return; }
            if let Some(f) = a.multi.aside.take().filter(|_| !a.play.anything()) { f(a); }
            // The window stays as it is until the picture fills it again.
            Timer::single_shot(Duration::from_millis(1200), move || if let Some(a) = app() && a.multi.opened.get() == opened { a.win().set_multi_full(false); });
        });
    }
    pub fn quit(&self) { for p in self.players.borrow().iter().flatten() { p.quit(); } }

    // --- Playing ---

    fn with<T>(&self, key: &str, asked: u64, f: impl FnOnce(&mut Tile) -> T) -> Option<T> { self.tiles.borrow_mut().iter_mut().find(|t| t.key == key && (asked == 0 || t.asked == asked)).map(f) }
    fn fail(&self, a: &Rc<App>, key: &str, asked: u64, text: String, again: bool) {
        let slot = self.with(key, asked, |t| { (t.play, t.trouble, t.again) = (0, text, again.then(|| Instant::now() + AGAIN)); t.slot });
        if let Some(p) = slot.and_then(|s| self.player(s)) { p.stop(); }
        self.held(a);
        self.draw(a);
    }
    /// `allowed`: the PIN was just given.
    fn play(&self, a: &Rc<App>, key: String, allowed: bool) {
        self.asked.set(self.asked.get() + 1);
        let asked = self.asked.get();
        let Some(what) = self.with(&key, 0, |t| { (t.asked, t.play, t.again) = (asked, 0, None); t.trouble.clear(); t.what.clone() }) else { return };
        self.draw(a);
        let locked = move |a: &Rc<App>, key: String, pin: String, until: i64| {
            a.multi.fail(a, &key, asked, "Locked".into(), false);
            a.play.pin(a, &pin, until, move |a| if a.multi.with(&key, asked, |_| ()).is_some() { a.multi.play(a, key.clone(), true) });
        };
        match what {
            What::Live(c) => {
                let id = c.id;
                a.job(move |e| { let on = e.on_now(id, now_ms())?; let pin = !allowed && e.channel_needs_pin(id, on.as_ref().and_then(|p| p.age_rating), &format!("c{id}"))?; Ok::<_, imd_core::Error>((on, pin)) }, move |a, r| match r {
                    Err(e) => a.multi.fail(a, &key, asked, e.to_string(), true),
                    Ok((on, pin)) => {
                        let until = on.as_ref().map_or(now_ms() + 3_600_000, |p| p.stop);
                        if a.multi.with(&key, asked, |t| t.on = on).is_none() { return; }
                        if pin { locked(a, key, format!("c{id}"), until) } else { a.multi.fetch(a, key, asked, c) }
                    }
                });
            }
            What::Title { item, kind, episode, .. } => {
                let (id, provider, category, pin) = (item.id, item.provider_id, item.category_id, format!("v{}{}", kind.name(), item.id));
                let asks = pin.clone();
                a.job(move |e| {
                    if !allowed && e.title_needs_pin(category, &asks)? { return Ok(None); }
                    let film = if episode.is_none() { e.film(id)? } else { None };
                    let part = episode.as_ref().map(|e| e.remote_id.clone()).unwrap_or_default();
                    let link = episode.map(|e| (e.stream_url, e.remote_id)).or_else(|| film.and_then(|f| Some((f.stream_url?, f.remote_id)))).ok_or_else(|| imd_core::Error::data("That film is no longer in the playlist"))?;
                    // From where it was left.
                    let at = lists::progress(&e.db, provider)?.into_iter().find(|p| p.kind == kind && p.item_id == id && p.episode == part && !p.completed).map_or(0, |p| p.position_ms);
                    Ok::<_, imd_core::Error>(Some((e.title(provider, &link.0, &link.1)?, at)))
                }, move |a, r| match r {
                    Err(e) => a.multi.fail(a, &key, asked, e.to_string(), false),
                    Ok(None) => if a.multi.with(&key, asked, |_| ()).is_some() { locked(a, key, pin, i64::MAX) },
                    Ok(Some((r, at))) => {
                        if a.multi.with(&key, asked, |_| ()).is_none() || a.multi.blocked(a, &key, asked, provider) { return; }
                        let feed = r.file.map(|(share, path)| Arc::new(feed::OnShare { share, path }) as Arc<dyn imd_player::Feed>);
                        a.multi.start(a, &key, asked, provider, None, Media { feed, url: r.url, headers: r.headers, subtitles: r.subtitles, start: at as f64 / 1000.0, ..Default::default() });
                    }
                });
            }
            _ => {}
        }
    }
    /// A recording has the only connection: the user was asked.
    fn blocked(&self, a: &Rc<App>, key: &str, asked: u64, provider: i64) -> bool {
        let k = key.to_string();
        let no = a.rec.blocks(a, provider, move |a| a.multi.play(a, k.clone(), true));
        if no { self.fail(a, key, asked, "A recording is using this playlist's connection".into(), false); }
        no
    }
    fn fetch(&self, a: &Rc<App>, key: String, asked: u64, c: ChannelItem) {
        if self.blocked(a, &key, asked, c.provider_id) { return; }
        let id = c.id;
        a.job(move |e| { let (row, r) = e.live(id)?; Ok::<_, imd_core::Error>((row, r, e.channel_delay(id)?)) }, move |a, r| match r {
            Err(e) => a.multi.fail(a, &key, asked, e.to_string(), true),
            Ok((row, ..)) if row.drm_type.is_some() => a.multi.fail(a, &key, asked, "This channel is copy-protected, which this app can't play".into(), false),
            Ok((row, r, delay)) => {
                let Some(plain) = a.multi.with(&key, asked, |t| { t.delay = delay; t.plain }) else { return };
                let mut m = Media { live: true, url: r.url.clone(), headers: r.headers.clone(), ..Default::default() };
                if !plain && feed::kind(&r, false).0 {
                    let k = key.clone();
                    let unfit: feed::Unfit = Arc::new(move |_| { let (k, c) = (k.clone(), c.clone()); post(move |a| if a.multi.with(&k, asked, |t| !std::mem::replace(&mut t.plain, true)) == Some(true) { a.multi.fetch(a, k, asked, c) }) });
                    m.feed = Some(Arc::new(feed::Straight { http: Arc::downgrade(&a.e), r, after: None, unfit }));
                }
                a.multi.start(a, &key, asked, row.provider_id, Some(row.id), m);
            }
        });
    }
    fn start(&self, a: &Rc<App>, key: &str, asked: u64, provider: i64, source: Option<i64>, m: Media) {
        let Some((slot, live)) = self.with(key, asked, |t| (t.slot, matches!(t.what, What::Live(_)))) else { return };
        if self.player(slot).is_none() {
            static TOLD: AtomicBool = AtomicBool::new(false);
            match Player::new(|| if !TOLD.swap(true, Ordering::AcqRel) { post(|a| { TOLD.store(false, Ordering::Release); a.multi.changed(a); }); }) {
                Ok(p) => self.players.borrow_mut()[slot] = Some(p),
                Err(e) => return self.fail(a, key, asked, e, false),
            }
        }
        let Some(p) = self.player(slot) else { return };
        let mut o = player_options(&a.settings(), live, &a.e.language);
        if let Some(d) = self.with(key, asked, |t| t.delay).flatten() { o.audio_delay_ms = d; }
        p.options(o);
        // Quiet until it is known to be the one heard.
        p.mute(true);
        let play = p.play(m);
        self.with(key, asked, |t| (t.play, t.provider, t.source, t.status) = (play, provider, source, Status::default()));
        self.held(a);
        self.draw(a);
        a.win().window().request_redraw();
    }
    /// The settings changed.
    pub fn options(&self, a: &Rc<App>) {
        for t in self.tiles.borrow().iter().filter(|t| t.play != 0) { if let Some(p) = self.player(t.slot) {
            let mut o = player_options(&a.settings(), matches!(t.what, What::Live(_)), &a.e.language);
            if let Some(d) = t.delay { o.audio_delay_ms = d; }
            p.options(o);
        } }
        self.draw(a);
    }
    /// The recorder counts the connections in use by these.
    fn held(&self, a: &App) { *a.e.tiled.lock().unwrap_or_else(|e| e.into_inner()) = self.tiles.borrow().iter().filter(|t| t.play != 0).map(|t| t.provider).collect(); }

    /// A player has something new to say.
    fn changed(&self, a: &Rc<App>) {
        let mut lost = vec![];
        for t in self.tiles.borrow_mut().iter_mut().filter(|t| t.play != 0) {
            let Some(s) = self.player(t.slot).map(|p| p.status()).filter(|s| s.play == t.play) else { continue };
            match s.state {
                State::Failed(w) => lost.push((t.key.clone(), t.asked, Some(w), t.what.clone(), t.source)),
                State::Ended => lost.push((t.key.clone(), t.asked, None, t.what.clone(), None)),
                _ => {}
            }
            t.status = s;
        }
        for (key, asked, why, what, source) in lost {
            match (why, what) {
                // Another copy of a merged channel may work.
                (Some(w), What::Live(c)) => if source.is_some_and(|s| a.e.picker.mark_failed(c.id, s)) { self.with(&key, asked, |t| t.play = 0); self.fetch(a, key, asked, c); } else { self.fail(a, &key, asked, trouble(w, true).into(), true) },
                (Some(w), _) => self.fail(a, &key, asked, trouble(w, false).into(), false),
                (None, _) => self.fail(a, &key, asked, "Finished".into(), false),
            }
        }
        self.draw(a);
    }
    /// Twice a second.
    pub fn tick(&self, a: &Rc<App>) {
        if !self.open(a) { return; }
        let now = Instant::now();
        let again: Vec<String> = self.tiles.borrow().iter().filter(|t| t.again.is_some_and(|x| x < now)).map(|t| t.key.clone()).collect();
        for k in again { self.play(a, k, false); }
        if self.hint.get().is_some_and(|t| t < now) { self.hint.set(None); self.draw(a); }
    }
    /// Something plays here, so the screen stays on.
    pub fn plays(&self) -> bool { self.tiles.borrow().iter().any(|t| t.play != 0) }
    /// What is on may have changed, and with it whether it may be seen.
    pub fn minute(&self, a: &Rc<App>) {
        if !self.open(a) { return; }
        let l: Vec<_> = self.tiles.borrow().iter().filter(|t| t.play != 0).filter_map(|t| match &t.what { What::Live(c) => Some((t.key.clone(), t.asked, c.id, t.on.as_ref().map(|p| p.start))), _ => None }).collect();
        a.job(move |e| l.into_iter().filter_map(|(key, asked, id, was)| {
            let on = e.on_now(id, now_ms()).ok()?;
            let pin = on.as_ref().map(|p| p.start) != was && e.channel_needs_pin(id, on.as_ref().and_then(|p| p.age_rating), &format!("c{id}")).unwrap_or(true);
            Some((key, asked, on, pin))
        }).collect::<Vec<_>>(), |a, l| {
            for (key, asked, on, pin) in l { if a.multi.with(&key, asked, |t| t.on = on).is_some() && pin { a.multi.fail(a, &key, asked, "Locked".into(), false); a.multi.play(a, key, false); } }
            a.multi.draw(a);
        });
        self.read(a);
    }

    // --- On screen ---

    fn title(a: &App, t: &Tile) -> String {
        match &t.what {
            What::Live(c) => format!("{}{}", numbered(c, &a.settings()), t.on.as_ref().map_or(String::new(), |p| format!(" · {}", p.title))),
            What::Title { item, episode, .. } => episode.as_ref().map_or(item.name.clone(), |e| format!("{} · {}", item.name, crate::play::episode_name(e))),
            _ => String::new(),
        }
    }
    pub fn draw(&self, a: &Rc<App>) {
        let w = a.win();
        if !self.open(a) { return put(&self.shown, vec![]); }
        let (s, now) = (a.settings(), now_ms());
        let (layout, l) = (s.word("multiLayout"), self.tiles.borrow());
        let u = w.get_u();
        let size = w.window().size().to_logical(w.window().scale_factor());
        let (sw, sh) = (size.width / u, size.height / u);
        let add = has_add(l.len(), layout, s.on("multiAddTile"));
        let n = l.len() + add as usize;
        self.at.set(self.at.get().min(n.saturating_sub(1)));
        if let Some(t) = l.get(self.at.get()).or(l.iter().find(|t| t.key == *self.heard.borrow())).or(l.last()) { let k = t.key.clone(); self.heard.replace(k); }
        let (volume, muted) = a.play.sound_now();
        let pip = layout == "PIP";
        let mut tiles: Vec<MultiTile> = l.iter().enumerate().map(|(i, t)| {
            let r = rect(i, n, layout, sw, sh);
            let r = if s.on("multiFrame") && !pip { framed(r) } else { r };
            let sound = *self.heard.borrow() == t.key;
            if let Some(p) = self.player(t.slot).filter(|_| t.play != 0) { p.volume(volume); p.mute(!sound || muted); }
            let seen = t.play != 0 && t.status.height > 0 && t.status.play == t.play;
            MultiTile {
                x: r.0, y: r.1, w: r.2, h: r.3, slot: t.slot as i32, name: Self::title(a, t).into(), trouble: t.trouble.as_str().into(), seen, waiting: t.trouble.is_empty() && (!seen || matches!(t.status.state, State::Opening | State::Buffering)),
                sound: sound && !muted, bare: pip && i == 0, over: pip && i > 0, framed: s.on("multiFrame") && !pip, named: s.on("multiNames"), add: false,
                done: t.on.as_ref().map_or(-1.0, |p| ((now - p.start) as f32 / (p.stop - p.start).max(1) as f32).clamp(0.0, 1.0)),
            }
        }).collect();
        if add { let r = rect(l.len(), n, layout, sw, sh); tiles.push(MultiTile { x: r.0, y: r.1, w: r.2, h: r.3, add: true, done: -1.0, ..Default::default() }); }
        put(&self.shown, tiles);
        w.set_multi_at(self.at.get() as i32);
        w.set_multi_hint(self.hint.get().is_some() && !w.get_multi_panel() && !l.is_empty() && l.len() < MOST);
        drop(l);
        if w.get_multi_panel() { self.draw_panel(a); }
    }

    // --- The panel ---

    fn panel(&self, a: &Rc<App>, on: bool) {
        let w = a.win();
        if on == w.get_multi_panel() { return; }
        w.set_multi_panel(on);
        self.at.set(0);
        if !on { return; }
        // Catch-Up is a list of programmes, not channels to watch together.
        *self.entries.borrow_mut() = a.live.categories();
        self.entry.set(self.entry.get().min(self.entries.borrow().len().saturating_sub(1)));
        self.row.set(0);
        w.invoke_show_multi_row(0.0, 0.0);
        self.load(a);
    }
    fn load(&self, a: &Rc<App>) {
        self.listed.set(self.listed.get() + 1);
        let listed = self.listed.get();
        self.list.borrow_mut().clear();
        self.on.borrow_mut().clear();
        let Some((_, en)) = self.entries.borrow().get(self.entry.get()).cloned() else { return self.draw_panel(a) };
        a.job(move |e| lists::channels(&e.db, en.provider, en.sel, &e.settings(), e.country.as_deref()), move |a, r| {
            if a.multi.listed.get() != listed { return; }
            match r { Ok(l) => { *a.multi.list.borrow_mut() = l; a.multi.draw_panel(a); a.multi.read(a); } Err(e) => a.say(e.to_string()) }
        });
    }
    /// What is on, for the panel's first channels.
    fn read(&self, a: &Rc<App>) {
        if !a.win().get_multi_panel() { return; }
        let (listed, ids) = (self.listed.get(), self.list.borrow().iter().take(200).map(|c| c.id).collect::<Vec<_>>());
        a.job(move |e| { let now = now_ms(); window(&e.db, &ids, now, now + 1).map(|m| m.into_iter().filter_map(|(id, l)| Some((id, l.into_iter().find(|p| p.start <= now && now < p.stop)?))).collect()) }, move |a, r| if a.multi.listed.get() == listed && let Ok(on) = r { *a.multi.on.borrow_mut() = on; a.multi.draw_panel(a); });
    }
    fn height(r: &MultiRow) -> f32 { match r.kind { MultiRowKind::Watch => 52.0, MultiRowKind::Heading => 26.0, MultiRowKind::Category => 42.0, MultiRowKind::Channel => if r.left == "" { 56.0 } else { 70.0 } } }
    fn draw_panel(&self, a: &Rc<App>) {
        let (now, s, l) = (now_ms(), a.settings(), self.tiles.borrow());
        let left = |p: Option<&ProgrammeRow>| p.map_or(String::new(), |p| format!("{} min left", ((p.stop - now) / 60_000).max(0)));
        let mut rows = vec![];
        if !l.is_empty() {
            rows.push(MultiRow { kind: MultiRowKind::Watch, title: format!("Watch in Multi-Watch ({})", l.len()).into(), ..Default::default() });
            rows.push(MultiRow { kind: MultiRowKind::Heading, title: "Selected".into(), ..Default::default() });
            rows.extend(l.iter().map(|t| {
                let name = match &t.what { What::Live(c) => numbered(c, &s), _ => Self::title(a, t) };
                MultiRow { kind: MultiRowKind::Channel, title: t.on.as_ref().map_or(name.as_str(), |p| &p.title).into(), name: name.into(), left: left(t.on.as_ref()).into(), chosen: true, off: false }
            }));
        }
        if let Some((name, _)) = self.entries.borrow().get(self.entry.get()) { rows.push(MultiRow { kind: MultiRowKind::Category, title: name.as_str().into(), ..Default::default() }); }
        let on = self.on.borrow();
        rows.extend(self.list.borrow().iter().map(|c| {
            let (p, chosen, name) = (on.get(&c.id), l.iter().any(|t| matches!(&t.what, What::Live(x) if x.id == c.id)), numbered(c, &s));
            MultiRow { kind: MultiRowKind::Channel, title: p.map_or(name.as_str(), |p| &p.title).into(), name: name.into(), left: left(p).into(), chosen, off: !chosen && l.len() >= MOST }
        }));
        let n = rows.len();
        put(&self.rows, rows);
        self.go(a, self.row.get().min(n.saturating_sub(1)) as i32);
    }
    fn rows(&self) -> Vec<MultiRow> { slint::Model::iter(&*self.rows).collect() }
    fn go(&self, a: &Rc<App>, i: i32) {
        let l = self.rows();
        let i = i.clamp(0, (l.len() as i32 - 1).max(0)) as usize;
        self.row.set(i);
        let w = a.win();
        w.set_multi_row(i as i32);
        let from: f32 = l[..i.min(l.len())].iter().map(Self::height).sum();
        w.invoke_show_multi_row(from, from + l.get(i).map_or(0.0, Self::height));
    }
    /// The category before or after, round the end.
    pub fn turn(&self, a: &Rc<App>, by: i32) {
        let n = self.entries.borrow().len() as i32;
        if n == 0 { return; }
        self.entry.set((self.entry.get() as i32 + by).rem_euclid(n) as usize);
        self.load(a);
        self.draw_panel(a);
    }
    /// Row `i` of the panel: watch, take out or add.
    pub fn choose(&self, a: &Rc<App>, i: i32) {
        self.row.set(i.max(0) as usize);
        let Some(r) = slint::Model::row_data(&*self.rows, i.max(0) as usize) else { return };
        let (n, i) = (self.tiles.borrow().len(), i as usize);
        // Before the list: "Watch", "Selected" and those selected; then the category.
        let head = if n == 0 { 0 } else { n + 2 };
        match r.kind {
            MultiRowKind::Watch => { self.panel(a, false); self.draw(a); }
            MultiRowKind::Channel if r.off => a.say("Four are chosen already"),
            MultiRowKind::Channel => {
                let key = if i < head { self.tiles.borrow().get(i - 2).map(|t| t.key.clone()) } else { None };
                let c = if i > head { self.list.borrow().get(i - head - 1).cloned() } else { None };
                let key = key.or_else(|| c.as_ref().map(|c| format!("c{}", c.id))).unwrap_or_default();
                if r.chosen { self.remove(a, &key) } else if let Some(c) = c { self.add(a, What::Live(c)) }
                // The rows above came or went: the highlight stays on the channel.
                let m = self.tiles.borrow().len();
                let new = if m == 0 { 0 } else { m + 2 };
                if i > head { self.go(a, (i + new) as i32 - head as i32); }
            }
            _ => {}
        }
        a.win().invoke_take_keys();
    }
    pub fn close_panel(&self, a: &Rc<App>) { if self.tiles.borrow().is_empty() { self.leave(a, true, true) } else { self.panel(a, false); self.draw(a); } }

    // --- Keys and clicks ---

    pub fn key(&self, a: &Rc<App>, g: Go, c: char) -> bool {
        let w = a.win();
        if w.get_multi_panel() {
            let (at, on) = (self.row.get() as i32, slint::Model::row_data(&*self.rows, self.row.get()).map(|r| r.kind));
            // The word "Selected" can't be chosen.
            let to = |i: i32, by: i32| { let l = self.rows(); let i = i.clamp(0, (l.len() as i32 - 1).max(0)); if l.get(i as usize).is_some_and(|r| r.kind == MultiRowKind::Heading) { i + by } else { i } };
            match g {
                Go::Back => self.close_panel(a),
                Go::Up => self.go(a, to(at - 1, -1)), Go::Down => self.go(a, to(at + 1, 1)),
                Go::PageUp => self.go(a, to(at - 6, -1)), Go::PageDown => self.go(a, to(at + 6, 1)), Go::Home => self.go(a, 0), Go::End => self.go(a, i32::MAX),
                Go::Left | Go::Right if on == Some(MultiRowKind::Category) => self.turn(a, if g == Go::Left { -1 } else { 1 }),
                Go::Enter | Go::Other(' ') => self.choose(a, at),
                _ => return false,
            }
            return true;
        }
        let n = slint::Model::row_count(&*self.shown);
        match g {
            Go::Left | Go::Right | Go::Up | Go::Down => if let Some(i) = beside(self.at.get(), n, a.settings().word("multiLayout"), g) { self.at.set(i); self.draw(a); },
            Go::Enter | Go::Other(' ') | Go::Menu => self.menu(a, self.at.get() as i32, None),
            Go::Back => self.ask_leave(a),
            _ => match c {
                'm' => a.play.mute(a), '+' | '=' => a.play.louder(a, 5), '-' => a.play.louder(a, -5),
                'f' => self.wide(a),
                '1'..='4' => { let i = c as usize - '1' as usize; if i < self.tiles.borrow().len() { self.at.set(i); self.draw(a); } }
                _ => return false,
            },
        }
        true
    }
    pub fn wide(&self, a: &Rc<App>) { let w = a.win(); w.set_multi_full(!w.get_multi_full()); }
    /// The first click brings the sound, one on the tile that has it its menu.
    pub fn click(&self, a: &Rc<App>, i: i32, at: (f32, f32)) {
        a.win().invoke_take_keys();
        let add = i as usize >= self.tiles.borrow().len();
        if add || self.at.replace(i as usize) == i as usize { return self.menu(a, i, Some(at)); }
        self.draw(a);
    }
    pub fn ask_leave(&self, a: &Rc<App>) {
        a.ask("Leave Multi-Watch?", vec![button("Close Multi-Watch", "", "", |a| { a.close_dialog(); a.multi.leave(a, true, true); }), button("Keep for Later", "", "", |a| { a.close_dialog(); a.multi.leave(a, false, true); })]);
    }
    pub fn menu(&self, a: &Rc<App>, i: i32, at: Option<(f32, f32)>) {
        self.at.set(i.max(0) as usize);
        self.draw(a);
        let l = self.tiles.borrow();
        let Some(t) = l.get(i.max(0) as usize) else { drop(l); self.panel(a, true); return self.draw(a) };
        let (s, n) = (a.settings(), l.len());
        let u = a.win().get_u();
        let at = at.unwrap_or_else(|| slint::Model::row_data(&*self.shown, i as usize).map_or((0.0, 0.0), |r| ((r.x + r.w / 2.0) * u - 160.0, (r.y + r.h / 4.0) * u)));
        let (layout, name) = (s.word("multiLayout").to_string(), match &t.what { What::Live(c) => c.name.clone(), _ => Self::title(a, t) });
        let pip = layout == "PIP";
        let turn = |yes: &str, no: &str, key: &'static str| { let on = s.on(key); item(if on { yes } else { no }, false, move |a: &Rc<App>| a.change(|s| s.set(key, !on))) };
        let mut m = vec![{ let what = t.what.clone(); item("Watch Full Screen", false, move |a| a.multi.alone(a, what.clone())) }];
        if (pip || layout == "LARGE") && i > 0 { let k = t.key.clone(); m.push(item("Make Main Picture", false, move |a| { { let mut l = a.multi.tiles.borrow_mut(); if let Some(i) = l.iter().position(|t| t.key == k) { let t = l.remove(i); l.insert(0, t); } } a.multi.at.set(0); a.multi.draw(a); })); }
        m.push(item("Layout", false, move |a| { let now = layout.clone(); a.open_menu("Layout", at, [("TILES", "Tiles"), ("STACKED", "Above and Below"), ("LARGE", "One Large"), ("PIP", "Picture in Picture")].map(|(k, n)| item(n, k == now, move |a| a.change(|s| s.set("multiLayout", k)))).into()); }));
        if !pip { m.push(turn("Frame: Around the Tile", "Frame: Around the Picture", "multiFrame")); }
        if !pip && (2..MOST).contains(&n) { m.push(turn("Hide the Add Tile", "Show the Add Tile", "multiAddTile")); }
        m.push(turn("Hide Channel Names", "Show Channel Names", "multiNames"));
        { let k = t.key.clone(); m.push(item("Remove from Multi-Watch", false, move |a| a.multi.remove(a, &k))); }
        if n < MOST { m.push(item("Add Channel", false, |a| { a.multi.panel(a, true); a.multi.draw(a); })); }
        drop(l);
        a.open_menu(&name, at, m);
    }
    /// Only this one, in the main player; a film's or episode's page, whose Play goes on where it was left.
    fn alone(&self, a: &Rc<App>, what: What) {
        match what {
            What::Live(c) => { *self.aside.borrow_mut() = Some(Box::new(move |a| a.play.live(a, c.clone(), true))); self.leave(a, false, true); }
            What::Title { item, kind, .. } => { self.leave(a, false, false); a.go(if kind == imd_core::model::Kind::Movie { crate::Page::Movies } else { crate::Page::Series }); a.vod.show(a, item, kind); }
            _ => {}
        }
    }

    /// For tests.
    pub fn state(&self, a: &Rc<App>) -> String {
        let w = a.win();
        let l: Vec<String> = slint::Model::iter(&*self.shown).map(|t| if t.add { "+".into() } else { format!("{}{}{}", t.name, if t.sound { " (sound)" } else { "" }, if !t.trouble.is_empty() { format!(" !{}", t.trouble) } else if t.waiting { " …".into() } else { " ok".into() }) }).collect();
        let near: Vec<String> = self.rows().iter().take(12).map(|r| format!("{}{}", r.title, if r.chosen { "✓" } else if r.off { "[off]" } else { "" })).collect();
        format!(" multi=[{}] tile={} wide={} hint={}{}", l.join("|"), self.at.get(), w.get_multi_full(), w.get_multi_hint(), if w.get_multi_panel() { format!(" panel=[{}] row={}", near.join("|"), self.row.get()) } else { String::new() })
    }
}
trait At { fn set_vec_at(&self, i: usize, p: Image); }
impl At for VecModel<Image> { fn set_vec_at(&self, i: usize, p: Image) { slint::Model::set_row_data(self, i, p); } }

#[cfg(test)]
mod tests {
    use super::*;
    /// 1.5's MultiWatchTest.
    #[test] fn tiles_fill_the_screen_and_never_overlap() {
        for layout in ["TILES", "STACKED", "LARGE"] { for n in 1..=4 {
            let l: Vec<_> = (0..n).map(|i| rect(i, n, layout, 960.0, 540.0)).collect();
            for (i, r) in l.iter().enumerate() {
                assert!(r.0 >= 0.0 && r.1 >= 0.0 && r.0 + r.2 <= 960.1 && r.1 + r.3 <= 540.1, "{layout} {i}/{n} {r:?}");
                for q in &l[i + 1..] { assert!(r.0 + r.2 <= q.0 + 0.1 || q.0 + q.2 <= r.0 + 0.1 || r.1 + r.3 <= q.1 + 0.1 || q.1 + q.3 <= r.1 + 0.1, "{layout} {n}: {r:?} {q:?}"); }
            }
        } }
        assert_eq!(rect(0, 1, "TILES", 960.0, 540.0), (8.0, 8.0, 944.0, 524.0));
        assert_eq!(rect(0, 3, "PIP", 960.0, 540.0), (0.0, 0.0, 960.0, 540.0));
        assert_eq!(rect(1, 3, "PIP", 960.0, 540.0), (696.0, 381.0, 240.0, 135.0));
        assert_eq!(framed((0.0, 0.0, 320.0, 400.0)), (0.0, 110.0, 320.0, 180.0));
    }
    #[test] fn the_add_tile_shows_where_there_is_room() {
        let l = |n, layout, on| has_add(n, layout, on);
        assert_eq!([l(0, "TILES", true), l(1, "TILES", false), l(2, "TILES", false), l(2, "TILES", true), l(4, "TILES", true), l(2, "PIP", true)], [false, true, false, true, false, false]);
    }
    #[test] fn arrows_go_to_the_tile_that_lies_there() {
        let b = |i, n, l, g| beside(i, n, l, g);
        assert_eq!([b(0, 4, "TILES", Go::Right), b(0, 4, "TILES", Go::Down), b(3, 4, "TILES", Go::Up), b(3, 4, "TILES", Go::Left), b(0, 4, "TILES", Go::Left)], [Some(1), Some(2), Some(1), Some(2), None]);
        assert_eq!([b(0, 3, "STACKED", Go::Down), b(2, 3, "STACKED", Go::Up), b(1, 3, "LARGE", Go::Down), b(2, 3, "LARGE", Go::Left)], [Some(1), Some(0), Some(2), Some(0)]);
        assert_eq!([b(0, 3, "PIP", Go::Right), b(1, 3, "PIP", Go::Up), b(2, 3, "PIP", Go::Up), b(2, 3, "PIP", Go::Down), b(1, 3, "PIP", Go::Left)], [Some(1), Some(2), None, Some(1), Some(0)]);
    }
}
