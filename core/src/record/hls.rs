//! HLS playlists, as far as saving a channel needs them.
use regex::Regex;
use std::sync::LazyLock;
use url::Url;

#[derive(Debug, PartialEq)]
pub struct Media { pub first: i64, pub target_sec: i64, pub segments: Vec<Url>, pub ended: bool, /** "encrypted" or "fMP4": only plain MPEG-TS segments are saved. */ pub unsupported: Option<&'static str> }
#[derive(Debug, PartialEq)]
pub enum Hls { /** Address and bandwidth. */ Master(Vec<(Url, i64)>), Media(Media) }

/// None when `text` isn't a playlist. `base`: where it came from, after redirects.
pub fn parse(text: &str, base: &Url) -> Option<Hls> {
    static BANDWIDTH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[:,])BANDWIDTH=(\d+)").unwrap());
    let mut lines = text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty());
    if lines.next() != Some("#EXTM3U") { return None; }
    let mut m = Media { first: 0, target_sec: 6, segments: vec![], ended: false, unsupported: None };
    let (mut variants, mut pending) = (vec![], None);
    for l in lines {
        if l.starts_with("#EXT-X-STREAM-INF:") { pending = Some(BANDWIDTH.captures(l).and_then(|c| c[1].parse().ok()).unwrap_or(0)); }
        else if let Some(v) = l.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") { m.first = v.trim().parse().unwrap_or(0); }
        else if let Some(v) = l.strip_prefix("#EXT-X-TARGETDURATION:") { m.target_sec = v.trim().parse::<f64>().map_or(6, |v| v as i64); }
        else if l == "#EXT-X-ENDLIST" { m.ended = true; }
        else if l.starts_with("#EXT-X-KEY:") { if !l.contains("METHOD=NONE") { m.unsupported = Some("encrypted"); } }
        else if l.starts_with("#EXT-X-MAP:") { m.unsupported = m.unsupported.or(Some("fMP4")); }
        else if !l.starts_with('#') && let Ok(u) = base.join(l) { match pending.take() { Some(b) => variants.push((u, b)), None => m.segments.push(u) } }
    }
    Some(if variants.is_empty() { Hls::Media(m) } else { Hls::Master(variants) })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn base() -> Url { Url::parse("http://h/live/a/index.m3u8?t=1").unwrap() }
    #[test] fn a_list_of_qualities() {
        let Some(Hls::Master(v)) = parse("#EXTM3U\n#EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=5,BANDWIDTH=100,CODECS=\"a,b\"\nlo.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=900\n/hi.m3u8\n", &base()) else { panic!() };
        assert_eq!(v.iter().map(|v| (v.0.as_str(), v.1)).collect::<Vec<_>>(), [("http://h/live/a/lo.m3u8", 100), ("http://h/hi.m3u8", 900)]);
    }
    #[test] fn a_list_of_segments() {
        let Some(Hls::Media(m)) = parse("\u{feff}#EXTM3U\r\n#EXT-X-TARGETDURATION:8.5\r\n#EXT-X-MEDIA-SEQUENCE:41\r\n#EXTINF:8,\r\ns1.ts?x=1\r\n#EXTINF:8,\r\nhttp://o/s2.ts\r\n#EXT-X-ENDLIST", &base()) else { panic!() };
        assert_eq!((m.first, m.target_sec, m.ended, m.unsupported), (41, 8, true, None));
        assert_eq!(m.segments.iter().map(Url::as_str).collect::<Vec<_>>(), ["http://h/live/a/s1.ts?x=1", "http://o/s2.ts"]);
    }
    #[test] fn what_cannot_be_saved() {
        let why = |t: &str| match parse(t, &base()) { Some(Hls::Media(m)) => m.unsupported, _ => panic!() };
        assert_eq!(why("#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\na.ts"), Some("encrypted"));
        assert_eq!(why("#EXTM3U\n#EXT-X-KEY:METHOD=NONE\na.ts"), None);
        assert_eq!(why("#EXTM3U\n#EXT-X-MAP:URI=\"i.mp4\"\na.m4s"), Some("fMP4"));
        assert_eq!(parse("<html>", &base()), None);
    }
}
