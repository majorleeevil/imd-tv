//! Following a TV box: pairing, copying what it has and sending it what was watched here. Nothing else is ever sent.
use crate::{Error, Result, backup::restore::{Restored, history, merge_history, mirror}, db::Db, follow::{discover::{self, FoundBox}, protocol::{self, Key, MAX_MESSAGE, Request, SnapshotAnswer}}, http::{Http, Req}, now_ms, providers::Providers, settings::Settings, sync::{Stage, SyncOptions}};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::{Mutex, MutexGuard}, time::Duration};
use unicode_normalization::UnicodeNormalization;

const STATE: &str = "syncMaster";
/// How long a box that moved is looked for.
const LOOK: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, PartialEq)]
pub struct Following { pub name: String, pub host: String, pub port: u16, pub last_synced: Option<i64> }

/// The pairing as saved; `key` is encrypted.
#[derive(Serialize, Deserialize)]
struct Master {
    name: String, host: String, port: u16, follower_id: String, key: String,
    last_synced: Option<i64>, last_hash: Option<String>, history_at: i64,
    /// The box's history entries this computer already has (or had, and removed).
    seen: HashSet<String>,
}

/// One exchange at a time.
fn lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn load(db: &Db) -> Result<Option<Master>> { Ok(db.state(STATE)?.and_then(|s| serde_json::from_str(&s).ok())) }
fn store(db: &Db, m: &Master) -> Result<()> { db.set_state(STATE, Some(&serde_json::to_string(m)?)) }
/// The pairing and its key, for an exchange.
fn paired(db: &Db) -> Result<(Master, Key)> {
    let m = load(db)?.ok_or_else(|| Error::data("Not paired with a TV box"))?;
    let key = db.secrets.decrypt(&m.key).and_then(|k| Key::from_hex(&k)).ok_or_else(|| Error::data(format!("Pair with {} again", m.name)))?;
    Ok((m, key))
}
/// Saved only if it is still the pairing: it may have been forgotten or remade meanwhile.
fn keep(db: &Db, m: &Master) -> Result<()> { if load(db)?.is_some_and(|now| now.follower_id == m.follower_id) { store(db, m)?; } Ok(()) }

fn unreachable(name: &str) -> Error { Error::net(format!("{name} isn't reachable: is it on with IMD TV open?")) }
fn refused(name: &str) -> Error { Error::data(format!("{name} no longer allows this computer: pair with it again")) }
fn failed(name: &str, status: u16) -> Error { Error::data(format!("Sync failed ({name} answered {status})")) }

struct Answer { status: u16, hash: Option<String>, at: Option<String>, body: Vec<u8> }

fn ask(http: &Http, host: &str, port: u16, q: &Request, timeout: Option<Duration>) -> Result<Answer> {
    let host = if host.contains(':') { format!("[{host}]") } else { host.into() };
    let headers: Vec<(&str, &str)> = q.headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let post = (q.path.method() == "POST").then_some(("application/octet-stream", &q.body[..]));
    let a = http.send(&format!("http://{host}:{port}{}", q.path.path()), &Req { headers: &headers, post, timeout, no_redirects: true, ..Default::default() })?;
    let (status, hash, at) = (a.status(), a.header(protocol::X_HASH).map(String::from), a.header(protocol::X_AT).map(String::from));
    let body = if status == 200 { a.bytes(MAX_MESSAGE as u64)? } else { Vec::new() };
    Ok(Answer { status, hash, at, body })
}
/// For the two pairing questions, which a box answers at once.
const QUICK: Option<Duration> = Some(Duration::from_secs(10));

/// Asks a box to show a pairing code.
pub fn hello(http: &Http, my_name: &str, b: &FoundBox) -> Result<()> {
    let a = ask(http, &b.host, b.port, &protocol::hello(my_name), QUICK).map_err(|_| unreachable(&b.name))?;
    if a.status == 200 { Ok(()) } else { Err(failed(&b.name, a.status)) }
}

/// Sends the code typed in; on success `b` is the box this computer follows. Nothing is copied until [`pull`].
pub fn pair(db: &Db, http: &Http, my_name: &str, b: &FoundBox, code: &str) -> Result<()> {
    // This name goes in a header as it is, which only takes ASCII: accents come off.
    let plain: String = my_name.nfd().filter(char::is_ascii).collect();
    let a = ask(http, &b.host, b.port, &protocol::pair(&plain, code), QUICK).map_err(|_| unreachable(&b.name))?;
    let Some(p) = protocol::read_pair(a.status, &a.body) else { return Err(if a.status == 403 { Error::data("That code wasn't accepted") } else { failed(&b.name, a.status) }) };
    store(db, &Master { name: b.name.clone(), host: b.host.clone(), port: b.port, follower_id: p.follower_id, key: db.secrets.encrypt(&p.key.to_hex())?, last_synced: None, last_hash: None, history_at: 0, seen: Default::default() })
}

/// Copies what the box has, then shares watch history. None: nothing had changed there. `force`: copy even so.
pub fn pull(providers: &Providers, now: &Settings, o: &SyncOptions, force: bool, on: &mut dyn FnMut(&str, Stage)) -> Result<Option<Restored>> {
    pull_with(providers, now, o, force, on, |name| discover::find(name, LOOK))
}

fn pull_with(providers: &Providers, now: &Settings, o: &SyncOptions, force: bool, on: &mut dyn FnMut(&str, Stage), find: impl FnOnce(&str) -> Option<FoundBox>) -> Result<Option<Restored>> {
    let _one = lock();
    let db = &providers.db;
    let (mut m, key) = paired(db)?;
    let q = protocol::snapshot(&m.follower_id, m.last_hash.as_deref(), force);
    let a = match ask(&providers.http, &m.host, m.port, &q, None) {
        Ok(a) => a,
        // The box's address or port changed (DHCP, its app restarted): find it again by name.
        Err(_) => {
            let b = find(&m.name).ok_or_else(|| unreachable(&m.name))?;
            (m.host, m.port) = (b.host, b.port);
            ask(&providers.http, &m.host, m.port, &q, None).map_err(|_| unreachable(&m.name))?
        }
    };
    let copied = match protocol::read_snapshot(&key, a.status, a.hash.as_deref(), a.at.as_deref(), &a.body)? {
        SnapshotAnswer::Unchanged { .. } => None,
        SnapshotAnswer::New { snapshot, hash, .. } => {
            let r = mirror(db, providers, &snapshot, now, o, on)?;
            // Not all of it came: asked for again next time, whether or not the box changes.
            m.last_hash = hash.filter(|_| r.failed.is_empty());
            Some(r)
        }
        SnapshotAnswer::Refused => return Err(refused(&m.name)),
        SnapshotAnswer::Failed(s) => return Err(failed(&m.name, s)),
    };
    // After the copy: a new playlist's titles are here now. What isn't sent goes next time.
    if let Err(e) = share(db, &providers.http, &mut m, &key) { log::info!("Watch history not shared: {e}"); }
    m.last_synced = Some(now_ms());
    keep(db, &m)?;
    Ok(copied)
}

/// Sends what was watched here since the last time and takes in the box's.
fn share(db: &Db, http: &Http, m: &mut Master, key: &Key) -> Result<()> {
    let started = now_ms();
    let q = protocol::history(&m.follower_id, key, &history(db, m.history_at)?)?;
    let a = ask(http, &m.host, m.port, &q, None).map_err(|_| unreachable(&m.name))?;
    match protocol::read_history(key, a.status, &a.body)? {
        Some(theirs) => { m.seen = merge_history(db, &theirs, &m.seen)?; m.history_at = started; Ok(()) }
        None if a.status == 403 => Err(refused(&m.name)),
        // A box from before 1.3 doesn't take it.
        None if a.status == 404 => Ok(()),
        None => Err(failed(&m.name, a.status)),
    }
}

/// For when the app is closed: the box has what was watched here when someone carries on there.
pub fn send_history(db: &Db, http: &Http) -> Result<()> {
    let _one = lock();
    let (mut m, key) = paired(db)?;
    share(db, http, &mut m, &key)?;
    keep(db, &m)
}

/// Stops following: the pairing and its key go, what was copied stays.
pub fn forget(db: &Db) -> Result<()> { db.set_state(STATE, None) }

pub fn follow_state(db: &Db) -> Result<Option<Following>> { Ok(load(db)?.map(|m| Following { name: m.name, host: m.host, port: m.port, last_synced: m.last_synced })) }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{backup::restore::tests::env, follow::protocol::{self, Key, SyncPath}, http::testing::{Answer, Server}};
    use serde_json::json;
    use std::sync::{Arc, Mutex, atomic::{AtomicU16, Ordering}};

    const CODE: &str = "123456";
    fn key() -> Key { Key::from_hex(&"5a".repeat(32)).unwrap() }

    /// A TV box, written from the protocol: `status` is what a snapshot request gets, `theme` what it would copy.
    struct Master { server: Server, heads: Arc<Mutex<Vec<String>>>, status: Arc<AtomicU16>, theme: Arc<Mutex<&'static str>> }
    fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> { head.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim()) }
    fn master() -> Master {
        let (heads, status, theme) = (Arc::new(Mutex::new(vec![])), Arc::new(AtomicU16::new(200)), Arc::new(Mutex::new("TELETEXT")));
        let (log, st, th) = (heads.clone(), status.clone(), theme.clone());
        let server = Server::new(move |path, all| {
            let head = all.split("\r\n\r\n").next().unwrap();
            log.lock().unwrap().push(head.to_string());
            let playlist = json!({"name": "Main", "type": "XTREAM", "url": "http://h", "userAgent": null, "streamFormat": "TS", "nameStrip": "", "epgSources": [], "categories": [], "groups": [], "favourites": []});
            match path {
                "/imd-tv/sync/v1/hello" => Answer::from(""),
                "/imd-tv/sync/v1/pair" if header(head, "X-Code") == Some(CODE) => Answer::from(format!("follower1 {}", key().to_hex())),
                "/imd-tv/sync/v1/snapshot" if st.load(Ordering::SeqCst) == 200 && header(head, "X-Follower") == Some("follower1") => {
                    let theme = *th.lock().unwrap();
                    let at = vec![("X-Hash".into(), theme.into()), ("X-At".into(), "1".into())];
                    if header(head, "X-Hash") == Some(theme) { return Answer { headers: at, ..Answer::status(304) }; }
                    let s = json!({"backup": {"version": 1, "playlists": [playlist], "settings": {"theme": theme, "capitaliseNames": true, "bufferSeconds": 9}}, "logins": [{"username": "alice-user", "password": "s3cret-pw"}], "active": 0});
                    Answer { headers: at, ..Answer::from(protocol::seal(&key(), s.to_string().as_bytes()).unwrap()) }
                }
                "/imd-tv/sync/v1/snapshot" => Answer::status(st.load(Ordering::SeqCst)),
                "/imd-tv/sync/v1/history" if st.load(Ordering::SeqCst) == 200 => Answer::from(protocol::seal(&key(), b"[]").unwrap()),
                _ => Answer::status(403),
            }
        });
        Master { server, heads, status, theme }
    }
    impl Master {
        fn found(&self) -> FoundBox { let (host, port) = self.server.base.strip_prefix("http://").unwrap().split_once(':').unwrap(); FoundBox { name: "Living Room".into(), host: host.into(), port: port.parse().unwrap() } }
    }
    fn get(r: &Providers, force: bool) -> Result<Option<Restored>> { pull_with(r, &Settings::default(), &Default::default(), force, &mut |_, _| (), |_| None) }
    fn paired(m: &Master) -> (crate::db::tempfile_dir::Dir, Providers) {
        let (d, r) = env();
        hello(&r.http, "Den PC é", &m.found()).unwrap();
        pair(&r.db, &r.http, "Den PC é", &m.found(), CODE).unwrap();
        (d, r)
    }

    #[test] fn copying_once_copies_the_playlist_login_and_settings_then_forgets() {
        let m = master();
        let (_d, r) = paired(&m);
        let got = get(&r, true).unwrap().unwrap();
        let p = r.db.providers().unwrap().remove(0);
        assert_eq!((p.name.as_str(), p.username.as_deref(), p.password.as_deref()), ("Main", Some("alice-user"), Some("s3cret-pw")));
        assert_eq!((got.settings.other["theme"].as_str(), got.settings.capitalise_names, got.settings.buffer_seconds), (Some("TELETEXT"), true, 0));
        forget(&r.db).unwrap();
        assert_eq!(follow_state(&r.db).unwrap(), None);
        assert_eq!(r.db.providers().unwrap().len(), 1);
        assert!(get(&r, true).is_err());
    }
    #[test] fn staying_in_sync_keeps_the_pairing_and_pulls_again() {
        let m = master();
        let (_d, r) = paired(&m);
        assert!(get(&r, false).unwrap().is_some());
        let s = follow_state(&r.db).unwrap().unwrap();
        assert_eq!((s.name.as_str(), s.last_synced.is_some()), ("Living Room", true));
        assert!(get(&r, false).unwrap().is_none());
        *m.theme.lock().unwrap() = "GAMESTATION";
        assert_eq!(get(&r, false).unwrap().unwrap().settings.other["theme"], "GAMESTATION");
        assert!(get(&r, true).unwrap().is_some()); // forced: though unchanged
        assert!(!r.db.state("syncMaster").unwrap().unwrap().contains(&key().to_hex()));
    }
    #[test] fn a_wrong_code_does_not_pair() {
        let m = master();
        let (_d, r) = env();
        let e = pair(&r.db, &r.http, "PC", &m.found(), "000000").unwrap_err();
        assert!(e.to_string().contains("code"), "{e}");
        assert_eq!(follow_state(&r.db).unwrap(), None);
        assert!(r.db.providers().unwrap().is_empty());
    }
    #[test] fn a_box_that_dropped_this_computer_says_so() {
        let m = master();
        let (_d, r) = paired(&m);
        get(&r, true).unwrap();
        m.status.store(403, Ordering::SeqCst);
        for e in [get(&r, true).unwrap_err(), send_history(&r.db, &r.http).unwrap_err()] { assert_eq!(e.to_string(), "Living Room no longer allows this computer: pair with it again"); }
        m.status.store(500, Ordering::SeqCst);
        assert_eq!(get(&r, true).unwrap_err().to_string(), "Sync failed (Living Room answered 500)");
    }
    #[test] fn a_box_that_moved_is_found_again_by_name_and_one_that_is_off_is_named() {
        let m = master();
        let (_d, r) = paired(&m);
        let new = master();
        let saved = r.db.state("syncMaster").unwrap().unwrap().replace(&format!("\"port\":{}", m.found().port), "\"port\":1");
        r.db.set_state("syncMaster", Some(&saved)).unwrap();
        assert_eq!(get(&r, true).unwrap_err().to_string(), "Living Room isn't reachable: is it on with IMD TV open?");
        let got = pull_with(&r, &Settings::default(), &Default::default(), true, &mut |_, _| (), |name| { assert_eq!(name, "Living Room"); Some(new.found()) });
        assert!(got.unwrap().is_some());
        assert_eq!(follow_state(&r.db).unwrap().unwrap().port, new.found().port);
    }
    #[test] fn a_redirect_is_not_followed() {
        let elsewhere = Server::new(|_, _| "".into());
        let to = elsewhere.base.clone();
        let s = Server::new(move |_, _| Answer { headers: vec![("Location".into(), to.clone())], ..Answer::status(302) });
        let (host, port) = s.base.strip_prefix("http://").unwrap().split_once(':').unwrap();
        assert!(hello(&Http::new(), "PC", &FoundBox { name: "B".into(), host: host.into(), port: port.parse().unwrap() }).is_err());
        assert!(elsewhere.seen.lock().unwrap().is_empty());
    }
    /// The whole of what a box is ever sent.
    #[test] fn only_hello_pair_snapshot_and_history_are_sent_and_history_holds_only_what_was_watched() {
        let m = master();
        let (_d, r) = paired(&m);
        get(&r, false).unwrap();
        crate::sync::tests::exec(&r.db, "INSERT INTO progress(providerId, kind, itemId, positionMs, durationMs, updatedAt, completed, episode) SELECT providerId, 'MOVIE', id, 5, 9, 4000000000000, 0, '' FROM movie;
            INSERT INTO recent_channel SELECT providerId, id, 4000000000000 FROM channel WHERE remoteId = '1';
            UPDATE channel SET customName = 'MINE', hidden = 1 WHERE remoteId = '2'");
        assert!(get(&r, false).unwrap().is_none()); // unchanged
        send_history(&r.db, &r.http).unwrap();
        m.status.store(403, Ordering::SeqCst);
        assert!(get(&r, false).is_err());

        let allowed = [SyncPath::Hello, SyncPath::Pair, SyncPath::Snapshot, SyncPath::History];
        let heads = m.heads.lock().unwrap();
        for h in heads.iter() {
            let line = h.lines().next().unwrap();
            assert!(allowed.iter().any(|p| line == format!("{} {} HTTP/1.1", p.method(), p.path())), "{line}");
        }
        let paths: Vec<_> = m.server.seen.lock().unwrap().iter().map(|p| p.rsplit('/').next().unwrap().to_string()).collect();
        assert_eq!(paths, ["hello", "pair", "snapshot", "history", "snapshot", "history", "history", "snapshot"]);
        let bodies = m.server.bodies.lock().unwrap();
        let mut sent = 0;
        for (path, body) in paths.iter().zip(bodies.iter()) {
            if path != "history" { assert!(body.is_empty(), "{path}"); continue; }
            let v: serde_json::Value = serde_json::from_slice(&protocol::open(&key(), body).unwrap()).unwrap();
            for h in v.as_array().unwrap() {
                sent += 1;
                let names = |v: &serde_json::Value| { let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect(); k.sort(); k };
                assert_eq!(names(h), ["progress", "recents", "type", "url", "username"]);
                for p in h["progress"].as_array().unwrap() { assert_eq!(names(p), ["completed", "durationMs", "episode", "kind", "positionMs", "remoteId", "updatedAt"]); }
                for p in h["recents"].as_array().unwrap() { assert_eq!(names(p), ["at", "channel"]); }
                assert!(!v.to_string().contains("MINE") && !v.to_string().contains("s3cret-pw"));
            }
        }
        assert!(sent > 0);
    }
}
