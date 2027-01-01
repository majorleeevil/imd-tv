//! What a TV box, iPhone or iPad following this computer copies: 1.5's `syncSnapshot`.
use super::{file::*, restore::{address, history, login_of}};
use crate::{Result, db::{all, rows::*}, follow::protocol::{SLogin, Snapshot}, model::*, providers::Providers, secrets::{m3u_login, url_holds_any, with_login}, settings::Settings};
use rusqlite::{Connection, Row};
use serde_json::Value;
use std::collections::HashMap;

/// Folders, programs and keys of this computer: no other box has them.
const OWN: [&str; 4] = ["shortcuts", "recordDir", "liveDir", "externalPlayerPath"];

/// `with_progress`: for a follower from before 1.3, which doesn't ask for the watch history.
pub fn snapshot(providers: &Providers, s: &Settings, with_progress: bool) -> Result<Snapshot> {
    let db = &providers.db;
    let list = db.providers()?;
    let at = |id: i64| list.iter().position(|p| p.id == id).map(|i| i as i64);
    let watched = if with_progress { history(db, 0)? } else { vec![] };
    let mut playlists = Vec::new();
    for p in &list {
        let mut b = playlist(providers, p)?;
        if let Some(h) = watched.iter().find(|h| h.r#type == b.r#type && h.url == b.url && h.username == login_of(p)) { b.progress = h.progress.clone(); }
        playlists.push(b);
    }
    let m3u: HashMap<i64, _> = list.iter().filter(|p| p.r#type == ProviderType::M3u).filter_map(|p| Some((p.id, m3u_login(&p.url)?))).collect();
    let cross_merges = db.read(|c| all(c, "SELECT m.providerId, m.remoteId, h.providerId, h.remoteId FROM channel m JOIN channel h ON h.id = m.mergedInto WHERE m.providerId != h.providerId AND m.mergedAuto = 0 ORDER BY m.id",
        [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?))))?
        .into_iter().filter_map(|(from, member, to, head)| Some(BCrossMerge { from: at(from)?, member: with_login(&member, m3u.get(&from)), to: at(to)?, head: with_login(&head, m3u.get(&to)) })).collect();
    let mut settings = match serde_json::to_value(s)? { Value::Object(m) => m, _ => Default::default() };
    // A follower reads a missing one as `playlistUpdateHours`, from when they were one setting.
    settings.insert("serverUpdateHours".into(), s.num("serverUpdateHours").into());
    for k in OWN { settings.remove(k); }
    Ok(Snapshot {
        backup: Backup { version: BACKUP_VERSION, playlists, settings, cross_merges, playlist_order: providers.in_order()?.iter().filter_map(|p| at(p.id)).collect() },
        logins: list.iter().map(|p| if p.r#type == ProviderType::M3u { m3u.get(&p.id).map(|l| SLogin { username: l.username.clone(), password: l.password.clone() }) }
            else { p.username.clone().map(|username| SLogin { username, password: p.password.clone().unwrap_or_default() }) }).collect(),
        active: providers.active()?.and_then(at),
    })
}

fn playlist(providers: &Providers, p: &ProviderRow) -> Result<BPlaylist> {
    let db = &providers.db;
    // A box keeps the login inside an M3U entry's id; here it is stand-ins.
    let m3u = if p.r#type == ProviderType::M3u { m3u_login(&p.url) } else { None };
    let theirs = |s: String| with_login(&s, m3u.as_ref());
    let own = providers.source_for(p).epg_urls();
    let secrets: Vec<&str> = [p.username.as_deref(), p.password.as_deref(), m3u.as_ref().map(|l| l.username.as_str()), m3u.as_ref().map(|l| l.password.as_str())].into_iter().flatten().filter(|s| !s.trim().is_empty()).collect();
    let sources = db.epg_sources(p.id)?;
    let web = |l: Option<String>| l.filter(|l| l.starts_with("http://") || l.starts_with("https://"));
    let id = p.id;
    db.read(|c| {
        fn list<T>(c: &Connection, sql: &str, id: i64, f: impl FnMut(&Row) -> rusqlite::Result<T>) -> rusqlite::Result<Vec<T>> { all(c, sql, [id], f) }
        let channels = |and: &str| list(c, &format!("SELECT remoteId FROM channel WHERE providerId = ? AND {and} ORDER BY id"), id, |r| Ok(theirs(r.get(0)?)));
        let mut channel_order: Vec<BChannelOrder> = vec![];
        for (category, channel) in list(c, "SELECT k.remoteId, ch.remoteId FROM channel ch JOIN category k ON k.id = ch.categoryId WHERE ch.providerId = ? AND ch.sortOrder IS NOT NULL AND k.kind = 'LIVE' ORDER BY k.id, ch.sortOrder, ch.id", id,
            |r| Ok((r.get::<_, String>(0)?, theirs(r.get(1)?))))? {
            match channel_order.last_mut().filter(|o| o.category == category) { Some(o) => o.channels.push(channel), None => channel_order.push(BChannelOrder { category, channels: vec![channel] }) }
        }
        let mut groups = vec![];
        for g in list(c, "SELECT * FROM custom_group WHERE providerId = ? ORDER BY sortOrder, name, id", id, CustomGroupRow::from_row)? {
            groups.push(BGroup { channels: list(c, "SELECT ch.remoteId FROM custom_group_channel g JOIN channel ch ON ch.id = g.channelId WHERE g.groupId = ? ORDER BY g.sortOrder, ch.id", g.id, |r| Ok(theirs(r.get(0)?)))?,
                name: g.name, sort_order: g.sort_order, placement: g.placement.name().into(), sort_by: Some(g.sort_by.name().into()) });
        }
        let mut favourites = vec![];
        for (kind, table) in [(Kind::Live, "channel"), (Kind::Movie, "movie"), (Kind::Series, "series")] {
            favourites.extend(list(c, &format!("SELECT t.remoteId FROM favourite f JOIN {table} t ON t.id = f.itemId WHERE f.providerId = ? AND f.kind = '{}' ORDER BY f.addedAt DESC, f.itemId", kind.name()), id,
                |r| Ok(BFavourite { kind: kind.name().into(), remote_id: theirs(r.get(0)?) }))?);
        }
        // Hand-picked guides by address ("own:N" for the playlist's own); one whose address holds a login is left out.
        let guide_links = list(c, "SELECT ch.remoteId, l.sourceId, l.xmltvId FROM epg_link l JOIN channel ch ON ch.id = l.channelId WHERE ch.providerId = ? AND l.manual = 1 ORDER BY ch.id", id, |r| Ok((theirs(r.get(0)?), r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?
            .into_iter().filter_map(|(channel, source, xmltv_id)| {
                if xmltv_id.is_empty() { return Some(BGuideLink { channel, source: String::new(), xmltv_id }); }
                let url = &sources.iter().find(|s| s.id == source)?.url;
                let source = match own.iter().position(|o| o == url) { Some(i) => format!("own:{i}"), None if url_holds_any(url, &secrets) => return None, None => url.clone() };
                Some(BGuideLink { channel, source, xmltv_id })
            }).collect();
        Ok(BPlaylist {
            name: p.name.clone(), r#type: p.r#type.name().into(), url: address(p), user_agent: p.user_agent.clone(), stream_format: p.stream_format.name().into(), name_strip: p.name_strip.clone(),
            epg_sources: sources.iter().filter(|s| s.origin == ORIGIN_PLAYLIST && (own.contains(&s.url) || !url_holds_any(&s.url, &secrets)))
                .map(|s| BEpgSource { url: (!own.contains(&s.url)).then(|| s.url.clone()), name: s.name.clone(), priority: s.priority, offset_minutes: s.offset_minutes }).collect(),
            categories: list(c, "SELECT * FROM category WHERE providerId = ? ORDER BY id", id, CategoryRow::from_row)?.into_iter()
                .map(|k| BCategory { kind: k.kind.name().into(), remote_id: k.remote_id, hidden: k.hidden, sort_order: k.sort_order, pinned: k.pinned, sort_by: Some(k.sort_by.name().into()), parental_lock: k.parental_lock, custom_name: k.custom_name }).collect(),
            groups, favourites, category_strip: p.category_strip.clone(), progress: vec![], channel_order, content_off: p.content_off.clone(), enabled: p.enabled,
            channel_numbers: list(c, "SELECT remoteId, customNumber FROM channel WHERE providerId = ? AND customNumber IS NOT NULL ORDER BY id", id, |r| Ok(BChannelNumber { channel: theirs(r.get(0)?), number: r.get(1)? }))?,
            locked_channels: channels("parentalLock = 1")?, hidden_channels: channels("hidden = 1")?,
            moved_channels: list(c, "SELECT ch.remoteId, k.remoteId FROM channel ch JOIN category k ON k.id = ch.categoryId WHERE ch.providerId = ? AND ch.movedFrom IS NOT NULL AND k.kind = 'LIVE' ORDER BY ch.id", id, |r| Ok(BMove { channel: theirs(r.get(0)?), category: r.get(1)? }))?,
            channel_edits: list(c, "SELECT remoteId, customName, epgOffsetMinutes, customLogo FROM channel WHERE providerId = ? AND (customName IS NOT NULL OR epgOffsetMinutes IS NOT NULL OR customLogo IS NOT NULL) ORDER BY id", id,
                |r| Ok(BChannelEdit { channel: theirs(r.get(0)?), name: r.get(1)?, offset_minutes: r.get(2)?, logo: web(r.get(3)?) }))?.into_iter().filter(|e| e.name.is_some() || e.offset_minutes.is_some() || e.logo.is_some()).collect(),
            merges: list(c, "SELECT m.remoteId, h.remoteId FROM channel m JOIN channel h ON h.id = m.mergedInto WHERE m.providerId = ? AND h.providerId = m.providerId AND m.mergedAuto = 0 ORDER BY m.id", id, |r| Ok(BMerge { member: theirs(r.get(0)?), head: theirs(r.get(1)?) }))?,
            merge_on: p.merge_on, catch_up_offset_minutes: p.catch_up_offset_minutes, guide_links, username: None, password: None,
        })
    })
}
