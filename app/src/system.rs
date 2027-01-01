//! What touches the computer itself: opening the app when it starts, and what is told after an update.
use crate::ui::{App, button, info};
use std::{io, path::{Path, PathBuf}, rc::Rc};

/// The app's own file: an AppImage runs from a folder that is gone afterwards.
fn program() -> io::Result<PathBuf> { std::env::var_os("APPIMAGE").map_or_else(std::env::current_exe, |p| Ok(p.into())) }

/// Has the computer open the app at its start, or not any more. Tests keep it among their own files.
pub fn start_on_boot(on: bool) -> io::Result<()> {
    let own = (crate::arg("--script").is_some() || crate::selftest::on()).then(|| crate::data_dir().join("autostart"));
    set(on, &program()?, own)
}
#[cfg(any(test, not(windows)))]
fn keep(file: &Path, on: bool, text: &str) -> io::Result<()> {
    if on { std::fs::create_dir_all(file.parent().unwrap_or(file))?; std::fs::write(file, text) } else { std::fs::remove_file(file).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) }
}
#[cfg(not(any(windows, target_os = "macos")))]
fn set(on: bool, program: &Path, own: Option<PathBuf>) -> io::Result<()> {
    let dir = own.unwrap_or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| crate::home("HOME", "").join(".config")).join("autostart"));
    keep(&dir.join("imd-tv.desktop"), on, &entry(&program.to_string_lossy()))
}
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
fn entry(program: &str) -> String {
    // The desktop entry rules: quoted, these four escaped, twice over for the backslash; % would be a code.
    let mut p = String::new();
    for c in program.chars() { match c { '"' | '`' | '$' => { p.push_str("\\\\"); p.push(c); } '\\' => p.push_str("\\\\\\\\"), '%' => p.push_str("%%"), c => p.push(c) } }
    format!("[Desktop Entry]\nType=Application\nName=IMD TV\nExec=\"{p}\"\nIcon=imd-tv\nTerminal=false\n")
}
#[cfg(target_os = "macos")]
fn set(on: bool, program: &Path, own: Option<PathBuf>) -> io::Result<()> {
    let path = program.to_string_lossy().replace('&', "&amp;").replace('<', "&lt;");
    keep(&own.unwrap_or_else(|| crate::home("HOME", "").join("Library/LaunchAgents")).join("com.imd-tv.desktop.plist"), on, &format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>com.imd-tv.desktop</string><key>ProgramArguments</key><array><string>{path}</string></array><key>RunAtLoad</key><true/></dict></plist>\n"))
}
#[cfg(windows)]
fn set(on: bool, program: &Path, own: Option<PathBuf>) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    if own.is_some() { return Ok(()); }
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const NO_WINDOW: u32 = 0x0800_0000;
    let mut c = std::process::Command::new("reg");
    if on { c.args(["add", KEY, "/v", "IMD TV", "/t", "REG_SZ", "/f", "/d"]).arg(format!("\"{}\"", program.display())); } else { c.args(["delete", KEY, "/v", "IMD TV", "/f"]); }
    // Taking out what isn't there fails too, and is as good.
    if c.creation_flags(NO_WINDOW).output()?.status.success() || !on { Ok(()) } else { Err(io::Error::other("the registry refused")) }
}

/// An AppImage installs nothing, and a Wayland desktop shows a window's icon only from a menu entry: this writes one, with the icon.
#[cfg(not(any(windows, target_os = "macos")))]
fn in_menu() -> io::Result<()> {
    let Some(program) = std::env::var_os("APPIMAGE").filter(|_| crate::arg("--script").is_none() && !crate::selftest::on()) else { return Ok(()) };
    let dir = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| crate::home("HOME", "").join(".local/share"));
    menu_entry(&dir, &program.to_string_lossy())
}
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
fn menu_entry(dir: &Path, program: &str) -> io::Result<()> {
    // TryExec: the entry is hidden once the file is gone.
    let text = format!("{}TryExec={}\nStartupWMClass=imd-tv\nCategories=AudioVideo;Video;Player;TV;\n", entry(program), program.replace('\\', "\\\\"));
    let icon: &[u8] = include_bytes!("../../package/imd-tv.png");
    for (file, new) in [("icons/hicolor/256x256/apps/imd-tv.png", icon), ("applications/imd-tv.desktop", text.as_bytes())] {
        let file = dir.join(file);
        if std::fs::read(&file).is_ok_and(|old| old == new) { continue; }
        std::fs::create_dir_all(file.parent().unwrap_or(dir))?;
        std::fs::write(file, new)?;
    }
    Ok(())
}

const CHANGES: &str = include_str!("../../CHANGES.md");
/// What `version` brought: the lines under its heading.
fn notes<'a>(all: &'a str, version: &str) -> Vec<&'a str> {
    all.lines().skip_while(|l| l.trim() != format!("## {version}")).skip(1).take_while(|l| !l.starts_with("## ")).map(str::trim).filter(|l| !l.is_empty()).collect()
}
/// At the start: the changes, once after an update. A first start shows nothing.
pub fn begin(a: &Rc<App>, first: bool) {
    let v = env!("CARGO_PKG_VERSION");
    // The app may have been moved since.
    if a.e.db.state("startOnBoot").ok().flatten().is_some() && let Err(e) = start_on_boot(true) { log::warn!("start on boot: {e}"); }
    #[cfg(not(any(windows, target_os = "macos")))]
    if let Err(e) = in_menu() { log::warn!("the menu entry: {e}"); }
    let seen = a.e.db.state("notesSeen").ok().flatten();
    if seen.as_deref() == Some(v) { return; }
    let (s, l) = (a.settings(), notes(CHANGES, v));
    if first || seen.is_none() || !s.on("whatsNewOn") || s.on("simpleMode") || l.is_empty() { return a.e.keep("notesSeen", v); }
    let mut rows: Vec<_> = l.iter().map(|l| info(l.replacen("- ", "•  ", 1))).collect();
    rows.push(button("OK", "", "", |a| a.cancel_dialog()));
    a.ask_with(&format!("What's New in IMD TV {v}"), rows, None, None, Some(Rc::new(move |a| a.e.keep("notesSeen", v))));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn the_changes_of_one_version() {
        let t = "# Changes\n\n## 0.2.0\n- Two\n\n- Three\n## 0.1.0\n- One\n";
        assert_eq!((notes(t, "0.2.0"), notes(t, "0.1.0"), notes(t, "0.3.0")), (vec!["- Two", "- Three"], vec!["- One"], vec![]));
    }
    #[test] fn this_version_has_its_changes_written() { assert!(!notes(CHANGES, env!("CARGO_PKG_VERSION")).is_empty()); }
    #[test] fn a_menu_entry_with_its_icon() {
        let d = std::env::temp_dir().join(format!("imd-tv-menu-{}", std::process::id()));
        menu_entry(&d, "/home/a b/IMD.AppImage").unwrap(); menu_entry(&d, "/home/a b/IMD.AppImage").unwrap();
        let t = std::fs::read_to_string(d.join("applications/imd-tv.desktop")).unwrap();
        assert!(t.contains("Exec=\"/home/a b/IMD.AppImage\"\n") && t.contains("\nTryExec=/home/a b/IMD.AppImage\n") && t.contains("\nIcon=imd-tv\n"));
        assert!(d.join("icons/hicolor/256x256/apps/imd-tv.png").is_file());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test] fn a_start_file_is_written_and_taken_away_again() {
        let f = std::env::temp_dir().join(format!("imd-tv-boot-{}/x/y", std::process::id()));
        keep(&f, false, "").unwrap(); keep(&f, true, "a").unwrap(); keep(&f, true, "b").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "b");
        keep(&f, false, "").unwrap(); assert!(!f.exists());
        std::fs::remove_dir_all(f.parent().unwrap().parent().unwrap()).unwrap();
        assert!(entry("/home/a b/IMD 100%$.AppImage").contains("Exec=\"/home/a b/IMD 100%%\\\\$.AppImage\"\n"));
    }
}
