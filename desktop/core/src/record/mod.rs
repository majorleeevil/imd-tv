//! Recordings: what waits, runs and was made; whether one may start (many logins allow one stream); and the making of it.
pub mod capture;
pub mod hls;
pub mod names;
pub mod rules;
mod server;

use crate::{Error, Result, db::{Db, all, marks, one, rows::*}, http::Http, merge, model::named, now_ms, source::stream_headers::StreamRequest};
use capture::{Clock, End, Job, Real, Shared, Writer};
use rusqlite::params;
use std::{collections::{HashMap, HashSet}, io::Write, path::{Path, PathBuf}, sync::{Arc, Condvar, Mutex, MutexGuard, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}}, time::Duration};

named!(Status { Scheduled = "SCHEDULED", Recording = "RECORDING", Done = "DONE", Stopped = "STOPPED", Failed = "FAILED", Skipped = "SKIPPED", Missed = "MISSED" });

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

const MIN: i64 = 60_000;
const NO_GUIDE: i64 = 240 * MIN;
const LIMIT_WAIT: Duration = Duration::from_secs(3);
const RELEASE_WAIT: Duration = Duration::from_secs(5);
/// A recording that ran a disk full once left the guide unable to update.
const KEPT_FREE: u64 = 500 << 20;
const REFUSED_WAITS: [i64; 5] = [1_000, 3_000, 6_000, 10_000, 15_000];
const CLOSED: &str = "Stopped — app was closed";
const LOST: &str = "Stopped — stream lost";
const GONE: &str = "Channel no longer in the playlist";
/// Start Early and End Late, in minutes.
pub const EARLY: [i64; 5] = [0, 1, 2, 5, 10];
pub const LATE: [i64; 6] = [0, 2, 5, 10, 15, 30];

/// Can one more stream start? `limit`: the login's (none = unknown: just try); `can_free`: how many of those in use the user could give
/// up (the player).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gate { Go, /** Only by stopping the player. */ Ask, NoFree }
pub fn gate(limit: Option<i64>, in_use: i64, can_free: i64) -> Gate { match limit { Some(l) if in_use >= l => if in_use - can_free < l { Gate::Ask } else { Gate::NoFree }, _ => Gate::Go } }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Programme { pub title: String, pub desc: Option<String>, pub episode_num: Option<String>, pub start: i64, pub stop: i64 }
/// A channel as the lists show it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel { pub id: i64, pub provider_id: i64, pub name: String, pub logo: Option<String> }
/// The user's choices.
#[derive(Clone, Debug, Default)]
pub struct Choices { pub on: bool, pub folder: PathBuf, pub early: i64, pub late: i64, pub one_download: bool }

/// Questions and notices for the user.
#[derive(Clone, Debug, PartialEq)]
pub enum Prompt {
    /// A scheduled recording needs the connection the player holds. No answer by `deadline` = record.
    StartsSoon { id: i64, title: String, channel: String, deadline: i64 },
    /// Watching needs the connection these recordings hold.
    StopToWatch { title: String, ids: Vec<i64> },
    /// Record Now needs the connection the player holds.
    StopsWatching { channel: String, row: Box<RecordingRow> },
    /// A catch-up download stopped part-way.
    Resume { id: i64, title: String },
    Scheduled { title: String, start: i64, over: bool },
    /// `leave`: watching was stopped for a recording.
    Notice { text: String, leave: bool },
}
fn notice(text: impl Into<String>) -> Prompt { Prompt::Notice { text: text.into(), leave: false } }

/// What the app does for recordings.
pub trait Host: Send + Sync + 'static {
    fn settings(&self) -> Choices;
    /// Asks the provider for the login's stream limit; none = it has none, or didn't say.
    fn limit(&self, provider: i64) -> Option<i64>;
    /// Whose stream the player holds.
    fn watching(&self) -> Option<i64>;
    /// How many of `provider`'s streams it holds: more than one in Multi-Watch.
    fn watched(&self, provider: i64) -> i64 { (self.watching() == Some(provider)) as i64 }
    fn stop_player(&self);
    fn prompt(&self, p: Prompt);
    fn channel(&self, id: i64) -> Option<Channel>;
    fn open(&self, provider: i64, link: &str) -> Result<StreamRequest>;
    /// Links to a programme that has been on, best first.
    fn catch_up(&self, channel: i64, start: i64, stop: i64) -> Result<Vec<StreamRequest>>;
    fn programmes(&self, channel: i64, from: i64, to: i64) -> Result<Vec<Programme>>;
    /// The guide's coming programmes with all of the rule's words in the title, where it looks.
    fn airings(&self, rule: &RecordRuleRow) -> Result<Vec<rules::Hit>>;
    fn now(&self) -> i64 { now_ms() }
    /// Tests only count what would run.
    fn runs(&self) -> bool { true }
}

struct Live { row: RecordingRow, stop: Arc<AtomicBool> }
pub struct Recordings<H: Host> {
    pub host: H,
    pub db: Arc<Db>,
    http: Arc<Http>,
    shared: Shared,
    running: Mutex<HashMap<i64, Live>>,
    ended: Condvar,
    warned: Mutex<HashSet<i64>>,
    /// "Keep Recording" was picked: more plays are refused with a notice, not asked about, until recordings end.
    declined: AtomicBool,
    downloads: Mutex<()>,
    ruling: Mutex<()>,
    server: server::Servers,
    /// Grows with every change.
    version: AtomicU64,
    closing: AtomicBool,
}

/// Saved from the past: the programme had ended when the saving started. Downloads too.
pub fn from_past(r: &RecordingRow) -> bool { r.actual_start.is_some_and(|t| r.scheduled_end <= t) }
/// Not half a film: its index is mostly at the end of the file.
pub fn playable(r: &RecordingRow) -> bool { r.location.is_some() && (r.status == Status::Done || r.status == Status::Stopped && r.vod_url.is_none()) }
fn waits(r: &RecordingRow) -> bool { matches!(r.status, Status::Scheduled | Status::Recording) }

pub fn free_bytes(folder: &Path) -> Option<u64> { folder.ancestors().find(|p| p.exists()).and_then(|p| fs4::available_space(p).ok()).filter(|n| *n > 0).map(|n| n.saturating_sub(KEPT_FREE)) }
/// "About 3.8 GB free ≈ 1 h 54 min HD": about 2 GB an hour.
pub fn free_text(bytes: Option<u64>) -> String {
    let Some(b) = bytes else { return "Free space unknown".into() };
    let m = (b as f64 / 2e9 * 60.0) as u64;
    let time = match (m / 60, m % 60) { (0, m) => format!("{m} min"), (h, 0) => format!("{h} h"), (h, m) => format!("{h} h {m} min") };
    format!("About {:.1} GB free ≈ {time} HD", b as f64 / 1e9)
}

impl<H: Host> Recordings<H> {
    pub fn new(db: Arc<Db>, http: Arc<Http>, host: H) -> Arc<Self> { Self::timed(db, http, host, Arc::new(Real)) }
    fn timed(db: Arc<Db>, http: Arc<Http>, host: H, clock: Arc<dyn Clock>) -> Arc<Self> {
        Arc::new(Self { host, db, shared: Shared::new(http.clone(), clock), http, running: Default::default(), ended: Condvar::new(), warned: Default::default(), declined: Default::default(), downloads: Default::default(), ruling: Default::default(),
            server: Default::default(), version: Default::default(), closing: Default::default() })
    }
    pub fn version(&self) -> u64 { self.version.load(Relaxed) }
    fn changed(&self) { self.version.fetch_add(1, Relaxed); }

    // --- The rows ---

    /// Waiting and running ones first (soonest first), then the rest, newest first.
    pub fn all_rows(&self) -> Result<Vec<RecordingRow>> {
        self.db.read(|c| all(c, "SELECT * FROM recording ORDER BY CASE WHEN status IN ('RECORDING','SCHEDULED') THEN 0 ELSE 1 END, CASE WHEN status IN ('RECORDING','SCHEDULED') THEN scheduledStart ELSE -COALESCE(actualStart, scheduledStart) END, id", [], RecordingRow::from_row))
    }
    /// The rows, then what is in the folder without one: made by a TV box or another computer that saves there too. Those have ids below 0.
    pub fn list(&self) -> Result<Vec<RecordingRow>> {
        let mut rows = self.all_rows()?;
        let folder = self.host.settings().folder;
        let mine: HashSet<&str> = rows.iter().filter_map(|r| r.location.as_deref()).collect();
        let mut others: Vec<RecordingRow> = std::fs::read_dir(&folder).into_iter().flatten().flatten().enumerate().filter_map(|(i, f)| {
            let path = f.path().to_str()?.to_string();
            if mine.contains(path.as_str()) { return None; }
            let (channel, title, at) = names::read_name(f.file_name().to_str()?)?;
            let info = std::fs::read(names::info_name(&path)).ok().and_then(|b| serde_json::from_slice::<names::Info>(&b).ok());
            let (title, description, episode_num) = info.map_or((title, None, None), |i| (i.title, i.description, i.episode));
            Some(RecordingRow { id: -(i as i64 + 1), channel_name: channel, title, description, episode_num, scheduled_start: at, scheduled_end: at, status: Status::Done, location: Some(path), ..Default::default() })
        }).collect();
        if others.is_empty() { return Ok(rows); }
        let done = rows.split_off(rows.iter().position(|r| !waits(r)).unwrap_or(rows.len()));
        others.extend(done);
        others.sort_by_key(|r| std::cmp::Reverse(r.actual_start.unwrap_or(r.scheduled_start)));
        rows.extend(others);
        Ok(rows)
    }
    fn with(&self, s: &[Status]) -> Result<Vec<RecordingRow>> { self.db.read(|c| all(c, &format!("SELECT * FROM recording WHERE status IN ({}) AND serverId IS NULL ORDER BY scheduledStart, id", marks(s.len())), rusqlite::params_from_iter(s), RecordingRow::from_row)) }
    pub fn get(&self, id: i64) -> Result<Option<RecordingRow>> { self.db.read(|c| one(c, "SELECT * FROM recording WHERE id = ?", [id], RecordingRow::from_row)) }
    fn save(&self, r: &RecordingRow) -> Result<i64> { let id = self.db.tx(|c| r.insert(c))?; self.changed(); Ok(if r.id == 0 { id } else { r.id }) }
    /// The row may be gone by now: then nothing is written.
    fn set(&self, id: i64, status: Status, reason: Option<&str>) -> Result<()> { self.db.tx(|c| c.execute("UPDATE recording SET status = ?, statusReason = ? WHERE id = ?", params![status, reason, id]))?; self.changed(); Ok(()) }
    pub fn set_position(&self, id: i64, ms: i64) -> Result<()> { self.db.tx(|c| c.execute("UPDATE recording SET positionMs = ? WHERE id = ?", [ms, id]).map(|_| ())) }
    /// Channel and start of the programmes waiting or running: the guide's red dot.
    pub fn marks(&self) -> Result<HashSet<(i64, i64)>> { self.db.read(|c| all(c, "SELECT channelId, programmeStart FROM recording WHERE status IN ('SCHEDULED','RECORDING') AND channelId IS NOT NULL AND programmeStart IS NOT NULL", [], |r| Ok((r.get(0)?, r.get(1)?)))).map(|l| l.into_iter().collect()) }
    /// Channels being recorded live now, with the recording's id.
    pub fn live_channels(&self) -> HashMap<i64, i64> { let now = self.host.now(); lock(&self.running).values().filter(|l| l.row.scheduled_end > now).filter_map(|l| Some((l.row.channel_id?, l.row.id))).collect() }
    pub fn running(&self) -> Vec<RecordingRow> { lock(&self.running).values().map(|l| l.row.clone()).collect() }
    pub fn over(&self, rows: &[RecordingRow]) -> HashSet<i64> { rules::over_limit(&rows.iter().filter(|r| r.server_id.is_none() && r.vod_url.is_none() && waits(r)).cloned().collect::<Vec<_>>(), |p| self.stored_limit(p)) }

    // --- Asking for one ---

    fn row(&self, ch: &Channel, p: &Programme, start: i64, end: i64) -> RecordingRow {
        RecordingRow { provider_id: ch.provider_id, channel_id: Some(ch.id), channel_name: ch.name.clone(), channel_logo: ch.logo.clone(), title: p.title.clone(), description: p.desc.clone(), episode_num: p.episode_num.clone(), scheduled_start: start, scheduled_end: end, ..Default::default() }
    }
    fn planned(&self, ch: &Channel, p: &Programme) -> RecordingRow {
        let s = self.host.settings();
        RecordingRow { programme_start: Some(p.start), ..self.row(ch, p, (p.start - s.early * MIN).max(self.host.now()), p.stop + s.late * MIN) }
    }
    /// From now to the end of `current` and some minutes, or 4 hours without a guide.
    pub fn record_now(self: &Arc<Self>, ch: &Channel, current: Option<&Programme>) -> Result<()> {
        let now = self.host.now();
        let r = match current { Some(p) => self.row(ch, p, now, p.stop + self.host.settings().late * MIN), None => self.row(ch, &Programme { title: "Live recording".into(), ..Default::default() }, now, now + NO_GUIDE) };
        if self.on_server(&r, notice(format!("Recording {}", r.title)))? { return Ok(()); }
        self.start_now(r)
    }
    /// A programme that has been on, saved from catch-up now.
    pub fn record_past(self: &Arc<Self>, ch: &Channel, p: &Programme) -> Result<()> { self.start_now(self.row(ch, p, p.start, p.stop)) }
    /// A film or episode, saved as a programme from the past is. `group`: its series, or the playlist.
    pub fn download(self: &Arc<Self>, provider: i64, group: &str, title: &str, plot: Option<String>, picture: Option<String>, link: &str) -> Result<()> {
        let now = self.host.now();
        let r = RecordingRow { provider_id: provider, channel_name: group.into(), channel_logo: picture, title: title.into(), description: plot, scheduled_start: now, scheduled_end: now, vod_url: Some(link.into()), ..Default::default() };
        if !self.host.settings().one_download { return self.start_now(r); }
        {
            let _one = lock(&self.downloads);
            if !self.downloading() && self.waiting()?.is_empty() { drop(_one); return self.start_now(r); }
            self.save(&r)?;
        }
        self.host.prompt(notice(format!("{title} downloads after the one running now")));
        self.next_download()
    }
    fn downloading(&self) -> bool { lock(&self.running).values().any(|l| l.row.vod_url.is_some()) }
    fn waiting(&self) -> Result<Vec<RecordingRow>> { let mut l = self.with(&[Status::Scheduled])?; l.retain(|r| r.vod_url.is_some()); l.sort_by_key(|r| r.id); Ok(l) }
    /// Starts the download that waited longest, once none runs and the login has a connection free: it never stops what plays.
    pub fn next_download(self: &Arc<Self>) -> Result<()> {
        let _one = lock(&self.downloads);
        if self.downloading() { return Ok(()); }
        let Some(r) = self.waiting()?.into_iter().next() else { return Ok(()) };
        let (used, can_free) = self.in_use(&r);
        if gate(self.limit(r.provider_id), used, can_free) == Gate::Go { self.start(r); }
        Ok(())
    }
    /// Starts `r` at once if the login has a connection for it; asks before what plays is stopped.
    fn start_now(self: &Arc<Self>, r: RecordingRow) -> Result<()> {
        let (used, w) = self.in_use(&r);
        match gate(self.limit(r.provider_id), used, w) {
            Gate::Go => return self.record_anyway(r),
            Gate::Ask => self.host.prompt(Prompt::StopsWatching { channel: if r.vod_url.is_some() { r.title.clone() } else { r.channel_name.clone() }, row: Box::new(r) }),
            Gate::NoFree => { let who = lock(&self.running).values().find(|l| l.row.provider_id == r.provider_id).map_or(String::new(), |l| l.row.title.clone()); self.host.prompt(notice(format!("No free connection: {who} is recording"))) }
        }
        Ok(())
    }
    /// The user agreed that watching stops.
    pub fn record_instead(self: &Arc<Self>, r: RecordingRow) -> Result<()> { self.host.stop_player(); self.record_anyway(r) }
    fn record_anyway(self: &Arc<Self>, r: RecordingRow) -> Result<()> {
        let r = RecordingRow { reason: None, ..r };
        let id = self.save(&r)?;
        let text = format!("{} {}", if r.vod_url.is_some() { "Downloading" } else { "Recording" }, r.title);
        if self.start(RecordingRow { id, ..r }) { self.host.prompt(notice(text)); }
        Ok(())
    }
    /// A download that broke off goes on where it stopped, in the same file.
    pub fn resume(self: &Arc<Self>, id: i64) -> Result<()> { match self.get(id)?.filter(|r| from_past(r) && r.status != Status::Recording && r.location.is_some()) { Some(r) => self.start_now(r), None => Ok(()) } }
    pub fn schedule(self: &Arc<Self>, ch: &Channel, p: &Programme) -> Result<()> {
        let said = |over| Prompt::Scheduled { title: p.title.clone(), start: p.start, over };
        if self.on_server(&self.planned(ch, p), said(false))? { return Ok(()); }
        self.learn_limit(ch.provider_id);
        let r = self.add(ch, p, None)?;
        let over = self.over(&self.with(&[Status::Scheduled, Status::Recording])?).contains(&r.id);
        self.host.prompt(said(over));
        Ok(())
    }
    /// Without a word. `rule`: the one that asked, and the episode it took it for.
    fn add(&self, ch: &Channel, p: &Programme, rule: Option<(i64, String)>) -> Result<RecordingRow> {
        let (rule_id, episode_key) = rule.unzip();
        let r = RecordingRow { rule_id, episode_key, ..self.planned(ch, p) };
        Ok(RecordingRow { id: self.save(&r)?, ..r })
    }
    /// New times for a waiting one (a start gone by = now); an end before the start is ignored.
    pub fn retime(&self, r: &RecordingRow, start: i64, end: i64) -> Result<()> {
        let from = start.max(self.host.now());
        if end <= from || self.get(r.id)?.is_none_or(|x| x.server_id.is_some() || x.status != Status::Scheduled) { return Ok(()); }
        lock(&self.warned).remove(&r.id);
        self.save(&RecordingRow { scheduled_start: from, scheduled_end: end, ..r.clone() }).map(|_| ())
    }
    /// One the user doesn't want: gone, and its rule leaves that episode alone.
    pub fn cancel(&self, id: i64) -> Result<()> {
        let Some(r) = self.get(id)? else { return Ok(()) };
        if r.server_id.is_some() { return self.remove_on_server(&r); }
        self.remember(&r)?;
        self.forget(id)
    }
    fn forget(&self, id: i64) -> Result<()> { lock(&self.warned).remove(&id); self.db.tx(|c| c.execute("DELETE FROM recording WHERE id = ?", [id]))?; self.changed(); Ok(()) }
    fn remember(&self, r: &RecordingRow) -> Result<()> {
        let (Some(rule), Some(key)) = (r.rule_id, &r.episode_key) else { return Ok(()) };
        // Nothing to remember once the rule is gone.
        self.db.tx(|c| c.execute("INSERT OR IGNORE INTO record_seen SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM record_rule WHERE id = ?1)", params![rule, key]).map(|_| ()))
    }
    /// A finished one: its file and row.
    pub fn delete(&self, id: i64) -> Result<()> {
        let Some(r) = self.get(id)? else { return Ok(()) };
        if r.server_id.is_some() { return self.remove_on_server(&r); }
        if r.status == Status::Scheduled { return self.cancel(id); }
        if let Some(l) = &r.location { remove_file(Path::new(l))?; }
        self.remember(&r)?;
        self.forget(id)
    }
    pub fn stop(&self, id: i64) -> Result<()> {
        if let Some(l) = lock(&self.running).get(&id) { l.stop.store(true, Relaxed); return Ok(()); }
        match self.get(id)? { Some(r) if r.server_id.is_some() => self.stop_on_server(&r), _ => Ok(()) }
    }
    /// Recording switched off: waiting ones are forgotten, running ones stop and keep what they saved.
    pub fn turn_off(&self) -> Result<()> {
        for r in self.with(&[Status::Scheduled])? { self.forget(r.id)?; }
        lock(&self.running).values().for_each(|l| l.stop.store(true, Relaxed));
        Ok(())
    }

    // --- The connections: a limit is a login's, so only what is on the same playlist counts ---

    /// What a recording holds open: its channel live, or a stream of its own.
    fn connection(&self, r: &RecordingRow) -> (bool, Option<i64>) { let past = r.scheduled_end <= r.actual_start.unwrap_or_else(|| self.host.now()); (past, if past { Some(r.id) } else { r.channel_id }) }
    fn stored_limit(&self, provider: i64) -> Option<i64> { self.db.read(|c| one(c, "SELECT maxConnections FROM provider WHERE id = ?", [provider], |r| r.get(0))).ok().flatten().flatten() }
    /// The provider's limit, or the last known one when it doesn't answer in time: a recording must start promptly.
    fn limit(self: &Arc<Self>, provider: i64) -> Option<i64> {
        let (to, from) = std::sync::mpsc::channel();
        let me = self.clone();
        let _ = std::thread::Builder::new().name("limit".into()).spawn(move || {
            let l = me.host.limit(provider);
            if let Some(n) = l && me.stored_limit(provider) != l && let Err(e) = me.db.tx(|c| c.execute("UPDATE provider SET maxConnections = ? WHERE id = ?", [n, provider])) { log::warn!("stream limit not saved: {e}"); }
            let _ = to.send(l);
        });
        from.recv_timeout(LIMIT_WAIT).ok().flatten().or_else(|| self.stored_limit(provider))
    }
    /// Asks a login never asked before, so overlaps show from the first scheduled recording.
    fn learn_limit(&self, provider: i64) {
        if self.stored_limit(provider).is_some() { return; }
        if let Some(n) = self.host.limit(provider) && let Err(e) = self.db.tx(|c| c.execute("UPDATE provider SET maxConnections = ? WHERE id = ?", [n, provider])) { log::warn!("stream limit not saved: {e}"); }
    }
    /// Streams in use on `r`'s login without it, and how many of those the player holds.
    fn in_use(&self, r: &RecordingRow) -> (i64, i64) {
        let me = self.connection(r);
        let others = lock(&self.running).values().filter(|l| l.row.provider_id == r.provider_id && l.row.id != r.id).map(|l| self.connection(&l.row)).filter(|c| *c != me).collect::<HashSet<_>>().len() as i64;
        let w = self.host.watched(r.provider_id);
        (others + w, w)
    }
    /// The recording that holds the connection a stream of `provider` needs, and all that must stop to free it.
    pub fn holder(&self, provider: i64) -> Option<(String, Vec<i64>)> {
        let running = lock(&self.running);
        if running.is_empty() { self.declined.store(false, Relaxed); return None; }
        let l: Vec<_> = running.values().map(|l| &l.row).filter(|r| r.provider_id == provider).collect();
        let open = l.iter().map(|r| self.connection(r)).collect::<HashSet<_>>().len() as i64;
        let Some(newest) = l.iter().max_by_key(|r| (r.actual_start.unwrap_or(r.scheduled_start), r.id)) else { return None };
        if gate(self.stored_limit(provider), open, open) == Gate::Go { return None; }
        Some((newest.title.clone(), l.iter().filter(|r| self.connection(r) == self.connection(newest)).map(|r| r.id).collect()))
    }
    /// Asked before a stream of `provider` is played: true = not now, and the user has been told or asked.
    pub fn blocks(&self, provider: i64) -> bool {
        let Some((newest, ids)) = self.holder(provider) else { return false };
        self.host.prompt(if self.declined.load(Relaxed) { notice(format!("Recording {newest} is using your only connection")) } else { Prompt::StopToWatch { title: newest, ids } });
        true
    }
    pub fn keep_recording(&self) { self.declined.store(true, Relaxed); }
    /// Stops them and waits until they have let go of the connection, or a while if one hangs.
    pub fn stop_to_watch(&self, ids: &[i64]) {
        let g = lock(&self.running);
        for i in ids { if let Some(l) = g.get(i) { l.stop.store(true, Relaxed); } }
        let _ = self.ended.wait_timeout_while(g, RELEASE_WAIT, |r| ids.iter().any(|i| r.contains_key(i)));
    }

    // --- By the clock ---

    /// At the start: what the app's end cut off says so.
    pub fn begin(self: &Arc<Self>) -> Result<()> {
        let now = self.host.now();
        self.db.tx(|c| c.execute("UPDATE recording SET status = 'STOPPED', statusReason = ?, actualEnd = coalesce(actualEnd, ?) WHERE status = 'RECORDING' AND serverId IS NULL", params![CLOSED, now]))?;
        let me = self.clone();
        std::thread::Builder::new().name("recordings".into()).spawn(move || {
            if let Err(e) = me.apply_rules() { log::warn!("recording rules: {e}"); }
            let mut n = 0u64;
            while !me.closing.load(Relaxed) {
                if let Err(e) = me.tick() { log::warn!("recordings: {e}"); }
                // A download waiting for a free connection is tried again.
                if n.is_multiple_of(60) && let Err(e) = me.next_download() { log::warn!("downloads: {e}"); }
                n += 1;
                std::thread::sleep(Duration::from_secs(1));
            }
        })?;
        Ok(())
    }
    /// Every second: a warning a minute before, the start, and what was missed while the computer slept.
    fn tick(self: &Arc<Self>) -> Result<()> {
        let now = self.host.now();
        for r in self.db.read(|c| all(c, "SELECT * FROM recording WHERE status = 'SCHEDULED' AND serverId IS NULL AND vodUrl IS NULL AND scheduledStart <= ?", [now + MIN], RecordingRow::from_row))? {
            if r.scheduled_end <= now { self.set(r.id, Status::Missed, Some("Missed — the app wasn't open"))?; }
            else if r.scheduled_start <= now { self.on_start(r)?; }
            else if lock(&self.warned).insert(r.id) { self.on_warn(&r); }
        }
        Ok(())
    }
    fn on_warn(self: &Arc<Self>, r: &RecordingRow) {
        let (used, can_free) = self.in_use(r);
        if gate(self.limit(r.provider_id), used, can_free) == Gate::Ask { self.host.prompt(Prompt::StartsSoon { id: r.id, title: r.title.clone(), channel: r.channel_name.clone(), deadline: r.scheduled_start }); }
    }
    pub fn keep_watching(&self, id: i64) -> Result<()> { self.db.tx(|c| c.execute("UPDATE recording SET skipAsked = 1 WHERE id = ?", [id]).map(|_| ())) }
    /// Its time has come: recorded, skipped or failed, by the answer given and the limit.
    fn on_start(self: &Arc<Self>, r: RecordingRow) -> Result<()> {
        if lock(&self.running).contains_key(&r.id) { return Ok(()); }
        if r.skip_asked { return self.set(r.id, Status::Skipped, Some("Skipped — you were watching")); }
        if r.channel_id.and_then(|c| self.host.channel(c)).is_none() { return self.set(r.id, Status::Failed, Some(GONE)); }
        let (used, can_free) = self.in_use(&r);
        match gate(self.limit(r.provider_id), used, can_free) {
            Gate::NoFree => return self.set(r.id, Status::Failed, Some("No free connection")),
            Gate::Ask => { self.host.stop_player(); self.host.prompt(Prompt::Notice { text: format!("Recording {} — watching stopped", r.title), leave: true }); }
            Gate::Go => {}
        }
        self.start(r);
        Ok(())
    }

    // --- Making it ---

    /// Counted as running at once, so a second start in the same moment sees the connection taken.
    fn start(self: &Arc<Self>, r: RecordingRow) -> bool {
        if self.closing.load(Relaxed) { return false; }
        let (id, stop) = (r.id, Arc::new(AtomicBool::new(false)));
        lock(&self.running).insert(id, Live { row: RecordingRow { status: Status::Recording, actual_start: Some(self.host.now()), ..r }, stop: stop.clone() });
        if let Err(e) = self.set(id, Status::Recording, None) { log::warn!("recording {id}: {e}"); }
        if !self.host.runs() { return true; }
        let me = self.clone();
        let began = std::thread::Builder::new().name("recorder".into()).spawn(move || {
            let r = me.run(id, &stop).inspect_err(|e| log::warn!("recording {id}: {e}")).ok().flatten();
            lock(&me.running).remove(&id);
            me.ended.notify_all();
            me.changed();
            if let Some(r) = r && !me.closing.load(Relaxed) {
                if from_past(&r) && r.status == Status::Stopped && r.reason.as_deref() == Some(LOST) { me.host.prompt(Prompt::Resume { id, title: r.title }); }
                else if let Some(why) = r.reason.filter(|_| matches!(r.status, Status::Failed | Status::Stopped)) { me.host.prompt(notice(format!("{}: {why}", r.title))); }
            }
            if let Err(e) = me.next_download() { log::warn!("downloads: {e}"); }
        });
        if began.is_err() { lock(&self.running).remove(&id); let _ = self.set(id, Status::Failed, Some("Failed — the recording couldn't start")); return false; }
        true
    }
    /// From start to the final row, which it gives. Stopped, what was saved is kept.
    fn run(self: &Arc<Self>, id: i64, stop: &AtomicBool) -> Result<Option<RecordingRow>> {
        let Some(row) = self.get(id)? else { return Ok(None) };
        let finish = |status, reason: Option<&str>, location: Option<&str>, bytes: u64| -> Result<Option<RecordingRow>> {
            log::info!("recording {id} ended: {status:?} {}, {bytes} bytes", reason.unwrap_or(""));
            self.db.tx(|c| c.execute("UPDATE recording SET status = ?, statusReason = ?, actualEnd = ?, location = ?, bytes = ? WHERE id = ?", params![status, reason, self.host.now(), location, bytes as i64, id]))?;
            self.get(id)
        };
        let ch = match (&row.vod_url, row.channel_id) { (Some(_), _) => None, (None, Some(c)) => self.db.read(|x| one(x, "SELECT * FROM channel WHERE id = ?", [c], ChannelRow::from_row))?, _ => None };
        if row.vod_url.is_none() && ch.is_none() { return finish(Status::Failed, Some(GONE), None, 0); }
        // The bytes are copied as they come: a locked stream would make a file nothing can play.
        if let Some(d) = ch.as_ref().and_then(|c| c.drm_type.as_deref()) { return finish(Status::Failed, Some(&format!("This channel uses DRM ({d}) and can't be recorded")), None, 0); }
        let past = row.scheduled_end <= self.host.now();
        let links = if let Some(u) = &row.vod_url { match self.host.open(row.provider_id, u) { Ok(r) => Some(vec![r]), Err(_) => return finish(Status::Failed, Some("Failed — no stream link"), row.location.as_deref(), row.bytes as u64) } }
            else if past { let l = self.host.catch_up(ch.as_ref().unwrap().id, row.scheduled_start, row.scheduled_end).unwrap_or_default(); if l.is_empty() { return finish(Status::Failed, Some("Failed — no catch-up for this programme"), None, 0); } Some(l) }
            else { None };
        let others = lock(&self.running).len() > 1 || self.host.watching().is_some();
        let folder = self.host.settings().folder;
        // Going on with a download that broke off: added to its file, from the byte it reached.
        let old = row.location.as_deref().filter(|_| past && row.bytes > 0);
        let made = match old {
            Some(l) => std::fs::OpenOptions::new().append(true).open(l).and_then(|f| Ok((l.to_string(), f.metadata()?.len(), f))),
            None => create(&folder, &names::file_name(&row.channel_name, &row.title, self.host.now(), &row.vod_url.as_deref().map_or(".ts".into(), names::ending))).map(|(l, f)| (l, 0, f)),
        };
        let (location, from, file) = match made { Ok(m) => m, Err(e) => return finish(Status::Failed, Some(&format!("Failed — couldn't save to the folder: {e}")), old, if old.is_some() { row.bytes as u64 } else { 0 }) };
        self.db.tx(|c| c.execute("UPDATE recording SET status = 'RECORDING', statusReason = NULL, actualStart = ?, location = ? WHERE id = ?", params![self.host.now(), location, id]))?;
        self.changed();
        log::info!("recording {id} started: {}", if row.vod_url.is_some() { "download" } else if past { "catch-up" } else { "live" });
        // The details beside the file are extra: a recording never fails over them.
        if old.is_none() && let Err(e) = std::fs::write(names::info_name(&location), serde_json::to_vec_pretty(&names::info(&row))?) { log::warn!("no details beside the recording: {e}"); }

        let writer = || -> std::io::Result<Writer> {
            let (me, folder) = (self.clone(), Path::new(&location).parent().unwrap_or(Path::new(".")).to_path_buf());
            Ok(Writer::new(Box::new(file.try_clone()?), move || free_bytes(&folder), move |n| { let _ = me.db.tx(|c| c.execute("UPDATE recording SET bytes = ? WHERE id = ?", params![(from + n) as i64, id])); me.changed(); }))
        };
        let end = match (links, &ch) {
            (Some(l), _) => {
                let one = |r: &StreamRequest| -> Result<End> { let mut w = writer()?; let e = Job { whole: true, from, ..Job::new(&self.http, &*self.shared.clock, stop, &|| i64::MAX) }.run(r, &mut |b| w.write(b)); w.out.flush()?; Ok(e) };
                // The second form of a catch-up link, when the server refuses the first, as the player does.
                let e = one(&l[0])?;
                if matches!(e, End::Refused(_)) && l.len() > 1 { one(&l[1])? } else { e }
            }
            (None, Some(ch)) => self.live(ch, stop, |s| {
                let w = match writer() { Ok(w) => w, Err(e) => return End::WriteError(e.to_string()) };
                let (me, provider, link) = (self.clone(), s.provider_id, s.stream_url.clone());
                self.shared.save(s.id, w, row.scheduled_end, stop, move || me.host.open(provider, &link))
            })?,
            _ => unreachable!("a recording is of a channel or a link"),
        };
        let _ = file.sync_all();
        let size = file.metadata().map_or(0, |m| m.len());
        drop(file);
        let (status, reason) = match end {
            End::Finished => (Status::Done, None),
            // Stopped at its end, such as when the app closed a moment after: a finished one.
            End::Stopped => if !past && self.get(id)?.map_or(row.scheduled_end, |r| r.scheduled_end) <= self.host.now() + 1_000 { (Status::Done, None) } else { (Status::Stopped, self.closing.load(Relaxed).then(|| CLOSED.into())) },
            End::StreamLost => (Status::Stopped, Some(LOST.into())),
            End::Refused(_) if others => (Status::Failed, Some("Failed — provider refused a second stream".into())),
            End::Refused(code) => (Status::Failed, Some(format!("Failed — the channel didn't start{}", code.map_or(String::new(), |c| format!(" (HTTP {c})"))))),
            End::StorageFull => (Status::Stopped, Some("Stopped — storage full".into())),
            End::WriteError(m) => (Status::Stopped, Some(format!("Stopped — {m}"))),
            End::Unsupported(w) => (Status::Failed, Some(format!("This channel can't be recorded ({w})"))),
            End::NoLink(m) => (Status::Failed, Some(format!("Failed — {m}"))),
            End::CantResume => (Status::Stopped, Some("Stopped — the provider can't resume this download".into())),
        };
        if size == 0 { let _ = remove_file(Path::new(&location)); return finish(status, reason.as_deref(), None, 0); }
        finish(status, reason.as_deref(), Some(&location), size)
    }
    /// Refused, the channel's merged copies are tried too, as playing it does. A server that still counts the connection just closed is
    /// asked again for a while.
    /// shortcut: only copies in the channel's own playlist, the limit was checked for that one.
    fn live(&self, ch: &ChannelRow, stop: &AtomicBool, take: impl Fn(&ChannelRow) -> End) -> Result<End> {
        let mut sources = merge::sources(&self.db, ch.id)?;
        sources.retain(|s| s.provider_id == ch.provider_id && s.drm_type.is_none());
        let mut waits = REFUSED_WAITS.into_iter();
        loop {
            let (mut busy, mut end) = (false, End::Refused(None));
            for s in &sources {
                end = take(s);
                match &end { End::Refused(c) => busy |= c.is_none_or(|c| c == 409 || c >= 500), End::NoLink(_) => {}, _ => return Ok(end) }
                log::info!("recording: source {} didn't start", s.id);
            }
            let Some(w) = waits.next().filter(|_| busy) else { return Ok(end) };
            self.shared.clock.sleep(w, stop);
            if stop.load(Relaxed) { return Ok(End::Stopped); }
        }
    }
    /// The app closes: what runs is stopped, and its file and row are finished.
    pub fn quit(&self) {
        self.closing.store(true, Relaxed);
        let g = lock(&self.running);
        g.values().for_each(|l| l.stop.store(true, Relaxed));
        let _ = self.ended.wait_timeout_while(g, RELEASE_WAIT, |r| !r.is_empty());
    }
}

fn create(folder: &Path, name: &str) -> std::io::Result<(String, std::fs::File)> {
    std::fs::create_dir_all(folder)?;
    for n in 1.. {
        let p = folder.join(names::numbered(name, n));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            r => return Ok((p.to_str().ok_or(std::io::ErrorKind::InvalidFilename)?.to_string(), r?)),
        }
    }
    unreachable!("names run out")
}
/// One already gone is fine.
fn remove_file(p: &Path) -> Result<()> {
    let gone = |r: std::io::Result<()>| match r { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Error::from(e)), _ => Ok(()) };
    gone(std::fs::remove_file(p))?;
    gone(std::fs::remove_file(names::info_name(&p.to_string_lossy())))
}

#[cfg(test)]
mod tests;
