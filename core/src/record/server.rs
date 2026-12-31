//! A Dispatcharr playlist with an API key records on its server. Each recording there has a row here with its `server_id`, which nothing
//! here records, starts or counts.
use super::{Host, Prompt, Recordings, Status, lock, notice};
use crate::{Error, Result, db::rows::*, model::ProviderType, source::dispatcharr::{DispatcharrApi, DispatcharrChannel}};
use std::{collections::{HashMap, HashSet}, sync::Mutex};

const UNREACHABLE: &str = "Can't reach the Dispatcharr server";
const GONE: &str = "That recording is no longer on the server";

#[derive(Default)]
pub struct Servers {
    /// A key the server refused, or one without the right to record: these playlists' channels record here.
    refused: Mutex<HashSet<i64>>,
    /// Channel uuid to the server's channel, for each playlist.
    ids: Mutex<HashMap<i64, HashMap<String, DispatcharrChannel>>>,
}

fn uuid(link: &str) -> &str { link.trim_end_matches('/').rsplit('/').next().unwrap_or("") }
fn why(e: &Error) -> &'static str { match e { Error::Http(401) => "The Dispatcharr server refused the API key", Error::Http(403) => "This Dispatcharr user isn't allowed to manage recordings", _ => UNREACHABLE } }

/// A Dispatcharr recording's status here, with the reason shown; none = cancelled.
pub(super) fn status(s: Option<&str>, end: i64, now: i64) -> Option<(Status, Option<&'static str>)> {
    Some(match s {
        None | Some("scheduled") => (if end > now { Status::Scheduled } else { Status::Missed }, None),
        Some("recording") => (Status::Recording, None),
        Some("completed") => (Status::Done, None),
        Some("interrupted") => (Status::Stopped, Some("Stopped on the server")),
        Some("stopped") => (Status::Stopped, None),
        Some("error" | "failed") => (Status::Failed, Some("Failed on the server")),
        Some("skipped") => (Status::Skipped, None),
        Some("cancelled") => return None,
        _ => (if end > now { Status::Scheduled } else { Status::Done }, None),
    })
}

impl<H: Host> Recordings<H> {
    fn api(&self, provider: i64) -> Option<DispatcharrApi> {
        let p = self.db.provider(provider).ok()??;
        let key = p.password.filter(|k| p.r#type == ProviderType::Dispatcharr && !k.trim().is_empty())?;
        Some(DispatcharrApi::new(&p.url, &key, self.http.clone()))
    }
    /// The playlist changed: its channels are looked up again, and a new key is tried again.
    pub fn forget_server(&self, provider: i64) { lock(&self.server.ids).remove(&provider); lock(&self.server.refused).remove(&provider); }
    /// What playing a recording on the server sends: its file needs the key, in a header.
    pub fn server_headers(&self, r: &RecordingRow) -> Vec<(String, String)> { r.server_id.and_then(|_| self.db.provider(r.provider_id).ok()??.password).filter(|k| !k.trim().is_empty()).map(|k| ("X-API-Key".into(), k)).into_iter().collect() }

    fn server_channel(&self, api: &DispatcharrApi, provider: i64, link: &str) -> Result<DispatcharrChannel> {
        let id = uuid(link);
        if let Some(c) = lock(&self.server.ids).get(&provider).and_then(|m| m.get(id)) { return Ok(c.clone()); }
        let all = api.channel_ids()?;
        let c = all.get(id).cloned();
        lock(&self.server.ids).insert(provider, all);
        c.ok_or_else(|| Error::data(UNREACHABLE))
    }
    /// `f` asked of the server of `channel`'s playlist. None = it is done here (no key, or one refused); the text says why the server couldn't.
    fn at_server<T>(&self, channel: i64, f: impl Fn(&DispatcharrApi, &DispatcharrChannel, &ChannelRow) -> Result<T>) -> std::result::Result<Option<T>, String> {
        let row = self.db.read(|c| crate::db::one(c, "SELECT * FROM channel WHERE id = ?", [channel], ChannelRow::from_row)).ok().flatten();
        let Some(ch) = row.filter(|c| !lock(&self.server.refused).contains(&c.provider_id)) else { return Ok(None) };
        let Some(api) = self.api(ch.provider_id) else { return Ok(None) };
        match self.server_channel(&api, ch.provider_id, &ch.stream_url).and_then(|c| f(&api, &c, &ch)) {
            Ok(v) => Ok(Some(v)),
            Err(Error::Http(401 | 403)) => { lock(&self.server.refused).insert(ch.provider_id); Ok(None) }
            Err(_) => Err(UNREACHABLE.into()),
        }
    }
    /// True: the server took it, or said why it couldn't. `said`: what the user hears when it did.
    pub(super) fn on_server(&self, r: &RecordingRow, said: Prompt) -> Result<bool> {
        let Some(ch) = r.channel_id else { return Ok(false) };
        match self.at_server(ch, |api, c, _| Ok((api.record(c.id, r.scheduled_start, r.scheduled_end)?, api.file_url(0)))) {
            Ok(None) => Ok(false),
            Ok(Some((id, url))) => {
                let started = r.scheduled_start <= self.host.now();
                self.save(&RecordingRow { server_id: Some(id), location: Some(url.replace("/recordings/0/", &format!("/recordings/{id}/"))), status: if started { Status::Recording } else { Status::Scheduled }, actual_start: started.then_some(r.scheduled_start), ..r.clone() })?;
                self.host.prompt(said);
                Ok(true)
            }
            Err(e) => { self.host.prompt(notice(e)); Ok(true) }
        }
    }
    /// A series rule on the server (true), or it is kept here. The rule matches the server's guide id: the playlist's may be the channel's number.
    pub(super) fn server_series(&self, channel: i64, title: &str) -> std::result::Result<bool, String> {
        self.at_server(channel, |api, c, ch| api.series_rule(c.tvg_id.as_deref().or(ch.tvg_id.as_deref()).unwrap_or(""), title, c.id)).map(|v| v.is_some())
    }
    /// The server keeps what it had scheduled.
    pub(super) fn remove_server_series(&self, r: &RecordRuleRow) {
        if let Some(ch) = r.channel_id && let Err(e) = self.at_server(ch, |api, c, ch| api.remove_series_rule(c.tvg_id.as_deref().or(ch.tvg_id.as_deref()).unwrap_or(""), &r.text)) { log::warn!("series rule not removed: {e}"); }
    }
    pub(super) fn stop_on_server(&self, r: &RecordingRow) -> Result<()> {
        let (Some(id), Some(api)) = (r.server_id, self.api(r.provider_id)) else { return Ok(()) };
        // 409: it had ended already.
        match api.stop(id) { Err(e) if !matches!(e, Error::Http(409)) => { self.host.prompt(notice(why(&e))); return Ok(()); } _ => {} }
        self.save(&RecordingRow { status: Status::Stopped, actual_end: Some(self.host.now()), ..r.clone() }).map(|_| ())
    }
    /// Gone on the server, then here. One the server couldn't remove stays.
    pub(super) fn remove_on_server(&self, r: &RecordingRow) -> Result<()> {
        if let (Some(id), Some(api)) = (r.server_id, self.api(r.provider_id)) && let Err(e) = api.delete(id) && !matches!(e, Error::Http(404)) { self.host.prompt(notice(why(&e))); return Ok(()); }
        self.forget(r.id)
    }
    /// Every Dispatcharr playlist's rows made to match its server.
    pub fn sync_servers(&self) -> Result<()> {
        self.db.tx(|c| c.execute("DELETE FROM recording WHERE serverId IS NOT NULL AND providerId NOT IN (SELECT id FROM provider)", []))?;
        for p in self.db.providers()? { if p.r#type == ProviderType::Dispatcharr { self.sync_server(p.id)?; } }
        Ok(())
    }
    /// Also those made in Dispatcharr's own page. Without a key they go (nothing is deleted there); out of reach, they stay as they were.
    pub fn sync_server(&self, provider: i64) -> Result<()> {
        let mine: Vec<RecordingRow> = self.all_rows()?.into_iter().filter(|r| r.server_id.is_some() && r.provider_id == provider).collect();
        let Some(api) = self.api(provider) else { for r in &mine { self.forget(r.id)?; } return Ok(()) };
        let Ok(listed) = api.recordings() else { return Ok(()) };
        if !lock(&self.server.ids).contains_key(&provider) && let Ok(l) = api.channel_ids() { lock(&self.server.ids).insert(provider, l); }
        let uuids: HashMap<i64, String> = lock(&self.server.ids).get(&provider).map(|m| m.iter().map(|(u, c)| (c.id, u.clone())).collect()).unwrap_or_default();
        let channels: HashMap<String, i64> = self.db.read(|c| crate::db::all(c, "SELECT streamUrl, id FROM channel WHERE providerId = ?", [provider], |r| Ok((uuid(&r.get::<_, String>(0)?).to_string(), r.get(1)?))))?.into_iter().collect();
        let mut kept = HashSet::new();
        for s in listed {
            let Some((status, reason)) = status(s.status.as_deref(), s.end, self.host.now()) else { continue };
            kept.insert(s.id);
            let old = mine.iter().find(|r| r.server_id == Some(s.id));
            let made = || {
                let ch = uuids.get(&s.channel).and_then(|u| channels.get(u)).and_then(|&id| self.host.channel(id));
                RecordingRow { provider_id: provider, channel_id: ch.as_ref().map(|c| c.id), channel_name: ch.as_ref().map(|c| c.name.clone()).or(s.channel_name.clone()).unwrap_or("Dispatcharr".into()), channel_logo: ch.and_then(|c| c.logo),
                    title: s.title.clone().unwrap_or("Recording".into()), description: s.description.clone(), programme_start: Some(s.start), server_id: Some(s.id), ..Default::default() }
            };
            let row = old.cloned().unwrap_or_else(made);
            let row = RecordingRow { scheduled_start: s.start, scheduled_end: s.end, status, reason: reason.map(Into::into), location: Some(api.file_url(s.id)),
                actual_start: if status == Status::Scheduled { None } else { old.and_then(|o| o.actual_start).or(Some(s.start)) }, ..row };
            if old != Some(&row) { self.save(&row)?; }
        }
        for r in mine { if r.server_id.is_some_and(|i| !kept.contains(&i)) && r.reason.as_deref() != Some(GONE) { self.save(&RecordingRow { status: Status::Stopped, reason: Some(GONE.into()), location: None, ..r })?; } }
        Ok(())
    }
}
