//! What plays: live, catch-up, films and episodes; the controls over it, where it was left, and the PIN in front of it.
use crate::tr::tr;
use crate::{feed, Osd, OsdButton, OsdCard, Playing, guide::UpModel, keys::Go, live::put, ui::{App, button, clock, field, info, item, text}};
use imd_core::{live::{Gone, shift::{self, Shift}}, db::rows::{ChannelRow, ProgrammeRow, RecordingRow}, epg::guide::{CatchUpLeft, window}, lists::{self, ChannelItem, VodItem}, merge, model::*, now_ms, parental::pin_matches, settings::{Settings, VideoAspect}, source::stream_headers::StreamRequest, tmdb::SkipPart};
use imd_player::{Aspect, Media, Options, State, Status, Track, Why};
use slint::{Image, ModelRc, SharedString, VecModel};
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc, sync::Arc, time::{Duration, Instant}};

#[derive(Clone)]
pub enum What {
    Live(ChannelItem),
    /// `links` left to try, the one playing first.
    CatchUp { channel: ChannelItem, programme: ProgrammeRow, links: Rc<Vec<StreamRequest>>, at: usize },
    /// A file on this computer, or on the server that made it.
    Recording(Box<RecordingRow>),
    /// `episodes`: the whole series, for the next one.
    Title { item: VodItem, kind: Kind, episode: Option<Episode>, episodes: Arc<Vec<Episode>> },
}

struct Now {
    what: What,
    /// The player's number for this stream; 0 until it has been asked to open.
    play: u64,
    source: Option<ChannelRow>,
    on: Option<ProgrammeRow>,
    since: Instant,
    measured: bool,
    counted: bool,
    saved: Instant,
    /// A live channel that failed is tried again then.
    again: Option<Instant>,
    trouble: String,
    /// This channel's own sound delay.
    delay: Option<i64>,
    /// The next episode was refused.
    stayed: bool,
    /// The episode's intro and recap.
    skips: Vec<SkipPart>,
    /// What live pause keeps of this channel.
    shift: Option<Arc<Shift>>,
    /// Live pause can't keep it; mpv has to open the address itself.
    plain: (bool, bool),
    /// Moved within what is kept then: the picture stays until the new one is there.
    moved: Option<Instant>,
}

#[derive(Default)]
pub struct Play {
    now: RefCell<Option<Now>>,
    /// Counts what was asked for: a slow answer to an earlier one is dropped.
    asked: Cell<u64>,
    /// The live channel asked for last, also when it was refused: up and down count from it, past a locked one.
    aimed: Cell<Option<i64>>,
    /// The channels watched, oldest first, and which of them this is.
    trail: RefCell<(Vec<ChannelItem>, usize)>,
    /// The one watched before this.
    before: RefCell<Option<ChannelItem>>,
    /// The controls go away then.
    shown: Cell<Option<Instant>>,
    digits: RefCell<(String, Option<Instant>)>,
    volume: Cell<i64>,
    muted: Cell<bool>,
    status: RefCell<Status>,
    awake: crate::awake::Awake,
    /// What the keys are on over the picture, and which one of them.
    spot: Cell<Osd>,
    at: Cell<i32>,
    /// The channel's name shows until then after a change.
    banner: Cell<Option<Instant>>,
    cards: RefCell<Vec<(ChannelItem, Option<String>)>>,
    pub up: Rc<UpModel>,
    /// How far the arrows skipped, in seconds, and when that goes away.
    skipped: Cell<(i64, Option<Instant>)>,
    stats: Cell<bool>,
    sleep: Cell<Option<Instant>>,
    /// The last kept channel's connection, until it has closed.
    closing: RefCell<Option<Arc<Gone>>>,
    /// Rewind (below 0) or fast-forward speed, and where a rewind has come to.
    scan: Cell<i32>, scan_at: Cell<i64>,
    sleep_told: Cell<bool>,
    /// How far behind live shows until then, with the controls away.
    badge: Cell<Option<Instant>>,
    shown_buttons: Rc<VecModel<OsdButton>>, shown_tools: Rc<VecModel<OsdButton>>, shown_cards: Rc<VecModel<OsdCard>>, shown_badges: Rc<VecModel<SharedString>>,
}

/// Watched long enough to count as recently watched.
const COUNTS: Duration = Duration::from_secs(10);
const AGAIN: Duration = Duration::from_secs(10);

pub fn numbered(c: &ChannelItem, s: &Settings) -> String { match c.number.filter(|_| s.show_channel_numbers) { Some(x) => format!("{x}  {}", c.name), None => c.name.clone() } }
fn hms(s: f64) -> String { let s = s.max(0.0) as i64; if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) } }

pub fn trouble(w: Why, live: bool) -> &'static str {
    match w {
        Why::Gone => if live { "This channel isn't on the server now" } else { "The server doesn't have this any more" },
        Why::Refused => "The server refused it: the login may have ended, or too many devices are watching",
        Why::NoAnswer => "The server isn't answering",
        Why::Address => "This app can't open that kind of address",
    }
}
fn language(code: &str) -> String { crate::settings::LANGUAGES.iter().find(|l| l.0 == code || l.1 == code).map_or(code.into(), |l| l.2.into()) }
fn track_name(t: &Track, n: usize) -> String {
    let l = t.language.as_deref().filter(|l| *l != "und").map(language);
    match (l, &t.title) { (Some(l), Some(x)) if !x.eq_ignore_ascii_case(&l) => format!("{l} ({x})"), (Some(l), _) => l, (None, Some(x)) => x.clone(), _ => format!("Track {}", n + 1) }
}

impl Play {
    pub fn begin(&self, a: &Rc<App>) {
        self.volume.set(a.e.number("volume", 100.0) as i64);
        self.muted.set(a.e.number("muted", 0.0) != 0.0);
        a.player.volume(self.volume.get());
        a.player.mute(self.muted.get());
        self.options(a);
        let w = a.win();
        w.set_osd_buttons(ModelRc::from(self.shown_buttons.clone()));
        w.set_osd_tools(ModelRc::from(self.shown_tools.clone()));
        w.set_osd_cards(ModelRc::from(self.shown_cards.clone()));
        w.set_osd_badges(ModelRc::from(self.shown_badges.clone()));
        w.set_osd_up(ModelRc::from(self.up.clone()));
    }
    pub fn options(&self, a: &Rc<App>) {
        let (live, delay) = self.now.borrow().as_ref().map_or((true, None), |n| (matches!(n.what, What::Live(_)), n.delay));
        let mut o = player_options(&a.settings(), live, &a.e.language);
        if let Some(d) = delay { o.audio_delay_ms = d; }
        a.player.options(o);
    }

    /// The live channel playing or being opened.
    pub fn channel(&self) -> Option<i64> { match &self.now.borrow().as_ref()?.what { What::Live(c) => Some(c.id), _ => None } }
    fn live_item(&self) -> Option<ChannelItem> { match &self.now.borrow().as_ref()?.what { What::Live(c) => Some(c.clone()), _ => None } }
    /// Where the channel before and after are counted from.
    pub fn aimed(&self) -> Option<i64> { self.aimed.get().or_else(|| self.channel()) }
    pub fn anything(&self) -> bool { self.now.borrow().is_some() }
    /// How loud, and whether the sound is off.
    pub fn sound_now(&self) -> (i64, bool) { (self.volume.get(), self.muted.get()) }
    /// What plays, to go on with after Multi-Watch: a channel live, the rest where it is now.
    #[allow(clippy::type_complexity)]
    pub fn aside(&self) -> Option<Box<dyn Fn(&Rc<App>)>> {
        let (n, full) = (self.now.borrow(), crate::ui::app()?.win().get_full());
        let at = (self.status.borrow().at * 1000.0) as i64;
        Some(match n.as_ref()?.what.clone() {
            What::Live(c) => Box::new(move |a| a.play.live(a, c.clone(), full)),
            What::CatchUp { channel, programme, .. } => Box::new(move |a| a.play.catch_up(a, channel.clone(), programme.clone(), at)),
            What::Recording(r) => Box::new(move |a| a.play.recording(a, RecordingRow { position_ms: at, ..(*r).clone() })),
            What::Title { item, kind, episode, episodes } => Box::new(move |a| a.play.title(a, item.clone(), kind, episode.clone(), episodes.clone(), at)),
        })
    }
    /// What Multi-Watch can show of it.
    pub fn for_multi(&self) -> Option<What> { self.now.borrow().as_ref().map(|n| n.what.clone()).filter(|w| crate::multi::key_of(w).is_some()) }
    pub fn is_live(&self) -> bool { self.channel().is_some() }
    pub fn stream_text(&self, a: &Rc<App>) -> String {
        if !a.settings().on("playerTags") { return String::new(); }
        let s = self.status.borrow();
        if s.height == 0 { return String::new(); }
        let sound = s.audio.iter().find(|t| t.on).and_then(|t| t.codec.clone()).unwrap_or_default().to_uppercase();
        format!("{}×{}{}  {sound}", s.width, s.height, if s.fps > 1.0 { format!("  {:.0} fps", s.fps) } else { String::new() }).trim_end().into()
    }

    pub fn badges(&self) -> Vec<String> {
        let s = self.status.borrow();
        let mut l = crate::live::badges(s.height, s.fps);
        if let Some(t) = s.audio.iter().find(|t| t.on).and_then(|t| Some(match t.channels { 1 => "MONO", 2 => "STEREO", 6 => "5.1", 8 => "7.1", _ => return None })) { l.push(t.into()); }
        l
    }

    // --- Starting ---

    /// A recording plays: it takes none of a provider's connections.
    pub fn recorded(&self) -> bool { matches!(self.now.borrow().as_ref().map(|n| &n.what), Some(What::Recording(_))) }
    /// Whose stream is open now, for recordings: many logins allow one.
    fn holds(&self, a: &App, provider: i64) { a.e.watching.store(provider, std::sync::atomic::Ordering::Relaxed); }
    pub fn recording(&self, a: &Rc<App>, r: RecordingRow) {
        let Some(url) = r.location.clone() else { return };
        self.set(a, What::Recording(Box::new(r.clone())));
        self.holds(a, 0);
        let play = a.player.play(Media { own: r.server_id.is_none(), ..self.media(url, a.e.rec().server_headers(&r), r.position_ms as f64 / 1000.0) });
        if let Some(n) = self.now.borrow_mut().as_mut() { n.play = play; }
        self.full(a, true);
    }

    fn set(&self, a: &Rc<App>, what: What) -> u64 {
        self.keep_place(a, false);
        self.close_shift();
        self.asked.set(self.asked.get() + 1); self.aimed.set(None);
        let now = Instant::now();
        *self.status.borrow_mut() = Status::default();
        *self.now.borrow_mut() = Some(Now { what, play: 0, source: None, on: None, since: now, measured: false, counted: false, saved: now, again: None, trouble: String::new(), delay: None, stayed: false, skips: vec![], shift: None, plain: (false, false), moved: None });
        a.win().set_video(true);
        self.options(a);
        a.live.mark_playing(a);
        self.draw(a);
        self.asked.get()
    }
    fn failed(&self, a: &Rc<App>, asked: u64, e: imd_core::Error) { if self.asked.get() == asked { self.fail(a, e.to_string()); } }
    /// What to say in place of the picture; live tries again by itself.
    fn fail(&self, a: &Rc<App>, t: String) {
        self.keep_place(a, false);
        a.player.stop();
        self.close_shift();
        self.holds(a, 0);
        if let Some(n) = self.now.borrow_mut().as_mut() { n.again = matches!(n.what, What::Live(_)).then(|| Instant::now() + AGAIN); n.trouble = t.clone(); n.play = 0; }
        if self.is_live() { self.draw(a); if !a.win().get_full() { a.say(t); } } else { self.stop(a); a.say(t); }
    }

    /// Plays `c`; the one already playing goes full screen instead.
    pub fn live(&self, a: &Rc<App>, c: ChannelItem, full: bool) {
        if self.channel() == Some(c.id) && self.now.borrow().as_ref().is_some_and(|n| n.trouble.is_empty()) { return self.enlarge(a); }
        self.unlocked(a, c, full, false);
    }
    /// The channel in the corner goes full screen, or its programme starts again there.
    pub fn enlarge(&self, a: &Rc<App>) { if !a.win().get_full() && let Some(c) = self.live_item() && self.asked_start(a, c) { return; } self.full(a, true); }
    /// "Ask to Watch from the Start": true when the question was put.
    fn asked_start(&self, a: &Rc<App>, c: ChannelItem) -> bool {
        let s = a.settings();
        let on = self.now.borrow().as_ref().and_then(|n| n.on.clone()).filter(|p| p.id != 0 && now_ms() - p.start > 60_000);
        let Some(p) = on.filter(|_| s.on("askFromStart") && s.catch_up_on && c.archive_days.is_some()) else { return false };
        a.ask(&p.title.clone(), vec![
            button("Watch Live", "", "", |a| { a.close_dialog(); a.play.full(a, true); }),
            button("Watch from the Start", format!("Started at {}", clock(p.start, &s)), "", move |a| { a.close_dialog(); a.play.catch_up(a, c.clone(), p.clone(), 0); }),
        ]);
        true
    }
    /// The channel watched before this one; false when there was none.
    pub fn flip(&self, a: &Rc<App>) -> bool { let Some(c) = self.before.borrow().clone() else { return false }; self.unlocked(a, c, false, false); true }
    /// Back (-1) or forward (1) through the channels watched; false at the end.
    pub fn watched(&self, a: &Rc<App>, by: i32) -> bool {
        let c = { let mut t = self.trail.borrow_mut(); let Some(i) = t.1.checked_add_signed(by as isize).filter(|&i| i < t.0.len()) else { return false }; t.1 = i; t.0[i].clone() };
        self.unlocked(a, c, false, false);
        true
    }
    /// In a corner of another page. Nothing is asked: a locked channel isn't played there.
    pub fn preview(&self, a: &Rc<App>, c: ChannelItem) {
        if a.multi.open(a) { return; }
        self.asked.set(self.asked.get() + 1);
        let (asked, id) = (self.asked.get(), c.id);
        a.job(move |e| { let on = e.on_now(id, now_ms())?; let pin = e.channel_needs_pin(id, on.as_ref().and_then(|p| p.age_rating), &format!("c{id}"))?; Ok::<_, imd_core::Error>((on, pin)) }, move |a, r| {
            let p = &a.play;
            if p.asked.get() != asked { return; }
            // Nothing is asked here either.
            let taken = a.e.rec().holder(c.provider_id).is_some();
            match r { Ok((on, false)) if !taken => p.open(a, c, on, false), _ => if p.anything() { p.stop(a) } }
        });
    }
    /// `allowed`: the PIN was just given ("Every time" would ask for ever).
    fn unlocked(&self, a: &Rc<App>, c: ChannelItem, full: bool, allowed: bool) {
        self.asked.set(self.asked.get() + 1);
        let asked = self.asked.get();
        let id = c.id;
        self.aimed.set(Some(id));
        a.job(move |e| { let on = e.on_now(id, now_ms())?; let pin = !allowed && e.channel_needs_pin(id, on.as_ref().and_then(|p| p.age_rating), &format!("c{id}"))?; Ok::<_, imd_core::Error>((on, pin)) }, move |a, r| {
            let p = &a.play;
            if p.asked.get() != asked { return; }
            match r {
                Err(e) => a.say(e.to_string()),
                Ok((on, true)) => {
                    // What plays now stops first, if it is this channel: it must not be seen behind the question.
                    if p.channel() == Some(id) { p.stop(a); }
                    let until = on.map_or(now_ms() + 3_600_000, |p| p.stop);
                    p.pin(a, &format!("c{id}"), until, move |a| a.play.unlocked(a, c.clone(), full, true));
                }
                Ok((on, false)) => p.open(a, c, on, full),
            }
        });
    }
    fn open(&self, a: &Rc<App>, c: ChannelItem, on: Option<ProgrammeRow>, full: bool) {
        let (id, d) = (c.id, c.clone());
        if a.rec.blocks(a, c.provider_id, move |a| a.play.unlocked(a, d.clone(), full, true)) { return; }
        // Another page's preview leaves the guide where it is.
        if full || a.win().get_page() == crate::Page::Live { a.live.find(a, &c); }
        if let Some(b) = self.live_item().filter(|b| b.id != c.id) { *self.before.borrow_mut() = Some(b); }
        // Stepped through, it is where it was; another one follows on from here.
        { let mut t = self.trail.borrow_mut(); let at = t.1; if t.0.get(at).is_none_or(|x| x.id != c.id) { t.0.truncate(at + 1); t.0.push(c.clone()); if t.0.len() > 50 { t.0.remove(0); } t.1 = t.0.len() - 1; } }
        let asked = self.set(a, What::Live(c.clone()));
        if let Some(n) = self.now.borrow_mut().as_mut() { n.on = on; }
        if full && !a.win().get_full() && self.asked_start(a, c) {} else if full { self.full(a, true); } else if a.win().get_full() { self.banner.set(Some(self.while_shown(a))); self.draw(a); }
        self.fetch(a, id, asked);
    }
    fn fetch(&self, a: &Rc<App>, id: i64, asked: u64) {
        a.job(move |e| { e.keep("channel", id); let (row, r) = e.live(id)?; Ok::<_, imd_core::Error>((row, r, e.channel_delay(id)?)) }, move |a, r| {
            let p = &a.play;
            if p.asked.get() != asked { return; }
            match r {
                Err(e) => p.failed(a, asked, e),
                Ok((row, r, delay)) => { if let Some(n) = p.now.borrow_mut().as_mut() { n.delay = delay; } p.options(a); p.start(a, row, r); }
            }
        });
    }
    fn start(&self, a: &Rc<App>, row: ChannelRow, r: StreamRequest) {
        self.close_shift();
        self.holds(a, row.provider_id);
        let (s, asked) = (a.settings(), self.asked.get());
        let (alone, as_is) = self.now.borrow().as_ref().map_or((false, false), |n| n.plain);
        let (ts, hls) = if as_is { (false, false) } else { feed::kind(&r, s.num("timeshiftMinutes") > 0 && !alone) };
        let unfit: feed::Unfit = Arc::new(move |as_is| crate::ui::post(move |a| a.play.unfit(a, asked, as_is)));
        let after = self.closing.borrow().clone();
        let shift = (!alone && (ts || hls)).then(|| feed::begin(&s, &a.e.http, r.clone(), hls, after.clone())).flatten();
        let mut m = Media { live: true, keys: r.keys.clone(), ..self.media(r.url.clone(), r.headers.clone(), 0.0) };
        // It waits for the last connection itself, on its own thread.
        if let Some(shift) = &shift { m.feed = Some(Arc::new(feed::Kept { shift: shift.clone(), unfit })); m.after = None; }
        else if ts { m.feed = Some(Arc::new(feed::Straight { http: Arc::downgrade(&a.e), r, after, unfit })); m.after = None; }
        let play = a.player.play(m);
        if let Some(n) = self.now.borrow_mut().as_mut() { (n.play, n.source, n.again, n.shift, n.moved) = (play, Some(row), None, shift, None); }
    }
    /// Opened after the last kept channel's connection has closed.
    fn media(&self, url: String, headers: Vec<(String, String)>, start: f64) -> Media {
        let gone = self.closing.borrow().clone();
        Media { url, headers, start, after: gone.map(|g| Arc::new(move || g.wait()) as Arc<dyn Fn() + Send + Sync>), ..Default::default() }
    }

    // --- Live pause ---

    fn close_shift(&self) {
        self.scan.set(0);
        if let Some(s) = self.now.borrow_mut().as_mut().and_then(|n| n.shift.take()) { *self.closing.borrow_mut() = Some(s.close()); }
    }
    /// The last kept channel's connection.
    pub fn closing(&self) -> Option<Arc<Gone>> { self.closing.borrow().clone() }
    /// Read here it doesn't work: without live pause, or by mpv itself.
    fn unfit(&self, a: &Rc<App>, asked: u64, as_is: bool) {
        if self.asked.get() != asked { return; }
        let id = { let mut n = self.now.borrow_mut(); let Some(n) = n.as_mut().filter(|n| n.plain != (true, as_is)) else { return }; n.plain = (true, as_is); match &n.what { What::Live(c) => c.id, _ => return } };
        log::info!("live pause: not on this channel");
        self.fetch(a, id, asked);
    }
    fn shift(&self) -> Option<Arc<Shift>> { self.now.borrow().as_ref()?.shift.clone() }
    /// Where the player is in what it was given, and what it has ready, in ms.
    fn stand(&self) -> (i64, i64) { let s = self.status.borrow(); ((s.at * 1000.0) as i64, (s.ready * 1000.0) as i64) }
    /// How far behind live, and how far back it can go.
    pub fn behind(&self) -> Option<(i64, i64)> { self.shift()?.stand(self.stand().0) }
    fn shift_to(&self, a: &Rc<App>, time: i64) {
        let Some(s) = self.shift().filter(|s| s.place(time)) else { return };
        let unfit: feed::Unfit = { let asked = self.asked.get(); Arc::new(move |as_is| crate::ui::post(move |a| a.play.unfit(a, asked, as_is))) };
        let play = a.player.play(Media { live: true, feed: Some(Arc::new(feed::Kept { shift: s, unfit })), ..Default::default() });
        let paused = { let mut st = self.status.borrow_mut(); (st.at, st.ready, st.play) = (0.0, 0.0, play); st.paused };
        if paused { a.player.pause(true); }
        if let Some(n) = self.now.borrow_mut().as_mut() { (n.play, n.moved) = (play, Some(Instant::now())); }
        self.draw(a);
    }
    /// By `ms`, within what is kept; a step back from the oldest moment goes on in catch-up.
    fn shift_by(&self, a: &Rc<App>, ms: i64) {
        self.stop_scan(a);
        let Some(s) = self.shift() else { return };
        if ms < 0 && let Some((behind, most)) = self.behind() && behind >= most - 5_000 { return self.past(a, behind); }
        let (pos, ready) = self.stand();
        if let Some(t) = s.arrival(pos, ready) { self.shift_to(a, t + ms); }
        self.wake_bar(a);
    }
    pub fn go_live(&self, a: &Rc<App>) { self.stop_scan(a); self.hold(a, false); self.shift_to(a, i64::MAX); self.wake_bar(a); }
    fn hold(&self, a: &Rc<App>, on: bool) { self.status.borrow_mut().paused = on; a.player.pause(on); }
    /// The controls stay while they are used; from the keys alone only the badge shows.
    fn wake_bar(&self, a: &Rc<App>) { self.badge.set(Some(Instant::now() + Duration::from_secs(5))); if self.controls() { self.wake(a); } self.draw(a); }
    /// Rewind (-1) or fast-forward (1): 2x, then 3x, 4x. With nothing kept, back goes to catch-up.
    pub fn scan(&self, a: &Rc<App>, dir: i32) {
        if self.shift().is_none() { if dir < 0 { self.past(a, 0); } return; }
        self.set_scan(a, shift::next_scan(self.scan.get(), dir));
        self.wake_bar(a);
    }
    /// Live TV held still.
    pub fn paused(&self) -> bool { self.shift().is_some() && self.status.borrow().paused }
    fn stop_scan(&self, a: &Rc<App>) { if self.scan.replace(0) != 0 { a.player.speed(1.0); } }
    /// Forward plays faster. Back can't be played: it steps back on each tick while paused, from where the last step was meant to
    /// land, not from where it did.
    fn set_scan(&self, a: &Rc<App>, speed: i32) {
        self.scan.set(speed);
        a.player.speed(speed.max(1) as f64);
        self.hold(a, speed < 0);
        let (pos, ready) = self.stand();
        if speed < 0 { self.scan_at.set(self.shift().and_then(|s| s.arrival(pos, ready)).unwrap_or(0)); }
    }
    /// Twice a second.
    fn shift_tick(&self, a: &Rc<App>) {
        let Some(s) = self.shift() else { return };
        let (pos, ready) = self.stand();
        s.arrival(pos, ready); // notices the server's first burst
        let speed = self.scan.get();
        let Some((behind, most)) = self.behind() else { return if speed != 0 { self.set_scan(a, 0); } };
        if speed == 0 {
            // Paused for as long as is kept: goes on from there, before the picture's place is dropped.
            if self.status.borrow().paused && behind >= most - 5_000 && most > 60_000 { self.hold(a, false); self.shift_to(a, 0); }
            return;
        }
        if speed < 0 && behind >= most - 5_000 { self.set_scan(a, 0); return self.past(a, behind); }
        if speed > 0 && behind <= 4_000 + 500 * speed as i64 { return self.set_scan(a, 0); }
        if speed < 0 { self.scan_at.set(self.scan_at.get() + speed as i64 * 500); self.shift_to(a, self.scan_at.get()); }
    }
    /// Further back than is kept: catch-up of what was on then.
    fn past(&self, a: &Rc<App>, behind: i64) {
        let Some(c) = self.live_item().filter(|c| c.archive_days.is_some() && a.settings().catch_up_on) else { return };
        let (id, at) = (c.id, now_ms() - behind - 30_000);
        a.job(move |e| e.on_now(id, at), move |a, r| if let Ok(Some(p)) = r && p.id != 0 && a.play.channel() == Some(id) { let from = at - p.start; a.play.catch_up(a, c.clone(), p, from); });
    }
    pub fn catch_up(&self, a: &Rc<App>, c: ChannelItem, p: ProgrammeRow, start_ms: i64) { self.catch_up_unlocked(a, c, p, start_ms, false) }
    fn catch_up_unlocked(&self, a: &Rc<App>, c: ChannelItem, p: ProgrammeRow, start_ms: i64, allowed: bool) {
        self.asked.set(self.asked.get() + 1);
        let asked = self.asked.get();
        let (id, from, to, age, key) = (c.id, p.start, p.stop, p.age_rating, format!("c{}@{}", c.id, p.start));
        let k = key.clone();
        a.job(move |e| { if !allowed && e.channel_needs_pin(id, age, &k)? { return Ok(None); } e.catch_up(id, from, to).map(Some) }, move |a, r| {
            let me = &a.play;
            if me.asked.get() != asked { return; }
            match r {
                Err(e) => a.say(e.to_string()),
                Ok(None) => me.pin(a, &key, to, move |a| a.play.catch_up_unlocked(a, c.clone(), p.clone(), start_ms, true)),
                Ok(Some(l)) if l.is_empty() => a.say("This playlist gives no link for past programmes"),
                Ok(Some(l)) => {
                    let (d, q) = (c.clone(), p.clone());
                    if a.rec.blocks(a, c.provider_id, move |a| a.play.catch_up_unlocked(a, d.clone(), q.clone(), start_ms, true)) { return; }
                    me.holds(a, c.provider_id);
                    me.set(a, What::CatchUp { channel: c, programme: p, links: Rc::new(l), at: 0 }); me.play_link(a, start_ms as f64 / 1000.0); me.full(a, true);
                }
            }
        });
    }
    fn play_link(&self, a: &Rc<App>, start: f64) {
        let mut n = self.now.borrow_mut();
        let Some(n) = n.as_mut() else { return };
        if let What::CatchUp { links, at, .. } = &n.what && let Some(l) = links.get(*at) { n.play = a.player.play(self.media(l.url.clone(), l.headers.clone(), start)); }
    }
    pub fn title(&self, a: &Rc<App>, item: VodItem, kind: Kind, episode: Option<Episode>, episodes: Arc<Vec<Episode>>, start_ms: i64) { self.title_unlocked(a, item, kind, episode, episodes, start_ms, None, false) }
    /// From one of the links its add-ons gave.
    #[allow(clippy::too_many_arguments)]
    pub fn title_from(&self, a: &Rc<App>, item: VodItem, kind: Kind, episode: Option<Episode>, episodes: Arc<Vec<Episode>>, start_ms: i64, from: String) { self.title_unlocked(a, item, kind, episode, episodes, start_ms, Some(from), false) }
    #[allow(clippy::too_many_arguments)]
    fn title_unlocked(&self, a: &Rc<App>, item: VodItem, kind: Kind, episode: Option<Episode>, episodes: Arc<Vec<Episode>>, start_ms: i64, from: Option<String>, allowed: bool) {
        self.asked.set(self.asked.get() + 1);
        let asked = self.asked.get();
        let (id, provider, category, link) = (item.id, item.provider_id, item.category_id, from.clone().or_else(|| episode.as_ref().map(|e| e.stream_url.clone())));
        let (ep_id, name, year, part) = (episode.as_ref().map(|e| e.remote_id.clone()), item.name.clone(), item.year, episode.as_ref().map(|e| (e.season, e.number)));
        let key = format!("v{}{id}", kind.name());
        a.job(move |e| {
            if !allowed && e.title_needs_pin(category, &key)? { return Ok(None); }
            let film = if ep_id.is_none() { e.film(id)? } else { None };
            let remote = ep_id.or_else(|| Some(film.as_ref()?.remote_id.clone())).unwrap_or_default();
            let link = link.or_else(|| film?.stream_url).ok_or_else(|| imd_core::Error::data("That film is no longer in the playlist"))?;
            let mut x = e.title(provider, &link, &remote)?;
            x.subtitles.extend(e.online_subtitles(&name, year, part));
            Ok::<_, imd_core::Error>(Some(x))
        }, move |a, r| {
            let me = &a.play;
            if me.asked.get() != asked { return; }
            // After an episode: its empty screen doesn't stay when the next one can't start.
            if !matches!(r, Ok(Some(_))) && !me.anything() { me.stop(a); }
            match r {
                Err(e) => a.say(e.to_string()),
                Ok(None) => me.pin(a, &format!("v{}{id}", kind.name()), i64::MAX, move |a| a.play.title_unlocked(a, item.clone(), kind, episode.clone(), episodes.clone(), start_ms, from.clone(), true)),
                Ok(Some(r)) => {
                    let again = (item.clone(), episode.clone(), episodes.clone(), from.clone());
                    if a.rec.blocks(a, provider, move |a| a.play.title_unlocked(a, again.0.clone(), kind, again.1.clone(), again.2.clone(), start_ms, again.3.clone(), true)) { if !me.anything() { me.stop(a); } return; }
                    me.holds(a, provider);
                    let ep = episode.clone();
                    let x = item.clone();
                    let asked = me.set(a, What::Title { item, kind, episode, episodes });
                    if let Some(ep) = ep { a.job(move |e| e.intro(&x, &ep), move |a, l| if a.play.asked.get() == asked && let Some(n) = a.play.now.borrow_mut().as_mut() { n.skips = l; }); }
                    let feed = r.file.map(|(share, path)| Arc::new(crate::feed::OnShare { share, path }) as Arc<dyn imd_player::Feed>);
                    let play = a.player.play(Media { feed, subtitles: r.subtitles, ..me.media(r.url, r.headers, start_ms as f64 / 1000.0) });
                    if let Some(n) = me.now.borrow_mut().as_mut() { n.play = play; }
                    me.full(a, true);
                }
            }
        });
    }

    /// `yes` once the PIN was given. Nothing else on screen can be reached meanwhile.
    pub fn pin(&self, a: &Rc<App>, key: &str, until: i64, yes: impl Fn(&Rc<App>) + 'static) {
        let s = a.settings();
        if !s.parental_on || s.parental_pin.is_none() { return yes(a); }
        ask_pin(a, key.into(), until, false, "", Rc::new(yes));
    }

    /// The PIN even when it was given before and also while parental controls are switched off.
    pub fn ask_always(&self, a: &Rc<App>, yes: impl Fn(&Rc<App>) + 'static) { ask_pin(a, "settings".into(), 0, false, "", Rc::new(yes)); }

    // --- While it plays ---

    /// The player has something new to say.
    pub fn changed(&self, a: &Rc<App>) {
        let s = a.player.status();
        let Some((play, what)) = self.now.borrow().as_ref().map(|n| (n.play, n.what.clone())) else { return };
        if play == 0 || s.play != play { return; }
        // Moved within what live pause kept: it is the same picture, though the player says nothing of it for a moment.
        let mut s = s;
        if s.height == 0 && self.now.borrow().as_ref().is_some_and(|n| n.moved.is_some()) { let old = self.status.borrow(); (s.width, s.height, s.fps, s.audio, s.subtitles) = (old.width, old.height, old.fps, old.audio.clone(), old.subtitles.clone()); }
        *self.status.borrow_mut() = s.clone();
        match s.state {
            State::Playing if s.height > 0 => {
                let first = { let mut n = self.now.borrow_mut(); let n = n.as_mut().unwrap(); n.trouble.clear(); (!std::mem::replace(&mut n.measured, true)).then(|| n.source.as_ref().map(|c| c.stream_url.clone())).flatten() };
                if let Some(url) = first { log::info!("picture after {} ms", self.now.borrow().as_ref().map_or(0, |n| n.since.elapsed().as_millis())); let (h, f) = (s.height, s.fps.round() as i64); a.job(move |e| merge::learn(&e.db, &url, h, f), |a, r| { if let Err(e) = r { log::warn!("picture size not kept: {e}"); } a.live.hero(a); }); }
            }
            State::Failed(w) => return self.lost(a, what, w),
            State::Ended => return self.ended(a, what),
            _ => {}
        }
        self.draw(a);
    }
    fn lost(&self, a: &Rc<App>, what: What, w: Why) {
        match what {
            What::Live(c) => {
                let source = self.now.borrow().as_ref().and_then(|n| n.source.as_ref().map(|s| s.id));
                // Another copy of a merged channel may work.
                if source.is_some_and(|s| a.e.picker.mark_failed(c.id, s)) { let asked = self.asked.get(); if let Some(n) = self.now.borrow_mut().as_mut() { n.play = 0; } return self.fetch(a, c.id, asked); }
                self.fail(a, format!("{}: {}", c.name, trouble(w, true)));
            }
            What::CatchUp { ref links, at, .. } if at + 1 < links.len() => {
                if let Some(Now { what: What::CatchUp { at, .. }, .. }) = self.now.borrow_mut().as_mut() { *at += 1; }
                let from = self.status.borrow().at;
                self.play_link(a, from);
            }
            _ => self.fail(a, trouble(w, false).into()),
        }
    }
    fn ended(&self, a: &Rc<App>, what: What) {
        self.keep_place(a, true);
        if let What::Title { item, kind, episode: Some(e), episodes } = &what && a.settings().autoplay_next && let Some(next) = crate::engine::episode_after(episodes, &e.remote_id) {
            a.say(format!("Next: {}", episode_name(next)));
            // Not kept again: the one that ended is watched.
            *self.now.borrow_mut() = None;
            return self.title(a, item.clone(), *kind, Some(next.clone()), episodes.clone(), 0);
        }
        *self.now.borrow_mut() = None;
        self.stop(a);
    }
    /// Remembers where a film, episode or past programme is.
    fn keep_place(&self, a: &Rc<App>, ended: bool) {
        if let Some(f) = self.place(ended) { a.job(move |e| f(e), |a, title| { a.vod.progressed(a); if let Some((p, k, id, ep)) = title { a.job(move |e| e.left(p, k, id, &ep), |_, _| ()); } }); }
    }
    /// What writes it down, and gives the film or episode it wrote (playlist, kind, id, episode).
    #[allow(clippy::type_complexity)]
    fn place(&self, ended: bool) -> Option<Box<dyn FnOnce(&crate::engine::Engine) -> Option<(i64, Kind, i64, String)> + Send>> {
        let n = self.now.borrow();
        let n = n.as_ref().filter(|n| n.play != 0)?;
        let s = self.status.borrow();
        if s.play != n.play || s.at <= 0.0 && !ended { return None; }
        let (at, length) = ((s.at * 1000.0) as i64, (s.length * 1000.0) as i64);
        let what = match &n.what {
            What::Live(_) => return None,
            What::Recording(r) if r.id > 0 => { let (id, at) = (r.id, if ended { 0 } else { at }); return Some(Box::new(move |e: &crate::engine::Engine| { if let Err(x) = e.rec().set_position(id, at) { log::warn!("place not kept: {x}"); } None })); }
            What::Recording(_) => return None,
            What::Title { item, kind, episode, .. } => (Some((item.provider_id, *kind, item.id, episode.as_ref().map(|e| e.remote_id.clone()).unwrap_or_default())), None),
            What::CatchUp { channel, programme: p, .. } => (None, Some(CatchUpLeft { channel_id: channel.id, title: p.title.clone(), desc: p.desc.clone(), start: p.start, stop: p.stop, icon: p.icon.clone(), position_ms: at, at: now_ms() })),
        };
        Some(Box::new(move |e: &crate::engine::Engine| match what {
            (Some((p, k, id, ep)), _) => match lists::save_progress(&e.db, p, k, id, &ep, at, length, ended) { Ok(true) => Some((p, k, id, ep)), Ok(false) => None, Err(x) => { log::warn!("place not kept: {x}"); None } },
            (_, Some(c)) => { let done = ended || lists::is_watched(at, c.stop - c.start); if done || at >= lists::MIN_PROGRESS_MS { e.catch_up.lock().unwrap_or_else(|e| e.into_inner()).save(c, done); } None }
            _ => None,
        }))
    }
    /// The window is closing: written before it goes.
    pub fn quit(&self, a: &Rc<App>) {
        if let Some((p, k, id, ep)) = self.place(false).and_then(|f| f(&a.e)) {
            // A server that doesn't answer isn't waited for long.
            let (e, (told, done)) = (a.e.clone(), std::sync::mpsc::channel());
            std::thread::spawn(move || { e.left(p, k, id, &ep); let _ = told.send(()); });
            let _ = done.recv_timeout(Duration::from_secs(3));
        }
        a.e.keep("volume", self.volume.get());
        a.e.keep("muted", self.muted.get() as i32);
        self.close_shift();
        *self.now.borrow_mut() = None;
        a.player.quit();
        if let Some(g) = self.closing.take() { g.wait(); let _ = std::fs::remove_dir_all(crate::feed::folder(&a.settings())); }
    }
    pub fn stop(&self, a: &Rc<App>) {
        self.keep_place(a, false);
        self.asked.set(self.asked.get() + 1); self.aimed.set(None);
        self.close_shift();
        *self.now.borrow_mut() = None;
        a.player.stop();
        self.holds(a, 0);
        self.full(a, false);
        a.win().set_video(false);
        a.live.mark_playing(a);
        a.live.hero(a);
    }
    /// Another page is shown: nothing plays there unseen.
    pub fn left(&self, a: &Rc<App>) { if self.anything() { self.stop(a); } else { self.forget(); } }
    /// What was asked for and hasn't begun isn't wanted any more.
    pub fn forget(&self) { if !self.anything() { self.asked.set(self.asked.get() + 1); self.aimed.set(None); } }

    pub fn full(&self, a: &Rc<App>, on: bool) {
        let w = a.win();
        if on && !self.anything() { return; }
        w.set_guide_over(false);
        if w.get_full() != on { w.set_full(on); }
        if on && w.get_page() != crate::Page::Live && let Some(c) = self.live_item() { a.live.find(a, &c); }
        self.hide_controls(a);
        // Left behind live it plays on in the corner.
        if !on && self.shift().is_some() { self.stop_scan(a); self.hold(a, false); }
        if on { a.close_menu(); w.invoke_take_keys(); self.draw(a); }
        // Celestial Retro and Channel Tiles have no picture beside their channels.
        else if self.anything() && w.get_page() == crate::Page::Live && (a.look() == crate::Look::Retro || crate::look::tiled(&a.settings())) { self.stop(a); }
        // Only live has a picture outside full screen.
        else if a.win().get_page() == crate::Page::Home && self.is_live() { a.home.reload(a); }
        else if self.anything() && (!self.is_live() || w.get_page() == crate::Page::Search) { self.stop(a); } else { a.sports.back(a); }
    }
    fn while_shown(&self, a: &Rc<App>) -> Instant { Instant::now() + Duration::from_secs(a.settings().info_bar_sec.clamp(2, 30) as u64) }
    pub fn wake(&self, a: &Rc<App>) {
        if self.shown.replace(Some(self.while_shown(a))).is_none() { self.read_cards(a); self.draw(a); }
    }
    pub fn controls(&self) -> bool { self.shown.get().is_some() }
    pub fn hide_controls(&self, a: &Rc<App>) { self.shown.set(None); self.spot.set(Osd::None); self.banner.set(None); let w = a.win(); w.set_controls(false); w.set_osd(Osd::None); w.set_banner(false); }

    /// Twice a second.
    pub fn tick(&self, a: &Rc<App>) {
        let now = Instant::now();
        let plays = a.multi.plays() || self.now.borrow().as_ref().is_some_and(|n| n.trouble.is_empty()) && !self.status.borrow().paused;
        self.awake.set(if plays { Some(true) } else { (a.rec.any() && a.settings().on("keepAwake")).then_some(false) });
        if a.win().get_menu() || self.spot.get() == Osd::Guide { if self.controls() { self.shown.set(Some(self.while_shown(a))); } }
        else if self.shown.get().is_some_and(|t| t < now) && !self.status.borrow().paused { self.hide_controls(a); }
        if self.banner.get().is_some_and(|t| t < now) { self.banner.set(None); }
        if self.skipped.get().1.is_some_and(|t| t < now) { self.skipped.set((0, None)); }
        if let Some(t) = self.sleep.get() {
            if t <= now { self.sleep.set(None); a.multi.leave(a, false, false); if self.anything() { self.stop(a); } }
            else if t - now <= Duration::from_secs(60) && !self.sleep_told.replace(true) { a.say("Sleep timer: playing stops in 1 minute"); }
        }
        if self.digits.borrow().1.is_some_and(|t| t < now) { self.dial(a); }
        self.shift_tick(a);
        let mut n = self.now.borrow_mut();
        let Some(x) = n.as_mut() else { return };
        let (mut again, mut count, mut save) = (None, None, false);
        if let What::Live(c) = &x.what {
            if x.again.is_some_and(|t| t < now) { x.again = None; again = Some(c.id); }
            if x.measured && !x.counted && x.since.elapsed() > COUNTS { x.counted = true; count = Some((c.provider_id, c.id)); }
        } else if x.saved.elapsed() > Duration::from_secs(30) { x.saved = now; save = true; }
        let shows = matches!(x.what, What::Live(_)) && x.measured && x.trouble.is_empty();
        drop(n);
        let (w, wait) = (a.win(), a.settings().num("guideTimeoutSec"));
        if shows && wait > 0 && a.touched.get().elapsed().as_secs() as i64 >= wait && w.get_page() == crate::Page::Live && !w.get_full() && !w.get_dialog() && !w.get_menu() { self.full(a, true); }
        if let Some(id) = again { self.fetch(a, id, self.asked.get()); }
        if let Some((p, id)) = count { a.job(move |e| lists::watched(&e.db, p, id), |_, r| if let Err(e) = r { log::warn!("not counted as watched: {e}") }); }
        if save { self.keep_place(a, false); }
        self.draw(a);
    }
    /// What is on may have changed, and with it whether it may be seen.
    pub fn minute(&self, a: &Rc<App>) {
        let Some(What::Live(c)) = self.now.borrow().as_ref().map(|n| n.what.clone()) else { return };
        let was = self.now.borrow().as_ref().and_then(|n| n.on.as_ref().map(|p| p.start));
        let (id, asked) = (c.id, self.asked.get());
        a.job(move |e| { let on = e.on_now(id, now_ms())?; let new = on.as_ref().map(|p| p.start) != was; let pin = new && e.channel_needs_pin(id, on.as_ref().and_then(|p| p.age_rating), &format!("c{id}"))?; Ok::<_, imd_core::Error>((on, pin)) }, move |a, r| {
            if a.play.asked.get() != asked { return; }
            if let Ok((on, pin)) = r {
                if pin { let full = a.win().get_full(); a.play.stop(a); return a.play.unlocked(a, c, full, false); }
                if let Some(n) = a.play.now.borrow_mut().as_mut() { n.on = on; }
                a.play.draw(a);
            }
        });
    }

    /// Everything the screen shows about it.
    pub fn draw(&self, a: &Rc<App>) {
        let w = a.win();
        w.set_controls(self.shown.get().is_some());
        w.set_number({ let d = self.digits.borrow(); if d.0.is_empty() { String::new() } else { format!("{}_", d.0) } }.into());
        let n = self.now.borrow();
        let Some(n) = n.as_ref() else { return w.set_now(Playing::default()) };
        let (s, st, now) = (a.settings(), self.status.borrow(), now_ms());
        let clocks = match s.word("playerClockMode") { "ALL" => true, "LIVE" => matches!(n.what, What::Live(_)), _ => false };
        w.set_player_clock(if clocks { clock(now, &s) } else { String::new() }.into());
        put(&self.shown_badges, if s.on("playerTags") { self.badges().into_iter().map(Into::into).collect() } else { vec![] });
        put(&self.shown_buttons, self.buttons(a));
        put(&self.shown_tools, self.tools());
        put(&self.shown_cards, self.cards.borrow().iter().map(|(c, t)| OsdCard { title: numbered(c, &s).into(), line: t.as_deref().unwrap_or("No guide information").into(), logo: a.images.get(imd_core::logos::shown_all(&c.logos, &s.logo_order), (160, 100)).unwrap_or_default() }).collect());
        w.set_osd(self.spot.get());
        w.set_osd_at(self.at.get());
        w.set_banner(self.banner.get().is_some());
        w.set_osd_up_there(!a.live.channels.borrow().is_empty());
        let skipped = self.skipped.get().0;
        let mut p = Playing {
            stats: st.stats.join("\n").into(), skipped: if skipped == 0 { String::new() } else if skipped < 0 { format!("« {} s", -skipped) } else { format!("{skipped} s »") }.into(), skip_back: skipped < 0,
            skip_part: skip_at(&n.skips, st.at).map_or("", |p| if p.recap { "Skip Recap" } else { "Skip Intro" }).into(), next_shade: self.offered().unwrap_or(-1.0), counts: s.autoplay_next, trouble: n.trouble.as_str().into(),
            paused: st.paused, muted: self.muted.get(), volume: self.volume.get() as f32 / 100.0, stream: self.stream_text(a).into(),
            opening: n.trouble.is_empty() && n.moved.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) && (n.play == 0 || matches!(st.state, State::Opening | State::Buffering) || st.play != n.play), ..Default::default()
        };
        let mut place = |length: f64| { p.at = hms(st.at).into(); p.length = hms(length).into(); p.done = if length > 0.0 { (st.at / length) as f32 } else { 0.0 }; p.can_seek = st.length > 0.0; };
        match &n.what {
            What::Live(c) => {
                p.live = true;
                if let Some((behind, most)) = n.shift.as_ref().and_then(|x| x.stand((st.at * 1000.0) as i64)) {
                    let (away, scan) = (st.paused || behind >= shift::AT_LIVE, self.scan.get());
                    (p.kept, p.kept_part) = (true, shift::fraction(behind, most));
                    if away { p.behind = shift::label(behind).into(); }
                    if self.shown.get().is_none() && (st.paused || scan != 0 || behind >= shift::AT_LIVE && self.badge.get().is_some_and(|t| t > Instant::now())) {
                        p.badge = format!("{}{}", if scan < 0 { format!("◀◀ {}x  ", -scan) } else if scan > 0 { format!("{scan}x ▶▶  ") } else if st.paused { "Paused  ".into() } else { String::new() }, shift::label(behind)).into();
                    }
                }
                p.title = numbered(c, &s).into();
                p.catch_up = c.archive_days.is_some() && s.catch_up_on;
                if s.on("playlistInPlayer") { let (name, dot) = a.playlist(c.provider_id); p.playlist = name.into(); p.dot = dot; }
                p.logo = a.images.get(imd_core::logos::shown_all(&c.logos, &s.logo_order), (112, 68)).unwrap_or_default();
                if let Some(o) = &n.on {
                    p.line = o.title.as_str().into();
                    if s.on("playerDescription") { p.about = o.desc.clone().unwrap_or_default().into(); }
                    (p.at, p.length) = (clock(o.start, &s).into(), clock(o.stop, &s).into());
                    p.left = format!("{} left", crate::vod::length((o.stop - now).max(0))).into();
                    p.done = (now - o.start) as f32 / (o.stop - o.start).max(1) as f32;
                    if let Some(x) = a.live.programme(c.id, o.stop) { p.next = format!("Next: {}  {}", clock(x.start, &s), x.title).into(); }
                }
            }
            What::Recording(r) => { place(st.length); p.title = r.title.as_str().into(); p.line = r.channel_name.as_str().into(); p.info = r.description.clone().unwrap_or_default().into(); }
            What::CatchUp { channel, programme, .. } => { place(if st.length > 0.0 { st.length } else { (programme.stop - programme.start) as f64 / 1000.0 }); p.title = programme.title.as_str().into(); p.line = channel.name.as_str().into(); p.info = format!("{}  ·  {}", channel.name, crate::live::times(programme, &s)).into(); }
            What::Title { item, episode, kind, .. } => {
                place(st.length);
                p.title = item.name.as_str().into();
                p.line = episode.as_ref().map_or(item.name.clone(), episode_name).into();
                p.info = [episode.as_ref().map(episode_name).unwrap_or_default(), a.vod.info(*kind, item)].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("  ·  ").into();
            }
        }
        if !p.live && st.length > 0.0 { p.ends = format!("Ends at {}", clock(now + ((st.length - st.at).max(0.0) * 1000.0 / if st.speed > 0.0 { st.speed } else { 1.0 }) as i64, &s)).into(); }
        w.set_now(p);
    }

    // --- Controls ---

    pub fn pause(&self, a: &Rc<App>) {
        if self.is_live() && self.shift().is_none() { return if a.settings().num("timeshiftMinutes") > 0 { a.say("Live pause can't keep this channel") } else { a.say("To pause live TV, switch on Live Pause: Settings › Recording & Live Pause") }; }
        self.stop_scan(a);
        self.badge.set(Some(Instant::now() + Duration::from_secs(5)));
        if self.anything() { let on = !self.status.borrow().paused; self.status.borrow_mut().paused = on; a.player.pause(on); if !self.is_live() || self.controls() { self.wake(a); } self.draw(a); }
    }
    pub fn seek(&self, a: &Rc<App>, to: f32) { if let Some((_, most)) = self.behind() { if to > 0.98 { return self.go_live(a); } self.stop_scan(a); self.shift_to(a, now_ms() - (most as f64 * (1.0 - to as f64)) as i64); return self.wake_bar(a); } let l = self.status.borrow().length; if l > 0.0 { a.player.seek_to(l * to as f64); self.wake(a); } }
    /// Back (-1) or forward (1) by the steps set.
    pub fn skip(&self, a: &Rc<App>, by: i32) {
        let s = a.settings();
        let step = |v: i64, or: i64| if v > 0 { v } else { or } as f64;
        if self.is_live() { return self.shift_by(a, if by < 0 { -step(s.skip_back_s, 30) } else { step(s.skip_forward_s, 30) } as i64 * 1000); }
        if self.status.borrow().length <= 0.0 { return; }
        let by = if by < 0 { -step(s.skip_back_s, 5) } else { step(s.skip_forward_s, 15) };
        a.player.seek_by(by);
        // With the buttons away only the distance is said, and several in a row add up.
        if self.controls() { return self.wake(a); }
        let had = self.skipped.get().0;
        self.skipped.set((if (had > 0) == (by > 0.0) { had } else { 0 } + by as i64, Some(Instant::now() + Duration::from_millis(1200))));
        self.draw(a);
    }
    pub fn set_volume(&self, a: &Rc<App>, v: i64) {
        let v = v.clamp(0, 100);
        self.volume.set(v);
        a.player.volume(v);
        if self.muted.replace(false) { a.player.mute(false); }
        if self.controls() { self.wake(a); self.draw(a); } else { a.say(format!("Volume {v}")); }
    }
    pub fn louder(&self, a: &Rc<App>, by: i64) { self.set_volume(a, self.volume.get() + by); }
    pub fn mute(&self, a: &Rc<App>) { let on = !self.muted.get(); self.muted.set(on); a.player.mute(on); a.multi.draw(a); if self.controls() { self.wake(a); self.draw(a); } else { a.say(if on { "Sound off" } else { "Sound on" }); } }
    pub fn zap(&self, a: &Rc<App>, by: i32) { if let Some(c) = a.live.beside(a, by) { self.unlocked(a, c, false, false); } }

    /// A digit of a channel number.
    pub fn digit(&self, a: &Rc<App>, d: char) {
        let full = { let mut b = self.digits.borrow_mut(); b.0.push(d); b.1 = Some(Instant::now() + Duration::from_millis(1500)); b.0.len() >= 5 };
        if !a.win().get_full() { a.say(self.digits.borrow().0.clone()); }
        if full { self.dial(a); } else { self.draw(a); }
    }
    /// The number typed so far; false when there is none.
    pub fn dial(&self, a: &Rc<App>) -> bool {
        let t = std::mem::take(&mut *self.digits.borrow_mut()).0;
        self.draw(a);
        let Ok(n) = t.parse() else { return false };
        a.live.number(a, n);
        true
    }
    pub fn undial(&self, a: &Rc<App>) -> bool { let had = !std::mem::take(&mut *self.digits.borrow_mut()).0.is_empty(); if had { self.draw(a); } had }

    /// Sound, subtitles and the picture's shape in one.
    pub fn tracks(&self, a: &Rc<App>, at: (f32, f32)) {
        let s = self.status.borrow().clone();
        let mut l = vec![];
        for (i, t) in s.audio.iter().enumerate() { let id = t.id; l.push(item(&format!("Sound: {}", track_name(t, i)), t.on, move |a| a.player.audio_track(id))); }
        l.push(item("No subtitles", !s.subtitles.iter().any(|t| t.on), |a| a.player.subtitle_track(None)));
        for (i, t) in s.subtitles.iter().enumerate() { let id = t.id; l.push(item(&format!("Subtitles: {}", track_name(t, i)), t.on, move |a| a.player.subtitle_track(Some(id)))); }
        let now = a.settings().video_aspect;
        for (v, t) in ASPECTS { l.push(item(&format!("Picture: {t}"), v == now, move |a| a.change(|s| s.video_aspect = v))); }
        a.open_menu("Sound, Subtitles and Picture", at, l);
    }
    /// 1.5's player menu (GuideMenu.Player) for a channel; for the rest what its cog has.
    pub fn menu(&self, a: &Rc<App>, at: (f32, f32)) {
        let Some(c) = self.live_item() else { return self.film_menu(a, at) };
        let (id, head) = (c.id, c.merge_head);
        let source = self.now.borrow().as_ref().and_then(|n| n.source.as_ref().map(|s| s.id));
        a.job(move |e| {
            let s = e.settings();
            let strip = e.providers.active()?.map_or(Ok(vec![]), |p| e.db.read(|c| lists::name_strip(c, p, &s)))?;
            let uhd = merge::uhd_of(&e.db, id, &strip)?;
            let uhd = if uhd.is_empty() { vec![] } else { lists::by_ids(&e.db, e.providers.active()?.unwrap_or(0), &uhd, &s)? };
            let sources = if head { merge::sources(&e.db, id)? } else { vec![] };
            Ok::<_, imd_core::Error>((uhd, sources, e.channel_delay(id)?))
        }, move |a, r| {
            if a.play.channel() != Some(id) { return; }
            let (uhd, sources, delay) = r.unwrap_or_default();
            let (p, s, st) = (&a.play, a.settings(), a.play.status.borrow().clone());
            let mut l = vec![];
            let stats = p.stats.get();
            l.push(item(if stats { "Stats for Geeks: On" } else { "Stats for Geeks: Off" }, false, move |a| { a.play.stats.set(!stats); a.player.stats(!stats); a.play.draw(a); }));
            if a.rec.on(a) { l.push(a.rec.record_item(&c)); }
            let subs = s.live_subtitles_on;
            l.push(item(if subs { "Subtitles: On" } else { "Subtitles: Off" }, false, move |a| a.change(|s| s.live_subtitles_on = !subs)));
            // Only when there is a choice.
            let mut choice = |what: &str, title: &'static str, tracks: &[Track], sound: bool| if tracks.len() > 1 {
                let tracks = tracks.to_vec();
                let on = tracks.iter().position(|t| t.on).map_or(String::new(), |i| track_name(&tracks[i], i));
                l.push(item(&format!("{what}: {on}"), false, move |a| a.open_menu(title, at, tracks.iter().enumerate().map(|(i, t)| { let id = t.id; item(&track_name(t, i), t.on, move |a| if sound { a.player.audio_track(id) } else { a.player.subtitle_track(Some(id)) }) }).collect())));
            };
            choice("Audio", "Audio", &st.audio, true);
            if subs { choice("Subtitle Track", "Subtitle Track", &st.subtitles, false); }
            let i = ASPECTS.iter().position(|x| x.0 == s.video_aspect).unwrap_or(0);
            l.push(item(&format!("Aspect Ratio: {}", ASPECTS[i].1), false, move |a| a.change(|s| s.video_aspect = ASPECTS[(i + 1) % 4].0)));
            if c.archive_days.is_some() && s.catch_up_on {
                let on = p.now.borrow().as_ref().and_then(|n| n.on.clone()).filter(|p| p.id != 0);
                if let Some(on) = on { let c = c.clone(); l.push(item("Watch from the Start", false, move |a| a.play.catch_up(a, c.clone(), on.clone(), 0))); }
                let c = c.clone();
                l.push(item("Catch-Up…", false, move |a| a.live.aired(a, c.clone())));
            }
            if !s.on("simpleMode") { let c = c.clone(); l.push(item("Add to Multi-Watch", false, move |a| a.multi.add(a, What::Live(c.clone())))); }
            if !uhd.is_empty() { l.push(item("Watch in UHD", false, move |a| if uhd.len() == 1 { a.play.switch(a, uhd[0].clone()) } else { a.open_menu("Watch in UHD", at, uhd.iter().map(|v| { let v = v.clone(); item(&v.name.clone(), false, move |a| a.play.switch(a, v.clone())) }).collect()) })); }
            if head { l.push(item("Source…", false, move |a| a.open_menu("Source", at, sources.iter().map(|x| {
                let from = if x.provider_id == c.provider_id { String::new() } else { format!(" · {}", a.playlist(x.provider_id).0) };
                let id = x.id;
                item(&format!("{}{from}", x.name), Some(id) == source, move |a| a.play.from_source(a, id))
            }).collect()))); }
            let left = p.sleep.get().map(|t| t.saturating_duration_since(Instant::now()).as_secs().div_ceil(60));
            l.push(item(&format!("Sleep Timer: {}", left.map_or("Off".into(), |m| format!("{m} min left"))), false, move |a| a.open_menu("Sleep Timer", at, std::iter::once(0).chain([15, 30, 45, 60, 90, 120]).map(|m| item(&if m == 0 { "Off".into() } else { format!("{m} minutes") }, m == 0 && left.is_none(), move |a| a.play.set_sleep(m))).collect())));
            let usual = s.audio_delay_ms;
            l.push(item(&format!("Audio Sync: {}", delay_text(delay.unwrap_or(usual))), false, move |a| {
                let steps = std::iter::once(None).chain((-20..=20).map(|n| Some(n * 50)));
                let l: Vec<_> = steps.map(|v| item(&v.map_or(format!("As in Settings ({})", delay_text(usual)), delay_text), v == delay, move |a| a.play.set_delay(a, id, v))).collect();
                let on = l.iter().position(|x| x.1).unwrap_or(0);
                a.open_menu("Audio Sync", at, l);
                a.win().set_menu_current(on as i32);
            }));
            let (pr, fav) = (c.provider_id, a.live.favourites.borrow().contains(&id));
            l.push(item(if fav { "Remove from Favourites" } else { "Add to Favourites" }, false, move |a| a.alter(move |e| lists::set_favourite(&e.db, pr, Kind::Live, id, !fav))));
            let name = c.name.clone();
            l.push(item("Add to Category…", false, move |a| a.live.groups(a, &c)));
            a.open_menu(&name, at, l);
        });
    }
    fn film_menu(&self, a: &Rc<App>, at: (f32, f32)) {
        let speed = Some(self.status.borrow().speed).filter(|s| *s > 0.0).unwrap_or(1.0);
        let name = |s: f64| if s == 1.0 { "Normal".into() } else { format!("{s}×") };
        let stats = self.stats.get();
        a.open_menu("", at, vec![
            item(&format!("Speed: {}", name(speed)), false, move |a| a.open_menu("Speed", at, [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0].map(|s| item(&name(s), s == speed, move |a| a.player.speed(s))).into())),
            item("Sound, Subtitles and Picture…", false, move |a| a.play.tracks(a, at)),
            item(if stats { "Stats for Geeks: On" } else { "Stats for Geeks: Off" }, false, move |a| { a.play.stats.set(!stats); a.player.stats(!stats); a.play.draw(a); }),
        ]);
    }
    /// Another channel while one plays full screen.
    fn switch(&self, a: &Rc<App>, c: ChannelItem) { self.unlocked(a, c, false, false); }
    /// This copy of the merged channel that plays, whatever would be picked.
    fn from_source(&self, a: &Rc<App>, source: i64) {
        let asked = self.asked.get();
        a.job(move |e| { let row = e.channel(source)?.ok_or_else(|| imd_core::Error::data("That channel is no longer in the playlist"))?; let r = e.providers.play(row.provider_id, &row.stream_url)?; Ok::<_, imd_core::Error>((row, r)) }, move |a, r| {
            if a.play.asked.get() != asked { return; }
            match r { Ok((row, r)) => a.play.start(a, row, r), Err(e) => a.play.failed(a, asked, e) }
        });
    }
    fn set_sleep(&self, minutes: u64) { self.sleep_told.set(false); self.sleep.set((minutes > 0).then(|| Instant::now() + Duration::from_secs(minutes * 60))); }
    fn set_delay(&self, a: &Rc<App>, channel: i64, ms: Option<i64>) {
        a.job(move |e| e.set_channel_delay(channel, ms), move |a, r| { match r { Ok(()) => { if let Some(n) = a.play.now.borrow_mut().as_mut() { n.delay = ms; } a.play.options(a); } Err(e) => a.say(e.to_string()) } });
    }

    // --- Over the picture ---

    /// The buttons, with the keys on the one 1.5 starts on.
    pub fn open_osd(&self, a: &Rc<App>) { self.wake(a); self.osd_open(a, Osd::Buttons); }
    pub fn osd_open(&self, a: &Rc<App>, to: Osd) {
        self.wake(a);
        if to == Osd::Guide && a.live.channels.borrow().is_empty() || to == Osd::Cards && self.cards.borrow().is_empty() { return; }
        self.spot.set(to);
        let id = if self.is_live() && self.shift().is_none() { MENU } else { PAUSE };
        self.at.set(match to { Osd::Buttons => self.buttons(a).iter().position(|b| b.id == id).unwrap_or(0) as i32, Osd::Guide => self.channel().and_then(|c| a.live.row_of(c)).unwrap_or(0), _ => 0 });
        if to == Osd::Guide { a.win().invoke_show_up(self.at.get()); }
        self.draw(a);
    }
    pub fn spot(&self) -> Osd { self.spot.get() }
    fn button(&self, id: i32, name: &str, icon: &str) -> OsdButton { OsdButton { id, name: tr(name).into(), icon: picture(icon), size: 46, ..Default::default() } }
    fn sound(&self) -> OsdButton { let m = self.muted.get(); self.button(SOUND, if m { "Sound On" } else { "Sound Off" }, if m { "muted" } else { "sound" }) }
    fn buttons(&self, a: &Rc<App>) -> Vec<OsdButton> {
        if self.is_live() {
            let mut l = vec![];
            if a.rec.on(a) && a.settings().on("recordButtons") {
                let on = self.channel().and_then(|c| a.rec.of(c)).is_some();
                l.push(OsdButton { red: true, ..self.button(RECORD, "Record Now", "record") });
                l.push(OsdButton { off: !on, ..self.button(END, "Stop Recording", "stop") });
            }
            l.push(self.button(DOWN, "Previous Channel", "down"));
            let shift = self.behind();
            if shift.is_some() {
                let (paused, scan) = (self.status.borrow().paused, self.scan.get());
                let turn = |id, name, icon, dir: i32| if scan * dir > 0 { OsdButton { id, name: SharedString::from(tr(name)), text: format!("{}x", scan.abs()).into(), size: 46, ..Default::default() } } else { self.button(id, name, icon) };
                l.push(turn(REWIND, "Rewind", "rewind", -1));
                l.push(OsdButton { size: 56, ..self.button(PAUSE, if paused { "Play" } else { "Pause" }, if paused { "play" } else { "pause" }) });
                l.push(turn(FASTER, "Fast-forward", "forward", 1));
            }
            l.push(self.button(UP, "Next Channel", "up"));
            if let Some((behind, _)) = shift {
                let paused = self.status.borrow().paused;
                // Always there, greyed at live, so the row doesn't move under the keys.
                l.push(OsdButton { id: TO_LIVE, name: tr("Go to Live").into(), text: "LIVE".into(), size: 46, off: !(paused || behind >= shift::AT_LIVE), ..Default::default() });
            }
            l.push(self.button(MENU, "Settings", "settings"));
            if !a.settings().on("simpleMode") { l.push(self.button(MULTI, "Add to Multi-Watch", "multi")); }
            l.extend([self.sound(), self.button(LEAVE, "Leave Full Screen", "leave")]);
            return l;
        }
        let s = a.settings();
        let paused = self.status.borrow().paused;
        let step = |v: i64, or: i64| if v > 0 { v } else { or }.to_string();
        let mut l = vec![
            OsdButton { text: step(s.skip_back_s, 5).into(), ..self.button(BACK, "Back", "ring-back") },
            OsdButton { size: 56, ..self.button(PAUSE, if paused { "Play" } else { "Pause" }, if paused { "play" } else { "pause" }) },
            OsdButton { text: step(s.skip_forward_s, 15).into(), ..self.button(FORWARD, "Forward", "ring-forward") },
        ];
        if self.next_episode().is_some() { l.push(self.button(NEXT, "Next Episode", "next")); }
        l
    }
    fn tools(&self) -> Vec<OsdButton> {
        if self.is_live() { return vec![]; }
        [self.sound(), self.button(TRACKS, "Sound and Subtitles", "subtitles"), self.button(MENU, "Settings", "settings"), self.button(SHAPE, "Aspect Ratio", "shape"), self.button(LEAVE, "Leave Full Screen", "leave")].map(|b| OsdButton { size: 38, ..b }).into()
    }
    pub fn press(&self, a: &Rc<App>, id: i32, at: (f32, f32)) {
        match id {
            PAUSE => self.pause(a), BACK => self.skip(a, -1), FORWARD => self.skip(a, 1), SOUND => self.mute(a), LEAVE => self.full(a, false),
            DOWN => self.zap(a, -1), UP => self.zap(a, 1),
            MENU => self.menu(a, at), TRACKS => self.tracks(a, at),
            MULTI => if let Some(w) = self.for_multi() { a.multi.add(a, w); }, REWIND => self.scan(a, -1), FASTER => self.scan(a, 1), TO_LIVE => self.go_live(a),
            RECORD => if let Some(c) = self.live_item() && a.rec.of(c.id).is_none() { a.rec.now(a, &c); },
            END => if let Some(r) = self.channel().and_then(|c| a.rec.of(c)) { a.rec.stop(a, r); },
            NEXT => { self.next_one(a); }
            SHAPE => { let i = ASPECTS.iter().position(|x| x.0 == a.settings().video_aspect).unwrap_or(0); let (v, t) = ASPECTS[(i + 1) % 4]; a.change(|s| s.video_aspect = v); a.say(format!("Aspect Ratio: {t}")); }
            _ => {}
        }
    }
    /// The keys while the buttons, the recent channels or the list are up; false: they aren't, or the key is none of theirs.
    pub fn osd_key(&self, a: &Rc<App>, g: Go) -> bool {
        let (spot, at) = (self.spot.get(), self.at.get());
        if spot == Osd::None || !self.controls() { return false; }
        self.wake(a);
        let live = self.is_live();
        let len = match spot { Osd::Buttons => self.buttons(a).len(), Osd::Tools => self.tools().len(), Osd::Cards => self.cards.borrow().len(), Osd::Guide => a.live.channels.borrow().len(), _ => 1 } as i32;
        let go = |to: i32| { self.at.set(to.clamp(0, len - 1)); if spot == Osd::Guide { a.win().invoke_reach_up(self.at.get()); } self.draw(a); };
        let here = (420.0, 260.0);
        match (spot, g) {
            (Osd::Guide, Go::Up) => go(at - 1), (Osd::Guide, Go::Down) => go(at + 1), (Osd::Guide, Go::PageUp) => go(at - 5), (Osd::Guide, Go::PageDown) => go(at + 5), (Osd::Guide, Go::Home) => go(0), (Osd::Guide, Go::End) => go(len - 1),
            (Osd::Guide, Go::Enter) => self.up_pick(a, at),
            (Osd::Guide | Osd::Cards, Go::Back) | (Osd::Cards, Go::Up) => self.osd_open(a, Osd::Buttons),
            (Osd::Cards, Go::Enter) => self.card(a, at), (Osd::Cards, Go::Menu) => self.card_menu(a, at, here),
            (Osd::Bar, Go::Left) => self.skip(a, -1), (Osd::Bar, Go::Right) => self.skip(a, 1),
            // Live: from the buttons up to what is kept, and on to the guide.
            (Osd::Buttons, Go::Up) if live && self.shift().is_some() => { self.spot.set(Osd::Bar); go2(self, a, 0) }
            (Osd::Bar, Go::Up) if live => self.osd_open(a, Osd::Guide), (Osd::Bar, Go::Down) if live => self.osd_open(a, Osd::Buttons),
            (Osd::Bar, Go::Up) => self.osd_open(a, Osd::Buttons), (Osd::Bar, Go::Down) | (Osd::Tools, Go::Down) => { self.spot.set(Osd::Tools); go2(self, a, if spot == Osd::Tools { at } else { 0 }) }
            (Osd::Tools, Go::Up) | (Osd::Buttons, Go::Down) if !live => { self.spot.set(Osd::Bar); go2(self, a, 0) }
            (Osd::Buttons, Go::Down) => self.osd_open(a, Osd::Cards), (Osd::Buttons, Go::Up) if live => self.osd_open(a, Osd::Guide),
            (Osd::Buttons | Osd::Tools, Go::Enter) => { let b = if spot == Osd::Tools { self.tools() } else { self.buttons(a) }.get(at as usize).cloned(); if let Some(b) = b.filter(|b| !b.off) { self.press(a, b.id, here); } }
            (_, Go::Left) => go(at - 1), (_, Go::Right) => go(at + 1), (_, Go::Home) => go(0), (_, Go::End) => go(len - 1),
            (_, Go::Back) => self.hide_controls(a),
            (_, Go::Up | Go::Down | Go::Enter) => {}
            _ => return false,
        }
        true
    }
    pub fn up_pick(&self, a: &Rc<App>, i: i32) { self.hide_controls(a); if let Some(c) = a.live.at(i) { self.switch(a, c); } }
    pub fn card(&self, a: &Rc<App>, i: i32) { self.hide_controls(a); let c = self.cards.borrow().get(i as usize).map(|c| c.0.clone()); if let Some(c) = c { self.switch(a, c); } }
    pub fn card_menu(&self, a: &Rc<App>, i: i32, at: (f32, f32)) {
        let Some(c) = self.cards.borrow().get(i as usize).map(|c| c.0.clone()) else { return };
        a.open_menu(&c.name, at, vec![item("Remove from Recently Watched", false, move |a| { let id = c.id; a.job(move |e| lists::remove_recent(&e.db, id), |a, _| { a.play.read_cards(a); a.data_changed(); }); }), item("Cancel", false, |_| {})]);
    }
    /// The channels watched last, and what is on them.
    fn read_cards(&self, a: &Rc<App>) {
        if !self.is_live() || !a.settings().on("showOverlayRecents") { self.cards.borrow_mut().clear(); return; }
        a.job(|e| {
            let Some(p) = e.providers.active()? else { return Ok(vec![]) };
            let l = lists::channels(&e.db, p, lists::Selection::Recent, &e.settings(), None)?;
            let now = now_ms();
            let m = window(&e.db, &l.iter().map(|c| c.id).collect::<Vec<_>>(), now, now + 1)?;
            Ok::<_, imd_core::Error>(l.into_iter().map(|c| { let t = m.get(&c.id).and_then(|l| l.iter().find(|p| p.start <= now && now < p.stop)).map(|p| p.title.clone()); (c, t) }).collect::<Vec<_>>())
        }, |a, r| {
            let p = &a.play;
            *p.cards.borrow_mut() = r.unwrap_or_default();
            if p.spot.get() == Osd::Cards { let n = p.cards.borrow().len() as i32; if n == 0 { p.spot.set(Osd::Buttons); p.at.set(0); } else { p.at.set(p.at.get().min(n - 1)); } }
            p.draw(a);
        });
    }
    /// A click on the picture.
    pub fn clicked(&self, a: &Rc<App>) {
        if matches!(self.spot.get(), Osd::Cards | Osd::Guide) { self.spot.set(Osd::None); return self.draw(a); }
        if !self.is_live() { self.pause(a); }
    }

    // --- The next episode ---

    fn next_episode(&self) -> Option<(VodItem, Kind, Episode, Arc<Vec<Episode>>)> {
        match &self.now.borrow().as_ref()?.what { What::Title { item, kind, episode: Some(e), episodes } => Some((item.clone(), *kind, crate::engine::episode_after(episodes, &e.remote_id)?.clone(), episodes.clone())), _ => None }
    }
    fn next_one(&self, a: &Rc<App>) -> bool { let Some((x, k, e, l)) = self.next_episode() else { return false }; self.title(a, x, k, Some(e), l, 0); true }
    fn offered(&self) -> Option<f32> {
        if self.now.borrow().as_ref()?.stayed { return None; }
        let shade = { let s = self.status.borrow(); next_shade(s.at, s.length)? };
        self.next_episode().map(|_| shade)
    }
    /// The button near the end, or over an intro; false when it isn't there.
    pub fn play_next(&self, a: &Rc<App>) -> bool {
        let part = self.now.borrow().as_ref().and_then(|n| skip_at(&n.skips, self.status.borrow().at));
        if let Some(p) = part { a.player.seek_to(p.to as f64 / 1000.0); self.status.borrow_mut().at = p.to as f64 / 1000.0; self.draw(a); return true; }
        self.offered().is_some() && self.next_one(a) }
    /// Not the next one, then: false when it wasn't offered.
    pub fn stay(&self, a: &Rc<App>) -> bool { if self.offered().is_none() { return false; } if let Some(n) = self.now.borrow_mut().as_mut() { n.stayed = true; } self.draw(a); true }
}
fn go2(p: &Play, a: &Rc<App>, at: i32) { p.at.set(at); p.draw(a); }

// The buttons.
const PAUSE: i32 = 0;
const BACK: i32 = 1;
const FORWARD: i32 = 2;
const NEXT: i32 = 3;
const MENU: i32 = 4;
const TRACKS: i32 = 5;
const SHAPE: i32 = 6;
const SOUND: i32 = 7;
const LEAVE: i32 = 8;
const RECORD: i32 = 9;
const END: i32 = 10;
const REWIND: i32 = 11;
const FASTER: i32 = 12;
const TO_LIVE: i32 = 13;
const MULTI: i32 = 14;
const DOWN: i32 = 15;
const UP: i32 = 16;
const ASPECTS: [(VideoAspect, &str); 4] = [(VideoAspect::Auto, "Auto"), (VideoAspect::Wide, "16:9"), (VideoAspect::Standard, "4:3"), (VideoAspect::Fill, "Fill")];
fn delay_text(ms: i64) -> String { if ms > 0 { format!("+{ms} ms") } else { format!("{ms} ms") } }
/// How far the Next Episode button's shade is: it comes 25 seconds before the end, not in anything under two minutes.
fn next_shade(at: f64, length: f64) -> Option<f32> { (length >= 120.0 && at >= length - 25.0).then(|| (((at - length + 25.0) / 25.0) as f32).clamp(0.0, 1.0)) }
fn skip_at(l: &[SkipPart], at: f64) -> Option<SkipPart> { let ms = (at * 1000.0) as i64; l.iter().find(|p| ms >= p.from && ms < p.to - 1000).copied() }
fn picture(name: &str) -> Image {
    thread_local! { static HELD: RefCell<HashMap<String, Image>> = Default::default(); }
    HELD.with_borrow_mut(|h| h.entry(name.into()).or_insert_with(|| {
        let svg: &[u8] = match name {
            "play" => include_bytes!("../ui/icons/player/play.svg"), "pause" => include_bytes!("../ui/icons/player/pause.svg"), "next" => include_bytes!("../ui/icons/player/next.svg"),
            "ring-back" => include_bytes!("../ui/icons/player/ring-back.svg"), "ring-forward" => include_bytes!("../ui/icons/player/ring-forward.svg"),
            "subtitles" => include_bytes!("../ui/icons/player/subtitles.svg"), "shape" => include_bytes!("../ui/icons/player/shape.svg"), "leave" => include_bytes!("../ui/icons/player/leave.svg"),
            "sound" => include_bytes!("../ui/icons/player/sound.svg"), "muted" => include_bytes!("../ui/icons/player/muted.svg"),
            "up" => include_bytes!("../ui/icons/player/channel-up.svg"), "down" => include_bytes!("../ui/icons/player/channel-down.svg"),
            "rewind" => include_bytes!("../ui/icons/player/rewind.svg"), "forward" => include_bytes!("../ui/icons/player/forward.svg"),
            "multi" => include_bytes!("../ui/icons/player/multi.svg"), "record" => include_bytes!("../ui/icons/player/record.svg"), "stop" => include_bytes!("../ui/icons/player/stop.svg"), _ => include_bytes!("../ui/icons/settings.svg"),
        };
        Image::load_from_svg_data(svg).unwrap_or_default()
    }).clone())
}

pub fn episode_name(e: &Episode) -> String { format!("S{} E{}  {}", e.season, e.number, e.title) }

pub fn player_options(s: &Settings, live: bool, language: &str) -> Options {
    let code = crate::settings::LANGUAGES.iter().find(|l| l.2 == language).map_or("en", |l| l.0);
    Options {
        aspect: match s.video_aspect { VideoAspect::Auto => Aspect::Auto, VideoAspect::Wide => Aspect::Wide, VideoAspect::Standard => Aspect::Standard, VideoAspect::Fill => Aspect::Fill },
        buffer_seconds: s.buffer_seconds, audio_delay_ms: s.audio_delay_ms, subtitles: if live { s.live_subtitles_on } else { s.subtitles_on },
        subtitle_language: Some(s.subtitle_language.clone().unwrap_or(code.into())), audio_language: s.vod_audio_language.clone().filter(|_| !live), subtitle_background: s.subtitle_background,
    }
}

fn ask_pin(a: &Rc<App>, key: String, until: i64, word: bool, wrong: &str, yes: Rc<dyn Fn(&Rc<App>)>) {
    let t = text("");
    let ok: crate::ui::Do = {
        let (t, key, yes) = (t.clone(), key.clone(), yes.clone());
        Rc::new(move |a| {
            let (typed, key, s) = (t.borrow().clone(), key.clone(), a.settings());
            let stored = if word { s.parental_word.clone() } else { s.parental_pin.clone() };
            // Hashed 20,000 times: quick enough not to be sent away, slow enough to guess at.
            a.close_dialog();
            if pin_matches(&typed, stored.as_deref()) { a.e.unlocks.lock().unwrap_or_else(|e| e.into_inner()).unlock(&s, &key, until); yes(a) }
            else { ask_pin(a, key, until, word, if word { "That isn't the backup word" } else { "That isn't the PIN" }, yes.clone()) }
        })
    };
    let mut rows = vec![field(if word { "Backup word" } else { "PIN" }, "", true, &t)];
    if !wrong.is_empty() { rows.push(info(wrong)); }
    { let ok = ok.clone(); rows.push(button("Unlock", "", "", move |a| ok(a))); }
    if a.settings().parental_word.is_some() { rows.push(button(if word { "Use the PIN" } else { "I forgot the PIN" }, "", "", move |a| { a.close_dialog(); ask_pin(a, key.clone(), until, !word, "", yes.clone()); })); }
    rows.push(button("Cancel", "", "", |a| a.cancel_dialog()));
    a.ask_with(if word { "Enter the backup word" } else { "Enter the PIN" }, rows, None, Some(ok), None);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn times_and_tracks_read_well() {
        assert_eq!((hms(65.4), hms(3725.0), hms(-3.0)), ("1:05".into(), "1:02:05".into(), "0:00".into()));
        let t = |l: Option<&str>, n: Option<&str>| Track { id: 1, codec: None, channels: 2, on: false, language: l.map(Into::into), title: n.map(Into::into) };
        assert_eq!(track_name(&t(Some("eng"), None), 0), "English");
        assert_eq!(track_name(&t(Some("de"), Some("Forced")), 0), "German (Forced)");
        assert_eq!(track_name(&t(Some("und"), None), 1), "Track 2");
    }
    #[test] fn an_intro_is_offered_while_it_runs() {
        let l = [SkipPart { from: 0, to: 45_000, recap: true }, SkipPart { from: 60_000, to: 90_000, recap: false }];
        assert_eq!([0.0, 44.5, 60.0, 95.0].map(|t| skip_at(&l, t).map(|p| p.recap)), [Some(true), None, Some(false), None]);
    }
    #[test] fn the_next_episode_is_offered_near_the_end() {
        assert_eq!((next_shade(100.0, 110.0), next_shade(174.0, 200.0), next_shade(175.0, 200.0), next_shade(187.5, 200.0), next_shade(0.0, 0.0)), (None, None, Some(0.0), Some(0.5), None));
        assert_eq!((delay_text(50), delay_text(0), delay_text(-100)), ("+50 ms".into(), "0 ms".into(), "-100 ms".into()));
    }
    #[test] fn subtitles_follow_what_plays() {
        let s = Settings { live_subtitles_on: true, vod_audio_language: Some("fr".into()), ..Default::default() };
        let (l, v) = (player_options(&s, true, "German"), player_options(&s, false, "German"));
        assert_eq!((l.subtitles, v.subtitles, l.audio_language, v.audio_language.as_deref(), l.subtitle_language.as_deref()), (true, false, None, Some("fr"), Some("de")));
    }
}
