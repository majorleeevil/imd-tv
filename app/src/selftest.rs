//! `--selftest`: every screen, on a made-up playlist, and a moving picture; needs no network. `--quiet`: only prints the result.
use crate::engine::{Engine, Typed, playlist_of};
use imd_core::model::ProviderType;
use std::{fmt::Write as _, fs, io::{BufWriter, Write as _}, path::{Path, PathBuf}};

pub const SCRIPT: &str = include_str!("../tests/selftest.txt");
pub fn on() -> bool { std::env::args().any(|a| a == "--selftest") }
/// Its own folder, never the real one.
pub fn folder() -> PathBuf { std::env::temp_dir().join(format!("imd-tv-selftest-{}", std::process::id())) }

/// 40 seconds of a moving bar, uncompressed.
fn clip(to: &Path) -> std::io::Result<()> {
    const W: usize = 128;
    const H: usize = 72;
    let mut f = BufWriter::new(fs::File::create(to)?);
    writeln!(f, "YUV4MPEG2 W{W} H{H} F25:1 Ip A1:1 C420jpeg")?;
    for n in 0..1000 {
        writeln!(f, "FRAME")?;
        let y: Vec<u8> = (0..W * H).map(|i| if (i % W + W - n % W) % W < 24 { 220 } else { 60 + (i / W) as u8 }).collect();
        f.write_all(&y)?;
        f.write_all(&[90; W * H / 4])?;
        f.write_all(&[160; W * H / 4])?;
    }
    f.flush()
}
/// The playlist, loaded and in use.
pub fn prepare(e: &Engine, dir: &Path) -> imd_core::Result<()> {
    let mut l = String::from("#EXTM3U\n");
    let first = dir.join("clip.y4m");
    clip(&first)?;
    // Each its own name for the one file: the same address twice is the same channel. With /movie/ in it, it is a film: no backslashes.
    for (d, group, name, many) in [("live", "Group", "Test channel ", 60), ("movie", "Films", "Test film ", 40), ("series", "Series", "Test series S01E0", 8)] {
        fs::create_dir_all(dir.join(d))?;
        for n in 1..=many {
            let file = dir.join(d).join(format!("{n}.y4m"));
            fs::hard_link(&first, &file)?;
            let (group, number) = if d == "live" { (format!("{group} {}", (n - 1) / 20 + 1), format!(" tvg-chno=\"{n}\"")) } else { (group.into(), String::new()) };
            let _ = writeln!(l, "#EXTINF:-1{number} group-title=\"{group}\",{name}{n}\n{}", file.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/"));
        }
    }
    let file = dir.join("playlist.m3u");
    fs::write(&file, l)?;
    // Nothing from the internet.
    e.change(|s| { s.guide_kinds.retain(|k| *k != imd_core::settings::GuideKind::OpenSource); s.logo_order.retain(|k| *k != imd_core::settings::LogoKind::OpenSource); })?;
    let p = playlist_of(&Typed { kind: ProviderType::M3u, name: "Self-test".into(), url: file.to_string_lossy().into(), ..Default::default() }, None).map_err(imd_core::Error::data)?;
    let id = e.providers.add(&p)?;
    e.load(id, &|_| ())?;
    e.providers.set_active(id)
}
/// Shows the result and says where it is kept.
pub fn finish(ok: bool, told: String, dir: &Path) {
    let first = format!("IMD TV {} self-test on {} {}: {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH, if ok { "PASSED" } else { "FAILED" });
    let failed: Vec<&str> = told.lines().filter(|l| l.starts_with("FAIL")).collect();
    println!("{first}");
    let log = fs::read_to_string(dir.join("log.txt")).unwrap_or_default();
    let _ = fs::remove_dir_all(dir);
    if std::env::args().any(|a| a == "--quiet") { return; }
    let file = std::env::temp_dir().join("imd-tv-selftest.txt");
    let _ = fs::write(&file, format!("{first}\n\n{told}\n{log}"));
    rfd::MessageDialog::new().set_title("IMD TV self-test").set_description(format!("{first}\n{}\n\nThe full result is in {}. Please send that file back.", failed.join("\n"), file.display())).show();
}
