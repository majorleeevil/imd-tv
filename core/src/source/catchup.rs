//! Xtream catch-up links.
use super::{server_zone::Zone, xtream::{add_query, add_segments}};
use crate::secrets::{PASS_TOKEN, USER_TOKEN};
use chrono::DateTime;
use url::{Position, Url};

/// Links for the programme `start_ms`–`stop_ms` of the channel whose saved live link is `live_url`
/// (`{host}/live/{user}/{pass}/{id}.{ext}`, login as stand-ins): the `/timeshift/` path form first, then the
/// `streaming/timeshift.php` form some servers want. Times are in the server's `zone`. Empty when `live_url` isn't Xtream.
pub fn urls(live_url: &str, start_ms: i64, stop_ms: i64, zone: Zone) -> Vec<String> {
    let Some(u) = Url::parse(live_url.trim()).ok().filter(|u| matches!(u.scheme(), "http" | "https")) else { return vec![] };
    let seg: Vec<&str> = u.path().split('/').skip(1).collect();
    let Some(at) = seg.iter().rposition(|s| *s == "live").filter(|at| at + 4 == seg.len()) else { return vec![] };
    let file = percent_encoding::percent_decode_str(seg[seg.len() - 1]).decode_utf8_lossy();
    let id = file.rsplit_once('.').map_or(&*file, |f| f.0);
    let mut base = u[..Position::BeforePath].to_string();
    for s in seg[..at].strip_suffix(&[""]).unwrap_or(&seg[..at]) { base.push('/'); base.push_str(s); }
    let minutes = ((stop_ms - start_ms + 59_999) / 60_000).max(1).to_string();
    let Some(start) = DateTime::from_timestamp_millis(start_ms).map(|t| t.with_timezone(&zone.offset(start_ms)).format("%Y-%m-%d:%H-%M").to_string()) else { return vec![] };
    let mut path = base.clone();
    add_segments(&mut path, &["timeshift", USER_TOKEN, PASS_TOKEN, &minutes, &start, &format!("{id}.ts")]);
    let mut php = base;
    add_segments(&mut php, &["streaming", "timeshift.php"]);
    add_query(&mut php, &[("username", USER_TOKEN), ("password", PASS_TOKEN), ("stream", id), ("start", &start), ("duration", &minutes)]);
    vec![path, php]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::{Login, with_login};

    const LIVE: &str = "http://host.example:8080/live/~iptvu~/~iptvp~/162258.ts";
    const START: i64 = 1_763_542_800_000; // 2025-11-19 09:00 UTC
    fn utc() -> Zone { Zone::Named(chrono_tz::UTC) }

    #[test] fn path_form_first_then_php() {
        assert_eq!(urls(LIVE, START, START + 45 * 60_000, utc()), [
            "http://host.example:8080/timeshift/~iptvu~/~iptvp~/45/2025-11-19:09-00/162258.ts",
            "http://host.example:8080/streaming/timeshift.php?username=%7Eiptvu%7E&password=%7Eiptvp%7E&stream=162258&start=2025-11-19%3A09-00&duration=45",
        ]);
    }
    #[test] fn server_zone_and_rounded_up_minutes() {
        let u = urls(LIVE, START, START + 30 * 60_000 + 1, Zone::Named(chrono_tz::Europe::Amsterdam));
        assert_eq!(u[0], "http://host.example:8080/timeshift/~iptvu~/~iptvp~/31/2025-11-19:10-00/162258.ts");
    }
    #[test] fn login_fills_both_forms() {
        let u: Vec<_> = urls(LIVE, START, START + 60_000, utc()).iter().map(|u| with_login(u, Some(&Login::new("me", "pw")))).collect();
        assert_eq!(u[0], "http://host.example:8080/timeshift/me/pw/1/2025-11-19:09-00/162258.ts");
        assert!(u[1].contains("username=me&password=pw&stream=162258"));
    }
    #[test] fn hls_and_subpath_hosts() {
        assert_eq!(urls("http://h/x/live/~iptvu~/~iptvp~/7.m3u8", START, START + 1, utc())[0], "http://h/x/timeshift/~iptvu~/~iptvp~/1/2025-11-19:09-00/7.ts");
    }
    #[test] fn not_xtream() {
        assert!(urls("http://h/stream/abc.m3u8", START, START + 1, utc()).is_empty());
        assert!(urls("stalker://123", START, START + 1, utc()).is_empty());
    }
}
