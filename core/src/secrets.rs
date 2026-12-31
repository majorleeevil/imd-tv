//! Logins: encrypted in the database, and out of saved links.
use crate::{Error, Result};
use aes_gcm::{Aes256Gcm, KeyInit, aead::{Aead, Nonce}};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};

const PREFIX: &str = "enc1:";

/// Encrypts with a key that is in the system's key store, or only in memory when there is none.
/// Then what was saved can't be read after the app closes, and the login is asked for again.
pub struct Secrets { cipher: Aes256Gcm, pub persistent: bool }

fn random<const N: usize>() -> [u8; N] { let mut b = [0; N]; getrandom::fill(&mut b).expect("the system gives random numbers"); b }

impl Secrets {
    pub fn system() -> Self {
        let stored = || -> std::result::Result<Vec<u8>, keyring::Error> {
            let e = keyring::Entry::new("IMD TV", "playlist logins")?;
            match e.get_secret() {
                Ok(k) if k.len() == 32 => Ok(k),
                Ok(_) | Err(keyring::Error::NoEntry) => { let k: [u8; 32] = random(); e.set_secret(&k)?; Ok(k.to_vec()) }
                Err(e) => Err(e),
            }
        };
        match stored() {
            Ok(k) => Self { cipher: Aes256Gcm::new_from_slice(&k).expect("32 bytes"), persistent: true },
            Err(e) => { log::warn!("No key store, so logins are kept until the app closes: {e}"); Self::session() }
        }
    }
    /// A key that is gone when the app closes.
    pub fn session() -> Self { Self { cipher: Aes256Gcm::new_from_slice(&random::<32>()).expect("32 bytes"), persistent: false } }

    pub fn with_key(k: &[u8; 32]) -> Self { Self { cipher: Aes256Gcm::new_from_slice(k).expect("32 bytes"), persistent: true } }

    pub fn encrypt(&self, s: &str) -> Result<String> {
        if s.is_empty() { return Ok(String::new()); }
        let iv: [u8; 12] = random();
        let sealed = self.cipher.encrypt(&Nonce::<Aes256Gcm>::from(iv), s.as_bytes()).map_err(|_| Error::data("The login couldn't be encrypted, so it wasn't saved"))?;
        Ok(PREFIX.to_string() + &B64.encode([&iv[..], &sealed].concat()))
    }
    pub fn encrypt_opt(&self, s: &Option<String>) -> Result<Option<String>> { s.as_deref().map(|v| self.encrypt(v)).transpose() }
    /// None when it was encrypted with another key: the login has to be entered again.
    pub fn decrypt(&self, s: &str) -> Option<String> {
        if s.is_empty() { return Some(String::new()); }
        let b = B64.decode(s.strip_prefix(PREFIX)?).ok()?;
        let (iv, sealed) = b.split_at_checked(12)?;
        let iv: [u8; 12] = iv.try_into().ok()?;
        String::from_utf8(self.cipher.decrypt(&Nonce::<Aes256Gcm>::from(iv), sealed).ok()?).ok()
    }
}

/// Stand-ins for the login in saved stream and guide links; [`with_login`] puts the real one back when a link is used.
pub const USER_TOKEN: &str = "~iptvu~";
pub const PASS_TOKEN: &str = "~iptvp~";

#[derive(Clone, PartialEq)]
pub struct Login { pub username: String, pub password: String }
impl Login { pub fn new(username: impl Into<String>, password: impl Into<String>) -> Self { Self { username: username.into(), password: password.into() } } }
impl std::fmt::Debug for Login { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("Login(…)") } }

// What OkHttp encodes, so links are the same as 1.5's.
const PATH: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'<').add(b'>').add(b'^').add(b'`').add(b'{').add(b'}').add(b'|').add(b'/').add(b'\\').add(b'?').add(b'#').add(b'[').add(b']').add(b'%');
const QUERY: &AsciiSet = &CONTROLS.add(b' ').add(b'!').add(b'"').add(b'#').add(b'$').add(b'&').add(b'\'').add(b'(').add(b')').add(b',').add(b'/').add(b':').add(b';').add(b'<').add(b'=').add(b'>')
    .add(b'?').add(b'@').add(b'[').add(b'\\').add(b']').add(b'^').add(b'`').add(b'{').add(b'|').add(b'}').add(b'~').add(b'%').add(b'+');
pub fn enc_path(s: &str) -> String { utf8_percent_encode(s, PATH).to_string() }
pub fn enc_query(s: &str) -> String { utf8_percent_encode(s, QUERY).to_string() }
fn dec(s: &str) -> String { percent_decode_str(s).decode_utf8_lossy().into_owned() }
fn dec_query(s: &str) -> String { dec(&s.replace('+', " ")) }

/// (up to the path, path segments, query, fragment with its #), or none when it isn't a web address.
fn split(url: &str) -> Option<(&str, Vec<&str>, Option<&str>, &str)> {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let start = if lower.starts_with("http://") { 7 } else if lower.starts_with("https://") { 8 } else { return None };
    let (rest, frag) = url.split_at(url.find('#').unwrap_or(url.len()));
    let (rest, query) = match rest.split_once('?') { Some((r, q)) => (r, Some(q)), None => (rest, None) };
    let slash = rest.get(start..)?.find('/').map_or(rest.len(), |i| i + start);
    Some((&rest[..slash], if slash == rest.len() { vec![] } else { rest[slash + 1..].split('/').collect() }, query, frag))
}
fn join(head: &str, segs: &[String], query: Option<String>, frag: &str) -> String {
    let mut s = head.to_string();
    for p in segs { s.push('/'); s.push_str(p); }
    if let Some(q) = query { s.push('?'); s.push_str(&q); }
    s + frag
}
fn map_query(q: Option<&str>, f: impl Fn(&str, &str) -> Option<String>) -> Option<String> {
    Some(q?.split('&').map(|kv| match kv.split_once('=') { Some((k, v)) => f(&dec_query(k), &dec_query(v)).map_or(kv.to_string(), |n| format!("{k}={}", enc_query(&n))), None => kv.to_string() }).collect::<Vec<_>>().join("&"))
}

/// `url` with the login's stand-ins replaced; others unchanged.
pub fn with_login(url: &str, login: Option<&Login>) -> String {
    let Some(l) = login.filter(|_| has_login_placeholders(url)) else { return url.into() };
    let Some((head, segs, query, frag)) = split(url) else { return url.into() };
    let segs: Vec<_> = segs.iter().map(|s| match dec(s).as_str() { USER_TOKEN => enc_path(&l.username), PASS_TOKEN => enc_path(&l.password), _ => s.to_string() }).collect();
    let q = map_query(query, |k, v| match (k, v) { ("username", USER_TOKEN) => Some(l.username.clone()), ("password", PASS_TOKEN) => Some(l.password.clone()), _ => None });
    join(head, &segs, q, frag)
}
/// The reverse: the login's path segments and query values become stand-ins.
pub fn without_login(url: &str, l: &Login) -> String {
    let Some((head, segs, query, frag)) = split(url) else { return url.into() };
    let mut segs: Vec<_> = segs.iter().map(|s| s.to_string()).collect();
    if let Some(i) = (1..segs.len()).find(|&i| dec(&segs[i - 1]) == l.username && dec(&segs[i]) == l.password) { segs[i - 1] = USER_TOKEN.into(); segs[i] = PASS_TOKEN.into(); }
    let q = map_query(query, |k, v| if k == "username" && v == l.username { Some(USER_TOKEN.into()) } else if k == "password" && v == l.password { Some(PASS_TOKEN.into()) } else { None });
    join(head, &segs, q, frag)
}
/// An M3U address's login when it has the common `?username=…&password=…` form.
pub fn m3u_login(url: &str) -> Option<Login> {
    let q = split(url)?.2?;
    let get = |n: &str| q.split('&').filter_map(|kv| kv.split_once('=')).find(|(k, _)| dec_query(k) == n).map(|(_, v)| dec_query(v)).filter(|v| !v.is_empty());
    Some(Login { username: get("username").filter(|u| u != USER_TOKEN)?, password: get("password")? })
}
/// The M3U address as a backup holds it: its login replaced by stand-ins.
pub fn m3u_backup_url(url: &str) -> String { m3u_login(url).map_or(url.into(), |l| without_login(url, &l)) }
/// True when one of `secrets` is in `url`: a whole decoded part of it or, from five letters, anywhere.
pub fn url_holds_any(url: &str, secrets: &[&str]) -> bool {
    let Some((head, segs, query, _)) = split(url) else { return secrets.iter().any(|s| url.contains(s)) };
    let mut parts: Vec<String> = segs.iter().map(|s| dec(s)).collect();
    parts.extend(query.unwrap_or("").split('&').filter_map(|kv| kv.split_once('=')).map(|(_, v)| dec_query(v)));
    if let Some((user, _)) = head.split_once("//").and_then(|(_, h)| h.rsplit_once('@')) { parts.extend(user.split(':').map(dec)); }
    let decoded = parts.join("/");
    secrets.iter().any(|s| parts.iter().any(|p| p == s) || (s.chars().count() >= 5 && decoded.contains(s)))
}
pub fn has_login_placeholders(url: &str) -> bool { url.contains("iptvu") || url.contains("iptvp") }

#[cfg(test)]
mod tests {
    use super::*;
    fn login() -> Login { Login::new("jo hn", "p/ss") }

    #[test] fn fills_path_placeholders() { assert_eq!(with_login("http://h:8080/live/~iptvu~/~iptvp~/1.ts", Some(&login())), "http://h:8080/live/jo%20hn/p%2Fss/1.ts") }
    #[test] fn fills_encoded_query_placeholders() {
        assert_eq!(with_login("http://h/xmltv.php?username=%7Eiptvu%7E&password=%7Eiptvp%7E", Some(&login())), "http://h/xmltv.php?username=jo%20hn&password=p%2Fss")
    }
    #[test] fn leaves_other_links_alone() {
        assert_eq!(with_login("http://h/a/b.ts", Some(&login())), "http://h/a/b.ts");
        assert_eq!(with_login("http://h/live/~iptvu~/~iptvp~/1.ts", None), "http://h/live/~iptvu~/~iptvp~/1.ts");
    }
    #[test] fn round_trips_old_links() {
        let old = "http://h/live/jo%20hn/p%2Fss/1.ts";
        assert_eq!(with_login(&without_login(old, &login()), Some(&login())), old);
        assert_eq!(without_login(old, &login()), "http://h/live/~iptvu~/~iptvp~/1.ts");
    }
    #[test] fn url_holds_any_matches_whole_decoded_parts() {
        let l = ["al", "p@ss word"];
        assert!(url_holds_any("http://h/xmltv.php?username=al&password=p%40ss%20word", &l));
        assert!(url_holds_any("http://h/al/x/epg.xml", &l));
        assert!(!url_holds_any("http://h/global/channels.xml", &l));
        let long = ["user1", "S3cretPw"];
        assert!(url_holds_any("http://h/epg/user1/S3cretPw.xml", &long));
        assert!(url_holds_any("http://h/epg.xml?auth=user1:S3cretPw", &long));
        assert!(url_holds_any("http://user1:x@h/epg.xml", &long));
    }
    #[test] fn m3u_addresses() {
        let u = "http://h/get.php?username=al&password=pw&type=m3u_plus";
        assert_eq!(m3u_login(u), Some(Login::new("al", "pw")));
        assert_eq!(m3u_backup_url(u), "http://h/get.php?username=%7Eiptvu%7E&password=%7Eiptvp%7E&type=m3u_plus");
        assert_eq!(m3u_login(&m3u_backup_url(u)), None);
    }
    #[test] fn another_key_reads_nothing() {
        let (a, b) = (Secrets::session(), Secrets::session());
        let e = a.encrypt("S3cret").unwrap();
        assert_eq!(a.decrypt(&e).as_deref(), Some("S3cret"));
        assert_eq!(b.decrypt(&e), None);
        assert_eq!(a.decrypt("plain"), None);
        assert_ne!(a.encrypt("S3cret").unwrap(), e);
    }
    #[test] fn a_login_is_not_printed() { assert_eq!(format!("{:?}", login()), "Login(…)") }
}
