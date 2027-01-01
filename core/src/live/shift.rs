//! Live pause and rewind (1.5's Timeshift): one thread keeps reading the live stream into files whatever the player does, so a
//! pause neither drops the provider's connection nor opens a second one. The oldest file goes once the rest covers the time to
//! keep, or the room is used up. Times are when the bytes arrived.
use super::{Fail, Gone, Net, Web, joined::Joined, lock, patient};
use crate::{http::Http, now_ms, record::capture::{End, Job, Real}, source::stream_headers::StreamRequest};
use std::{collections::VecDeque, fs::File, io::{Read, Seek, SeekFrom, Write}, path::{Path, PathBuf}, sync::{Arc, Condvar, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}};

const MARK: i64 = 500;
const BLOCK: u64 = 8 << 20;
/// Behind live by this much there is enough to start at once.
const LIVE: i64 = 4_000;
const MAX_BURST: i64 = 60_000;
/// Behind live by less than this counts as live.
pub const AT_LIVE: i64 = 10_000;

type Out<'a> = &'a mut dyn FnMut(&[u8]) -> Result<(), Fail>;
/// Reads the channel until it is over, and says why it was.
type Pump = Box<dyn Fn(&Arc<Net>, Out) -> Fail + Send + Sync>;

#[derive(Clone, Copy)]
struct Mark { time: i64, at: u64 }
#[derive(Default)]
struct State {
    /// When the first byte arrived.
    began: Option<i64>,
    marks: VecDeque<Mark>,
    /// The oldest byte kept, at the start of a file; and the end.
    start: u64, end: u64,
    /// Why the channel is no longer read.
    fail: Option<Fail>,
    running: Option<(Arc<Net>, Arc<Gone>)>,
    /// Where the player reads from, and when that arrived; None: the start.
    from: u64, base: Option<i64>,
    /// It was moved there: the next reader starts there, instead of with the channel anew.
    placed: bool,
    /// A server starts a stream with seconds of picture at once, so the picture runs that far behind its arrival.
    burst: i64,
}

pub struct Shift { dir: PathBuf, keep_ms: i64, keep_bytes: u64, block: u64, clock: fn() -> i64, http: Http, pump: Pump, state: Mutex<State>, more: Condvar, /** The last channel's connection. */ after: Option<Arc<Gone>>, closed: AtomicBool }

/// What may be kept, of the free space where it is kept; 0 = too little to begin.
pub fn room(free: u64) -> u64 { let n = (free / 2).min(free.saturating_sub(250 << 20)); if n >= 128 << 20 { n } else { 0 } }
/// The next rewind or fast-forward speed after a press towards `dir`: 2x, 3x, 4x; the other way starts at 2x.
pub fn next_scan(speed: i32, dir: i32) -> i32 { if speed * dir > 0 { (speed.abs() + 1).min(4) * dir } else { 2 * dir } }
/// "-2:35", "-1:02:05".
pub fn label(ms: i64) -> String { let s = ms / 1000; if s >= 3600 { format!("-{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60) } else { format!("-{}:{:02}", s / 60, s % 60) } }
/// Where the picture is along what is kept: 0 = the oldest, 1 = live.
pub fn fraction(behind: i64, most: i64) -> f32 { if most <= 0 { 1.0 } else { (1.0 - behind as f32 / most as f32).clamp(0.0, 1.0) } }

fn ts(r: StreamRequest) -> Pump {
    Box::new(move |net, out| {
        let n = net.clone();
        let mut j = Joined::new(Web::new(net.clone(), r.clone()), 8, move || n.closed());
        if let Err(e) = j.open() { return e; }
        let mut b = vec![0; 64 << 10];
        loop { if let Err(e) = j.read(&mut b).and_then(|n| out(&b[..n])) { return e; } }
    })
}
fn hls(r: StreamRequest) -> Pump {
    Box::new(move |net, out| patient(&|| net.closed(), || {
        let mut unsaved = None;
        let end = Job { near: true, retry: 20_000, ..Job::new(&net.http, &Real, &net.stop, &|| i64::MAX) }.run(&r, &mut |b| out(b).map_err(|e| { unsaved = Some(e); End::StorageFull }));
        Err::<(), _>(match end { _ if unsaved.is_some() => unsaved.unwrap_or(Fail::Unsaved), End::Refused(Some(n)) => Fail::Status(n), End::Unsupported(w) => Fail::Unfit(w), End::Stopped => Fail::Closed, _ => Fail::Lost })
    }).err().unwrap_or(Fail::Lost))
}

impl Shift {
    /// `dir`: a folder of its own, removed at the end. Nothing is asked of the server before [`open`](Self::open) is read.
    pub fn new(dir: &Path, minutes: i64, keep_bytes: u64, http: &Http, r: StreamRequest, is_hls: bool, after: Option<Arc<Gone>>) -> Arc<Shift> { Self::with(dir, minutes * 60_000, keep_bytes, BLOCK, now_ms, http, if is_hls { hls(r) } else { ts(r) }, after) }
    #[allow(clippy::too_many_arguments)]
    fn with(dir: &Path, keep_ms: i64, keep_bytes: u64, block: u64, clock: fn() -> i64, http: &Http, pump: Pump, after: Option<Arc<Gone>>) -> Arc<Shift> {
        Arc::new(Shift { dir: dir.into(), keep_ms, keep_bytes, block, clock, http: http.own(), pump, state: Default::default(), more: Condvar::new(), after, closed: AtomicBool::new(false) })
    }
    fn file(&self, at: u64) -> PathBuf { self.dir.join(format!("{}.ts", at / self.block)) }

    /// A reader from where it was moved to last; without a move the channel is opened anew, and what was kept goes.
    pub fn open(self: &Arc<Self>) -> Reader {
        let mut s = lock(&self.state);
        if !std::mem::take(&mut s.placed) && !self.closed.load(Relaxed) {
            let last = s.running.take();
            if let Some((net, _)) = &last { net.close(); }
            for n in s.start / self.block..=s.end / self.block { let _ = std::fs::remove_file(self.file(n * self.block)); }
            // Never the names just used: the last thread may still be writing.
            let next = (s.end / self.block + 1) * self.block;
            let next = if s.end == 0 { 0 } else { next };
            *s = State { start: next, end: next, from: next, ..Default::default() };
            let (net, gone) = (Net::new(&self.http), Arc::new(Gone::default()));
            s.running = Some((net.clone(), gone.clone()));
            let me = self.clone();
            let began = std::thread::Builder::new().name("live pause".into()).spawn(move || {
                if let Some((_, g)) = last { g.wait(); } else if let Some(g) = &me.after { g.wait(); }
                let why = me.fill(&net);
                net.close();
                gone.tell();
                let mut s = lock(&me.state);
                if s.running.as_ref().is_some_and(|r| Arc::ptr_eq(&r.0, &net)) { if why != Fail::Closed { log::info!("live pause: the channel ended: {why:?}"); } s.fail = Some(why); }
                me.more.notify_all();
            });
            if began.is_err() { s.fail = Some(Fail::Unsaved); }
        }
        Reader { pos: Mutex::new((s.from, None)), left: AtomicBool::new(false), shift: self.clone() }
    }
    fn fill(&self, net: &Arc<Net>) -> Fail {
        if net.closed() { return Fail::Closed; }
        if let Err(e) = std::fs::create_dir_all(&self.dir) { log::warn!("live pause: {e}"); return Fail::Unsaved; }
        let mut out: Option<File> = None;
        (self.pump)(net, &mut |b| {
            let mut b = b;
            while !b.is_empty() {
                if net.closed() { return Err(Fail::Closed); }
                let end = lock(&self.state).end;
                let at = end % self.block;
                let n = b.len().min((self.block - at) as usize);
                let saved = (|| { if out.is_none() || at == 0 { out = Some(File::create(self.file(end))?); } out.as_mut().map_or(Ok(()), |f| f.write_all(&b[..n])) })();
                if let Err(e) = saved { log::warn!("live pause: it can't be saved: {e}"); return Err(Fail::Unsaved); }
                b = &b[n..];
                let mut s = lock(&self.state);
                // Begun again meanwhile: its files aren't these.
                if net.closed() { return Err(Fail::Closed); }
                let now = (self.clock)();
                s.began.get_or_insert(now);
                if s.marks.back().is_none_or(|m| now - m.time >= MARK) { s.marks.push_back(Mark { time: now, at: end }); }
                s.end = end + n as u64;
                self.evict(&mut s, now);
                self.more.notify_all();
            }
            Ok(())
        })
    }
    /// Drops whole files from the front while what follows still covers the time.
    fn evict(&self, s: &mut State, now: i64) {
        while s.end - s.start > self.block {
            let next = s.start + self.block;
            let Some(covered) = s.marks.iter().rev().find(|m| m.at <= next).map(|m| m.time) else { return };
            if now - covered < self.keep_ms && s.end - s.start <= self.keep_bytes { return; }
            let _ = std::fs::remove_file(self.file(s.start));
            s.start = next;
            while s.marks.get(1).is_some_and(|m| m.at <= next) { s.marks.pop_front(); }
        }
    }

    /// When what is `pos` ms into this reader arrived.
    fn head(s: &State, pos: i64) -> Option<i64> { s.base.or(s.began).map(|t| t + pos) }
    /// How far behind live the picture is and how far back it can go, in ms. `pos`: where the player is since it was opened.
    pub fn stand(&self, pos: i64) -> Option<(i64, i64)> {
        let s = lock(&self.state);
        let now = (self.clock)();
        let oldest = s.marks.iter().find(|m| m.at >= s.start)?.time;
        Some(((now - Self::head(&s, pos)?).max(0), now - oldest))
    }
    /// Where a step from the picture is counted from; `loaded`: ms the player has ready beyond `pos`. Asked now and then, so the
    /// server's first burst is noticed: without it, 10 s back landed on the same picture.
    pub fn arrival(&self, pos: i64, loaded: i64) -> Option<i64> {
        let mut s = lock(&self.state);
        let at = Self::head(&s, pos)?;
        s.burst = s.burst.max(at + loaded - (self.clock)()).min(MAX_BURST);
        Some(at - s.burst)
    }
    /// The next reader starts with what arrived at `time`, or as near live as plays at once. False: nothing is kept yet.
    pub fn place(&self, time: i64) -> bool {
        let mut s = lock(&self.state);
        let time = time.min((self.clock)() - LIVE);
        let Some(m) = s.marks.iter().rev().filter(|m| m.at >= s.start).find(|m| m.time <= time).or_else(|| s.marks.iter().find(|m| m.at >= s.start)).copied() else { return false };
        (s.from, s.base, s.placed, s.burst) = (m.at, Some(m.time), true, 0);
        true
    }
    /// Why it can't go on being kept, when that is so.
    pub fn unable(&self) -> bool { matches!(lock(&self.state).fail, Some(Fail::Unsaved | Fail::Unfit(_) | Fail::NotVideo { playlist: true })) }

    /// Ends the connection; the files go once it has closed.
    pub fn close(&self) -> Arc<Gone> {
        self.closed.store(true, Relaxed);
        let mut s = lock(&self.state);
        s.fail.get_or_insert(Fail::Closed);
        self.more.notify_all();
        let (dir, last) = (self.dir.clone(), s.running.take());
        let gone = last.as_ref().map_or_else(|| { let g = Arc::new(Gone::default()); g.tell(); g }, |r| r.1.clone());
        let g = gone.clone();
        if let Some((net, _)) = last { net.close(); }
        std::thread::spawn(move || { g.wait(); let _ = std::fs::remove_dir_all(dir); });
        gone
    }
}

/// What the player reads. [`stop`](Self::stop) wakes a read that waits for more.
pub struct Reader { shift: Arc<Shift>, pos: Mutex<(u64, Option<(PathBuf, File)>)>, left: AtomicBool }
impl Reader {
    pub fn stop(&self) { self.left.store(true, Relaxed); let _s = lock(&self.shift.state); self.shift.more.notify_all(); }
    pub fn read(&self, b: &mut [u8]) -> Result<usize, Fail> {
        let mut at = lock(&self.pos);
        let me = &self.shift;
        let n = {
            let mut s = lock(&me.state);
            loop {
                if self.left.load(Relaxed) { return Err(Fail::Closed); }
                if at.0 < s.start { return Err(Fail::Lost); }
                if at.0 < s.end { break; }
                if let Some(f) = &s.fail { return Err(f.clone()); }
                s = me.more.wait(s).unwrap_or_else(|e| e.into_inner());
            }
            (b.len() as u64).min(s.end - at.0).min(me.block - at.0 % me.block) as usize
        };
        let name = me.file(at.0);
        (|| {
            if at.1.as_ref().is_none_or(|f| f.0 != name) { at.1 = Some((name.clone(), File::open(&name)?)); }
            let from = at.0 % me.block;
            if let Some((_, f)) = &mut at.1 { f.seek(SeekFrom::Start(from))?; f.read_exact(&mut b[..n])?; }
            std::io::Result::Ok(())
        })().map_err(|_| Fail::Lost)?;
        at.0 += n as u64;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc::{Receiver, Sender, channel}, time::{Duration, Instant}, sync::atomic::AtomicI64};

    /// Each test its own clock would need a thread's; they share one that only goes up.
    static NOW: AtomicI64 = AtomicI64::new(1_000_000);
    static ALONE: Mutex<()> = Mutex::new(());
    fn now() -> i64 { NOW.load(Relaxed) }
    fn later(ms: i64) { NOW.fetch_add(ms, Relaxed); }
    /// A stream handed over piece by piece; an empty piece ends it.
    fn feed() -> (Sender<Vec<u8>>, Pump) {
        let (to, from): (_, Receiver<Vec<u8>>) = channel();
        let from = Mutex::new(from);
        (to, Box::new(move |net, out| loop {
            if net.closed() { return Fail::Closed; }
            match lock(&from).recv_timeout(Duration::from_millis(5)) { Ok(b) if b.is_empty() => return Fail::Lost, Ok(b) => if let Err(e) = out(&b) { return e; }, Err(_) => {} }
        }))
    }
    fn shift(dir: &Path, pump: Pump, keep_ms: i64, keep_bytes: u64) -> Arc<Shift> { Shift::with(&dir.join("a"), keep_ms, keep_bytes, 100, now, &Http::new(), pump, None) }
    fn take(r: &Reader, n: usize) -> Result<Vec<u8>, Fail> { let mut v = vec![0; n]; let mut got = 0; while got < n { got += r.read(&mut v[got..])?; } Ok(v) }
    fn bytes(from: usize, n: usize) -> Vec<u8> { (from..from + n).map(|i| i as u8).collect() }
    fn until(s: &Shift, end: u64) { let t = Instant::now(); while lock(&s.state).end < end { assert!(t.elapsed().as_secs() < 5); std::thread::sleep(Duration::from_millis(2)); } }

    #[test] fn it_reads_across_files_and_again_from_an_earlier_time() {
        let (_one, d) = (lock(&ALONE), tempfile::tempdir().unwrap());
        let (to, p) = feed();
        let s = shift(d.path(), p, 60_000, 1_000);
        let r = s.open();
        let start = now();
        to.send(bytes(0, 150)).unwrap(); until(&s, 150);
        later(10_000);
        to.send(bytes(150, 150)).unwrap();
        assert_eq!(take(&r, 300).unwrap(), bytes(0, 300));
        assert_eq!(s.stand(2_000), Some((8_000, 10_000)));
        later(5_000);
        assert!(s.place(start + 9_999));
        assert_eq!(take(&s.open(), 100).unwrap(), bytes(0, 100));
        assert_eq!(s.stand(1_000), Some((14_000, 15_000)));
        assert!(s.place(i64::MAX)); // live
        assert_eq!(take(&s.open(), 100).unwrap(), bytes(150, 100));
        assert_eq!(s.stand(0).unwrap().0, 5_000);
        // The player has 7 s ready, of which 5 can have come one by one.
        assert_eq!(s.arrival(0, 7_000), Some(start + 10_000 - 2_000));
        assert_eq!(s.arrival(1_000, 0), Some(start + 11_000 - 2_000));
        s.close();
    }
    #[test] fn the_oldest_file_goes_once_the_rest_covers_the_time_or_the_room() {
        let _one = lock(&ALONE);
        for (ms, room) in [(20_000, 1_000), (i64::MAX, 250)] {
            let d = tempfile::tempdir().unwrap();
            let (to, p) = feed();
            let s = shift(d.path(), p, ms, room);
            let r = s.open();
            let t = now();
            for i in 0..6 { to.send(bytes(i * 100, 100)).unwrap(); until(&s, i as u64 * 100 + 100); later(10_000); }
            assert!(now() - s.stand(0).unwrap().1 > t);
            assert_eq!(take(&r, 1), Err(Fail::Lost));
            assert!(!d.path().join("a/0.ts").exists() && std::fs::read_dir(d.path().join("a")).unwrap().count() <= 4);
            assert!(s.place(now()));
            assert_eq!(take(&s.open(), 100).unwrap(), bytes(500, 100));
            s.close();
        }
    }
    #[test] fn an_ended_channel_plays_out_opens_anew_and_leaves_no_files() {
        let (_one, d) = (lock(&ALONE), tempfile::tempdir().unwrap());
        let (to, p) = feed();
        let s = shift(d.path(), p, 60_000, 1_000);
        let r = s.open();
        to.send(bytes(0, 50)).unwrap(); to.send(vec![]).unwrap();
        assert_eq!(take(&r, 50).unwrap(), bytes(0, 50));
        assert_eq!(take(&r, 1), Err(Fail::Lost));
        let r = s.open();
        to.send(bytes(7, 20)).unwrap();
        assert_eq!(take(&r, 20).unwrap(), bytes(7, 20));
        s.close();
        assert_eq!(take(&r, 1), Err(Fail::Closed));
        let t = Instant::now();
        while d.path().join("a").exists() { assert!(t.elapsed().as_secs() < 5); std::thread::sleep(Duration::from_millis(10)); }
    }
    #[test] fn the_next_channel_opens_after_the_last_connection_is_closed() {
        let d = tempfile::tempdir().unwrap();
        let said = Arc::new(Mutex::new(vec![]));
        let (a, b) = (said.clone(), said.clone());
        let old = Shift::with(&d.path().join("old"), 1, 1, 100, now_ms, &Http::new(), Box::new(move |net, _| { while !net.closed() { std::thread::sleep(Duration::from_millis(1)); } std::thread::sleep(Duration::from_millis(100)); lock(&a).push("closed"); Fail::Closed }), None);
        old.open();
        std::thread::sleep(Duration::from_millis(30));
        let new = Shift::with(&d.path().join("new"), 1, 1, 100, now_ms, &Http::new(), Box::new(move |_, out| { lock(&b).push("opened"); let _ = out(&[1]); Fail::Lost }), Some(old.close()));
        take(&new.open(), 1).unwrap();
        assert_eq!(*lock(&said), ["closed", "opened"]);
        new.close();
    }
    #[test] fn a_real_channel_refused_at_first_is_asked_for_again_and_a_missing_one_is_not() {
        use crate::http::testing::{Answer, Server};
        let n = std::sync::atomic::AtomicUsize::new(0);
        let web = Server::new(move |p, _| match (p, n.fetch_add(1, Relaxed)) { ("/no.ts", _) => Answer::status(404), (_, 0) => Answer::status(409), (_, 1) => Answer::status(500), _ => vec![0x47; 5_000].into() });
        let d = tempfile::tempdir().unwrap();
        let go = |p: &str, is_hls| Shift::new(&d.path().join(&p[1..]), 1, 1 << 30, &Http::new(), StreamRequest { url: format!("{}{p}", web.base), headers: vec![], manifest_type: None, keys: vec![] }, is_hls, None);
        let s = go("/a.ts", false);
        assert_eq!(take(&s.open(), 5_000).unwrap(), vec![0x47; 5_000]);
        s.close().wait();
        assert_eq!(take(&go("/no.ts", false).open(), 1), Err(Fail::Status(404)));
        assert_eq!(web.seen.lock().unwrap().iter().filter(|p| p.contains("no.ts")).count(), 1);
    }
    #[test] fn a_playlist_starts_near_live_and_one_it_cannot_keep_says_so() {
        use crate::http::testing::Server;
        let web = Server::new(|p, _| match p {
            "/a.m3u8" => format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:10\n{}", (10..30).map(|i| format!("#EXTINF:2,\n/s{i}\n")).collect::<String>()).into(),
            "/f.m3u8" => "#EXTM3U\n#EXT-X-MAP:URI=\"i\"\n#EXTINF:2,\na.m4s\n".into(),
            p => p.as_bytes().to_vec().into(),
        });
        let d = tempfile::tempdir().unwrap();
        let go = |p: &str| Shift::new(&d.path().join(&p[1..]), 1, 1 << 30, &Http::new(), StreamRequest { url: format!("{}{p}", web.base), headers: vec![], manifest_type: None, keys: vec![] }, true, None);
        let s = go("/a.m3u8");
        assert_eq!(take(&s.open(), 12).unwrap(), b"/s27/s28/s29");
        s.close().wait();
        let s = go("/f.m3u8");
        assert_eq!(take(&s.open(), 1), Err(Fail::Unfit("fMP4")));
        assert!(s.unable());
    }
    #[test] fn a_reader_that_is_stopped_wakes_up() {
        let d = tempfile::tempdir().unwrap();
        let (_to, p) = feed();
        let s = shift(d.path(), p, 1_000, 1_000);
        let r = Arc::new(s.open());
        let t = { let r = r.clone(); std::thread::spawn(move || take(&r, 1)) };
        std::thread::sleep(Duration::from_millis(30));
        r.stop();
        assert_eq!(t.join().unwrap(), Err(Fail::Closed));
        s.close();
    }
    #[test] fn room_speeds_and_labels() {
        assert_eq!([642 << 20, 370 << 20, 8 << 30].map(room), [321 << 20, 0, 4 << 30]);
        assert_eq!([(0, 1), (2, 1), (4, 1), (4, -1), (-3, 1), (-2, -1)].map(|(s, d)| next_scan(s, d)), [2, 3, 4, -2, 2, -3]);
        assert_eq!([label(155_000), label(3_725_000)], ["-2:35", "-1:02:05"]);
        assert_eq!([fraction(0, 0), fraction(30, 120), fraction(200, 120)], [1.0, 0.75, 0.0]);
    }
}
