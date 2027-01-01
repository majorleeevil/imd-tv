//! A recording's file: its name, and the small text file beside it with the guide's details.
use crate::db::rows::RecordingRow;
use chrono::{Local, NaiveDateTime, TimeZone};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

const PART: usize = 45;
const STAMP: &str = "%Y-%m-%d %H%M";
/// The endings the app writes: recordings are .ts, downloads keep the one they had.
static ENDING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(ts|mp4|mkv|avi|m4v|mov|webm)$").unwrap());

/// A download's ending by its address; .ts when it doesn't say (the player goes by what is in it).
pub fn ending(url: &str) -> String { ENDING.find(url.split('?').next().unwrap_or("")).map_or(".ts".into(), |m| m.as_str().to_lowercase()) }

/// "‹channel› - ‹title› - ‹yyyy-mm-dd HHmm›.ts", fit for any kind of disk. Made from names only, never an address.
pub fn file_name(channel: &str, title: &str, start: i64, ending: &str) -> String {
    let clean = |s: &str, or: &str| {
        let s: String = s.chars().map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { ' ' } else { c }).collect();
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        let cut: String = s.trim_matches([' ', '.']).chars().take(PART).collect();
        Some(cut.trim_matches([' ', '.']).to_string()).filter(|s| !s.is_empty()).unwrap_or(or.into())
    };
    let when = Local.timestamp_millis_opt(start).single().unwrap_or_default().format(STAMP);
    format!("{} - {} - {when}{ending}", clean(channel, "Channel"), clean(title, "Recording"))
}
/// `name`, then "‹name› (2).ts", "(3)"…
pub fn numbered(name: &str, n: usize) -> String {
    if n < 2 { return name.into(); }
    let end = ENDING.find(name).map_or("", |m| m.as_str());
    format!("{} ({n}){end}", &name[..name.len() - end.len()])
}
/// Channel, title and start back from a [`file_name`].
pub fn read_name(name: &str) -> Option<(String, String, i64)> {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.+?) - (.+) - (\d{4}-\d{2}-\d{2} \d{4})(?: \(\d+\))?\.(?:ts|mp4|mkv|avi|m4v|mov|webm)$").unwrap());
    let m = NAME.captures(name)?;
    let at = Local.from_local_datetime(&NaiveDateTime::parse_from_str(&m[3], STAMP).ok()?).earliest()?;
    Some((m[1].into(), m[2].into(), at.timestamp_millis()))
}

/// As 1.5 writes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Info { pub title: String, pub channel: String, #[serde(default)] pub episode: Option<String>, #[serde(default)] pub description: Option<String>, pub start: i64, pub end: i64 }
pub fn info(r: &RecordingRow) -> Info { Info { title: r.title.clone(), channel: r.channel_name.clone(), episode: r.episode_num.clone(), description: r.description.clone(), start: r.scheduled_start, end: r.scheduled_end } }
/// "….ts" → "….info".
pub fn info_name(file: &str) -> String { format!("{}.info", file.strip_suffix(".ts").unwrap_or(file)) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn names_are_safe_and_read_back() {
        let at = Local.with_ymd_and_hms(2026, 1, 5, 20, 30, 0).unwrap().timestamp_millis();
        let n = file_name("BBC: One/HD", "What?  \"Next\" <...>", at, ".ts");
        assert_eq!(n, "BBC One HD - What Next - 2026-01-05 2030.ts");
        assert_eq!(read_name(&n), Some(("BBC One HD".into(), "What Next".into(), at)));
        assert_eq!(read_name(&numbered(&n, 2)).unwrap().1, "What Next");
        assert_eq!((numbered(&n, 1), numbered("a.mkv", 3)), (n.clone(), "a (3).mkv".into()));
        assert_eq!(file_name("...", "", at, ".mkv"), "Channel - Recording - 2026-01-05 2030.mkv");
        assert!(file_name(&"é😀".repeat(80), &"x".repeat(200), at, ".ts").chars().count() <= 120);
        assert_eq!(read_name("holiday.ts"), None);
        assert_eq!([ending("http://h/a.MKV?x=.ts"), ending("http://h/play/12")], [".mkv", ".ts"]);
        assert_eq!([info_name("/a/b.ts"), info_name("/a/b.mkv")], ["/a/b.info", "/a/b.mkv.info"]);
    }
}
