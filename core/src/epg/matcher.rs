//! Which guide channel each channel gets: a manual link (never touched), else source by source in order its tvg-id then its
//! name, then near spellings. Automatic links are rewritten on every run.
use crate::{Error, Result, db::{Db, all, each_ids, one, rows::*}, epg::{share::{guide_kind_of, select_sources}, siblings::*},
    model::ProviderType, names::{logo_key::{NearKeys, logo_key}, normaliser::{NameNormaliser, collapse_spaces}}, now_ms,
    settings::{GuideKind, Settings}, source::{PlaylistSource, dispatcharr::dispatcharr_base, xtream::XtreamSource}};
use regex::Regex;
use rusqlite::{Connection, params};
use std::{cell::OnceCell, collections::{HashMap, HashSet}, sync::{Arc, LazyLock}};

/// `matched` includes `borrowed`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MatchResult { pub matched: usize, pub unmatched: usize, pub borrowed: usize }

/// The channel's own offset if set, else its guide's.
pub fn effective_offset(channel: Option<i64>, source: i64) -> i64 { channel.unwrap_or(source) }

/// Lower case with spaces collapsed, stored on `epg_channel`; the matcher applies the playlist's rules itself.
pub fn simple_normalise(name: &str) -> String { collapse_spaces(&name.to_lowercase()) }

/// The guide addresses the playlist supplies (its own and any typed with it), which tell its guides from yours.
pub fn own_guide_urls(p: &ProviderRow) -> HashSet<String> {
    let mut own: HashSet<String> = p.guide_urls().into_iter().collect();
    match p.r#type {
        ProviderType::Xtream => own.extend(XtreamSource::new(&p.url, "", "", p.stream_format, Arc::new(crate::http::Http::new()), None).epg_urls()),
        ProviderType::Dispatcharr => { own.insert(format!("{}/output/epg", dispatcharr_base(&p.url))); }
        _ => {}
    }
    own
}

/// "SkySp" → "Sky Sp".
fn split_camel(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    let mut small = false;
    for c in name.chars() {
        if small && c.is_ascii_uppercase() { out.push(' '); }
        small = c.is_ascii_lowercase();
        out.push(c);
    }
    out
}

/// The compact key, and the name's words for abbreviation matching (camel case split; a playlist's trailing country dropped too,
/// `playlist`), from one key pass where possible.
fn keys_of(name: &str, playlist: bool) -> (Option<String>, Option<Vec<String>>) {
    let key = logo_key(name, playlist).map(|k| k.key);
    let split = split_camel(name);
    let words = if split.len() == name.len() { key.clone() } else { logo_key(&split, playlist).map(|k| k.key) };
    (key.map(|k| k.replace('-', "")).filter(|k| !k.is_empty()),
        words.map(|k| k.split('-').filter(|w| !w.is_empty()).map(String::from).collect::<Vec<_>>()).filter(|w| w.len() >= 2))
}

/// Guides shorten words ("SkySp Action" for Sky Sports Action): as many words, the first the same, and each other the start of
/// its counterpart (2+ letters); numbers only equal, so "Sky Sports 1" never takes "Sky Sports 10".
fn words_fit(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a[0] == b[0] && a.iter().zip(b).all(|(x, y)| {
        let number = |s: &str| s.chars().any(char::is_numeric);
        x == y || !number(x) && !number(y) && x.chars().count().min(y.chars().count()) >= 2 && (x.starts_with(y.as_str()) || y.starts_with(x.as_str()))
    })
}

fn plus_one(name: &str) -> bool {
    static PLUS_ONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\+\s*1(?:[^0-9]|$)").unwrap());
    PLUS_ONE.is_match(name)
}

#[derive(Default)]
struct NameIndex {
    exact: HashMap<String, String>,
    /// (id, is it a +1).
    ruled: HashMap<String, Vec<(String, bool)>>,
    /// Last resort: number words as digits, tags and spacing ignored (open-source files name channels differently).
    compact: HashMap<String, String>,
    /// (first word, word count) → names' words and id, for shortened words.
    short: HashMap<(String, usize), Vec<(Vec<String>, String)>>,
    /// Built on first use: most channels match before it.
    near: OnceCell<NearKeys<String>>,
}

impl NameIndex {
    /// `rows`: (xmltv id, display name).
    fn new<'a>(rows: impl Iterator<Item = (&'a str, &'a str)>, normaliser: &NameNormaliser) -> Self {
        let mut i = Self::default();
        for (id, name) in rows {
            i.exact.entry(simple_normalise(name)).or_insert_with(|| id.into());
            i.ruled.entry(normaliser.normalise(name)).or_default().push((id.into(), plus_one(name)));
            let (compact, words) = keys_of(name, false);
            if let Some(k) = compact { i.compact.entry(k).or_insert_with(|| id.into()); }
            if let Some(w) = words { i.short.entry((w[0].clone(), w.len())).or_default().push((w, id.into())); }
        }
        i
    }
    fn near(&self, key: &str) -> Option<&String> { self.near.get_or_init(|| NearKeys::new(self.compact.clone())).find(key) }
    /// Shortened words: the guide channels that fit, when they're all one name ("SkySp Golf" and "SkySp Golf HD"); else none.
    fn short_ids(&self, k: &NameKeys) -> Vec<&String> {
        let Some(w) = &k.words else { return vec![] };
        let fit: Vec<_> = self.short.get(&(w[0].clone(), w.len())).into_iter().flatten().filter(|f| words_fit(&f.0, w)).collect();
        if fit.iter().any(|f| f.0 != fit[0].0) { return vec![]; }
        fit.into_iter().map(|f| &f.1).collect()
    }
    /// An exact name first, then equality after the rules. Rules strip "+1", so "Channel 4" and "Channel 4 +1" share a key: the one
    /// whose +1-ness matches the channel wins, else the other. `live`: of one name's variants the first on air wins.
    fn id(&self, k: &NameKeys, live: impl Fn(&str) -> bool) -> Option<&String> {
        let ruled = k.ruled.as_ref()?;
        self.exact.get(&k.exact)
            .or_else(|| self.ruled.get(ruled).and_then(|c| c.iter().find(|c| c.1 == k.plus_one).or(c.first())).map(|c| &c.0))
            .or_else(|| k.compact.as_ref().and_then(|c| self.compact.get(c)))
            .or_else(|| { let ids = self.short_ids(k); ids.iter().copied().find(|i| live(i)).or(ids.first().copied()) })
    }
}

struct NameKeys { exact: String, ruled: Option<String>, plus_one: bool, compact: Option<String>, words: Option<Vec<String>> }
impl NameKeys {
    fn new(name: &str, normaliser: &NameNormaliser) -> Self {
        let (compact, words) = keys_of(name, true);
        Self { exact: simple_normalise(name), ruled: Some(normaliser.normalise(name)).filter(|r| !r.is_empty()), plus_one: plus_one(name), compact, words }
    }
}

fn normaliser(db: &Db, provider: i64) -> Result<NameNormaliser> {
    Ok(NameNormaliser::new(&db.read(|c| all(c, "SELECT * FROM name_rule WHERE providerId = ? ORDER BY ruleOrder", [provider], NameRuleRow::from_row))?))
}
fn links(c: &Connection, provider: i64) -> rusqlite::Result<Vec<EpgLinkRow>> {
    all(c, "SELECT * FROM epg_link WHERE channelId IN (SELECT id FROM channel WHERE providerId = ?)", [provider], EpgLinkRow::from_row)
}
/// Guide channels ("sourceId|xmltvId") whose last programme hasn't finished. The latest start per channel comes from the index
/// alone, then one row a channel: a scan of every programme is far slower.
fn live_keys(db: &Db, now: i64) -> Result<HashSet<String>> {
    Ok(db.read(|c| all(c, "SELECT p.epgChannelKey FROM (SELECT epgChannelKey, MAX(start) AS s FROM programme GROUP BY epgChannelKey) m
        JOIN programme p ON p.epgChannelKey = m.epgChannelKey AND p.start = m.s WHERE p.stop > ? GROUP BY p.epgChannelKey", [now], |r| r.get(0)))?.into_iter().collect())
}

/// Links the playlist's channels to its guides, as the settings' guide order and borrowing say.
pub fn rematch(db: &Db, provider: i64, s: &Settings) -> Result<MatchResult> { rematch_at(db, provider, s, now_ms()) }

fn rematch_at(db: &Db, provider: i64, s: &Settings, now: i64) -> Result<MatchResult> {
    let p = db.provider(provider)?.ok_or(Error::Cancelled)?;
    let normaliser = normaliser(db, provider)?;
    let own = own_guide_urls(&p);
    let off: HashSet<String> = s.guides_off.iter().cloned().collect();
    let all_sources = db.epg_sources(provider)?;
    let sources = select_sources(&all_sources, &s.guide_kinds, Some(&own), &off);
    let open: Vec<bool> = sources.iter().map(|e| guide_kind_of(e, Some(&own)) == GuideKind::OpenSource).collect();
    // Per guide, in order: its ids and its names. And what the other guides call their channels, by programme key.
    let (mut ids, mut names) = (Vec::new(), Vec::new());
    let mut guide_names: HashMap<String, Vec<String>> = HashMap::new();
    for (i, e) in sources.iter().enumerate() {
        let rows: Vec<(String, String)> = db.read(|c| all(c, "SELECT xmltvId, displayName FROM epg_channel WHERE sourceId = ?", [e.id], |r| Ok((r.get(0)?, r.get(1)?))))?;
        ids.push(rows.iter().map(|r| r.0.clone()).collect::<HashSet<_>>());
        names.push(NameIndex::new(rows.iter().map(|r| (r.0.as_str(), r.1.as_str())), &normaliser));
        if open.contains(&true) && !open[i] { for (id, name) in rows { guide_names.entry(format!("{}|{id}", e.id)).or_default().push(name); } }
    }
    // A guide that has run out (provider feeds sometimes stop hours early) gives way to a later one that hasn't.
    let live = live_keys(db, now)?;
    let is_live = |i: usize, id: &str| live.contains(&format!("{}|{id}", sources[i].id));
    let by_name = |i: usize, k: &NameKeys| names[i].id(k, |id| is_live(i, id)).map(|id| (i, id.clone()));
    let by_id = |i: usize, tvg: &str| (!tvg.trim().is_empty() && ids[i].contains(tvg)).then(|| (i, tvg.to_string()));
    let open_ones = || (0..sources.len()).filter(|&i| open[i]);
    // A name with a typo finds its pictures by the name its own guide has for it; once per guide channel.
    let mut by_guide_name: HashMap<String, Option<(usize, String)>> = HashMap::new();

    let manual: HashSet<i64> = db.read(|c| links(c, provider))?.into_iter().filter(|l| l.manual).map(|l| l.channel_id).collect();
    let channels: Vec<(Named, String)> = db.read(|c| all(c, "SELECT id, name, categoryId, tvgId FROM channel WHERE providerId = ?", [provider],
        |r| Ok((Named { id: r.get(0)?, name: r.get(1)?, category_id: r.get(2)? }, r.get::<_, Option<String>>(3)?.unwrap_or_default()))))?;
    let mut matched: Vec<EpgLinkRow> = Vec::new();
    for (c, tvg) in channels.iter().filter(|c| !manual.contains(&c.0.id)) {
        let keys = NameKeys::new(&c.name, &normaliser);
        // Guide by guide, its ids then its names; the first one still on air wins.
        let mut candidates = (0..sources.len()).flat_map(|i| [by_id(i, tvg), by_name(i, &keys)].into_iter().flatten())
            // Last: a one-letter spelling difference, only after every exact key.
            .chain(keys.compact.iter().flat_map(|k| names.iter().enumerate().filter_map(move |(i, n)| n.near(k).map(|id| (i, id.clone())))));
        let Some(mut chosen) = candidates.next() else { continue };
        if !is_live(chosen.0, &chosen.1) && let Some(better) = candidates.find(|l| is_live(l.0, &l.1)) { chosen = better; }
        // Not the open-source guide but it's enabled: its match too, to fill missing pictures and gaps.
        let fill = if open[chosen.0] { None } else {
            open_ones().find_map(|i| by_id(i, tvg).or_else(|| by_name(i, &keys))).or_else(|| {
                let key = format!("{}|{}", sources[chosen.0].id, chosen.1);
                by_guide_name.entry(key).or_insert_with_key(|key| guide_names.get(key).into_iter().flatten().find_map(|n| {
                    let k = NameKeys::new(n, &normaliser);
                    open_ones().find_map(|i| by_name(i, &k))
                })).clone()
            })
        };
        let (fill_source_id, fill_xmltv_id) = fill.map(|(i, id)| (sources[i].id, id)).unzip();
        matched.push(EpgLinkRow { channel_id: c.id, source_id: sources[chosen.0].id, xmltv_id: chosen.1, manual: false, fill_source_id, fill_xmltv_id });
    }
    let mut borrowed = 0;
    if s.borrow_sibling_guide {
        let country: HashMap<i64, Option<String>> = db.read(|c| all(c, "SELECT id, country FROM category WHERE providerId = ?", [provider], |r| Ok((r.get(0)?, r.get(1)?))))?.into_iter().collect();
        let mut known = matched.clone();
        known.extend(db.read(|c| links(c, provider))?.into_iter().filter(|l| l.manual));
        let named: Vec<Named> = channels.iter().map(|c| c.0.clone()).collect();
        let more = borrow_siblings(&named, |c| c.category_id.and_then(|id| country.get(&id).cloned().flatten()), &known);
        borrowed = more.len();
        matched.extend(more);
    }
    // Matching ran outside any transaction, so user writes didn't wait; only replacing the links is one.
    db.tx(|c| {
        // A manual link made meanwhile wins; a channel gone since is skipped.
        let (manual_now, auto): (Vec<_>, Vec<_>) = links(c, provider)?.into_iter().partition(|l| l.manual);
        let manual_now: HashSet<i64> = manual_now.into_iter().map(|l| l.channel_id).collect();
        let exists: HashSet<i64> = all(c, "SELECT id FROM channel WHERE providerId = ?", [provider], |r| r.get(0))?.into_iter().collect();
        let want: HashMap<i64, &EpgLinkRow> = matched.iter().filter(|l| !manual_now.contains(&l.channel_id) && exists.contains(&l.channel_id)).map(|l| (l.channel_id, l)).collect();
        // Only what changed: most runs change little.
        let have: HashMap<i64, &EpgLinkRow> = auto.iter().map(|l| (l.channel_id, l)).collect();
        let gone: Vec<i64> = have.keys().filter(|id| !want.contains_key(id)).copied().collect();
        each_ids(c, "DELETE FROM epg_link WHERE channelId IN ({})", &gone)?;
        let mut q = c.prepare_cached("INSERT OR REPLACE INTO epg_link(channelId, sourceId, xmltvId, manual, fillSourceId, fillXmltvId) VALUES(?,?,?,?,?,?)")?;
        for (id, l) in &want {
            if have.get(id) != Some(l) { q.execute(params![l.channel_id, l.source_id, l.xmltv_id, l.manual, l.fill_source_id, l.fill_xmltv_id])?; }
        }
        refresh_epg_logos(c, provider)
    })?;
    let total = matched.len() + manual.len();
    Ok(MatchResult { matched: total, unmatched: channels.len().saturating_sub(total), borrowed })
}

/// Copies each channel's linked guide icon to channel.epgLogo; only changed rows are written.
pub fn refresh_epg_logos(c: &Connection, provider: i64) -> rusqlite::Result<()> {
    const ICON: &str = "(SELECT nullif(e.icon, '') FROM epg_link l JOIN epg_channel e ON e.sourceId = l.sourceId AND e.xmltvId = l.xmltvId
        WHERE l.channelId = channel.id AND nullif(e.icon, '') IS NOT NULL LIMIT 1)";
    c.execute(&format!("UPDATE channel SET epgLogo = {ICON} WHERE providerId = ? AND epgLogo IS NOT {ICON}"), [provider]).map(|_| ())
}

/// Which of a guide's channels a shown channel of the playlist could be matched to; the import stores no programmes for others.
/// shortcut: a channel shown again later (category unhidden) gets its guide at the next update.
pub struct Wanted {
    normaliser: NameNormaliser,
    /// None: channels not loaded yet, keep everything.
    keys: Option<Vec<NameKeys>>,
    direct: HashSet<String>,
    linked: HashSet<String>,
}

pub fn wanted(db: &Db, provider: i64) -> Result<Wanted> {
    let normaliser = normaliser(db, provider)?;
    let shown: Vec<(i64, String, Option<String>)> = db.read(|c| all(c, "SELECT ch.id, ch.name, ch.tvgId FROM channel ch LEFT JOIN category c ON c.id = ch.categoryId
        WHERE ch.providerId = ? AND ch.hidden = 0 AND (c.id IS NULL OR c.hidden = 0)", [provider], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))))?;
    if shown.is_empty() { return Ok(Wanted { normaliser, keys: None, direct: Default::default(), linked: Default::default() }); }
    // Also the names their guides have for them, as rematch looks pictures up by those too.
    let guide_names: Vec<String> = db.read(|c| all(c, "SELECT DISTINCT e.displayName FROM epg_link l JOIN channel ch ON ch.id = l.channelId
        JOIN epg_channel e ON e.sourceId = l.sourceId AND e.xmltvId = l.xmltvId WHERE ch.providerId = ?", [provider], |r| r.get(0)))?;
    let names: HashSet<&str> = shown.iter().map(|c| c.1.as_str()).chain(guide_names.iter().map(String::as_str)).collect();
    let keys = names.into_iter().map(|n| NameKeys::new(n, &normaliser)).collect();
    let links = db.read(|c| links(c, provider))?;
    let direct = shown.iter().filter_map(|c| c.2.clone()).filter(|t| !t.trim().is_empty()).chain(links.iter().filter(|l| l.manual).map(|l| l.xmltv_id.clone())).collect();
    // What the last match linked shown channels to (borrowed and fill links too): a link the names here would miss lost its titles.
    let ids: HashSet<i64> = shown.iter().map(|c| c.0).collect();
    let linked = links.into_iter().filter(|l| ids.contains(&l.channel_id)).flat_map(|l| [Some(l.xmltv_id), l.fill_xmltv_id].into_iter().flatten()).collect();
    Ok(Wanted { normaliser, keys: Some(keys), direct, linked })
}

impl Wanted {
    pub fn of(&self, rows: &[EpgChannelRow]) -> HashSet<String> {
        let all_ids = rows.iter().map(|r| r.xmltv_id.as_str());
        let Some(keys) = &self.keys else { return all_ids.map(String::from).collect() };
        let index = NameIndex::new(rows.iter().map(|r| (r.xmltv_id.as_str(), r.display_name.as_str())), &self.normaliser);
        let mut out: HashSet<String> = all_ids.filter(|id| self.direct.contains(*id) || self.linked.contains(*id)).map(String::from).collect();
        for k in keys {
            out.extend(index.id(k, |_| false).or_else(|| k.compact.as_ref().and_then(|c| index.near(c))).cloned());
            out.extend(index.short_ids(k).into_iter().cloned());
        }
        out
    }
}

// The guide picked by hand.

pub fn link_of(db: &Db, channel: i64) -> Result<Option<EpgLinkRow>> { db.read(|c| one(c, "SELECT * FROM epg_link WHERE channelId = ?", [channel], EpgLinkRow::from_row)) }

fn logos_of(c: &Connection, channel: i64) -> rusqlite::Result<()> {
    match one(c, "SELECT providerId FROM channel WHERE id = ?", [channel], |r| r.get(0))? { Some(p) => refresh_epg_logos(c, p), None => Ok(()) }
}

/// A manual link to a guide channel: matching never touches it.
pub fn link(db: &Db, channel: i64, source: i64, xmltv_id: &str) -> Result<()> {
    db.tx(|c| {
        EpgLinkRow { channel_id: channel, source_id: source, xmltv_id: xmltv_id.into(), manual: true, ..Default::default() }.insert(c)?;
        logos_of(c, channel)
    })
}
/// The guide another channel has.
pub fn use_guide_from(db: &Db, channel: i64, donor: i64) -> Result<()> {
    match link_of(db, donor)? { Some(l) => link(db, channel, l.source_id, &l.xmltv_id), None => Ok(()) }
}
/// A manual link to nothing, so matching and borrowing leave the channel without a guide.
pub fn remove_guide(db: &Db, channel: i64) -> Result<()> { link(db, channel, 0, "") }
/// Back to the automatic guide.
pub fn use_automatic(db: &Db, channel: i64, s: &Settings) -> Result<MatchResult> {
    let provider = db.tx(|c| {
        c.execute("DELETE FROM epg_link WHERE channelId = ?", [channel])?;
        one(c, "SELECT providerId FROM channel WHERE id = ?", [channel], |r| r.get(0))
    })?.ok_or(Error::Cancelled)?;
    rematch(db, provider, s)
}

/// One row of "Use guide from…".
#[derive(Clone, Debug, PartialEq)]
pub enum GuideChoice {
    /// Another channel's guide ([`use_guide_from`]); `name` is its raw name, or the one you gave it.
    Channel { id: i64, name: String, category: Option<String>, on_now: Option<String> },
    /// A channel of a guide file ([`link`]). Not `loaded`: its programmes weren't kept by the last import, so fetch the guides again.
    Source { channel: SourceChannel, on_now: Option<String>, loaded: bool },
}

/// What the picker offers for one channel: loaded once, then searched as you type.
pub struct Donors {
    target: Named,
    offset: Option<i64>,
    list: Vec<Named>,
    siblings: Vec<i64>,
    custom: HashMap<i64, String>,
    categories: HashMap<i64, String>,
    /// Guide channels with programmes to come (but not this channel's own), then the rest.
    rows: (Vec<EpgChannelRow>, Vec<EpgChannelRow>),
    labels: HashMap<i64, String>,
    offsets: HashMap<i64, i64>,
    /// Channel id → the guide key it has.
    keys: HashMap<i64, String>,
    live: HashSet<String>,
}

impl Donors {
    pub fn load(db: &Db, channel: i64) -> Result<Self> {
        let (provider, target, offset) = db.read(|c| one(c, "SELECT providerId, id, name, categoryId, epgOffsetMinutes FROM channel WHERE id = ?", [channel],
            |r| Ok((r.get::<_, i64>(0)?, Named { id: r.get(1)?, name: r.get(2)?, category_id: r.get(3)? }, r.get(4)?))))?.ok_or(Error::Cancelled)?;
        // Only guides with programmes still to come, and not the one this channel already has.
        let live = live_keys(db, now_ms())?;
        let keys: HashMap<i64, String> = db.read(|c| links(c, provider))?.into_iter().map(|l| (l.channel_id, format!("{}|{}", l.source_id, l.xmltv_id))).collect();
        let useful = |k: &str| keys.get(&channel).is_none_or(|own| own != k) && live.contains(k);
        let with: Vec<(Named, Option<String>)> = db.read(|c| all(c, "SELECT ch.id, ch.name, ch.categoryId, ch.customName FROM channel ch JOIN epg_link l ON l.channelId = ch.id
            LEFT JOIN category cat ON cat.id = ch.categoryId WHERE ch.providerId = ? AND ch.hidden = 0 AND ch.mergedInto IS NULL AND (cat.hidden IS NULL OR cat.hidden = 0) AND l.xmltvId != ''",
            [provider], |r| Ok((Named { id: r.get(0)?, name: r.get(1)?, category_id: r.get(2)? }, r.get(3)?))))?;
        let with: Vec<_> = with.into_iter().filter(|w| keys.get(&w.0.id).is_some_and(|k| useful(k))).collect();
        let custom = with.iter().filter_map(|w| Some((w.0.id, w.1.clone()?))).collect();
        let list: Vec<Named> = with.into_iter().map(|w| w.0).collect();
        let siblings = guide_siblings(&target, &list).into_iter().map(|c| c.id).collect();
        let categories = db.read(|c| all(c, "SELECT id, coalesce(customName, name) FROM category WHERE providerId = ?", [provider], |r| Ok((r.get(0)?, r.get(1)?))))?.into_iter().collect();
        // Every guide of this playlist, so a name the matcher missed can be searched.
        let sources = db.epg_sources(provider)?;
        let mut rows = (Vec::new(), Vec::new());
        for e in &sources {
            for r in db.read(|c| all(c, "SELECT * FROM epg_channel WHERE sourceId = ?", [e.id], EpgChannelRow::from_row))? {
                if useful(&format!("{}|{}", r.source_id, r.xmltv_id)) { rows.0.push(r) } else { rows.1.push(r) }
            }
        }
        let labels = sources.iter().map(|e| (e.id, e.name.clone().unwrap_or_else(|| url::Url::parse(&e.url).ok().and_then(|u| u.host_str().map(Into::into)).unwrap_or_else(|| "?".into())))).collect();
        let offsets = sources.iter().map(|e| (e.id, e.offset_minutes)).collect();
        Ok(Self { target, offset, list, siblings, custom, categories, rows, labels, offsets, keys, live })
    }

    pub fn choices(&self, db: &Db, query: &str) -> Result<Vec<GuideChoice>> {
        let siblings: Vec<&Named> = self.siblings.iter().filter_map(|id| self.list.iter().find(|c| c.id == *id)).collect();
        let channels = guide_donors(&self.target, &self.list, query, 50, &siblings);
        // A search also finds the guide channels without programmes here: the import keeps only those a channel is matched to.
        let mut rows = source_channel_choices(&self.target.name, &self.rows.0, &self.labels, query, 50);
        if !query.trim().is_empty() { rows.extend(source_channel_choices(&self.target.name, &self.rows.1, &self.labels, query, 50)); }
        // What each guide says is on now, at the time this channel would show it (its own offset, else the guide's).
        let key = |r: &SourceChannel| format!("{}|{}", r.source_id, r.xmltv_id);
        let mut by_offset: HashMap<i64, Vec<String>> = HashMap::new();
        for k in channels.iter().filter_map(|c| self.keys.get(&c.id).cloned()).chain(rows.iter().map(key)) {
            let source = k.split('|').next().and_then(|s| s.parse().ok()).unwrap_or(0);
            by_offset.entry(effective_offset(self.offset, self.offsets.get(&source).copied().unwrap_or(0))).or_default().push(k);
        }
        let mut on_now: HashMap<String, String> = HashMap::new();
        for (offset, keys) in by_offset {
            let at = now_ms() - offset * 60_000;
            let sql = format!("SELECT epgChannelKey, title FROM programme WHERE epgChannelKey IN ({}) AND start <= {at} AND stop > {at}
                AND gen = (SELECT gen FROM epg_source WHERE id = programme.sourceId)", crate::db::marks(keys.len()));
            on_now.extend(db.read(|c| all(c, &sql, rusqlite::params_from_iter(&keys), |r| Ok((r.get(0)?, r.get(1)?))))?);
        }
        Ok(channels.iter().map(|c| GuideChoice::Channel { id: c.id, name: self.custom.get(&c.id).unwrap_or(&c.name).clone(),
                category: c.category_id.and_then(|i| self.categories.get(&i).cloned()), on_now: self.keys.get(&c.id).and_then(|k| on_now.get(k).cloned()) })
            .chain(rows.into_iter().map(|r| { let k = key(&r); GuideChoice::Source { channel: r, on_now: on_now.get(&k).cloned(), loaded: self.live.contains(&k) } }))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{epg::testing::*, names::normaliser::BuiltinRule, model::NameRuleType};
    use crate::db::tempfile_dir::Dir;
    use crate::settings::GuideKind::{OpenSource as O, Playlist as P};

    struct T { _d: Dir, db: Db, p: i64 }
    fn t() -> T {
        let (d, db, p) = setup();
        for (i, r) in BuiltinRule::ALL.iter().enumerate() {
            db.tx(|c| NameRuleRow { provider_id: p, rule_order: i as i64, enabled: true, r#type: NameRuleType::Builtin, pattern: r.name().into(), ..Default::default() }.insert(c)).unwrap();
        }
        T { _d: d, db, p }
    }
    impl T {
        /// One of the playlist's own guides.
        fn source(&self, priority: i64) -> i64 {
            let url = format!("http://e/{priority}.xml");
            let mut p = self.db.provider(self.p).unwrap().unwrap();
            p.epg_override_urls = format!("{}\n{url}", p.epg_override_urls);
            self.db.save_provider(&p).unwrap();
            source(&self.db, self.p, &url, priority, "PLAYLIST")
        }
        fn share(&self, priority: i64) -> i64 { source(&self.db, self.p, "http://share/uk.xml.gz", priority, "EPGSHARE") }
        fn xmltv(&self, s: i64, id: &str, names: &[&str]) { xmltv(&self.db, s, id, names) }
        fn channel(&self, remote: &str, name: &str, tvg: Option<&str>) -> i64 { channel(&self.db, self.p, remote, name, tvg) }
        fn hide(&self, id: i64) { self.db.tx(|c| c.execute("UPDATE channel SET hidden = 1 WHERE id = ?", [id])).unwrap(); }
        fn link(&self, c: i64) -> Option<EpgLinkRow> { link_of(&self.db, c).unwrap() }
        fn x(&self, c: i64) -> Option<String> { self.link(c).map(|l| l.xmltv_id) }
        fn put(&self, channel_id: i64, source_id: i64, x: &str, manual: bool) { self.db.tx(|c| EpgLinkRow { channel_id, source_id, xmltv_id: x.into(), manual, ..Default::default() }.insert(c)).unwrap(); }
        fn drop_channels(&self, s: i64) { self.db.tx(|c| c.execute("DELETE FROM epg_channel WHERE sourceId = ?", [s])).unwrap(); }
        fn rematch(&self) -> MatchResult { rematch(&self.db, self.p, &Settings::default()).unwrap() }
        fn rematch_at(&self, order: &[crate::settings::GuideKind], now: i64) { rematch_at(&self.db, self.p, &Settings { guide_kinds: order.to_vec(), ..Default::default() }, now).unwrap(); }
        fn no_borrow(&self) { rematch(&self.db, self.p, &Settings { borrow_sibling_guide: false, ..Default::default() }).unwrap(); }
        fn wanted(&self, rows: &[(&str, &str)]) -> HashSet<String> {
            let rows: Vec<EpgChannelRow> = rows.iter().map(|(i, n)| EpgChannelRow { xmltv_id: i.to_string(), display_name: n.to_string(), ..Default::default() }).collect();
            wanted(&self.db, self.p).unwrap().of(&rows)
        }
    }
    fn s(x: &str) -> Option<String> { Some(x.into()) }
    fn set(v: &[&str]) -> HashSet<String> { v.iter().map(|s| s.to_string()).collect() }
    fn auto(channel_id: i64, source_id: i64, x: &str) -> EpgLinkRow { EpgLinkRow { channel_id, source_id, xmltv_id: x.into(), ..Default::default() } }

    #[test] fn manual_wins() {
        let t = t();
        let (a, b) = (t.source(0), t.source(1));
        t.xmltv(a, "bbc1.uk", &["BBC One"]);
        t.xmltv(b, "other", &["Other"]);
        let c = t.channel("1", "BBC One", Some("bbc1.uk"));
        t.put(c, b, "other", true);
        t.rematch();
        assert_eq!(t.link(c), Some(EpgLinkRow { manual: true, ..auto(c, b, "other") }));
    }
    #[test] fn tvg_id_before_name() {
        let t = t();
        let a = t.source(0);
        t.xmltv(a, "bbc1.uk", &["Something Else"]);
        t.xmltv(a, "bbc1.alt", &["BBC One"]);
        let c = t.channel("1", "BBC One", Some("bbc1.uk"));
        t.rematch();
        assert_eq!(t.link(c), Some(auto(c, a, "bbc1.uk")));
    }
    #[test] fn source_priority() {
        let t = t();
        let (low, high) = (t.source(1), t.source(0));
        t.xmltv(low, "x", &["X"]);
        t.xmltv(high, "x", &["X"]);
        let c = t.channel("1", "Whatever", Some("x"));
        t.rematch();
        assert_eq!(t.link(c).unwrap().source_id, high);
    }
    #[test] fn name_fallback() {
        let t = t();
        let a = t.source(0);
        t.xmltv(a, "bbc2.uk", &["BBC2", "BBC Two"]);
        let c = t.channel("1", "UK: BBC Two HD", None);
        let r = t.rematch();
        assert_eq!(t.link(c), Some(auto(c, a, "bbc2.uk")));
        assert_eq!(r, MatchResult { matched: 1, unmatched: 0, borrowed: 0 });
    }
    #[test] fn name_priority_across_sources() {
        let t = t();
        let (low, high) = (t.source(1), t.source(0));
        t.xmltv(low, "low.id", &["Film4"]);
        t.xmltv(high, "high.id", &["Film4 HD"]);
        let c = t.channel("1", "UK - Film4", None);
        t.rematch();
        assert_eq!(t.x(c), s("high.id"));
    }
    #[test] fn plus_one_guide_not_used_for_main_channel() {
        let t = t();
        let a = t.source(0);
        for (id, n) in [("Channel4+1.uk", "Channel 4 +1"), ("Channel4.uk", "Channel 4"), ("E4+1.uk", "E4 +1"), ("E4.uk", "E4")] { t.xmltv(a, id, &[n]) }
        let main = t.channel("1", "UK: Channel 4 HD", None);
        let plus = t.channel("2", "UK: Channel 4 +1 HD", None);
        let e4 = t.channel("3", "UK: E4", None);
        let e4plus = t.channel("4", "E4 +1", None);
        t.rematch();
        assert_eq!([t.x(main), t.x(plus), t.x(e4), t.x(e4plus)], [s("Channel4.uk"), s("Channel4+1.uk"), s("E4.uk"), s("E4+1.uk")]);
    }
    #[test] fn plus_one_channel_falls_back_to_main_guide() {
        let t = t();
        let a = t.source(0);
        t.xmltv(a, "Dave.uk", &["Dave"]);
        let c = t.channel("1", "Dave +1", None);
        t.rematch();
        assert_eq!(t.x(c), s("Dave.uk"));
    }
    #[test] fn auto_links_rewritten_and_unmatched_counted() {
        let t = t();
        let a = t.source(0);
        t.xmltv(a, "gone.id", &["Gone"]);
        let c = t.channel("1", "Mystery", Some("gone.id"));
        let d = t.channel("2", "Nothing", None);
        t.rematch();
        assert_eq!(t.x(c), s("gone.id"));
        t.drop_channels(a);
        let r = t.rematch();
        assert_eq!((t.link(c), t.link(d)), (None, None));
        assert_eq!(r, MatchResult { matched: 0, unmatched: 2, borrowed: 0 });
    }
    #[test] fn offset_resolution() { assert_eq!((effective_offset(Some(60), -30), effective_offset(None, -30)), (60, -30)) }
    #[test] fn mode_decides_which_sources_match() {
        let t = t();
        let (pl, share) = (t.source(0), t.share(0));
        t.xmltv(pl, "a.uk", &["A"]);
        t.xmltv(share, "a.uk", &["A"]);
        t.xmltv(share, "b.uk", &["B"]);
        let (a, b) = (t.channel("1", "A", Some("a.uk")), t.channel("2", "B", Some("b.uk")));
        let src = |c| t.link(c).map(|l| l.source_id);
        t.rematch_at(&[P], 0);
        assert_eq!((src(a), src(b)), (Some(pl), None));
        t.rematch_at(&[P, O], 0);
        assert_eq!((src(a), src(b)), (Some(pl), Some(share)));
        t.rematch_at(&[O], 0);
        assert_eq!((src(a), src(b)), (Some(share), Some(share)));
        t.rematch_at(&[O, P], 0);
        assert_eq!((src(a), src(b)), (Some(share), Some(share)));
    }
    #[test] fn borrowed_recomputed_on_rematch() {
        let t = t();
        let src = t.source(0);
        t.xmltv(src, "sport.uk", &["Sport Channel"]);
        let (plain, hevc) = (t.channel("1", "Sport", Some("sport.uk")), t.channel("2", "Sport hevc", None));
        let r = t.rematch();
        assert_eq!((t.x(plain), t.x(hevc)), (s("sport.uk"), s("sport.uk")));
        assert_eq!((r.borrowed, r.matched), (1, 2));
        t.drop_channels(src);
        t.rematch();
        assert_eq!((t.link(plain), t.link(hevc)), (None, None));
    }
    #[test] fn borrow_off_leaves_siblings_unlinked() {
        let t = t();
        let src = t.source(0);
        t.xmltv(src, "sport.uk", &["Sport Channel"]);
        t.channel("1", "Sport", Some("sport.uk"));
        let hevc = t.channel("2", "Sport hevc", None);
        t.no_borrow();
        assert_eq!(t.link(hevc), None);
    }
    #[test] fn manual_use_guide_from_survives_rematch_and_borrow() {
        let t = t();
        let src = t.source(0);
        t.xmltv(src, "sport.uk", &["Sport"]);
        t.xmltv(src, "news.uk", &["News"]);
        t.channel("1", "Sport", None);
        let (hevc, news) = (t.channel("2", "Sport hevc", None), t.channel("3", "News", None));
        t.rematch();
        use_guide_from(&t.db, hevc, news).unwrap();
        t.rematch();
        t.rematch();
        assert_eq!((t.x(hevc), t.link(hevc).unwrap().manual), (s("news.uk"), true));
    }
    #[test] fn use_automatic_guide_rematches() {
        let t = t();
        let src = t.source(0);
        t.xmltv(src, "sport.uk", &["Sport"]);
        t.xmltv(src, "news.uk", &["News"]);
        let sport = t.channel("1", "Sport", None);
        link(&t.db, sport, src, "news.uk").unwrap();
        t.rematch();
        assert_eq!(t.x(sport), s("news.uk"));
        use_automatic(&t.db, sport, &Settings::default()).unwrap();
        assert_eq!((t.x(sport), t.link(sport).unwrap().manual), (s("sport.uk"), false));
    }
    #[test] fn compact_names_match() {
        let t = t();
        let src = t.source(0);
        t.xmltv(src, "BBC.Two.HD.uk", &["BBC Two HD"]);
        t.xmltv(src, "ITV1.HD.uk", &["ITV1 HD"]);
        t.xmltv(src, "Sky.Sports.10.uk", &["Sky Sports 10"]);
        let (bbc2, itv, ss1) = (t.channel("1", "UK: BBC 2 HEVC HD", None), t.channel("2", "UK: ITV 1 4K ◉", None), t.channel("3", "UK: Sky Sports 1 HD", None));
        t.no_borrow();
        assert_eq!([t.x(bbc2), t.x(itv), t.x(ss1)], [s("BBC.Two.HD.uk"), s("ITV1.HD.uk"), None]);
    }
    #[test] fn one_letter_spelling_matches_last() {
        let t = t();
        let src = t.source(0);
        t.xmltv(src, "SkyPremiere.uk", &["Sky Cinema Premiere HD"]);
        t.xmltv(src, "SkySports1.uk", &["Sky Sports 1"]);
        let (prem, ss2) = (t.channel("1", "UK: Sky Cinema Premier", None), t.channel("2", "UK: Sky Sports 2", None));
        t.no_borrow();
        assert_eq!([t.x(prem), t.x(ss2)], [s("SkyPremiere.uk"), None]);
    }
    const NOW: i64 = 1_000_000_000;
    const HOUR: i64 = 3_600_000;
    #[test] fn run_out_playlist_guide_filled_from_open_source() {
        let t = t();
        let (pl, share) = (t.source(0), t.share(0));
        t.xmltv(pl, "cc.uk", &["Comedy Central"]);
        t.xmltv(share, "ComedyCentral.uk", &["Comedy Central"]);
        t.xmltv(pl, "e4.uk", &["E4"]);
        t.xmltv(share, "E4.uk", &["E4"]);
        programme(&t.db, pl, "cc.uk", NOW - 5 * HOUR, NOW - 4 * HOUR, "t");
        programme(&t.db, share, "ComedyCentral.uk", NOW - HOUR, NOW + HOUR, "t");
        programme(&t.db, pl, "e4.uk", NOW - HOUR, NOW + HOUR, "t");
        programme(&t.db, share, "E4.uk", NOW - HOUR, NOW + HOUR, "t");
        let (cc, e4) = (t.channel("1", "Comedy Central", Some("cc.uk")), t.channel("2", "E4", Some("e4.uk")));
        t.rematch_at(&[P, O], NOW);
        assert_eq!((t.link(cc).unwrap().source_id, t.link(e4).unwrap().source_id), (share, pl));
        t.rematch_at(&[P], NOW);
        assert_eq!(t.link(cc).unwrap().source_id, pl);
    }
    #[test] fn country_word_only_dropped_on_the_channel_side() {
        let t = t();
        let a = t.source(0);
        t.xmltv(a, "cc.us", &["Comedy Central US"]);
        t.xmltv(a, "dunya.uk", &["Dunya News"]);
        let (uk, dunya) = (t.channel("1", "UK: Comedy Central HD", None), t.channel("2", "Dunya News UK", None));
        t.rematch();
        assert_eq!([t.x(uk), t.x(dunya)], [None, s("dunya.uk")]);
    }
    #[test] fn wanted_keeps_only_channels_a_shown_channel_can_use() {
        let t = t();
        t.channel("1", "UK: SKY SPORT ACTION", None);
        t.channel("2", "BBC One", Some("bbc1.uk"));
        let hidden = t.channel("3", "Comedy Central", None);
        t.hide(hidden);
        let keep = t.wanted(&[("SkySp.Action.uk", "SkySp Action"), ("bbc1.uk", "BBC 1"), ("cc.uk", "Comedy Central"), ("rai1.it", "Rai 1")]);
        assert_eq!(keep, set(&["SkySp.Action.uk", "bbc1.uk"]));
    }
    #[test] fn short_name_takes_the_first_when_only_the_quality_differs() {
        let t = t();
        t.channel("1", "UK: SKY SPORT GOLF", None);
        let keep = t.wanted(&[("SkySp.Golf.HD.uk", "SkySp Golf HD"), ("SkySp.Golf.uk", "SkySp Golf"), ("SkySp.Action.uk", "SkySp Action")]);
        assert_eq!(keep, set(&["SkySp.Golf.HD.uk", "SkySp.Golf.uk"]));
    }
    #[test] fn short_name_variant_on_air_wins() {
        let t = t();
        let share = t.share(0);
        t.xmltv(share, "SkySp.Racing.uk", &["SkySp Racing"]);
        t.xmltv(share, "SkySp.Racing.HD.uk", &["SkySp Racing HD"]);
        programme(&t.db, share, "SkySp.Racing.HD.uk", NOW - HOUR, NOW + HOUR, "t");
        let c = t.channel("1", "UK: SKY SPORT RACING", None);
        t.rematch_at(&[O], NOW);
        assert_eq!(t.x(c), s("SkySp.Racing.HD.uk"));
    }
    #[test] fn a_misspelt_channel_gets_its_fill_by_the_name_its_guide_has() {
        let t = t();
        let own = t.source(0);
        let open = source(&t.db, t.p, "http://open/uk.xml", 1, "EPGSHARE");
        t.xmltv(own, "cricket.own", &["Sky Sports Cricket"]);
        t.xmltv(open, "Sky.Sports.Cricket.uk", &["Sky Sports Cricket"]);
        let c = t.channel("1", "SKY SPORT CKRECKT", Some("cricket.own"));
        t.rematch_at(&[P, O], 0);
        assert_eq!(t.link(c), Some(EpgLinkRow { fill_source_id: Some(open), fill_xmltv_id: s("Sky.Sports.Cricket.uk"), ..auto(c, own, "cricket.own") }));
        assert_eq!(t.wanted(&[("Sky.Sports.Cricket.uk", "Sky Sports Cricket"), ("rai1.it", "Rai 1")]), set(&["Sky.Sports.Cricket.uk"]));
    }
    #[test] fn import_keeps_what_shown_channels_are_linked_to() {
        let t = t();
        let own = t.source(0);
        let shown = t.channel("1", "Mystery Channel", None);
        let hidden = t.channel("2", "Other Thing", None);
        t.hide(hidden);
        t.put(shown, own, "x.uk", false);
        t.put(hidden, own, "y.uk", false);
        assert_eq!(t.wanted(&[("x.uk", "Totally Different"), ("y.uk", "Also Different")]), set(&["x.uk"]));
    }
    #[test] fn copies_the_linked_guide_icon_and_clears_it_when_unlinked() {
        let t = t();
        let (a, b) = (t.channel("a", "a", None), t.channel("b", "b", None));
        let src = t.source(0);
        for (id, icon) in [("x", "http://icons/x.png"), ("y", "")] {
            t.db.tx(|c| EpgChannelRow { source_id: src, xmltv_id: id.into(), display_name: id.into(), normalised_name: id.into(), icon: Some(icon.into()), genre: None }.insert(c)).unwrap();
        }
        t.put(a, src, "x", false);
        t.put(b, src, "y", false);
        let logo = |c: i64| -> Option<String> { t.db.read(|d| d.query_row("SELECT epgLogo FROM channel WHERE id = ?", [c], |r| r.get(0))).unwrap() };
        t.db.tx(|c| refresh_epg_logos(c, t.p)).unwrap();
        assert_eq!((logo(a), logo(b)), (s("http://icons/x.png"), None));
        t.db.tx(|c| c.execute("DELETE FROM epg_link WHERE channelId = ?", [a])).unwrap();
        t.db.tx(|c| refresh_epg_logos(c, t.p)).unwrap();
        assert_eq!(logo(a), None);
    }
    #[test] fn choices_offer_guided_channels_then_guide_channels() {
        let t = t();
        let src = t.source(0);
        for (id, n) in [("a", "Sport Channel"), ("b", "Sport"), ("c", "Sport Extra")] { t.xmltv(src, id, &[n]) }
        let (now, c) = (now_ms(), t.channel("1", "Sport", None));
        let donor = t.channel("2", "Sport HD", None);
        t.put(donor, src, "a", true);
        for id in ["a", "b"] { programme(&t.db, src, id, now - HOUR, now + HOUR, "On"); }
        let d = Donors::load(&t.db, c).unwrap();
        assert_eq!(d.choices(&t.db, "").unwrap(), [
            GuideChoice::Channel { id: donor, name: "Sport HD".into(), category: None, on_now: s("On") },
            GuideChoice::Source { channel: SourceChannel { source_id: src, xmltv_id: "b".into(), name: "Sport".into(), source: "e".into() }, on_now: s("On"), loaded: true }]);
        // A search also finds a guide channel without programmes; same-name channels stay first.
        assert!(matches!(&d.choices(&t.db, "extra").unwrap()[..], [GuideChoice::Channel { .. }, GuideChoice::Source { loaded: false, .. }]));
        remove_guide(&t.db, donor).unwrap();
        assert_eq!(t.x(donor), s(""));
    }
}
