//! The key a channel's logo and sibling guide are found by (1.5's LogoKey.kt), and the tv-logos folders (LogoCountries.kt).
use super::display_name::is_letter;
use super::normaliser::{BuiltinRule, apply_builtin};
use regex::Regex;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// `key` is the name without country prefix, quality/encoding tags and brackets; `quality` is "uhd", "hd" or none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogoKey { pub key: String, pub quality: Option<&'static str> }

/// [^\p{L}\p{N}] runs as "-" for plain names, by hand: these run for every channel.
fn ascii_words(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() { out.push('-'); }
            gap = false;
            out.push(c);
        } else { gap = true; }
    }
    out
}

/// Number words as digits, token by token ("bbc-two" → "bbc-2"): tv-logos spells numbers, providers mostly don't.
pub fn digits_key(key: &str) -> String {
    const WORDS: [&str; 10] = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"];
    key.split('-').map(|t| WORDS.iter().position(|w| *w == t).map_or(t.to_string(), |i| (i + 1).to_string())).collect::<Vec<_>>().join("-")
}

/// The logo key without separators: "BBC Two HD", "UK: BBC 2 HEVC" → "bbc2"; "ITV1" = "ITV 1".
pub fn compact_key(name: &str, drop_country: bool) -> Option<String> {
    logo_key(name, drop_country).map(|k| k.key.replace('-', "")).filter(|k| !k.is_empty())
}

/// `"UK: Sky Sports Main Event ᵁᴴᴰ"` → `sky-sports-main-event`, uhd. None when nothing is left.
/// `drop_country` false for guide-side names: "Comedy Central US" must not become a key a UK channel can match.
pub fn logo_key(name: &str, drop_country: bool) -> Option<LogoKey> {
    // Trailing run of whole-word quality and encoding tokens.
    static TAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:(?:^|[\s\p{Z}\-|]+)(?:UHD|4K|FHD|HD|SD|HEVC|H\.?265|H\.?264|RAW|\d{2,3}[\s\p{Z}]?FPS|\d{3,4}[PI]))+[\s\p{Z}\-|]*$").unwrap());
    // "Dunya News UK", "BBC News UK HD": a trailing country word. shortcut: English-speaking countries only.
    static COUNTRY_TAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[\s\p{Z}\-|]+(?:UK|GB|US|USA|IE|CA|AU|NZ)[\s\p{Z}\-|]*$").unwrap());
    static TOKEN_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\p{Z}\-|]+").unwrap());
    static MARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{M}+").unwrap());
    // "◉", "★" and the like: as spaces, so a trailing one doesn't hide the HD/4K tag before it.
    static SYMBOLS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{So}+").unwrap());
    static NON_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").unwrap());
    // "+1" timeshift channels: tv-logos names them "-plus".
    static PLUS_ONE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| fancy_regex::Regex::new(r"\+[\s\p{Z}]*1(?![0-9])").unwrap());

    let mut s: String = if name.is_ascii() { name.into() } else { SYMBOLS.replace_all(&name.nfkc().collect::<String>(), " ").into_owned() };
    for r in [BuiltinRule::CountryPrefix, BuiltinRule::Brackets, BuiltinRule::Vip] {
        if let Cow::Owned(v) = apply_builtin(r, &s) { s = v; }
    }
    let mut quality = None;
    let mut drop_tail = |s: &mut String| {
        let Some(m) = TAIL.find(s) else { return };
        let tokens: Vec<String> = TOKEN_SPLIT.split(m.as_str()).map(str::to_uppercase).collect();
        let any = |of: &[&str]| tokens.iter().any(|t| of.contains(&t.as_str()));
        quality = quality.or_else(|| if any(&["UHD", "4K", "2160P", "3840P", "4320P"]) { Some("uhd") } else if any(&["HD", "FHD", "720P", "1080P", "1080I"]) { Some("hd") } else { None });
        let at = m.start();
        s.truncate(at);
    };
    drop_tail(&mut s);
    if drop_country && let Some(at) = COUNTRY_TAIL.find(&s).map(|m| m.start()) { s.truncate(at); drop_tail(&mut s); } // "… UK HD" and "… HD UK"
    // "&" as "and": tv-logos spells it out, playlists mostly don't.
    if s.contains('+') { s = PLUS_ONE.replace_all(&s, " plus ").into_owned(); }
    let words = s.replace('&', " and ");
    let key = digits_key(&if words.is_ascii() { ascii_words(&words.to_ascii_lowercase()) } else {
        let plain = MARKS.replace_all(&words.nfd().collect::<String>(), "").to_lowercase();
        NON_WORD.replace_all(&plain, "-").trim_matches('-').to_string()
    });
    (!key.is_empty()).then_some(LogoKey { key, quality })
}

const NEAR_MIN: usize = 8;
fn letter(u: u16) -> bool { char::from_u32(u.into()).is_some_and(is_letter) }
fn letter_deletes(k: &[u16]) -> HashSet<Vec<u16>> {
    (0..k.len()).filter(|&i| letter(k[i])).map(|i| [&k[..i], &k[i + 1..]].concat()).collect()
}
/// Same length with one letter changed, or one letter more on either side.
fn one_letter_apart(a: &[u16], b: &[u16]) -> bool {
    if a.len() == b.len() {
        let mut diff = a.iter().zip(b).filter(|(x, y)| x != y);
        return match (diff.next(), diff.next()) { (Some((&x, &y)), None) => letter(x) && letter(y), _ => false };
    }
    let (s, l) = if a.len() < b.len() { (a, b) } else { (b, a) };
    if l.len() - s.len() != 1 { return false; }
    let i = s.iter().zip(l).position(|(x, y)| x != y).unwrap_or(s.len());
    letter(l[i]) && s[i..] == l[i + 1..]
}

/// Compact keys one letter apart ("skycinemapremier" ~ "skycinemapremiere"), for names a playlist spells differently from the guide
/// or tv-logos. Only long keys, never a digit, and only when exactly one key is that near. A last resort after exact keys.
pub struct NearKeys<V> {
    /// By UTF-16 units, as 1.5 counts length.
    entries: HashMap<Vec<u16>, V>,
    by_delete: HashMap<Vec<u16>, Vec<Vec<u16>>>,
}

impl<V> NearKeys<V> {
    pub fn new(entries: HashMap<String, V>) -> Self {
        let entries: HashMap<Vec<u16>, V> = entries.into_iter().map(|(k, v)| (k.encode_utf16().collect(), v)).collect();
        let mut by_delete: HashMap<Vec<u16>, Vec<Vec<u16>>> = HashMap::new();
        for k in entries.keys().filter(|k| k.len() >= NEAR_MIN) {
            for d in letter_deletes(k) { by_delete.entry(d).or_default().push(k.clone()); }
        }
        Self { entries, by_delete }
    }
    pub fn find(&self, q: &str) -> Option<&V> {
        let q: Vec<u16> = q.encode_utf16().collect();
        if q.len() < NEAR_MIN - 1 { return None; }
        let mut hits: HashSet<&Vec<u16>> = self.by_delete.get(&q).into_iter().flatten().collect(); // the key has one letter more
        for d in letter_deletes(&q) {
            if d.len() >= NEAR_MIN && let Some((k, _)) = self.entries.get_key_value(&d) { hits.insert(k); }
            hits.extend(self.by_delete.get(&d).into_iter().flatten());
        }
        hits.remove(&q);
        let mut near = hits.into_iter().filter(|k| one_letter_apart(&q, k));
        match (near.next(), near.next()) { (Some(k), None) => self.entries.get(k), _ => None }
    }
}

/// tv-logos folders to choose from and the countries (`detect_country` codes) they hold.
pub const LOGO_FOLDERS: &[(&str, &[&str])] = &[
    ("albania", &["AL"]), ("argentina", &["AR"]), ("australia", &["AU"]), ("austria", &["AT"]), ("azerbaijan", &["AZ"]),
    ("belgium", &["BE"]), ("brazil", &["BR"]), ("bulgaria", &["BG"]), ("canada", &["CA"]), ("chile", &["CL"]),
    ("costa-rica", &["CR"]), ("croatia", &["HR"]), ("czech-republic", &["CZ"]), ("france", &["FR"]), ("germany", &["DE"]),
    ("greece", &["GR"]), ("hong-kong", &["HK"]), ("hungary", &["HU"]), ("india", &["IN"]), ("indonesia", &["ID"]),
    ("ireland", &["IE"]), ("israel", &["IL"]), ("italy", &["IT"]), ("lebanon", &["LB"]), ("lithuania", &["LT"]),
    ("luxembourg", &["LU"]), ("malaysia", &["MY"]), ("malta", &["MT"]), ("mexico", &["MX"]), ("netherlands", &["NL"]),
    ("new-zealand", &["NZ"]), ("nordic", &["DK", "FI", "IS", "NO", "SE"]), ("philippines", &["PH"]), ("poland", &["PL"]),
    ("portugal", &["PT"]), ("romania", &["RO"]), ("russia", &["RU"]), ("serbia", &["RS"]), ("singapore", &["SG"]),
    ("slovakia", &["SK"]), ("slovenia", &["SI"]), ("south-africa", &["ZA"]), ("spain", &["ES"]), ("switzerland", &["CH"]),
    ("turkey", &["TR"]), ("ukraine", &["UA"]), ("united-arab-emirates", &["AE"]), ("united-kingdom", &["GB"]),
    ("united-states", &["US"]),
    ("international", &[]), ("caribbean", &["JM", "HT", "DO", "CU"]), ("world-africa", &["NG", "KE", "SN", "CI", "SO", "ET"]),
    ("world-asia", &["TH", "VN", "BD", "PK", "LK", "NP", "JP", "KR", "CN", "TW", "AF"]),
    ("world-europe", &["CY", "MK", "BA", "ME", "LV", "EE", "MD", "XK", "BY"]),
    ("world-latin-america", &["CO", "PE", "VE", "EC", "UY", "PY", "BO", "GT", "HN", "SV", "PA"]),
    ("world-middle-east", &["SA", "EG", "QA", "KW", "MA", "DZ", "TN", "JO", "IQ", "SY", "OM", "BH", "YE", "LY", "SD", "IR", "KU"]),
];

/// Folders named as a region (or "International"), not by their countries.
pub const LOGO_REGIONS: &[&str] = &["international", "caribbean", "world-africa", "world-asia", "world-europe", "world-latin-america", "world-middle-east"];

/// The folder of a `detect_country` code; none for none, a script or a language.
pub fn logo_folder_of(country: Option<&str>) -> Option<&'static str> {
    let c = country?;
    LOGO_FOLDERS.iter().find(|f| f.1.contains(&c)).map(|f| f.0)
}

/// "Automatic": the TV's country, the playlists' countries and the international channels. `upgraded`: people who had
/// open-source logos before countries could be chosen also keep the UK and US ones they had.
pub fn automatic_folders(playlist_countries: &[&str], tv_country: Option<&str>, upgraded: bool) -> Vec<&'static str> {
    let mut out: Vec<&str> = Vec::new();
    let mine = playlist_countries.iter().copied().chain(tv_country).filter_map(|c| logo_folder_of(Some(c)));
    let extra: &[&str] = if upgraded { &["united-kingdom", "united-states"] } else { &[] };
    for f in mine.chain(["international"]).chain(extra.iter().copied()) { if !out.contains(&f) { out.push(f); } }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lk(key: &str, q: Option<&'static str>) -> Option<LogoKey> { Some(LogoKey { key: key.into(), quality: q }) }
    fn key(n: &str) -> String { logo_key(n, true).unwrap().key }

    #[test] fn spec() { assert_eq!(logo_key("UK: Sky Sports Main Event ᵁᴴᴰ", true), lk("sky-sports-main-event", Some("uhd"))) }
    #[test] fn encoding_variants_share_a_key() {
        assert_eq!(logo_key("Sport hevc", true), lk("sport", None));
        assert_eq!(logo_key("Sport hevc", true), logo_key("Sport RAW", true));
        assert_eq!(logo_key("Sky Cinema 4K HEVC 60fps", true), lk("sky-cinema", Some("uhd")));
    }
    #[test] fn quality_hints() {
        assert_eq!(logo_key("|UK| BBC One FHD", true), lk("bbc-1", Some("hd")));
        assert_eq!(logo_key("BBC One HD", true), lk("bbc-1", Some("hd")));
        assert_eq!(logo_key("BBC One SD", true), lk("bbc-1", None));
    }
    #[test] fn accents_brackets_vip() { assert_eq!(key("FR: Canal+ Cinéma (Backup) [VIP]"), "canal-cinema") }
    #[test] fn plus_one_stays_distinct() { assert_eq!(key("Channel 4 +1"), "channel-4-plus"); assert_eq!(key("UK: ITV 1 +1 HD"), "itv-1-plus") }
    #[test] fn number_words_as_digits() {
        assert_eq!(logo_key("UK: BBC 2 HD", true), lk("bbc-2", Some("hd")));
        assert_eq!(logo_key("BBC Two HD", true), lk("bbc-2", Some("hd")));
    }
    #[test] fn hd_inside_a_word_is_kept() { assert_eq!(key("HDTV Plus"), "hdtv-plus") }
    #[test] fn nothing_left() { for n in ["HD", "  ", "UK: "] { assert_eq!(logo_key(n, true), None, "{n:?}") } }
    #[test] fn trailing_symbol_does_not_keep_tags() { assert_eq!(logo_key("UK: ITV 1 HD ◉", true), lk("itv-1", Some("hd"))) }
    #[test] fn resolution_and_small_letter_tags() {
        assert_eq!(logo_key("UK: SKY CINEMA ACTION ³⁸⁴⁰ᴾ", true), lk("sky-cinema-action", Some("uhd")));
        assert_eq!(logo_key("UK: SKY CINEMA ACTION 2160p", true), lk("sky-cinema-action", Some("uhd")));
        assert_eq!(logo_key("UK: BBC NEWS 1080P ᴿᴬᵂ", true), lk("bbc-news", Some("hd")));
        assert_eq!(logo_key("PRIME: BAYWATCH ᴿᴬᵂ ⁶⁰ᶠᵖˢ", true), lk("prime-baywatch", None));
    }
    #[test] fn country_suffix_is_dropped() {
        assert_eq!(compact_key("BBC News HD", true), compact_key("BBC News UK HD", true));
        assert_eq!(key("Dunya News UK"), "dunya-news");
        assert_eq!(logo_key("BBC News UK HD", true).unwrap().quality, Some("hd"));
        assert_eq!(key("5USA"), "5usa");
        assert_eq!(key("UK"), "uk");
        assert_eq!(logo_key("Comedy Central US", false).unwrap().key, "comedy-central-us");
    }
    #[test] fn near_keys_one_letter_only() {
        let near = |k: &[(&str, i32)]| NearKeys::new(k.iter().map(|(k, v)| (k.to_string(), *v)).collect());
        let n = near(&[("skycinemapremiere", 1), ("skysportsnews", 2), ("skysports1", 3), ("skysports2", 4), ("channel4", 5), ("sportsone", 6), ("sportstwo", 7)]);
        for (q, v) in [("skycinemapremier", Some(1)), ("skysportnews", Some(2)), ("skycinemapremiire", Some(1)), ("skysports3", None), ("channel5", None), ("sky", None), ("skycinemapremieres1", None)] {
            assert_eq!(n.find(q), v.as_ref(), "{q}");
        }
        assert_eq!(near(&[("sportsone", 1), ("sportsona", 2)]).find("sportsonx"), None);
    }
    #[test] fn ampersand_is_and() { assert_eq!(logo_key("UK: Sky Cinema Sci-Fi & Horror", true), logo_key("Sky Cinema Sci-Fi and Horror", true)) }
    #[test] fn folders() {
        assert_eq!(logo_folder_of(Some("GB")), Some("united-kingdom"));
        assert_eq!(logo_folder_of(Some("script:Arab")), None);
        assert_eq!(automatic_folders(&["FR", "XX"], Some("GB"), false), ["france", "united-kingdom", "international"]);
        assert_eq!(automatic_folders(&[], None, true), ["international", "united-kingdom", "united-states"]);
    }
}
