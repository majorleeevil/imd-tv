//! Saves a live stream as it comes: MPEG-TS is copied, an HLS playlist is asked for again and again and its segments added in
//! order. Addresses and headers can hold the login, so none is logged.
use super::hls::{self, Hls, Media};
use crate::{Error, http::{Http, Req, Response}, now_ms, source::stream_headers::StreamRequest};
use std::{collections::HashMap, io::{Read, Write}, sync::{Arc, Condvar, Mutex, MutexGuard, atomic::{AtomicBool, Ordering::Relaxed}, mpsc::{Receiver, Sender, channel}}, time::Duration};
use url::Url;

/// How saving ended.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// Its time was up.
    Finished,
    /// Nothing for the whole time it is tried again, after something had come; or the channel's playlist ended.
    StreamLost,
    /// The first request failed, or closed with nothing.
    Refused(Option<u16>),
    StorageFull,
    WriteError(String),
    Unsupported(&'static str),
    /// Going on with a download: the server only sends it from the start.
    CantResume,
    /// The channel's address couldn't be had.
    NoLink(String),
    /// The user stopped it.
    Stopped,
}

const MIB: u64 = 1 << 20;
const SPACE_CHECK: u64 = 32 * MIB;
const MIN_FREE: u64 = 64 * MIB;
/// A server silent this long is asked again; also the longest a stopped recording can hold on to a silent connection.
const SILENCE: Duration = Duration::from_secs(20);

/// Tests have their own.
pub trait Clock: Send + Sync {
    fn now(&self) -> i64 { now_ms() }
    /// Ends early when `stop` is set.
    fn sleep(&self, ms: i64, stop: &AtomicBool) { let mut left = ms; while left > 0 && !stop.load(Relaxed) { std::thread::sleep(Duration::from_millis(left.min(100) as u64)); left -= 100; } }
}
pub struct Real;
impl Clock for Real {}

/// One file: looks at the free space now and then, and tells a full disk from other trouble.
pub struct Writer { pub out: Box<dyn Write + Send>, pub free: Box<dyn Fn() -> Option<u64> + Send>, pub on_bytes: Box<dyn FnMut(u64) + Send>, pub total: u64, checked: Option<u64> }
impl Writer {
    pub fn new(out: Box<dyn Write + Send>, free: impl Fn() -> Option<u64> + Send + 'static, on_bytes: impl FnMut(u64) + Send + 'static) -> Self { Self { out, free: Box::new(free), on_bytes: Box::new(on_bytes), total: 0, checked: None } }
    pub fn write(&mut self, b: &[u8]) -> Result<(), End> {
        let block = self.total / SPACE_CHECK;
        if self.checked.replace(block) != Some(block) && let Some(n) = (self.free)() && n < MIN_FREE { log::warn!("recording stops: only {n} bytes free"); return Err(End::StorageFull); }
        let failed = |e: std::io::Error| { log::warn!("a recording couldn't be written: {e}"); if matches!(e.kind(), std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded) { End::StorageFull } else { End::WriteError(e.to_string()) } };
        self.out.write_all(b).map_err(failed)?;
        let before = self.total / MIB;
        self.total += b.len() as u64;
        if self.total / MIB != before { self.out.flush().map_err(failed)?; (self.on_bytes)(self.total); }
        Ok(())
    }
}

/// What a stream is saved with. `whole`: something from the past, which ends where the stream ends and goes on from the byte it
/// reached after a break. `from`: bytes an earlier try saved.
pub struct Job<'a> { pub http: &'a Http, pub clock: &'a dyn Clock, pub stop: &'a AtomicBool, pub deadline: &'a dyn Fn() -> i64, pub whole: bool, pub from: u64, /** Milliseconds without anything before giving up: a provider can be away for minutes. */ pub retry: i64, /** Starts with the last three segments of a playlist, not all it lists. */ pub near: bool }

enum Stop { End(End), Dropped(String) }
impl From<End> for Stop { fn from(e: End) -> Self { Stop::End(e) } }
impl From<Error> for Stop { fn from(e: Error) -> Self { Stop::Dropped(e.to_string()) } }
impl From<std::io::Error> for Stop { fn from(e: std::io::Error) -> Self { Stop::Dropped(e.kind().to_string()) } }

impl<'a> Job<'a> {
    pub fn new(http: &'a Http, clock: &'a dyn Clock, stop: &'a AtomicBool, deadline: &'a dyn Fn() -> i64) -> Self { Self { http, clock, stop, deadline, whole: false, from: 0, retry: 300_000, near: false } }

    fn ask(&self, r: &StreamRequest, url: &str, range: Option<u64>) -> Result<Response, Error> {
        let from = range.map(|n| format!("bytes={n}-"));
        let mut h: Vec<(&str, &str)> = r.headers.iter().filter(|h| !h.0.eq_ignore_ascii_case("user-agent")).map(|h| (h.0.as_str(), h.1.as_str())).collect();
        if let Some(f) = &from { h.push(("Range", f)); }
        let agent = r.headers.iter().find(|h| h.0.eq_ignore_ascii_case("user-agent")).map(|h| h.1.as_str());
        self.http.send(url, &Req { user_agent: agent, headers: &h, silence: Some(SILENCE), ..Default::default() })
    }
    fn over(&self) -> bool { self.stop.load(Relaxed) || self.clock.now() >= (self.deadline)() }
    fn copy(&self, mut from: impl Read, first: &[u8], w: &mut dyn FnMut(&[u8]) -> Result<(), End>, whole_segment: bool) -> Result<(), Stop> {
        if !first.is_empty() { w(first)?; }
        let mut b = vec![0; 64 << 10];
        while !(if whole_segment { self.stop.load(Relaxed) } else { self.over() }) {
            match from.read(&mut b)? { 0 => return Ok(()), n => w(&b[..n])? }
        }
        Ok(())
    }

    /// Blocks until it is over. `out` gets everything in order.
    pub fn run(&self, r: &StreamRequest, out: &mut dyn FnMut(&[u8]) -> Result<(), End>) -> End {
        if r.url.split('?').next().unwrap_or("").to_lowercase().ends_with(".mpd") { return End::Unsupported("DASH"); }
        let mut total = 0u64;
        let mut playlist: Option<Url> = None;
        // Outlives a failed look at the playlist, so nothing is written twice.
        let mut last = -1i64;
        let (mut failing, mut wait) = (None, 1_000);
        loop {
            if self.stop.load(Relaxed) { return End::Stopped; }
            if self.over() { return End::Finished; }
            let before = total;
            let step = { let total = &mut total; self.step(r, &mut playlist, &mut last, total, out) };
            // It had come back: another break has its own time to recover.
            if total > before { (failing, wait) = (None, 1_000); }
            match step {
                Ok(()) => {}
                Err(Stop::End(e)) => return if self.stop.load(Relaxed) { End::Stopped } else { e },
                Err(Stop::Dropped(why)) => {
                    if self.stop.load(Relaxed) { return End::Stopped; }
                    if total == 0 && self.from == 0 { return End::Refused(None); }
                    playlist = None; // its address may have run out: from the first one again
                    let now = self.clock.now();
                    if now - *failing.get_or_insert(now) >= self.retry { return End::StreamLost; }
                    log::info!("recording: the stream broke off ({why}), asking again");
                    self.clock.sleep(wait, self.stop);
                    wait = (wait * 2).min(10_000);
                }
            }
        }
    }
    fn step(&self, r: &StreamRequest, playlist: &mut Option<Url>, last: &mut i64, total: &mut u64, out: &mut dyn FnMut(&[u8]) -> Result<(), End>) -> Result<(), Stop> {
        let (nothing, at) = (*total == 0 && self.from == 0, self.from + *total);
        let count = &mut |b: &[u8]| { out(b)?; *total += b.len() as u64; Ok(()) };
        if let Some(u) = playlist.clone() {
            let a = self.ask(r, u.as_str(), None)?;
            if !(200..300).contains(&a.status()) { return Err(Stop::Dropped(format!("HTTP {}", a.status()))); }
            let base = Url::parse(&a.url()).unwrap_or(u);
            let Some(Hls::Media(m)) = hls::parse(&a.text(4 << 20)?, &base) else { return Err(Stop::Dropped("no playlist".into())) };
            self.add(&m, r, last, at == 0, count)?;
            if !self.over() { self.clock.sleep((m.target_sec * 500).clamp(1_000, 6_000), self.stop); }
            return Ok(());
        }
        let resumes = self.whole && at > 0;
        let a = self.ask(r, &r.url, resumes.then_some(at))?;
        if !(200..300).contains(&a.status()) { return Err(if nothing { End::Refused(Some(a.status())).into() } else { Stop::Dropped(format!("HTTP {}", a.status())) }); }
        // Asked to go on from a byte and sent from the start: adding it would repeat the programme.
        if resumes && a.status() != 206 { return Err(End::CantResume.into()); }
        let base = Url::parse(&a.url()).ok().or_else(|| Url::parse(&r.url).ok());
        let mut body = a.reader();
        let mut first = Vec::new();
        (&mut body).take(16).read_to_end(&mut first)?;
        if String::from_utf8_lossy(&first).trim_start_matches('\u{feff}').starts_with("#EXTM3U") {
            body.take(4 << 20).read_to_end(&mut first)?;
            let base = base.ok_or(Stop::Dropped("no address".into()))?;
            match hls::parse(&String::from_utf8_lossy(&first), &base) {
                Some(Hls::Master(v)) => *playlist = v.into_iter().rev().max_by_key(|v| v.1).map(|v| v.0),
                Some(Hls::Media(m)) => { *playlist = Some(base); self.add(&m, r, last, at == 0, count)?; }
                None => {}
            }
            return Ok(());
        }
        self.copy(body, &first, count, false)?;
        let came = *total > 0 || self.from > 0;
        if self.whole && !self.stop.load(Relaxed) { return Err(if came { End::Finished } else { End::Refused(None) }.into()); }
        if self.over() { return Ok(()); }
        Err(if *total == 0 { End::Refused(None).into() } else { Stop::Dropped("closed".into()) })
    }
    /// Adds the segments after `last`, which moves on after each.
    fn add(&self, m: &Media, r: &StreamRequest, last: &mut i64, nothing: bool, out: &mut dyn FnMut(&[u8]) -> Result<(), End>) -> Result<(), Stop> {
        if let Some(why) = m.unsupported { return Err(End::Unsupported(why).into()); }
        // Numbers that went back: the encoder began again.
        if *last > m.first + m.segments.len() as i64 - 1 { *last = m.first - 1; }
        if self.near && *last < 0 { *last = m.first + m.segments.len() as i64 - 4; }
        let mut wrote = !nothing;
        for (i, u) in m.segments.iter().enumerate() {
            let n = m.first + i as i64;
            if n <= *last { continue; }
            if self.over() { return Ok(()); }
            let a = self.ask(r, u.as_str(), None)?;
            // Gone already: left out, rather than waited for.
            if (200..300).contains(&a.status()) { self.copy(a.reader(), &[], &mut |b| { wrote = true; out(b) }, true)?; } else { log::info!("recording: a segment was left out, HTTP {}", a.status()); }
            *last = n;
        }
        if m.ended { return Err(if !wrote { End::Refused(None) } else if self.whole { End::Finished } else { End::StreamLost }.into()); }
        Ok(())
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

struct Tap { id: u64, w: Writer, until: i64, end: Sender<End> }
#[derive(Default)]
struct Taps { list: Vec<Tap>, closed: bool }
struct Line { taps: Mutex<Taps>, stop: AtomicBool, gone: Mutex<bool>, left: Condvar }

/// One connection a channel, however many recordings are on it: programmes one after the other overlap by their extra minutes, and
/// each file gets all of its own. One that ends, is stopped or can't be written leaves the others going; the connection closes with
/// the last.
pub struct Shared { pub http: Arc<Http>, pub clock: Arc<dyn Clock>, lines: Arc<Mutex<HashMap<i64, Arc<Line>>>>, next: std::sync::atomic::AtomicU64 }
impl Shared {
    pub fn new(http: Arc<Http>, clock: Arc<dyn Clock>) -> Self { Self { http, clock, lines: Default::default(), next: Default::default() } }

    /// Saves channel `key` until `until`, over the connection open for it or a new one to what `open` gives. Blocks.
    pub fn save(&self, key: i64, w: Writer, until: i64, stop: &AtomicBool, open: impl Fn() -> crate::Result<StreamRequest> + Send + Sync + 'static) -> End {
        let id = self.next.fetch_add(1, Relaxed);
        let (end, over): (Sender<End>, Receiver<End>) = channel();
        let (mut tap, open) = (Some(Tap { id, w, until, end }), Arc::new(open));
        let line = loop {
            let mut lines = lock(&self.lines);
            match lines.get(&key).cloned() {
                None => {
                    let l = Arc::new(Line { taps: Mutex::new(Taps { list: tap.take().into_iter().collect(), closed: false }), stop: Default::default(), gone: Mutex::new(false), left: Condvar::new() });
                    lines.insert(key, l.clone());
                    drop(lines);
                    self.begin(key, l.clone(), open);
                    break l;
                }
                Some(l) => {
                    drop(lines);
                    let mut t = lock(&l.taps);
                    if !t.closed { t.list.extend(tap.take()); drop(t); break l; }
                    drop(t);
                    // Closing: its connection goes first, the provider may allow only one.
                    l.wait(SILENCE);
                }
            }
        };
        let end = loop {
            if stop.load(Relaxed) { break End::Stopped; }
            match over.recv_timeout(Duration::from_millis(100)) { Ok(e) => break e, Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}, Err(_) => break End::StreamLost }
        };
        let last = { let mut t = lock(&line.taps); if let Some(i) = t.list.iter().position(|t| t.id == id) { let mut t = t.list.remove(i); let _ = t.w.out.flush(); } if t.list.is_empty() { t.closed = true; } t.closed };
        if last { line.stop.store(true, Relaxed); line.wait(SILENCE); }
        end
    }
    fn begin(&self, key: i64, line: Arc<Line>, open: Arc<dyn Fn() -> crate::Result<StreamRequest> + Send + Sync>) {
        let (http, clock, lines) = (self.http.clone(), self.clock.clone(), self.lines.clone());
        let run = { let line = line.clone(); move || {
            loop {
                let until = || lock(&line.taps).list.iter().map(|t| t.until).max().unwrap_or(i64::MIN);
                let end = match open() { Ok(r) => Job::new(&http, &*clock, &line.stop, &until).run(&r, &mut |b| line.write(b, clock.now())), Err(e) => End::NoLink(e.to_string()) };
                if line.close(end, clock.now()) { break; }
            }
            lock(&lines).remove(&key);
            *lock(&line.gone) = true;
            line.left.notify_all();
        } };
        if let Err(e) = std::thread::Builder::new().name("recording".into()).spawn(run) {
            line.close(End::NoLink(e.to_string()), i64::MIN);
            lock(&self.lines).remove(&key); *lock(&line.gone) = true;
        }
    }
}
impl Line {
    fn wait(&self, most: Duration) { let _ = self.left.wait_timeout_while(lock(&self.gone), most, |g| !*g); }
    fn write(&self, b: &[u8], now: i64) -> Result<(), End> {
        let mut t = lock(&self.taps);
        t.list.retain_mut(|t| {
            let end = if now >= t.until { let _ = t.w.out.flush(); End::Finished } else { match t.w.write(b) { Ok(()) => return true, Err(e) => e } };
            let _ = t.end.send(end);
            false
        });
        // Not an error: one joining just now connects again.
        if t.list.is_empty() { Err(End::Finished) } else { Ok(()) }
    }
    /// The connection is over. False: one with time left joined just as it ended.
    fn close(&self, e: End, now: i64) -> bool {
        let mut t = lock(&self.taps);
        t.list.retain(|t| { let over = now >= t.until; if over { let _ = t.end.send(End::Finished); } !over });
        if e == End::Finished && !t.list.is_empty() { return false; }
        t.closed = true;
        for mut t in t.list.drain(..) { let _ = t.w.out.flush(); let _ = t.end.send(e.clone()); }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::testing::{Answer, Server};
    use std::sync::atomic::AtomicI64;

    #[derive(Default)]
    pub struct Fake(pub AtomicI64);
    impl Clock for Fake { fn now(&self) -> i64 { self.0.load(Relaxed) } fn sleep(&self, ms: i64, _: &AtomicBool) { self.0.fetch_add(ms, Relaxed); } }

    const END: i64 = 3_600_000;
    fn req(s: &Server, path: &str) -> StreamRequest { StreamRequest { url: format!("{}{path}", s.base), headers: vec![("User-Agent".into(), "x".into())], manifest_type: None, keys: vec![] } }
    fn path(l: &str) -> String { l.into() }
    /// The end, what was saved, and the time then. `stop_at`: the time is up once this much has come.
    fn run(s: &Server, p: &str, c: &Fake, whole: bool, from: u64, stop_at: usize) -> (End, Vec<u8>) {
        let (http, stop, mut got) = (Http::new(), AtomicBool::new(false), vec![]);
        let until = || if whole { i64::MAX } else { END };
        let j = Job { whole, from, retry: 60_000, ..Job::new(&http, c, &stop, &until) };
        let e = j.run(&req(s, p), &mut |b| { got.extend_from_slice(b); if got.len() >= stop_at { c.0.store(END, Relaxed); } Ok(()) });
        (e, got)
    }
    fn counted(f: impl Fn(usize, &str, &str) -> Answer + Send + Sync + 'static) -> Server {
        let n = std::sync::atomic::AtomicUsize::new(0);
        Server::new(move |l, h| f(n.fetch_add(1, Relaxed), l, h))
    }
    const MB: usize = 1 << 20;

    #[test] fn a_stream_is_copied_until_its_time_is_up() {
        let s = Server::new(|_, _| vec![7; 3 * MB].into());
        assert_eq!(run(&s, "/1.ts", &Fake::default(), false, 0, 3 * MB), (End::Finished, vec![7; 3 * MB]));
    }
    #[test] fn a_break_goes_on_in_the_same_file() {
        let s = counted(|n, _, _| vec![n as u8 + 1; MB].into());
        let (e, got) = run(&s, "/1.ts", &Fake::default(), false, 0, 2 * MB);
        assert!(e == End::Finished && got == [vec![1; MB], vec![2; MB]].concat());
    }
    #[test] fn breaks_far_apart_do_not_add_up() {
        // Every connection lasts a while, closes, and the next one works: 40 breaks in the hour.
        let (s, c) = (counted(|n, _, _| vec![n as u8; 1000].into()), Fake::default());
        c.0.store(0, Relaxed);
        let (http, stop, mut n) = (Http::new(), AtomicBool::new(false), 0);
        let e = Job { retry: 60_000, ..Job::new(&http, &c, &stop, &|| END) }.run(&req(&s, "/1.ts"), &mut |_| { n += 1; c.0.fetch_add(90_000, Relaxed); Ok(()) });
        assert!(e == End::Finished && n > 20, "{e:?} {n}");
    }
    #[test] fn a_server_that_stays_away_is_given_up() {
        let (s, c) = (counted(|n, _, _| if n == 0 { vec![1; MB].into() } else { Answer::status(503) }), Fake::default());
        let (e, got) = run(&s, "/1.ts", &c, false, 0, usize::MAX);
        assert_eq!((e, got.len()), (End::StreamLost, MB));
        assert!((60_000..80_000).contains(&c.now()), "{}", c.now());
    }
    #[test] fn the_past_ends_where_the_stream_ends_and_goes_on_from_its_byte() {
        let s = counted(|_, _, _| vec![1; MB].into());
        assert_eq!(run(&s, "/t.ts", &Fake::default(), true, 0, usize::MAX), (End::Finished, vec![1; MB]));
        assert_eq!(s.seen.lock().unwrap().len(), 1);
        // From byte 10: only a server that can do so.
        assert_eq!(run(&s, "/t.ts", &Fake::default(), true, 10, usize::MAX), (End::CantResume, vec![]));
        let s = Server::new(|_, h| if h.to_lowercase().contains("range: bytes=10-") { Answer { status: 206, ..Answer::from(vec![2; 5]) } } else { Answer::status(400) });
        assert_eq!(run(&s, "/t.ts", &Fake::default(), true, 10, usize::MAX), (End::Finished, vec![2; 5]));
    }
    #[test] fn refused_at_the_start() {
        assert_eq!(run(&Server::new(|_, _| Answer::status(403)), "/1.ts", &Fake::default(), false, 0, 1).0, End::Refused(Some(403)));
        assert_eq!(run(&Server::new(|_, _| "".into()), "/1.ts", &Fake::default(), false, 0, 1).0, End::Refused(None));
        assert_eq!(run(&Server::new(|_, _| "".into()), "/m.mpd?a=1", &Fake::default(), false, 0, 1).0, End::Unsupported("DASH"));
    }

    fn list(from: i64, to: i64, ended: bool) -> String {
        format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:{from}\n{}{}", (from..=to).map(|n| format!("#EXTINF:2,\ns{n}.ts\n")).collect::<String>(), if ended { "#EXT-X-ENDLIST\n" } else { "" })
    }
    fn segment(l: &str) -> Option<Answer> { let p = path(l); let n: u8 = p.rsplit('/').next()?.strip_prefix('s')?.strip_suffix(".ts")?.parse().ok()?; Some(vec![n; 1000].into()) }
    fn parts(n: &[u8]) -> Vec<u8> { n.iter().flat_map(|&n| vec![n; 1000]).collect() }

    #[test] fn hls_adds_each_segment_once() {
        let polls = std::sync::atomic::AtomicUsize::new(0);
        let s = Server::new(move |l, _| segment(l).unwrap_or_else(|| if polls.fetch_add(1, Relaxed) == 0 { list(1, 3, false) } else { list(2, 4, true) }.into()));
        // A live playlist that says it is over: the channel stopped.
        assert_eq!(run(&s, "/h/i.m3u8", &Fake::default(), false, 0, usize::MAX), (End::StreamLost, parts(&[1, 2, 3, 4])));
        let s = Server::new(|l, _| segment(l).unwrap_or_else(|| list(1, 3, true).into()));
        assert_eq!(run(&s, "/h/i.m3u8", &Fake::default(), true, 0, usize::MAX), (End::Finished, parts(&[1, 2, 3])));
    }
    #[test] fn hls_takes_the_best_quality_and_follows_redirects() {
        let s = Server::new(|l, _| segment(l).unwrap_or_else(|| match path(l).as_str() {
            "/m.m3u8" => "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100\nlo/i.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=900\nhi/i.m3u8\n".into(),
            "/hi/i.m3u8" => Answer { status: 302, headers: vec![("Location".into(), "/other/i.m3u8".into())], ..Answer::from("") },
            "/other/i.m3u8" => list(5, 5, true).into(), _ => Answer::status(404) }));
        assert_eq!(run(&s, "/m.m3u8", &Fake::default(), false, 0, usize::MAX), (End::StreamLost, parts(&[5])));
        assert!(s.seen.lock().unwrap().last().unwrap().contains("/other/s5.ts"));
    }
    #[test] fn hls_whose_numbers_begin_again_goes_on_and_ends_on_time() {
        let polls = std::sync::atomic::AtomicUsize::new(0);
        let s = Server::new(move |l, _| segment(l).unwrap_or_else(|| if polls.fetch_add(1, Relaxed) == 0 { list(50, 52, false) } else { list(1, 3, true) }.into()));
        assert_eq!(run(&s, "/i.m3u8", &Fake::default(), false, 0, usize::MAX).1, parts(&[50, 51, 52, 1, 2, 3]));
        let polls = AtomicI64::new(0);
        let s = Server::new(move |l, _| segment(l).unwrap_or_else(|| { let n = polls.fetch_add(1, Relaxed) % 200; list(n, n + 2, false).into() }));
        let c = Fake::default(); c.0.store(END - 20_000, Relaxed);
        assert_eq!(run(&s, "/i.m3u8", &c, false, 0, usize::MAX).0, End::Finished);
    }
    #[test] fn hls_goes_back_to_the_first_address_when_the_second_runs_out() {
        let firsts = std::sync::atomic::AtomicUsize::new(0);
        let s = Server::new(move |l, _| segment(l).unwrap_or_else(|| match path(l).as_str() {
            "/x.m3u8" => if firsts.fetch_add(1, Relaxed) == 0 { "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\n/tok/i.m3u8\n".into() } else { list(2, 2, true).into() },
            "/tok/i.m3u8" if firsts.load(Relaxed) == 1 && firsts.fetch_add(1, Relaxed) == 1 => list(1, 1, false).into(), _ => Answer::status(403) }));
        assert_eq!(run(&s, "/x.m3u8", &Fake::default(), false, 0, usize::MAX), (End::StreamLost, [vec![1; 1000], vec![2; 1000]].concat()));
    }
    #[test] fn a_locked_playlist_is_not_saved() {
        let s = Server::new(|_, _| "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:2,\na.ts\n".into());
        assert_eq!(run(&s, "/i.m3u8", &Fake::default(), false, 0, 1).0, End::Unsupported("encrypted"));
    }

    struct Bad(std::io::ErrorKind);
    impl Write for Bad { fn write(&mut self, _: &[u8]) -> std::io::Result<usize> { Err(std::io::Error::new(self.0, "The share went away")) } fn flush(&mut self) -> std::io::Result<()> { Ok(()) } }
    #[test] fn a_full_disk_is_told_from_other_trouble() {
        let w = |k, free| Writer::new(Box::new(Bad(k)), move || free, |_| ()).write(b"x");
        assert_eq!(w(std::io::ErrorKind::StorageFull, None), Err(End::StorageFull));
        assert_eq!(w(std::io::ErrorKind::BrokenPipe, None), Err(End::WriteError("The share went away".into())));
        assert_eq!(Writer::new(Box::new(vec![]), || Some(10 << 20), |_| ()).write(b"x"), Err(End::StorageFull));
    }

    // --- One connection for more than one recording ---

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink { fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { lock(&self.0).extend_from_slice(b); Ok(b.len()) } fn flush(&mut self) -> std::io::Result<()> { Ok(()) } }
    impl Sink { fn grow(&self) { let n = lock(&self.0).len(); let t = std::time::Instant::now(); while lock(&self.0).len() < n + 50_000 { assert!(t.elapsed().as_secs() < 5, "nothing comes"); std::thread::sleep(Duration::from_millis(5)); } } fn all(&self) -> Vec<u8> { lock(&self.0).clone() } }
    /// A channel that never ends: 4-byte numbers, about 3 MB a second.
    fn channel_server() -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (base, asked) = (format!("http://{}", l.local_addr().unwrap()), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
        let n = asked.clone();
        std::thread::spawn(move || for mut c in l.incoming().flatten() { n.fetch_add(1, Relaxed); std::thread::spawn(move || {
            let mut b = [0; 2048]; let _ = c.read(&mut b);
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\n\r\n");
            let mut i = 0u32;
            loop { let v: Vec<u8> = (0..4096).flat_map(|_| { i += 1; i.to_be_bytes() }).collect(); if c.write_all(&v).is_err() { return; } std::thread::sleep(Duration::from_millis(5)); }
        }); });
        (base, asked)
    }
    struct Rec { out: Sink, stop: Arc<AtomicBool>, done: std::thread::JoinHandle<End> }
    fn record(s: &Arc<Shared>, base: &str, until: i64, bad: bool) -> Rec {
        let (out, stop, s, url) = (Sink::default(), Arc::new(AtomicBool::new(false)), s.clone(), format!("{base}/1.ts"));
        let (o, st) = (out.clone(), stop.clone());
        let done = std::thread::spawn(move || { let w: Box<dyn Write + Send> = if bad { Box::new(Bad(std::io::ErrorKind::StorageFull)) } else { Box::new(o) };
            s.save(1, Writer::new(w, || None, |_| ()), until, &st, move || Ok(StreamRequest { url: url.clone(), headers: vec![], manifest_type: None, keys: vec![] })) });
        Rec { out, stop, done }
    }
    fn unbroken(b: &[u8]) { let v: Vec<u32> = b.chunks_exact(4).map(|c| u32::from_be_bytes(c.try_into().unwrap())).collect(); assert!(v.len() > 1000 && v.windows(2).all(|w| w[1] == w[0] + 1), "something is missing or twice"); }

    #[test] fn both_files_hold_the_minutes_they_share_and_stopping_one_leaves_the_other() {
        let (base, asked) = channel_server();
        let c = Arc::new(Fake::default());
        let s = Arc::new(Shared::new(Arc::new(Http::new()), c.clone()));
        let a = record(&s, &base, 100, false); a.out.grow();
        let b = record(&s, &base, 200, false); b.out.grow();
        c.0.store(100, Relaxed);
        assert_eq!(a.done.join().unwrap(), End::Finished);
        let (size, first) = (a.out.all().len(), b.out.all()); b.out.grow();
        assert_eq!(a.out.all().len(), size);
        assert!(u32::from_be_bytes(first[..4].try_into().unwrap()) < size as u32 / 4, "no shared part");
        // A third that can't be written, and one stopped by hand.
        assert_eq!(record(&s, &base, 300, true).done.join().unwrap(), End::StorageFull);
        let d = record(&s, &base, 300, false); d.out.grow(); d.stop.store(true, Relaxed);
        assert_eq!(d.done.join().unwrap(), End::Stopped);
        b.out.grow();
        assert_eq!(asked.load(Relaxed), 1);
        c.0.store(200, Relaxed);
        assert_eq!(b.done.join().unwrap(), End::Finished);
        unbroken(&a.out.all()); unbroken(&b.out.all()); unbroken(&d.out.all());
        // After the last one a new connection is made.
        let e = record(&s, &base, 400, false); e.out.grow(); e.stop.store(true, Relaxed);
        assert_eq!((e.done.join().unwrap(), asked.load(Relaxed)), (End::Stopped, 2));
    }
}
