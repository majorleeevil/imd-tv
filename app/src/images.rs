//! Logos and posters: read from the web, a folder or this app's own copies, shrunk to the size shown, and kept in memory up to a limit.
use crate::ui;
use imd_core::http::{Http, Req};
use sha2::{Digest, Sha256};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::{cell::RefCell, collections::{HashMap, HashSet}, io::Read, path::{Path, PathBuf}, sync::{Arc, Condvar, Mutex}, time::Duration};

/// Pictures held in memory, in bytes.
const HELD: usize = 128 << 20;
/// More waiting than this and the oldest are dropped: they have scrolled past.
const WAITING: usize = 120;
const ON_DISK: u64 = 200 << 20;
const BIGGEST: u64 = 12 << 20;

type Size = (u32, u32);
/// A poster. Its corners are cut off here: PosterCard would need a layer of its own on the graphics card for each, which shows when scrolling.
pub const POSTER: Size = (300, 450);
type Pixels = SharedPixelBuffer<Rgba8Pixel>;
/// Several places to look, best first.
type Key = (Vec<String>, Size);

struct Queue { jobs: Mutex<Vec<Key>>, more: Condvar }

struct Held { image: Image, bytes: usize, used: u64 }

/// Lives on the screen thread; `queue` is shared with the readers.
pub struct Images { queue: Arc<Queue>, held: RefCell<HashMap<Key, Held>>, asked: RefCell<HashSet<Key>>, failed: RefCell<HashSet<Key>>, clock: RefCell<u64> }

impl Images {
    /// `sign` puts the login into an address that holds its stand-in; `done` hears, on the screen thread, that more pictures are here.
    pub fn new(http: Arc<Http>, sign: Arc<dyn Fn(&str) -> String + Send + Sync>, cache: PathBuf, done: impl Fn() + Send + Clone + 'static) -> Self {
        let queue = Arc::new(Queue { jobs: Default::default(), more: Condvar::new() });
        let _ = std::fs::create_dir_all(&cache);
        for n in 0..4 {
            let (q, http, sign, cache, done) = (queue.clone(), http.clone(), sign.clone(), cache.clone(), done.clone());
            let _ = std::thread::Builder::new().name(format!("images {n}")).spawn(move || {
                if n == 0 { tidy(&cache); }
                loop {
                    // The last asked for first: it is what is on screen now.
                    let key = { let mut j = q.jobs.lock().unwrap(); loop { if let Some(k) = j.pop() { break k; } j = q.more.wait(j).unwrap(); } };
                    let pixels = key.0.iter().find_map(|from| shrink(&read(&http, &*sign, &cache, from)?, key.1));
                    let done = done.clone();
                    let _ = slint::invoke_from_event_loop(move || { if let Some(a) = ui::app() { a.images.arrived(key, pixels); done(); } });
                }
            });
        }
        Self { queue, held: Default::default(), asked: Default::default(), failed: Default::default(), clock: Default::default() }
    }
    /// The picture if it is here; if not it is fetched, and none for now.
    pub fn get(&self, from: Vec<String>, size: Size) -> Option<Image> {
        let key = (from, size);
        if key.0.is_empty() { return None; }
        let mut now = self.clock.borrow_mut();
        *now += 1;
        if let Some(h) = self.held.borrow_mut().get_mut(&key) { h.used = *now; return Some(h.image.clone()); }
        if self.failed.borrow().contains(&key) || !self.asked.borrow_mut().insert(key.clone()) { return None; }
        let mut j = self.queue.jobs.lock().unwrap();
        j.push(key);
        if j.len() > WAITING { let k = j.remove(0); self.asked.borrow_mut().remove(&k); }
        self.queue.more.notify_one();
        None
    }
    fn arrived(&self, key: Key, pixels: Option<Pixels>) {
        self.asked.borrow_mut().remove(&key);
        let Some(p) = pixels else { self.failed.borrow_mut().insert(key); return };
        let mut held = self.held.borrow_mut();
        let used = *self.clock.borrow();
        held.insert(key, Held { bytes: p.width() as usize * p.height() as usize * 4, image: Image::from_rgba8(p), used });
        let mut sum: usize = held.values().map(|h| h.bytes).sum();
        while sum > HELD && let Some(k) = held.iter().min_by_key(|h| h.1.used).map(|h| h.0.clone()) { sum -= held.remove(&k).map_or(0, |h| h.bytes); }
    }
    /// After an update or a new network: what failed may work now.
    pub fn try_again(&self) { self.failed.borrow_mut().clear(); }
}

fn read(http: &Http, sign: &dyn Fn(&str) -> String, cache: &Path, from: &str) -> Option<Vec<u8>> {
    if !from.starts_with("http://") && !from.starts_with("https://") {
        let f = Path::new(from);
        // Playlists can name anything: only pictures the user put on this computer, which have full paths.
        // Not another computer's (Windows would sign in to it), and not a device, which has no end.
        if !f.is_absolute() || from.starts_with("\\\\") || from.starts_with("//") || !std::fs::metadata(f).ok()?.is_file() { return None; }
        let mut b = Vec::new();
        std::fs::File::open(f).ok()?.take(BIGGEST + 1).read_to_end(&mut b).ok()?;
        return (b.len() as u64 <= BIGGEST).then_some(b);
    }
    let name: String = Sha256::digest(from).iter().map(|b| format!("{b:02x}")).collect();
    let file = cache.join(name);
    if let Ok(b) = std::fs::read(&file) { return Some(b); }
    let bytes = http.get(&sign(from), &Req { timeout: Some(Duration::from_secs(15)), ..Default::default() }).ok()?.bytes(BIGGEST).ok()?;
    if image::guess_format(&bytes).is_ok() { let _ = imd_core::settings::write_whole(&file, &bytes); }
    Some(bytes)
}

fn shrink(bytes: &[u8], size: Size) -> Option<Pixels> {
    let (w, h) = size;
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut l = image::Limits::default();
    (l.max_image_width, l.max_image_height, l.max_alloc) = (Some(8000), Some(8000), Some(200 << 20));
    r.limits(l);
    let i = r.decode().ok()?;
    let shape = |i: image::DynamicImage| { let (iw, ih) = (i.width(), i.height()); let (cw, ch) = (iw.min(ih * w / h).max(1), ih.min(iw * h / w).max(1)); i.crop_imm((iw - cw) / 2, (ih - ch) / 2, cw, ch) };
    let i = if size == POSTER { shape(i) } else { i };
    let mut i = if i.width() > w || i.height() > h { i.thumbnail(w, h) } else { i }.into_rgba8();
    if size == POSTER { round(&mut i); }
    Some(Pixels::clone_from_slice(i.as_raw(), i.width(), i.height()))
}

/// Cuts the corners off, as round as a card's: 6 of its 110 across.
fn round(i: &mut image::RgbaImage) {
    let (w, h, r) = (i.width(), i.height(), i.width() as f32 * 6.0 / 110.0);
    let n = (r.ceil() as u32).min(w / 2).min(h / 2);
    for y in 0..n { for x in 0..n {
        let inside = (r - (r - x as f32 - 0.5).hypot(r - y as f32 - 0.5) + 0.5).clamp(0.0, 1.0);
        for (x, y) in [(x, y), (w - 1 - x, y), (x, h - 1 - y), (w - 1 - x, h - 1 - y)] { let p = i.get_pixel_mut(x, y); p[3] = (p[3] as f32 * inside) as u8; }
    } }
}

/// The oldest copies go once there are too many.
fn tidy(cache: &Path) {
    let mut files: Vec<_> = std::fs::read_dir(cache).into_iter().flatten().flatten().filter_map(|f| { let m = f.metadata().ok()?; Some((m.modified().ok()?, m.len(), f.path())) }).collect();
    let mut sum: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, n, f) in files { if sum <= ON_DISK { break; } if std::fs::remove_file(f).is_ok() { sum -= n; } }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn png(w: u32, h: u32) -> Vec<u8> { let mut b = std::io::Cursor::new(vec![]); image::RgbaImage::from_pixel(w, h, image::Rgba([9, 8, 7, 255])).write_to(&mut b, image::ImageFormat::Png).unwrap(); b.into_inner() }

    #[test] fn shrinks_and_keeps_the_shape() {
        let p = shrink(&png(400, 200), (100, 100)).unwrap();
        assert_eq!((p.width(), p.height()), (100, 50));
        assert_eq!(shrink(&png(10, 10), (100, 100)).unwrap().width(), 10);
        assert!(shrink(b"not a picture", (9, 9)).is_none());
    }
    #[test] fn a_poster_has_its_shape_and_round_corners() {
        for (w, h) in [(600, 900), (600, 600), (1000, 400), (40, 60), (1, 1)] {
            let p = shrink(&png(w, h), POSTER).unwrap();
            let (pw, ph, b) = (p.width(), p.height(), p.as_bytes());
            assert!((pw as f32 / ph as f32 - 2.0 / 3.0).abs() < 0.03 || w == 1, "{w}x{h}: {pw}x{ph}");
            if w > 1 { assert!(b[3] < 128 && b[b.len() - 1] < 128 && b[(ph / 2 * pw + pw / 2) as usize * 4 + 3] == 255); }
        }
    }
    #[test] fn reads_a_file_but_not_a_relative_one() {
        let d = std::env::temp_dir().join(format!("imdtv-img-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.png"), png(3, 3)).unwrap();
        let http = Http::new();
        let read = |h: &Http, d: &Path, f: &str| super::read(h, &|u| u.into(), d, f);
        assert!(read(&http, &d, d.join("a.png").to_str().unwrap()).is_some());
        assert!(read(&http, &d, "Cargo.toml").is_none() && read(&http, &d, "file:///etc/hostname").is_none());
        // Another computer's (the same file here, on Linux), a folder, and what never ends.
        assert!(read(&http, &d, &format!("/{}", d.join("a.png").display())).is_none() && read(&http, &d, r"\\host\share\a.png").is_none() && read(&http, &d, d.to_str().unwrap()).is_none());
        #[cfg(unix)] assert!(read(&http, &d, "/dev/zero").is_none());
    }
}
