//! Which open-source guide files suit which countries, and which sources are used (1.5's EpgShare.kt, without the downloading or database).
use crate::db::rows::EpgSourceRow;
use crate::model::{ORIGIN_EPGSHARE, ORIGIN_PLAYLIST};
use crate::settings::GuideKind;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::LazyLock;

pub const EPGSHARE_BASE: &str = "https://epgshare01.online/epgshare01/";

/// Country code → its `epg_ripper_<CC><n>.xml.gz` files, by number. Never the all-countries or regional files.
pub fn parse_epg_share_index(html: &str) -> BTreeMap<String, Vec<String>> {
    static HREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"href="([^"]+)""#).unwrap());
    static RIPPER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^epg_ripper_([A-Z]{2})([0-9]*)\.xml\.gz$").unwrap());
    let mut files: BTreeMap<String, Vec<(u32, &str)>> = BTreeMap::new();
    for href in HREF.captures_iter(html) {
        let Some(m) = RIPPER.captures(href.get(1).map_or("", |h| h.as_str())) else { continue };
        let list = files.entry(m[1].to_string()).or_default();
        let file = m.get(0).map_or("", |f| f.as_str());
        if !list.iter().any(|x| x.1 == file) { list.push((m[2].parse().unwrap_or(0), file)); }
    }
    files.into_iter().map(|(c, mut l)| { l.sort_by_key(|x| x.0); (c, l.into_iter().map(|x| x.1.to_string()).collect()) }).collect()
}

/// Our category country → epgshare01's code. SA (our Arabic tag) is left out at the user's request.
pub fn epg_share_code(country: Option<&str>) -> Option<&str> {
    match country? {
        "SA" => None,
        c if c.starts_with("script:") || c.starts_with("lang:") => None,
        "GB" => Some("UK"),
        c => Some(c),
    }
}

/// The addresses of the guide files for these countries, in the order their sources get their priority. A page listing no files is an
/// error (a block page sent as 200 must not remove every open-source guide).
pub fn epg_share_wanted<'a>(index_html: &str, countries: impl IntoIterator<Item = Option<&'a str>>) -> crate::Result<Vec<String>> {
    let index = parse_epg_share_index(index_html);
    if index.is_empty() { return Err(crate::Error::data("epgshare01: no guide files listed")); }
    let codes: BTreeSet<&str> = countries.into_iter().filter_map(epg_share_code).collect();
    Ok(codes.iter().filter_map(|c| index.get(*c)).flatten().map(|f| format!("{EPGSHARE_BASE}{f}")).collect())
}

/// The name a source for one of those addresses gets.
pub fn epg_share_name(url: &str) -> String {
    let file = url.rsplit_once("epg_ripper_").map_or(url, |x| x.1);
    format!("Open-source {}", file.split('.').next().unwrap_or(file))
}

/// epgshare01 files are open-source; an address the playlist supplies (`own`) is the playlist's; any other was added by the user.
/// `own` none = not known: every other source counts as the playlist's.
pub fn guide_kind_of(s: &EpgSourceRow, own: Option<&HashSet<String>>) -> GuideKind {
    if s.origin == ORIGIN_EPGSHARE { GuideKind::OpenSource }
    else if s.origin != ORIGIN_PLAYLIST || own.is_some_and(|o| !o.contains(&s.url)) { GuideKind::User }
    else { GuideKind::Playlist }
}

/// Sources used per guide source order: all of the first kind by priority, then the next; `off` addresses are skipped.
pub fn select_sources<'a>(sources: &'a [EpgSourceRow], order: &[GuideKind], own: Option<&HashSet<String>>, off: &HashSet<String>) -> Vec<&'a EpgSourceRow> {
    order.iter().flat_map(|&k| {
        let mut v: Vec<_> = sources.iter().filter(|s| !off.contains(&s.url) && guide_kind_of(s, own) == k).collect();
        v.sort_by_key(|s| s.priority);
        v
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ORIGIN_EPGSHARE, ORIGIN_PLAYLIST};
    use crate::settings::GuideKind::{OpenSource as O, Playlist as P, User as U};

    const PAGE: &str = include_str!("../../tests/data/epgshare/index.html");
    fn src(id: i64, origin: &str, priority: i64) -> EpgSourceRow { EpgSourceRow { id, provider_id: 1, url: format!("u{id}"), priority, origin: origin.into(), ..Default::default() } }
    fn ids(v: Vec<&EpgSourceRow>) -> Vec<i64> { v.iter().map(|s| s.id).collect() }
    fn files(countries: &[Option<&str>]) -> Vec<String> { epg_share_wanted(PAGE, countries.iter().copied()).unwrap().iter().map(|u| u.strip_prefix(EPGSHARE_BASE).unwrap().to_string()).collect() }

    #[test] fn parses_index() {
        let v = parse_epg_share_index(PAGE);
        assert_eq!(v.into_iter().collect::<Vec<_>>(), [("DE".to_string(), vec!["epg_ripper_DE1.xml.gz".to_string()]),
            ("UK".into(), vec!["epg_ripper_UK1.xml.gz".into(), "epg_ripper_UK2.xml.gz".into()]), ("US".into(), vec!["epg_ripper_US1.xml.gz".into()])]);
    }
    #[test] fn codes() {
        assert_eq!((epg_share_code(Some("GB")), epg_share_code(Some("DE"))), (Some("UK"), Some("DE")));
        for c in [None, Some("SA"), Some("script:Arab"), Some("lang:Arabic")] { assert_eq!(epg_share_code(c), None) }
    }
    #[test] fn wanted_follows_the_countries() {
        assert_eq!(files(&[Some("GB"), Some("SA"), None, Some("GB")]), ["epg_ripper_UK1.xml.gz", "epg_ripper_UK2.xml.gz"]);
        assert_eq!(files(&[Some("US"), Some("GB")]), ["epg_ripper_UK1.xml.gz", "epg_ripper_UK2.xml.gz", "epg_ripper_US1.xml.gz"]);
        assert_eq!(epg_share_name(&format!("{EPGSHARE_BASE}epg_ripper_UK1.xml.gz")), "Open-source UK1");
    }
    #[test] fn a_page_with_no_files_is_an_error() { assert!(epg_share_wanted("<html>Checking your browser</html>", [Some("GB")]).is_err()) }
    #[test] fn selects_sources_per_mode() {
        let (p0, p9, e0) = (src(1, ORIGIN_PLAYLIST, 0), src(2, ORIGIN_PLAYLIST, 9), src(3, ORIGIN_EPGSHARE, 0));
        let off = HashSet::from([e0.url.clone()]);
        let all = [e0, p9, p0];
        let sel = |k: &[GuideKind]| ids(select_sources(&all, k, None, &HashSet::new()));
        assert_eq!(sel(&[P]), [1, 2]);
        assert_eq!(sel(&[P, O]), [1, 2, 3]);
        assert_eq!(sel(&[O]), [3]);
        assert_eq!(sel(&[O, P]), [3, 1, 2]);
        assert_eq!(ids(select_sources(&all, &[P, O], None, &off)), [1, 2]);
    }
    #[test] fn user_sources_are_told_apart_by_own_urls() {
        let (pl, hand, e) = (src(1, ORIGIN_PLAYLIST, 0), src(2, ORIGIN_PLAYLIST, 1), src(3, ORIGIN_EPGSHARE, 0));
        let own = HashSet::from(["u1".to_string()]);
        assert_eq!([guide_kind_of(&pl, Some(&own)), guide_kind_of(&hand, Some(&own)), guide_kind_of(&e, Some(&own)), guide_kind_of(&hand, None)], [P, U, O, P]);
        let all = [e, hand, pl];
        let sel = |k: &[GuideKind], own| ids(select_sources(&all, k, own, &HashSet::new()));
        assert_eq!(sel(&[U, P], Some(&own)), [2, 1]);
        assert_eq!(sel(&[P, U, O], Some(&own)), [1, 2, 3]);
        assert_eq!(sel(&[P, O], Some(&own)), [1, 3]);
        assert_eq!(sel(&[P], None), [1, 2]);
    }
}
