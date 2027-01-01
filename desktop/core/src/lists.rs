//! What the live, films and series screens list: the category list, the channels and titles, favourites, recents and watch
//! positions. 1.5's RailRepository, ChannelSort, OtherPlaylists and the queries behind LiveViewModel and VodViewModel.
use crate::{Result, db::{Db, all, marks, one, rows::*}, logos::ChannelLogos, model::*, names::{display_name::{category_name, channel_name, channel_strip, is_header_channel, parse_strip_list}, genres::{AutoRow, Genre, auto_genres, category_genres}, search_match::fold_for_search}, now_ms, settings::{Settings, VodSort}};
use regex::Regex;
use rusqlite::{Connection, params, params_from_iter};
use std::{collections::{HashMap, HashSet}, sync::LazyLock};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// All channels stops here, as in 1.5.
const ALL_LIMIT: i64 = 5_000;
const RECENT_CAP: i64 = 8;
/// Recently added: this many titles.
const RECENT_TITLES: usize = 600;
/// Under this, a start isn't worth remembering (and doesn't overwrite what was saved before).
pub const MIN_PROGRESS_MS: i64 = 30_000;

/// One entry of a category list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Favourites,
    Recent,
    CatchUp,
    /// Every channel of the categories shown; for films and series, every playlist in use as one list.
    All,
    Group(i64),
    Category(i64),
    Genre(Genre),
    Continue,
    RecentlyAdded,
    UnwatchedFavourites,
    /// Trakt's.
    Watchlist,
    /// From TMDB: this week's, and the automatic library's genres by its numbers.
    Trending,
    TitleGenre(i64),
}

impl Selection {
    /// 1.5's name for the entry, as the settings keep it.
    pub fn key(&self) -> String {
        match *self {
            Self::Favourites => "fav".into(), Self::Recent => "recent".into(), Self::CatchUp => "catchup".into(), Self::All => "all".into(),
            Self::Group(id) => format!("g{id}"), Self::Category(id) => format!("c{id}"), Self::Genre(g) => format!("genre:{}", g.name()),
            Self::Continue => "continue".into(), Self::RecentlyAdded => "added".into(), Self::UnwatchedFavourites => "unwatched".into(), Self::Watchlist => "watchlist".into(), Self::Trending => "trending".into(), Self::TitleGenre(g) => format!("tmdb{g}"),
        }
    }
}

/// `title` is the category's or group's name; for the app's own entries, 1.5's English one.
#[derive(Clone, Debug, PartialEq)]
pub struct RailItem { pub selection: Selection, pub title: String, pub count: i64, pub locked: bool }

fn item(selection: Selection, title: &str, count: i64) -> RailItem { RailItem { selection, title: title.into(), count, locked: false } }

/// A channel ready to show. `number` is the one shown, `raw_name` the playlist's own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelItem {
    pub id: i64,
    pub provider_id: i64,
    pub category_id: Option<i64>,
    pub name: String,
    pub raw_name: String,
    pub number: Option<i64>,
    pub playlist_number: Option<i64>,
    pub logos: ChannelLogos,
    pub archive_days: Option<i64>,
    /// Copy-protected.
    pub drm: bool,
    pub merge_head: bool,
    pub hidden: bool,
    /// Parental lock, its own or its category's.
    pub locked: bool,
    pub own_lock: bool,
}

/// A film or series as shown on posters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VodItem { pub id: i64, pub provider_id: i64, pub category_id: Option<i64>, pub name: String, pub poster: Option<String>, pub year: Option<i64>, pub rating: Option<f64>, pub locked: bool }

/// A playlist as the lists need it: no address or login.
pub(crate) struct Playlist { pub id: i64, pub name: String, pub enabled: bool, content_off: String, category_strip: String }
impl Playlist { pub fn loads(&self, k: Kind) -> bool { !self.content_off.split(',').any(|x| x == k.name()) } }

/// The playlists in the user's order, by name where they gave none.
pub(crate) fn playlists(db: &Db) -> Result<Vec<Playlist>> {
    let order: Vec<i64> = db.state("playlistOrder")?.unwrap_or_default().split(',').filter_map(|s| s.parse().ok()).collect();
    let mut l = db.read(|c| all(c, "SELECT id, name, enabled, contentOff, categoryStrip FROM provider ORDER BY name", [], |r| Ok(Playlist { id: r.get(0)?, name: r.get(1)?, enabled: r.get(2)?, content_off: r.get(3)?, category_strip: r.get(4)? })))?;
    l.sort_by_key(|p| order.iter().position(|&o| o == p.id).unwrap_or(usize::MAX));
    Ok(l)
}

/// The channel clean-up list in use: the active playlist's, for every channel shown.
pub fn name_strip(c: &Connection, active: i64, s: &Settings) -> rusqlite::Result<Vec<String>> {
    let own = one(c, "SELECT nameStrip FROM provider WHERE id = ?", [active], |r| r.get::<_, String>(0))?;
    Ok(channel_strip(own.as_deref(), s.remove_name_symbols, s.capitalise_names))
}

const COLUMNS: &str = "SELECT ch.id, ch.providerId, ch.categoryId, ch.name, ch.customName, ch.number, ch.customNumber, ch.logo, ch.customLogo, ch.packLogo, ch.builtinLogo, ch.epgLogo, \
    ch.archiveDays, ch.mergeHead, ch.hidden, ch.parentalLock OR coalesce(k.parentalLock, 0), ch.parentalLock, ch.drmType IS NOT NULL FROM ";
const WITH_CATEGORY: &str = "channel ch LEFT JOIN category k ON k.id = ch.categoryId";
const SHOWN: &str = "ch.hidden = 0 AND ch.mergedInto IS NULL";
const GUIDE_ORDER: &str = "ch.sortOrder IS NULL, ch.sortOrder, coalesce(ch.customNumber, ch.number) IS NULL, coalesce(ch.customNumber, ch.number), coalesce(ch.customName, ch.name)";

/// Channel rows of `from` (with its WHERE and ORDER BY), named as shown.
fn rows(c: &Connection, from: &str, p: &[i64], strip: &[String]) -> rusqlite::Result<Vec<ChannelItem>> {
    all(c, &format!("{COLUMNS}{from}"), params_from_iter(p), |r| {
        let (raw, custom, number, own, head): (String, Option<String>, Option<i64>, Option<i64>, bool) = (r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(13)?);
        Ok(ChannelItem { id: r.get(0)?, provider_id: r.get(1)?, category_id: r.get(2)?, name: channel_name(&raw, custom.as_deref(), head, strip), raw_name: raw, number: own.or(number), playlist_number: number,
            logos: ChannelLogos { logo: r.get(7)?, custom: r.get(8)?, pack: r.get(9)?, builtin: r.get(10)?, epg: r.get(11)? }, archive_days: r.get(12)?, merge_head: head, hidden: r.get(14)?, locked: r.get(15)?, own_lock: r.get(16)?, drm: r.get(17)? })
    })
}

/// These channels, in the order of `ids`; `shown` leaves out hidden and merged-in ones.
pub(crate) fn channels_by_id(c: &Connection, ids: &[i64], shown: bool, strip: &[String]) -> rusqlite::Result<Vec<ChannelItem>> {
    let mut found = HashMap::new();
    let and = if shown { format!(" AND {SHOWN}") } else { String::new() };
    for part in ids.chunks(crate::db::CHUNK) {
        for ch in rows(c, &format!("{WITH_CATEGORY} WHERE ch.id IN ({}){and}", marks(part.len())), part, strip)? { found.insert(ch.id, ch); }
    }
    Ok(ids.iter().filter_map(|id| found.remove(id)).collect())
}

/// Where an entry's channels come from, in the order stored.
fn source(sel: Selection, active: i64, own: bool) -> Option<(String, Vec<i64>)> {
    Some(match sel {
        // One Favourites for every playlist in use with Live on, unless they are per playlist.
        Selection::Favourites => (format!("channel ch JOIN favourite f ON f.itemId = ch.id AND f.providerId = ch.providerId AND f.kind = 'LIVE' JOIN provider p ON p.id = ch.providerId \
            LEFT JOIN category k ON k.id = ch.categoryId WHERE (ch.providerId = ?1 OR NOT ?2 AND p.enabled = 1 AND instr(',' || p.contentOff || ',', ',LIVE,') = 0) AND {SHOWN} \
            ORDER BY f.sortOrder, f.addedAt DESC"), vec![active, own as i64]),
        Selection::Recent => (format!("channel ch JOIN recent_channel r ON r.channelId = ch.id AND r.providerId = ch.providerId LEFT JOIN category k ON k.id = ch.categoryId \
            WHERE ch.providerId = ?1 AND {SHOWN} ORDER BY r.watchedAt DESC"), vec![active]),
        // A merged copy with catch-up stands in for the channel it's merged into when that one has none; `g` is that channel's category.
        Selection::CatchUp => (format!("channel ch LEFT JOIN channel h ON h.id = ch.mergedInto LEFT JOIN category g ON g.id = coalesce(h.categoryId, ch.categoryId) LEFT JOIN category k ON k.id = ch.categoryId \
            WHERE ch.providerId = ?1 AND ch.archiveDays IS NOT NULL AND ch.hidden = 0 AND (ch.mergedInto IS NULL OR h.archiveDays IS NULL AND h.hidden = 0 AND h.mergedInto IS NULL) \
            AND (coalesce(g.hidden, 0) = 0 OR coalesce(h.id, ch.id) IN (SELECT channelId FROM custom_group_channel) OR coalesce(h.id, ch.id) IN (SELECT itemId FROM favourite WHERE providerId = ?1 AND kind = 'LIVE')) \
            ORDER BY {GUIDE_ORDER}"), vec![active]),
        Selection::All => (format!("channel ch JOIN category k ON k.id = ch.categoryId WHERE ch.providerId = ?1 AND {SHOWN} AND k.hidden = 0 ORDER BY k.sortOrder, k.name, {GUIDE_ORDER} LIMIT {ALL_LIMIT}"), vec![active]),
        Selection::Group(id) => (format!("channel ch JOIN custom_group_channel gc ON gc.channelId = ch.id LEFT JOIN category k ON k.id = ch.categoryId WHERE gc.groupId = ?1 AND {SHOWN} ORDER BY gc.sortOrder"), vec![id]),
        Selection::Category(id) => (format!("{WITH_CATEGORY} WHERE ch.categoryId = ?1 AND {SHOWN} ORDER BY {GUIDE_ORDER}"), vec![id]),
        _ => return None,
    })
}

/// How an entry is sorted. Favourites have no choice stored until one is made: by hand once any was moved, else the playlist's.
pub fn sort_of(db: &Db, active: i64, sel: Selection, s: &Settings) -> Result<SortBy> {
    let stored = |table: &str, id: i64| db.read(|c| Ok(one(c, &format!("SELECT sortBy FROM {table} WHERE id = ?"), [id], |r| r.get(0))?.unwrap_or_default()));
    match sel {
        Selection::Favourites => match s.favourites_sort_by {
            Some(by) => Ok(by),
            None => db.read(|c| Ok(if one(c, "SELECT 1 FROM favourite WHERE providerId = ? AND kind = 'LIVE' AND sortOrder != 0 LIMIT 1", [active], |_| Ok(()))?.is_some() { SortBy::Manual } else { SortBy::Playlist })),
        },
        Selection::Group(id) => stored("custom_group", id),
        Selection::Category(id) => stored("category", id),
        _ => Ok(SortBy::Manual),
    }
}

/// Close to Java's default collator: accents and then case only break ties, small letters first.
// shortcut: no locale rules (Swedish å after z); use a real collator if people report the order.
fn collation_key(s: &str) -> (String, String, Vec<bool>) {
    let low: String = s.nfd().flat_map(char::to_lowercase).collect();
    (low.chars().filter(|&c| !is_combining_mark(c)).collect(), low, s.chars().map(char::is_uppercase).collect())
}

pub(crate) fn sort(list: &mut [ChannelItem], by: SortBy) {
    match by {
        SortBy::Manual => {}
        // The playlist's order: its channel numbers, then (none) the order it was first listed in.
        SortBy::Playlist => list.sort_by_key(|c| (c.playlist_number.is_none(), c.playlist_number, c.id)),
        SortBy::Az => list.sort_by_cached_key(|c| collation_key(&c.name)),
        SortBy::Number => list.sort_by_cached_key(|c| (c.number.is_none(), c.number, collation_key(&c.name))),
    }
}

/// The channels of a live entry, sorted as it is set; `tv_country` is for the automatic guide.
pub fn channels(db: &Db, active: i64, sel: Selection, s: &Settings, tv_country: Option<&str>) -> Result<Vec<ChannelItem>> {
    let by = sort_of(db, active, sel, s)?;
    // A genre holds its categories' channels, or (automatic guide) its own ids.
    let (mut categories, mut ids) = (vec![], None);
    if let Selection::Genre(g) = sel {
        if auto_guide(s).is_some() {
            ids = Some(auto_guide_of(db, active, s, tv_country)?.into_iter().find(|x| x.0 == g).map_or(vec![], |x| x.1));
        } else {
            let items = rail(db, active, Kind::Live, s, tv_country)?;
            let cats: Vec<(i64, &str, i64)> = items.iter().filter_map(|i| match i.selection { Selection::Category(id) => Some((id, i.title.as_str(), i.count)), _ => None }).collect();
            categories = category_genres(&cats).into_iter().find(|x| x.0 == g).map_or(vec![], |x| x.1);
        }
    }
    let (mut list, archive) = db.read(|c| {
        let strip = name_strip(c, active, s)?;
        let mut list = Vec::new();
        if let Some(ids) = &ids { list = channels_by_id(c, ids, true, &strip)?; }
        for sel in categories.iter().map(|&id| Selection::Category(id)).chain([sel]) {
            if let Some((from, p)) = source(sel, active, s.favourites_per_playlist) { list.append(&mut rows(c, &from, &p, &strip)?); }
        }
        // A merged channel shows catch-up when any copy merged into it has it.
        let archive: HashMap<i64, i64> = all(c, "SELECT m.mergedInto, max(m.archiveDays) FROM channel m JOIN channel h ON h.id = m.mergedInto \
            WHERE h.archiveDays IS NULL AND m.archiveDays IS NOT NULL AND m.hidden = 0 GROUP BY m.mergedInto", [], |r| Ok((r.get(0)?, r.get(1)?)))?.into_iter().collect();
        Ok((list, archive))
    })?;
    if s.hide_header_channels { list.retain(|c| !is_header_channel(&c.raw_name)); }
    sort(&mut list, by);
    for (i, ch) in list.iter_mut().enumerate() {
        if let Some(&d) = archive.get(&ch.id) { ch.archive_days = Some(d); }
        // Shown only, never saved.
        if s.number_per_category { ch.number = Some(i as i64 + 1); }
    }
    Ok(list)
}

/// Every channel of a category, hidden ones included, in guide order (Manage channels).
pub fn manage_channels(db: &Db, category: i64, s: &Settings) -> Result<Vec<ChannelItem>> {
    db.read(|c| {
        let active = one(c, "SELECT providerId FROM category WHERE id = ?", [category], |r| r.get(0))?.unwrap_or(0);
        rows(c, &format!("{WITH_CATEGORY} WHERE ch.categoryId = ?1 AND ch.mergedInto IS NULL ORDER BY {GUIDE_ORDER}"), &[category], &name_strip(c, active, s)?)
    })
}

/// Shown channels whose number is `n`; a number the user gave comes first.
pub fn channels_by_number(db: &Db, active: i64, n: i64, s: &Settings) -> Result<Vec<ChannelItem>> {
    db.read(|c| rows(c, &format!("{WITH_CATEGORY} WHERE ch.providerId = ?1 AND {SHOWN} AND coalesce(k.hidden, 0) = 0 AND coalesce(ch.customNumber, ch.number) = ?2 ORDER BY ch.customNumber IS NULL, ch.id"), &[active, n], &name_strip(c, active, s)?))
}

/// These channels, in this order, those still shown.
pub fn by_ids(db: &Db, active: i64, ids: &[i64], s: &Settings) -> Result<Vec<ChannelItem>> { db.read(|c| channels_by_id(c, ids, true, &name_strip(c, active, s)?)) }

/// Whether the playlist has any live channel at all, hidden ones included.
pub fn has_channels(db: &Db, provider: i64) -> Result<bool> { db.read(|c| c.query_row("SELECT EXISTS (SELECT 1 FROM channel WHERE providerId = ?)", [provider], |r| r.get(0))) }

/// Every category of a kind, hidden ones included (the settings pages).
pub fn categories(db: &Db, provider: i64, kind: Kind) -> Result<Vec<CategoryRow>> {
    db.read(|c| all(c, "SELECT * FROM category WHERE providerId = ? AND kind = ? ORDER BY sortOrder, name", params![provider, kind], CategoryRow::from_row))
}

/// The user's categories; with "Your categories in every playlist" those of every playlist in use.
pub fn groups(db: &Db, active: i64, s: &Settings) -> Result<Vec<CustomGroupRow>> {
    db.read(|c| all(c, "SELECT g.* FROM custom_group g JOIN provider p ON p.id = g.providerId WHERE g.providerId = ?1 OR ?2 AND p.enabled = 1 ORDER BY g.sortOrder, g.name", params![active, s.global_groups], CustomGroupRow::from_row))
}
pub fn groups_of(db: &Db, channel: i64) -> Result<Vec<i64>> { db.read(|c| all(c, "SELECT groupId FROM custom_group_channel WHERE channelId = ?", [channel], |r| r.get(0))) }
/// How many shown channels each of the user's categories holds.
pub(crate) fn group_counts(db: &Db) -> Result<HashMap<i64, i64>> {
    Ok(db.read(|c| all(c, &format!("SELECT gc.groupId, count(*) FROM custom_group_channel gc JOIN channel ch ON ch.id = gc.channelId AND {SHOWN} GROUP BY gc.groupId"), [], |r| Ok((r.get(0)?, r.get(1)?))))?.into_iter().collect())
}

/// Items per category of a playlist.
fn category_counts(c: &Connection, provider: i64, kind: Kind) -> rusqlite::Result<HashMap<Option<i64>, i64>> {
    let (table, shown) = match kind { Kind::Live => ("channel ch", " AND ch.hidden = 0 AND ch.mergedInto IS NULL"), Kind::Movie => ("movie", ""), Kind::Series => ("series", "") };
    Ok(all(c, &format!("SELECT categoryId, count(*) FROM {table} WHERE providerId = ?{shown} GROUP BY categoryId"), [provider], |r| Ok((r.get(0)?, r.get(1)?)))?.into_iter().collect())
}

/// The shown categories of a kind that hold something, their names cleaned.
fn category_items(c: &Connection, provider: i64, kind: Kind, strip: &str) -> rusqlite::Result<Vec<RailItem>> {
    let strip = parse_strip_list(strip);
    let n = category_counts(c, provider, kind)?;
    let cats = all(c, "SELECT id, name, customName, parentalLock FROM category WHERE providerId = ? AND kind = ? AND hidden = 0 ORDER BY sortOrder, name", params![provider, kind],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, bool>(3)?)))?;
    Ok(cats.into_iter().filter_map(|(id, name, custom, locked)| Some(RailItem { selection: Selection::Category(id), title: category_name(&name, custom.as_deref(), &strip), count: *n.get(&Some(id))?, locked })).collect())
}

/// The automatic guide's country ("" = all); None = switched off.
fn auto_guide(s: &Settings) -> Option<&str> { s.on("autoGuide").then(|| s.word("autoGuideCountry")) }

fn auto_guide_of(db: &Db, active: i64, s: &Settings, tv_country: Option<&str>) -> Result<Vec<(Genre, Vec<i64>)>> {
    let rows = db.read(|c| all(c, "SELECT ch.id, coalesce(ch.customName, ch.name), c.name, c.country, (SELECT e.genre FROM epg_link l JOIN epg_channel e \
        ON e.sourceId = l.sourceId AND e.xmltvId = l.xmltvId WHERE l.channelId = ch.id AND e.genre IS NOT NULL LIMIT 1) \
        FROM channel ch LEFT JOIN category c ON c.id = ch.categoryId \
        WHERE ch.providerId = ? AND ch.hidden = 0 AND ch.mergedInto IS NULL AND ch.parentalLock = 0 AND coalesce(c.hidden, 0) = 0 AND coalesce(c.parentalLock, 0) = 0 \
        ORDER BY c.sortOrder, coalesce(ch.customNumber, ch.number) IS NULL, coalesce(ch.customNumber, ch.number), ch.id", [active],
        |r| Ok(AutoRow { id: r.get(0)?, name: r.get(1)?, category: r.get(2)?, country: r.get(3)?, guide_genre: r.get(4)? })))?;
    Ok(auto_genres(&rows, auto_guide(s).unwrap_or(""), tv_country))
}

fn genre_title(g: Genre) -> String { let n = g.name(); format!("{}{}", &n[..1], n[1..].to_lowercase()) }

/// What the category list of `kind` shows, with counts, in 1.5's order. Empty entries are left out.
pub fn rail(db: &Db, active: i64, kind: Kind, s: &Settings, tv_country: Option<&str>) -> Result<Vec<RailItem>> {
    if kind != Kind::Live { return vod_rail(db, active, kind, s); }
    let groups = groups(db, active, s)?;
    let n = group_counts(db)?;
    let mut items = db.read(|c| {
        let strip = one(c, "SELECT categoryStrip FROM provider WHERE id = ?", [active], |r| r.get::<_, String>(0))?.unwrap_or_default();
        let count = |sel| -> rusqlite::Result<i64> {
            let (from, p) = source(sel, active, s.favourites_per_playlist).expect("a stored entry");
            c.query_row(&format!("SELECT count(*) FROM (SELECT 1 FROM {from})"), params_from_iter(p), |r| r.get(0))
        };
        let cats = category_items(c, active, Kind::Live, &strip)?;
        let at = |p: GroupPlacement| groups.iter().filter(move |g| g.placement == p).map(|g| item(Selection::Group(g.id), &g.name, *n.get(&g.id).unwrap_or(&0)));
        let mut l: Vec<RailItem> = at(GroupPlacement::Top).collect();
        l.push(item(Selection::Favourites, "★ Favourites", count(Selection::Favourites)?));
        if s.show_recent { l.push(item(Selection::Recent, "Recently Watched", count(Selection::Recent)?)); }
        if s.catch_up_on && s.show_catch_up_category { l.push(item(Selection::CatchUp, "Catch-Up", count(Selection::CatchUp)?)); }
        if s.all_channels { l.push(item(Selection::All, "All Channels", cats.iter().map(|i| i.count).sum::<i64>().min(ALL_LIMIT))); }
        l.extend(at(GroupPlacement::Normal));
        l.extend(cats);
        l.extend(at(GroupPlacement::Bottom));
        l.retain(|i| i.count > 0);
        Ok(l)
    })?;
    if s.categories_az { categories_az(&mut items); }
    let genres: Vec<RailItem> = if auto_guide(s).is_some() {
        auto_guide_of(db, active, s, tv_country)?.into_iter().map(|(g, ids)| item(Selection::Genre(g), &genre_title(g), ids.len() as i64)).collect()
    } else if s.on("genreGroups") {
        let cats: Vec<(i64, &str, i64)> = items.iter().filter_map(|i| match i.selection { Selection::Category(id) => Some((id, i.title.as_str(), i.count)), _ => None }).collect();
        category_genres(&cats).into_iter().map(|(g, _, count)| item(Selection::Genre(g), &genre_title(g), count)).collect()
    } else { vec![] };
    // After the app's own entries, above the playlist's categories.
    let at = items.iter().rposition(|i| matches!(i.selection, Selection::All | Selection::CatchUp | Selection::Recent | Selection::Favourites)).map_or(0, |i| i + 1);
    items.splice(at..at, genres);
    Ok(items)
}

fn ignoring_case(s: &str) -> String { s.to_uppercase().to_lowercase() }
/// The playlist's categories in A–Z order; the other entries keep their places.
fn categories_az(items: &mut [RailItem]) {
    let mut az: Vec<RailItem> = items.iter().filter(|i| matches!(i.selection, Selection::Category(_))).cloned().collect();
    az.sort_by_cached_key(|i| ignoring_case(&i.title));
    for (slot, i) in items.iter_mut().filter(|i| matches!(i.selection, Selection::Category(_))).zip(az) { *slot = i; }
}

/// A playlist other than the active one: a section of the category lists.
#[derive(Clone, Debug, PartialEq)]
pub struct OtherPlaylist { pub provider_id: i64, pub name: String, pub items: Vec<RailItem> }

/// The other playlists in use with something to show. With Favourites per playlist each lists its own first (live);
/// open an entry with its playlist's id as the active one.
pub fn other_playlists(db: &Db, active: i64, kind: Kind, s: &Settings) -> Result<Vec<OtherPlaylist>> {
    let mut out = vec![];
    for p in playlists(db)?.into_iter().filter(|p| p.id != active && p.enabled && p.loads(kind)) {
        let mut items = db.read(|c| category_items(c, p.id, kind, &p.category_strip))?;
        if s.categories_az { categories_az(&mut items); }
        if kind == Kind::Live && s.favourites_per_playlist {
            let n = db.read(|c| {
                let (from, args) = source(Selection::Favourites, p.id, true).expect("a stored entry");
                c.query_row(&format!("SELECT count(*) FROM (SELECT 1 FROM {from})"), params_from_iter(args), |r| r.get(0))
            })?;
            if n > 0 { items.insert(0, item(Selection::Favourites, "★ Favourites", n)); }
        }
        if !items.is_empty() { out.push(OtherPlaylist { provider_id: p.id, name: p.name, items }); }
    }
    Ok(out)
}

// Films and series.

fn table(kind: Kind) -> &'static str { if kind == Kind::Series { "series" } else { "movie" } }

/// Titles to show without the playlist's tags: "TOP - ", "NF | ", "[EN] ", "UK: " (a longer word before a colon is often the title).
fn tidy_title(name: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[\[(|]?[A-Z0-9+]{2,5}[\])|]?\s*[-|]\s+|[A-Z]{2}:\s*|[\[(|][A-Z0-9+]{2,5}[\])|]\s*)").unwrap());
    let one = TAG.replace(name, "");
    let two = TAG.replace(&one, "");
    if two.trim().is_empty() { name.into() } else { two.into_owned() }
}

/// The titles of `kind` matching `tail` (a WHERE, with an ORDER BY if any; `m` is the title, `k` its category).
pub(crate) fn titles(c: &Connection, kind: Kind, tail: &str, p: &[i64], s: &Settings) -> rusqlite::Result<Vec<VodItem>> {
    let sql = format!("SELECT m.id, m.providerId, m.categoryId, m.name, m.poster, m.year, m.rating, coalesce(k.parentalLock, 0) FROM {} m LEFT JOIN category k ON k.id = m.categoryId WHERE {tail}", table(kind));
    all(c, &sql, params_from_iter(p), |r| {
        let name: String = r.get(3)?;
        Ok(VodItem { id: r.get(0)?, provider_id: r.get(1)?, category_id: r.get(2)?, name: if s.vod_tidy_titles { tidy_title(&name) } else { name }, poster: r.get(4)?, year: r.get(5)?, rating: r.get(6)?, locked: r.get(7)? })
    })
}

/// These titles, in the order of `ids`.
pub(crate) fn titles_by_id(c: &Connection, kind: Kind, ids: &[i64], s: &Settings) -> rusqlite::Result<Vec<VodItem>> {
    let mut found = HashMap::new();
    for part in ids.chunks(crate::db::CHUNK) {
        for t in titles(c, kind, &format!("m.id IN ({})", marks(part.len())), part, s)? { found.insert(t.id, t); }
    }
    Ok(ids.iter().filter_map(|id| found.remove(id)).collect())
}

pub fn titles_of(db: &Db, kind: Kind, ids: &[i64], s: &Settings) -> Result<Vec<VodItem>> { db.read(|c| titles_by_id(c, kind, ids, s)) }

/// The first of each title: the same film from two playlists or categories shows once. Two years known and different = two films.
fn once_per_title(items: Vec<VodItem>) -> Vec<VodItem> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\[(|]?[A-Z0-9+]{2,5}[\])|]?\s*[-|:]\s+").unwrap());
    static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[(\[]((?:19|20)\d{2})[)\]]").unwrap());
    let mut seen: HashMap<String, Vec<Option<i64>>> = HashMap::new();
    items.into_iter().filter(|i| {
        let title = fold_for_search(&YEAR.replace_all(&TAG.replace(&i.name, ""), " ")).trim().to_string();
        let year = YEAR.captures(&i.name).and_then(|m| m[1].parse().ok()).or(i.year);
        if title.is_empty() { return true; }
        let years = seen.entry(title).or_default();
        let new = years.iter().all(|&y| y.is_some() && year.is_some() && y != year);
        if new { years.push(year); }
        new
    }).collect()
}

/// Films left part-way, and series with an episode in progress or one watched in the last 30 days (the next is due).
fn continue_watching(db: &Db, active: i64, kind: Kind, s: &Settings) -> Result<Vec<VodItem>> {
    let recent = now_ms() - 30 * 24 * 3_600_000;
    let mut seen = HashSet::new();
    let ids: Vec<i64> = progress(db, active)?.into_iter().filter(|r| r.kind == kind && seen.insert(r.item_id)) // newest row of each
        .filter(|r| !r.completed || kind == Kind::Series && r.updated_at > recent).map(|r| r.item_id).collect();
    Ok(once_per_title(db.read(|c| titles_by_id(c, kind, &ids, s))?))
}

fn favourite_titles(db: &Db, active: i64, kind: Kind, s: &Settings) -> Result<Vec<VodItem>> {
    db.read(|c| {
        let ids: Vec<i64> = all(c, "SELECT f.itemId FROM favourite f JOIN provider p ON p.id = f.providerId WHERE f.kind = ?1 AND (f.providerId = ?2 OR NOT ?3 AND p.enabled = 1) \
            ORDER BY f.sortOrder, f.addedAt DESC", params![kind, active, s.favourites_per_playlist], |r| r.get(0))?;
        titles_by_id(c, kind, &ids, s)
    })
}

/// Favourites still to watch: a film not finished; a series with nothing finished, or with a known episode not finished.
fn unwatched_favourites(db: &Db, active: i64, kind: Kind, s: &Settings) -> Result<Vec<VodItem>> {
    let mut finished: HashMap<i64, HashSet<String>> = HashMap::new();
    for r in progress(db, active)?.into_iter().filter(|r| r.kind == kind && r.completed) { finished.entry(r.item_id).or_default().insert(r.episode); }
    let favs = favourite_titles(db, active, kind, s)?;
    db.read(|c| {
        let mut out = vec![];
        for f in favs {
            let todo = match finished.get(&f.id) {
                None => true,
                Some(seen) => kind == Kind::Series && all(c, "SELECT remoteId FROM episode WHERE seriesId = ?", [f.id], |r| r.get::<_, String>(0))?.iter().any(|e| !seen.contains(e)),
            };
            if todo { out.push(f); }
        }
        Ok(out)
    })
}

fn vod_rail(db: &Db, active: i64, kind: Kind, s: &Settings) -> Result<Vec<RailItem>> {
    let shown = db.read(|c| {
        let strip = one(c, "SELECT categoryStrip FROM provider WHERE id = ?", [active], |r| r.get::<_, String>(0))?.unwrap_or_default();
        category_items(c, active, kind, &strip)
    })?;
    let cont = continue_watching(db, active, kind, s)?.len() as i64;
    let favs = favourite_titles(db, active, kind, s)?.len() as i64;
    let mut l = vec![];
    if cont > 0 { l.push(item(Selection::Continue, "Continue Watching", cont)); }
    if s.vod_recently_added && !shown.is_empty() { l.push(item(Selection::RecentlyAdded, "Recently Added", shown.iter().map(|i| i.count).sum::<i64>().min(RECENT_TITLES as i64))); }
    if s.vod_unwatched_favs {
        let n = unwatched_favourites(db, active, kind, s)?.len() as i64;
        if n > 0 { l.push(item(Selection::UnwatchedFavourites, "Unwatched Favourites", n)); }
    }
    l.extend(shown);
    // Favourites tops the list, unless Continue watching is to come first.
    if favs > 0 { l.insert((s.continue_first && cont > 0) as usize, item(Selection::Favourites, "★ Favourites", favs)); }
    Ok(l)
}

/// The first `most` titles of an entry: a row of posters shows only a few of what may be thousands.
pub fn first_titles(db: &Db, active: i64, kind: Kind, sel: Selection, most: usize, s: &Settings) -> Result<Vec<VodItem>> {
    let mut l = vods(db, active, kind, sel, most as i64, s)?;
    l.truncate(most);
    Ok(l)
}

/// The titles of an entry, `most` of them where the database can stop there; -1 = the whole list.
fn vods(db: &Db, active: i64, kind: Kind, sel: Selection, most: i64, s: &Settings) -> Result<Vec<VodItem>> {
    // Playlist order = first seen, by id.
    let by = match s.vod_sort { VodSort::Playlist => "m.id", VodSort::Az => "m.name, m.id", VodSort::Added => "m.addedAt DESC, m.id" };
    match sel {
        Selection::Continue => continue_watching(db, active, kind, s),
        Selection::Favourites => favourite_titles(db, active, kind, s),
        Selection::UnwatchedFavourites => unwatched_favourites(db, active, kind, s),
        Selection::Category(id) => db.read(|c| titles(c, kind, &format!("m.categoryId = ? ORDER BY {by} LIMIT {most}"), &[id], s)),
        Selection::All => {
            let ids: Vec<i64> = std::iter::once(active).chain(other_playlists(db, active, kind, s)?.iter().map(|p| p.provider_id)).collect();
            db.read(|c| titles(c, kind, &format!("m.categoryId IN (SELECT id FROM category WHERE providerId IN ({}) AND hidden = 0) ORDER BY {by} LIMIT {most}", marks(ids.len())), &ids, s))
        }
        Selection::RecentlyAdded => db.read(|c| titles(c, kind, &format!("m.categoryId IN (SELECT id FROM category WHERE providerId = ? AND hidden = 0) ORDER BY m.addedAt DESC, m.id LIMIT {RECENT_TITLES}"), &[active], s)),
        _ => Ok(vec![]),
    }
}
pub fn movies(db: &Db, active: i64, sel: Selection, s: &Settings) -> Result<Vec<VodItem>> { vods(db, active, Kind::Movie, sel, -1, s) }
pub fn series(db: &Db, active: i64, sel: Selection, s: &Settings) -> Result<Vec<VodItem>> { vods(db, active, Kind::Series, sel, -1, s) }

/// The playlist Movies or Series shows: the active one if it has the kind, else the first that does; while none has any, the first that loads it.
pub fn vod_playlist(db: &Db, active: Option<i64>, kind: Kind) -> Result<Option<i64>> {
    let l = playlists(db)?;
    let loading: Vec<i64> = l.iter().filter(|p| Some(p.id) == active).chain(l.iter().filter(|p| p.enabled)).filter(|p| p.loads(kind)).map(|p| p.id).collect();
    let filled: Vec<i64> = db.read(|c| all(c, &format!("SELECT id FROM provider WHERE EXISTS (SELECT 1 FROM {} WHERE providerId = provider.id)", table(kind)), [], |r| r.get(0)))?;
    Ok(loading.iter().copied().find(|id| filled.contains(id)).or(loading.first().copied()).or(active))
}

// Favourites, recents and watch positions.

/// Favourites of one kind in every playlist.
pub fn favourite_ids(db: &Db, kind: Kind) -> Result<HashSet<i64>> { Ok(db.read(|c| all(c, "SELECT itemId FROM favourite WHERE kind = ?", [kind], |r| r.get(0)))?.into_iter().collect()) }

pub fn set_favourite(db: &Db, provider: i64, kind: Kind, item: i64, on: bool) -> Result<()> {
    db.tx(|c| if on { FavouriteRow { provider_id: provider, kind, item_id: item, added_at: now_ms(), sort_order: 0 }.insert(c).map(|_| ()) }
        else { c.execute("DELETE FROM favourite WHERE providerId = ? AND kind = ? AND itemId = ?", params![provider, kind, item]).map(|_| ()) })
}

/// A channel started full screen: a re-watch moves it to the front, and only the newest are kept.
pub fn watched(db: &Db, provider: i64, channel: i64) -> Result<()> { record(db, provider, channel, now_ms()) }
fn record(db: &Db, provider: i64, channel: i64, at: i64) -> Result<()> {
    db.tx(|c| {
        // A playlist update can remove a channel while it is open.
        if one(c, "SELECT 1 FROM channel WHERE id = ?", [channel], |_| Ok(()))?.is_none() { return Ok(()); }
        RecentChannelRow { provider_id: provider, channel_id: channel, watched_at: at }.insert(c)?;
        // Hidden channels don't count towards the cap; their rows go too.
        c.execute("DELETE FROM recent_channel WHERE providerId = ?1 AND channelId NOT IN (SELECT r.channelId FROM recent_channel r JOIN channel ch ON ch.id = r.channelId \
            WHERE r.providerId = ?1 AND ch.hidden = 0 AND ch.mergedInto IS NULL ORDER BY r.watchedAt DESC LIMIT ?2)", [provider, RECENT_CAP]).map(|_| ())
    })
}
pub fn remove_recent(db: &Db, channel: i64) -> Result<()> { db.tx(|c| c.execute("DELETE FROM recent_channel WHERE channelId = ?", [channel]).map(|_| ())) }
/// Clear watch history: recents and every watch position.
pub fn clear_history(db: &Db) -> Result<()> { db.tx(|c| c.execute_batch("DELETE FROM recent_channel; DELETE FROM progress")) }

/// Watch positions of the playlists in use, newest first.
pub fn progress(db: &Db, active: i64) -> Result<Vec<ProgressRow>> {
    db.read(|c| all(c, "SELECT g.* FROM progress g JOIN provider p ON p.id = g.providerId WHERE g.providerId = ? OR p.enabled = 1 ORDER BY g.updatedAt DESC", [active], ProgressRow::from_row))
}

/// Played to the end: 95 % in, or under 2 minutes (the credits) left.
pub fn is_watched(position_ms: i64, duration_ms: i64) -> bool { duration_ms > 0 && (position_ms >= duration_ms * 95 / 100 || duration_ms - position_ms < 120_000) }

/// Remembers where a film or episode (`episode` = its remote id, "" for a film) was left. `ended`: it played out. False when it was too short to count.
pub fn save_progress(db: &Db, provider: i64, kind: Kind, item: i64, episode: &str, position_ms: i64, duration_ms: i64, ended: bool) -> Result<bool> {
    let done = ended || is_watched(position_ms, duration_ms);
    if !done && position_ms < MIN_PROGRESS_MS { return Ok(false); }
    let row = ProgressRow { provider_id: provider, kind, item_id: item, position_ms: if done { 0 } else { position_ms }, duration_ms, updated_at: now_ms(), completed: done, episode: episode.into() };
    db.tx(|c| row.insert(c).map(|_| true))
}

const ONE_PROGRESS: &str = "providerId = ? AND kind = ? AND itemId = ? AND episode = ?";
fn mark(c: &Connection, provider: i64, kind: Kind, item: i64, episode: &str, at: i64) -> rusqlite::Result<()> {
    let duration = one(c, &format!("SELECT durationMs FROM progress WHERE {ONE_PROGRESS}"), params![provider, kind, item, episode], |r| r.get(0))?.unwrap_or(0);
    ProgressRow { provider_id: provider, kind, item_id: item, position_ms: 0, duration_ms: duration, updated_at: at, completed: true, episode: episode.into() }.insert(c).map(|_| ())
}
/// Mark watched (Play then starts over) or unwatched (forgets the position too).
pub fn set_watched(db: &Db, provider: i64, kind: Kind, item: i64, episode: &str, watched: bool) -> Result<()> {
    db.tx(|c| if watched { mark(c, provider, kind, item, episode, now_ms()) }
        else { c.execute(&format!("DELETE FROM progress WHERE {ONE_PROGRESS}"), params![provider, kind, item, episode]).map(|_| ()) })
}
/// These episodes (in order) watched together; the last counts as watched last, so the one after it is next.
pub fn set_episodes_watched(db: &Db, provider: i64, series: i64, episodes: &[&str]) -> Result<()> {
    let at = now_ms() - episodes.len() as i64;
    db.tx(|c| {
        let done: HashSet<String> = all(c, "SELECT episode FROM progress WHERE providerId = ? AND kind = 'SERIES' AND itemId = ? AND completed", [provider, series], |r| r.get(0))?.into_iter().collect();
        let todo = episodes.iter().enumerate().filter(|(i, e)| !done.contains(**e) || *i + 1 == episodes.len());
        for (n, (_, e)) in todo.enumerate() { mark(c, provider, Kind::Series, series, e, at + n as i64)?; }
        Ok(())
    })
}
/// Takes a title out of Continue watching: forgets where it (a series: every episode) was left.
pub fn remove_from_continue(db: &Db, provider: i64, kind: Kind, item: i64) -> Result<()> {
    db.tx(|c| c.execute("DELETE FROM progress WHERE providerId = ? AND kind = ? AND itemId = ?", params![provider, kind, item]).map(|_| ()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{db::test_db, edit, sync::tests::{Fake, exec, run}};

    pub fn provider(db: &Db, name: &str) -> i64 { db.save_provider(&ProviderRow { name: name.into(), url: "http://x/list.m3u".into(), enabled: true, ..Default::default() }).unwrap() }
    pub fn cat_of(db: &Db, p: i64, kind: Kind, remote: &str, order: i64, hidden: bool) -> i64 {
        db.tx(|c| CategoryRow { provider_id: p, kind, remote_id: remote.into(), name: remote.into(), sort_order: order, hidden, ..Default::default() }.insert(c)).unwrap()
    }
    pub fn cat(db: &Db, p: i64, remote: &str, order: i64) -> i64 { cat_of(db, p, Kind::Live, remote, order, false) }
    pub fn add(db: &Db, row: ChannelRow) -> i64 { db.tx(|c| ChannelRow { stream_url: format!("http://s/{}", row.remote_id), ..row.clone() }.insert(c)).unwrap() }
    pub fn row(p: i64, cat: i64, r: &str) -> ChannelRow { ChannelRow { provider_id: p, category_id: (cat > 0).then_some(cat), remote_id: r.into(), name: r.into(), ..Default::default() } }
    pub fn ch(db: &Db, p: i64, cat: i64, r: &str) -> i64 { add(db, row(p, cat, r)) }
    pub fn film(db: &Db, p: i64, cat: i64, name: &str, added: i64) -> i64 {
        db.tx(|c| MovieRow { provider_id: p, category_id: Some(cat), remote_id: name.into(), name: name.into(), added_at: added, ..Default::default() }.insert(c)).unwrap()
    }
    fn fav(db: &Db, p: i64, channel: i64, at: i64) { db.tx(|c| FavouriteRow { provider_id: p, kind: Kind::Live, item_id: channel, added_at: at, sort_order: 0 }.insert(c)).unwrap(); }
    fn s() -> Settings { Settings::default() }
    fn keys(db: &Db, p: i64, s: &Settings) -> Vec<String> { rail(db, p, Kind::Live, s, None).unwrap().iter().map(|i| i.selection.key()).collect() }
    fn counts(db: &Db, p: i64, s: &Settings) -> Vec<i64> { rail(db, p, Kind::Live, s, None).unwrap().iter().map(|i| i.count).collect() }
    fn count_of(db: &Db, p: i64, s: &Settings, sel: Selection) -> i64 { rail(db, p, Kind::Live, s, None).unwrap().into_iter().find(|i| i.selection == sel).unwrap().count }
    fn remote(db: &Db, id: i64) -> String { db.read(|c| c.query_row("SELECT remoteId FROM channel WHERE id = ?", [id], |r| r.get(0))).unwrap() }
    fn list(db: &Db, p: i64, sel: Selection) -> Vec<String> { channels(db, p, sel, &s(), None).unwrap().iter().map(|c| remote(db, c.id)).collect() }
    fn ids(l: &[ChannelItem]) -> Vec<i64> { l.iter().map(|c| c.id).collect() }
    fn group(db: &Db, p: i64, name: &str, members: &[i64]) -> i64 {
        let g = edit::create_group(db, p, name).unwrap();
        for &m in members { edit::add_to_group(db, g, m).unwrap(); }
        g
    }

    // RailRepositoryTest
    #[test] fn rail_order() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let c1 = cat(&db, p, "c1", 0); let c2 = cat_of(&db, p, Kind::Live, "c2", 1, true);
        let a = ch(&db, p, c1, "a"); ch(&db, p, c2, "b"); fav(&db, p, a, 1);
        let g = group(&db, p, "Mine", &[a]);
        assert_eq!(keys(&db, p, &s()), ["fav".into(), format!("g{g}"), format!("c{c1}")]);
        assert_eq!(counts(&db, p, &s()), [1, 1, 1]);
    }
    #[test] fn other_playlists_list_their_own_favourites() {
        let (_d, db) = test_db(); let (a, b) = (provider(&db, "a"), provider(&db, "b"));
        let a1 = cat(&db, a, "a1", 0); fav(&db, a, ch(&db, a, a1, "x"), 1);
        let c = cat(&db, b, "b1", 0); fav(&db, b, ch(&db, b, c, "y"), 1); ch(&db, b, c, "z");
        let of = |own: bool| other_playlists(&db, a, Kind::Live, &Settings { favourites_per_playlist: own, ..s() }).unwrap()[0].items.iter().map(|i| (i.selection, i.count)).collect::<Vec<_>>();
        assert_eq!(of(true), [(Selection::Favourites, 1), (Selection::Category(c), 2)]);
        assert_eq!(of(false), [(Selection::Category(c), 2)]);
    }
    #[test] fn all_channels_are_those_of_the_shown_categories_in_order() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let c2 = cat(&db, p, "z", 0); let c1 = cat(&db, p, "a", 1); let gone = cat_of(&db, p, Kind::Live, "g", 2, true);
        ch(&db, p, c1, "3"); ch(&db, p, c2, "2"); ch(&db, p, c2, "1"); add(&db, ChannelRow { hidden: true, ..row(p, c2, "h") }); ch(&db, p, gone, "x");
        let st = Settings { all_channels: true, ..s() };
        assert_eq!(count_of(&db, p, &st, Selection::All), 3);
        assert_eq!(channels(&db, p, Selection::All, &st, None).unwrap().iter().map(|c| c.name.clone()).collect::<Vec<_>>(), ["1", "2", "3"]);
    }
    #[test] fn sort_by_number_goes_by_the_numbers_shown() {
        let c = |id, n: Option<i64>, custom: Option<i64>| ChannelItem { id, name: id.to_string(), number: custom.or(n), playlist_number: n, ..Default::default() };
        let mut l = [c(1, Some(5), None), c(2, Some(9), Some(1)), c(3, None, None), c(4, Some(3), None)];
        sort(&mut l, SortBy::Number);
        assert_eq!(ids(&l), [2, 4, 1, 3]);
    }
    #[test] fn global_groups_show_other_playlists_groups_with_their_channels() {
        let (_d, db) = test_db(); let (p1, p2) = (provider(&db, "one"), provider(&db, "two"));
        let a = ch(&db, p1, cat(&db, p1, "c1", 0), "a"); let b = ch(&db, p2, cat(&db, p2, "c2", 0), "b");
        let g = group(&db, p2, "Mixed", &[a, b]);
        assert!(!keys(&db, p1, &s()).contains(&format!("g{g}")));
        let st = Settings { global_groups: true, ..s() };
        assert_eq!(count_of(&db, p1, &st, Selection::Group(g)), 2);
        let mut l = list(&db, p1, Selection::Group(g)); l.sort();
        assert_eq!(l, ["a", "b"]);
    }
    #[test] fn placement_orders_rail() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let cp = cat(&db, p, "P", 0); let a = ch(&db, p, cp, "a"); fav(&db, p, a, 1);
        let [ga, gb, gc] = ["A", "B", "C"].map(|n| group(&db, p, n, &[a]));
        edit::place_group(&db, ga, GroupPlacement::Top).unwrap();
        edit::place_group(&db, gc, GroupPlacement::Bottom).unwrap();
        assert_eq!(keys(&db, p, &s()), [format!("g{ga}"), "fav".into(), format!("g{gb}"), format!("c{cp}"), format!("g{gc}")]);
    }
    #[test] fn empty_entries_omitted() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let c1 = cat(&db, p, "c1", 0); cat(&db, p, "empty", 1); ch(&db, p, c1, "a");
        group(&db, p, "Nothing yet", &[]);
        assert_eq!(keys(&db, p, &s()), [format!("c{c1}")]);
    }
    #[test] fn custom_group_keeps_insertion_order() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let c1 = cat(&db, p, "c1", 0);
        let [x, y, z] = ["x", "y", "z"].map(|r| ch(&db, p, c1, r));
        let g = group(&db, p, "Mine", &[z, x, y]);
        edit::add_to_group(&db, g, z).unwrap(); // already in: stays where it was
        edit::set_sort_stored(&db, Selection::Group(g), SortBy::Manual).unwrap(); // as stored: the screen's default is the playlist's order
        assert_eq!(list(&db, p, Selection::Group(g)), ["z", "x", "y"]);
        assert_eq!(groups_of(&db, x).unwrap(), [g]);
    }
    #[test] fn hidden_channel_excluded_from_favourites() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let c1 = cat(&db, p, "c1", 0);
        let a = ch(&db, p, c1, "a"); let b = add(&db, ChannelRow { hidden: true, ..row(p, c1, "b") }); let c = ch(&db, p, c1, "c");
        fav(&db, p, a, 1); fav(&db, p, b, 2); fav(&db, p, c, 3);
        // The playlist's order is the default sort; unsorted, newest first.
        let st = Settings { favourites_sort_by: Some(SortBy::Manual), ..s() };
        assert_eq!(ids(&channels(&db, p, Selection::Favourites, &st, None).unwrap()), [c, a]);
        assert_eq!(count_of(&db, p, &s(), Selection::Favourites), 2);
    }
    #[test] fn deleting_channel_removes_it_from_groups() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let a = ch(&db, p, cat(&db, p, "c1", 0), "a");
        group(&db, p, "Mine", &[a]);
        exec(&db, "DELETE FROM channel");
        assert!(groups_of(&db, a).unwrap().is_empty());
        assert!(keys(&db, p, &s()).is_empty());
    }
    #[test] fn rail_shows_recent_after_favourites() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let c1 = cat(&db, p, "c1", 0); let a = ch(&db, p, c1, "a"); fav(&db, p, a, 1);
        record(&db, p, a, 5).unwrap();
        assert_eq!(keys(&db, p, &s()), ["fav".into(), "recent".into(), format!("c{c1}")]);
        assert_eq!(list(&db, p, Selection::Recent), ["a"]);
    }
    #[test] fn catch_up_lists_channels_with_an_archive_in_shown_categories() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let shown = cat(&db, p, "a", 0); let hidden = cat_of(&db, p, Kind::Live, "b", 1, true);
        add(&db, ChannelRow { archive_days: Some(3), ..row(p, shown, "x") }); add(&db, ChannelRow { archive_days: Some(3), ..row(p, hidden, "y") }); ch(&db, p, shown, "z");
        assert_eq!(count_of(&db, p, &s(), Selection::CatchUp), 1);
        assert_eq!(list(&db, p, Selection::CatchUp), ["x"]);
    }
    #[test] fn auto_guide_uses_the_guide_and_leaves_out_hidden_and_locked() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let c1 = cat(&db, p, "Mixed", 0); let locked = cat(&db, p, "Sports locked", 1); edit::lock_category(&db, locked, true).unwrap();
        let a = ch(&db, p, c1, "Alpha"); let b = ch(&db, p, c1, "Beta Sports"); add(&db, ChannelRow { hidden: true, ..row(p, c1, "Gamma Sports") }); ch(&db, p, locked, "Delta Sports");
        let src = db.save_epg_source(&EpgSourceRow { provider_id: p, url: "u".into(), ..Default::default() }).unwrap();
        db.tx(|c| { EpgChannelRow { source_id: src, xmltv_id: "a".into(), display_name: "A".into(), normalised_name: "a".into(), genre: Some("SPORTS".into()), ..Default::default() }.insert(c)?;
            EpgLinkRow { channel_id: a, source_id: src, xmltv_id: "a".into(), ..Default::default() }.insert(c) }).unwrap();
        let mut st = s(); st.other.insert("autoGuide".into(), true.into());
        let genres: Vec<_> = rail(&db, p, Kind::Live, &st, None).unwrap().into_iter().filter(|i| matches!(i.selection, Selection::Genre(_))).collect();
        assert_eq!(genres.iter().map(|i| (i.selection.key(), i.count)).collect::<Vec<_>>(), [("genre:SPORTS".to_string(), 2)]);
        let mut got = ids(&channels(&db, p, genres[0].selection, &st, None).unwrap()); got.sort();
        assert_eq!(got, [a, b]);
    }
    // GenresTest: the genres go after Catch-up and sum their categories.
    #[test] fn genres_go_after_the_app_entries_and_sum_counts() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let [us, uk, news] = [("UK Sports", 0), ("US Sports", 1), ("UK News", 2)].map(|(n, o)| cat(&db, p, n, o));
        let a = add(&db, ChannelRow { archive_days: Some(1), ..row(p, us, "a") }); ch(&db, p, uk, "b"); ch(&db, p, news, "c"); fav(&db, p, a, 1);
        let mut st = s(); st.other.insert("genreGroups".into(), true.into());
        assert_eq!(keys(&db, p, &st), ["fav".into(), "catchup".into(), "genre:SPORTS".into(), "genre:NEWS".into(), format!("c{us}"), format!("c{uk}"), format!("c{news}")]);
        assert_eq!(count_of(&db, p, &st, Selection::Genre(Genre::Sports)), 2);
        assert_eq!(list(&db, p, Selection::Genre(Genre::Sports)), ["a", "b"]);
    }

    // ChannelDaoTest
    #[test] fn any_in_counts_hidden_channels_but_not_other_playlists() {
        let (_d, db) = test_db(); let (p, empty) = (provider(&db, "p"), provider(&db, "e"));
        add(&db, ChannelRow { hidden: true, ..row(p, 0, "h") });
        assert!(has_channels(&db, p).unwrap() && !has_channels(&db, empty).unwrap());
    }
    #[test] fn a_category_orders_by_effective_number_and_excludes_hidden() {
        let (_d, db) = test_db(); let p = provider(&db, "p"); let c = cat(&db, p, "News", 0);
        let mk = |r, number, custom_number, hidden| add(&db, ChannelRow { number: Some(number), custom_number, hidden, ..row(p, c, r) });
        mk("three", 3, None, false); mk("one", 1, None, false); mk("custom", 7, Some(0), false); mk("hid", 2, None, true);
        edit::set_sort_stored(&db, Selection::Category(c), SortBy::Manual).unwrap();
        assert_eq!(list(&db, p, Selection::Category(c)), ["custom", "one", "three"]);
    }
    #[test] fn by_number_prefers_custom_number_and_skips_hidden_and_other_providers() {
        let (_d, db) = test_db(); let (p, other) = (provider(&db, "p"), provider(&db, "o"));
        let mk = |p, r, number, custom_number, hidden| add(&db, ChannelRow { number: Some(number), custom_number, hidden, ..row(p, 0, r) });
        mk(p, "plain", 7, None, false); mk(p, "custom", 3, Some(7), false); mk(p, "moved", 7, Some(9), false); mk(p, "hid", 7, None, true); mk(other, "foreign", 7, None, false);
        let n = |n| channels_by_number(&db, p, n, &s()).unwrap().iter().map(|c| c.raw_name.clone()).collect::<Vec<_>>();
        assert_eq!((n(7), n(9), n(3)), (vec!["custom".into(), "plain".into()], vec!["moved".into()], vec![]));
    }

    // RecentDaoTest
    fn ten(db: &Db, p: i64, n: i64) -> Vec<i64> { let c = cat(db, p, "c", 0); (1..=n).map(|i| ch(db, p, c, &i.to_string())).collect() }
    #[test] fn cap_of_eight_newest_first() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        for (i, c) in ten(&db, p, 10).into_iter().enumerate() { record(&db, p, c, i as i64 + 1).unwrap(); }
        assert_eq!(list(&db, p, Selection::Recent), (3..=10).rev().map(|i: i64| i.to_string()).collect::<Vec<_>>());
    }
    #[test] fn rewatch_moves_to_front() {
        let (_d, db) = test_db(); let p = provider(&db, "p"); let l = ten(&db, p, 2);
        for (c, at) in [(l[0], 1), (l[1], 2), (l[0], 3)] { record(&db, p, c, at).unwrap(); }
        assert_eq!(list(&db, p, Selection::Recent), ["1", "2"]);
    }
    #[test] fn cap_is_per_provider() {
        let (_d, db) = test_db(); let (p, q) = (provider(&db, "p"), provider(&db, "q"));
        let (pc, qc) = (ten(&db, p, 9), ten(&db, q, 2));
        for (i, &c) in qc.iter().enumerate() { record(&db, q, c, i as i64).unwrap(); }
        for (i, &c) in pc.iter().enumerate() { record(&db, p, c, 10 + i as i64).unwrap(); }
        assert_eq!(list(&db, p, Selection::Recent).len(), 8);
        assert_eq!(ids(&channels(&db, q, Selection::Recent, &s(), None).unwrap()), [qc[1], qc[0]]);
    }
    #[test] fn hidden_excluded_from_recents_and_a_gone_channel_is_not_recorded() {
        let (_d, db) = test_db(); let p = provider(&db, "p"); let l = ten(&db, p, 2);
        record(&db, p, l[0], 1).unwrap(); record(&db, p, l[1], 2).unwrap();
        edit::hide_channels(&db, &[l[1]], true).unwrap();
        assert_eq!(list(&db, p, Selection::Recent), ["1"]);
        watched(&db, p, 987_654).unwrap();
        assert_eq!(db.read(|c| c.query_row("SELECT count(*) FROM recent_channel WHERE channelId = 987654", [], |r| r.get::<_, i64>(0))).unwrap(), 0);
        remove_recent(&db, l[0]).unwrap();
        assert!(list(&db, p, Selection::Recent).is_empty());
    }

    // ChannelOrderTest and GlobalFavouritesTest
    #[test] fn favourites_follow_saved_order_then_newest_first() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let [a, b, c] = ["1", "2", "3"].map(|r| ch(&db, p, 0, r));
        fav(&db, p, a, 1); fav(&db, p, b, 2);
        let st = Settings { favourites_sort_by: Some(SortBy::Manual), ..s() };
        let l = || ids(&channels(&db, p, Selection::Favourites, &st, None).unwrap());
        assert_eq!(l(), [b, a]);
        edit::save_order(&db, Selection::Favourites, &[(p, a), (p, b)]).unwrap();
        fav(&db, p, c, 3);
        assert_eq!(l(), [c, a, b]); // new one on top
    }
    #[test] fn favourites_span_playlists_in_use() {
        let (_d, db) = test_db(); let (a, b) = (provider(&db, "a"), provider(&db, "b"));
        fav(&db, a, ch(&db, a, 0, "a1"), 1); fav(&db, b, ch(&db, b, 0, "b1"), 2);
        let favs = |p, own| { let mut l = channels(&db, p, Selection::Favourites, &Settings { favourites_per_playlist: own, ..s() }, None).unwrap().iter().map(|c| c.raw_name.clone()).collect::<Vec<_>>(); l.sort(); l };
        assert_eq!(favs(a, false), ["a1", "b1"]);
        exec(&db, &format!("UPDATE provider SET enabled = 0 WHERE id = {b}"));
        assert_eq!(favs(a, false), ["a1"]); // a playlist not in use drops out...
        assert_eq!(favs(b, false), ["a1", "b1"]); // ...unless it is the active one
        exec(&db, "UPDATE provider SET enabled = 1");
        assert_eq!(favs(a, true), ["a1"]);
    }

    // VodSortTest
    #[test] fn playlist_alphabetical_and_recently_added() {
        let (_d, db) = test_db(); let p = provider(&db, "p"); let c = cat_of(&db, p, Kind::Movie, "1", 0, false);
        for (n, at) in [("B", 10), ("C", 30), ("A", 20)] { film(&db, p, c, n, at); }
        let names = |by| movies(&db, p, Selection::Category(c), &Settings { vod_sort: by, ..s() }).unwrap().into_iter().map(|m| m.name).collect::<Vec<_>>();
        assert_eq!(names(VodSort::Playlist), ["B", "C", "A"]);
        assert_eq!(names(VodSort::Az), ["A", "B", "C"]);
        assert_eq!(names(VodSort::Added), ["C", "A", "B"]);
    }
    #[test] fn all_as_one_list_mixes_shown_categories_of_every_playlist() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        let [a, b, hidden] = [("1", false), ("2", false), ("3", true)].map(|(r, h)| cat_of(&db, p, Kind::Movie, r, 0, h));
        for (n, c, at) in [("Old", a, 10), ("New", b, 30), ("Mid", a, 20), ("Secret", hidden, 40)] { film(&db, p, c, n, at); }
        let q = provider(&db, "q"); film(&db, q, cat_of(&db, q, Kind::Movie, "9", 0, false), "Theirs", 25);
        let st = Settings { vod_sort: VodSort::Added, ..s() };
        assert_eq!(movies(&db, p, Selection::All, &st).unwrap().iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["New", "Theirs", "Mid", "Old"]);
        assert_eq!(first_titles(&db, p, Kind::Movie, Selection::All, 2, &st).unwrap().iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["New", "Theirs"]);
        assert_eq!(first_titles(&db, p, Kind::Movie, Selection::RecentlyAdded, 1, &st).unwrap().len(), 1);
        assert_eq!(movies(&db, p, Selection::RecentlyAdded, &st).unwrap().iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["New", "Mid", "Old"]);
    }

    // What the screens ask for beyond 1.5's tests.
    #[test] fn progress_favourites_and_the_films_list() {
        let (_d, db) = test_db(); let p = provider(&db, "p"); let c = cat_of(&db, p, Kind::Movie, "Films", 0, false);
        let [one, two, again] = ["EN - Heat (1995)", "Alien", "Heat"].map(|n| film(&db, p, c, n, 1));
        let keys = |st: &Settings| rail(&db, p, Kind::Movie, st, None).unwrap().into_iter().map(|i| (i.selection, i.count)).collect::<Vec<_>>();
        let save = |id, at: i64, pos| { save_progress(&db, p, Kind::Movie, id, "", pos, 1_000_000, false).unwrap(); exec(&db, &format!("UPDATE progress SET updatedAt = {at} WHERE itemId = {id}")); };
        save(one, 2, 500_000); save(again, 1, 500_000); save(two, 3, 10_000); // too short to remember
        assert_eq!(movies(&db, p, Selection::Continue, &s()).unwrap().iter().map(|m| m.id).collect::<Vec<_>>(), [one]); // the same film once
        save_progress(&db, p, Kind::Movie, one, "", 990_000, 1_000_000, false).unwrap();
        let rows = progress(&db, p).unwrap();
        assert!(rows.iter().any(|r| r.item_id == one && r.completed && r.position_ms == 0));
        set_favourite(&db, p, Kind::Movie, two, true).unwrap();
        set_favourite(&db, p, Kind::Movie, one, true).unwrap();
        assert_eq!(favourite_ids(&db, Kind::Movie).unwrap().len(), 2);
        assert_eq!(keys(&Settings { vod_unwatched_favs: true, ..s() }), [(Selection::Favourites, 2), (Selection::Continue, 1), (Selection::UnwatchedFavourites, 1), (Selection::Category(c), 3)]);
        assert_eq!(keys(&Settings { continue_first: true, ..s() })[..2], [(Selection::Continue, 1), (Selection::Favourites, 2)]);
        remove_from_continue(&db, p, Kind::Movie, again).unwrap();
        set_watched(&db, p, Kind::Movie, one, "", false).unwrap();
        assert!(progress(&db, p).unwrap().is_empty());
        assert_eq!(movies(&db, p, Selection::Category(c), &Settings { vod_tidy_titles: true, ..s() }).unwrap()[0].name, "Heat (1995)");
        assert_eq!((vod_playlist(&db, Some(p), Kind::Movie).unwrap(), vod_playlist(&db, Some(provider(&db, "live only")), Kind::Movie).unwrap()), (Some(p), Some(p)));
        set_episodes_watched(&db, p, 7, &["e1", "e2"]).unwrap();
        assert_eq!(progress(&db, p).unwrap().iter().map(|r| r.episode.clone()).collect::<Vec<_>>(), ["e2", "e1"]);
        clear_history(&db).unwrap();
        assert!(progress(&db, p).unwrap().is_empty());
    }
    #[test] fn channels_are_named_numbered_and_given_their_copies_catch_up() {
        let (_d, db) = test_db(); let p = provider(&db, "p");
        exec(&db, "UPDATE provider SET nameStrip = 'UK:', categoryStrip = 'UK|'");
        run(&db, p, &Fake { live_cats: vec![crate::sync::tests::live("5", "UK| News")], channels: ["### News ###", "UK: One HD", "UK: One SD"].iter().enumerate().map(|(i, n)| Channel { number: Some(i as i64 + 10), ..crate::sync::tests::channel(&i.to_string(), n) }).collect(), ..Default::default() });
        let cat = categories(&db, p, Kind::Live).unwrap()[0].id;
        exec(&db, "UPDATE channel SET archiveDays = 4 WHERE remoteId = '2'; UPDATE channel SET mergedInto = (SELECT id FROM channel WHERE remoteId = '1'), mergeHead = 0 WHERE remoteId = '2'; UPDATE channel SET mergeHead = 1 WHERE remoteId = '1'");
        let st = Settings { hide_header_channels: true, number_per_category: true, ..s() };
        let l = channels(&db, p, Selection::Category(cat), &st, None).unwrap();
        assert_eq!(l.iter().map(|c| (c.name.as_str(), c.number, c.playlist_number, c.archive_days)).collect::<Vec<_>>(), [("One", Some(1), Some(11), Some(4))]);
        assert_eq!(rail(&db, p, Kind::Live, &s(), None).unwrap().last().unwrap().title, "News");
    }
}
