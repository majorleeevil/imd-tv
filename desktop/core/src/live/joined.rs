//! A live MPEG-TS stream that keeps going when the provider ends or stalls the connection (1.5's LiveTsDataSource). Some send
//! live TV as pieces over one connection: about 30 s at once, more every 10 s, then they close it after 45. The next connection
//! starts by repeating video already passed on; that is found by its bytes, or by the stream's own clock, and left out.
use super::{Fail, Source, patient, rest};
use std::time::{Duration, Instant};

const SYNC: u8 = 0x47;
/// 16 packets: enough to be found again for sure.
const TAIL: usize = 188 * 16;
const MIN_NEEDLE: usize = 188 * 4;
const MAX_FAILURES: u32 = 4;
const CHUNK: usize = 64 * 1024;
const WINDOW: usize = 48 << 20;
const OLDER: Duration = Duration::from_secs(14);
/// The clock (PCR) counts 90,000 a second and starts again after 33 bits.
const MASK: i64 = (1 << 33) - 1;
const MAX_REPEAT: i64 = 45 * 90_000;
const MAX_GAP: i64 = 45 * 90_000;
/// The last clock seen can be a little older than the last byte.
const SLACK: i64 = 90_000;

fn looks_like_ts(b: &[u8]) -> bool { b.first() == Some(&SYNC) || (0..188.min(b.len().saturating_sub(188))).any(|i| b[i] == SYNC && b[i + 188] == SYNC) }
/// The clock of the packet at `i`, if it carries one.
fn pcr(b: &[u8], i: usize) -> Option<i64> {
    if b[i + 3] & 0x20 == 0 || b[i + 4] < 7 || b[i + 5] & 0x10 == 0 { return None; }
    Some((0..4).fold(0i64, |t, k| t << 8 | b[i + 6 + k] as i64) << 1 | (b[i + 10] >> 7) as i64)
}
fn pid(b: &[u8], i: usize) -> i64 { ((b[i + 1] & 0x1F) as i64) << 8 | b[i + 2] as i64 }
/// Where the first whole packet in `from..to` starts, when that is sure.
fn first_packet(b: &[u8], from: usize, to: usize) -> Option<usize> { (from..(from + 188).min(to.saturating_sub(376))).find(|&i| b[i] == SYNC && b[i + 188] == SYNC && b[i + 376] == SYNC) }

pub struct Joined<S> {
    src: S,
    stop: Box<dyn Fn() -> bool + Send>,
    /// Connections in a row that work but have nothing new. Live pause reads faster than it plays, so it catches up and waits more.
    retries: u32,
    window: Duration,
    /// Between tries: half a second more each time.
    step: u64,
    tail: Vec<u8>,
    /// The last clock passed on, and its PID.
    clock: i64, clock_pid: i64,
    pending: Vec<u8>, at: usize,
    failures: u32, empty: u32,
    total: u64,
    first: bool,
    /// Connections in a row that sent everything so far again, and nothing more.
    repeats: u32,
}

impl<S: Source> Joined<S> {
    pub fn new(src: S, retries: u32, stop: impl Fn() -> bool + Send + 'static) -> Self {
        Self { src, stop: Box::new(stop), retries, window: Duration::from_secs(6), step: 500, tail: vec![], clock: -1, clock_pid: -1, pending: vec![], at: 0, failures: 0, empty: 0, total: 0, first: true, repeats: 0 }
    }
    pub fn open(&mut self) -> Result<(), Fail> { let (src, stop) = (&mut self.src, &self.stop); patient(&**stop, || src.open()) }

    /// Waits for more; never 0.
    pub fn read(&mut self, b: &mut [u8]) -> Result<usize, Fail> {
        loop {
            if (self.stop)() { return Err(Fail::Closed); }
            if self.at < self.pending.len() {
                let n = b.len().min(self.pending.len() - self.at);
                b[..n].copy_from_slice(&self.pending[self.at..self.at + n]);
                self.at += n;
                if self.at == self.pending.len() { (self.pending, self.at) = (vec![], 0); }
                self.remember(&b[..n]);
                return Ok(n);
            }
            let ended = match self.src.read(b) {
                Ok(0) => true,
                Ok(n) => { self.remember(&b[..n]); (self.failures, self.empty) = (0, 0); return Ok(n); }
                Err(_) => false,
            };
            if (self.stop)() { return Err(Fail::Closed); }
            // Connecting again to a short text went on for ever. It all fits in `tail`.
            if ended && self.first && (1..=TAIL as u64).contains(&self.total) && !looks_like_ts(&self.tail) {
                return Err(Fail::NotVideo { playlist: String::from_utf8_lossy(&self.tail).trim_start_matches('\u{feff}').trim_start().starts_with("#EXTM3U") });
            }
            self.reconnect()?;
        }
    }

    /// Opens the stream again and queues what follows the bytes already passed on.
    fn reconnect(&mut self) -> Result<(), Fail> {
        self.first = false;
        loop {
            if (self.stop)() { return Err(Fail::Closed); }
            if self.repeats >= 3 { return Err(Fail::Repeats); }
            self.failures += 1;
            if self.failures > MAX_FAILURES || self.empty >= self.retries { return Err(Fail::Lost); }
            let n = self.failures + self.empty;
            if n > 1 && !rest((self.step * (n as u64 - 1)).min(self.step * 6), &*self.stop) { return Err(Fail::Closed); }
            if self.src.open().is_err() { continue; }
            if (self.stop)() { return Err(Fail::Closed); }
            match self.align() { Ok(new) => { log::info!("live: connected again (try {n}, {} new)", new.len()); (self.pending, self.at) = (new, 0); return Ok(()); } Err(_) if (self.stop)() => return Err(Fail::Closed), Err(_) => {} }
        }
    }

    /// Reads the new connection until the last bytes passed on are found, and gives what follows them; at the end of the window,
    /// everything read: better a repeat than a gap. The stream's own clock ends the search sooner as long as it runs on steadily:
    /// a connection that starts a little later repeats nothing. While that clock says it is all older video the search goes on
    /// longer, and a connection that ends there gives nothing.
    fn align(&mut self) -> std::io::Result<Vec<u8>> {
        let needle = self.tail.clone();
        if needle.len() < MIN_NEEDLE { return Ok(vec![]); }
        // Knuth-Morris-Pratt.
        let mut back = vec![0; needle.len()];
        let mut k = 0;
        for i in 1..needle.len() {
            while k > 0 && needle[i] != needle[k] { k = back[k - 1]; }
            if needle[i] == needle[k] { k += 1; }
            back[i] = k;
        }
        let mut got: Vec<u8> = Vec::with_capacity(1 << 20);
        let mut matched = 0;
        let until = Instant::now() + self.window;
        // -1: the clock can't be used; some providers' jumps by minutes between pieces.
        let mut last = self.clock;
        let mut before = -1;
        let (mut packet, mut lost) = (None, 0);
        let mut started = false; // a clock was seen: this connection repeats something
        let mut newer = None; // the first packet after what was passed on
        loop {
            if (self.stop)() { return Err(std::io::ErrorKind::Interrupted.into()); }
            let size = got.len();
            got.resize(size + CHUNK, 0);
            let n = self.src.read(&mut got[size..]);
            got.truncate(size + *n.as_ref().unwrap_or(&0));
            if n? == 0 {
                if !started || last < 0 || newer.is_some() { break; }
                // A server behind the last one: the next connection may be further on.
                self.failures = 0; self.empty += 1; self.repeats = 0;
                log::info!("live: only older video in {size} bytes, not played again");
                return Ok(vec![]);
            }
            for i in size..got.len() {
                while matched > 0 && got[i] != needle[matched] { matched = back[matched - 1]; }
                if got[i] == needle[matched] { matched += 1; }
                if matched == needle.len() {
                    self.failures = 0;
                    if i + 1 < got.len() { self.empty = 0; self.repeats = 0; } else { self.empty += 1; self.repeats = if i as u64 + 1 == self.total { self.repeats + 1 } else { 0 }; }
                    return Ok(got.split_off(i + 1));
                }
            }
            if last >= 0 {
                if packet.is_none() { packet = first_packet(&got, lost, got.len()); if packet.is_none() { lost = lost.max(got.len().saturating_sub(564)); } }
                while let Some(at) = packet.filter(|p| p + 188 <= got.len()) {
                    if got[at] != SYNC { (lost, packet) = (at, None); break; } // the bytes are still compared
                    packet = Some(at + 188);
                    let Some(t) = pcr(&got, at) else { continue };
                    let ahead = { let d = (t - last) & MASK; if d > MASK / 2 { d - MASK - 1 } else { d } };
                    if pid(&got, at) != self.clock_pid || !(-MAX_REPEAT..=MAX_GAP).contains(&ahead) || before >= 0 && ((t - before) & MASK) > SLACK { last = -1; break; }
                    before = t;
                    if !started && ahead > 0 { return Ok(got); }
                    started = true;
                    if ahead > 0 && newer.is_none() { newer = Some(at); }
                    if ahead > SLACK { return Ok(got.split_off(newer.unwrap_or(0))); }
                }
            }
            let end = if started && last >= 0 && newer.is_none() { until + OLDER } else { until };
            if got.len() >= WINDOW || Instant::now() >= end { break; }
        }
        // By a steady clock, only the end is new.
        Ok(if last >= 0 && let Some(n) = newer { got.split_off(n) } else { got })
    }

    fn remember(&mut self, b: &[u8]) {
        self.total += b.len() as u64;
        if let Some(p) = first_packet(b, 0, b.len()) {
            let mut i = p + (b.len() - p) / 188 * 188;
            while i > p { i -= 188; if b[i] == SYNC && let Some(t) = pcr(b, i) { (self.clock, self.clock_pid) = (t, pid(b, i)); break; } }
        }
        self.tail.extend_from_slice(&b[b.len().saturating_sub(TAIL)..]);
        let over = self.tail.len().saturating_sub(TAIL);
        self.tail.drain(..over);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst}};

    /// Each open serves the next answer; None: it fails.
    struct Fake { answers: Vec<Option<Vec<u8>>>, opens: Arc<AtomicUsize>, read: Arc<AtomicUsize>, cur: Vec<u8>, pos: usize, on_open: Box<dyn Fn(usize) + Send> }
    fn fake(answers: Vec<Option<Vec<u8>>>) -> Fake { Fake { answers, opens: Default::default(), read: Default::default(), cur: vec![], pos: 0, on_open: Box::new(|_| ()) } }
    fn all(l: Vec<Vec<u8>>) -> Fake { fake(l.into_iter().map(Some).collect()) }
    impl Source for Fake {
        fn open(&mut self) -> Result<(), Fail> { let n = self.opens.fetch_add(1, SeqCst); (self.on_open)(n + 1); self.cur = self.answers.get(n).cloned().flatten().ok_or(Fail::Lost)?; self.pos = 0; Ok(()) }
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let n = b.len().min(self.cur.len() - self.pos).min(7000); // odd pieces, so the join falls inside a read
            b[..n].copy_from_slice(&self.cur[self.pos..self.pos + n]); self.pos += n;
            self.read.fetch_add(n, SeqCst);
            Ok(n)
        }
    }
    fn joined(f: Fake) -> Joined<Fake> { Joined { step: 1, ..Joined::new(f, 4, || false) } }
    fn drain(mut j: Joined<Fake>, max: usize) -> (Vec<u8>, Option<Fail>) {
        j.open().unwrap();
        let (mut out, mut b) = (vec![], vec![0; 10_000]);
        while out.len() < max { match j.read(&mut b) { Ok(n) => out.extend_from_slice(&b[..n]), Err(e) => return (out, Some(e)) } }
        (out, None)
    }
    fn random(seed: u64, n: usize) -> Vec<u8> { let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1; (0..n).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 24) as u8 }).collect() }
    fn part(from: usize, to: usize) -> Vec<u8> { random(1, 400_000)[from..to].to_vec() }
    /// Packets with a clock every 10, 0.1 s apart; another `seed`: other bytes at the same times; `jump`: seconds its clock is off.
    fn ts_with(from: usize, to: usize, seed: u64, jump: i64) -> Vec<u8> {
        (from..to).flat_map(|i| {
            let mut p = random(seed * 100_000 + i as u64, 188);
            (p[0], p[1], p[2], p[3]) = (0x47, 1, 0, 0x10);
            if i % 10 == 0 {
                let t = ((1i64 << 33) - 900_000 + i as i64 * 900 + jump * 90_000) & MASK; // starts again at 0 on the way
                (p[3], p[4], p[5]) = (0x30, 7, 0x10);
                for k in 0..4 { p[6 + k] = (t >> (25 - 8 * k)) as u8; }
                p[10] = (t << 7) as u8;
            }
            p
        }).collect()
    }
    fn ts(from: usize, to: usize) -> Vec<u8> { ts_with(from, to, 1, 0) }

    #[test] fn a_closed_connection_goes_on_without_repeating() { assert!(drain(joined(all(vec![part(0, 200_000), part(100_000, 300_000), part(250_000, 400_000)])), 400_000).0 == part(0, 400_000)); }
    #[test] fn one_that_repeats_nothing_is_passed_on_at_once() {
        let f = all(vec![ts(0, 900), ts(1_100, 9_000)]);
        let read = f.read.clone();
        assert!(drain(joined(f), 900 * 188 + 1).1.is_none());
        assert!(read.load(SeqCst) - 900 * 188 < 80_000, "held back {}", read.load(SeqCst) - 900 * 188);
    }
    #[test] fn a_repeat_whose_clock_jumps_still_joins_exactly() {
        for jump in [600, -600, 60, -60] {
            let v = [ts(0, 400), ts_with(400, 900, 1, jump), ts(900, 3_000)].concat();
            for cut in [800, 1_200] { assert!(drain(joined(all(vec![v[..cut * 188].to_vec(), v[200 * 188..].to_vec()])), v.len()).0 == v, "jump {jump} cut {cut}"); }
        }
    }
    #[test] fn a_repeat_with_other_bytes_is_left_out_by_its_clock() { assert!(drain(joined(all(vec![ts(0, 900), ts_with(500, 3_000, 2, 0)])), 3_000 * 188).0 == [ts(0, 900), ts_with(900, 3_000, 2, 0)].concat()); }
    #[test] fn a_repeat_with_the_same_bytes_joins_exactly() { assert!(drain(joined(all(vec![ts(0, 905), ts(500, 1_203), ts(700, 3_000)])), 3_000 * 188).0 == ts(0, 3_000)); }
    #[test] fn a_connection_with_only_older_video_is_not_played_again() { assert!(drain(joined(all(vec![ts(0, 900), ts(200, 600), ts(300, 700), ts(500, 3_000)])), 3_000 * 188).0 == ts(0, 3_000)); }
    #[test] fn only_the_new_end_of_a_short_connection_is_played() { assert!(drain(joined(all(vec![ts(0, 900), ts_with(500, 910, 2, 0), ts_with(500, 3_000, 2, 0)])), 3_000 * 188).0 == [ts(0, 900), ts_with(900, 3_000, 2, 0)].concat()); }
    #[test] fn a_server_that_stays_behind_ends_the_stream() {
        let f = all([vec![ts(0, 900)], vec![ts(200, 600); 20]].concat());
        let opens = f.opens.clone();
        let (got, why) = drain(joined(f), 3_000 * 188);
        assert!(got == ts(0, 900) && why == Some(Fail::Lost) && opens.load(SeqCst) <= 6);
    }
    #[test] fn a_slow_repeat_is_searched_to_its_end() { assert!(drain(Joined { window: Duration::ZERO, ..joined(all(vec![ts(0, 900), ts(200, 3_000)])) }, 3_000 * 188).0 == ts(0, 3_000)); }
    #[test] fn without_a_join_the_new_video_is_passed_on_as_it_came() { let other = random(2, 50_000); assert!(drain(joined(all(vec![part(0, 100_000), other.clone()])), 150_000).0 == [part(0, 100_000), other].concat()); }
    #[test] fn nothing_new_does_not_end_a_patient_stream() {
        let l = || all([vec![part(0, 100_000)], vec![part(20_000, 100_000); 4], vec![part(0, 400_000)]].concat());
        assert_eq!(drain(Joined { retries: 6, ..joined(l()) }, 400_000).0.len(), 400_000);
        assert_eq!(drain(joined(l()), 400_000).0.len(), 100_000);
    }
    #[test] fn a_connection_with_a_little_more_is_not_a_failure() { assert!(drain(joined(all((1..=8).map(|i| part(0, i * 50_000)).collect())), 400_000).0 == part(0, 400_000)); }
    #[test] fn the_same_file_on_every_connection_ends() {
        let f = all([vec![part(0, 100_000); 10], vec![part(0, 400_000)]].concat());
        let opens = f.opens.clone();
        assert_eq!(drain(Joined { retries: 8, ..joined(f) }, 400_000).1, Some(Fail::Repeats));
        assert!(opens.load(SeqCst) <= 4);
    }
    #[test] fn it_gives_up_when_nothing_answers() {
        let f = fake(vec![Some(part(0, 10_000)), None, None, None, None, None]);
        let opens = f.opens.clone();
        let (got, why) = drain(joined(f), 1_000_000);
        assert!(got.len() == 10_000 && why == Some(Fail::Lost) && opens.load(SeqCst) <= 5);
    }
    #[test] fn a_short_text_is_told_at_once_and_a_short_video_is_not_one() {
        let why = |t: &str| { let f = all(vec![t.as_bytes().to_vec(); 9]); let o = f.opens.clone(); let e = drain(joined(f), 100_000).1; (o.load(SeqCst), e) };
        assert_eq!(why("Too many connections for user bob"), (1, Some(Fail::NotVideo { playlist: false })));
        assert_eq!(why("\u{feff}#EXTM3U\n#EXTINF:10,\n/hls/1_1.ts\n"), (1, Some(Fail::NotVideo { playlist: true })));
        let short: Vec<u8> = (0..188 * 4).map(|i| if i % 188 == 0 { 0x47 } else { 1 }).collect();
        let f = all(vec![short; 20]);
        let opens = f.opens.clone();
        drain(joined(f), 100_000);
        assert!(opens.load(SeqCst) > 1);
    }
    #[test] fn a_channel_left_while_it_connects_reads_nothing_more() {
        let left = Arc::new(AtomicBool::new(false));
        let (l, f) = (left.clone(), all(vec![part(0, 8_000), part(0, 50_000)]));
        let read = f.read.clone();
        let mut j = Joined { step: 1, ..Joined::new(Fake { on_open: Box::new(move |n| if n == 2 { l.store(true, SeqCst) }), ..f }, 4, move || left.load(SeqCst)) };
        j.open().unwrap();
        let mut b = vec![0; 10_000];
        let e = loop { if let Err(e) = j.read(&mut b) { break e; } };
        assert_eq!((e, read.load(SeqCst)), (Fail::Closed, 8_000));
    }
}
