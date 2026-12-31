//! Making this computer match a backup or a TV box's snapshot, and the watch history a follower shares.
//! Playlists, channels and titles are found by remote id, never by row id.
use crate::{Error, Result, backup::file::*, db::{CHUNK, Db, all, marks, rows::*}, follow::protocol::{SHistory, SRecent, Snapshot}, merge::{self, MergeOptions}, model::*, providers::Providers,
    secrets::{Login, m3u_backup_url, m3u_login, with_login, without_login}, settings::Settings, sync::{Stage, SyncOptions}};
use rusqlite::{Connection, params, params_from_iter};
use std::collections::{HashMap, HashSet};

/// What a restore or a copy from a TV box did.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Restored {
    /// For the app to save.
    pub settings: Settings,
    /// Categories, channels, favourites and so on put in place, and those the playlist no longer has.
    pub applied: usize,
    pub skipped: usize,
    /// Playlists that couldn't be downloaded or saved, each with why.
    pub failed: Vec<String>,
    /// Playlists of a type this app can't load, by name.
    pub unsupported: Vec<String>,
    /// Playlists left out until their login is typed: place in the backup and name.
    pub need_login: Vec<(usize, String)>,
    /// New playlists: they need a guide import.
    pub added: Vec<i64>,
    /// Something the guide matcher reads changed, so channels need matching again.
    pub guide_changed: bool,
}

/// Settings that depend on the machine (its storage, sound and speed), so a follower keeps its own.
/// Channels kept under Recently watched, a playlist.
const RECENT_CAP: i64 = 8;
/// Settings that would be dropped: see below.
const OWN_WHEN_FOLLOWING: [&str; 3] = ["timeshiftMinutes", "bufferSeconds", "audioDelayMs"];

/// Every playlist of `backup`, then its settings. `logins`: what was typed, by place in the backup. `on` names the playlist being loaded.
/// One whose login is neither in the file, typed nor already here is left out, as is one of a type this app can't load.
pub fn restore(db: &Db, providers: &Providers, backup: &Backup, now: &Settings, logins: &HashMap<usize, Login>, o: &SyncOptions, on: &mut dyn FnMut(&str, Stage)) -> Result<Restored> {
    let before = ids(db)?;
    let guides = guide_inputs(db, now)?;
    let (mut r, mut put_in) = (Restored::default(), HashMap::new());
    for (i, b) in backup.playlists.iter().enumerate() {
        if !ProviderType::parse(&b.r#type).is_some_and(|t| !t.media_server()) { r.unsupported.push(b.name.clone()); continue; }
        let login = logins.get(&i).cloned().or_else(|| b.username.as_ref().map(|u| Login::new(u.clone(), b.password.clone().unwrap_or_default())));
        if b.needs_login() && login.is_none() && existing(db, b, None)?.and_then(|p| login_of(&p)).is_none() { r.need_login.push((i, b.name.clone())); continue; }
        put(providers, b, login.as_ref(), false, o, on, &mut r).map(|id| put_in.insert(i, id)).unwrap_or_else(|e| { r.failed.push(format!("{} ({e})", b.name)); None });
    }
    finish(providers, backup, &backup.settings, now, &put_in, &mut r)?;
    // The first one added is in use, and may be one the backup has switched off.
    let list = db.providers()?;
    if let Some(active) = providers.active()? && list.iter().any(|p| p.id == active && !p.enabled) && let Some(p) = list.iter().find(|p| p.enabled) { providers.set_active(p.id)?; }
    r.added = ids(db)?.into_iter().filter(|id| !before.contains(id)).collect();
    r.guide_changed = guide_inputs(db, &r.settings)? != guides;
    Ok(r)
}

/// A follower's copy: playlists already here keep their catalogue, what was set on them is replaced, and ones the box lacks are removed.
pub(crate) fn mirror(db: &Db, providers: &Providers, s: &Snapshot, now: &Settings, o: &SyncOptions, on: &mut dyn FnMut(&str, Stage)) -> Result<Restored> {
    let before = ids(db)?;
    let guides = guide_inputs(db, now)?;
    let was_active = providers.active()?;
    let (mut r, mut put_in) = (Restored::default(), HashMap::new());
    for (i, b) in s.backup.playlists.iter().enumerate() {
        if !ProviderType::parse(&b.r#type).is_some_and(|t| !t.media_server()) { r.unsupported.push(b.name.clone()); continue; }
        let login = s.logins.get(i).and_then(Option::as_ref).map(|l| Login::new(l.username.clone(), l.password.clone()));
        match put(providers, b, login.as_ref(), true, o, on, &mut r) { Ok(id) => { put_in.insert(i, id); } Err(e) => {
            r.failed.push(format!("{} ({e})", b.name));
            // What is here of it stays: the box has it, only the download failed.
            if let Some(p) = existing(db, b, login.as_ref().map(|l| l.username.as_str()))? { put_in.insert(i, p.id); }
        } }
    }
    let keep: HashSet<i64> = put_in.values().copied().collect();
    // The playlist in use here is going: switch to the box's.
    if !was_active.is_some_and(|a| keep.contains(&a)) && let Some(&id) = s.active.and_then(|a| put_in.get(&usize::try_from(a).ok()?)) { providers.set_active(id)?; }
    // The box doesn't say which media servers it has, so one added here stays.
    for p in db.providers()? { if !keep.contains(&p.id) && !p.r#type.media_server() { providers.remove(p.id)?; } }
    let mut settings = s.backup.settings.clone();
    for k in OWN_WHEN_FOLLOWING { settings.remove(k); }
    finish(providers, &s.backup, &settings, now, &put_in, &mut r)?;
    r.added = ids(db)?.into_iter().filter(|id| !before.contains(id)).collect();
    r.guide_changed = guide_inputs(db, &r.settings)? != guides;
    Ok(r)
}

fn ids(db: &Db) -> Result<Vec<i64>> { db.read(|c| all(c, "SELECT id FROM provider ORDER BY id", [], |r| r.get(0))) }

/// What the guide matcher reads besides the catalogue.
fn guide_inputs(db: &Db, s: &Settings) -> Result<impl PartialEq + use<>> {
    let mut sources = Vec::new();
    for id in ids(db)? {
        let mut l: Vec<(String, i64)> = db.epg_sources(id)?.into_iter().map(|e| (e.url, e.priority)).collect();
        l.sort();
        sources.push((id, l));
    }
    Ok((s.guide_kinds.clone(), s.borrow_sibling_guide, s.guides_off.clone(), sources))
}

pub(crate) fn login_of(p: &ProviderRow) -> Option<String> { if p.r#type == ProviderType::M3u { m3u_login(&p.url).map(|l| l.username) } else { p.username.clone() } }

/// The playlist here that `b` is. One server can hold several logins: given one, only that login's playlist is the same; else the same name, else the first.
fn existing(db: &Db, b: &BPlaylist, username: Option<&str>) -> Result<Option<ProviderRow>> {
    let mut same: Vec<ProviderRow> = db.providers()?.into_iter().filter(|p| p.r#type.name() == b.r#type && (p.url == b.url || m3u_backup_url(&p.url) == b.url)).collect();
    let at = match username { Some(u) => same.iter().position(|p| login_of(p).as_deref() == Some(u)), None => same.iter().position(|p| p.name == b.name).or((!same.is_empty()).then_some(0)) };
    Ok(at.map(|i| same.swap_remove(i)))
}

/// Finds or adds the playlist, downloads it unless a follower already has it, then puts what was set on it.
fn put(providers: &Providers, b: &BPlaylist, login: Option<&Login>, mirror: bool, o: &SyncOptions, on: &mut dyn FnMut(&str, Stage), r: &mut Restored) -> Result<i64> {
    let db = &providers.db;
    let kind = ProviderType::parse(&b.r#type).unwrap_or_default(); // the callers left out unknown ones
    let old = existing(db, b, login.map(|l| l.username.as_str()))?;
    // M3U: the login goes back into the address (it never had separate fields); the others keep it in theirs.
    let in_url = login.filter(|_| kind == ProviderType::M3u);
    let fields = login.filter(|_| kind != ProviderType::M3u);
    let base = old.clone().unwrap_or_else(|| ProviderRow { r#type: kind, merge_on: true, ..Default::default() });
    let row = ProviderRow {
        name: b.name.clone(),
        url: in_url.map(|l| with_login(&b.url, Some(l))).unwrap_or_else(|| old.as_ref().map_or(b.url.clone(), |p| p.url.clone())),
        username: fields.map(|l| l.username.clone()).or(base.username.clone()),
        password: fields.map(|l| l.password.clone()).or(base.password.clone()),
        user_agent: b.user_agent.clone(),
        stream_format: StreamFormat::parse(&b.stream_format).unwrap_or_default(),
        name_strip: b.name_strip.clone(), category_strip: b.category_strip.clone(), content_off: b.content_off.clone(), enabled: b.enabled,
        ..base
    };
    let id = match &old { Some(p) => { providers.update(&row)?; p.id } None => providers.add(&row)? };
    put_guides(providers, id, &b.epg_sources)?;
    let mut loaded = Ok(());
    if !mirror || old.as_ref().is_none_or(|p| p.last_sync.is_none() || p.content_off != b.content_off) { loaded = providers.sync_now(id, o, &mut |s| on(&b.name, s)).map(|_| ()); }
    // Of a new one nothing came: it can be restored again as if this hadn't been.
    if let Err(e) = &loaded && old.is_none() && !db.read(|c| c.query_row("SELECT EXISTS (SELECT 1 FROM category WHERE providerId = ?)", [id], |r| r.get::<_, bool>(0)))? { providers.remove(id)?; return Err(e.clone()); }
    // Even when only part of it loaded: locked and hidden categories must not stay open.
    let (applied, skipped) = apply(providers, id, b, mirror)?;
    r.applied += applied;
    r.skipped += skipped;
    loaded.map(|()| id)
}

/// Guides kept by address keep their id (and imported programmes); the rest are added or removed. Open-source ones are untouched.
fn put_guides(providers: &Providers, id: i64, wanted: &[BEpgSource]) -> Result<()> {
    let db = &providers.db;
    let p = db.provider(id)?.ok_or(Error::Cancelled)?;
    let mut own = providers.source_for(&p).epg_urls().into_iter();
    let mut wanted: Vec<&BEpgSource> = wanted.iter().collect();
    wanted.sort_by_key(|s| s.priority);
    let wanted: Vec<(String, &BEpgSource)> = wanted.into_iter().filter_map(|s| Some((s.url.clone().or_else(|| own.next())?, s))).collect();
    let current: Vec<EpgSourceRow> = db.epg_sources(id)?.into_iter().filter(|c| c.origin == ORIGIN_PLAYLIST).collect();
    for c in current.iter().filter(|c| !wanted.iter().any(|w| w.0 == c.url)) { providers.remove_epg_source(c.id)?; }
    for (url, s) in wanted {
        let row = current.iter().find(|c| c.url == url).cloned().unwrap_or_else(|| EpgSourceRow { provider_id: id, url, origin: ORIGIN_PLAYLIST.into(), ..Default::default() });
        if row.id == 0 { db.save_epg_source(&EpgSourceRow { name: s.name.clone(), priority: s.priority, offset_minutes: s.offset_minutes, ..row })?; }
        // Only these: an import may have finished since the row was read.
        else { db.tx(|c| c.execute("UPDATE epg_source SET name = ?, priority = ?, offsetMinutes = ? WHERE id = ?", params![s.name, s.priority, s.offset_minutes, row.id]))?; }
    }
    Ok(())
}

fn by_remote(c: &Connection, table: &str, provider: i64) -> rusqlite::Result<HashMap<String, i64>> {
    Ok(all(c, &format!("SELECT remoteId, id FROM {table} WHERE providerId = ?"), [provider], |r| Ok((r.get(0)?, r.get(1)?)))?.into_iter().collect())
}
/// Only the named ones: a playlist can have hundreds of thousands of titles.
fn these(c: &Connection, table: &str, provider: i64, wanted: impl Iterator<Item = String>) -> rusqlite::Result<HashMap<String, i64>> {
    let wanted: Vec<String> = wanted.collect::<HashSet<_>>().into_iter().collect();
    let mut out = HashMap::new();
    for l in wanted.chunks(CHUNK) {
        let sql = format!("SELECT remoteId, id FROM {table} WHERE providerId = {provider} AND remoteId IN ({})", marks(l.len()));
        out.extend(all(c, &sql, params_from_iter(l), |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?);
    }
    Ok(out)
}

/// A box keeps the login inside an M3U entry's id; here it is stand-ins.
fn local(remote: &str, m3u: Option<&Login>) -> String { m3u.map_or_else(|| remote.into(), |l| without_login(remote, l)) }

/// How many of `rows` have their title here. `newer_only`: a position saved later here stays.
fn put_progress(c: &Connection, id: i64, rows: &[&BProgress], newer_only: bool, m3u: Option<&Login>) -> rusqlite::Result<usize> {
    let mine: HashMap<(Kind, i64, String), i64> = if !newer_only { HashMap::new() } else {
        all(c, "SELECT kind, itemId, episode, updatedAt FROM progress WHERE providerId = ?", [id], |r| Ok(((r.get(0)?, r.get(1)?, r.get(2)?), r.get(3)?)))?.into_iter().collect()
    };
    let of = |k: Kind| rows.iter().filter(move |b| b.kind == k.name()).map(move |b| local(&b.remote_id, m3u));
    let (movies, series) = (these(c, "movie", id, of(Kind::Movie))?, these(c, "series", id, of(Kind::Series))?);
    let mut found = 0;
    for b in rows {
        let (kind, items) = match Kind::parse(&b.kind) { Some(Kind::Movie) => (Kind::Movie, &movies), Some(Kind::Series) => (Kind::Series, &series), _ => continue };
        let Some(&item) = items.get(&local(&b.remote_id, m3u)) else { continue };
        found += 1;
        let episode = local(&b.episode, m3u);
        if mine.get(&(kind, item, episode.clone())).is_none_or(|&at| b.updated_at > at) {
            ProgressRow { provider_id: id, kind, item_id: item, position_ms: b.position_ms, duration_ms: b.duration_ms, updated_at: b.updated_at, completed: b.completed, episode }.insert(c)?;
        }
    }
    Ok(found)
}

/// What the user set on a playlist, by remote id. Gives how much was applied and how much the playlist no longer has.
fn apply(providers: &Providers, id: i64, b: &BPlaylist, mirror: bool) -> Result<(usize, usize)> {
    let db = &providers.db;
    let p = db.provider(id)?.ok_or(Error::Cancelled)?;
    let m3u = p.login().filter(|_| p.r#type == ProviderType::M3u);
    let m3u = m3u.as_ref();
    // Read before the write below; guide addresses are only needed for hand-picked guides.
    let (own, sources) = if b.guide_links.is_empty() { Default::default() } else {
        (providers.source_for(&p).epg_urls(), db.epg_sources(id)?.into_iter().map(|e| (e.url, e.id)).collect::<HashMap<_, _>>())
    };
    db.tx(|c| {
        if mirror {
            for sql in ["DELETE FROM favourite WHERE providerId = ?", "DELETE FROM custom_group WHERE providerId = ?", "UPDATE channel SET sortOrder = NULL WHERE providerId = ? AND sortOrder IS NOT NULL",
                "UPDATE channel SET categoryId = (SELECT id FROM category WHERE id = movedFrom), movedFrom = NULL, sortOrder = NULL WHERE providerId = ? AND movedFrom IS NOT NULL",
                // Hidden, renamed, numbers, offsets, locks, hand merges: the box's replace them.
                // shortcut: a logo the box drops stays here (it may be a file on this computer), cleared by hand.
                "UPDATE channel SET hidden = 0, customName = NULL, customNumber = NULL, epgOffsetMinutes = NULL, parentalLock = 0, mergedInto = CASE WHEN mergedAuto = 1 THEN mergedInto ELSE NULL END
                 WHERE providerId = ? AND (hidden = 1 OR customName IS NOT NULL OR customNumber IS NOT NULL OR epgOffsetMinutes IS NOT NULL OR parentalLock = 1 OR (mergedInto IS NOT NULL AND mergedAuto = 0))",
                "DELETE FROM epg_link WHERE manual = 1 AND channelId IN (SELECT id FROM channel WHERE providerId = ?)"] { c.execute(sql, [id])?; }
        }
        let (mut applied, mut skipped) = (0, 0);
        let mut count = |found: bool| if found { applied += 1 } else { skipped += 1 };
        let cats: HashMap<(Kind, String), i64> = all(c, "SELECT kind, remoteId, id FROM category WHERE providerId = ?", [id], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?.into_iter().collect();
        let cat = |kind: &str, remote: &str| cats.get(&(Kind::parse(kind)?, remote.to_string())).copied();
        let live = |remote: &str| cat(Kind::Live.name(), remote);
        let mut q = c.prepare_cached("UPDATE category SET hidden = ?, sortOrder = ?, pinned = ?, parentalLock = ?, customName = ?, sortBy = ? WHERE id = ?")?;
        for bc in &b.categories {
            let found = cat(&bc.kind, &bc.remote_id);
            count(found.is_some());
            let Some(row) = found else { continue };
            // A backup from before Sort by: a category with a saved channel order was manual.
            let ordered = bc.kind == Kind::Live.name() && b.channel_order.iter().any(|o| o.category == bc.remote_id);
            let by = bc.sort_by.as_deref().and_then(SortBy::parse).unwrap_or(if ordered { SortBy::Manual } else { SortBy::Playlist });
            q.execute(params![bc.hidden, bc.sort_order, bc.pinned, bc.parental_lock, bc.custom_name, by, row])?;
        }
        let channels = by_remote(c, "channel", id)?;
        let channel = |remote: &str| channels.get(&local(remote, m3u)).copied();
        // One channel, one statement; false when the playlist no longer has it.
        let on = |remote: &str, sql: &str, v: &dyn rusqlite::ToSql| -> rusqlite::Result<bool> {
            let Some(ch) = channel(remote) else { return Ok(false) };
            c.prepare_cached(sql)?.execute(params![ch, v])?;
            Ok(true)
        };
        // Before the order below: moving clears a channel's place.
        for m in &b.moved_channels {
            count(match live(&m.category) { Some(to) => on(&m.channel, "UPDATE channel SET movedFrom = coalesce(movedFrom, categoryId, 0), categoryId = ?2, sortOrder = NULL WHERE id = ?1", &to)?, None => false });
        }
        for o in &b.channel_order {
            let known = live(&o.category).is_some();
            for (i, ch) in o.channels.iter().enumerate() { count(known && on(ch, "UPDATE channel SET sortOrder = ?2 WHERE id = ?1", &(i as i64))?); }
        }
        for n in &b.channel_numbers { count(on(&n.channel, "UPDATE channel SET customNumber = ?2 WHERE id = ?1", &n.number)?); }
        for ch in &b.locked_channels { count(on(ch, "UPDATE channel SET parentalLock = ?2 WHERE id = ?1", &true)?); }
        for ch in &b.hidden_channels { count(on(ch, "UPDATE channel SET hidden = ?2 WHERE id = ?1", &true)?); }
        for e in &b.channel_edits {
            count(on(&e.channel, "UPDATE channel SET customName = coalesce(?2, customName) WHERE id = ?1", &e.name)?);
            on(&e.channel, "UPDATE channel SET epgOffsetMinutes = coalesce(?2, epgOffsetMinutes) WHERE id = ?1", &e.offset_minutes)?;
            on(&e.channel, "UPDATE channel SET customLogo = coalesce(?2, customLogo) WHERE id = ?1", &e.logo)?;
        }
        for g in &b.guide_links {
            // No guide id: removed by hand, so nothing lends it one.
            let source = if g.xmltv_id.is_empty() { Some(0) } else {
                let url = match g.source.strip_prefix("own:") { Some(n) => n.parse::<usize>().ok().and_then(|n| own.get(n)), None => Some(&g.source) };
                // An open-source guide not listed here yet is picked up by a later sync.
                url.and_then(|u| sources.get(u)).copied()
            };
            let link = channel(&g.channel).zip(source);
            count(link.is_some());
            if let Some((channel_id, source_id)) = link { EpgLinkRow { channel_id, source_id, xmltv_id: g.xmltv_id.clone(), manual: true, ..Default::default() }.insert(c)?; }
        }
        for m in &b.merges {
            count(match channel(&m.head) { Some(head) => on(&m.member, "UPDATE channel SET mergedInto = ?2, mergedAuto = 0 WHERE id = ?1", &head)?, None => false });
        }
        merge::refresh_heads(c)?; // merges above, or hand merges a mirror cleared
        c.execute("UPDATE provider SET mergeOn = ?, catchUpOffsetMinutes = ? WHERE id = ?", params![b.merge_on, b.catch_up_offset_minutes, id])?;

        let groups: HashMap<String, i64> = all(c, "SELECT name, id FROM custom_group WHERE providerId = ? ORDER BY sortOrder, name", [id], |r| Ok((r.get(0)?, r.get(1)?)))?.into_iter().collect();
        let mut wanted: Vec<&BGroup> = b.groups.iter().collect();
        wanted.sort_by_key(|g| g.sort_order);
        for g in wanted {
            let here = groups.get(&g.name).copied();
            // Every member gone from the playlist: don't make an empty group (one saved empty is restored).
            if here.is_none() && !g.channels.is_empty() && g.channels.iter().all(|r| channel(r).is_none()) { for _ in &g.channels { count(false); } continue; }
            let gid = match here { Some(g) => g, None => CustomGroupRow { provider_id: id, name: g.name.clone(), ..Default::default() }.insert(c)? };
            if let Some(at) = GroupPlacement::parse(&g.placement) { c.execute("UPDATE custom_group SET placement = ? WHERE id = ?", params![at, gid])?; }
            // From before Sort by: your categories were always in their own order.
            c.execute("UPDATE custom_group SET sortOrder = ?, sortBy = ? WHERE id = ?", params![g.sort_order, g.sort_by.as_deref().and_then(SortBy::parse).unwrap_or(SortBy::Manual), gid])?;
            for ch in &g.channels {
                count(on(ch, "INSERT OR IGNORE INTO custom_group_channel(channelId, groupId, sortOrder) VALUES(?1, ?2, (SELECT coalesce(max(sortOrder) + 1, 0) FROM custom_group_channel WHERE groupId = ?2))", &gid)?);
            }
        }

        let of = |k: Kind| b.favourites.iter().filter(move |f| f.kind == k.name()).map(move |f| local(&f.remote_id, m3u));
        let (movies, series) = (these(c, "movie", id, of(Kind::Movie))?, these(c, "series", id, of(Kind::Series))?);
        let (now, mut n) = (crate::now_ms(), 0);
        // Newest first, as the file lists them.
        for f in &b.favourites {
            let found = Kind::parse(&f.kind).and_then(|kind| {
                let items = match kind { Kind::Live => &channels, Kind::Movie => &movies, Kind::Series => &series };
                Some((kind, *items.get(&local(&f.remote_id, m3u))?))
            });
            count(found.is_some());
            if let Some((kind, item_id)) = found { FavouriteRow { provider_id: id, kind, item_id, added_at: now - n, sort_order: 0 }.insert(c)?; n += 1; }
        }

        let found = put_progress(c, id, &b.progress.iter().collect::<Vec<_>>(), mirror, m3u)?;
        Ok((applied + found, skipped + b.progress.len() - found))
    })
}

/// What needs every playlist in: merges across them, the settings, and their order. `put_in`: each one's id here, by its place in the file.
fn finish(providers: &Providers, backup: &Backup, settings: &serde_json::Map<String, serde_json::Value>, now: &Settings, put_in: &HashMap<usize, i64>, r: &mut Restored) -> Result<()> {
    let db = &providers.db;
    let at = |i: i64| usize::try_from(i).ok().and_then(|i| put_in.get(&i)).copied();
    if !backup.cross_merges.is_empty() {
        // Each M3U playlist's login, for its ids.
        let mut logins = HashMap::new();
        for p in db.providers()? { if p.r#type == ProviderType::M3u && let Some(l) = p.login() { logins.insert(p.id, l); } }
        db.tx(|c| {
            for m in &backup.cross_merges {
                let (Some(from), Some(to)) = (at(m.from), at(m.to)) else { continue };
                let (member, head) = (local(&m.member, logins.get(&from)), local(&m.head, logins.get(&to)));
                c.prepare_cached("UPDATE channel SET mergedInto = h.id, mergedAuto = 0 FROM (SELECT id FROM channel WHERE providerId = ?1 AND remoteId = ?2) h WHERE providerId = ?3 AND remoteId = ?4")?
                    .execute(params![to, head, from, member])?;
            }
            merge::refresh_heads(c)
        })?;
    }
    r.settings = Settings::from_json(settings, now);
    // Merging follows the restored settings; a mirror skips the playlist update that would have run it.
    for id in ids(db)? { merge::apply_auto(db, id, MergeOptions::from(&r.settings))?; }
    let mut order: Vec<i64> = backup.playlist_order.iter().filter_map(|&i| at(i)).collect();
    if !order.is_empty() {
        for p in providers.in_order()? { if !order.contains(&p.id) { order.push(p.id); } }
        providers.set_order(&order)?;
    }
    Ok(())
}

/// How a playlist is known to the other box.
pub(crate) fn address(p: &ProviderRow) -> String { if p.r#type == ProviderType::M3u { m3u_backup_url(&p.url) } else { p.url.clone() } }

/// What was watched here after `since` (0 = all).
pub(crate) fn history(db: &Db, since: i64) -> Result<Vec<SHistory>> {
    let mut out = Vec::new();
    for p in db.providers()?.into_iter().filter(|p| !p.r#type.media_server()) { // their server is told itself
        // The box knows an M3U entry by the id with the login in it.
        let m3u = p.login().filter(|_| p.r#type == ProviderType::M3u);
        let theirs = |s: String| with_login(&s, m3u.as_ref());
        let (progress, recents) = db.read(|c| {
            let mut progress = Vec::new();
            for (kind, table) in [(Kind::Movie, "movie"), (Kind::Series, "series")] {
                let sql = format!("SELECT t.remoteId, p.episode, p.positionMs, p.durationMs, p.updatedAt, p.completed FROM progress p JOIN {table} t ON t.id = p.itemId WHERE p.providerId = ? AND p.kind = ? AND p.updatedAt > ?");
                progress.extend(all(c, &sql, params![p.id, kind, since], |r| Ok(BProgress { kind: kind.name().into(), remote_id: theirs(r.get(0)?), episode: theirs(r.get(1)?), position_ms: r.get(2)?, duration_ms: r.get(3)?, updated_at: r.get(4)?, completed: r.get(5)? }))?);
            }
            let recents = all(c, "SELECT ch.remoteId, r.watchedAt FROM recent_channel r JOIN channel ch ON ch.id = r.channelId WHERE r.providerId = ? AND r.watchedAt > ?", params![p.id, since], |r| Ok(SRecent { channel: theirs(r.get(0)?), at: r.get(1)? }))?;
            Ok((progress, recents))
        })?;
        if !progress.is_empty() || !recents.is_empty() { out.push(SHistory { r#type: p.r#type.name().into(), url: address(&p), username: login_of(&p), progress, recents }); }
    }
    Ok(out)
}

/// Adds the box's history: the newer of two positions stands. `seen`: what earlier calls returned; those aren't added
/// again, so one removed here stays removed.
pub(crate) fn merge_history(db: &Db, list: &[SHistory], seen: &HashSet<String>) -> Result<HashSet<String>> {
    let mine = db.providers()?;
    let mut known = HashSet::new();
    for h in list {
        let Some(p) = mine.iter().find(|p| p.r#type.name() == h.r#type && address(p) == h.url && login_of(p) == h.username) else { continue };
        let (id, m3u) = (p.id, p.login().filter(|_| p.r#type == ProviderType::M3u));
        let m3u = m3u.as_ref();
        // Kept between runs, so made without the login.
        let film = |b: &BProgress| format!("{id} {} {} {} {}", b.kind, local(&b.remote_id, m3u), local(&b.episode, m3u), b.updated_at);
        let watched = |r: &SRecent| format!("{id} {} {}", local(&r.channel, m3u), r.at);
        db.tx(|c| {
            put_progress(c, id, &h.progress.iter().filter(|b| !seen.contains(&film(b))).collect::<Vec<_>>(), true, m3u)?;
            let of = |k: Kind| h.progress.iter().filter(move |b| b.kind == k.name()).map(move |b| local(&b.remote_id, m3u));
            let (movies, series) = (these(c, "movie", id, of(Kind::Movie))?, these(c, "series", id, of(Kind::Series))?);
            known.extend(h.progress.iter().filter(|b| {
                let items = if b.kind == Kind::Movie.name() { &movies } else { &series };
                items.contains_key(&local(&b.remote_id, m3u))
            }).map(film));
            let channels = these(c, "channel", id, h.recents.iter().map(|r| local(&r.channel, m3u)))?;
            let mut added = false;
            for r in &h.recents {
                let Some(&channel) = channels.get(&local(&r.channel, m3u)) else { continue };
                let key = watched(r);
                if !seen.contains(&key) {
                    added |= c.prepare_cached("INSERT INTO recent_channel VALUES(?, ?, ?) ON CONFLICT DO UPDATE SET watchedAt = excluded.watchedAt WHERE excluded.watchedAt > watchedAt")?.execute([id, channel, r.at])? > 0;
                }
                known.insert(key);
            }
            // Only the newest are kept; hidden and merged ones aren't shown, so they don't count.
            if added {
                c.execute("DELETE FROM recent_channel WHERE providerId = ?1 AND channelId NOT IN (SELECT r.channelId FROM recent_channel r JOIN channel ch ON ch.id = r.channelId
                    WHERE r.providerId = ?1 AND ch.hidden = 0 AND ch.mergedInto IS NULL ORDER BY r.watchedAt DESC LIMIT ?2)", [id, RECENT_CAP])?;
            }
            Ok(())
        })?;
    }
    Ok(known)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{db::{tempfile_dir::Dir, test_db}, settings::GuideKind, source::PlaylistSource, sync::tests::{Fake, channel, channels, exec, film, live, live_cat, movies}};
    use serde_json::{Value, json};
    use std::sync::Arc;

    fn catalogue() -> Fake {
        Fake { live_cats: vec![live("5", "UK| News"), live("6", "UK| Sport")], channels: vec![channel("1", "BBC One"), channel("2", "Sky News"), Channel { category_remote_id: Some("6".into()), ..channel("3", "Sky Sports") }],
            movies: vec![film("m1", "Film")], series: vec![Series { remote_id: "s1".into(), name: "Show".into(), ..Default::default() }],
            epg: vec!["http://h/xmltv.php?username=alice-user&password=s3cret-pw".into()], ..Default::default() }
    }
    pub(crate) fn env() -> (Dir, Providers) {
        let (d, db) = test_db();
        (d, Providers::with_sources(Arc::new(db), |_| Box::new(catalogue()) as Box<dyn PlaylistSource>))
    }
    pub(crate) fn xtream(name: &str, url: &str) -> ProviderRow {
        ProviderRow { name: name.into(), r#type: ProviderType::Xtream, url: url.into(), username: Some("alice-user".into()), password: Some("s3cret-pw".into()), enabled: true, merge_on: true, ..Default::default() }
    }
    pub(crate) fn added(r: &Providers, p: &ProviderRow) -> i64 { let id = r.add(p).unwrap(); r.sync_now(id, &Default::default(), &mut |_| ()).unwrap(); id }
    fn playlist(extra: Value) -> Value {
        let mut p = json!({"name": "Main", "type": "XTREAM", "url": "http://h", "userAgent": "UA", "streamFormat": "TS", "nameStrip": "UK|", "epgSources": [], "categories": [], "groups": [], "favourites": []});
        for (k, v) in extra.as_object().unwrap() { p[k] = v.clone(); }
        p
    }
    /// A playlist with everything set: News hidden and after Sport, a group, a favourite, guides, watch positions.
    pub(crate) fn full() -> Value {
        playlist(json!({"categoryStrip": "UK|",
            "epgSources": [{"url": null, "name": null, "priority": 0, "offsetMinutes": 60}, {"url": "http://guide/uk.xml", "name": "UK guide", "priority": 1, "offsetMinutes": 0}],
            "categories": [{"kind": "LIVE", "remoteId": "5", "hidden": true, "sortOrder": 2, "pinned": false}, {"kind": "LIVE", "remoteId": "6", "hidden": false, "sortOrder": 1, "pinned": true}],
            "groups": [{"name": "Mine", "sortOrder": 0, "channels": ["3", "1"], "placement": "TOP"}],
            "favourites": [{"kind": "LIVE", "remoteId": "2"}],
            "progress": [{"kind": "MOVIE", "remoteId": "m1", "episode": "", "positionMs": 90000, "durationMs": 7200000, "updatedAt": 10, "completed": false},
                {"kind": "SERIES", "remoteId": "s1", "episode": "e1", "positionMs": 0, "durationMs": 3000000, "updatedAt": 20, "completed": true},
                {"kind": "SERIES", "remoteId": "s1", "episode": "e2", "positionMs": 45000, "durationMs": 3000000, "updatedAt": 30, "completed": false}]}))
    }
    fn backup(playlists: &[Value], settings: Value) -> Backup { Backup::parse(json!({"version": 1, "playlists": playlists, "settings": settings}).to_string().as_bytes()).unwrap() }
    fn login() -> Login { Login::new("alice-user", "s3cret-pw") }
    fn typed(n: usize) -> HashMap<usize, Login> { (0..n).map(|i| (i, login())).collect() }
    fn run(r: &Providers, b: &Backup, logins: &HashMap<usize, Login>) -> Restored { restore(&r.db, r, b, &Settings::default(), logins, &Default::default(), &mut |_, _| ()).unwrap() }
    fn copy(r: &Providers, b: &Backup, logins: usize, active: Option<i64>, now: &Settings) -> Restored {
        let s = Snapshot { backup: b.clone(), logins: (0..logins).map(|_| Some(crate::follow::protocol::SLogin { username: "alice-user".into(), password: "s3cret-pw".into() })).collect(), active };
        mirror(&r.db, r, &s, now, &Default::default(), &mut |_, _| ()).unwrap()
    }
    fn text(r: &Providers, sql: &str) -> Vec<String> {
        r.db.read(|c| all(c, sql, [], |row| {
            let n = row.as_ref().column_count();
            Ok((0..n).map(|i| match row.get_ref(i)? { rusqlite::types::ValueRef::Null => Ok("-".into()), rusqlite::types::ValueRef::Integer(v) => Ok(v.to_string()), v => Ok(v.as_str()?.to_string()) })
                .collect::<rusqlite::Result<Vec<String>>>()?.join(" "))
        })).unwrap()
    }
    fn only(r: &Providers) -> ProviderRow { let mut l = r.db.providers().unwrap(); assert_eq!(l.len(), 1); l.remove(0) }
    fn progress(r: &Providers, p: i64) -> Vec<String> {
        text(r, &format!("SELECT p.kind, coalesce(m.remoteId, s.remoteId), p.episode, p.positionMs, p.updatedAt, p.completed FROM progress p LEFT JOIN movie m ON p.kind = 'MOVIE' AND m.id = p.itemId
            LEFT JOIN series s ON p.kind = 'SERIES' AND s.id = p.itemId WHERE p.providerId = {p} ORDER BY p.updatedAt"))
    }
    const PROGRESS: [&str; 3] = ["MOVIE m1  90000 10 0", "SERIES s1 e1 0 20 1", "SERIES s1 e2 45000 30 0"];

    #[test] fn everything_in_a_backup_is_put_in_place() {
        let (_d, r) = env();
        let b = backup(&[full()], json!({"epgDaysToKeep": 3, "showChannelNumbers": false, "clock24h": false, "theme": "LIQUID_GLASS", "subtitlesOn": true, "subtitleLanguage": "fr"}));
        let got = run(&r, &b, &typed(1));
        assert_eq!((got.skipped, got.failed.len()), (0, 0));
        assert!(got.applied > 0);
        let p = only(&r);
        assert_eq!((p.username.as_deref(), p.password.as_deref(), p.name_strip.as_str(), p.category_strip.as_str(), p.user_agent.as_deref()), (Some("alice-user"), Some("s3cret-pw"), "UK|", "UK|", Some("UA")));
        assert_eq!(got.added, [p.id]);
        assert_eq!(text(&r, "SELECT remoteId, hidden, sortOrder, pinned FROM category WHERE kind = 'LIVE' ORDER BY remoteId"), ["5 1 2 0", "6 0 1 1"]);
        assert_eq!(text(&r, "SELECT name, placement, sortBy FROM custom_group"), ["Mine TOP MANUAL"]);
        assert_eq!(text(&r, "SELECT c.remoteId FROM custom_group_channel g JOIN channel c ON c.id = g.channelId ORDER BY g.sortOrder"), ["3", "1"]);
        assert_eq!(text(&r, "SELECT c.remoteId FROM favourite f JOIN channel c ON c.id = f.itemId"), ["2"]);
        let guides: Vec<_> = r.db.epg_sources(p.id).unwrap().into_iter().map(|e| (e.url, e.name, e.offset_minutes)).collect();
        assert_eq!(guides, [("http://h/xmltv.php?username=alice-user&password=s3cret-pw".to_string(), None, 60), ("http://guide/uk.xml".to_string(), Some("UK guide".to_string()), 0)]);
        assert_eq!(progress(&r, p.id), PROGRESS);
        let s = got.settings;
        assert_eq!((s.epg_days_to_keep, s.show_channel_numbers, s.clock_24h, s.subtitles_on, s.subtitle_language.as_deref()), (3, false, false, true, Some("fr")));
        assert_eq!(s.other["theme"], "LIQUID_GLASS");
    }
    #[test] fn progress_maps_to_new_local_ids() {
        let (_d, r) = env();
        added(&r, &xtream("Other", "http://other")); // so the restored rows get other ids
        run(&r, &backup(&[full()], json!({})), &typed(1));
        let q = r.db.providers().unwrap().into_iter().find(|p| p.name == "Main").unwrap().id;
        assert_eq!(progress(&r, q), PROGRESS);
    }
    #[test] fn channel_order_comes_back() {
        let (_d, r) = env();
        added(&r, &xtream("Other", "http://other"));
        run(&r, &backup(&[playlist(json!({"categories": [{"kind": "LIVE", "remoteId": "5", "hidden": false, "sortOrder": 0, "pinned": false}], "channelOrder": [{"category": "5", "channels": ["2", "1"]}]}))], json!({})), &typed(1));
        let q = r.db.providers().unwrap().into_iter().find(|p| p.name == "Main").unwrap().id;
        assert_eq!(text(&r, &format!("SELECT remoteId, sortOrder FROM channel WHERE providerId = {q} ORDER BY sortOrder IS NULL, sortOrder, remoteId")), ["2 0", "1 1", "3 -"]);
        assert_eq!(live_cat(&r.db, q, "5").sort_by, SortBy::Manual); // a backup from before Sort by
        assert_eq!(live_cat(&r.db, q, "6").sort_by, SortBy::Playlist);
    }
    #[test] fn moved_channels_come_back() {
        let (_d, r) = env();
        added(&r, &xtream("Other", "http://other"));
        run(&r, &backup(&[playlist(json!({"movedChannels": [{"channel": "1", "category": "6"}]}))], json!({})), &typed(1));
        let q = r.db.providers().unwrap().into_iter().find(|p| p.name == "Main").unwrap().id;
        let ch = channels(&r.db, q);
        assert_eq!(ch[0].category_id, Some(live_cat(&r.db, q, "6").id));
        assert_eq!(ch[0].moved_from, Some(live_cat(&r.db, q, "5").id));
    }
    #[test] fn what_is_set_on_channels_comes_back() {
        let (_d, r) = env();
        let got = run(&r, &backup(&[playlist(json!({"channelNumbers": [{"channel": "1", "number": 9}], "lockedChannels": ["1"], "hiddenChannels": ["2"], "merges": [{"member": "3", "head": "1"}],
            "channelEdits": [{"channel": "1", "name": "BBC", "offsetMinutes": 30, "logo": "http://l"}], "catchUpOffsetMinutes": -60, "mergeOn": false, "contentOff": "SERIES", "enabled": false,
            "guideLinks": [{"channel": "1", "source": "own:0", "xmltvId": "bbc"}, {"channel": "2", "source": "", "xmltvId": ""}, {"channel": "3", "source": "http://not-here", "xmltvId": "x"}],
            "epgSources": [{"url": null, "name": null, "priority": 0, "offsetMinutes": 0}]}))], json!({})), &typed(1));
        let p = only(&r);
        let ch = channels(&r.db, p.id);
        assert_eq!((ch[0].custom_number, ch[0].parental_lock, ch[1].hidden, ch[2].merged_into, ch[0].merge_head), (Some(9), true, true, Some(ch[0].id), true));
        assert_eq!((ch[0].custom_name.as_deref(), ch[0].epg_offset_minutes, ch[0].custom_logo.as_deref()), (Some("BBC"), Some(30), Some("http://l")));
        assert_eq!((p.catch_up_offset_minutes, p.merge_on, p.content_off.as_str(), p.enabled), (-60, false, "SERIES", false));
        assert_eq!(text(&r, "SELECT c.remoteId, l.xmltvId, l.manual FROM epg_link l JOIN channel c ON c.id = l.channelId ORDER BY c.remoteId"), ["1 bbc 1", "2  1"]);
        assert_eq!(got.skipped, 1); // the guide that isn't here
    }
    #[test] fn merges_across_playlists_reach_a_follower() {
        let (_d, r) = env();
        let mut b = backup(&[playlist(json!({})), playlist(json!({"name": "Two", "url": "http://two"}))], json!({}));
        b.cross_merges = vec![BCrossMerge { from: 1, member: "1".into(), to: 0, head: "1".into() }];
        copy(&r, &b, 2, None, &Settings::default());
        let ids = text(&r, "SELECT id FROM provider ORDER BY name").iter().map(|s| s.parse().unwrap()).collect::<Vec<i64>>();
        let (one, two) = (channels(&r.db, ids[0]).remove(0), channels(&r.db, ids[1]).remove(0));
        assert_eq!((two.merged_into, one.merge_head), (Some(one.id), true));
    }
    #[test] fn restoring_onto_the_same_playlist_updates_it_in_place() {
        let (_d, r) = env();
        let b = backup(&[full()], json!({}));
        run(&r, &b, &typed(1));
        let p = only(&r).id;
        exec(&r.db, "UPDATE category SET hidden = 0");
        run(&r, &b, &typed(1));
        assert_eq!(only(&r).id, p);
        assert!(live_cat(&r.db, p, "5").hidden);
        assert_eq!(text(&r, "SELECT count(*) FROM custom_group"), ["1"]);
        assert_eq!(text(&r, "SELECT count(*) FROM custom_group_channel"), ["2"]);
    }
    #[test] fn two_logins_on_one_server_are_two_playlists() {
        let (_d, r) = env();
        let a = added(&r, &xtream("Main", "http://h"));
        run(&r, &backup(&[playlist(json!({}))], json!({})), &HashMap::from([(0, Login::new("bob", "pw"))]));
        assert_eq!(r.db.providers().unwrap().len(), 2);
        assert_eq!(r.db.provider(a).unwrap().unwrap().username.as_deref(), Some("alice-user"));
    }
    #[test] fn a_login_is_asked_for_only_when_none_is_here() {
        let (_d, r) = env();
        let b = backup(&[playlist(json!({})), playlist(json!({"name": "Old", "type": "PLEX"})), playlist(json!({"name": "New kind", "type": "NEW_KIND"}))], json!({}));
        let got = run(&r, &b, &HashMap::new());
        assert_eq!((got.need_login, got.unsupported), (vec![(0, "Main".to_string())], vec!["Old".to_string(), "New kind".to_string()]));
        assert!(r.db.providers().unwrap().is_empty());
        added(&r, &xtream("Main", "http://h"));
        assert!(run(&r, &b, &HashMap::new()).need_login.is_empty());
        assert_eq!(only(&r).password.as_deref(), Some("s3cret-pw"));
    }
    #[test] fn saved_logins_are_restored_without_asking() {
        let (_d, r) = env();
        let got = run(&r, &backup(&[playlist(json!({"username": "alice-user", "password": "s3cret-pw"})),
            playlist(json!({"name": "M", "type": "M3U", "url": "http://h/get.php?username=~iptvu~&password=~iptvp~&type=m3u_plus", "username": "alice-user", "password": "s3cret-pw"}))], json!({})), &HashMap::new());
        assert!(got.need_login.is_empty() && got.failed.is_empty(), "{got:?}");
        let l = r.db.providers().unwrap();
        assert_eq!(l.iter().map(|p| (p.name.as_str(), p.url.as_str(), p.username.as_deref())).collect::<Vec<_>>(),
            [("M", "http://h/get.php?username=alice-user&password=s3cret-pw&type=m3u_plus", None), ("Main", "http://h", Some("alice-user"))]);
    }
    /// A TV box keeps the login inside an M3U entry's id; this app keeps stand-ins there.
    #[test] fn m3u_ids_that_hold_the_login_find_their_channels_and_go_back_with_it() {
        let server = crate::http::testing::Server::new(|_, _| "#EXTM3U\n#EXTINF:-1 group-title=\"UK\",One\nhttp://h/live/jo/s3cret/1.ts\n#EXTINF:-1 group-title=\"Films\",Film\nhttp://h/movie/jo/s3cret/2.mkv\n".into());
        let (_d, db) = test_db();
        let r = Providers::new(Arc::new(db), Arc::new(crate::http::Http::new()));
        let url = format!("{}/get.php?username=~iptvu~&password=~iptvp~", server.base);
        let got = run(&r, &backup(&[playlist(json!({"type": "M3U", "url": url, "username": "jo", "password": "s3cret", "favourites": [{"kind": "LIVE", "remoteId": "http://h/live/jo/s3cret/1.ts"}],
            "progress": [{"kind": "MOVIE", "remoteId": "http://h/movie/jo/s3cret/2.mkv", "episode": "", "positionMs": 5, "durationMs": 9, "updatedAt": 3, "completed": false}]}))], json!({})), &HashMap::new());
        assert_eq!((got.applied, got.skipped), (2, 0), "{got:?}");
        let mine = history(&r.db, 0).unwrap();
        assert_eq!((mine[0].url.contains("s3cret"), mine[0].username.as_deref(), mine[0].progress[0].remote_id.as_str()), (false, Some("jo"), "http://h/movie/jo/s3cret/2.mkv"));
        let seen = merge_history(&r.db, &mine, &HashSet::new()).unwrap();
        assert!(seen.len() == 1 && seen.iter().all(|k| !k.contains("s3cret") && !k.contains("jo")), "{seen:?}");
    }
    #[test] fn missing_remote_ids_are_counted_as_skipped() {
        let (_d, r) = env();
        let b = backup(&[playlist(json!({"name": "Other", "categories": [{"kind": "LIVE", "remoteId": "gone1", "hidden": true, "sortOrder": 1, "pinned": false}, {"kind": "LIVE", "remoteId": "gone2", "hidden": false, "sortOrder": 2, "pinned": true}],
            "groups": [{"name": "G", "sortOrder": 0, "channels": ["gone3"]}], "favourites": [{"kind": "LIVE", "remoteId": "gone4"}]}))], json!({}));
        let got = run(&r, &b, &typed(1));
        assert_eq!((got.applied, got.skipped), (0, 4));
        assert_eq!(text(&r, "SELECT (SELECT count(*) FROM category WHERE hidden), (SELECT count(*) FROM custom_group)"), ["0 0"]);
    }
    #[test] fn a_playlist_that_fails_is_named_and_the_rest_go_on() {
        let (_d, db) = test_db();
        let r = Providers::with_sources(Arc::new(db), |p| if p.name == "Bad" { Box::new(crate::source::m3u::M3uSource::new("nonsense", vec![], Arc::new(crate::http::Http::new()), None)) as Box<dyn PlaylistSource> } else { Box::new(catalogue()) });
        let b = backup(&[playlist(json!({"name": "Bad", "url": "http://bad"})), playlist(json!({}))], json!({}));
        let got = run(&r, &b, &typed(2));
        assert_eq!(got.failed.len(), 1);
        assert!(got.failed[0].starts_with("Bad ("), "{got:?}");
        // Not kept: loaded later by an update, its locked categories would be open. The backup can be restored again.
        assert!(got.applied == 0 && r.db.providers().unwrap().len() == 1);
        // A follower doesn't keep one it couldn't load.
        let (_d2, db) = test_db();
        let f = Providers::with_sources(Arc::new(db), |_| Box::new(crate::source::m3u::M3uSource::new("nonsense", vec![], Arc::new(crate::http::Http::new()), None)));
        assert_eq!(copy(&f, &b, 2, None, &Settings::default()).failed.len(), 2);
        assert!(f.db.providers().unwrap().is_empty());
    }
    #[test] fn playlist_order_comes_back_and_a_follower_keeps_what_is_its_own() {
        let mut b = backup(&["A", "B", "C"].map(|n| playlist(json!({"name": n, "url": format!("http://{n}")}))),
            json!({"timeshiftMinutes": 30, "bufferSeconds": 5, "audioDelayMs": 100, "groupsAbovePlaylists": true, "subtitleBackground": false}));
        b.playlist_order = vec![2, 0, 1];
        let now = Settings::from_json(json!({"timeshiftMinutes": 15, "bufferSeconds": 2, "tmdbKey": "k"}).as_object().unwrap(), &Settings::default());
        let order = |r: &Providers| r.in_order().unwrap().into_iter().map(|p| p.name).collect::<Vec<_>>();
        let (_d, r) = env();
        added(&r, &xtream("Z", "http://Z")); // so the ids differ
        let s = restore(&r.db, &r, &b, &now, &typed(3), &Default::default(), &mut |_, _| ()).unwrap().settings;
        assert_eq!(order(&r), ["C", "A", "B", "Z"]);
        assert_eq!((s.other["timeshiftMinutes"].as_i64(), s.buffer_seconds, s.audio_delay_ms, s.other["tmdbKey"].as_str(), s.groups_above_playlists, s.subtitle_background), (Some(30), 5, 100, Some("k"), true, false));
        let (_d2, f) = env();
        let s = copy(&f, &b, 3, None, &now).settings;
        assert_eq!(order(&f), ["C", "A", "B"]);
        assert_eq!((s.other["timeshiftMinutes"].as_i64(), s.buffer_seconds, s.audio_delay_ms, s.other["tmdbKey"].as_str(), s.groups_above_playlists), (Some(15), 2, 0, Some("k"), true));
    }
    #[test] fn a_follower_replaces_removes_and_says_what_the_guide_needs() {
        let (_d, r) = env();
        let gone = added(&r, &xtream("Gone", "http://gone"));
        r.set_active(gone).unwrap();
        let b = backup(&[full(), playlist(json!({"name": "Two", "url": "http://two"}))], json!({}));
        let first = copy(&r, &b, 2, Some(1), &Settings::default());
        assert_eq!(r.db.providers().unwrap().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Main", "Two"]);
        assert_eq!((first.added.len(), first.guide_changed), (2, true));
        let two = first.added[1];
        assert_eq!(r.active().unwrap(), Some(two));
        // Set here, and not on the box: it goes. The catalogue stays, so what isn't downloaded again keeps its ids.
        exec(&r.db, "UPDATE channel SET hidden = 1, customName = 'x'; UPDATE channel SET name = 'kept'; DELETE FROM custom_group_channel");
        let again = copy(&r, &b, 2, Some(0), &Settings::default());
        assert_eq!((again.added.len(), again.guide_changed), (0, false));
        assert_eq!(text(&r, "SELECT DISTINCT hidden, name, coalesce(customName, '') FROM channel"), ["0 kept "]);
        assert_eq!(text(&r, "SELECT count(*) FROM custom_group_channel"), ["2"]);
        assert_eq!(r.active().unwrap(), Some(two)); // still there, so it stays in use
        let reordered = Settings { guide_kinds: vec![GuideKind::OpenSource], ..Default::default() };
        let mut changed = b.clone();
        changed.settings.insert("guideKinds".into(), json!(["PLAYLIST"]));
        assert!(copy(&r, &changed, 2, None, &reordered).guide_changed);
    }
    #[test] fn watch_history_merges_and_the_newer_one_stands() {
        let (_d, r) = env();
        run(&r, &backup(&[full()], json!({})), &typed(1));
        let p = only(&r).id;
        let id = |remote: &str| channels(&r.db, p).into_iter().find(|c| c.remote_id == remote).unwrap().id;
        let film = movies(&r.db, p)[0].id;
        exec(&r.db, &format!("INSERT INTO recent_channel VALUES({p}, {}, 100), ({p}, {}, 110)", id("3"), id("1")));
        let theirs = vec![SHistory { r#type: "XTREAM".into(), url: "http://h".into(), username: Some("alice-user".into()),
            progress: vec![BProgress { kind: "MOVIE".into(), remote_id: "m1".into(), episode: "".into(), position_ms: 200_000, duration_ms: 7_200_000, updated_at: 100, completed: false },
                BProgress { kind: "SERIES".into(), remote_id: "s1".into(), episode: "e2".into(), position_ms: 1, duration_ms: 3_000_000, updated_at: 5, completed: false },
                BProgress { kind: "MOVIE".into(), remote_id: "nowhere".into(), episode: "".into(), position_ms: 1, duration_ms: 2, updated_at: 3, completed: false }],
            recents: vec![SRecent { channel: "1".into(), at: 50 }, SRecent { channel: "2".into(), at: 120 }] },
            SHistory { r#type: "XTREAM".into(), url: "http://h".into(), username: Some("someone-else".into()), progress: vec![], recents: vec![SRecent { channel: "1".into(), at: 999 }] }];
        let seen = merge_history(&r.db, &theirs, &HashSet::new()).unwrap();
        assert_eq!(seen.len(), 4);
        let recents = || text(&r, "SELECT c.remoteId, r.watchedAt FROM recent_channel r JOIN channel c ON c.id = r.channelId ORDER BY r.watchedAt DESC");
        assert_eq!(recents(), ["2 120", "1 110", "3 100"]);
        assert_eq!(progress(&r, p), ["SERIES s1 e1 0 20 1", "SERIES s1 e2 45000 30 0", "MOVIE m1  200000 100 0"]);
        // Removed here, it stays removed.
        exec(&r.db, &format!("DELETE FROM progress WHERE itemId = {film} AND kind = 'MOVIE'; DELETE FROM recent_channel"));
        assert_eq!(merge_history(&r.db, &theirs, &seen).unwrap(), seen);
        assert!(recents().is_empty() && progress(&r, p).len() == 2);
        // Only what is new since the last exchange is sent.
        assert_eq!(history(&r.db, 25).unwrap()[0].progress.iter().map(|b| b.position_ms).collect::<Vec<_>>(), [45_000]);
        assert!(history(&r.db, 30).unwrap().is_empty());
    }
    /// Films answer with an error as long as `down` says so.
    struct Half(Fake, Arc<std::sync::atomic::AtomicBool>);
    impl PlaylistSource for Half {
        fn live_categories(&self) -> Result<Vec<crate::model::Category>> { self.0.live_categories() }
        fn live_channels(&self) -> Result<Vec<Channel>> { self.0.live_channels() }
        fn vod_categories(&self) -> Result<Vec<crate::model::Category>> { self.0.vod_categories() }
        fn movies(&self, a: &mut dyn FnMut(&[crate::model::Movie])) -> Result<Vec<crate::model::Movie>> { if self.1.load(std::sync::atomic::Ordering::SeqCst) { Err(Error::Http(503)) } else { self.0.movies(a) } }
        fn movie_detail(&self, _: &str) -> Result<crate::model::MovieDetail> { unreachable!() }
        fn series_categories(&self) -> Result<Vec<crate::model::Category>> { self.0.series_categories() }
        fn series(&self, a: &mut dyn FnMut(&[Series])) -> Result<Vec<Series>> { self.0.series(a) }
        fn series_detail(&self, _: &str) -> Result<crate::model::SeriesDetail> { unreachable!() }
        fn epg_urls(&self) -> Vec<String> { self.0.epg_urls() }
    }
    fn failing() -> (Dir, Providers, Arc<std::sync::atomic::AtomicBool>) {
        let (d, db) = test_db();
        let down = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let x = down.clone();
        (d, Providers::with_sources(Arc::new(db), move |_| Box::new(Half(catalogue(), x.clone())) as Box<dyn PlaylistSource>), down)
    }
    #[test] fn what_did_load_of_a_restored_playlist_is_locked_and_hidden_as_it_was() {
        let (_d, r, _) = failing();
        let mut p = full();
        p["categories"][1]["parentalLock"] = json!(true);
        let got = run(&r, &backup(&[p], json!({})), &typed(1));
        assert_eq!(got.failed.len(), 1);
        let id = r.db.providers().unwrap()[0].id;
        assert!(live_cat(&r.db, id, "5").hidden && live_cat(&r.db, id, "6").parental_lock);
        assert_eq!(text(&r, "SELECT count(*) FROM favourite"), ["1"]);
    }
    #[test] fn following_keeps_a_playlist_whose_download_failed() {
        let (_d, r, down) = failing();
        down.store(false, std::sync::atomic::Ordering::SeqCst);
        added(&r, &xtream("Main", "http://h"));
        down.store(true, std::sync::atomic::Ordering::SeqCst);
        let got = copy(&r, &backup(&[playlist(json!({"contentOff": "SERIES"}))], json!({})), 1, Some(0), &Settings::default());
        assert_eq!((got.failed.len(), r.db.providers().unwrap().len()), (1, 1));
        assert_eq!(text(&r, "SELECT count(*) FROM movie"), ["1"]);
    }
}
