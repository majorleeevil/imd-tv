//! Films, episodes and channels opened in another video app.
use crate::ui::{App, Row, button};
use imd_core::{lists::{ChannelItem, VodItem}, model::*, now_ms, source::stream_headers::StreamRequest};
use std::{path::{Path, PathBuf}, process::Command, rc::Rc, sync::mpsc, time::Duration};

/// (its name, where it can be); the first found is the one used until another is picked.
#[cfg(target_os = "linux")]
const KNOWN: [(&str, &[&str]); 6] = [("VLC", &["vlc", "/var/lib/flatpak/exports/bin/org.videolan.VLC"]), ("mpv", &["mpv", "/var/lib/flatpak/exports/bin/io.mpv.Mpv"]), ("Haruna", &["haruna", "/var/lib/flatpak/exports/bin/org.kde.haruna"]),
    ("Celluloid", &["celluloid", "/var/lib/flatpak/exports/bin/io.github.celluloid_player.Celluloid"]), ("SMPlayer", &["smplayer"]), ("Videos", &["totem"])];
#[cfg(target_os = "macos")]
const KNOWN: [(&str, &[&str]); 3] = [("VLC", &["/Applications/VLC.app/Contents/MacOS/VLC"]), ("IINA", &["/Applications/IINA.app/Contents/MacOS/iina-cli"]), ("mpv", &["/Applications/mpv.app/Contents/MacOS/mpv", "/opt/homebrew/bin/mpv", "/usr/local/bin/mpv"])];
#[cfg(windows)]
const KNOWN: [(&str, &[&str]); 4] = [("VLC", &[r"C:\Program Files\VideoLAN\VLC\vlc.exe", r"C:\Program Files (x86)\VideoLAN\VLC\vlc.exe"]), ("mpv", &["mpv.exe"]), ("MPC-HC", &[r"C:\Program Files\MPC-HC\mpc-hc64.exe", r"C:\Program Files (x86)\K-Lite Codec Pack\MPC-HC64\mpc-hc64.exe"]), ("PotPlayer", &[r"C:\Program Files\DAUM\PotPlayer\PotPlayerMini64.exe"])];

fn at(p: &str) -> Option<PathBuf> { if Path::new(p).is_absolute() { Some(p.into()).filter(|p: &PathBuf| p.is_file()) } else { std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(p)).find(|p| p.is_file()) } }
fn found() -> Vec<(&'static str, PathBuf)> { KNOWN.iter().filter_map(|(n, l)| Some((*n, l.iter().find_map(|p| at(p))?))).collect() }

/// Settings › Movies & Series: which app it is.
pub fn row(a: &Rc<App>) -> Row {
    let now = a.settings().word("externalPlayerPath").to_string();
    let l = found();
    let name = if now.is_empty() { l.first().map_or("None found".to_string(), |x| x.0.into()) } else { l.iter().find(|x| x.1 == Path::new(&now)).map_or_else(|| Path::new(&now).file_stem().unwrap_or_default().to_string_lossy().into(), |x| x.0.into()) };
    button("Player App", "The video app they open in", &name, move |a| {
        let pick = |a: &Rc<App>, p: String| { a.close_dialogs(); a.change(|s| s.set("externalPlayerPath", p)); };
        let mut rows: Vec<Row> = l.iter().map(|(n, p)| { let p = p.to_string_lossy().to_string(); button(*n, p.clone(), "", move |a| pick(a, p.clone())) }).collect();
        rows.push(button("Another App…", "Pick its program file", "", |a| {
            let d = rfd::FileDialog::new();
            // On a Mac the dialog has to be on this thread.
            #[cfg(target_os = "macos")] if let Some(p) = d.pick_file() { a.close_dialogs(); a.change(|s| s.set("externalPlayerPath", p.to_string_lossy().to_string())); }
            #[cfg(not(target_os = "macos"))] a.job(move |_| d.pick_file(), |a, p| if let Some(p) = p { a.close_dialogs(); a.change(|s| s.set("externalPlayerPath", p.to_string_lossy().to_string())); });
        }));
        a.ask("Player App", rows);
    })
}

/// What it is started with: each app has its own words for the title, where to start and what a playlist wants sent along.
fn words(program: &Path, r: &StreamRequest, title: &str, start_ms: i64) -> Vec<String> {
    let name = program.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    let header = |k: &str| r.headers.iter().find(|h| h.0.eq_ignore_ascii_case(k)).map(|h| h.1.clone());
    let s = start_ms / 1000;
    let mut l = vec![];
    if name.contains("vlc") {
        if s > 0 { l.push(format!("--start-time={s}")); }
        l.push(format!("--meta-title={title}"));
        if let Some(v) = header("User-Agent") { l.push(format!("--http-user-agent={v}")); }
        if let Some(v) = header("Referer") { l.push(format!("--http-referrer={v}")); }
    } else if name.contains("mpv") || name.contains("celluloid") || name.contains("iina") {
        let pre = if name.contains("mpv") { "--" } else { "--mpv-" };
        if s > 0 { l.push(format!("{pre}start={s}")); }
        l.push(format!("{pre}force-media-title={title}"));
        for (k, v) in &r.headers { l.push(if k.eq_ignore_ascii_case("user-agent") { format!("{pre}user-agent={v}") } else { format!("{pre}http-header-fields-append={k}: {v}") }); }
    }
    // Nothing in an address is taken for one of the app's own words.
    if r.url.starts_with('-') { return vec![]; }
    l.push(r.url.clone());
    l
}
/// A share's link has its file name in plain text; its login isn't passed on: the app asks for it itself.
fn share_link(url: &str) -> String { format!("smb://{}", url.trim_start_matches("smb://").split('/').map(imd_core::secrets::enc_path).collect::<Vec<_>>().join("/")) }

/// `link` is what the player would open. Ours lets go of its stream first: accounts allow few connections.
fn open(a: &Rc<App>, r: StreamRequest, title: String, start_ms: i64) {
    let picked = a.settings().word("externalPlayerPath").to_string();
    let Some(p) = Some(PathBuf::from(picked)).filter(|p| !p.as_os_str().is_empty()).or_else(|| Some(found().into_iter().next()?.1)) else { return a.say("No video app was found. Pick one in Settings › Movies & Series › Player App") };
    if !["http://", "https://", "smb://"].iter().any(|s| r.url.starts_with(s)) { return a.say("Another app can't play this"); }
    let l = words(&p, &r, &title, start_ms);
    a.play.stop(a);
    let ((done, closed), gone) = (mpsc::channel(), a.play.closing());
    a.player.closed(done);
    a.job(move |_| {
        let _ = closed.recv_timeout(Duration::from_secs(2));
        if let Some(g) = gone { g.wait(); }
        // Tests start nothing.
        if crate::arg("--script").is_some() { return Ok(format!("Would open {} {}", p.display(), l.join(" "))); }
        Command::new(&p).args(l).spawn().map(|mut c| { std::thread::spawn(move || c.wait()); format!("Opening in {}", p.file_stem().unwrap_or_default().to_string_lossy()) })
    }, |a, r| a.say(match r { Ok(t) => t, Err(e) => { log::warn!("the other app didn't start: {e}"); "The other app couldn't be started".into() } }));
}
pub fn title(a: &Rc<App>, x: VodItem, k: Kind, ep: Option<Episode>, start_ms: i64) { title_unlocked(a, x, k, ep, start_ms, false) }
fn title_unlocked(a: &Rc<App>, x: VodItem, k: Kind, ep: Option<Episode>, start_ms: i64, allowed: bool) {
    let key = format!("v{}{}", k.name(), x.id);
    let (pin, y, epi) = (key.clone(), x.clone(), ep.clone());
    a.job(move |e| {
        if !allowed && e.title_needs_pin(y.category_id, &key)? { return Ok(None); }
        let link = match epi { Some(e) => Some(e.stream_url), None => e.film(y.id)?.and_then(|m| m.stream_url) }.ok_or_else(|| imd_core::Error::data("That film is no longer in the playlist"))?;
        if link.starts_with("smb:") { return Ok(Some(StreamRequest { url: share_link(&link), headers: vec![], manifest_type: None, keys: vec![] })); }
        e.providers.play(y.provider_id, &link).map(Some)
    }, move |a, r| match r {
        Err(e) => a.say(e.to_string()),
        Ok(None) => a.play.pin(a, &pin, i64::MAX, move |a| title_unlocked(a, x.clone(), k, ep.clone(), start_ms, true)),
        Ok(Some(r)) => {
            let (y, epi) = (x.clone(), ep.clone());
            if a.rec.blocks(a, x.provider_id, move |a| title_unlocked(a, y.clone(), k, epi.clone(), start_ms, true)) { return; }
            open(a, r, ep.map_or(x.name.clone(), |e| format!("{}: {}", x.name, crate::play::episode_name(&e))), start_ms);
        }
    });
}
pub fn channel(a: &Rc<App>, c: ChannelItem) { channel_unlocked(a, c, false) }
fn channel_unlocked(a: &Rc<App>, c: ChannelItem, allowed: bool) {
    let id = c.id;
    a.job(move |e| {
        let on = e.on_now(id, now_ms())?;
        let pin = !allowed && e.channel_needs_pin(id, on.as_ref().and_then(|p| p.age_rating), &format!("c{id}"))?;
        let r = if pin { None } else { let row = e.channel(id)?.ok_or_else(|| imd_core::Error::data("That channel is no longer in the playlist"))?; if row.drm_type.is_some() { return Err(imd_core::Error::data("Another app can't play this")); } Some(e.live(id)?.1) };
        Ok((on, r))
    }, move |a, r| match r {
        Err(e) => a.say(e.to_string()),
        Ok((on, None)) => a.play.pin(a, &format!("c{id}"), on.map_or(now_ms() + 3_600_000, |p| p.stop), move |a| channel_unlocked(a, c.clone(), true)),
        Ok((_, Some(r))) => {
            let d = c.clone();
            if !a.rec.blocks(a, c.provider_id, move |a| channel_unlocked(a, d.clone(), true)) { open(a, r, c.name, 0); }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn each_app_gets_its_own_words_and_the_link_comes_last() {
        let r = StreamRequest { url: "http://h/1.mp4".into(), headers: vec![("User-Agent".into(), "Box".into()), ("Referer".into(), "http://a".into())], manifest_type: None, keys: vec![] };
        assert_eq!(words(Path::new("/usr/bin/vlc"), &r, "Up", 65_400), ["--start-time=65", "--meta-title=Up", "--http-user-agent=Box", "--http-referrer=http://a", "http://h/1.mp4"]);
        assert_eq!(words(Path::new("/x/io.mpv.Mpv"), &r, "Up", 0), ["--force-media-title=Up", "--user-agent=Box", "--http-header-fields-append=Referer: http://a", "http://h/1.mp4"]);
        assert_eq!(words(Path::new("/usr/bin/totem"), &r, "Up", 9), ["http://h/1.mp4"]);
        assert_eq!(share_link("smb://nas/Media/Film #1 50%.mkv"), "smb://nas/Media/Film%20%231%2050%25.mkv");
    }
}
