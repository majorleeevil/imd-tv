//! Live channels read by the app itself, for the player: joined when the provider breaks off, and kept while live pause is on.
use imd_core::{http::Http, live::{Direct, Fail, Gone, shift::{self, Shift}}, smb::{Share, ShareFile}, source::stream_headers::StreamRequest};
use imd_player::{Feed, Reader, Why};
use std::{path::{Path, PathBuf}, sync::{Arc, Weak, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed}}};

fn why(f: Fail) -> Why { match f { Fail::Status(404 | 410) => Why::Gone, Fail::Status(400..500) | Fail::NotVideo { .. } => Why::Refused, _ => Why::NoAnswer } }
/// Called when the channel can't be played this way; `true`: mpv has to open the address itself.
pub type Unfit = Arc<dyn Fn(bool) + Send + Sync>;

pub struct Kept { pub shift: Arc<Shift>, pub unfit: Unfit }
impl Feed for Kept { fn open(&self) -> Arc<dyn Reader> { Arc::new(KeptReader(self.shift.open(), self.shift.clone(), self.unfit.clone())) } }
struct KeptReader(shift::Reader, Arc<Shift>, Unfit);
impl Reader for KeptReader {
    fn read(&self, b: &mut [u8]) -> Result<usize, Why> { self.0.read(b).map_err(|e| { if self.1.unable() { (self.2)(!matches!(e, Fail::Unsaved)); } why(e) }) }
    fn stop(&self) { self.0.stop() }
}

pub struct Straight { pub http: Weak<crate::engine::Engine>, pub r: StreamRequest, pub after: Option<Arc<Gone>>, pub unfit: Unfit }
impl Feed for Straight { fn open(&self) -> Arc<dyn Reader> { Arc::new(StraightReader(self.http.upgrade().map(|e| Direct::new(&e.http, self.r.clone(), self.after.clone())), self.unfit.clone())) } }
struct StraightReader(Option<Direct>, Unfit);
impl Reader for StraightReader {
    fn read(&self, b: &mut [u8]) -> Result<usize, Why> { self.0.as_ref().map_or(Err(Why::NoAnswer), |d| d.read(b).map_err(|e| { if e == (Fail::NotVideo { playlist: true }) { (self.1)(true); } why(e) })) }
    fn stop(&self) { if let Some(d) = &self.0 { d.stop(); } }
}

/// A film on a network share, read from any place in it.
pub struct OnShare { pub share: Share, pub path: String }
impl Feed for OnShare { fn open(&self) -> Arc<dyn Reader> {
    let file = ShareFile::open(&self.share, &self.path).map_err(|e| { log::warn!("network share: {e}"); match e { imd_core::Error::Http(_) => Why::Refused, imd_core::Error::Data(_) => Why::Gone, _ => Why::NoAnswer } });
    Arc::new(ShareReader { file, at: Default::default(), stopped: Default::default() })
} }
struct ShareReader { file: Result<ShareFile, Why>, at: AtomicU64, stopped: AtomicBool }
impl Reader for ShareReader {
    fn read(&self, b: &mut [u8]) -> Result<usize, Why> {
        if self.stopped.load(Relaxed) { return Ok(0); }
        let n = self.file.as_ref().map_err(|w| *w)?.read_at(b, self.at.load(Relaxed)).map_err(|_| Why::NoAnswer)?;
        self.at.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
    fn stop(&self) { self.stopped.store(true, Relaxed) }
    fn size(&self) -> Option<u64> { self.file.as_ref().ok().map(|f| f.size) }
    fn seek(&self, to: u64) { self.at.store(to, Relaxed) }
}

/// What a link is, as far as reading it here goes: (MPEG-TS, HLS). A portal's usual link (…&extension=ts) counts for live pause only.
pub fn kind(r: &StreamRequest, keeping: bool) -> (bool, bool) {
    if let Some(m) = &r.manifest_type { return (false, m == "hls"); }
    let Ok(u) = url::Url::parse(&r.url) else { return (false, false) };
    if !matches!(u.scheme(), "http" | "https") { return (false, false); }
    let last = u.path().rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    (last.ends_with(".ts") || keeping && u.query_pairs().any(|(k, v)| k == "extension" && v.eq_ignore_ascii_case("ts")), last.ends_with(".m3u8"))
}

/// Where live pause keeps channels, each in a folder of its own.
pub fn folder(s: &imd_core::settings::Settings) -> PathBuf { let d = s.word("liveDir"); std::path::absolute(if d.is_empty() { crate::cache_dir() } else { d.into() }).unwrap_or_default().join("IMD TV Live Pause") }
/// Room for one there; None: too little is free, or it is switched off.
pub fn begin(s: &imd_core::settings::Settings, http: &Http, r: StreamRequest, is_hls: bool, after: Option<Arc<Gone>>) -> Option<Arc<Shift>> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let minutes = s.num("timeshiftMinutes");
    if minutes <= 0 { return None; }
    let dir = folder(s);
    let n = shift::room(imd_core::record::free_bytes(&dir)? + size(&dir));
    if n == 0 { log::info!("live pause: too little free space"); return None; }
    Some(Shift::new(&dir.join(NEXT.fetch_add(1, Relaxed).to_string()), minutes, n, http, r, is_hls, after))
}
/// What the last channel still takes: it goes.
fn size(dir: &Path) -> u64 { let list = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten(); list(dir).flat_map(|d| list(&d.path()).filter_map(|f| f.metadata().ok()).map(|m| m.len()).collect::<Vec<_>>()).sum() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn what_a_link_is() {
        let k = |u: &str, m: Option<&str>| [false, true].map(|on| kind(&StreamRequest { url: u.into(), headers: vec![], manifest_type: m.map(Into::into), keys: vec![] }, on));
        assert_eq!(k("http://h/live/u/p/1.ts?t=1", None), [(true, false); 2]);
        assert_eq!(k("http://h/a/index.M3U8", None), [(false, true); 2]);
        assert_eq!(k("http://h/live.php?x=1&extension=ts", None), [(false, false), (true, false)]);
        assert_eq!(k("http://h/1.ts", Some("mpd")), [(false, false); 2]);
        assert_eq!(k("http://h/play/1", Some("hls")), [(false, true); 2]);
        assert_eq!(k("rtsp://h/1.ts", None), [(false, false); 2]);
    }
}
