//! The playlists: adding, changing, removing and updating them, and which one is in use.
use crate::{Error, Result, smb, db::{Db, all, one, rows::*}, http::Http, merge, model::*, names::normaliser::BuiltinRule, now_ms, smb::Share, source::{PlaylistSource, Report, ResumePoint, SideSubtitle, dispatcharr::DispatcharrSource, jellyfin::JellyfinSource, m3u::M3uSource, plex::PlexSource, share::ShareSource, stalker::{PortalAccount, StalkerLinks, StalkerSource}, stream_headers::{StreamRequest, stream_request}, stremio::{self, StremioSource}, xtream::XtreamSource}, sync::{self, Stage, SyncOptions, SyncResult}};
use rusqlite::params;
use std::{collections::HashMap, sync::{Arc, Mutex}};

type Make = Box<dyn Fn(&ProviderRow) -> Box<dyn PlaylistSource> + Send + Sync>;
const ACTIVE: &str = "active";
const ORDER: &str = "playlistOrder";
const DEVICE: &str = "deviceId";
pub const NO_STREAM: &str = "No playable stream: this title's add-ons offer only torrents, or nothing";
/// A day's overlap when asking a server for changes: its clock and this one may differ.
const OVERLAP_MS: i64 = 24 * 3_600_000;
const RESUME_GAP_MS: i64 = 5 * 60_000;

pub struct Providers {
    pub db: Arc<Db>,
    pub http: Arc<Http>,
    links: StalkerLinks,
    /// Tests give their own sources.
    make: Option<Make>,
    /// One update a playlist at a time: two would write rows the other is deleting.
    locks: Mutex<HashMap<i64, Arc<Mutex<()>>>>,
    syncing: Mutex<HashMap<i64, Stage>>,
    resume_checked: Mutex<HashMap<i64, i64>>,
}

/// A network share's playlist: its address, a user ("" = guest) and password.
pub fn share_of(p: &ProviderRow) -> Share {
    let (server, share, folder) = smb::parse_address(&p.url).unwrap_or_default();
    Share { server, share, folder, user: p.username.clone().unwrap_or_default(), password: p.password.clone().unwrap_or_default() }
}
fn account(p: &ProviderRow) -> PortalAccount { PortalAccount { url: p.url.clone(), username: p.username.clone(), password: p.password.clone(), user_agent: p.user_agent.clone() } }

impl Providers {
    pub fn new(db: Arc<Db>, http: Arc<Http>) -> Self { Self { links: StalkerLinks::new(http.clone()), db, http, make: None, locks: Default::default(), syncing: Default::default(), resume_checked: Default::default() } }

    /// Tests give their own sources.
    #[cfg(test)]
    pub(crate) fn with_sources(db: Arc<Db>, make: impl Fn(&ProviderRow) -> Box<dyn PlaylistSource> + Send + Sync + 'static) -> Self { Self { make: Some(Box::new(make)), ..Self::new(db, Arc::new(Http::new())) } }
    /// What an Xtream login says about itself; none for other playlists, or when the provider doesn't answer.
    pub fn account(&self, p: &ProviderRow) -> Option<crate::source::xtream::Account> { if p.r#type == ProviderType::Xtream { self.xtream(p).account() } else { None } }
    fn xtream(&self, p: &ProviderRow) -> XtreamSource {
        let text = |s: &Option<String>| s.clone().unwrap_or_default();
        XtreamSource::new(&p.url, text(&p.username), text(&p.password), p.stream_format, self.http.clone(), p.user_agent.clone())
    }
    pub fn source_for(&self, p: &ProviderRow) -> Box<dyn PlaylistSource> {
        if let Some(m) = &self.make { return m(p); }
        let (http, agent, text) = (self.http.clone(), p.user_agent.clone(), |s: &Option<String>| s.clone().unwrap_or_default());
        let skip = p.skip_libraries.split(',').filter(|s| !s.is_empty()).map(Into::into).collect();
        match p.r#type {
            ProviderType::Xtream => Box::new(self.xtream(p)),
            ProviderType::M3u => Box::new(M3uSource::new(p.url.clone(), p.guide_urls(), http, agent)),
            ProviderType::Dispatcharr => Box::new(DispatcharrSource::new(&p.url, |url, epg| M3uSource::new(url, epg, http, agent))),
            ProviderType::Stalker => Box::new(StalkerSource::new(p.id, self.links.client(p.id, &account(p)), !p.loads(Kind::Movie))),
            ProviderType::Plex => Box::new(PlexSource::new(&p.url, text(&p.password), self.device_id(), skip, http)),
            ProviderType::Jellyfin | ProviderType::Emby => Box::new(JellyfinSource::new(&p.url, text(&p.password), text(&p.username), &self.device_id(), skip, http, p.r#type == ProviderType::Emby)),
            ProviderType::Stremio => Box::new(StremioSource::new(text(&p.password), skip, self.stremio())),
            ProviderType::Smb => Box::new(ShareSource::new(share_of(p), p.name.clone(), skip)),
        }
    }

    pub fn stremio(&self) -> stremio::Account { stremio::Account { http: self.http.clone(), db: self.db.clone() } }
    /// What media servers know this computer by; made once.
    pub fn device_id(&self) -> String {
        if let Ok(Some(d)) = self.db.state(DEVICE) { return d; }
        let mut b = [0u8; 16];
        getrandom::fill(&mut b).expect("the system gives random numbers");
        let d = format!("{:032x}", u128::from_le_bytes(b));
        if let Err(e) = self.db.set_state(DEVICE, Some(&d)) { log::warn!("the device's id wasn't saved: {e}"); }
        d
    }
    /// Where a network share's link points, with its playlist's login: the share, and the path in it.
    pub fn share_file(&self, provider: i64, saved_url: &str) -> Result<(Share, String)> {
        let p = self.db.provider(provider)?.ok_or(Error::Cancelled)?;
        let (server, share, path) = smb::parse_address(saved_url).ok_or_else(|| Error::data("That is no address of a file on a share"))?;
        Ok((Share { server, share, folder: String::new(), ..share_of(&p) }, path))
    }

    /// What to open for a saved link of this playlist. A Stalker link asks the portal for its address first, a Stremio one its add-ons.
    pub fn play(&self, provider: i64, saved_url: &str) -> Result<StreamRequest> {
        let p = self.db.provider(provider)?.ok_or(Error::Cancelled)?;
        if saved_url.starts_with(stremio::PLAY) {
            let l = self.source_for(&p).links(saved_url, true)?;
            return Ok(stream_request(&l.first().ok_or_else(|| Error::data(NO_STREAM))?.1, p.user_agent.as_deref(), None));
        }
        let url = self.links.resolve(saved_url, |_| Some(account(&p)))?;
        Ok(stream_request(&url, p.user_agent.as_deref(), p.login().as_ref()))
    }

    /// The playlist in use. One whose playlist is gone, or that has no live channels beside one that does, reads as the first that has some.
    pub fn active(&self) -> Result<Option<i64>> {
        let picked = self.db.state(ACTIVE)?.and_then(|s| s.parse::<i64>().ok());
        let l = self.db.read(|c| all(c, "SELECT id, type, instr(',' || contentOff || ',', ',LIVE,') = 0, EXISTS (SELECT 1 FROM channel WHERE providerId = provider.id) FROM provider ORDER BY enabled DESC, name", [],
            |r| Ok((r.get::<_, i64>(0)?, !r.get::<_, ProviderType>(1)?.media_server(), r.get::<_, bool>(2)?, r.get::<_, bool>(3)?))))?;
        let ids = |f: &dyn Fn(&(i64, bool, bool, bool)) -> bool| Some(l.iter().filter(|p| f(p)).map(|p| p.0).collect::<Vec<_>>()).filter(|v| !v.is_empty());
        let ids = ids(&|p| p.1 && p.2 && p.3).or_else(|| ids(&|p| p.1 && p.2)).or_else(|| ids(&|p| p.1)).or_else(|| ids(&|_| true)).unwrap_or_default();
        Ok(picked.filter(|p| ids.contains(p)).or(ids.first().copied()))
    }
    pub fn set_active(&self, id: i64) -> Result<()> { self.db.set_state(ACTIVE, Some(&id.to_string())) }

    /// The playlists in the user's order, by name where they gave none.
    pub fn in_order(&self) -> Result<Vec<ProviderRow>> {
        let order: Vec<i64> = self.db.state(ORDER)?.unwrap_or_default().split(',').filter_map(|s| s.parse().ok()).collect();
        let mut l = self.db.providers()?;
        l.sort_by_key(|p| order.iter().position(|&o| o == p.id).unwrap_or(usize::MAX));
        Ok(l)
    }
    pub fn set_order(&self, ids: &[i64]) -> Result<()> { self.db.set_state(ORDER, Some(&ids.iter().map(i64::to_string).collect::<Vec<_>>().join(","))) }

    /// `active`, then the others switched on that load `kind`: what All and Search cover.
    pub fn in_use(&self, active: i64, kind: Kind) -> Result<Vec<i64>> {
        Ok(std::iter::once(active).chain(self.in_order()?.iter().filter(|p| p.id != active && p.enabled && p.loads(kind)).map(|p| p.id)).collect())
    }

    /// Adds a playlist with its guides and the standard name rules. The first one becomes the one in use.
    pub fn add(&self, p: &ProviderRow) -> Result<i64> {
        let typed = p.guide_urls();
        let urls = if typed.is_empty() { self.source_for(p).epg_urls() } else { typed };
        let guides = urls.into_iter().map(|url| self.db.sealed_source(&EpgSourceRow { url, ..Default::default() })).collect::<Result<Vec<_>>>()?;
        let row = self.db.sealed(&ProviderRow { id: 0, ..p.clone() })?;
        let id = self.db.tx(|c| {
            let id = row.insert(c)?;
            for (n, g) in guides.into_iter().enumerate() { EpgSourceRow { provider_id: id, priority: n as i64, origin: ORIGIN_PLAYLIST.into(), ..g }.insert(c)?; }
            for (n, r) in BuiltinRule::ALL.iter().enumerate() { NameRuleRow { provider_id: id, rule_order: n as i64, enabled: true, r#type: NameRuleType::Builtin, pattern: r.name().into(), ..Default::default() }.insert(c)?; }
            Ok(id)
        })?;
        if self.db.state(ACTIVE)?.is_none() { self.set_active(id)?; }
        Ok(id)
    }

    /// Saves an edited playlist; what it holds stays until the next update. Guides the playlist itself gave move to their new
    /// addresses (an Xtream one's can change with the server), keeping their name and offset.
    pub fn update(&self, p: &ProviderRow) -> Result<()> {
        let old = self.db.provider(p.id)?.ok_or(Error::Cancelled)?;
        let mut moved = Vec::new();
        if p.guide_urls().is_empty() {
            let to: HashMap<String, String> = self.source_for(&old).epg_urls().into_iter().zip(self.source_for(p).epg_urls()).collect();
            for g in self.db.epg_sources(p.id)? { if let Some(url) = to.get(&g.url).filter(|u| **u != g.url) { moved.push(self.db.sealed_source(&EpgSourceRow { url: url.clone(), ..g })?); } }
        }
        let row = self.db.sealed(p)?;
        self.db.tx(|c| {
            if one(c, "SELECT 1 FROM provider WHERE id = ?", [p.id], |_| Ok(()))?.is_none() { return Ok(()); }
            row.insert(c)?;
            for g in &moved { c.execute("UPDATE epg_source SET url = ? WHERE id = ?", params![g.url, g.id])?; }
            Ok(())
        })
    }

    /// Removes a playlist and all it holds. An update still running finds it gone and stops.
    pub fn remove(&self, id: i64) -> Result<()> {
        self.db.tx(|c| {
            c.execute("DELETE FROM programme WHERE sourceId IN (SELECT id FROM epg_source WHERE providerId = ?)", [id])?;
            c.execute("UPDATE channel SET mergedInto = NULL, mergedAuto = 0 WHERE providerId != ?1 AND mergedInto IN (SELECT id FROM channel WHERE providerId = ?1)", [id])?;
            // Items before their categories, or each is first written without one.
            for t in ["favourite", "progress", "channel", "movie", "series"] { c.execute(&format!("DELETE FROM {t} WHERE providerId = ?"), [id])?; }
            c.execute("DELETE FROM provider WHERE id = ?", [id])?;
            merge::refresh_heads(c)
        })?;
        self.locks.lock().unwrap().remove(&id);
        if self.db.state(ACTIVE)?.as_deref() == Some(&id.to_string()) {
            let next = self.db.read(|c| one(c, "SELECT id FROM provider ORDER BY enabled DESC, type IN ('PLEX', 'JELLYFIN', 'EMBY', 'STREMIO', 'SMB'), name", [], |r| r.get::<_, i64>(0)))?;
            self.db.set_state(ACTIVE, next.map(|n| n.to_string()).as_deref())?;
        }
        Ok(())
    }

    /// Switches a kind off and removes what it had. A running update sees the switch and does that itself.
    pub fn stop_loading(&self, id: i64, kind: Kind) -> Result<()> {
        self.db.tx(|c| {
            let off = one(c, "SELECT contentOff FROM provider WHERE id = ?", [id], |r| r.get::<_, String>(0))?.unwrap_or_default();
            let mut off: Vec<&str> = off.split(',').filter(|k| !k.is_empty() && *k != kind.name()).collect();
            off.push(kind.name());
            c.execute("UPDATE provider SET contentOff = ? WHERE id = ?", params![off.join(","), id])
        })?;
        let lock = self.lock_for(id);
        let Ok(_held) = lock.try_lock() else { return Ok(()) };
        sync::clear(&self.db, id, kind)
    }

    pub fn add_epg_source(&self, provider: i64, url: &str, name: Option<&str>) -> Result<i64> {
        let g = self.db.sealed_source(&EpgSourceRow { provider_id: provider, url: url.trim().into(), name: name.map(Into::into), origin: ORIGIN_PLAYLIST.into(), ..Default::default() })?;
        self.db.tx(|c| {
            let priority = c.query_row("SELECT coalesce(max(priority), -1) + 1 FROM epg_source WHERE providerId = ?", [provider], |r| r.get(0))?;
            EpgSourceRow { priority, ..g }.insert(c)
        })
    }
    pub fn remove_epg_source(&self, id: i64) -> Result<()> {
        self.db.tx(|c| {
            for sql in ["DELETE FROM programme WHERE sourceId = ?", "DELETE FROM epg_link WHERE sourceId = ?", "DELETE FROM epg_source WHERE id = ?"] { c.execute(sql, [id])?; }
            Ok(())
        })
    }

    fn lock_for(&self, id: i64) -> Arc<Mutex<()>> { self.locks.lock().unwrap().entry(id).or_default().clone() }

    /// Updates a playlist, after any update of it already running. It counts as updated once its last kind was loaded.
    pub fn sync_now(&self, id: i64, o: &SyncOptions, on: &mut dyn FnMut(Stage)) -> Result<SyncResult> {
        let lock = self.lock_for(id);
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        let p = self.db.provider(id)?.ok_or(Error::Cancelled)?;
        let o = &SyncOptions { since: p.last_sync.map(|t| t - OVERLAP_MS), ..o.clone() };
        let r = sync::sync(&self.db, id, &*self.source_for(&p), o, &mut |s| { self.syncing.lock().unwrap().insert(id, s.clone()); on(s); });
        self.syncing.lock().unwrap().remove(&id);
        let r = r?;
        if !o.skip.contains(&Kind::Series) { self.db.tx(|c| c.execute("UPDATE provider SET lastSync = ? WHERE id = ?", [now_ms(), id]))?; }
        self.resume_checked.lock().unwrap().remove(&id);
        self.import_resume(id);
        Ok(r)
    }

    /// What a media server says is part-watched, put into Continue Watching; a newer place of ours stays. At most every five minutes a playlist. True when something was written.
    pub fn import_resume(&self, id: i64) -> bool {
        let Ok(Some(p)) = self.db.provider(id) else { return false };
        if !p.r#type.media_server() { return false; }
        let now = now_ms();
        if self.resume_checked.lock().unwrap().insert(id, now).is_some_and(|t| now - t < RESUME_GAP_MS) { return false; }
        let put = |l: Vec<ResumePoint>| self.db.tx(|c| {
            let mut new = false;
            for r in &l {
                let table = if r.kind == Kind::Movie { "movie" } else { "series" };
                let Some(item) = one(c, &format!("SELECT id FROM {table} WHERE providerId = ? AND remoteId = ?"), params![id, r.remote_id], |x| x.get::<_, i64>(0))? else { continue };
                let ours = one(c, "SELECT updatedAt FROM progress WHERE providerId = ? AND kind = ? AND itemId = ? AND episode = ?", params![id, r.kind, item, r.episode], |x| x.get::<_, i64>(0))?;
                if ours.is_some_and(|t| t >= r.at) { continue; }
                ProgressRow { provider_id: id, kind: r.kind, item_id: item, position_ms: r.position_ms, duration_ms: r.duration_ms, updated_at: r.at, completed: false, episode: r.episode.clone() }.insert(c)?;
                new = true;
            }
            Ok(new)
        });
        match self.source_for(&p).resume_points().and_then(put) { Ok(new) => new, Err(e) => { log::warn!("a media server's part-watched titles weren't read: {e}"); false } }
    }
    /// Tells a media server where a title was left; `episode` "" for a film or a whole series. Other playlists hear nothing.
    pub fn report(&self, id: i64, kind: Kind, item: i64, episode: &str, position_ms: i64, duration_ms: i64, watched: bool) {
        let told = || -> Result<()> {
            let Some(p) = self.db.provider(id)?.filter(|p| p.r#type.media_server()) else { return Ok(()) };
            let table = if kind == Kind::Movie { "movie" } else { "series" };
            let Some((remote_id, title, poster)) = self.db.read(|c| one(c, &format!("SELECT remoteId, name, poster FROM {table} WHERE id = ?"), [item], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))))? else { return Ok(()) };
            self.source_for(&p).report(&Report { kind, remote_id, episode: episode.into(), position_ms, duration_ms, watched, title, poster })
        };
        if let Err(e) = told() { log::warn!("a media server wasn't told where a title was left: {e}"); }
    }
    /// Subtitle files a server keeps beside a title, ready to open.
    pub fn side_subtitles(&self, id: i64, remote_id: &str) -> Result<Vec<SideSubtitle>> {
        let Some(p) = self.db.provider(id)?.filter(|p| p.r#type.media_server()) else { return Ok(vec![]) };
        Ok(self.source_for(&p).subtitles(remote_id)?.into_iter().map(|s| SideSubtitle { url: crate::secrets::with_login(&s.url, p.login().as_ref()), ..s }).collect())
    }
    /// Updates a playlist last updated `hours` ago or longer. None: it wasn't due.
    pub fn sync_if_stale(&self, id: i64, hours: i64, o: &SyncOptions, on: &mut dyn FnMut(Stage)) -> Result<Option<SyncResult>> {
        let Some(p) = self.db.provider(id)? else { return Ok(None) };
        if p.last_sync.is_some_and(|t| now_ms() - t < hours * 3_600_000) { return Ok(None); }
        self.sync_now(id, o, on).map(Some)
    }
    /// How far each running update is, by playlist.
    pub fn syncing(&self) -> HashMap<i64, Stage> { self.syncing.lock().unwrap().clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::{tempfile_dir::Dir, test_db}, sync::tests::{Fake, channel, channels, exec, live}};
    use std::sync::mpsc;

    /// Its guide address carries the password, as an Xtream one does.
    fn setup(make: impl Fn(&ProviderRow) -> Box<dyn PlaylistSource> + Send + Sync + 'static) -> (Dir, Providers) {
        let (d, db) = test_db();
        (d, Providers { make: Some(Box::new(make)), ..Providers::new(Arc::new(db), Arc::new(Http::new())) })
    }
    fn fake() -> (Dir, Providers) { setup(|p| Box::new(Fake { epg: vec![format!("http://h/xmltv.php?password={}", p.password.as_deref().unwrap_or(""))], live_cats: vec![live("5", "UK")], channels: vec![channel("1", "One")], ..Default::default() })) }
    fn list(name: &str) -> ProviderRow { ProviderRow { name: name.into(), r#type: ProviderType::M3u, url: format!("http://{name}/list.m3u"), epg_override_urls: format!("http://e/{name}.xml"), enabled: true, merge_on: true, ..Default::default() } }
    fn urls(r: &Providers, p: i64) -> Vec<String> { r.db.epg_sources(p).unwrap().into_iter().map(|e| e.url).collect() }
    fn count(r: &Providers, sql: &str) -> i64 { r.db.read(|c| c.query_row(sql, [], |r| r.get(0))).unwrap() }
    /// One channel, a favourite, a watch position and a programme on its first guide.
    fn fill(r: &Providers, p: i64) {
        exec(&r.db, &format!("INSERT INTO channel(providerId, remoteId, name, hidden, streamUrl) VALUES({p}, '1', 'C', 0, 'http://h/{p}');
            INSERT INTO favourite(providerId, kind, itemId, addedAt) SELECT {p}, 'LIVE', id, 1 FROM channel WHERE providerId = {p};
            INSERT INTO progress(providerId, kind, itemId, positionMs, durationMs, updatedAt, completed, episode) VALUES({p}, 'MOVIE', 9, 1, 2, 3, 0, '');
            INSERT INTO programme(sourceId, epgChannelKey, start, stop, title) SELECT id, id || '|x', 0, 1, 't' FROM epg_source WHERE providerId = {p} ORDER BY priority LIMIT 1"));
    }

    #[test] fn adding_gives_guides_rules_and_makes_the_first_one_active() {
        let (_d, r) = fake();
        let a = r.add(&list("a")).unwrap();
        let b = r.add(&ProviderRow { epg_override_urls: String::new(), password: Some("pw".into()), ..list("b") }).unwrap();
        assert_eq!((urls(&r, a), urls(&r, b)), (vec!["http://e/a.xml".to_string()], vec!["http://h/xmltv.php?password=pw".to_string()]));
        assert_eq!(r.active().unwrap(), Some(a));
        let rules = r.db.read(|c| all(c, "SELECT * FROM name_rule WHERE providerId = ? ORDER BY ruleOrder", [b], NameRuleRow::from_row)).unwrap();
        assert_eq!(rules.iter().map(|r| (r.pattern.as_str(), r.enabled, r.r#type)).collect::<Vec<_>>(), BuiltinRule::ALL.iter().map(|b| (b.name(), true, NameRuleType::Builtin)).collect::<Vec<_>>());
    }
    #[test] fn removing_takes_everything_and_another_becomes_active() {
        let (_d, r) = fake();
        let (a, b) = (r.add(&list("a")).unwrap(), r.add(&list("b")).unwrap());
        fill(&r, a); fill(&r, b);
        exec(&r.db, &format!("UPDATE channel SET mergedInto = (SELECT id FROM channel WHERE providerId = {a}) WHERE providerId = {b}"));
        r.remove(a).unwrap();
        for t in ["favourite", "progress", "channel", "programme", "epg_source"] { assert_eq!(count(&r, &format!("SELECT count(*) FROM {t}")), 1, "{t}"); }
        assert_eq!(r.active().unwrap(), Some(b));
        assert_eq!(channels(&r.db, b)[0].merged_into, None);
        r.remove(b).unwrap();
        assert_eq!((r.active().unwrap(), r.db.providers().unwrap().len()), (None, 0));
    }
    #[test] fn removing_the_one_in_use_skips_those_switched_off() {
        let (_d, r) = fake();
        let a = r.add(&list("a")).unwrap();
        r.add(&ProviderRow { enabled: false, ..list("b") }).unwrap();
        let c = r.add(&list("c")).unwrap();
        r.remove(a).unwrap();
        assert_eq!(r.active().unwrap(), Some(c));
    }
    #[test] fn one_without_live_tv_is_not_active_beside_one_with() {
        let (_d, r) = fake();
        let (a, b) = (r.add(&list("a")).unwrap(), r.add(&list("b")).unwrap());
        r.set_active(a).unwrap();
        exec(&r.db, &format!("UPDATE provider SET contentOff = 'LIVE' WHERE id = {a}"));
        assert_eq!(r.active().unwrap(), Some(b));
        exec(&r.db, "UPDATE provider SET contentOff = 'LIVE'");
        assert_eq!(r.active().unwrap(), Some(a)); // none has any: the chosen one
        exec(&r.db, "UPDATE provider SET contentOff = ''");
        assert_eq!(r.active().unwrap(), Some(a)); // no channels in either yet
        fill(&r, b);
        assert_eq!(r.active().unwrap(), Some(b));
    }
    #[test] fn in_use_is_the_active_one_then_the_others_in_your_order() {
        let (_d, r) = fake();
        let l: Vec<i64> = ["a", "b", "c", "d"].map(|n| r.add(&ProviderRow { enabled: n != "d", ..list(n) }).unwrap()).into();
        assert_eq!(r.in_use(l[1], Kind::Live).unwrap(), [l[1], l[0], l[2]]);
        r.db.set_state("playlistOrder", Some(&format!("{},{}", l[2], l[0]))).unwrap();
        assert_eq!(r.in_use(l[1], Kind::Live).unwrap(), [l[1], l[2], l[0]]);
        exec(&r.db, "UPDATE provider SET contentOff = 'MOVIE' WHERE name = 'c'");
        assert_eq!(r.in_use(l[1], Kind::Movie).unwrap(), [l[1], l[0]]);
    }
    #[test] fn a_new_login_keeps_the_channels_and_moves_its_own_guide() {
        let (_d, r) = fake();
        let a = r.add(&ProviderRow { epg_override_urls: String::new(), password: Some("old".into()), ..list("a") }).unwrap();
        fill(&r, a);
        r.add_epg_source(a, "http://own/guide.xml", Some("Mine")).unwrap();
        exec(&r.db, "UPDATE epg_source SET offsetMinutes = 60 WHERE priority = 0");
        let before = r.db.epg_sources(a).unwrap();
        assert_eq!((before[1].priority, before[1].name.as_deref()), (1, Some("Mine")));
        r.update(&ProviderRow { password: Some("new".into()), user_agent: Some("VLC".into()), ..r.db.provider(a).unwrap().unwrap() }).unwrap();
        let after = r.db.epg_sources(a).unwrap();
        assert_eq!(urls(&r, a), ["http://h/xmltv.php?password=new", "http://own/guide.xml"]);
        assert_eq!((after[0].id, after[0].offset_minutes, after[1].id), (before[0].id, 60, before[1].id));
        assert_eq!(r.db.provider(a).unwrap().unwrap().user_agent.as_deref(), Some("VLC"));
        assert_eq!((channels(&r.db, a).len(), count(&r, "SELECT count(*) FROM favourite")), (1, 1));
        assert_eq!(r.update(&ProviderRow { id: 99, ..list("gone") }), Err(Error::Cancelled));
        assert_eq!(r.db.providers().unwrap().len(), 1);
    }
    #[test] fn removing_a_guide_takes_its_programmes_and_links() {
        let (_d, r) = fake();
        let a = r.add(&list("a")).unwrap();
        fill(&r, a);
        let second = r.add_epg_source(a, "http://e/second.xml", None).unwrap();
        let first = r.db.epg_sources(a).unwrap()[0].id;
        exec(&r.db, &format!("INSERT INTO epg_link(channelId, sourceId, xmltvId, manual) SELECT id, {first}, 'x', 1 FROM channel"));
        r.remove_epg_source(first).unwrap();
        assert_eq!(r.db.epg_sources(a).unwrap().iter().map(|e| e.id).collect::<Vec<_>>(), [second]);
        assert_eq!((count(&r, "SELECT count(*) FROM programme"), count(&r, "SELECT count(*) FROM epg_link")), (0, 0));
    }
    #[test] fn an_update_is_dated_and_only_done_when_due() {
        let (_d, r) = fake();
        let a = r.add(&list("a")).unwrap();
        let films = SyncOptions { skip: vec![Kind::Series], ..Default::default() };
        r.sync_now(a, &films, &mut |_| ()).unwrap();
        assert_eq!(r.db.provider(a).unwrap().unwrap().last_sync, None); // its last kind is still to come
        let (o, mut seen) = (SyncOptions::default(), vec![]);
        assert_eq!(r.sync_if_stale(a, 24, &o, &mut |_| seen.push(r.syncing().contains_key(&a))).unwrap().unwrap().channels, 1);
        assert!(!seen.is_empty() && seen.iter().all(|s| *s) && r.syncing().is_empty());
        assert_eq!(r.sync_if_stale(a, 24, &o, &mut |_| ()).unwrap(), None);
        exec(&r.db, "UPDATE provider SET lastSync = lastSync - 24 * 3600000");
        assert!(r.sync_if_stale(a, 24, &o, &mut |_| ()).unwrap().is_some());
        r.stop_loading(a, Kind::Live).unwrap();
        assert!(channels(&r.db, a).is_empty());
        assert!(!r.db.provider(a).unwrap().unwrap().loads(Kind::Live));
    }
    // An update stuck on its server doesn't hold up the delete.
    #[test] fn removing_does_not_wait_for_an_update() {
        struct Stuck(Mutex<mpsc::Receiver<()>>, Fake);
        impl PlaylistSource for Stuck {
            fn live_categories(&self) -> Result<Vec<Category>> { let _ = self.0.lock().unwrap().recv(); self.1.live_categories() }
            fn live_channels(&self) -> Result<Vec<Channel>> { self.1.live_channels() }
            fn vod_categories(&self) -> Result<Vec<Category>> { Ok(vec![]) }
            fn movies(&self, _: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { Ok(vec![]) }
            fn movie_detail(&self, _: &str) -> Result<MovieDetail> { unreachable!() }
            fn series_categories(&self) -> Result<Vec<Category>> { Ok(vec![]) }
            fn series(&self, _: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { Ok(vec![]) }
            fn series_detail(&self, _: &str) -> Result<SeriesDetail> { unreachable!() }
            fn epg_urls(&self) -> Vec<String> { vec![] }
        }
        let (go, wait) = mpsc::channel();
        let wait = Mutex::new(Some(wait));
        let (_d, r) = setup(move |_| match wait.lock().unwrap().take() { Some(w) => Box::new(Stuck(Mutex::new(w), Fake { live_cats: vec![live("5", "UK")], channels: vec![channel("1", "A")], ..Default::default() })), None => Box::new(Fake::default()) });
        let a = r.add(&list("a")).unwrap();
        let (started, begun) = mpsc::channel();
        std::thread::scope(|s| {
            let r = &r;
            let job = s.spawn(move || r.sync_now(a, &Default::default(), &mut |_| { let _ = started.send(()); }));
            begun.recv().unwrap();
            r.remove(a).unwrap();
            assert!(r.db.provider(a).unwrap().is_none());
            go.send(()).unwrap();
            assert_eq!(job.join().unwrap(), Err(Error::Cancelled));
        });
        assert_eq!(count(&r, "SELECT count(*) FROM channel"), 0);
    }
    #[test] fn an_m3u_login_is_not_saved_in_its_links_but_is_played_with() {
        let server = crate::http::testing::Server::new(|_, _| "#EXTM3U\n#EXTINF:-1 group-title=\"UK\",One\nhttp://h/live/jo/s3cret/1.ts\n".into());
        let (_d, db) = test_db();
        let r = Providers::new(Arc::new(db), Arc::new(Http::new()));
        let a = r.add(&ProviderRow { url: format!("{}/get.php?username=jo&password=s3cret&type=m3u_plus", server.base), epg_override_urls: String::new(), user_agent: Some("VLC".into()), ..list("a") }).unwrap();
        r.sync_now(a, &Default::default(), &mut |_| ()).unwrap();
        assert!(!channels(&r.db, a)[0].remote_id.contains("s3cret"));
        let saved = channels(&r.db, a).remove(0).stream_url;
        assert_eq!(saved, "http://h/live/~iptvu~/~iptvp~/1.ts");
        assert_eq!(r.play(a, &saved).unwrap().url, "http://h/live/jo/s3cret/1.ts");
        assert!(!r.sync_now(a, &Default::default(), &mut |_| ()).unwrap().channels_changed);
    }
    #[test] fn each_type_has_its_source() {
        let (_d, db) = test_db();
        let r = Providers::new(Arc::new(db), Arc::new(Http::new()));
        let of = |t: ProviderType| r.source_for(&ProviderRow { id: 1, r#type: t, url: "http://h:80".into(), username: Some("u".into()), password: Some("p".into()), ..Default::default() }).epg_urls();
        assert!(of(ProviderType::Xtream)[0].contains("xmltv.php"));
        assert_eq!(of(ProviderType::Dispatcharr), ["http://h/output/epg"]);
        assert!(of(ProviderType::M3u).is_empty() && of(ProviderType::Stalker).is_empty());
        assert_eq!(r.device_id(), r.device_id());
    }
    #[test] fn a_servers_place_in_a_title_counts_until_ours_is_newer() {
        struct S(Fake, Arc<Mutex<(Vec<ResumePoint>, Vec<Report>)>>);
        impl PlaylistSource for S {
            fn live_categories(&self) -> Result<Vec<Category>> { Ok(vec![]) }
            fn live_channels(&self) -> Result<Vec<Channel>> { Ok(vec![]) }
            fn vod_categories(&self) -> Result<Vec<Category>> { self.0.vod_categories() }
            fn movies(&self, a: &mut dyn FnMut(&[Movie])) -> Result<Vec<Movie>> { self.0.movies(a) }
            fn movie_detail(&self, _: &str) -> Result<MovieDetail> { unreachable!() }
            fn series_categories(&self) -> Result<Vec<Category>> { Ok(vec![]) }
            fn series(&self, _: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { Ok(vec![]) }
            fn series_detail(&self, _: &str) -> Result<SeriesDetail> { unreachable!() }
            fn epg_urls(&self) -> Vec<String> { vec![] }
            fn resume_points(&self) -> Result<Vec<ResumePoint>> { Ok(self.1.lock().unwrap().0.clone()) }
            fn report(&self, r: &Report) -> Result<()> { self.1.lock().unwrap().1.push(r.clone()); Ok(()) }
        }
        use crate::sync::tests::{cat, film, movies};
        let at = |id: &str, position_ms, at| ResumePoint { kind: Kind::Movie, remote_id: id.into(), episode: String::new(), position_ms, duration_ms: 600_000, at };
        let said = Arc::new(Mutex::new((vec![at("a", 60_000, 1_000), at("gone", 1, 3)], vec![])));
        let s = said.clone();
        let (_d, r) = setup(move |_| Box::new(S(Fake { vod_cats: vec![cat(Kind::Movie, "1", "Films")], movies: vec![film("a", "A"), film("b", "B")], ..Default::default() }, s.clone())));
        let p = r.add(&ProviderRow { r#type: ProviderType::Plex, ..list("plex") }).unwrap();
        r.sync_now(p, &Default::default(), &mut |_| ()).unwrap();
        let places = || crate::lists::progress(&r.db, p).unwrap().iter().map(|x| (x.item_id, x.position_ms)).collect::<Vec<_>>();
        let a = movies(&r.db, p)[0].id;
        assert_eq!(places(), [(a, 60_000)]);
        exec(&r.db, "UPDATE progress SET positionMs = 90000, updatedAt = 5000"); // watched further here, later
        said.lock().unwrap().0 = vec![at("a", 70_000, 2_000)];
        r.resume_checked.lock().unwrap().clear();
        r.import_resume(p);
        assert_eq!(places(), [(a, 90_000)]);
        said.lock().unwrap().0 = vec![at("a", 80_000, 9_000)];
        r.import_resume(p); // asked a moment ago
        assert_eq!(places(), [(a, 90_000)]);
        r.report(p, Kind::Movie, a, "", 90_000, 600_000, false);
        assert_eq!(said.lock().unwrap().1, [Report { kind: Kind::Movie, remote_id: "a".into(), episode: "".into(), position_ms: 90_000, duration_ms: 600_000, watched: false, title: "A".into(), poster: None }]);
        let m = r.add(&list("m")).unwrap();
        r.report(m, Kind::Movie, a, "", 90_000, 600_000, false);
        assert_eq!(said.lock().unwrap().1.len(), 1);
    }
    #[test] fn a_media_server_is_only_in_use_when_alone() {
        let (_d, r) = setup(|_| Box::new(Fake::default()));
        let plex = r.add(&ProviderRow { r#type: ProviderType::Plex, ..list("Aplex") }).unwrap();
        assert_eq!(r.active().unwrap(), Some(plex));
        let tv = r.add(&list("b")).unwrap();
        r.set_active(plex).unwrap();
        assert_eq!(r.active().unwrap(), Some(tv));
    }
}
