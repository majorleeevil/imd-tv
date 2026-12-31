//! M3U catch-up: what a playlist says about it, and the link for a past programme.
use super::stream_headers::ktrim;
use chrono::DateTime;
use regex::{Captures, Regex};
use std::{collections::HashMap, sync::LazyLock};

static PLAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$?\{(utc|start|utcend|end|lutc|now|timestamp|duration|offset|Y|m|d|H|M|S)\}").unwrap());
static FORMATTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{(utc|start|end|utcend):([^}]*)\}").unwrap());

/// (days kept, packed "type|template") from an entry's attributes; none of either when it has none.
pub(crate) fn catch_up_attrs(a: &HashMap<String, String>) -> (Option<i64>, Option<String>) {
    let get = |k: &str| a.get(k).map(|v| ktrim(v)).filter(|v| !v.is_empty());
    let kind = get("catchup").map(str::to_lowercase);
    let source = get("catchup-source");
    let days = ["catchup-days", "tvg-rec", "timeshift"].iter().find_map(|&k| get(k)?.parse::<i32>().ok().filter(|d| *d > 0)).map(i64::from);
    let packed = (kind.is_some() || source.is_some()).then(|| format!("{}|{}", kind.as_deref().unwrap_or("default"), source.unwrap_or_default()));
    (days.or(packed.is_some().then_some(7)), packed)
}

/// The catch-up link for an M3U channel. `packed` is [`crate::model::Channel::catchup_source`]; none or an unknown type = shift.
/// None for type xc, whose link [`super::catchup::urls`] makes.
pub fn url(live_url: &str, packed: Option<&str>, start_ms: i64, stop_ms: i64, now_ms: i64) -> Option<String> {
    let (kind, template) = packed.map_or((String::new(), ""), |p| {
        let (k, t) = p.split_once('|').unwrap_or((p, ""));
        (k.to_lowercase(), t)
    });
    let fill = |s: &str| fill(s, start_ms, stop_ms, now_ms);
    let join = |add: &str| match add.strip_prefix(['?', '&']) {
        Some(rest) => format!("{live_url}{}{rest}", if live_url.contains('?') { '&' } else { '?' }),
        None => format!("{live_url}{add}"),
    };
    let utc = start_ms / 1000;
    let path = live_url.split('?').next().unwrap_or_default();
    // Replaces the last path segment, keeping the query (tokens).
    let swap = |seg: String| format!("{}/{seg}{}", path.rsplit_once('/').map_or(path, |p| p.0), &live_url[path.len()..]);
    let last = path.rsplit('/').next().unwrap_or_default();
    Some(match kind.as_str() {
        "xc" => return None,
        "default" => fill(template),
        "append" => join(&fill(template)),
        // index.m3u8 → index-{utc}-{duration}.m3u8; the same for mono.m3u8, video.m3u8, …
        "flussonic" | "flussonic-hls" | "fs" if last.to_ascii_lowercase().ends_with(".m3u8") => swap(format!("{}-{utc}-{}.m3u8", &last[..last.len() - 5], (stop_ms - start_ms) / 1000)),
        "flussonic" | "flussonic-hls" | "fs" | "flussonic-ts" => swap(format!("timeshift_abs-{utc}.ts")),
        _ => join(&fill("?utc={utc}&lutc={lutc}")),
    })
}

fn fill(template: &str, start_ms: i64, stop_ms: i64, now_ms: i64) -> String {
    let (start, stop, now) = (start_ms / 1000, stop_ms / 1000, now_ms / 1000);
    let part = |ms: i64, c: char| {
        let format = match c { 'Y' => "%Y", 'm' => "%m", 'd' => "%d", 'H' => "%H", 'M' => "%M", _ => "%S" };
        DateTime::from_timestamp_millis(ms).map_or(String::new(), |t| t.format(format).to_string())
    };
    let formatted = FORMATTED.replace_all(template, |m: &Captures| {
        let ms = if matches!(&m[1], "end" | "utcend") { stop_ms } else { start_ms };
        m[2].chars().map(|c| if "YmdHMS".contains(c) { part(ms, c) } else { c.into() }).collect::<String>()
    });
    PLAIN.replace_all(&formatted, |m: &Captures| match &m[1] {
        "utc" | "start" => start.to_string(),
        "utcend" | "end" => stop.to_string(),
        "lutc" | "now" | "timestamp" => now.to_string(),
        "duration" => (stop - start).to_string(),
        "offset" => (now - start).to_string(),
        p => part(start_ms, p.chars().next().unwrap_or('S')),
    }).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2024-03-05 06:07:08 UTC .. +1h; now 100 s after start
    const START: i64 = 1_709_618_828_000;
    fn u(live: &str, packed: Option<&str>) -> Option<String> { url(live, packed, START, START + 3_600_000, START + 100_000) }
    fn is(live: &str, packed: &str, want: &str) { assert_eq!(u(live, Some(packed)).as_deref(), Some(want)) }

    #[test] fn default_is_the_full_template() { is("http://h/1", "default|http://c/x?s={utc}&e={utcend}", "http://c/x?s=1709618828&e=1709622428") }
    #[test] fn append_uses_question_mark_or_ampersand() {
        is("http://h/1", "append|?utc={start}", "http://h/1?utc=1709618828");
        is("http://h/1?t=x", "append|?utc={start}", "http://h/1?t=x&utc=1709618828");
        is("http://h/1", "append|/arch", "http://h/1/arch");
    }
    #[test] fn shift_and_unknown_and_none_types() {
        is("http://h/1", "shift|", "http://h/1?utc=1709618828&lutc=1709618928");
        assert_eq!(u("http://h/1?t=x", None).as_deref(), Some("http://h/1?t=x&utc=1709618828&lutc=1709618928"));
        is("http://h/1", "weird|", "http://h/1?utc=1709618828&lutc=1709618928");
    }
    #[test] fn flussonic_rewrites_the_last_segment() {
        is("http://h/ch/index.m3u8?token=a", "flussonic|", "http://h/ch/index-1709618828-3600.m3u8?token=a");
        is("http://h/ch/mono.m3u8", "fs|", "http://h/ch/mono-1709618828-3600.m3u8");
        is("http://h/ch/index.m3u8", "flussonic-hls|", "http://h/ch/index-1709618828-3600.m3u8");
        is("http://h/ch/mpegts", "flussonic|", "http://h/ch/timeshift_abs-1709618828.ts");
        is("http://h/ch/live.ts?t=1", "flussonic|", "http://h/ch/timeshift_abs-1709618828.ts?t=1");
        is("http://h/ch/index.m3u8", "flussonic-ts|", "http://h/ch/timeshift_abs-1709618828.ts");
    }
    #[test] fn xc_is_left_to_the_xtream_builder() { assert_eq!(u("http://h/1", Some("xc|")), None) }
    #[test] fn time_placeholders() {
        is("http://h/1", "default|{utc} {start} ${start} {utcend} {end} ${end} {lutc} {now} {timestamp} ${now} ${timestamp} {duration} ${duration} {offset}",
            "1709618828 1709618828 1709618828 1709622428 1709622428 1709622428 1709618928 1709618928 1709618928 1709618928 1709618928 3600 3600 100");
    }
    #[test] fn date_parts() { is("http://h/1", "default|{Y}{m}{d}{H}{M}{S}", "20240305060708") }
    #[test] fn formatted_placeholders() { is("http://h/1", "default|{utc:Y-m-d:H-M} {end:Y-m-d:H-M} {start:Y/m/d} {utcend:H}", "2024-03-05:06-07 2024-03-05:07-07 2024/03/05 07") }
}
