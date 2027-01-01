//! Channels that are one another's: a channel without a guide borrows its namesake's, and "Use guide from…" offers them.
use crate::db::rows::{EpgChannelRow, EpgLinkRow};
use crate::names::{countries::detect_country, display_name::is_letter, logo_key::logo_key};
use std::collections::{HashMap, HashSet};

/// The little of a channel the guide's work needs: 50,000 whole rows are slow to load.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Named { pub id: i64, pub name: String, pub category_id: Option<i64> }

fn key_of(name: &str) -> Option<String> { logo_key(name, true).map(|k| k.key) }

/// Each channel without a link takes the link of a same-name channel (no country prefix, quality or encoding tags) in the same
/// category country. Only channels already linked in `links` donate, so borrowed links never do: a manual link first, else the
/// lowest channel id. Gives the new automatic links.
pub fn borrow_siblings(channels: &[Named], country_of: impl Fn(&Named) -> Option<String>, links: &[EpgLinkRow]) -> Vec<EpgLinkRow> {
    let by_channel: HashMap<i64, &EpgLinkRow> = links.iter().map(|l| (l.channel_id, l)).collect();
    // A mixed category ("SPORTS") has no country: fall back to the channel's own prefix ("DE: Sport").
    let keys: Vec<_> = channels.iter().map(|c| key_of(&c.name).map(|k| (k, country_of(c).or_else(|| detect_country(&c.name))))).collect();
    let mut donors: HashMap<&(String, Option<String>), &EpgLinkRow> = HashMap::new();
    for (c, k) in channels.iter().zip(&keys) {
        // A "no guide" link (no id) stays on its own channel.
        let (Some(k), Some(&l)) = (k, by_channel.get(&c.id)) else { continue };
        if l.xmltv_id.is_empty() { continue; }
        let d = donors.entry(k).or_insert(l);
        if (l.manual && !d.manual) || (!l.manual && !d.manual && l.channel_id < d.channel_id) { *d = l; }
    }
    channels.iter().zip(&keys).filter(|(c, _)| !by_channel.contains_key(&c.id)).filter_map(|(c, k)| {
        let d = donors.get(k.as_ref()?)?;
        Some(EpgLinkRow { channel_id: c.id, source_id: d.source_id, xmltv_id: d.xmltv_id.clone(), ..Default::default() })
    }).collect()
}

/// Same-name channels with a guide, by id: the slow part of [`guide_donors`] (a key per channel), worked out once per picker.
pub fn guide_siblings<'a>(target: &Named, with_guide: &'a [Named]) -> Vec<&'a Named> {
    let Some(key) = key_of(&target.name) else { return vec![] };
    let mut l: Vec<_> = with_guide.iter().filter(|c| c.id != target.id && key_of(&c.name).as_ref() == Some(&key)).collect();
    l.sort_by_key(|c| c.id);
    l
}

/// For searching: "U&Dave", "U and Dave" and "u.and.dave" are the same, as are "MysteryX" and "Mystery X".
fn squeezed(s: &str) -> String { s.to_lowercase().replace('&', "and").chars().filter(|&c| is_letter(c) || c.is_numeric() || c == '+').collect() }
fn search_words(query: &str) -> Vec<String> { query.split(' ').map(squeezed).filter(|w| !w.is_empty()).collect() }

/// "Use guide from…": same-name channels first (by id), then channels whose name has every word of `query`.
pub fn guide_donors<'a>(target: &Named, with_guide: &'a [Named], query: &str, limit: usize, siblings: &[&'a Named]) -> Vec<&'a Named> {
    let words = search_words(query);
    let mut found: Vec<&Named> = if words.is_empty() { vec![] } else {
        with_guide.iter().filter(|c| c.id != target.id && { let n = squeezed(&c.name); words.iter().all(|w| n.contains(w.as_str())) }).collect()
    };
    found.sort_by(|a, b| a.name.cmp(&b.name));
    let mut seen = HashSet::new();
    siblings.iter().copied().chain(found).filter(|c| seen.insert(c.id)).take(limit).collect()
}

/// A channel of a guide file, offered by "Use guide from…"; `source` is the guide's shown name.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceChannel { pub source_id: i64, pub xmltv_id: String, pub name: String, pub source: String }

/// "Use guide from…" rows from the guide files (`rows` in the guides' order, `labels` by source id): with no `query` the channels
/// named like `target`, else those with every word of it, by name. One row a (source, xmltv id), under its first matching name.
pub fn source_channel_choices(target: &str, rows: &[EpgChannelRow], labels: &HashMap<i64, String>, query: &str, limit: usize) -> Vec<SourceChannel> {
    let words = search_words(query);
    let hits: Vec<&EpgChannelRow> = if words.is_empty() {
        let Some(key) = key_of(target) else { return vec![] };
        rows.iter().filter(|r| key_of(&r.display_name).as_ref() == Some(&key)).collect()
    } else {
        let first = words.concat();
        // Names that start with what was typed come first, so the limit doesn't cut them off.
        let mut l: Vec<_> = rows.iter().filter_map(|r| {
            let (n, id) = (squeezed(&r.display_name), squeezed(&r.xmltv_id));
            words.iter().all(|w| n.contains(w.as_str()) || id.contains(w.as_str())).then(|| ((!n.starts_with(&first), r.display_name.to_lowercase()), r))
        }).collect();
        l.sort_by(|a, b| a.0.cmp(&b.0));
        l.into_iter().map(|x| x.1).collect()
    };
    let mut seen = HashSet::new();
    hits.into_iter().filter(|r| seen.insert((r.source_id, r.xmltv_id.as_str()))).take(limit)
        .map(|r| SourceChannel { source_id: r.source_id, xmltv_id: r.xmltv_id.clone(), name: r.display_name.clone(), source: labels.get(&r.source_id).cloned().unwrap_or_default() }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::rows::{EpgChannelRow, EpgLinkRow};
    use std::collections::{HashMap, HashSet};

    fn ch(id: i64, name: &str) -> Named { Named { id, name: name.into(), category_id: None } }
    fn link(channel_id: i64, xmltv: &str, manual: bool) -> EpgLinkRow { EpgLinkRow { channel_id, source_id: 1, xmltv_id: xmltv.into(), manual, ..Default::default() } }
    fn borrow(chs: &[Named], country: impl Fn(&Named) -> Option<String>, links: &[EpgLinkRow]) -> Vec<(i64, String)> {
        borrow_siblings(chs, country, links).into_iter().map(|l| (l.channel_id, l.xmltv_id)).collect()
    }
    fn gb(_: &Named) -> Option<String> { Some("GB".into()) }
    fn none(_: &Named) -> Option<String> { None }
    fn ids(v: Vec<(i64, String)>) -> Vec<i64> { v.into_iter().map(|x| x.0).collect() }

    #[test] fn encoding_variant_borrows_from_plain() {
        let chs = [ch(1, "Sport"), ch(2, "Sport hevc"), ch(3, "Sport RAW")];
        assert_eq!(ids(borrow(&chs, gb, &[link(1, "s.uk", false)])).into_iter().collect::<HashSet<_>>(), HashSet::from([2, 3]));
    }
    #[test] fn never_overwrites_existing_links() { assert!(borrow(&[ch(1, "Sport"), ch(2, "Sport HD")], gb, &[link(1, "a", false), link(2, "b", true)]).is_empty()) }
    #[test] fn prefers_manual_donor_then_lowest_id() {
        let chs = [ch(5, "News"), ch(7, "News HD"), ch(9, "News RAW")];
        assert_eq!(borrow(&chs, gb, &[link(5, "a", false), link(7, "m", true)]), [(9, "m".to_string())]);
        assert_eq!(borrow(&chs, gb, &[link(5, "a", false), link(7, "b", false)]), [(9, "a".to_string())]);
    }
    #[test] fn no_guide_link_is_not_a_donor() {
        let chs = [ch(1, "Sport"), ch(2, "Sport HD"), ch(3, "Sport RAW")];
        assert_eq!(borrow(&chs, gb, &[link(1, "", true), link(2, "s.uk", false)]), [(3, "s.uk".to_string())]);
    }
    #[test] fn different_country_does_not_borrow() {
        assert!(borrow(&[ch(1, "UK: Sport"), ch(2, "DE: Sport")], |c| Some(if c.id == 1 { "GB" } else { "DE" }.into()), &[link(1, "s.uk", false)]).is_empty())
    }
    #[test] fn no_category_country_uses_name_prefix() {
        assert!(borrow(&[ch(1, "UK: Sport"), ch(2, "DE: Sport")], none, &[link(1, "s.uk", false)]).is_empty());
        assert_eq!(ids(borrow(&[ch(1, "UK: Sport"), ch(2, "UK: Sport HD")], none, &[link(1, "s.uk", false)])), [2]);
    }
    #[test] fn no_chain_borrowing() {
        let chs = [ch(1, "Sport"), ch(2, "Sport hevc"), ch(3, "Other RAW"), ch(4, "Other")];
        assert_eq!(ids(borrow(&chs, gb, &[link(1, "s.uk", false)])), [2]);
    }
    #[test] fn borrowed_links_are_automatic() { assert!(!borrow_siblings(&[ch(1, "A"), ch(2, "A HD")], none, &[link(1, "a", true)])[0].manual) }
    #[test] fn donors_siblings_first_then_search() {
        let target = ch(1, "Sport RAW");
        let with = [ch(5, "News"), ch(4, "Sky Sports"), ch(3, "Sport HD"), ch(2, "Sport"), target.clone()];
        let siblings = guide_siblings(&target, &with);
        let names = |q: &str| guide_donors(&target, &with, q, 50, &siblings).iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(""), ["Sport", "Sport HD"]);
        assert_eq!(names("sky sp"), ["Sport", "Sport HD", "Sky Sports"]);
        assert_eq!(names("sport raw"), ["Sport", "Sport HD"]);
    }

    fn src(source_id: i64, id: &str, name: &str) -> EpgChannelRow { EpgChannelRow { source_id, xmltv_id: id.into(), display_name: name.into(), ..Default::default() } }
    fn labels() -> HashMap<i64, String> { HashMap::from([(1, "Mine".into()), (2, "Other".into())]) }
    fn rows() -> Vec<EpgChannelRow> { vec![src(1, "bbc1.uk", "BBC One"), src(1, "bbc1.uk", "BBC 1 London"), src(2, "bbc1.alt", "BBC 1 HD"), src(1, "bbc2.uk", "BBC Two"), src(2, "itv.uk", "ITV")] }
    fn found(rows: &[EpgChannelRow], q: &str) -> Vec<SourceChannel> { source_channel_choices("x", rows, &labels(), q, 50) }
    fn xids(v: Vec<SourceChannel>) -> Vec<String> { v.into_iter().map(|c| c.xmltv_id).collect() }

    #[test] fn blank_query_offers_same_name_channels() {
        let c = |source_id, id: &str, name: &str, source: &str| SourceChannel { source_id, xmltv_id: id.into(), name: name.into(), source: source.into() };
        assert_eq!(source_channel_choices("UK: BBC One HD", &rows(), &labels(), " ", 50), [c(1, "bbc1.uk", "BBC One", "Mine"), c(2, "bbc1.alt", "BBC 1 HD", "Other")]);
    }
    #[test] fn query_needs_every_word_and_sorts_by_name() {
        assert_eq!(xids(found(&rows(), "bbc 1")), ["bbc1.alt", "bbc1.uk"]);
        assert_eq!(found(&rows(), "BBC").iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["BBC 1 HD", "BBC 1 London", "BBC Two"]);
    }
    #[test] fn one_row_per_source_and_xmltv_id_and_limit_applies() {
        assert_eq!(found(&rows(), "london").len(), 1);
        assert_eq!(source_channel_choices("x", &rows(), &labels(), "bbc", 2).len(), 2);
        assert_eq!(found(&[src(9, "a", "A")], "a")[0].source, "");
    }
    #[test] fn search_ignores_spacing_and_punctuation() {
        let l = [src(1, "u.and.dave.hd.uk", "Dave HD"), src(1, "m", "Mystery X"), src(1, "d", "U&Dave"), src(1, "z", "A Mystery Xtra")];
        assert_eq!(xids(found(&l, "U&Dave")), ["d", "u.and.dave.hd.uk"]);
        assert_eq!(xids(found(&l, "u and dave")), ["d", "u.and.dave.hd.uk"]);
        assert_eq!(xids(found(&l, "MysteryX")), ["m", "z"]);
    }
}
