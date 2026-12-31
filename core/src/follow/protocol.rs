//! Following a TV box: what is sent to it and what it answers. No networking here.
//! Every body but the pairing answer is sealed: a 12-byte IV, then AES-256-GCM ciphertext and tag.
use crate::{Error, Result, backup::file::{BProgress, Backup}};
use aes_gcm::{Aes256Gcm, KeyInit, aead::{Aead, Nonce}};
use serde::{Deserialize, Serialize};
use std::fmt;

/// The mDNS service type a TV box advertises; the service name is the box's name and [`SERVICE_SUFFIX`].
pub const SERVICE: &str = "_imdtv-sync._tcp";
pub const SERVICE_SUFFIX: &str = " (IMD TV)";

pub const X_NAME: &str = "X-Name";
pub const X_CODE: &str = "X-Code";
pub const X_FOLLOWER: &str = "X-Follower";
/// Sent: the last snapshot's hash. Answered: this one's.
pub const X_HASH: &str = "X-Hash";
/// Sent with a snapshot request: watch positions come with the history instead.
pub const X_HISTORY: &str = "X-History";
/// Answered with a snapshot or 304: the box's clock. Boxes before 1.4 don't say.
pub const X_AT: &str = "X-At";

/// No answer is read beyond this.
pub const MAX_MESSAGE: usize = 64 << 20;

/// The box name in an advertised service name. Android numbers a name it sees taken: "Box (IMD TV) (5)".
pub fn advertised_box(service: &str) -> &str {
    let numbered = service.strip_suffix(')').and_then(|s| s.rsplit_once(" (")).filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let name = numbered.map_or(service, |(s, _)| s);
    name.strip_suffix(SERVICE_SUFFIX).unwrap_or(name)
}

pub fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// A pairing's key.
#[derive(Clone, PartialEq)]
pub struct Key([u8; 32]);
impl Key {
    pub fn from_hex(s: &str) -> Option<Key> { Some(Key(unhex(s)?.try_into().ok()?)) }
    /// For storing, encrypted.
    pub fn to_hex(&self) -> String { hex(&self.0) }
    fn cipher(&self) -> Aes256Gcm { Aes256Gcm::new_from_slice(&self.0).expect("32 bytes") }
}
impl fmt::Debug for Key { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("Key(…)") } }

pub fn seal(key: &Key, plain: &[u8]) -> Result<Vec<u8>> {
    let mut iv = [0; 12];
    getrandom::fill(&mut iv).expect("the system gives random numbers");
    let sealed = key.cipher().encrypt(&Nonce::<Aes256Gcm>::from(iv), plain).map_err(|_| Error::data("The message couldn't be encrypted"))?;
    Ok([&iv[..], &sealed].concat())
}
/// Fails for another key and for a message that was changed or cut short.
pub fn open(key: &Key, sealed: &[u8]) -> Result<Vec<u8>> {
    let bad = || Error::data("The TV box's message couldn't be read: pair with it again");
    if sealed.len() > MAX_MESSAGE { return Err(bad()); }
    let (iv, body) = sealed.split_first_chunk::<12>().ok_or_else(bad)?;
    key.cipher().decrypt(&Nonce::<Aes256Gcm>::from(*iv), body).map_err(|_| bad())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SyncPath { Hello, Pair, Snapshot, History }
impl SyncPath {
    pub fn method(self) -> &'static str { if self == Self::Snapshot { "GET" } else { "POST" } }
    pub fn path(self) -> &'static str {
        match self {
            Self::Hello => "/imd-tv/sync/v1/hello",
            Self::Pair => "/imd-tv/sync/v1/pair",
            Self::Snapshot => "/imd-tv/sync/v1/snapshot",
            Self::History => "/imd-tv/sync/v1/history",
        }
    }
}

/// What to send: POSTs carry `body` with its length, even when empty.
pub struct Request { pub path: SyncPath, pub headers: Vec<(&'static str, String)>, pub body: Vec<u8> }
impl Request { fn new(path: SyncPath, headers: Vec<(&'static str, String)>) -> Self { Self { path, headers, body: Vec::new() } } }
/// Without the headers: one is the pairing code.
impl fmt::Debug for Request { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { write!(f, "{} {}", self.path.method(), self.path.path()) } }

fn one_line(s: &str) -> String { s.chars().filter(|c| !c.is_control()).collect() }

/// Asks a box to show a pairing code; status 200 when it does.
pub fn hello(box_name: &str) -> Request {
    Request::new(SyncPath::Hello, vec![(X_NAME, url::form_urlencoded::byte_serialize(box_name.as_bytes()).collect())])
}
/// Sends the code typed in; read the answer with [`read_pair`].
pub fn pair(box_name: &str, code: &str) -> Request { Request::new(SyncPath::Pair, vec![(X_NAME, one_line(box_name)), (X_CODE, one_line(code.trim()))]) }

#[derive(Clone, Debug, PartialEq)]
pub struct Paired { pub follower_id: String, pub key: Key }
/// None: not paired (a wrong code, or not a box's answer).
pub fn read_pair(status: u16, body: &[u8]) -> Option<Paired> {
    if status != 200 || body.len() > 200 { return None; }
    let (id, key) = std::str::from_utf8(body).ok()?.split_once(' ')?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_graphic()) { return None; }
    Some(Paired { follower_id: id.into(), key: Key::from_hex(key)? })
}

/// `force`: the whole snapshot even when unchanged.
pub fn snapshot(follower_id: &str, last_hash: Option<&str>, force: bool) -> Request {
    let hash = last_hash.filter(|_| !force).unwrap_or("");
    Request::new(SyncPath::Snapshot, vec![(X_FOLLOWER, follower_id.into()), (X_HASH, hash.into()), (X_HISTORY, "1".into())])
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SLogin { pub username: String, pub password: String }
impl fmt::Debug for SLogin { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("SLogin(…)") } }

/// What a box sends: its backup, the logins by playlist index, and the playlist in use (index).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub backup: Backup,
    pub logins: Vec<Option<SLogin>>,
    #[serde(default)] pub active: Option<i64>,
}

#[derive(Debug)]
pub enum SnapshotAnswer {
    Unchanged { at: Option<i64> },
    New { snapshot: Box<Snapshot>, hash: Option<String>, at: Option<i64> },
    /// The box no longer allows this follower.
    Refused,
    Failed(u16),
}
/// `hash` and `at` are the answer's [`X_HASH`] and [`X_AT`].
pub fn read_snapshot(key: &Key, status: u16, hash: Option<&str>, at: Option<&str>, body: &[u8]) -> Result<SnapshotAnswer> {
    let at = at.and_then(|a| a.parse().ok());
    Ok(match status {
        200 => SnapshotAnswer::New { snapshot: Box::new(serde_json::from_slice(&open(key, body)?)?), hash: hash.map(Into::into), at },
        304 => SnapshotAnswer::Unchanged { at },
        403 => SnapshotAnswer::Refused,
        s => SnapshotAnswer::Failed(s),
    })
}

/// A live channel under Recently watched.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SRecent { pub channel: String, pub at: i64 }

/// One playlist's watch history; the playlist is known by its type, address and username.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SHistory {
    pub r#type: String,
    pub url: String,
    #[serde(deserialize_with = "Deserialize::deserialize")] pub username: Option<String>,
    pub progress: Vec<BProgress>,
    pub recents: Vec<SRecent>,
}
impl fmt::Debug for SHistory {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.debug_struct("SHistory").field("type", &self.r#type).field("progress", &self.progress.len()).field("recents", &self.recents.len()).finish_non_exhaustive() }
}

/// What was watched here since the last time.
pub fn history(follower_id: &str, key: &Key, mine: &[SHistory]) -> Result<Request> {
    Ok(Request { body: seal(key, &serde_json::to_vec(mine)?)?, ..Request::new(SyncPath::History, vec![(X_FOLLOWER, follower_id.into())]) })
}
/// The box's whole history. None: not taken (404 from a box before 1.3).
pub fn read_history(key: &Key, status: u16, body: &[u8]) -> Result<Option<Vec<SHistory>>> {
    if status != 200 { return Ok(None); }
    Ok(Some(serde_json::from_slice(&open(key, body)?)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(n: u8) -> Key { Key::from_hex(&hex(&[n; 32])).unwrap() }
    const SNAPSHOT: &str = r#"{"backup":{"playlists":[],"settings":{"clock24h":false}},"logins":[{"username":"al","password":"S3cret"},null],"active":0,"later":1}"#;

    #[test] fn seal_opens_with_the_right_key_only() {
        let mut s = seal(&key(1), b"hello").unwrap();
        assert_eq!(open(&key(1), &s).unwrap(), b"hello");
        assert_ne!(seal(&key(1), b"hello").unwrap(), s);
        assert!(open(&key(2), &s).is_err());
        *s.last_mut().unwrap() ^= 1;
        assert!(open(&key(1), &s).is_err());
    }
    #[test] fn short_and_huge_messages_are_errors() {
        for n in [0, 5, 12, 27] { assert!(open(&key(1), &vec![0; n]).is_err()); }
        assert!(open(&key(1), &vec![0; MAX_MESSAGE + 1]).is_err());
    }
    // As Java writes it: 12-byte IV, then ciphertext and tag (the all-zero AES-256-GCM test vector).
    #[test] fn the_layout_is_the_tv_boxs() {
        let mut s = vec![0; 12];
        s.extend(unhex("530f8afbc74536b9a963b4f1c4cb738b").unwrap());
        assert_eq!(open(&key(0), &s).unwrap(), b"");
    }
    #[test] fn key_hex_round_trips() {
        let h = "00ff10".to_string() + &"ab".repeat(29);
        assert_eq!(Key::from_hex(&h).unwrap().to_hex(), h);
        for bad in ["", "ab", &"zz".repeat(32), &"+1".repeat(32), &"é".repeat(32)] { assert!(Key::from_hex(bad).is_none(), "{bad}"); }
        assert_eq!(unhex("abc"), None);
    }
    #[test] fn advertised_name_drops_androids_number() {
        assert_eq!(advertised_box("GamesRoom270 (IMD TV) (5)"), "GamesRoom270");
        assert_eq!(advertised_box("GamesRoom270 (IMD TV)"), "GamesRoom270");
        assert_eq!(advertised_box("Lounge (2) (IMD TV)"), "Lounge (2)");
        assert_eq!(advertised_box("Lounge ()"), "Lounge ()");
    }
    fn parts(r: &Request) -> (&str, &str, Vec<(&str, &str)>) { (r.path.method(), r.path.path(), r.headers.iter().map(|(k, v)| (*k, v.as_str())).collect()) }
    #[test] fn requests_are_1_5s() {
        assert_eq!(parts(&hello("Den PC & é*")), ("POST", "/imd-tv/sync/v1/hello", vec![("X-Name", "Den+PC+%26+%C3%A9*")]));
        assert_eq!(parts(&pair("Den PC\r\nX: y", " 123456 ")), ("POST", "/imd-tv/sync/v1/pair", vec![("X-Name", "Den PCX: y"), ("X-Code", "123456")]));
        assert_eq!(parts(&snapshot("abc", Some("12"), false)), ("GET", "/imd-tv/sync/v1/snapshot", vec![("X-Follower", "abc"), ("X-Hash", "12"), ("X-History", "1")]));
        assert_eq!(snapshot("abc", Some("12"), true).headers[1].1, "");
        assert_eq!(snapshot("abc", None, false).headers[1].1, "");
        let h = history("abc", &key(1), &[]).unwrap();
        assert_eq!(parts(&h), ("POST", "/imd-tv/sync/v1/history", vec![("X-Follower", "abc")]));
        assert_eq!(open(&key(1), &h.body).unwrap(), b"[]");
    }
    #[test] fn pair_answer() {
        let k = "ab".repeat(32);
        let p = read_pair(200, format!("f1 {k}").as_bytes()).unwrap();
        assert_eq!((p.follower_id.as_str(), p.key.to_hex()), ("f1", k.clone()));
        assert!(read_pair(403, format!("f1 {k}").as_bytes()).is_none());
        for bad in ["", "f1", "f1 zz", &format!("f1 {k} x"), &format!(" {k}"), &format!("f\r\n1 {k}"), &"a".repeat(10_000)] { assert!(read_pair(200, bad.as_bytes()).is_none(), "{bad}"); }
    }
    #[test] fn snapshot_answers() {
        let k = key(1);
        let sealed = seal(&k, SNAPSHOT.as_bytes()).unwrap();
        let SnapshotAnswer::New { snapshot, hash, at } = read_snapshot(&k, 200, Some("h1"), Some("99"), &sealed).unwrap() else { panic!() };
        assert_eq!((hash.as_deref(), at, snapshot.active, snapshot.backup.version), (Some("h1"), Some(99), Some(0), 1));
        assert_eq!(snapshot.logins, [Some(SLogin { username: "al".into(), password: "S3cret".into() }), None]);
        assert_eq!(snapshot.backup.settings["clock24h"], false);
        let d = format!("{snapshot:?}");
        assert!(!d.contains("S3cret") && !d.contains("\"al\""), "{d}");
        assert!(matches!(read_snapshot(&k, 304, None, Some("x"), b"").unwrap(), SnapshotAnswer::Unchanged { at: None }));
        assert!(matches!(read_snapshot(&k, 403, None, None, b"").unwrap(), SnapshotAnswer::Refused));
        assert!(matches!(read_snapshot(&k, 500, None, None, b"").unwrap(), SnapshotAnswer::Failed(500)));
        assert!(read_snapshot(&key(2), 200, None, None, &sealed).is_err());
        assert!(read_snapshot(&k, 200, None, None, b"short").is_err());
        // What it holds isn't quoted.
        let e = read_snapshot(&k, 200, None, None, &seal(&k, br#"{"logins":"S3cret"}"#).unwrap()).unwrap_err();
        assert!(!e.to_string().contains("S3cret"));
    }
    #[test] fn history_goes_both_ways() {
        let k = key(1);
        let mine = vec![SHistory { r#type: "XTREAM".into(), url: "http://h".into(), username: Some("al".into()), recents: vec![SRecent { channel: "3".into(), at: 7 }],
            progress: vec![BProgress { kind: "MOVIE".into(), remote_id: "m1".into(), episode: "".into(), position_ms: 1, duration_ms: 2, updated_at: 3, completed: false }] }];
        let sent = history("abc", &k, &mine).unwrap().body;
        assert_eq!(read_history(&k, 200, &sent).unwrap(), Some(mine.clone()));
        assert!(!format!("{mine:?}").contains("\"al\""));
        // A master from before 1.3.
        assert_eq!(read_history(&k, 404, b"").unwrap(), None);
        assert!(read_history(&key(2), 200, &sent).is_err());
        let none = SHistory { username: None, ..mine[0].clone() };
        assert!(serde_json::to_string(&none).unwrap().contains(r#""username":null"#));
    }
}
