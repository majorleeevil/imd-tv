//! ClearKey, for channels whose playlist gives the keys (Kodi `license_type` / `license_key`).
use super::stream_headers::headers_of;
use crate::{Error, Result, http::{Http, Req}, model::Drm};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD as B64};
use serde_json::Value;

/// Key id and key, in hex.
pub type Keys = Vec<(String, String)>;

/// The keys of a channel at `url`; asks the licence server when the playlist names one.
pub fn keys(d: &Drm, http: &Http, url: &str, headers: &[(String, String)]) -> Result<Keys> {
    let t = d.r#type.trim().to_lowercase();
    if t.contains("widevine") { return Err(Error::data("This channel is protected with Widevine, which this app can't play")); }
    if !t.contains("clearkey") { return Err(Error::data(format!("Unsupported DRM type “{}”", d.r#type))); }
    let key = d.key.as_deref().unwrap_or("").trim();
    if key.is_empty() { return Err(none()); }
    if !["http://", "https://"].iter().any(|p| key.get(..p.len()).is_some_and(|k| k.eq_ignore_ascii_case(p))) { return parse(key); }
    // Kodi: url|Header=v&Header2=v|postdata|response; only the address and headers matter here.
    let mut parts = key.split('|');
    let (server, own) = (parts.next().unwrap_or(""), headers_of(parts.next().unwrap_or("")));
    let ids = key_ids(&http.get(url, &Req { headers: &borrowed(headers), ..Default::default() })?.text(4 << 20)?);
    if ids.is_empty() { return Err(Error::data("This channel doesn't say which keys it needs")); }
    let ask = serde_json::json!({ "kids": ids.iter().map(|i| B64.encode(i)).collect::<Vec<_>>(), "type": "temporary" }).to_string();
    let answer = http.send(server, &Req { headers: &borrowed(&own), post: Some(("application/json", ask.as_bytes())), ..Default::default() })?;
    if answer.status() >= 400 { return Err(Error::data(format!("The licence server refused (HTTP {})", answer.status()))); }
    parse(&answer.text(1 << 20)?)
}
fn borrowed(h: &[(String, String)]) -> Vec<(&str, &str)> { h.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect() }
fn none() -> Error { Error::data("ClearKey channel without keys") }

/// The key ids a DASH manifest names (`cenc:default_KID="…"`), each once.
fn key_ids(manifest: &str) -> Vec<[u8; 16]> {
    let mut l = vec![];
    for p in manifest.split("default_KID=").skip(1) { if let Some(Ok(id)) = p.get(1..).and_then(|p| p.split(['"', '\'']).next()).map(bytes) && !l.contains(&id) { l.push(id); } }
    l
}

/// `kid:key,kid:key` (hex or base64), a JWK set `{"keys":[…]}` or a `{"kid":"key"}` map.
fn parse(key: &str) -> Result<Keys> {
    let pairs: Vec<(String, String)> = if key.starts_with('{') {
        let v: Value = serde_json::from_str(key).map_err(|_| Error::data("ClearKey keys aren't valid JSON"))?;
        match v.get("keys").and_then(Value::as_array) {
            Some(l) => l.iter().map(|k| { let need = |n: &str| k.get(n).and_then(Value::as_str).map(String::from).ok_or_else(|| Error::data(format!("ClearKey key set without “{n}”"))); Ok((need("kid")?, need("k")?)) }).collect::<Result<_>>()?,
            None => v.as_object().into_iter().flatten().filter_map(|(i, k)| Some((i.clone(), k.as_str()?.into()))).collect(),
        }
    } else {
        key.split([',', ' ', ';']).filter(|s| !s.trim().is_empty()).map(|s| match s.split(':').collect::<Vec<_>>()[..] {
            [i, k] => Ok((i.into(), k.into())),
            _ => Err(Error::data("ClearKey keys must be KID:KEY pairs")),
        }).collect::<Result<_>>()?
    };
    if pairs.is_empty() { return Err(none()); }
    pairs.iter().map(|(i, k)| Ok((hex(&bytes(i)?), hex(&bytes(k)?)))).collect()
}
fn hex(b: &[u8; 16]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }

/// A 16-byte key or key id, hex (dashes allowed) or base64/base64url. The key itself stays out of the error: it may be shown or logged.
fn bytes(s: &str) -> Result<[u8; 16]> {
    let t = s.trim().trim_matches('"');
    let h = t.replace('-', "");
    let b = if h.len() == 32 && h.bytes().all(|b| b.is_ascii_hexdigit()) { (0..16).filter_map(|i| u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()).collect() }
        else { B64.decode(t.replace('+', "-").replace('/', "_").trim_end_matches('=')).map_err(|_| Error::data("A ClearKey key is neither hex nor base64"))? };
    b.try_into().map_err(|_| Error::data("ClearKey keys and key ids must be 16 bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::testing::{Answer, Server};
    const PAIR: &str = "0123456789abcdef0123456789abcdef:fedcba9876543210fedcba9876543210";
    fn of(t: &str, k: Option<&str>) -> Result<Keys> { keys(&Drm { r#type: t.into(), key: k.map(Into::into) }, &Http::new(), "http://127.0.0.1:1/x.mpd", &[]) }
    fn ck(k: &str) -> Result<Keys> { of("org.w3.clearkey", Some(k)) }

    #[test] fn every_way_of_writing_a_key() {
        let want: Keys = vec![PAIR.split_once(':').map(|(a, b)| (a.into(), b.into())).unwrap()];
        for k in [PAIR, "ASNFZ4mrze8BI0VniavN7w==:/ty6mHZUMhD+3LqYdlQyEA==", r#"{"0123456789abcdef0123456789abcdef":"fedcba9876543210fedcba9876543210"}"#,
            r#"{"keys":[{"kty":"oct","kid":"ASNFZ4mrze8BI0VniavN7w","k":"_ty6mHZUMhD-3LqYdlQyEA"}]}"#, "01234567-89ab-cdef-0123-456789abcdef:fedcba9876543210fedcba9876543210"] { assert_eq!(ck(k).unwrap(), want, "{k}"); }
        assert_eq!(ck(&format!("{PAIR},{PAIR}")).unwrap().len(), 2);
    }
    #[test] fn bad_input_is_explained() {
        assert_eq!(of("com.microsoft.playready", Some("https://x")).unwrap_err().to_string(), "Unsupported DRM type “com.microsoft.playready”");
        assert!(of("com.widevine.alpha", None).unwrap_err().to_string().contains("Widevine"));
        assert_eq!(of("clearkey", None).unwrap_err().to_string(), "ClearKey channel without keys");
        for (k, e) in [("nothex:alsonot", "neither"), ("0123:4567", "16 bytes"), ("{broken", "JSON"), ("{}", "without keys"), ("a:b:c", "pairs"), (r#"{"keys":[{"kid":"x"}]}"#, "“k”")] { let t = ck(k).unwrap_err().to_string(); assert!(t.contains(e), "{k}: {t}"); }
    }
    #[test] fn a_licence_server_is_asked_for_the_manifests_keys() {
        let s = Server::new(|p, all| match p {
            "/x.mpd" if all.contains("Box") => Answer::from(r#"<P cenc:default_KID="01234567-89ab-cdef-0123-456789abcdef"/><P cenc:default_KID="01234567-89ab-cdef-0123-456789abcdef"/>"#),
            "/lic?x=1" if all.contains("a b") && all.contains(r#""kids":["ASNFZ4mrze8BI0VniavN7w"]"#) => Answer::from(r#"{"keys":[{"kty":"oct","kid":"ASNFZ4mrze8BI0VniavN7w","k":"_ty6mHZUMhD-3LqYdlQyEA"}],"type":"temporary"}"#),
            _ => Answer::status(403),
        });
        let ask = |k: String| keys(&Drm { r#type: "clearkey".into(), key: Some(k) }, &Http::new(), &format!("{}/x.mpd", s.base), &[("User-Agent".into(), "Box".into())]);
        assert_eq!(ask(format!("{}/lic?x=1|X-Token=a%20b|R{{SSM}}|", s.base)).unwrap()[0].1, "fedcba9876543210fedcba9876543210");
        assert!(ask(format!("{}/no", s.base)).is_err());
    }
}
