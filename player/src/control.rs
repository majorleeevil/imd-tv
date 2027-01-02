//! mpv on its own threads. Nothing here waits: orders are queued, and what mpv does comes back as a [`Status`].
use crate::{feed::{self, Feed, Feeds}, rules::{Next, Rules}};
use libmpv2::Mpv;
use std::{fmt, sync::{Arc, Mutex, OnceLock, atomic::{AtomicBool, AtomicU64, Ordering}, mpsc::{self, Receiver, RecvTimeoutError, Sender}}, time::{Duration, Instant}};

#[derive(Clone, Default)]
pub struct Media {
    /// With the login filled in.
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// The user's own file, which may be in a folder on another computer. Never set for what a playlist names.
    pub own: bool,
    pub live: bool,
    /// Where to begin, in seconds.
    pub start: f64,
    /// Read by the app itself, in place of `url`.
    pub feed: Option<Arc<dyn Feed>>,
    /// Waited for before it opens: the last connection's end.
    pub after: Option<Arc<dyn Fn() + Send + Sync>>,
    pub subtitles: Vec<SideFile>,
    /// Key ids and keys (hex) of an encrypted DASH stream.
    pub keys: Vec<(String, String)>,
}
/// A subtitle file of its own: its address, what it is called and its language as the server says it ("eng", "en").
#[derive(Clone, Debug, PartialEq)]
pub struct SideFile { pub url: String, pub title: Option<String>, pub language: Option<String> }
fn stream_options(k: &[(String, String)]) -> String {
    // A stream from the web can name files too, here or on another computer.
    // shortcut: an .m3u8 on this computer can't play the files beside it either; when somebody has such films.
    let no_files = "protocol_blacklist=file";
    let Some(first) = k.first() else { return no_files.into() };
    format!("{no_files},cenc_decryption_key={},cenc_decryption_keys={}", first.1, k.iter().map(|(i, k)| format!("{i}={k}")).collect::<Vec<_>>().join(":"))
}
/// A command mpv does when it can: this one may wait for a server.
fn later(mpv: &Mpv, name: &str, args: &[&str]) {
    let Ok(all) = std::iter::once(name).chain(args.iter().copied()).map(std::ffi::CString::new).collect::<Result<Vec<_>, _>>() else { return };
    let mut p: Vec<*const std::ffi::c_char> = all.iter().map(|a| a.as_ptr()).chain([std::ptr::null()]).collect();
    // mpv copies what it is given before this returns.
    let e = unsafe { libmpv2_sys::mpv_command_async(mpv.ctx.as_ptr(), 0, p.as_mut_ptr()) };
    if e < 0 { log::warn!("mpv {name}: {e}"); }
}
/// "ger" and "deu" are "de": the first two letters, but for these.
fn two_letters(l: &str) -> String {
    let l = l.to_lowercase();
    let l = l.split(['-', '_']).next().unwrap_or("");
    [("ger", "de"), ("deu", "de"), ("spa", "es"), ("chi", "zh"), ("zho", "zh"), ("cze", "cs"), ("ces", "cs"), ("dut", "nl"), ("nld", "nl"), ("gre", "el"), ("ell", "el"), ("swe", "sv"), ("pol", "pl"), ("por", "pt"), ("tur", "tr"), ("rum", "ro"), ("slo", "sk"), ("slk", "sk"), ("slv", "sl"),
        ("est", "et"), ("ukr", "uk"), ("per", "fa"), ("srp", "sr"), ("ind", "id"), ("bul", "bg"), ("alb", "sq"), ("sqi", "sq"), ("ice", "is"), ("isl", "is"), ("mac", "mk"), ("mkd", "mk"), ("may", "ms"), ("msa", "ms"), ("bos", "bs"), ("gle", "ga"), ("wel", "cy"), ("cym", "cy"), ("arm", "hy"), ("baq", "eu"), ("eus", "eu")]
        .iter().find(|x| x.0 == l).map_or_else(|| l.chars().take(2).collect(), |x| x.1.into())
}
impl fmt::Debug for Media { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { write!(f, "Media(…{})", if self.live { ", live" } else { "" }) } }

/// Why something can't be played.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why { /** The server has no such stream. */ Gone, /** It refused the login, or too many are watching. */ Refused, NoAnswer, /** An address this app doesn't open. */ Address }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum State { #[default] Stopped, /** Also while it is tried again. */ Opening, Playing, Buffering, Ended, Failed(Why) }

#[derive(Clone, Debug, PartialEq)]
pub struct Track { pub id: i64, pub title: Option<String>, pub language: Option<String>, pub codec: Option<String>, pub channels: i64, pub on: bool }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// Which [`Player::play`] this is about.
    pub play: u64,
    pub state: State,
    pub paused: bool,
    /// In seconds; `length` is 0 when it isn't known.
    pub at: f64,
    pub length: f64,
    pub width: i64,
    pub height: i64,
    pub fps: f64,
    pub audio: Vec<Track>,
    pub subtitles: Vec<Track>,
    /// Seconds ready beyond `at`.
    pub ready: f64,
    /// Decoding on the graphics card.
    pub hardware: Option<String>,
    pub speed: f64,
    /// Lines about the stream, while [`Player::stats`] is on.
    pub stats: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Aspect { #[default] Auto, Wide, Standard, Fill }

/// What the settings say about playing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub aspect: Aspect,
    /// Buffered before playing starts; 0 = start at once.
    pub buffer_seconds: i64,
    pub audio_delay_ms: i64,
    pub subtitles: bool,
    pub subtitle_language: Option<String>,
    pub audio_language: Option<String>,
    pub subtitle_background: bool,
}

enum Order { Play(u64, Media), Stop, Pause(bool), To(f64), By(f64), Volume(i64), Mute(bool), Audio(i64), Subtitle(Option<i64>), Options(Options), Speed(f64), Stats(bool), Begun(i64), Shown, /** `true`: without an error. */ Over(bool), Tracks, Said(Why), Surface(bool), /** Says when nothing is open. */ Closed(Sender<()>), Quit(Sender<()>) }

/// A full path on this computer. Windows signs in to another one as soon as a file there is opened, so a playlist may not name any.
pub fn on_this_computer(path: &str) -> bool {
    if cfg!(windows) { on_a_drive(path) } else { path.starts_with('/') && !path.starts_with("//") }
}
/// Only `C:\` and its like: Windows has many spellings for another computer.
fn on_a_drive(path: &str) -> bool { matches!(path.as_bytes(), [d, b':', b'/' | b'\\', ..] if d.is_ascii_alphabetic()) }

/// Addresses mpv may open: it has others of its own that read files or start programs.
pub fn allowed(url: &str) -> bool {
    match url.split_once("://") {
        Some((s, path)) if cfg!(windows) && s.eq_ignore_ascii_case("file") => on_a_drive(path.strip_prefix('/').unwrap_or(path)),
        Some((s, _)) => ["http", "https", "rtmp", "rtmps", "rtsp", "rtp", "udp", "mms", "mmsh", "srt", "file"].iter().any(|a| a.eq_ignore_ascii_case(s)),
        None => on_this_computer(url),
    }
}
/// mpv's list of headers: commas and backslashes in one are escaped, and a line break would start another.
fn header_list(headers: &[(String, String)]) -> String {
    headers.iter().map(|(k, v)| format!("{k}: {v}").replace(['\r', '\n'], "").replace('\\', "\\\\").replace(',', "\\,")).collect::<Vec<_>>().join(",")
}

#[derive(Clone)]
pub struct Player { pub(crate) mpv: &'static Mpv, orders: Sender<Order>, status: Arc<Mutex<Status>>, plays: Arc<AtomicU64>, wanted: Arc<AtomicBool>, /** Has the window drawn again; what was asked for first waits for that. */ pub(crate) redraw: Arc<OnceLock<Box<dyn Fn() + Send + Sync>>> }

impl Player {
    /// `on_change` is called from another thread whenever [`Player::status`] has something new.
    pub fn new(on_change: impl Fn() + Send + 'static) -> Result<Player, String> { Self::with(&[("vo", "libmpv")], false, on_change) }

    /// `ready`: there is somewhere to draw already, or nothing to draw.
    pub(crate) fn with(more: &[(&str, &str)], ready: bool, on_change: impl Fn() + Send + 'static) -> Result<Player, String> {
        let mpv = Mpv::with_initializer(|o| {
            for (k, v) in [("config", "no"), ("load-scripts", "no"), ("ytdl", "no"), ("hwdec", "auto-safe"), ("idle", "yes"),
                // Otherwise drawing waits for each picture's moment, and the window with it.
                ("video-timing-offset", "0"),
                ("network-timeout", "20"), /* The last connection is closed before the next opens: many logins allow one. */ ("demuxer-termination-timeout", "2"), ("demuxer-max-bytes", "32MiB"), ("demuxer-max-back-bytes", "0"), ("cache-pause-wait", "2"),
                ("sub-auto", "no"), ("audio-file-auto", "no"), ("input-default-bindings", "no"), ("audio-client-name", "IMD TV"), ("title", "IMD TV")].iter().chain(more) { o.set_option(k, *v)?; }
            Ok(())
        }).map_err(|e| format!("mpv didn't start: {e}"))?;
        // One for the whole run: what draws it borrows it for as long as the window lives.
        let mpv: &'static Mpv = Box::leak(Box::new(mpv));
        // Only the server's own "no" is read from these; they hold addresses, so none is kept.
        unsafe { libmpv2_sys::mpv_request_log_messages(mpv.ctx.as_ptr(), c"warn".as_ptr()); }
        let (orders, inbox) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let out = orders.clone();
        let feeds: &'static Feeds = Box::leak(Box::new(Feeds { now: Default::default(), failed: Box::new(move |w| { let _ = out.send(Order::Said(w)); }) }));
        feed::register(mpv.ctx.as_ptr(), feeds)?;
        let (out, tell) = (orders.clone(), status.clone());
        let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| std::thread::Builder::new().name(name.into()).spawn(f).map_err(|e| e.to_string());
        spawn("mpv events", Box::new(move || listen(mpv, &out)))?;
        spawn("mpv control", Box::new(move || Control { mpv, feeds, status: tell, on_change: Box::new(on_change), now: None, begun: 0, asked: 0, volume: 100, options: Options::default(), stats: false, ready, clock: Instant::now() }.run(inbox)))?;
        Ok(Player { mpv, orders, status, plays: Default::default(), wanted: Default::default(), redraw: Default::default() })
    }

    fn order(&self, o: Order) { let _ = self.orders.send(o); }
    /// Plays instead of what plays now, whose connection is closed first. Gives the number its [`Status`] will have.
    pub fn play(&self, m: Media) -> u64 { let id = self.plays.fetch_add(1, Ordering::Relaxed) + 1; self.wanted.store(true, Ordering::Relaxed); self.order(Order::Play(id, m)); if let Some(f) = self.redraw.get() { f(); } id }
    /// Something was asked for, so there has to be somewhere to draw it.
    pub(crate) fn wants_surface(&self) -> bool { self.wanted.load(Ordering::Relaxed) }
    pub(crate) fn surface(&self, there: bool) { self.order(Order::Surface(there)) }
    pub fn stop(&self) { self.order(Order::Stop) }
    pub fn pause(&self, on: bool) { self.order(Order::Pause(on)) }
    /// In seconds.
    pub fn seek_to(&self, at: f64) { self.order(Order::To(at)) }
    pub fn seek_by(&self, by: f64) { self.order(Order::By(by)) }
    /// 0 to 100.
    pub fn volume(&self, v: i64) { self.order(Order::Volume(v.clamp(0, 100))) }
    pub fn mute(&self, on: bool) { self.order(Order::Mute(on)) }
    pub fn audio_track(&self, id: i64) { self.order(Order::Audio(id)) }
    pub fn subtitle_track(&self, id: Option<i64>) { self.order(Order::Subtitle(id)) }
    /// Of what plays now; the next one starts at 1.
    pub fn speed(&self, by: f64) { self.order(Order::Speed(by)) }
    pub fn stats(&self, on: bool) { self.order(Order::Stats(on)) }
    pub fn options(&self, o: Options) { self.order(Order::Options(o)) }
    pub fn status(&self) -> Status { self.status.lock().unwrap().clone() }
    /// Closes the stream, waiting a moment for it, so the provider sees it go before the app does.
    /// Asked after `stop`: `done` is told once the connection is closed.
    pub fn closed(&self, done: Sender<()>) { self.order(Order::Closed(done)) }
    pub fn quit(&self) { let (done, wait) = mpsc::channel(); self.order(Order::Quit(done)); let _ = wait.recv_timeout(Duration::from_secs(1)); }
}

/// Turns what mpv says into orders for the control thread. Read raw: the binding leaves out which entry a file is.
fn listen(mpv: &Mpv, to: &Sender<Order>) {
    use libmpv2::{events::mpv_event_id as id, mpv_end_file_reason as why};
    loop {
        // The event and what it points to are ours until the next call, and only this thread calls.
        let e = unsafe { *libmpv2_sys::mpv_wait_event(mpv.ctx.as_ptr(), -1.0) };
        let o = match e.event_id {
            id::Shutdown => return,
            id::StartFile => Order::Begun(unsafe { *(e.data as *const libmpv2_sys::mpv_event_start_file) }.playlist_entry_id),
            id::PlaybackRestart => Order::Shown,
            id::FileLoaded | id::VideoReconfig | id::AudioReconfig | id::CommandReply => Order::Tracks,
            id::EndFile => match unsafe { *(e.data as *const libmpv2_sys::mpv_event_end_file) }.reason { why::Eof => Order::Over(true), why::Error => Order::Over(false), _ => continue },
            id::LogMessage => {
                // shortcut: mpv 0.37 (Ubuntu 24.04) tells only the program's first player, so in Multi-Watch a missing channel is tried three times more; when the Linux packages carry a newer mpv.
                let text = unsafe { std::ffi::CStr::from_ptr((*(e.data as *const libmpv2_sys::mpv_event_log_message)).text) }.to_string_lossy();
                match text.find("HTTP error ").and_then(|i| text.get(i + 11..i + 14)?.parse::<u16>().ok()) { Some(404 | 410) => Order::Said(Why::Gone), Some(400..500) => Order::Said(Why::Refused), _ => continue }
            }
            _ => continue,
        };
        if to.send(o).is_err() { return; }
    }
}

/// What plays now.
struct Now { id: u64, media: Media, rules: Rules, shown: bool, again: Option<Duration>, why: Why, paused: bool, stuck: bool, /** Where it was last sent by hand, and when: `Status::at` is behind for a moment. */ sent: Option<(f64, Duration)> }

struct Control { mpv: &'static Mpv, feeds: &'static Feeds, status: Arc<Mutex<Status>>, on_change: Box<dyn Fn() + Send>, now: Option<Now>, /** mpv numbers what it opens, upwards: the one it has begun, and the first that counts. A stream that is a list of others gets new numbers for those. */ begun: i64, asked: i64, volume: i64, options: Options, stats: bool, /** mpv drops the video of anything it opens without somewhere to draw. */ ready: bool, clock: Instant }

impl Control {
    fn run(mut self, inbox: Receiver<Order>) {
        self.set_options();
        loop {
            let wait = match &self.now { Some(n) if n.again.is_some() => Duration::from_millis(100), Some(n) if !n.stuck => Duration::from_millis(250), _ => Duration::from_secs(3600) };
            let mut quit = None;
            match inbox.recv_timeout(wait) {
                Ok(Order::Quit(done)) => { self.now = None; let _ = self.mpv.command("stop", &[]); quit = Some(done); }
                Ok(o) => self.obey(o),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if let Some(done) = quit {
                self.closed();
                let _ = done.send(());
                return;
            }
            self.look();
        }
    }
    /// "stop" only asks (and `idle-active` is true from then on); mpv forgets the address after closing it.
    fn closed(&self) { for _ in 0..100 { if self.text("path").is_none() { break; } std::thread::sleep(Duration::from_millis(20)); } }
    fn flag(&self, name: &str) -> bool { self.mpv.get_property::<bool>(name).unwrap_or(false) }
    fn number(&self, name: &str) -> i64 { self.mpv.get_property::<i64>(name).unwrap_or(0) }
    fn float(&self, name: &str) -> f64 { self.mpv.get_property::<f64>(name).unwrap_or(0.0) }
    fn text(&self, name: &str) -> Option<String> { self.mpv.get_property::<String>(name).ok().filter(|s| !s.is_empty()) }
    fn set(&self, name: &str, v: &str) { if let Err(e) = self.mpv.set_property(name, v) { log::warn!("mpv {name}: {e}"); } }

    fn obey(&mut self, o: Order) {
        let t = self.clock.elapsed();
        match o {
            Order::Play(id, media) => {
                let ok = media.feed.is_some() || allowed(&media.url) || media.own && std::path::Path::new(&media.url).is_absolute();
                self.now = Some(Now { id, rules: Rules::new(media.live, t), media, shown: false, again: None, why: Why::NoAnswer, paused: false, stuck: false, sent: None });
                let _ = self.mpv.set_property("speed", 1.0);
                *self.status.lock().unwrap() = Status { play: id, state: State::Opening, ..Default::default() };
                if ok { self.open(); } else { let _ = self.mpv.command("stop", &[]); self.give_up(Why::Address); }
                (self.on_change)();
            }
            Order::Stop => { self.now = None; let _ = self.mpv.command("stop", &[]); }
            Order::Pause(on) => if let Some(n) = &mut self.now { n.paused = on; self.set("pause", if on { "yes" } else { "no" }); },
            Order::To(at) => { if let Some(n) = &mut self.now { n.sent = Some((at, t)); } let _ = self.mpv.command("seek", &[&at.max(0.0).to_string(), "absolute"]); }
            Order::By(by) => {
                let at = self.float("time-pos");
                // Several at once add up before mpv has moved.
                if let Some(n) = &mut self.now { n.sent = Some((n.sent.filter(|s| t - s.1 < Duration::from_secs(1)).map_or(at, |s| s.0) + by, t)); }
                let _ = self.mpv.command("seek", &[&by.to_string(), "relative"]);
            }
            Order::Volume(v) => { self.volume = v; let _ = self.mpv.set_property("volume", v); }
            Order::Mute(on) => { let _ = self.mpv.set_property("mute", on); }
            Order::Audio(id) => { let _ = self.mpv.set_property("aid", id); self.tracks(); }
            Order::Subtitle(id) => { match id { Some(id) => { let _ = self.mpv.set_property("sid", id); } None => self.set("sid", "no") } self.tracks(); }
            Order::Options(o) => { self.options = o; self.set_options(); }
            Order::Speed(by) => { let _ = self.mpv.set_property("speed", by.clamp(0.25, 4.0)); }
            Order::Stats(on) => self.stats = on,
            Order::Begun(id) => self.begun = id,
            // Shown while waiting to try again: mpv went on to the next of a list by itself.
            Order::Shown => if self.begun >= self.asked && let Some(n) = &mut self.now && !n.stuck { let first = !n.shown; (n.shown, n.again) = (true, None); if first { self.side_files(); } },
            Order::Tracks => self.tracks(),
            Order::Said(why) => if let Some(n) = &mut self.now && !n.shown { n.why = why; },
            Order::Over(how) => {
                if self.begun < self.asked { return; } // the one before it
                let (at, length) = { let s = self.status.lock().unwrap(); (s.at, s.length) };
                let Some(n) = self.now.as_mut().filter(|n| n.again.is_none() && !n.stuck) else { return };
                let at = n.sent.filter(|s| t - s.1 < Duration::from_secs(5)).map_or(at, |s| s.0.max(at));
                let next = if how { n.rules.ended(at, length) } else { n.rules.failed(n.why == Why::Gone) };
                self.act(next);
            }
            Order::Surface(there) => { self.ready = there; if there && let Some(n) = &self.now && !n.stuck { self.open(); } }
            Order::Closed(done) => { self.closed(); let _ = done.send(()); }
            Order::Quit(_) => unreachable!("handled by run"),
        }
    }

    fn open(&mut self) {
        if !self.ready { return; }
        let Some(n) = &mut self.now else { return };
        (n.shown, n.again) = (false, None);
        let (feed, after) = (n.media.feed.clone(), n.media.after.clone());
        let (keys, url, headers, start) = (n.media.keys.clone(), if feed.is_some() { "imdtv://live".into() } else { n.media.url.clone() }, n.media.headers.clone(), n.media.start);
        n.rules.reopened(self.clock.elapsed());
        let (agent, others): (Vec<_>, Vec<_>) = headers.into_iter().partition(|(k, _)| k.eq_ignore_ascii_case("user-agent"));
        self.set("user-agent", agent.first().map_or("IMD TV", |a| a.1.as_str()));
        self.set("http-header-fields", &header_list(&others));
        // The first also stands in for a stream that names no key id.
        // shortcut: DASH only, FFmpeg has no such option for HLS; when a playlist has ClearKey over HLS.
        self.set("demuxer-lavf-o", &stream_options(&keys));
        self.set("start", &if start > 0.0 { format!("+{start:.3}") } else { "none".into() });
        let paused = self.now.as_ref().is_some_and(|n| n.paused);
        self.set("pause", if paused { "yes" } else { "no" });
        // It takes what the app reads for a file, and those it doesn't read ahead.
        self.set("cache", if feed.is_some() { "yes" } else { "auto" });
        if let Some(f) = after { let _ = self.mpv.command("stop", &[]); f(); }
        *self.feeds.now.lock().unwrap() = feed;
        if let Err(e) = self.mpv.command("loadfile", &[&url, "replace"]) { log::warn!("mpv loadfile: {e}"); return self.give_up(Why::Address); }
        // Now the only one in mpv's list.
        self.asked = self.number("playlist/0/id");
    }

    /// Each is opened while the picture runs; one in the language wanted is shown when the video has none of its own.
    fn side_files(&self) {
        let Some(n) = &self.now else { return };
        let mut wanted = self.options.subtitle_language.as_deref().filter(|_| self.options.subtitles && self.number("sid") <= 0).map(two_letters);
        for f in &n.media.subtitles {
            if !allowed(&f.url) { continue; }
            let show = f.language.as_deref().is_some_and(|l| wanted.as_ref().is_some_and(|w| two_letters(l) == *w));
            if show { wanted = None; }
            later(self.mpv, "sub-add", &[&f.url, if show { "select" } else { "auto" }, f.title.as_deref().unwrap_or(""), f.language.as_deref().unwrap_or("")]);
        }
    }

    fn act(&mut self, next: Next) {
        let Some(n) = &mut self.now else { return };
        match next {
            Next::Wait => {}
            Next::Reopen(after) => {
                log::info!("stream lost, opening it again in {} s", after.as_secs());
                // A film goes on from where it was.
                if !n.media.live { let at = self.status.lock().unwrap().at; if at > 0.0 { n.media.start = at; } }
                n.again = Some(self.clock.elapsed() + after);
            }
            Next::Ended => { n.stuck = true; let _ = self.mpv.command("stop", &[]); self.status.lock().unwrap().state = State::Ended; (self.on_change)(); }
            Next::GiveUp => { let why = n.why; let _ = self.mpv.command("stop", &[]); self.give_up(why); (self.on_change)(); }
        }
    }
    fn give_up(&mut self, why: Why) { if let Some(n) = &mut self.now { n.stuck = true; } self.status.lock().unwrap().state = State::Failed(why); }

    /// Reads where mpv is, and what to do about it.
    fn look(&mut self) {
        let t = self.clock.elapsed();
        let Some(n) = &self.now else {
            let mut s = self.status.lock().unwrap();
            if s.state != State::Stopped { *s = Status { play: s.play, ..Default::default() }; drop(s); (self.on_change)(); }
            return;
        };
        if n.stuck || !self.ready { return; }
        if let Some(at) = n.again {
            if t >= at { self.open(); }
        } else {
            let (shown, paused) = (n.shown, n.paused);
            // What a filling buffer gains counts as moving, up to what it waits for: a full one that doesn't play is a freeze.
            let more = if self.flag("paused-for-cache") { self.float("demuxer-cache-duration").min(self.options.buffer_seconds.max(2) as f64) } else { 0.0 };
            let at = shown.then(|| self.float("time-pos") + more);
            let next = self.now.as_mut().map_or(Next::Wait, |n| n.rules.tick(at, paused, t));
            if next != Next::Wait { return self.act(next); }
        }
        let Some(n) = &self.now else { return };
        let mut new = self.status.lock().unwrap().clone();
        (new.play, new.paused) = (n.id, n.paused);
        new.state = if !n.shown { State::Opening } else if self.flag("paused-for-cache") { State::Buffering } else { State::Playing };
        // Neither is there once the file has closed: the last known stand.
        if n.shown && let Ok(at) = self.mpv.get_property("time-pos") { (new.at, new.length, new.ready) = (at, self.float("duration"), self.float("demuxer-cache-duration")); }
        new.speed = self.float("speed");
        new.stats = if self.stats && n.shown { self.about() } else { vec![] };
        self.put(new);
    }
    /// 1.5's "Stats for Geeks", in its words.
    fn about(&self) -> Vec<String> {
        let rate = |name: &str| Some(self.float(name)).filter(|b| *b > 0.0).map(|b| format!("{:.1} Mbit/s", b / 1e6));
        let (video, fps) = (self.text("video-codec"), Some(self.float("estimated-vf-fps")).filter(|f| *f > 0.0).unwrap_or(self.float("container-fps")));
        [
            video.as_ref().map(|v| format!("Video {}x{} {v} {fps:.2} fps", self.number("video-params/w"), self.number("video-params/h"))),
            rate("video-bitrate").map(|r| format!("Video bitrate {r}")),
            video.as_ref().map(|_| format!("Video decoder {}", self.text("hwdec-current").filter(|h| h != "no").unwrap_or("software".into()))),
            video.map(|_| format!("Frames dropped {}", self.number("frame-drop-count") + self.number("decoder-frame-drop-count"))),
            self.text("audio-codec-name").map(|a| format!("Audio {a} {} ch {} Hz", self.number("audio-params/channel-count"), self.number("audio-params/samplerate"))),
            rate("audio-bitrate").map(|r| format!("Audio bitrate {r}")),
            Some(format!("Buffer {:.1} s", self.float("demuxer-cache-duration"))),
            Some(self.float("cache-speed")).filter(|b| *b > 0.0).map(|b| format!("Connection {:.1} Mbit/s", b * 8.0 / 1e6)),
        ].into_iter().flatten().collect()
    }
    fn put(&self, new: Status) {
        let mut s = self.status.lock().unwrap();
        if *s != new { *s = new; drop(s); (self.on_change)(); }
    }

    fn tracks(&mut self) {
        let mut new = self.status.lock().unwrap().clone();
        (new.audio, new.subtitles) = (vec![], vec![]);
        for i in 0..self.number("track-list/count") {
            let get = |what: &str| self.text(&format!("track-list/{i}/{what}"));
            let t = Track { id: self.number(&format!("track-list/{i}/id")), title: get("title"), language: get("lang"), codec: get("codec"), channels: self.number(&format!("track-list/{i}/demux-channel-count")), on: self.flag(&format!("track-list/{i}/selected")) };
            match get("type").as_deref() { Some("audio") => new.audio.push(t), Some("sub") => new.subtitles.push(t), _ => {} }
        }
        (new.width, new.height, new.fps) = (self.number("video-params/w"), self.number("video-params/h"), self.float("container-fps"));
        new.hardware = self.text("hwdec-current").filter(|h| h != "no");
        self.put(new);
    }

    fn set_options(&self) {
        let o = &self.options;
        self.set("video-aspect-override", match o.aspect { Aspect::Wide => "16:9", Aspect::Standard => "4:3", _ => "no" });
        self.set("keepaspect", if o.aspect == Aspect::Fill { "no" } else { "yes" });
        self.set("cache-pause-initial", if o.buffer_seconds > 0 { "yes" } else { "no" });
        self.set("cache-pause-wait", &o.buffer_seconds.max(2).to_string());
        // Played later than the picture by this much.
        self.set("audio-delay", &format!("{:.3}", o.audio_delay_ms as f64 / 1000.0));
        self.set("alang", o.audio_language.as_deref().unwrap_or(""));
        self.set("slang", o.subtitle_language.as_deref().unwrap_or(""));
        self.set("sid", if o.subtitles { "auto" } else { "no" });
        self.set("sub-border-style", if o.subtitle_background { "background-box" } else { "outline-and-shadow" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{Read, Write}, net::TcpListener, sync::atomic::AtomicUsize};

    #[test] fn only_streams_and_files_are_opened() {
        for ok in ["http://h/1.ts", "HTTPS://h/x", "rtsp://h", "udp://@239.0.0.1:1234", std::env::temp_dir().join("film.mkv").to_str().unwrap(), if cfg!(windows) { "file:///C:/x.ts" } else { "file:///x.ts" }] { assert!(allowed(ok), "{ok}"); }
        for no in ["av://lavfi:testsrc", "edl://x", "memory://x", "fd://0", "smb://h/x", "appending://x", "relative.ts", "-", "lua://x"] { assert!(!allowed(no), "{no}"); }
    }
    #[test] fn a_playlist_cannot_name_another_computer() {
        for ok in [r"C:\films\a.mkv", "d:/films/a.mkv"] { assert!(on_a_drive(ok), "{ok}"); }
        for no in [r"\\host\share\a.ts", "//host/share/a.ts", r"\/host/share/a.ts", r"/\host\share\a.ts", r"\\?\UNC\host\share\a.ts", r"\\.\pipe\a", r"\??\UNC\host\a.ts", "C:a.ts", ""] { assert!(!on_a_drive(no) && !(cfg!(windows) && allowed(no)), "{no}"); }
        #[cfg(windows)] for no in ["file://host/share/a.ts", "file:////host/share/a.ts", "FILE:///%5C%5Chost/share/a.ts", r"file:///\\host\share\a.ts"] { assert!(!allowed(no), "{no}"); }
        #[cfg(windows)] assert!(allowed("file:///C:/films/a.ts"));
    }
    #[test] fn headers_cannot_run_into_each_other() {
        assert_eq!(header_list(&[("Referer".into(), "http://a/?b=1,2".into()), ("X".into(), "a\r\nEvil: 1\\".into())]), "Referer: http://a/?b=1\\,2,X: aEvil: 1\\\\");
    }

    /// Endless sound at the speed it is played: `/live`; the same for two seconds: `/cut`, and as a file with an end: `/short`.
    /// `/half` breaks off long before its end; `/radio.pls` and `/radio.m3u` only say where the stream is, in several places.
    struct Server { base: String, open: Arc<AtomicUsize>, most: Arc<AtomicUsize>, seen: Arc<Mutex<Vec<String>>> }
    fn server() -> Server {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let s = Server { base: format!("http://{}", l.local_addr().unwrap()), open: Default::default(), most: Default::default(), seen: Default::default() };
        let (open, most, seen) = (s.open.clone(), s.most.clone(), s.seen.clone());
        std::thread::spawn(move || for c in l.incoming() {
            let (Ok(mut c), open, most, seen) = (c, open.clone(), most.clone(), seen.clone()) else { return };
            std::thread::spawn(move || {
                let mut buf = [0; 4096];
                let n = c.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = head.split(' ').nth(1).unwrap_or("").to_string();
                seen.lock().unwrap().push(head);
                if path == "/gone" { let _ = c.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"); return; }
                if path.starts_with("/radio") {
                    let at = format!("http://{}", c.local_addr().unwrap());
                    let list = if path == "/radio.pls" { format!("[playlist]\nFile1={at}/cut\nFile2={at}/live\nNumberOfEntries=2\nVersion=2\n") } else { format!("#EXTM3U\n#EXTINF:-1,One\n{at}/live\n") };
                    let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list}", if path == "/radio.pls" { "audio/x-scpls" } else { "audio/x-mpegurl" }, list.len()).as_bytes());
                    return;
                }
                if path.starts_with("/list/") { // a stream whose one piece is at the address in the rest
                    let t = format!("#EXTM3U\n#EXT-X-TARGETDURATION:9\n#EXTINF:9,\n{}\n#EXT-X-ENDLIST\n", &path[6..]);
                    let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{t}", t.len()).as_bytes());
                    return;
                }
                if path == "/piece.ts" {
                    let t = include_bytes!("../tests/piece.ts");
                    let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", t.len()).as_bytes());
                    let _ = c.write_all(t);
                    return;
                }
                if path == "/beside.srt" {
                    let t = "1\n00:00:00,000 --> 00:01:00,000\nBeside it\n";
                    let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{t}", t.len()).as_bytes());
                    return;
                }
                if path == "/half" { // the start of a film of a minute
                    let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: video/x-matroska\r\nContent-Length: 60000\r\nConnection: close\r\n\r\n");
                    let _ = c.write_all(include_bytes!("../tests/broken-off.mkv"));
                    return;
                }
                most.fetch_max(open.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                let rate = 16_000u32;
                let len = if path == "/short" { rate * 2 * 3 } else { u32::MAX - 100 };
                let mut wav = [b"RIFF".as_slice(), &(len + 36).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &rate.to_le_bytes(), &(rate * 2).to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &len.to_le_bytes()].concat();
                let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nConnection: close\r\n{}\r\n", if path == "/short" { format!("Content-Length: {}\r\n", len + 44) } else { String::new() }).as_bytes());
                wav.resize(wav.len() + rate as usize, 0);
                let mut left = if path == "/live" { usize::MAX } else if path == "/cut" { rate as usize * 4 } else { len as usize + 44 };
                while left > 0 {
                    let n = wav.len().min(left);
                    if c.write_all(&wav[..n]).is_err() { break; }
                    left = left.saturating_sub(n);
                    wav = vec![0; rate as usize / 5];
                    std::thread::sleep(Duration::from_millis(80));
                }
                open.fetch_sub(1, Ordering::SeqCst);
            });
        });
        s
    }
    fn player() -> Player { Player::with(&[("vo", "null"), ("ao", "null")], true, || ()).unwrap() }
    fn until(p: &Player, what: &str, f: impl Fn(&Status) -> bool) -> Status {
        let t = Instant::now();
        loop { let s = p.status(); if f(&s) { return s; } assert!(t.elapsed() < Duration::from_secs(20), "waited for {what}: {s:?}"); std::thread::sleep(Duration::from_millis(20)); }
    }

    #[test] fn subtitles_kept_beside_it_are_shown_in_the_language_wanted() {
        let (s, p) = (server(), player());
        p.options(Options { subtitles: true, subtitle_language: Some("en".into()), ..Default::default() });
        let side = |l: &str| SideFile { url: format!("{}/beside.srt", s.base), title: Some(l.into()), language: Some(l.into()) };
        p.play(Media { url: format!("{}/short", s.base), subtitles: vec![side("ger"), side("eng")], ..Default::default() });
        let st = until(&p, "the subtitles", |s| s.subtitles.len() == 2);
        // They load side by side, so either may come first in the list.
        assert_eq!(st.subtitles.iter().filter(|t| t.on).map(|t| t.title.as_deref()).collect::<Vec<_>>(), [Some("eng")]);
    }
    #[test] fn a_stream_cannot_open_files() {
        let (s, p) = (server(), player());
        let piece = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/piece.ts").replace('\\', "/");
        let list = |piece: &str| Media { url: format!("{}/list/{piece}", s.base), ..Default::default() };
        p.play(list(&format!("{}/piece.ts", s.base)));
        until(&p, "a stream from the web", |s| s.state == State::Playing);
        let id = p.play(list(&format!("file:///{}", piece.trim_start_matches('/'))));
        let st = until(&p, "the refusal", |s| s.play == id && matches!(s.state, State::Playing | State::Failed(..)));
        assert!(st.state != State::Playing, "{st:?}");
    }
    #[test] fn plays_pauses_changes_and_stops_with_one_connection() {
        let (s, p) = (server(), player());
        let live = |headers| Media { url: format!("{}/live", s.base), headers, live: true, ..Default::default() };
        let a = p.play(live(vec![("User-Agent".into(), "VLC, really".into()), ("Referer".into(), "http://a/?b,c".into())]));
        let st = until(&p, "playing", |s| s.state == State::Playing && s.at > 0.2);
        assert_eq!((st.play, st.audio.len(), st.paused), (a, 1, false));
        let head = s.seen.lock().unwrap()[0].clone();
        assert!(head.contains("User-Agent: VLC, really\r\n") && head.contains("Referer: http://a/?b,c\r\n"), "{head}");
        p.pause(true);
        until(&p, "the pause", |s| s.paused);
        for _ in 0..5 { let id = p.play(live(vec![])); until(&p, "the next one", |s| s.play == id && s.state == State::Playing); }
        assert!(!p.status().paused);
        p.stop();
        until(&p, "the stop", |s| s.state == State::Stopped);
        let t = Instant::now();
        while s.open.load(Ordering::SeqCst) > 0 { assert!(t.elapsed() < Duration::from_secs(3), "still connected"); std::thread::sleep(Duration::from_millis(20)); }
        assert!(s.most.load(Ordering::SeqCst) <= 2, "{}", s.most.load(Ordering::SeqCst)); // the server sees one leave a moment late
        assert!(!s.seen.lock().unwrap().last().unwrap().contains("Referer"));
        p.quit();
    }
    #[test] fn a_missing_channel_is_given_up_at_once_and_a_refused_address_is_not_opened() {
        let (s, p) = (server(), player());
        p.play(Media { url: format!("{}/gone", s.base), live: true, ..Default::default() });
        until(&p, "the 404", |s| s.state == State::Failed(Why::Gone));
        assert_eq!(s.seen.lock().unwrap().len(), 1);
        p.play(Media { url: "av://lavfi:sine".into(), live: true, ..Default::default() });
        until(&p, "the refusal", |s| s.state == State::Failed(Why::Address));
        p.quit();
    }
    #[test] fn a_cut_live_stream_goes_on_and_a_film_ends() {
        let (s, p) = (server(), player());
        p.play(Media { url: format!("{}/cut", s.base), live: true, ..Default::default() });
        let t = Instant::now();
        while s.seen.lock().unwrap().len() < 2 { assert!(t.elapsed() < Duration::from_secs(15), "{:?}", p.status()); std::thread::sleep(Duration::from_millis(50)); }
        until(&p, "playing again", |s| s.state == State::Playing);
        let id = p.play(Media { url: format!("{}/short", s.base), ..Default::default() });
        let st = until(&p, "its length", |s| s.play == id && s.length > 0.0);
        assert!((st.length - 3.0).abs() < 0.2, "{st:?}");
        until(&p, "the end", |s| s.play == id && s.state == State::Ended);
        p.quit();
    }
    #[test] fn a_stream_that_is_a_list_plays_and_so_does_what_comes_after() {
        let (s, p) = (server(), player());
        for path in ["radio.m3u", "live", "radio.pls", "live", "live"] {
            let id = p.play(Media { url: format!("{}/{path}", s.base), live: true, ..Default::default() });
            until(&p, path, |s| s.play == id && s.state == State::Playing && s.at > 0.2);
            if path == "radio.pls" { std::thread::sleep(Duration::from_secs(3)); until(&p, "its second", |s| s.state == State::Playing); }
        }
        p.quit();
    }
    #[test] fn the_last_of_many_asked_for_at_once_plays() {
        let (s, p) = (server(), player());
        for _ in 0..20 {
            let mut id = 0;
            for _ in 0..4 { id = p.play(Media { url: format!("{}/live", s.base), live: true, ..Default::default() }); }
            until(&p, "the last", |s| s.play == id && s.state == State::Playing);
        }
        p.quit();
    }
    #[test] fn filling_a_long_buffer_is_not_standing_still() {
        let (s, p) = (server(), player());
        p.options(Options { buffer_seconds: 10, ..Default::default() });
        p.play(Media { url: format!("{}/live", s.base), live: true, ..Default::default() });
        until(&p, "playing", |s| { assert!(!matches!(s.state, State::Failed(_)), "{s:?}"); s.state == State::Playing && s.at > 1.0 });
        assert_eq!(s.seen.lock().unwrap().len(), 1);
        p.quit();
    }
    #[test] fn a_film_the_server_cuts_off_is_tried_again_and_never_over() {
        let (s, p) = (server(), player());
        p.play(Media { url: format!("{}/half", s.base), ..Default::default() });
        until(&p, "the end of trying", |s| { assert!(s.state != State::Ended, "{s:?}"); matches!(s.state, State::Failed(_)) });
        assert!(s.seen.lock().unwrap().len() > 1);
        p.quit();
    }
}
