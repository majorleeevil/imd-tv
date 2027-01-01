//! Being followed: TV boxes, iPhones and iPads on the home network copy what this computer has, as from a 1.5 master.
use super::protocol::*;
use crate::{Error, Result, backup::restore::{history, merge_history}, db::Db, now_ms};
use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, io::{BufRead, BufReader, Read, Write}, net::{IpAddr, Ipv4Addr, TcpListener, TcpStream}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};

const STATE: &str = "syncFollowers";
/// Usually free, so that a firewall can be told about it. Followers are told whichever it is.
const PORT: u16 = 41780;
const MAX_HEAD: u64 = 8192;
const MAX_HISTORY: usize = 8 << 20;
const TRIES: u8 = 5;
/// How long a code stands.
pub const CODE_FOR: Duration = Duration::from_secs(120);

#[derive(Default, Serialize, Deserialize)]
struct Saved { on: bool, followers: Vec<Follower> }
/// `key` is encrypted.
#[derive(Clone, Serialize, Deserialize)]
pub struct Follower { pub id: String, pub name: String, key: String, pub last_synced: Option<i64> }

fn load(db: &Db) -> Result<Saved> { Ok(db.state(STATE)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()) }
fn edit(db: &Db, f: impl FnOnce(&mut Saved)) -> Result<()> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = load(db)?;
    f(&mut s);
    db.set_state(STATE, Some(&serde_json::to_string(&s)?))
}
/// None while this computer isn't a master.
pub fn followers(db: &Db) -> Result<Option<Vec<Follower>>> { let s = load(db)?; Ok(s.on.then_some(s.followers)) }
/// Switched off, every pairing is forgotten, as in 1.5.
pub fn switch(db: &Db, on: bool) -> Result<()> { edit(db, |s| *s = Saved { on, followers: vec![] }) }
pub fn remove(db: &Db, id: &str) -> Result<()> { edit(db, |s| s.followers.retain(|f| f.id != id)) }

/// What the app is told, from the server's threads.
pub enum Event {
    /// A box wants to follow: its name and the code to type there.
    Asked { name: String, code: String },
    /// The code was typed, or wrongly too often.
    Answered { paired: bool },
    /// A follower copied; `watched`: what was watched there is here now.
    Synced { watched: bool },
}
type Tell = Box<dyn Fn(Event) + Send + Sync>;
struct Pairing { name: String, code: String, tries: u8, until: Instant }
/// `copy` makes [`crate::backup::export::snapshot`].
struct Shared { db: Arc<Db>, copy: Box<dyn Fn(bool) -> Result<Snapshot> + Send + Sync>, tell: Tell, pairing: Mutex<Option<Pairing>>, over: AtomicBool }

/// Serves until dropped.
pub struct Master { shared: Arc<Shared>, pub port: u16, daemon: Option<ServiceDaemon> }

impl Master {
    /// `name`: what followers see it as; none = not advertised.
    pub fn start(db: Arc<Db>, copy: impl Fn(bool) -> Result<Snapshot> + Send + Sync + 'static, name: Option<&str>, tell: impl Fn(Event) + Send + Sync + 'static) -> Result<Master> {
        let mut m = Self::serve(TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT)).or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)))?, db, copy, tell)?;
        // Not advertised, a paired follower still reaches it at the address it knows.
        m.daemon = name.and_then(|n| advertise(n, m.port).inspect_err(|e| log::warn!("Not advertised: {e}")).ok());
        Ok(m)
    }
    fn serve(l: TcpListener, db: Arc<Db>, copy: impl Fn(bool) -> Result<Snapshot> + Send + Sync + 'static, tell: impl Fn(Event) + Send + Sync + 'static) -> Result<Master> {
        let port = l.local_addr()?.port();
        let shared = Arc::new(Shared { db, copy: Box::new(copy), tell: Box::new(tell), pairing: Mutex::new(None), over: AtomicBool::new(false) });
        let s = shared.clone();
        std::thread::spawn(move || for c in l.incoming() {
            if s.over.load(Ordering::Relaxed) { return; }
            let (Ok(c), s) = (c, s.clone()) else { std::thread::sleep(Duration::from_millis(100)); continue };
            // Listening everywhere follows a changed address; only the home network is answered.
            if !c.peer_addr().is_ok_and(|a| near(a.ip())) { continue; }
            std::thread::spawn(move || if let Err(e) = answer(&s, c) { log::info!("A follower's request failed: {e}"); });
        });
        Ok(Master { shared, port, daemon: None })
    }
    /// The code on screen no longer counts.
    pub fn refuse(&self) { *lock(&self.shared.pairing) = None; }
}
impl Drop for Master {
    fn drop(&mut self) {
        self.shared.over.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, self.port).into(), Duration::from_secs(1)); // wakes it to end
        // Its goodbye goes out before the thread ends.
        if let Some(d) = &self.daemon && let Ok(done) = d.shutdown() { let _ = done.recv_timeout(Duration::from_secs(1)); }
    }
}
fn near(a: IpAddr) -> bool { matches!(a, IpAddr::V4(a) if a.is_private() || a.is_loopback() || a.is_link_local()) }
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
fn random<const N: usize>() -> [u8; N] { let mut b = [0; N]; getrandom::fill(&mut b).expect("the system gives random numbers"); b }

fn advertise(name: &str, port: u16) -> std::result::Result<ServiceDaemon, mdns_sd::Error> {
    let d = ServiceDaemon::new()?;
    // Its own host name: the computer's is its own service's to announce.
    let host = format!("imd-tv-{}.local.", hex(&random::<4>()));
    let mut info = ServiceInfo::new(&format!("{SERVICE}.local."), &format!("{name}{SERVICE_SUFFIX}"), &host, "", port, None::<HashMap<String, String>>)?.enable_addr_auto();
    info.set_interfaces(vec![IfKind::IPv4]);
    d.register(info)?;
    Ok(d)
}

/// Printable, one line, short: it is shown.
fn clean(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control()).collect::<String>().trim().chars().take(40).collect();
    if n.is_empty() { "A Box".into() } else { n }
}

fn answer(s: &Shared, c: TcpStream) -> Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(5)))?;
    c.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut inp = BufReader::new(c.try_clone()?);
    let mut lines = vec![];
    { let mut head = (&mut inp).take(MAX_HEAD); loop { let mut l = vec![]; if head.read_until(b'\n', &mut l)? == 0 || l == b"\r\n" { break; } lines.push(String::from_utf8_lossy(&l).trim_end().to_string()); } }
    let mut out = c;
    let mut reply = |code: &str, body: &[u8], extra: &str| -> Result<()> {
        out.write_all(format!("HTTP/1.1 {code}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n{extra}\r\n", body.len()).as_bytes())?;
        out.write_all(body)?;
        Ok(out.flush()?)
    };
    let mut first = lines.first().map_or("", String::as_str).split(' ');
    let (method, path, version) = (first.next().unwrap_or(""), first.next().unwrap_or(""), first.next().unwrap_or(""));
    let Some(path) = [SyncPath::Hello, SyncPath::Pair, SyncPath::Snapshot, SyncPath::History].into_iter().find(|p| p.method() == method && p.path() == path).filter(|_| version.starts_with("HTTP/1.")) else { return reply("404 Not Found", b"", "") };
    let header = |n: &str| lines[1..].iter().filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case(n)).map(|(_, v)| v.trim());
    let db = &s.db;
    let follower = || -> Result<Option<(Follower, Key)>> {
        let Some(f) = followers(db)?.unwrap_or_default().into_iter().find(|f| Some(f.id.as_str()) == header(X_FOLLOWER)) else { return Ok(None) };
        Ok(db.secrets.decrypt(&f.key).and_then(|k| Key::from_hex(&k)).map(|k| (f, k)))
    };
    match path {
        SyncPath::Hello => {
            let name = clean(&percent_encoding::percent_decode_str(&header(X_NAME).unwrap_or("").replace('+', " ")).decode_utf8_lossy());
            let code = format!("{:06}", u32::from_le_bytes(random()) % 1_000_000);
            *lock(&s.pairing) = Some(Pairing { name: name.clone(), code: code.clone(), tries: 0, until: Instant::now() + CODE_FOR });
            (s.tell)(Event::Asked { name, code });
            reply("200 OK", b"", "")
        }
        SyncPath::Pair => {
            let name = {
                let mut p = lock(&s.pairing);
                let good = p.as_mut().filter(|p| p.until > Instant::now()).is_some_and(|p| { p.tries += 1; header(X_CODE) == Some(p.code.as_str()) });
                let spent = p.as_ref().is_some_and(|p| p.tries >= TRIES);
                if good || spent { p.take().map(|p| p.name).filter(|_| good).ok_or(true) } else { Err(false) }
            };
            match name {
                Ok(name) => {
                    let (id, key) = (hex(&random::<12>()), hex(&random::<32>()));
                    let f = Follower { id: id.clone(), name, key: db.secrets.encrypt(&key)?, last_synced: None };
                    edit(db, |s| if s.on { s.followers.push(f) })?;
                    reply("200 OK", format!("{id} {key}").as_bytes(), "")?;
                    (s.tell)(Event::Answered { paired: true });
                    Ok(())
                }
                Err(spent) => { if spent { (s.tell)(Event::Answered { paired: false }); } reply("403 Forbidden", b"", "") }
            }
        }
        SyncPath::Snapshot => {
            let Some((f, key)) = follower()? else { return reply("403 Forbidden", b"", "") };
            let at = format!("{X_AT}: {}\r\n", now_ms());
            let json = serde_json::to_vec(&(s.copy)(header(X_HISTORY).is_none())?)?;
            let hash = hex(&Sha256::digest(&json));
            if header(X_HASH) == Some(hash.as_str()) { reply("304 Not Modified", b"", &at)?; }
            else { reply("200 OK", &seal(&key, &json)?, &format!("Content-Type: application/octet-stream\r\n{X_HASH}: {hash}\r\n{at}"))?; }
            edit(db, |s| for o in &mut s.followers { if o.id == f.id { o.last_synced = Some(now_ms()); } })?;
            (s.tell)(Event::Synced { watched: false });
            Ok(())
        }
        SyncPath::History => {
            let Some((_, key)) = follower()? else { return reply("403 Forbidden", b"", "") };
            let Some(size) = header("content-length").and_then(|n| n.parse::<usize>().ok()).filter(|n| (28..=MAX_HISTORY).contains(n)) else { return reply("400 Bad Request", b"", "") };
            let mut sealed = vec![0; size];
            inp.read_exact(&mut sealed)?;
            let Ok(theirs) = open(&key, &sealed) else { return reply("403 Forbidden", b"", "") };
            let theirs: Vec<SHistory> = serde_json::from_slice(&theirs).map_err(Error::from)?;
            merge_history(db, &theirs, &Default::default())?;
            reply("200 OK", &seal(&key, &serde_json::to_vec(&history(db, 0)?)?)?, "Content-Type: application/octet-stream\r\n")?;
            if !theirs.is_empty() { (s.tell)(Event::Synced { watched: true }); }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{backup::{export, file::Backup, restore::{self, tests::{env, full}}}, follow::{client, discover::FoundBox}, http::Http, providers::Providers, secrets::Login, settings::Settings};
    use std::sync::mpsc;

    fn master() -> (impl Drop, Arc<Providers>, Master, mpsc::Receiver<Event>) {
        let (d, r) = env();
        let r = Arc::new(r);
        let mut p = full();
        for (k, v) in serde_json::json!({"channelNumbers": [{"channel": "1", "number": 40}], "lockedChannels": ["2"], "hiddenChannels": ["2"], "movedChannels": [{"channel": "3", "category": "5"}], "channelOrder": [{"category": "5", "channels": ["2", "1"]}],
            "channelEdits": [{"channel": "1", "name": "One", "offsetMinutes": 60, "logo": "http://l/1.png"}], "merges": [{"member": "2", "head": "1"}], "catchUpOffsetMinutes": 30, "mergeOn": false,
            "guideLinks": [{"channel": "1", "source": "own:0", "xmltvId": "bbc"}, {"channel": "3", "source": "", "xmltvId": ""}]}).as_object().unwrap() { p[k] = v.clone(); }
        let b = Backup::parse(serde_json::json!({"version": 1, "playlists": [p], "settings": {"theme": "TELETEXT", "epgDaysToKeep": 3, "recordDir": "/mine", "future": [1]}}).to_string().as_bytes()).unwrap();
        let got = restore::restore(&r.db, &r, &b, &Settings::default(), &[(0, Login::new("alice-user", "s3cret-pw"))].into(), &Default::default(), &mut |_, _| ()).unwrap();
        switch(&r.db, true).unwrap();
        let (tell, told) = mpsc::channel();
        let m = Master::serve(TcpListener::bind("127.0.0.1:0").unwrap(), r.db.clone(), { let r = r.clone(); move |p| export::snapshot(&r, &got.settings, p) }, move |e| { let _ = tell.send(e); }).unwrap();
        (d, r, m, told)
    }

    #[test] fn a_follower_gets_everything_and_history_goes_both_ways() {
        let (_d, r, m, told) = master();
        let (_e, mine) = env();
        let (http, b) = (Http::new(), FoundBox { name: "Desk".into(), host: "127.0.0.1".into(), port: m.port });
        client::hello(&http, "Lounge é", &b).unwrap();
        let Ok(Event::Asked { name, code }) = told.recv() else { panic!() };
        assert_eq!((name.as_str(), code.len()), ("Lounge é", 6));
        assert!(client::pair(&mine.db, &http, "Lounge", &b, "nope").is_err());
        client::pair(&mine.db, &http, "Lounge", &b, &code).unwrap();
        assert!(client::pair(&mine.db, &http, "Lounge", &b, &code).is_err(), "a code works once");
        let got = client::pull(&mine, &Settings::default(), &Default::default(), false, &mut |_, _| ()).unwrap().unwrap();
        assert!(got.failed.is_empty() && got.skipped == 0);
        // What it has now is what this has; folders of this computer weren't sent.
        assert_eq!((got.settings.word("theme"), got.settings.epg_days_to_keep, got.settings.word("recordDir")), ("TELETEXT", 3, ""));
        let (a, z) = (export::snapshot(&r, &Settings::default(), true).unwrap(), export::snapshot(&mine, &Settings::default(), true).unwrap());
        assert_eq!(a, z);
        let p = &a.backup.playlists[0];
        assert_eq!((p.channel_numbers.len(), p.locked_channels.len(), p.hidden_channels.len(), p.moved_channels.len(), p.channel_order.len(), p.channel_edits.len(), p.merges.len(), p.guide_links.len(), p.catch_up_offset_minutes, p.merge_on), (1, 1, 1, 1, 1, 1, 1, 2, 30, false));
        if let Ok(f) = std::env::var("DUMP") { std::fs::write(f, serde_json::to_vec_pretty(&a).unwrap()).unwrap(); }
        assert_eq!((a.backup.playlists[0].groups[0].channels.len(), a.backup.playlists[0].progress.len(), a.backup.playlists[0].epg_sources[0].url.as_deref()), (2, 3, None));
        assert!(client::pull(&mine, &Settings::default(), &Default::default(), false, &mut |_, _| ()).unwrap().is_none(), "nothing changed");
        let f = followers(&r.db).unwrap().unwrap();
        assert!(f.len() == 1 && f[0].last_synced.is_some());
        remove(&r.db, &f[0].id).unwrap();
        assert!(client::pull(&mine, &Settings::default(), &Default::default(), false, &mut |_, _| ()).unwrap_err().to_string().contains("no longer allows"));
    }
    #[test] fn five_wrong_codes_end_it() {
        let (_d, r, m, told) = master();
        let (http, b) = (Http::new(), FoundBox { name: "Desk".into(), host: "127.0.0.1".into(), port: m.port });
        client::hello(&http, "x", &b).unwrap();
        let Ok(Event::Asked { code, .. }) = told.recv() else { panic!() };
        for _ in 0..5 { assert!(client::pair(&r.db, &http, "x", &b, "1").is_err()); }
        assert!(client::pair(&r.db, &http, "x", &b, &code).is_err());
        assert!(matches!(told.recv(), Ok(Event::Answered { paired: false })));
        assert!(followers(&r.db).unwrap().unwrap().is_empty());
    }
    #[test] fn only_the_home_network_is_answered() {
        for (a, yes) in [("192.168.1.4", true), ("10.0.0.1", true), ("127.0.0.1", true), ("8.8.8.8", false), ("2001:db8::1", false)] { assert_eq!(near(a.parse().unwrap()), yes, "{a}"); }
    }
    /// Announces itself on the real network for a moment: only by hand.
    #[test] #[ignore] fn it_is_found_by_name() {
        let name = format!("Test {}", hex(&random::<4>()));
        let d = advertise(&name, 5).unwrap();
        let b = crate::follow::discover::find(&name, Duration::from_secs(8)).unwrap();
        println!("{b:?}");
        assert!(b.port == 5 && near(b.host.parse().unwrap()));
        let _ = d.shutdown().unwrap().recv_timeout(Duration::from_secs(1));
    }
}
