//! Subtitles from OpenSubtitles or SubDL with the user's own API key, beside a film or an episode.
use crate::{Error, Result, http::{Http, Req}, names::title::plain_title, secrets::enc_query};
use regex::Regex;
use serde_json::{Value, json};
use std::{io::{Cursor, Read}, path::{Path, PathBuf}, time::{Duration, Instant}};

/// The setting's words, and what the sites are called.
pub const SITES: [(&str, &str); 3] = [("OFF", "Off"), ("OPENSUBTITLES", "OpenSubtitles"), ("SUBDL", "SubDL")];
/// Playing waits for it no longer than this.
const LIMIT: Duration = Duration::from_secs(6);
const MOST: u64 = 8 << 20;

/// What to look for. `part`: an episode's season and number.
pub struct Wanted<'a> { pub name: &'a str, pub year: Option<i64>, pub part: Option<(i64, i64)>, pub language: &'a str }

/// The best match, as a file in `folder`; none when nothing matches or the site can't be asked.
pub fn find(http: &Http, site: &str, key: &str, w: &Wanted, folder: &Path) -> Option<PathBuf> {
    let title = plain_title(w.name);
    if key.is_empty() || title.is_empty() { return None; }
    let end = Instant::now() + LIMIT;
    let found = match site { "OPENSUBTITLES" => open_subtitles(http, key, &title, w, end), "SUBDL" => subdl(http, key, &title, w, end), _ => return None };
    let bytes = found.inspect_err(|e| log::info!("no online subtitles: {e}")).ok()??;
    let to = folder.join(format!("{}.srt", site.to_lowercase()));
    std::fs::create_dir_all(folder).and_then(|_| std::fs::write(&to, bytes)).inspect_err(|e| log::warn!("online subtitles not kept: {e}")).ok()?;
    Some(to)
}
fn ask(http: &Http, url: &str, headers: &[(&str, &str)], post: Option<&str>, end: Instant) -> Result<Vec<u8>> {
    let left = end.checked_duration_since(Instant::now()).ok_or_else(|| Error::net("it took too long"))?;
    http.get(url, &Req { user_agent: Some("IMD TV v1.2"), headers, timeout: Some(left), strict: true, post: post.map(|b| ("application/json", b.as_bytes())), ..Default::default() })?.bytes(MOST)
}
fn open_subtitles(http: &Http, key: &str, title: &str, w: &Wanted, end: Instant) -> Result<Option<Vec<u8>>> {
    const API: &str = "https://api.opensubtitles.com/api/v1";
    let h = [("Api-Key", key), ("Accept", "application/json")];
    let of = match w.part { Some((s, e)) => format!("&season_number={s}&episode_number={e}"), None => w.year.map_or(String::new(), |y| format!("&year={y}")) };
    let v: Value = serde_json::from_slice(&ask(http, &format!("{API}/subtitles?query={}&languages={}{of}", enc_query(title), w.language), &h, None, end)?)?;
    let Some(id) = v["data"][0]["attributes"]["files"][0]["file_id"].as_i64() else { return Ok(None) };
    let v: Value = serde_json::from_slice(&ask(http, &format!("{API}/download"), &h, Some(&json!({ "file_id": id }).to_string()), end)?)?;
    v["link"].as_str().map(|l| ask(http, l, &[], None, end)).transpose()
}
fn subdl(http: &Http, key: &str, title: &str, w: &Wanted, end: Instant) -> Result<Option<Vec<u8>>> {
    let of = match w.part { Some((s, e)) => format!("&type=tv&season_number={s}&episode_number={e}"), None => format!("&type=movie{}", w.year.map_or(String::new(), |y| format!("&year={y}"))) };
    let v: Value = serde_json::from_slice(&ask(http, &format!("https://api.subdl.com/api/v1/subtitles?api_key={}&film_name={}&languages={}{of}", enc_query(key), enc_query(title), w.language.to_uppercase()), &[], None, end)?)?;
    let l = v["subtitles"].as_array().cloned().unwrap_or_default();
    // Series results mix single episodes with whole-season packs: the episode's own file first.
    let own = w.part.and_then(|(_, e)| l.iter().find(|s| s["episode"].as_i64() == Some(e) || s["episode"].as_str() == Some(&e.to_string())));
    let Some(path) = own.or(l.first()).and_then(|s| s["url"].as_str()) else { return Ok(None) };
    let zip = ask(http, &format!("https://dl.subdl.com{path}"), &[], None, end)?;
    first_srt(&zip, w.part.filter(|_| own.is_none()).map(|(s, e)| episode_tag(s, e)).as_ref())
}
/// S01E02 or 1x02 in a file name.
fn episode_tag(s: i64, e: i64) -> Regex { Regex::new(&format!(r"(?i)(?:s0*{s}\W?e0*{e}|\b0*{s}x0*{e})(?:\D|$)")).unwrap() }
/// The first .srt in the zip, of that episode if one is given.
fn first_srt(zip: &[u8], episode: Option<&Regex>) -> Result<Option<Vec<u8>>> {
    let bad = |e: zip::result::ZipError| Error::data(e.to_string());
    let mut z = zip::ZipArchive::new(Cursor::new(zip)).map_err(bad)?;
    let Some(name) = z.file_names().filter_map(|n| n.ok()).find(|n| n.to_lowercase().ends_with(".srt") && episode.is_none_or(|e| e.is_match(n))).map(|n| n.into_owned()) else { return Ok(None) };
    let mut out = vec![];
    z.by_name(&name).map_err(bad)?.take(MOST).read_to_end(&mut out).map_err(|e| Error::data(e.to_string()))?;
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::tempfile_dir::Dir, http::testing::{Answer, Server}};
    use std::io::Write;

    fn zip_of(l: &[&str]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
        for n in l { z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap(); z.write_all(n.as_bytes()).unwrap(); }
        z.finish().unwrap().into_inner()
    }
    fn wanted(part: Option<(i64, i64)>) -> Wanted<'static> { Wanted { name: "EN - The Matrix (1999)", year: Some(1999), part, language: "en" } }

    #[test] fn a_season_pack_gives_the_episode() {
        let t = episode_tag(1, 2);
        assert_eq!(["Show.S01E02.720p.srt", "Show 1x02 Title.srt", "Show.S01E12.srt", "Show.S01E20.srt"].map(|n| t.is_match(n)), [true, true, false, false]);
        let z = zip_of(&["readme.txt", "Show.S01E01.srt", "Show.S01E02.SRT"]);
        assert_eq!(first_srt(&z, Some(&t)).unwrap().unwrap(), b"Show.S01E02.SRT");
        assert_eq!(first_srt(&z, None).unwrap().unwrap(), b"Show.S01E01.srt");
        assert!(first_srt(&zip_of(&[]), None).unwrap().is_none() && first_srt(b"not a zip", None).is_err());
    }
    #[test] fn both_sites_are_asked_as_they_want() {
        let d = Dir::new();
        let s = Server::new(|p, all| if p.contains("/download") { assert!(all.ends_with(r#"{"file_id":42}"#)); r#"{"link":"https://www.opensubtitles.com/f.srt"}"#.into() } else if p.ends_with("f.srt") { "from the site".into() }
            else if p.contains("subdl.com/s.zip") { zip_of(&["a.srt"]).into() } else if p.contains("subdl") { r#"{"subtitles":[{"episode":null,"url":"/pack.zip"},{"episode":2,"url":"/s.zip"}]}"#.into() }
            else if all.to_lowercase().contains("api-key: k y") { r#"{"data":[{"attributes":{"files":[{"file_id":42}]}}]}"#.into() } else { Answer::status(403) });
        let http = Http::pretending(&s.base);
        let read = |p: Option<PathBuf>| std::fs::read_to_string(p.unwrap()).unwrap();
        assert_eq!(read(find(&http, "OPENSUBTITLES", "k y", &wanted(None), &d.0)), "from the site");
        assert_eq!(read(find(&http, "SUBDL", "k y", &wanted(Some((1, 2))), &d.0)), "a.srt");
        assert!(find(&http, "OPENSUBTITLES", "wrong", &wanted(None), &d.0).is_none() && find(&http, "OFF", "k y", &wanted(None), &d.0).is_none() && find(&http, "SUBDL", "", &wanted(None), &d.0).is_none());
        let seen = s.seen.lock().unwrap();
        assert_eq!(seen[0], "/web/api.opensubtitles.com/api/v1/subtitles?query=The%20Matrix&languages=en&year=1999");
        assert!(seen.iter().any(|p| p.contains("film_name=The%20Matrix&languages=EN&type=tv&season_number=1&episode_number=2")));
    }
}
