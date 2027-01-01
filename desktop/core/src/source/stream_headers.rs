//! Per-stream HTTP headers carried on the link, Kodi style: `url|User-Agent=…&Referer=…` (values percent-encoded).
//! M3U `#EXTVLCOPT` lines are stored this way too.
use crate::{Error, secrets::{Login, with_login}};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

/// Names and values, in the order first given.
pub type Headers = Vec<(String, String)>;

/// Kept among a saved link's headers: what #KODIPROP manifest_type says the stream is, "mpd" or "hls". Never sent to the server.
pub const MANIFEST_TYPE: &str = "x-manifest-type";

// Java's URLEncoder, so saved links are the same as 1.5's.
const VALUE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'.').remove(b'-').remove(b'*').remove(b'_');

/// Kotlin's idea of white space, which trimmed names and addresses in 1.5: no-break spaces stay.
pub(crate) fn is_space(c: char) -> bool { matches!(c, '\t'..='\r' | '\u{1c}'..='\u{1f}') || (c.is_whitespace() && !matches!(c, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}')) }
pub(crate) fn ktrim(s: &str) -> &str { s.trim_matches(is_space) }
pub(crate) fn blank(s: &str) -> bool { ktrim(s).is_empty() }

/// The server answered a playlist request with a web page.
pub(crate) fn web_page() -> Error { Error::data("The server sent a web page instead of the playlist") }

pub(crate) fn put(h: &mut Headers, k: &str, v: &str) {
    match h.iter_mut().find(|x| x.0 == k) { Some(x) => x.1 = v.into(), None => h.push((k.into(), v.into())) }
}

fn decode(v: &str) -> String {
    // A stray % leaves the value as it was written.
    let whole = v.split('%').skip(1).all(|p| p.len() >= 2 && p.as_bytes()[..2].iter().all(u8::is_ascii_hexdigit));
    if whole { percent_decode_str(v).decode_utf8_lossy().into_owned() } else { v.into() }
}

pub fn split_stream_headers(url: &str) -> (&str, Headers) {
    let Some((address, suffix)) = url.split_once('|') else { return (url, Vec::new()) };
    (address, headers_of(suffix))
}
/// `Header=v&Header2=v`, values percent-encoded or plain.
pub(crate) fn headers_of(suffix: &str) -> Headers {
    let mut headers = Headers::new();
    for (k, v) in suffix.split('&').filter_map(|kv| kv.split_once('=')) {
        let k = ktrim(k);
        let name = match k.to_lowercase().as_str() { "user-agent" => "User-Agent", "referer" | "referrer" => "Referer", _ => k };
        put(&mut headers, name, &decode(v));
    }
    headers
}

fn suffix(headers: &[(String, String)]) -> String {
    headers.iter().map(|(k, v)| format!("{k}={}", utf8_percent_encode(v, VALUE))).collect::<Vec<_>>().join("&")
}

pub fn with_stream_headers(url: &str, headers: &[(String, String)]) -> String {
    if headers.is_empty() { url.into() } else { format!("{url}|{}", suffix(headers)) }
}

/// `line`, a playlist's link, with `more` added to the headers it has of its own, which win.
pub fn add_stream_headers(line: &str, more: &[(String, String)]) -> String {
    if !line.contains('|') { return with_stream_headers(line, more); }
    let own = split_stream_headers(line).1;
    let missing: Headers = more.iter().filter(|m| !own.iter().any(|o| o.0 == m.0)).cloned().collect();
    if missing.is_empty() { line.into() } else { format!("{line}&{}", suffix(&missing)) }
}

/// What to request for a saved link: the login filled in, the link's headers over the playlist's user agent.
#[derive(Clone)]
pub struct StreamRequest {
    pub url: String,
    pub headers: Headers,
    /// See [`MANIFEST_TYPE`]; none = not said.
    pub manifest_type: Option<String>,
    /// For a channel encrypted with ClearKey.
    pub keys: super::drm::Keys,
}

pub fn stream_request(saved_url: &str, user_agent: Option<&str>, login: Option<&Login>) -> StreamRequest {
    let (address, mut headers) = split_stream_headers(saved_url);
    let manifest_type = headers.iter().position(|h| h.0 == MANIFEST_TYPE).map(|i| headers.remove(i).1);
    if let Some(a) = user_agent.filter(|_| !headers.iter().any(|h| h.0 == "User-Agent")) { put(&mut headers, "User-Agent", a); }
    StreamRequest { url: with_login(address, login), headers, manifest_type, keys: vec![] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Login;

    fn pairs(v: &[(&str, &str)]) -> Headers { v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() }

    #[test] fn plain_url_has_no_headers() { assert_eq!(split_stream_headers("http://h/a.m3u8"), ("http://h/a.m3u8", vec![])) }
    #[test] fn kodi_suffix_gives_headers() {
        assert_eq!(split_stream_headers("http://h/a.m3u8?x=1|User-Agent=Mozilla%2F5.0%20(X)&referrer=https://site/"),
            ("http://h/a.m3u8?x=1", pairs(&[("User-Agent", "Mozilla/5.0 (X)"), ("Referer", "https://site/")])));
        assert_eq!(split_stream_headers("u|a=100%&b=1+2&junk").1, pairs(&[("a", "100%"), ("b", "1+2")]));
    }
    #[test] fn headers_round_trip() {
        let h = pairs(&[("User-Agent", "VLC/3.0 & co"), ("Referer", "https://a.b/c?d=e")]);
        let u = with_stream_headers("http://h/s.ts", &h);
        assert_eq!(u, "http://h/s.ts|User-Agent=VLC%2F3.0%20%26%20co&Referer=https%3A%2F%2Fa.b%2Fc%3Fd%3De");
        assert_eq!(split_stream_headers(&u), ("http://h/s.ts", h));
    }
    #[test] fn stream_request_fills_login_and_headers() {
        let r = stream_request("http://h/live/~iptvu~/~iptvp~/1.ts|User-Agent=x&Referer=r", Some("playlist"), Some(&Login::new("bob", "pw")));
        assert_eq!(r.url, "http://h/live/bob/pw/1.ts");
        assert_eq!(r.headers, pairs(&[("User-Agent", "x"), ("Referer", "r")]));
        assert_eq!(stream_request("http://h/1.ts", Some("playlist"), None).headers, pairs(&[("User-Agent", "playlist")]));
        assert!(stream_request("http://h/1.ts", None, None).headers.is_empty());
    }
    #[test] fn the_manifest_type_is_read_but_never_sent() {
        let r = stream_request("http://h/play|x-manifest-type=mpd&Referer=r", Some("ua"), None);
        assert_eq!(r.manifest_type.as_deref(), Some("mpd"));
        assert_eq!(r.headers, pairs(&[("Referer", "r"), ("User-Agent", "ua")]));
        assert_eq!(stream_request("http://h/play", Some("ua"), None).manifest_type, None);
    }
}
