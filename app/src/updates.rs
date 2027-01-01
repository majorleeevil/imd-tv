//! Newer versions, from this project's releases on GitHub: looked for when the app opens, put in place when the person says so.
use crate::ui::{App, Row, button, info, post};
use imd_core::{Error, Result, http::{Http, Req}, now_ms};
use sha2::{Digest, Sha256};
use std::{cell::Cell, fs, io::{Read, Write}, path::{Path, PathBuf}, process::Command, rc::Rc, sync::{Mutex, atomic::{AtomicI64, Ordering::Relaxed}}};

/// The TV app's releases are here too, and TV boxes update to the one GitHub calls the latest: this app's are never
/// published as that, and are told apart by their tag.
const RELEASES: &str = "https://api.github.com/repos/majorleeevil/imd-tv/releases?per_page=100";
const TAG: &str = "desktop-v";
const PAGE: &str = "https://github.com/majorleeevil/imd-tv/releases";
/// Files come from nowhere else.
const FILES: &str = "https://github.com/majorleeevil/imd-tv/releases/download/desktop-v";
const DAY: i64 = 24 * 3_600_000;
const BIGGEST: u64 = 1 << 30;

/// How this copy of the app came here, and so how a newer one does.
#[derive(Clone, Debug, PartialEq)]
enum Way { Setup, Image(PathBuf), /** "deb", "rpm" or "archlinux". */ Package(String), Bundle(PathBuf), /** The person does it. */ Page }
impl Way {
    fn here() -> Self {
        if let Some(p) = std::env::var_os("APPIMAGE") { return Self::Image(p.into()); }
        // The zip's copy too: it is installed from then on.
        if cfg!(windows) { return Self::Setup; }
        let Ok(exe) = std::env::current_exe().and_then(fs::canonicalize) else { return Self::Page };
        if cfg!(target_os = "macos") {
            // macOS runs an app that was never moved out of the downloads from a place of its own, which can't be written to.
            return exe.ancestors().nth(3).filter(|p| p.extension().is_some_and(|e| e == "app") && !exe.to_string_lossy().contains("/AppTranslocation/")).map_or(Self::Page, |p| Self::Bundle(p.into()));
        }
        exe.ancestors().nth(2).and_then(|d| fs::read_to_string(d.join("package")).ok()).map_or(Self::Page, |k| Self::Package(k.trim().into()))
    }
    fn file(&self) -> Option<&'static str> {
        Some(match self {
            Self::Setup => "IMD-TV-Setup.exe",
            Self::Image(_) => "IMD-TV-x86_64.AppImage",
            Self::Package(k) => match k.as_str() { "deb" => "IMD-TV-amd64.deb", "rpm" => "IMD-TV-x86_64.rpm", "archlinux" => "IMD-TV-x86_64.pkg.tar.zst", _ => return None },
            Self::Bundle(_) => "IMD-TV-macos-arm64.zip",
            Self::Page => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Update { version: String, notes: Vec<String>, /** Address and SHA-256; none when the person fetches it. */ file: Option<(String, String)> }

/// `tag` ("0.2.0") is newer than `now` ("0.1.0"). A beta ("0.2.0-beta1") is offered the finished one.
fn newer(tag: &str, now: &str) -> bool {
    let parts = |v: &str| { let mut p = v.trim().split('-').next().unwrap_or("").split('.').map(|n| n.parse().unwrap_or(0)).collect::<Vec<u64>>(); p.resize(4, 0); p };
    let (a, b) = (parts(tag), parts(now));
    if a != b { a > b } else { now.contains('-') && !tag.contains('-') }
}
/// The newest of the releases GitHub lists, if it is newer than this one and has this system's file.
fn read(json: &[u8], now: &str, way: &Way) -> Result<Option<Update>> {
    let j: serde_json::Value = serde_json::from_slice(json)?;
    let all = j.as_array().ok_or_else(|| Error::data("No releases in the answer"))?;
    let mut best = None;
    for r in all.iter().filter(|r| r["draft"] != true && r["prerelease"] != true) {
        if let Some(v) = r["tag_name"].as_str().and_then(|t| t.strip_prefix(TAG)) && newer(v, best.map_or(now, |b: (&str, _)| b.0)) { best = Some((v, r)); }
    }
    let Some((version, j)) = best else { return Ok(None) };
    let file = match way.file() {
        None => None,
        Some(name) => {
            let Some(x) = j["assets"].as_array().into_iter().flatten().find(|x| x["name"] == name) else { return Ok(None) };
            let (url, sum) = (x["browser_download_url"].as_str().unwrap_or(""), x["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).unwrap_or(""));
            if !url.starts_with(FILES) || sum.len() != 64 { return Err(Error::data("The release's file can't be checked")); }
            Some((url.into(), sum.to_ascii_lowercase()))
        }
    };
    let notes = j["body"].as_str().unwrap_or("").lines().map(str::trim).filter_map(|l| l.strip_prefix("- ").or_else(|| l.strip_prefix("* "))).take(8).map(|l| l.replace("**", "")).collect();
    Ok(Some(Update { version: version.into(), notes, file }))
}
fn ask_github(http: &Http) -> Result<Option<Update>> {
    let r = Req { strict: true, headers: &[("Accept", "application/vnd.github+json")], ..Default::default() };
    read(&http.get(RELEASES, &r)?.bytes(4 << 20)?, env!("CARGO_PKG_VERSION"), &Way::here())
}

/// Into `to`, and only whole and as GitHub has it.
fn fetch(http: &Http, url: &str, sum: &str, to: &Path, say: &dyn Fn(u64)) -> Result<()> {
    let a = http.get(url, &Req { strict: true, ..Default::default() })?;
    let size: u64 = a.header("content-length").and_then(|n| n.parse().ok()).unwrap_or(0);
    let (mut from, mut out, mut hash) = (a.reader().take(BIGGEST), fs::File::create(to)?, Sha256::new());
    let (mut buf, mut done, mut told) = (vec![0; 1 << 16], 0, 0);
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 { break; }
        out.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
        done += n as u64;
        let part = (done * 100).checked_div(size).unwrap_or(0);
        if part > told { told = part; say(part); }
    }
    out.sync_all()?;
    drop(out);
    if hash.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() == sum { return Ok(()); }
    let _ = fs::remove_file(to);
    Err(Error::data("the download is damaged"))
}

fn folder() -> PathBuf { crate::cache_dir().join("update") }
/// Beside what it replaces, so that it is put in place in one step.
fn target(way: &Way) -> PathBuf {
    match way { Way::Image(p) => p.with_extension("new"), Way::Bundle(p) => p.with_extension("new").join("new.zip"), _ => folder().join(way.file().unwrap_or("update")) }
}
/// What opens the app again once this one has closed; nothing when that isn't this one's to do.
static AGAIN: Mutex<Option<Vec<PathBuf>>> = Mutex::new(None);

/// `Ok(false)`: the person didn't allow it.
fn put(way: &Way, file: &Path) -> Result<bool> {
    let ran = |c: &mut Command| -> Result<()> { let o = c.output()?; if o.status.success() { Ok(()) } else { log::warn!("update: {}", String::from_utf8_lossy(&o.stderr)); Err(Error::data(format!("{} {}", c.get_program().to_string_lossy(), o.status))) } };
    let again = match way {
        // It waits for this app to close, and opens the new one.
        Way::Setup => { Command::new(file).args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/start=1"]).spawn()?; return Ok(true); }
        Way::Image(p) => {
            #[cfg(unix)] fs::set_permissions(file, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
            fs::rename(file, p)?;
            vec![p.clone()]
        }
        Way::Package(k) => {
            let has = |p: &str| Path::new("/usr/bin").join(p).is_file();
            let words: &[&str] = match k.as_str() {
                "deb" => &["apt-get", "install", "-y"],
                "rpm" if has("zypper") => &["zypper", "--non-interactive", "install", "--allow-unsigned-rpm"],
                "rpm" => &["dnf", "install", "-y"],
                _ => &["pacman", "-U", "--noconfirm"],
            };
            let o = Command::new("pkexec").args(words).arg(file).output()?;
            match o.status.code() { Some(0) => (), Some(126) => return Ok(false), _ => { log::warn!("update: {}", String::from_utf8_lossy(&o.stderr)); return Err(Error::data(format!("{} {}", words[0], o.status))); } }
            let _ = fs::remove_file(file);
            vec!["/usr/bin/imd-tv".into()]
        }
        Way::Bundle(p) => {
            let dir = file.parent().unwrap_or(p);
            let (new, old) = (dir.join("IMD TV.app"), dir.join("old.app"));
            ran(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(file).arg(dir))?;
            ran(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(&new))?;
            fs::rename(p, &old)?;
            if let Err(e) = fs::rename(&new, p) { fs::rename(&old, p)?; return Err(e.into()); }
            let _ = fs::remove_dir_all(dir);
            vec!["/usr/bin/open".into(), "-n".into(), p.clone()]
        }
        Way::Page => return Ok(false),
    };
    *AGAIN.lock().unwrap_or_else(|e| e.into_inner()) = Some(again);
    Ok(true)
}
/// The last thing the app does.
pub fn open_again() {
    let Some(l) = AGAIN.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    // Tests start nothing.
    if crate::arg("--script").is_some() { return println!("Would open {}", l[0].display()); }
    if let Err(e) = Command::new(&l[0]).args(&l[1..]).spawn() { log::warn!("the new version didn't open: {e}"); }
}

static LOOKED: AtomicI64 = AtomicI64::new(0);
thread_local! { /** One at a time; the question can be hidden meanwhile. */ static BUSY: Cell<bool> = const { Cell::new(false) }; }

/// Once a day, from when the app opens, and never over something that fills the screen or asks something.
pub fn look(a: &Rc<App>) {
    let (s, w) = (a.settings(), a.win());
    if LOOKED.load(Relaxed) > now_ms() - DAY || !s.on("updateCheck") || s.on("simpleMode") || BUSY.get() || w.get_full() || w.get_multi_full() || w.get_dialog() || w.get_menu() { return; }
    if a.e.db.state("updateLater").ok().flatten().and_then(|t| t.parse().ok()).is_some_and(|t: i64| t > now_ms()) { return; }
    LOOKED.store(now_ms(), Relaxed);
    a.job(|e| { let _ = fs::remove_dir_all(folder()); ask_github(&e.http) }, |a, r| match r {
        Ok(Some(u)) if a.win().get_full() || a.win().get_multi_full() || a.win().get_dialog() || a.win().get_menu() => { log::info!("{} is there, asked later", u.version); LOOKED.store(0, Relaxed); }
        Ok(Some(u)) => offer(a, u, None),
        Ok(None) => (),
        Err(e) => log::info!("no look for a new version: {e}"),
    });
}
/// About › Version.
pub fn by_hand(a: &Rc<App>) {
    if BUSY.get() { return a.say("Downloading…"); }
    a.job(|e| ask_github(&e.http), |a, r| match r {
        Ok(Some(u)) => offer(a, u, None),
        Ok(None) => a.say("You have the latest version"),
        Err(e) => { log::info!("no look for a new version: {e}"); a.say("Couldn't check for updates. Check your connection"); }
    });
}

fn offer(a: &Rc<App>, u: Update, trouble: Option<String>) {
    let later = |a: &Rc<App>| a.e.keep("updateLater", now_ms() + DAY);
    let mut rows: Vec<Row> = u.notes.iter().map(|n| info(format!("•  {n}"))).collect();
    let again = trouble.is_some();
    rows.push(info(match trouble { Some(t) => t, None if u.file.is_none() => "Its page opens in your browser, to download it from.".into(), None => "IMD TV closes while it updates, then opens again. Your playlists and settings stay.".into() }));
    let v = u.version.clone();
    rows.push(button(if again { "Try Again" } else { "Update Now" }, "", "", move |a| { a.close_dialog(); install(a, u.clone()); }));
    rows.push(button("Later", "", "", |a| a.cancel_dialog()));
    a.ask_with(&format!("IMD TV {v} is available"), rows, None, None, Some(Rc::new(later)));
}

fn recording(a: &App) -> bool { let on = !a.e.rec().running().is_empty(); if on { a.say("Something is being recorded or downloaded. Update when it is done."); } on }

fn install(a: &Rc<App>, u: Update) {
    let Some((url, sum)) = u.file.clone() else { return crate::servers::open(a, PAGE) };
    if BUSY.get() || recording(a) { return; }
    BUSY.set(true);
    let rows = |t: String| vec![info(t), button("Hide", "", "", |a| a.close_dialog())];
    let id = a.ask(&format!("IMD TV {} is available", u.version), rows("Downloading…".into()));
    let (way, failed) = (Way::here(), move |a: &Rc<App>, u: Update, e: Error| { BUSY.set(false); a.close_one(id); log::warn!("update: {e}"); offer(a, u, Some(format!("Update failed: {e}. Check your connection and try again."))); });
    let to = target(&way);
    let file = to.clone();
    a.job(move |e| {
        if let Some(d) = to.parent() { fs::create_dir_all(d)?; }
        fetch(&e.http, &url, &sum, &to, &|n| post(move |a| { a.tell_in(id, rows(format!("Downloading… {n}%"))); }))
    }, move |a, r| {
        if let Err(e) = r { return failed(a, u, e); }
        // One may have begun meanwhile.
        if recording(a) { BUSY.set(false); a.close_one(id); return; }
        a.tell_in(id, rows("Installing…".into()));
        a.job(move |_| put(&way, &file), move |a, r| match r {
            Err(e) => failed(a, u, e),
            Ok(false) => { BUSY.set(false); a.close_one(id); }
            Ok(true) => { let _ = slint::quit_event_loop(); }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use imd_core::http::testing::{Answer, Server};

    #[test] fn which_is_newer() {
        for (tag, now) in [("0.2.0", "0.1.0"), ("0.10.0", "0.9.9"), ("1.0", "0.9.9"), ("0.2.0", "0.2.0-beta1")] { assert!(newer(tag, now), "{tag} {now}"); }
        for (tag, now) in [("0.1.0", "0.1.0"), ("0.1", "0.1.0"), ("0.0.9", "0.1.0"), ("0.2.0-beta1", "0.2.0"), ("nonsense", "0.1.0")] { assert!(!newer(tag, now), "{tag} {now}"); }
    }
    #[test] fn only_this_projects_files_with_a_sum_are_taken() {
        let way = Way::Package("deb".into());
        let of = |name: &str, url: &str, sum: &str| read(serde_json::json!([{ "tag_name": "v99.0.0", "assets": [{ "name": name, "browser_download_url": url, "digest": sum }] }, { "tag_name": "desktop-v8.0.0" }, { "tag_name": "desktop-v10.0.0", "prerelease": true }, { "tag_name": "desktop-v9.0.0", "body": "## New\n- One **thing**\ntext\n* Two", "assets": [{ "name": name, "browser_download_url": url, "digest": sum }] }]).to_string().as_bytes(), "0.1.0", &way);
        let (url, sum) = (format!("{FILES}9.0.0/IMD-TV-amd64.deb"), format!("sha256:{}", "A".repeat(64)));
        assert_eq!(of("IMD-TV-amd64.deb", &url, &sum).unwrap(), Some(Update { version: "9.0.0".into(), notes: vec!["One thing".into(), "Two".into()], file: Some((url.clone(), "a".repeat(64))) }));
        assert!(of("IMD-TV-amd64.deb", "https://github.com/majorleeevil/imd-tv/releases/download/v9.0.0/x.deb", &sum).is_err() && of("IMD-TV-amd64.deb", &url, "").is_err());
        assert_eq!(of("other.deb", &url, &sum).unwrap(), None, "not built for this system yet");
    }
    #[test] fn a_damaged_download_is_thrown_away() {
        let s = Server::new(|p, _| if p == "/a" { "abc".into() } else { Answer::status(404) });
        let f = std::env::temp_dir().join(format!("imdtv-update-{}", std::process::id()));
        let get = |p: &str, sum: &str| fetch(&Http::new(), &format!("{}{p}", s.base), sum, &f, &|_| ());
        get("/a", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"abc");
        assert!(get("/a", &"0".repeat(64)).is_err() && !f.exists());
        assert!(get("/b", "").is_err());
    }
}
