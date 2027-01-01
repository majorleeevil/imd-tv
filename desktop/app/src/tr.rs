//! The app's texts in other languages. The code holds them in English; a text is looked up where it reaches the screen,
//! in lang/<code>.txt (made from 1.5's translations by tools/words.py). One that isn't there stays in English.
use chrono::{format::StrftimeItems, DateTime, Local, Locale, NaiveDate};
use std::{collections::HashMap, sync::RwLock};

macro_rules! langs { ($(($code:literal, $name:literal, $locale:ident)),* $(,)?) => {
    /// 1.5's languages in its order, by their own names.
    pub const LANGS: &[(&str, &str, &str, Locale)] = &[("en", "English", "", Locale::en_GB), $(($code, $name, include_str!(concat!("../lang/", $code, ".txt")), Locale::$locale)),*];
} }
langs![("fr", "Français", fr_FR), ("es", "Español", es_ES), ("pl", "Polski", pl_PL), ("nl", "Nederlands", nl_NL), ("de", "Deutsch", de_DE), ("it", "Italiano", it_IT), ("pt", "Português", pt_PT),
    ("tr", "Türkçe", tr_TR), ("ro", "Română", ro_RO), ("el", "Ελληνικά", el_GR), ("sv", "Svenska", sv_SE), ("sq", "Shqip", sq_AL), ("ja", "日本語", ja_JP)];

/// `patterns`: what stands around the gaps, and the translation; those with the most letters first.
struct Table { at: usize, exact: HashMap<String, String>, whole: HashMap<String, String>, patterns: Vec<(Vec<String>, Vec<usize>, String)> }
static NOW: RwLock<Option<Table>> = RwLock::new(None);

/// Upper and lower case, the kind of apostrophe and a closing full stop don't matter. As long as `t` is, up to the full stop.
fn plain(t: &str) -> String { t.replace('’', "'").to_ascii_lowercase() }
fn key(t: &str) -> String { let p = plain(t); p.strip_suffix('.').unwrap_or(&p).into() }

/// "Season {1}" as what is around its gaps, and which gap is which.
fn split(t: &str) -> (Vec<String>, Vec<usize>) {
    let (mut parts, mut gaps, mut rest) = (vec![], vec![], t);
    while let Some(i) = rest.find('{') {
        let Some(n) = rest[i + 1..].chars().next().and_then(|c| c.to_digit(10)).filter(|_| rest[i + 2..].starts_with('}')) else { break };
        parts.push(rest[..i].into());
        gaps.push(n as usize);
        rest = &rest[i + 3..];
    }
    parts.push(rest.into());
    (parts, gaps)
}

/// Which of [`LANGS`] a code is; English for one that isn't there.
pub fn find(code: &str) -> usize { LANGS.iter().position(|l| l.0 == code).unwrap_or(0) }
pub fn set(code: &str) {
    let at = find(code);
    let mut t = Table { at, exact: HashMap::new(), whole: HashMap::new(), patterns: vec![] };
    for (en, to) in LANGS[at].2.lines().filter_map(|l| l.split_once('\t')) {
        let (own, to) = (en.replace("\\n", "\n"), to.replace("\\n", "\n"));
        let en = key(&own);
        let (parts, gaps) = split(&en);
        // "Movies" the page and "movies" in a sentence are two words in some languages.
        if gaps.is_empty() { if own.starts_with(char::is_uppercase) { t.whole.insert(en, to.clone()); } else { t.whole.entry(en).or_insert(to.clone()); } t.exact.insert(own, to); } else { t.patterns.push((parts, gaps, to)); }
    }
    t.patterns.sort_by_key(|p| std::cmp::Reverse(p.0.iter().map(String::len).sum::<usize>()));
    *NOW.write().unwrap_or_else(|e| e.into_inner()) = (at > 0).then_some(t);
}
/// Which language is on, for the screen to notice a change.
pub fn at() -> usize { NOW.read().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(0, |t| t.at) }

impl Table {
    fn one(&self, t: &str) -> Option<String> {
        if let Some(x) = self.exact.get(t) { return Some(x.clone()); }
        let low = key(t);
        if let Some(x) = self.whole.get(&low) { return Some(x.clone()); }
        // Same places as in `low`.
        let own = t.replace('’', "'");
        self.patterns.iter().find_map(|(parts, gaps, to)| {
            let mut at = low.strip_prefix(parts[0].as_str()).map(|_| parts[0].len())?;
            let mut out = to.clone();
            for (i, (part, n)) in parts[1..].iter().zip(gaps).enumerate() {
                let end = if i + 2 == parts.len() { low.strip_suffix(part.as_str())?.len() } else { at + low.get(at..)?.find(part.as_str())? };
                if end <= at { return None; }
                out = out.replace(&format!("{{{n}}}"), own.get(at..end)?);
                at = end + part.len();
            }
            Some(out)
        })
    }
    fn of(&self, t: &str) -> Option<String> {
        if let Some(x) = self.one(t) { return Some(x); }
        // "Search ", "Categories: ", "Sport ▾": the sign after a word stays.
        let word = t.trim_end_matches([' ', ':', '…', '▾', '▸', '›']);
        if word.len() < t.len() && !word.is_empty() && let Some(x) = self.one(word) { return Some(format!("{x}{}", &t[word.len()..])); }
        for by in ["  ·  ", "  |  ", " · ", "\n"] {
            if t.contains(by) { return Some(t.split(by).map(|p| self.of(p).unwrap_or(p.into())).collect::<Vec<_>>().join(by)); }
        }
        None
    }
}

// shortcut: a name from a playlist that is also a word of the app ("Sports") is translated in settings and menus too; mark names if that bothers anyone.
pub fn tr(t: &str) -> String { NOW.read().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|_| !t.is_empty()).and_then(|n| n.of(t)).unwrap_or(t.into()) }

pub fn date(t: &DateTime<Local>, format: &str) -> String { match at() { 0 => t.format(format).to_string(), n => t.format_localized(format, LANGS[n].3).to_string() } }
pub fn just_date(t: &NaiveDate, format: &str) -> String { match at() { 0 => t.format(format).to_string(), n => t.format_localized_with_items(StrftimeItems::new_with_locale(format, LANGS[n].3), LANGS[n].3).to_string() } }

#[cfg(test)]
mod tests {
    use super::*;

    /// One test, as the language is the whole program's.
    #[test]
    fn texts_are_looked_up() {
        for (code, _, words, _) in &LANGS[1..] {
            assert!(words.lines().count() > 1400, "{code}");
            for (en, to) in words.lines().map(|l| l.split_once('\t').unwrap()) {
                let gaps = |t: &str| { let mut g = split(t).1; g.sort(); g.dedup(); g };
                assert!(gaps(to).iter().all(|g| gaps(en).contains(g)), "{code}: {en} / {to}");
            }
        }
        assert_eq!(tr("On Now"), "On Now");
        set("de");
        assert_eq!(tr("On Now"), "Läuft jetzt");
        assert_eq!(tr("on now."), "Läuft jetzt");
        assert_eq!(tr("On Now  ·  Zebra"), "Läuft jetzt  ·  Zebra");
        assert_eq!(tr("On Now: "), "Läuft jetzt: ");
        assert_eq!(tr("Saving İ’x (2 of 3)"), "Speichere İ'x (2 von 3)");
        assert_eq!((tr("Movies"), tr("movies")), ("Filme".into(), "filme".into()));
        assert_eq!(tr("BBC One"), "BBC One");
        assert_eq!(tr(""), "");
        assert_eq!(just_date(&NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(), "%A %-d %B %Y"), "Donnerstag 31 Dezember 2026");
        set("xx");
        assert_eq!((at(), tr("On Now")), (0, "On Now".into()));
    }
}
