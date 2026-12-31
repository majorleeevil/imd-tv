//! Live streams read by the app itself: joined without repeats when the provider breaks off (`joined`), and kept for a while so
//! they can be paused and rewound (`shift`).
pub mod joined;
pub mod shift;
use crate::{http::{Http, Req}, source::stream_headers::StreamRequest};
use std::{io::Read, sync::{Arc, Condvar, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};

/// Why a live stream can't be read on.
#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    /// The server's answer to opening it.
    Status(u16),
    /// A short text instead of video; `playlist`: the address of a playlist.
    NotVideo { playlist: bool },
    /// Every connection sends the same again and nothing new: a dead channel.
    Repeats,
    Lost,
    /// It isn't wanted any more.
    Closed,
    /// It couldn't be kept on the disk.
    Unsaved,
    /// Live pause can't keep this kind: "encrypted", "fMP4".
    Unfit(&'static str),
}

/// A connection that can be opened again and again.
pub trait Source: Send {
    /// Closes what is open first.
    fn open(&mut self) -> Result<(), Fail>;
    /// 0: the server ended it. An error is a broken or silent connection.
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize>;
}

/// Longer than the gaps between the bursts some providers send.
const SILENCE: Duration = Duration::from_secs(20);

/// A channel's own connection: [`Net::close`] ends it at once, even in the middle of a read.
pub struct Net { http: Http, stop: AtomicBool }
impl Net {
    pub fn new(http: &Http) -> Arc<Net> { Arc::new(Net { http: http.own(), stop: AtomicBool::new(false) }) }
    pub fn close(&self) { self.stop.store(true, Relaxed); self.http.close(); }
    pub fn closed(&self) -> bool { self.stop.load(Relaxed) }
}
pub struct Web { pub net: Arc<Net>, pub r: StreamRequest, body: Option<Box<dyn Read + Send>> }
impl Web { pub fn new(net: Arc<Net>, r: StreamRequest) -> Web { Web { net, r, body: None } } }
impl Source for Web {
    fn open(&mut self) -> Result<(), Fail> {
        self.body = None;
        let h: Vec<(&str, &str)> = self.r.headers.iter().filter(|h| !h.0.eq_ignore_ascii_case("user-agent")).map(|h| (h.0.as_str(), h.1.as_str())).collect();
        let agent = self.r.headers.iter().find(|h| h.0.eq_ignore_ascii_case("user-agent")).map(|h| h.1.as_str());
        let a = self.net.http.send(&self.r.url, &Req { user_agent: agent, headers: &h, silence: Some(SILENCE), ..Default::default() }).map_err(|_| Fail::Lost)?;
        if self.net.closed() { return Err(Fail::Closed); }
        if !(200..300).contains(&a.status()) { return Err(Fail::Status(a.status())); }
        self.body = Some(Box::new(a.reader()));
        Ok(())
    }
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { self.body.as_mut().map_or(Ok(0), |r| r.read(b)) }
}

/// A provider that still counts the last channel's connection refuses the new one (409, 5xx) for a moment: asked again soon.
pub fn patient<T>(stop: &dyn Fn() -> bool, mut open: impl FnMut() -> Result<T, Fail>) -> Result<T, Fail> {
    for wait in [300, 600, 1_000] {
        match open() { Err(Fail::Status(n)) if n == 409 || n >= 500 => log::info!("live: refused ({n}), asking again in {wait} ms"), r => return r }
        if !rest(wait, stop) { return Err(Fail::Closed); }
    }
    open()
}
/// Sleeps `ms`; false when it was stopped.
fn rest(ms: u64, stop: &dyn Fn() -> bool) -> bool {
    let end = std::time::Instant::now() + Duration::from_millis(ms);
    while !stop() { let left = end.saturating_duration_since(std::time::Instant::now()); if left.is_zero() { return true; } std::thread::sleep(left.min(Duration::from_millis(25))); }
    false
}

/// Tells when a connection has closed: the next stream opens after it, since many logins allow one.
#[derive(Default)]
pub struct Gone { gone: Mutex<bool>, told: Condvar }
impl Gone {
    fn tell(&self) { *lock(&self.gone) = true; self.told.notify_all(); }
    /// At most two seconds, in case it hangs.
    pub fn wait(&self) { let _ = self.told.wait_timeout_while(lock(&self.gone), Duration::from_secs(2), |g| !*g); }
}
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// A channel read straight from the provider, joined without repeats. [`stop`](Self::stop) ends a read at once.
pub struct Direct { net: Arc<Net>, joined: Mutex<(joined::Joined<Web>, bool)>, after: Option<Arc<Gone>> }
impl Direct {
    pub fn new(http: &Http, r: StreamRequest, after: Option<Arc<Gone>>) -> Direct {
        let net = Net::new(http);
        let n = net.clone();
        Direct { joined: Mutex::new((joined::Joined::new(Web::new(net.clone(), r), 4, move || n.closed()), false)), net, after }
    }
    pub fn stop(&self) { self.net.close(); }
    pub fn read(&self, b: &mut [u8]) -> Result<usize, Fail> {
        let mut j = lock(&self.joined);
        if !j.1 { if let Some(g) = &self.after { g.wait(); } j.0.open()?; j.1 = true; }
        j.0.read(b)
    }
}
impl Drop for Direct { fn drop(&mut self) { self.net.close(); } }

#[cfg(test)]
mod tests {
    use super::*;
    /// The provider's one connection must be free again as soon as the channel is left.
    #[test] fn leaving_a_silent_channel_closes_its_connection_at_once() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/1.ts", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut b = [0; 4096];
            let _ = c.read(&mut b);
            c.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nGGGG").unwrap();
            let t = std::time::Instant::now();
            // Until the app hangs up.
            while matches!(c.read(&mut b), Ok(n) if n > 0) {}
            t.elapsed()
        });
        let d = Arc::new(Direct::new(&Http::new(), StreamRequest { url, headers: vec![], manifest_type: None, keys: vec![] }, None));
        let mut b = [0; 100];
        assert_eq!(d.read(&mut b), Ok(4));
        let r = { let d = d.clone(); std::thread::spawn(move || d.read(&mut [0; 100])) };
        std::thread::sleep(Duration::from_millis(50));
        d.stop();
        assert_eq!(r.join().unwrap(), Err(Fail::Closed));
        assert!(server.join().unwrap() < Duration::from_secs(1));
    }
}
