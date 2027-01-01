//! Country and language from a playlist's category names (1.5's Countries.kt), and the well-known channels it has (PopularChannels.kt).
use super::display_name::{is_header_channel, is_letter, trim};
use super::logo_key::{LogoKey, compact_key, logo_key};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// Countries by language, in 1.5's order.
const GUIDE_COUNTRIES: &[(&str, &[(&str, &str)])] = &[
    ("English", &[("GB", "United Kingdom"), ("US", "United States"), ("CA", "Canada"), ("AU", "Australia"), ("IE", "Ireland"), ("NZ", "New Zealand")]),
    ("Arabic", &[("SA", "Arabic"), ("AE", "United Arab Emirates"), ("EG", "Egypt"), ("QA", "Qatar"), ("KW", "Kuwait"), ("MA", "Morocco"), ("DZ", "Algeria"), ("TN", "Tunisia"),
        ("LB", "Lebanon"), ("JO", "Jordan"), ("IQ", "Iraq"), ("SY", "Syria"), ("OM", "Oman"), ("BH", "Bahrain"), ("YE", "Yemen"), ("LY", "Libya"), ("SD", "Sudan")]),
    ("French", &[("FR", "France"), ("BE", "Belgium")]),
    ("German", &[("DE", "Germany"), ("AT", "Austria"), ("CH", "Switzerland")]),
    ("Spanish", &[("ES", "Spain"), ("MX", "Mexico")]),
    ("Portuguese", &[("PT", "Portugal"), ("BR", "Brazil")]),
    ("Italian", &[("IT", "Italy")]), ("Dutch", &[("NL", "Netherlands")]), ("Polish", &[("PL", "Poland")]), ("Turkish", &[("TR", "Turkey")]), ("Hindi", &[("IN", "India")]),
    ("Urdu", &[("PK", "Pakistan")]), ("Bengali", &[("BD", "Bangladesh")]), ("Persian", &[("IR", "Iran")]), ("Russian", &[("RU", "Russia")]), ("Ukrainian", &[("UA", "Ukraine")]),
    ("Greek", &[("GR", "Greece")]), ("Swedish", &[("SE", "Sweden")]), ("Norwegian", &[("NO", "Norway")]), ("Danish", &[("DK", "Denmark")]), ("Finnish", &[("FI", "Finland")]),
    ("Romanian", &[("RO", "Romania")]), ("Albanian", &[("AL", "Albania")]), ("Serbian", &[("RS", "Serbia")]), ("Croatian", &[("HR", "Croatia")]), ("Bulgarian", &[("BG", "Bulgaria")]),
    ("Hungarian", &[("HU", "Hungary")]), ("Czech", &[("CZ", "Czechia")]), ("Hebrew", &[("IL", "Israel")]), ("Chinese", &[("CN", "China")]), ("Japanese", &[("JP", "Japan")]),
    ("Korean", &[("KR", "South Korea")]), ("Thai", &[("TH", "Thailand")]),
];
/// Detection only, so "Match TV language" hides them instead of keeping them as "Other"; a TV in that language doesn't get their guides.
const OTHER_COUNTRIES: &[(&str, &[(&str, &str)])] = &[
    ("English", &[("ZA", "South Africa"), ("NG", "Nigeria"), ("KE", "Kenya"), ("JM", "Jamaica"), ("SG", "Singapore")]),
    ("Spanish", &[("CO", "Colombia"), ("CL", "Chile"), ("PE", "Peru"), ("VE", "Venezuela"), ("EC", "Ecuador"), ("UY", "Uruguay"), ("PY", "Paraguay"), ("BO", "Bolivia"),
        ("CR", "Costa Rica"), ("DO", "Dominican Republic"), ("GT", "Guatemala"), ("HN", "Honduras"), ("SV", "El Salvador"), ("PA", "Panama"), ("CU", "Cuba")]),
    ("French", &[("LU", "Luxembourg"), ("SN", "Senegal"), ("CI", "Ivory Coast"), ("HT", "Haiti")]),
    ("Greek", &[("CY", "Cyprus")]), ("Albanian", &[("XK", "Kosovo")]), ("Serbian", &[("ME", "Montenegro"), ("BA", "Bosnia and Herzegovina")]), ("Romanian", &[("MD", "Moldova")]),
    ("Russian", &[("BY", "Belarus"), ("KZ", "Kazakhstan")]), ("Chinese", &[("HK", "Hong Kong"), ("TW", "Taiwan")]), ("Slovak", &[("SK", "Slovakia")]), ("Slovenian", &[("SI", "Slovenia")]),
    ("Macedonian", &[("MK", "North Macedonia")]), ("Lithuanian", &[("LT", "Lithuania")]), ("Latvian", &[("LV", "Latvia")]), ("Estonian", &[("EE", "Estonia")]),
    ("Icelandic", &[("IS", "Iceland")]), ("Maltese", &[("MT", "Malta")]), ("Armenian", &[("AM", "Armenia")]), ("Georgian", &[("GE", "Georgia")]), ("Azerbaijani", &[("AZ", "Azerbaijan")]),
    ("Kurdish", &[("KU", "Kurdistan")]), ("Pashto", &[("AF", "Afghanistan")]), ("Filipino", &[("PH", "Philippines")]), ("Indonesian", &[("ID", "Indonesia")]),
    ("Malay", &[("MY", "Malaysia")]), ("Vietnamese", &[("VN", "Vietnam")]), ("Somali", &[("SO", "Somalia")]), ("Amharic", &[("ET", "Ethiopia")]), ("Sinhala", &[("LK", "Sri Lanka")]),
    ("Nepali", &[("NP", "Nepal")]),
];

struct Country { label: &'static str, language: &'static str }
static COUNTRIES: LazyLock<HashMap<&str, Country>> = LazyLock::new(|| GUIDE_COUNTRIES.iter().chain(OTHER_COUNTRIES)
    .flat_map(|&(language, cs)| cs.iter().map(move |&(code, label)| (code, Country { label, language }))).collect());

const ALIASES: &[(&str, &str)] = &[("UK", "GB"), ("USA", "US"), ("AR", "SA"), ("ARAB", "SA"), ("KSA", "SA"), ("UAE", "AE"), ("EN", "GB"),
    ("EXYU", "RS"), ("YU", "RS"), ("CYP", "CY"), ("LAT", "MX"), ("LATN", "MX"),
    ("CG", "ME"), ("SR", "RS"), ("IRL", "IE"), ("SRB", "RS"), ("CRO", "HR"), ("SLO", "SI"), ("BIH", "BA"), ("MKD", "MK")];

/// (ISO 15924 tag, script label, language, the script's letters).
const SCRIPTS: &[(&str, &str, &str, &str)] = &[
    ("Arab", "Arabic", "Arabic", r"\p{Arabic}"), ("Cyrl", "Cyrillic", "Russian", r"\p{Cyrillic}"), ("Grek", "Greek", "Greek", r"\p{Greek}"),
    ("Hebr", "Hebrew", "Hebrew", r"\p{Hebrew}"), ("Hani", "Chinese", "Chinese", r"\p{Han}"), ("Jpan", "Japanese", "Japanese", r"[\p{Hiragana}\p{Katakana}]"),
    ("Hang", "Korean", "Korean", r"\p{Hangul}"), ("Thai", "Thai", "Thai", r"\p{Thai}"), ("Deva", "Devanagari", "Hindi", r"\p{Devanagari}"),
    ("Beng", "Bengali", "Bengali", r"\p{Bengali}"), ("Taml", "Tamil", "Tamil", r"\p{Tamil}"), ("Guru", "Gurmukhi", "Punjabi", r"\p{Gurmukhi}"),
    ("Armn", "Armenian", "Armenian", r"\p{Armenian}"), ("Geor", "Georgian", "Georgian", r"\p{Georgian}"),
];

const SEPARATORS: &str = "|:-])";

pub fn detect_country(category_name: &str) -> Option<String> {
    static NOISE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:4K|UHD|FHD|HD)\s*[-|:]\s*").unwrap());
    // Optional opener, then an upper-case 2–4 letter code.
    static PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([\[(|]?)\s*([A-Z]{2,4})").unwrap());
    // "ENGLISH SERIES", "TURKISH ATV SERIES": a language named in the category, with no country.
    static LANGUAGE_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(
        r"(?i)\b(ENGLISH|ARABIC|TURKISH|FRENCH|GERMAN|SPANISH|ITALIAN|PORTUGUESE|DUTCH|POLISH|HINDI|URDU|PERSIAN|RUSSIAN|GREEK|ALBANIAN|KURDISH|CHINESE|JAPANESE|KOREAN)\b").unwrap());

    let mut s = trim(category_name);
    let noise = NOISE.find(s);
    if let Some(n) = noise { s = &s[n.end()..]; }
    if let Some(m) = PREFIX.captures(s) {
        let (opener, code) = (&m[1], &m[2]);
        let rest = &s[m.get(0).unwrap().end()..];
        if !rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            let country = ALIASES.iter().find(|a| a.0 == code).map(|a| a.1).or_else(|| COUNTRIES.contains_key(code).then_some(code));
            // A bare "CODE " only counts after noise like "4K-", so "USA Network" stays none.
            let marked = !opener.is_empty() || rest.trim_start().starts_with(|c| SEPARATORS.contains(c)) || noise.is_some();
            if let Some(c) = country && marked { return Some(c.into()); }
        }
    }
    if let Some(c) = region_country(s) { return Some(c.into()); }
    if let Some(m) = LANGUAGE_WORD.find(category_name) {
        let word = m.as_str().to_lowercase();
        let mut c = word.chars();
        return Some(format!("lang:{}{}", c.next().map(char::to_uppercase).into_iter().flatten().collect::<String>(), c.as_str()));
    }
    dominant_script(category_name)
}

/// "EU| SCHWEIZ": a region code, then a country named in English or its own language.
fn region_country(s: &str) -> Option<&'static str> {
    static REGION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\[(|]?\s*(?:EU|EUR|EUROPE)\s*[|:\-\])]\s*(.+)").unwrap());
    static NAMES: LazyLock<Vec<(String, &str)>> = LazyLock::new(|| {
        let labels = COUNTRIES.iter().filter(|(code, _)| **code != "SA").map(|(code, c)| (c.label.to_uppercase(), *code));
        let own = [("UK", "GB"), ("ENGLAND", "GB"), ("SCHWEIZ", "CH"), ("SUISSE", "CH"), ("SVIZZERA", "CH"), ("DEUTSCHLAND", "DE"), ("ÖSTERREICH", "AT"),
            ("OSTERREICH", "AT"), ("BELGIQUE", "BE"), ("BELGIË", "BE"), ("BELGIE", "BE"), ("ESPAÑA", "ES"), ("ESPANA", "ES"), ("ITALIA", "IT"),
            ("NEDERLAND", "NL"), ("HOLLAND", "NL"), ("POLSKA", "PL"), ("TÜRKIYE", "TR"), ("TURKIYE", "TR"), ("SVERIGE", "SE"), ("NORGE", "NO"),
            ("DANMARK", "DK"), ("SUOMI", "FI"), ("SHQIPERI", "AL"), ("SHQIPËRI", "AL"), ("SRBIJA", "RS"), ("HRVATSKA", "HR"),
            ("MAGYARORSZÁG", "HU"), ("MAGYARORSZAG", "HU"), ("ČESKO", "CZ"), ("CESKO", "CZ"), ("CZECH REPUBLIC", "CZ"), ("ROMÂNIA", "RO")];
        labels.chain(own.map(|(n, c)| (n.to_string(), c))).collect()
    });
    let rest = REGION.captures(s)?[1].to_uppercase();
    NAMES.iter().filter(|(name, _)| rest.strip_prefix(name.as_str()).is_some_and(|after| !after.chars().next().is_some_and(is_letter)))
        .max_by_key(|(name, _)| name.len()).map(|x| x.1)
}

/// Where a Java `HashMap` would keep this key: it settles which of two equal scripts is named.
fn java_bucket(s: &str) -> u32 {
    let h = s.encode_utf16().fold(0u32, |h, u| h.wrapping_mul(31).wrapping_add(u.into()));
    (h ^ (h >> 16)) & 15
}

fn dominant_script(s: &str) -> Option<String> {
    static RES: LazyLock<Vec<Regex>> = LazyLock::new(|| SCRIPTS.iter().map(|x| Regex::new(x.3).unwrap()).collect());
    let mut letters = 0;
    let mut counts = [0; SCRIPTS.len()];
    let mut seen = Vec::new(); // scripts in the order first met
    for c in s.chars().filter(|&c| is_letter(c)) {
        letters += 1;
        if c.is_ascii() { continue; }
        let mut buf = [0; 4];
        if let Some(i) = RES.iter().position(|r| r.is_match(c.encode_utf8(&mut buf))) {
            if counts[i] == 0 { seen.push(i); }
            counts[i] += 1;
        }
    }
    // A HashMap puts a new key at the front of its bucket: of equals in one bucket, the one met last comes first.
    let (_, i) = seen.into_iter().enumerate().max_by_key(|&(at, i)| (counts[i], std::cmp::Reverse(java_bucket(SCRIPTS[i].0)), at))?;
    let n = counts[i];
    (n * 2 >= letters).then(|| format!("script:{}", SCRIPTS[i].0))
}

pub fn language_of(country: Option<&str>) -> &str {
    let Some(c) = country else { return "Other" };
    if let Some(tag) = c.strip_prefix("script:") { return SCRIPTS.iter().find(|x| x.0 == tag).map_or("Other", |x| x.2); }
    if let Some(l) = c.strip_prefix("lang:") { return l; }
    COUNTRIES.get(c).map_or("Other", |x| x.language)
}

/// The countries whose language is `language` ("English" → GB, US, CA, AU, IE, NZ).
pub fn countries_of_language(language: &str) -> Vec<&'static str> {
    GUIDE_COUNTRIES.iter().filter(|x| x.0 == language).flat_map(|x| x.1.iter().map(|c| c.0)).collect()
}

pub fn country_label(country: Option<&str>) -> String {
    let Some(c) = country else { return "Other".into() };
    if let Some(tag) = c.strip_prefix("script:") { return SCRIPTS.iter().find(|x| x.0 == tag).map_or(c.into(), |x| format!("{} script", x.1)); }
    if c.starts_with("lang:") { return "Any country".into(); }
    COUNTRIES.get(c).map_or(c, |x| x.label).into()
}

/// Kept by "Match TV language": that language, or none detected at all (generic names like "NETFLIX SERIES").
pub fn matches_language(country: Option<&str>, language: &str) -> bool {
    let l = language_of(country);
    l == language || l == "Other"
}

/// The categories of `popular_channels.txt`, in the order shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopularKind { Entertainment, Sports, News, Kids, Movies, Documentaries, Music }

/// One line of `popular_channels.txt`; `logo` is a tv-logos path (`countries/…`).
#[derive(Clone, Debug, PartialEq)]
pub struct PopularChannel { pub country: String, pub kind: PopularKind, pub name: String, pub keys: Vec<String>, pub logo: Option<String> }

/// A playlist channel as the popular list and "UHD versions" see it: `country` is its category's.
#[derive(Clone, Debug, PartialEq)]
pub struct PopularRow { pub id: i64, pub name: String, pub country: Option<String> }

/// A well-known channel the playlist has: its best copy.
#[derive(Clone, Debug, PartialEq)]
pub struct PopularPick { pub channel_id: i64, pub kind: PopularKind, pub name: String, pub logo: Option<String> }
#[derive(Clone, Debug, PartialEq)]
pub struct PopularCountry { pub country: String, pub picks: Vec<PopularPick> }

pub fn parse_popular(text: &str) -> Vec<PopularChannel> {
    use PopularKind::*;
    let mut country = "";
    let mut out = Vec::new();
    for line in text.lines().map(trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if line.starts_with('[') { country = line.trim_matches(['[', ']']); continue; }
        let mut f = line.split('|');
        let (Some(kind), Some(name), Some(others), Some(logo)) = (f.next(), f.next(), f.next(), f.next()) else { continue };
        let Some(&kind) = [Entertainment, Sports, News, Kids, Movies, Documentaries, Music].iter().find(|k| format!("{k:?}").eq_ignore_ascii_case(kind)) else { continue };
        let mut keys: Vec<String> = Vec::new();
        for k in std::iter::once(name).chain(others.split(',')).filter_map(|n| compact_key(n, true)) { if !keys.contains(&k) { keys.push(k); } }
        out.push(PopularChannel { country: country.into(), kind, name: name.into(), keys, logo: (!logo.is_empty()).then(|| format!("countries/{logo}")) });
    }
    out
}

/// The `table`'s channels that `rows` (in the playlist's order) has, by country: the TV's country first, then the ones with most matches.
/// A channel's country is its own prefix's ("UK: BBC One"), else its category's. Without one it counts for the TV's country, else for the
/// only country that has such a channel.
pub fn find_popular(rows: &[PopularRow], table: &[PopularChannel], tv_country: Option<&str>) -> Vec<PopularCountry> {
    let mut by_country: HashMap<&str, HashMap<&str, usize>> = HashMap::new();
    for (i, c) in table.iter().enumerate() {
        let keys = by_country.entry(&c.country).or_default();
        for k in &c.keys { keys.entry(k).or_insert(i); }
    }
    let iso = |c: Option<String>| c.filter(|c| !c.contains(':'));
    let unplaced = |key: &str| tv_country.and_then(|c| by_country.get(c)?.get(key).copied()).or_else(|| {
        // Short names ("5", "Max") mean too many things elsewhere.
        if key.encode_utf16().count() < 4 { return None; }
        let found: HashSet<usize> = by_country.values().filter_map(|m| m.get(key).copied()).collect();
        if found.len() == 1 { found.into_iter().next() } else { None }
    });
    let mut best: HashMap<usize, (u8, i64)> = HashMap::new(); // rank, channel
    for r in rows {
        if is_header_channel(&r.name) { continue; }
        let country = iso(detect_country(&r.name)).or_else(|| iso(r.country.clone()));
        if country.as_deref().is_some_and(|c| !by_country.contains_key(c)) { continue; }
        let Some(LogoKey { key, quality }) = logo_key(&r.name, true) else { continue };
        let key = key.replace('-', "");
        let hit = match &country { Some(c) => by_country[c.as_str()].get(key.as_str()).copied(), None => unplaced(&key) };
        let Some(hit) = hit else { continue };
        // HD first: 4K copies are the ones a small box can't play.
        let rank = match quality { Some("hd") => 0, None => 1, _ => 2 };
        if best.get(&hit).is_none_or(|b| rank < b.0) { best.insert(hit, (rank, r.id)); }
    }
    let mut out: Vec<PopularCountry> = Vec::new();
    for (i, c) in table.iter().enumerate() {
        let Some(&(_, id)) = best.get(&i) else { continue };
        let pick = PopularPick { channel_id: id, kind: c.kind, name: c.name.clone(), logo: c.logo.clone() };
        match out.iter_mut().find(|p| p.country == c.country) {
            Some(p) => p.picks.push(pick),
            None => out.push(PopularCountry { country: c.country.clone(), picks: vec![pick] }),
        }
    }
    out.sort_by_key(|p| std::cmp::Reverse((Some(p.country.as_str()) == tv_country, p.picks.len())));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::logo_key::logo_folder_of;

    fn check(pairs: &[(&str, &str)]) { for (name, code) in pairs { assert_eq!(detect_country(name).as_deref(), Some(*code), "{name}") } }
    #[test] fn prefixes() {
        check(&[("UK| ENTERTAINMENT", "GB"), ("UK | SPORTS", "GB"), ("GB: News", "GB"), ("US | NEWS", "US"), ("USA - Movies", "US"), ("DE: Sport", "DE"),
            ("4K-AR Movies", "SA"), ("AR| MBC", "SA"), ("ARAB | Kids", "SA"), ("FR| Cinéma", "FR"), ("|IN| Hindi", "IN"), ("[PL] Filmy", "PL"), ("CY| Sports", "CY"),
            ("EXYU: Sport", "RS"), ("SK| Šport", "SK")]);
    }
    #[test] fn scripts() { check(&[("قنوات رياضية", "script:Arab"), ("Кино", "script:Cyrl"), ("Ταινίες", "script:Grek")]) }
    /// Two scripts with half the letters each: the one the TV app names.
    #[test] fn equal_scripts_go_as_on_the_tv() { check(&[("ΟΔΟΣ Кино", "script:Cyrl")]) }
    #[test] fn region_then_country_name() { check(&[("EU| SCHWEIZ", "CH"), ("EU | Suisse", "CH"), ("EU: FRANCE SPORT", "FR"), ("EU| ÖSTERREICH", "AT"), ("EU| UNITED KINGDOM", "GB")]) }
    #[test] fn region_without_country_name() { for n in ["EU| SPORTS", "EU| FRANCEINFO TV", "EUROSPORT"] { assert_eq!(detect_country(n), None, "{n}") } }
    #[test] fn no_country() { for n in ["Sports", "Movies 2024", "Kids", "UKTV Play", "USA Network"] { assert_eq!(detect_country(n), None, "{n}") } }
    #[test] fn cyprus_is_greek_not_other() {
        let c = detect_country("CY| Cytavision");
        assert_eq!(language_of(c.as_deref()), "Greek");
        assert!(!matches_language(c.as_deref(), "English"));
    }
    #[test] fn languages() {
        for (c, l) in [(Some("GB"), "English"), (Some("US"), "English"), (Some("SA"), "Arabic"), (Some("script:Arab"), "Arabic"), (None, "Other")] { assert_eq!(language_of(c), l) }
    }
    #[test] fn labels() {
        assert_eq!(country_label(Some("GB")), "United Kingdom");
        assert_eq!(country_label(Some("script:Arab")), "Arabic script");
        assert_eq!(country_label(None), "Other");
    }
    #[test] fn language_words() {
        check(&[("ENGLISH SERIES ⁴ᴷ", "lang:English"), ("English Kids", "lang:English"), ("TURKISH ATV SERIES", "lang:Turkish"), ("UK| ENGLISH MOVIES", "GB")]);
        assert_eq!(detect_country("NETFLIX SERIES"), None);
        assert_eq!(language_of(Some("lang:English")), "English");
        assert_eq!(country_label(Some("lang:English")), "Any country");
    }
    #[test] fn matches_tv_language() {
        assert!(matches_language(Some("GB"), "English"));
        assert!(matches_language(Some("lang:English"), "English"));
        assert!(matches_language(None, "English"));
        assert!(!matches_language(Some("SA"), "English"));
        assert!(!matches_language(Some("lang:Turkish"), "English"));
    }
    #[test] fn english_countries() {
        assert_eq!(countries_of_language("English"), ["GB", "US", "CA", "AU", "IE", "NZ"]);
        assert!(countries_of_language("Klingon").is_empty());
    }

    // PopularChannelsTest
    fn table() -> Vec<PopularChannel> { parse_popular(include_str!("../../tests/data/popular_channels.txt")) }
    fn rows(names: &[(&str, Option<&str>)]) -> Vec<PopularRow> {
        names.iter().enumerate().map(|(i, (n, c))| PopularRow { id: i as i64 + 1, name: n.to_string(), country: c.map(str::to_string) }).collect()
    }
    fn find(r: &[(&str, Option<&str>)], tv: Option<&str>) -> Vec<PopularCountry> { find_popular(&rows(r), &table(), tv) }
    #[test] fn table_is_sound() {
        let t = table();
        let logo = regex::Regex::new(r"^countries/[a-z-]+/.+\.png$").unwrap();
        let mut seen = std::collections::HashSet::new();
        for c in &t {
            assert!(logo_folder_of(Some(&c.country)).is_some(), "{}", c.country);
            assert!(!c.keys.is_empty() && c.logo.as_deref().is_none_or(|l| logo.is_match(l)), "{}", c.name);
            for k in &c.keys { assert!(seen.insert((c.country.clone(), k.clone())), "{} {k} twice", c.country) }
        }
        for c in ["GB", "US", "IE", "CA", "AU", "FR", "ES", "PL", "NL", "DE", "IT", "PT", "TR", "RO", "GR", "SE", "AL"] { assert!(t.iter().any(|x| x.country == c), "{c}") }
    }
    #[test] fn one_good_copy_of_each() {
        let gb = Some("GB");
        let p = find(&[("UK: BBC ONE FHD", gb), ("UK: BBC One 4K", gb), ("UK: BBC ONE LONDON HD", gb), ("UK: BBC One SD", gb), ("##### BBC One #####", gb)], gb);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].picks.iter().map(|p| (p.name.as_str(), p.channel_id)).collect::<Vec<_>>(), [("BBC One", 1)]);
        assert_eq!(find(&[("UK: Sky Sports F1 UHD", gb)], gb)[0].picks[0].channel_id, 1);
    }
    #[test] fn plus_one_is_not_the_channel() { assert!(find(&[("UK: Channel 4 +1", Some("GB"))], Some("GB")).is_empty()) }
    #[test] fn by_country_the_tvs_first() {
        let r = [("DE: ZDF HD", Some("DE")), ("DE: RTL", Some("DE")), ("Das Erste", Some("DE")), ("UK: ITV 1", Some("GB")), ("PK: Some Channel", Some("PK"))];
        let order = |tv| find(&r, tv).iter().map(|p| p.country.clone()).collect::<Vec<_>>();
        assert_eq!(order(None), ["DE", "GB"]);
        assert_eq!(order(Some("GB")), ["GB", "DE"]);
        assert_eq!(find(&r, Some("GB")).last().unwrap().picks.iter().map(|p| p.name.clone()).collect::<Vec<_>>(), ["Das Erste", "ZDF", "RTL"]);
    }
    #[test] fn country_of_a_channel() {
        assert_eq!(find(&[("IE: TG4", Some("GB"))], Some("GB"))[0].country, "IE");
        assert!(find(&[("BBC One", Some("FR"))], Some("GB")).is_empty());
    }
    #[test] fn no_country_at_all() {
        assert_eq!(find(&[("BBC One", None)], Some("GB"))[0].country, "GB");
        assert_eq!(find(&[("BBC One", Some("lang:English"))], Some("US"))[0].country, "GB");
        assert!(find(&[("5", None)], Some("DE")).is_empty());
        assert!(find(&[("MTV", None)], Some("ZZ")).is_empty());
    }
}
